//! A program running for a plugin. Three threads each: one starts it, waits for it and stops it,
//! and the other two read its output. They sleep while it says nothing.

use std::ffi::OsStr;
use std::io::{self, Read};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use process_wrap::std::{ChildWrapper, CommandWrap};

use crate::console::Stream;
use crate::{Console, find_in_folder, find_program, search_path};

/// What a program gets to finish by itself when it is stopped.
const PATIENCE: Duration = Duration::from_secs(3);

/// What to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    /// A name to look for in the `PATH`, or in `root`.
    pub program: String,
    /// The program comes with this folder: it is looked for in `dir` and above, up to here
    /// ([`find_in_folder`]).
    pub root: Option<PathBuf>,
    pub args: Vec<String>,
    pub dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskState {
    Running,
    /// It ended by itself, with its exit code if it has one, after this long.
    Finished {
        code: Option<i32>,
        after: Duration,
    },
    /// [`Task::stop`] or [`Task::kill`] ended it.
    Stopped,
    /// It could not start, and why.
    Failed(String),
}

/// A program, running or not any more. Dropping it stops the program at once.
pub struct Task {
    shared: Arc<Shared>,
    control: mpsc::Sender<Control>,
    changes: async_channel::Receiver<()>,
}

struct Shared {
    console: Mutex<Console>,
    state: Mutex<TaskState>,
    ended: Condvar,
    changed: async_channel::Sender<()>,
}

enum Control {
    Stop,
    Kill,
    /// One of the two outputs has no more to read.
    Closed,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Task {
    /// Runs `command`, looking for its program in [`search_path`]. It returns at once: a program
    /// that cannot start is seen in its state.
    pub fn start(command: Command) -> Task {
        let (changed, changes) = async_channel::bounded(1);
        let shared = Arc::new(Shared {
            console: Mutex::default(),
            state: Mutex::new(TaskState::Running),
            ended: Condvar::new(),
            changed,
        });
        let (control, controls) = mpsc::channel();
        #[cfg(unix)]
        crate::signals::watch(Running {
            control: control.clone(),
            shared: Arc::downgrade(&shared),
        });
        let thread = {
            let (shared, closed) = (shared.clone(), control.clone());
            std::thread::Builder::new()
                .name("ted-task".into())
                .spawn(move || {
                    let state = run(&command, &shared, closed, &controls);
                    shared.end(state);
                })
        };
        if let Err(error) = thread {
            shared.end(TaskState::Failed(error.to_string()));
        }
        Task {
            shared,
            control,
            changes,
        }
    }

    pub fn state(&self) -> TaskState {
        lock(&self.shared.state).clone()
    }

    pub fn is_running(&self) -> bool {
        *lock(&self.shared.state) == TaskState::Running
    }

    /// Its output. The program waits while it is held, so not for long.
    pub fn console(&self) -> MutexGuard<'_, Console> {
        lock(&self.shared.console)
    }

    /// A message after its output or its state change. Changes that come together send one.
    pub fn changes(&self) -> async_channel::Receiver<()> {
        self.changes.clone()
    }

    /// Asks the program, and everything it started, to end. What is left after 3 seconds is
    /// killed.
    pub fn stop(&self) {
        let _ = self.control.send(Control::Stop);
    }

    /// Ends the program, and everything it started, at once.
    pub fn kill(&self) {
        let _ = self.control.send(Control::Kill);
    }

    /// Waits until it ends, at most `patience`. Whether it did.
    pub fn wait(&self, patience: Duration) -> bool {
        self.shared.wait(patience)
    }
}

/// A program to end with ted, for `signals.rs`.
#[cfg(unix)]
pub(crate) struct Running {
    control: mpsc::Sender<Control>,
    shared: std::sync::Weak<Shared>,
}

#[cfg(unix)]
impl Running {
    /// Whether it still runs.
    pub fn is_alive(&self) -> bool {
        (self.shared.upgrade()).is_some_and(|shared| *lock(&shared.state) == TaskState::Running)
    }

    pub fn kill(&self) {
        let _ = self.control.send(Control::Kill);
    }

    pub fn wait(&self, patience: Duration) {
        if let Some(shared) = self.shared.upgrade() {
            shared.wait(patience);
        }
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        self.kill();
    }
}

impl Shared {
    fn wait(&self, patience: Duration) -> bool {
        let (state, _) = (self.ended)
            .wait_timeout_while(lock(&self.state), patience, |state| {
                *state == TaskState::Running
            })
            .unwrap_or_else(PoisonError::into_inner);
        *state != TaskState::Running
    }

    fn end(&self, state: TaskState) {
        *lock(&self.state) = state;
        self.ended.notify_all();
        self.notify();
    }

