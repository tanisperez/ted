//! Finding programs.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// The file of `program` in the folders of `path`, or the path written when it has a folder. On
/// Windows it tries the extensions of `PATHEXT`, so `npm` finds `npm.cmd`.
pub fn find_program(program: &str, path: &OsStr) -> Option<PathBuf> {
    let written = Path::new(program);
    if written.components().count() > 1 {
        return written.is_file().then(|| written.to_path_buf());
    }
    let extensions: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".into())
            .split(';')
            .map(str::to_lowercase)
            .collect()
    } else {
        vec![String::new()]
    };
    std::env::split_paths(path).find_map(|dir| {
        extensions.iter().find_map(|extension| {
            let path = dir.join(format!("{program}{extension}"));
            path.is_file().then_some(path)
        })
    })
}

/// The `PATH` last read, by [`search_path`].
static PATH: Mutex<Option<Arc<OsStr>>> = Mutex::new(None);

/// The `PATH` for the programs of the user: ted's own, or the one of the user's shell when ted was
/// not started from a terminal. An app opened from the Dock or a menu does not get what `.zshrc`
/// adds, as nvm does. The shell is asked once, until [`forget_search_path`]. Blocking.
pub fn search_path() -> Arc<OsStr> {
    let mut path = PATH.lock().unwrap_or_else(PoisonError::into_inner);
    path.get_or_insert_with(|| {
        let own = std::env::var_os("PATH").unwrap_or_default();
        let path = match std::env::var_os("TERM") {
            None => shell::path().unwrap_or(own),
            Some(_) => own,
        };
        path.into()
    })
    .clone()
}

/// Asks the shell again the next time: the user may have installed something.
pub fn forget_search_path() {
    *PATH.lock().unwrap_or_else(PoisonError::into_inner) = None;
}

#[cfg(unix)]
mod shell {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::process::{Command, Stdio};
    use std::sync::mpsc;
    use std::time::Duration;

    /// A shell that takes longer is asking something, or has a slow start file.
    const PATIENCE: Duration = Duration::from_secs(5);

    pub fn path() -> Option<OsString> {
        let shell = std::env::var_os("SHELL").filter(|shell| !shell.is_empty())?;
        let mut child = Command::new(shell)
            .args(["-i", "-l", "-c", "/usr/bin/env"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .inspect_err(|error| log::warn!("cannot ask the shell for its PATH: {error}"))
            .ok()?;
        let mut stdout = child.stdout.take()?;
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut output = Vec::new();
            let _ = std::io::Read::read_to_end(&mut stdout, &mut output);
            let _ = sender.send(output);
        });
        let output = receiver.recv_timeout(PATIENCE);
        let _ = child.kill();
        let _ = child.wait();
        match output {
            Ok(output) => read(&output),
            Err(_) => {
                log::warn!("the shell did not say its PATH in time");
                None
            }
        }
    }

    /// The `PATH` in the output of `env`, after whatever the start files print.
    pub fn read(output: &[u8]) -> Option<OsString> {
        output
            .split(|&byte| byte == b'\n')
            .rev()
            .find_map(|line| line.strip_prefix(b"PATH="))
            .filter(|path| !path.is_empty())
            .map(|path| OsString::from_vec(path.to_vec()))
    }
}

#[cfg(not(unix))]
mod shell {
    /// Windows gives every program the same `PATH`.
    pub fn path() -> Option<std::ffi::OsString> {
        None
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_program_of_the_path() {
        let sh = find_program("sh", OsStr::new("/nowhere:/bin:/usr/bin"));
        assert_eq!(sh, Some("/bin/sh".into()));
        assert_eq!(find_program("sh", OsStr::new("/nowhere")), None);
        assert_eq!(
            find_program("/bin/sh", OsStr::new("")),
            Some("/bin/sh".into())
        );
    }

    #[test]
    fn the_path_after_what_a_start_file_prints() {
        let output = b"Welcome!\nHOME=/home/a\nPATH=/home/a/.nvm/bin:/usr/bin\nMANPATH=/x\n";
        assert_eq!(
            shell::read(output),
            Some("/home/a/.nvm/bin:/usr/bin".into())
        );
        assert_eq!(shell::read(b"PATH=\n"), None);
    }
}
