//! A signal that ends ted (Ctrl+C in its terminal, the end of the session) ends its programs too:
//! each one has a process group of its own, so the signal does not reach them. On Windows the job
//! object does it.

use std::io;
use std::sync::{Mutex, Once, PoisonError};
use std::time::{Duration, Instant};

use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use signal_hook::iterator::Signals;
use signal_hook::low_level::emulate_default_handler;

use crate::task::Running;

/// What the programs get to be gone.
const PATIENCE: Duration = Duration::from_secs(1);

static RUNNING: Mutex<Vec<Running>> = Mutex::new(Vec::new());

/// Ends `program` with ted. The signals are listened to from the first one.
pub(crate) fn watch(program: Running) {
    static LISTEN: Once = Once::new();
    LISTEN.call_once(|| {
        if let Err(error) = listen() {
            log::warn!("a signal would leave the programs running: {error}");
        }
    });
    let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
    running.retain(Running::is_alive);
    running.push(program);
}

fn listen() -> io::Result<()> {
    let mut wanted = vec![SIGINT, SIGTERM];
    if !ignores_hangup() {
        wanted.push(SIGHUP);
    }
    let mut signals = Signals::new(wanted)?;
    std::thread::Builder::new()
        .name("ted-signals".into())
        .spawn(move || {
            for signal in signals.forever() {
                kill_all();
                // What it would have done without this.
                let _ = emulate_default_handler(signal);
            }
        })?;
    Ok(())
}

fn kill_all() {
    let running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
    for program in running.iter() {
        program.kill();
    }
    let limit = Instant::now() + PATIENCE;
    for program in running.iter() {
        program.wait(limit.saturating_duration_since(Instant::now()));
    }
}

/// Whether ted was started to outlive its terminal, with `nohup`. Known only on Linux.
fn ignores_hangup() -> bool {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let ignored = status
        .lines()
        .find_map(|line| line.strip_prefix("SigIgn:"))
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok());
    ignored.is_some_and(|mask| mask & 1 != 0)
}