    fn notify(&self) {
        // Full: whoever listens has not seen the last change yet.
        let _ = self.changed.try_send(());
    }
}

/// The whole life of the program.
fn run(
    command: &Command,
    shared: &Arc<Shared>,
    closed: mpsc::Sender<Control>,
    controls: &mpsc::Receiver<Control>,
) -> TaskState {
    let started = Instant::now();
    let mut child = match spawn(command, &search_path()) {
        Ok(child) => child,
        Err(error) => {
            log::warn!("cannot run {}: {error}", command.program);
            return TaskState::Failed(error.to_string());
        }
    };
    log::info!("running {}", command.program);
    let mut open = 0;
    let out = child.stdout().take().map(|out| Box::new(out) as Output);
    let err = child.stderr().take().map(|err| Box::new(err) as Output);
    for (stream, output) in [(Stream::Out, out), (Stream::Err, err)] {
        let Some(output) = output else { continue };
        let (shared, closed) = (shared.clone(), closed.clone());
        let thread = std::thread::Builder::new()
            .name("ted-task-output".into())
            .spawn(move || read(stream, output, &shared, &closed));
        open += usize::from(thread.is_ok());
    }
    // It has ended when nobody can write to its outputs any more: the program and what it started.
    let stopped = loop {
        if open == 0 {
            break false;
        }
        match controls.recv() {
            Ok(Control::Closed) => open -= 1,
            Ok(Control::Stop) => {
                terminate(child.as_mut());
                let deadline = Instant::now() + PATIENCE;
                while open > 0 {
                    let left = deadline.saturating_duration_since(Instant::now());
                    match controls.recv_timeout(left) {
                        Ok(Control::Closed) => open -= 1,
                        Ok(Control::Stop) => {}
                        Ok(Control::Kill) | Err(RecvTimeoutError::Disconnected) => break,
                        Err(RecvTimeoutError::Timeout) => break,
                    }
                }
                break true;
            }
            Ok(Control::Kill) | Err(_) => break true,
        }
    };
    // It may have closed its outputs and go on.
    let mut code = None;
    let stopped = stopped
        || loop {
            match child.try_wait() {
                Ok(None) => match controls.recv_timeout(Duration::from_millis(200)) {
                    Ok(Control::Stop | Control::Kill) => break true,
                    _ => continue,
                },
                Ok(Some(status)) => code = status.code(),
                Err(error) => log::warn!("cannot wait for {}: {error}", command.program),
            }
            break false;
        };
    // Whatever is left of what it started goes too.
    let _ = child.start_kill();
    let _ = child.wait();
    match stopped {
        true => TaskState::Stopped,
        false => TaskState::Finished {
            code,
            after: started.elapsed(),
        },
    }
}

type Output = Box<dyn Read + Send>;

fn read(stream: Stream, mut output: Output, shared: &Shared, closed: &mpsc::Sender<Control>) {
    let mut bytes = vec![0; 16 * 1024];
    loop {
        match output.read(&mut bytes) {
            Ok(0) => break,
            Ok(len) => {
                lock(&shared.console).write(stream, &bytes[..len]);
                shared.notify();
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    let _ = closed.send(Control::Closed);
}

fn spawn(command: &Command, path: &OsStr) -> io::Result<Box<dyn ChildWrapper>> {
    let (program, reason) = match &command.root {
        Some(root) => (
            find_in_folder(&command.program, root, &command.dir),
            "it is not in the folder, or it cannot be run",
        ),
        None => (
            find_program(&command.program, path),
            "it is not in the PATH",
        ),
    };
    let program = program.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, reason))?;
    let mut wrap = CommandWrap::with_new(program, |process| {
        process
            .args(&command.args)
            .current_dir(&command.dir)
            .env("PATH", path)
            // Without a terminal most programs write no colors unless they are told to.
            .env("FORCE_COLOR", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
    });
    wrap.wrap(process_wrap::std::KillOnDrop);
    #[cfg(unix)]
    wrap.wrap(process_wrap::std::ProcessGroup::leader());
    #[cfg(windows)]
    {
        use process_wrap::std::{CreationFlags, JobObject};
        // No console window.
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        wrap.wrap(CreationFlags(CREATE_NO_WINDOW));
        wrap.wrap(JobObject);
    }
    wrap.spawn()
}

/// Asks the program to end. Windows has no way to ask, so there it ends at once.
fn terminate(child: &mut dyn ChildWrapper) {
    #[cfg(unix)]
    let asked = {
        const SIGTERM: i32 = 15;
        child.signal(SIGTERM)
    };
    #[cfg(not(unix))]
    let asked = child.start_kill();
    if let Err(error) = asked {
        log::debug!("cannot stop a program: {error}");
    }
}
