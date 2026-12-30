//! Whole programs, run with the shell of the system.
#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::time::{Duration, Instant};

use pretty_assertions::assert_eq;
use ted_tasks::{Command, Task, TaskState};

const PATIENCE: Duration = Duration::from_secs(20);

fn shell(script: &str, dir: &Path) -> Task {
    let (program, args) = match cfg!(windows) {
        true => ("cmd", ["/C", script]),
        false => ("sh", ["-c", script]),
    };
    let command = Command {
        program: program.into(),
        root: None,
        args: args.map(String::from).to_vec(),
        dir: dir.into(),
    };
    Task::start(command)
}

fn wait_for(task: &Task, text: &str) {
    let limit = Instant::now() + PATIENCE;
    while !task.console().text().contains(text) {
        assert!(Instant::now() < limit, "{:?}", task.console().text());
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn it_ends_with_its_output_and_its_code() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("here.txt"), "").unwrap();
    let list = if cfg!(windows) { "dir /b" } else { "ls" };
    let task = shell(&format!("{list} && echo bad 1>&2 && exit 3"), dir.path());
    assert!(task.wait(PATIENCE));
    let TaskState::Finished { code, .. } = task.state() else {
        panic!("{:?}", task.state());
    };
    assert_eq!(code, Some(3));
    let text = task.console().text();
    assert!(text.contains("here.txt") && text.contains("bad"), "{text}");
}

#[test]
fn one_that_is_not_there() {
    let command = Command {
        program: "ted-has-no-such-program".into(),
        root: None,
        args: Vec::new(),
        dir: std::env::temp_dir(),
    };
    let task = Task::start(command);
    assert!(task.wait(PATIENCE));
    assert!(matches!(task.state(), TaskState::Failed(_)));
}

#[test]
fn one_that_comes_with_the_folder() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("core");
    std::fs::create_dir(&dir).unwrap();
    let (name, text) = match cfg!(windows) {
        true => ("mvnw.cmd", "@echo ran %1\r\n"),
        false => ("mvnw", "#!/bin/sh\necho ran $1 in $(basename $PWD)\n"),
    };
    let file = root.path().join(name);
    std::fs::write(&file, text).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let run = |root: Option<&Path>| {
        let task = Task::start(Command {
            program: "mvnw".into(),
            root: root.map(Path::to_path_buf),
            args: vec!["test".into()],
            dir: dir.clone(),
        });
        assert!(task.wait(PATIENCE));
        (task.state(), task.console().text())
    };
    let (state, text) = run(Some(root.path()));
    assert!(
        matches!(state, TaskState::Finished { code: Some(0), .. }),
        "{state:?}"
    );
    assert!(text.contains("ran test"), "{text}");
    #[cfg(unix)]
    assert!(text.contains("in core"), "{text}");
    // Its folder is the limit.
    assert!(matches!(run(Some(&dir)).0, TaskState::Failed(_)));
}

/// A program that starts another one, which writes a file while it lives.
fn family(dir: &Path) -> Task {
    let script = match cfg!(windows) {
        true => {
            // In files: `cmd` does not read the quotes of a nested command as Rust writes them.
            let child =
                "@echo off\r\n:again\r\necho x>>beat\r\nping -n 1 127.0.0.1 >nul\r\ngoto again\r\n";
            std::fs::write(dir.join("child.bat"), child).unwrap();
            "echo up& cmd /C child.bat"
        }
        false => "echo up; (while :; do echo x >> beat; sleep 0.05; done) & wait",
    };
    let task = shell(script, dir);
    wait_for(&task, "up");
    let limit = Instant::now() + PATIENCE;
    while beats(dir) == 0 {
        assert!(Instant::now() < limit);
        std::thread::sleep(Duration::from_millis(10));
    }
    task
}

fn beats(dir: &Path) -> u64 {
    std::fs::metadata(dir.join("beat")).map_or(0, |file| file.len())
}

fn assert_quiet(dir: &Path) {
    let before = beats(dir);
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(beats(dir), before);
}

#[test]
fn stopping_it_stops_what_it_started() {
    let dir = tempfile::tempdir().unwrap();
    let task = family(dir.path());
    assert!(task.is_running());
    task.stop();
    assert!(task.wait(PATIENCE));
    assert_eq!(task.state(), TaskState::Stopped);
    assert_quiet(dir.path());
}

#[test]
fn dropping_it_does_too() {
    let dir = tempfile::tempdir().unwrap();
    drop(family(dir.path()));
    // The thread ends it.
    std::thread::sleep(Duration::from_millis(500));
    assert_quiet(dir.path());
}

/// One that does not want to end is killed after a while.
#[cfg(unix)]
#[test]
fn one_that_does_not_listen() {
    let dir = tempfile::tempdir().unwrap();
    let task = shell(
        "trap '' TERM; echo up; while :; do sleep 0.1; done",
        dir.path(),
    );
    wait_for(&task, "up");
    task.stop();
    assert!(task.wait(PATIENCE));
    assert_eq!(task.state(), TaskState::Stopped);
}

/// A program that writes without end does not fill the memory, and can be stopped.
#[test]
fn one_that_does_not_shut_up() {
    let dir = tempfile::tempdir().unwrap();
    let script = match cfg!(windows) {
        true => "for /L %i in (0,0,1) do @echo hello",
        false => "while :; do echo hello; done",
    };
    let task = shell(script, dir.path());
    let limit = Instant::now() + PATIENCE;
    while task.console().len() < 1000 {
        assert!(Instant::now() < limit);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(task.changes().try_recv().is_ok());
    task.kill();
    assert!(task.wait(PATIENCE));
    assert!(task.console().len() <= 10_000);
}

/// A signal that ends ted ends its programs. This same test, run again as a child, is that ted.
#[cfg(unix)]
#[test]
fn a_signal() {
    const DIR: &str = "TED_TASKS_TEST_DIR";
    if let Some(dir) = std::env::var_os(DIR) {
        family(Path::new(&dir)).wait(PATIENCE);
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let mut ted = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_signal"])
        .env(DIR, dir.path())
        .spawn()
        .unwrap();
    let limit = Instant::now() + PATIENCE;
    while beats(dir.path()) == 0 {
        assert!(Instant::now() < limit);
        std::thread::sleep(Duration::from_millis(10));
    }
    let kill = std::process::Command::new("kill")
        .arg(ted.id().to_string())
        .status();
    assert!(kill.unwrap().success());
    assert!(!ted.wait().unwrap().success());
    assert_quiet(dir.path());
}
