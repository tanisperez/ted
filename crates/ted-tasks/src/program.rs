//! Finding programs.

use std::ffi::OsStr;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

/// The file of `program` in the folders of `path`, or the path written when it has a folder. On
/// Windows it tries the extensions of `PATHEXT`, so `npm` finds `npm.cmd`.
pub fn find_program(program: &str, path: &OsStr) -> Option<PathBuf> {
    let written = Path::new(program);
    if written.components().count() > 1 {
        return written.is_file().then(|| written.to_path_buf());
    }
    let extensions = extensions();
    std::env::split_paths(path).find_map(|dir| {
        extensions.iter().find_map(|extension| {
            let path = dir.join(format!("{program}{extension}"));
            path.is_file().then_some(path)
        })
    })
}

/// What a program can end with, besides its name.
fn extensions() -> Vec<String> {
    if !cfg!(windows) {
        return vec![String::new()];
    }
    std::env::var("PATHEXT")
        .unwrap_or_else(|_| ".EXE;.CMD;.BAT".into())
        .split(';')
        .map(str::to_lowercase)
        .collect()
}

/// The file of `program`, one that comes with a project as `mvnw`, in the folder `dir` or in the ones
/// above it up to `root`. Never one out of `root`, also when a link says so, and never one that cannot
/// be run. On Windows `mvnw` finds `mvnw.cmd`. Blocking.
///
/// For example, with `root` in `/shop` and `dir` in `/shop/web/api`:
///
/// 1. It looks for `/shop/web/api/mvnw`, `/shop/web/mvnw` and `/shop/mvnw`, and takes the first one.
/// 2. If `/shop/web/mvnw` is a link to `/tmp/mvnw`, it is not taken, and `/shop/mvnw` is.
/// 3. `/mvnw` is never looked at.
pub fn find_in_folder(program: &str, root: &Path, dir: &Path) -> Option<PathBuf> {
    let mut parts = Path::new(program).components();
    if !matches!(parts.next(), Some(Component::Normal(_))) || parts.next().is_some() {
        return None;
    }
    let inside = dir.strip_prefix(root).ok()?;
    if !(inside.components()).all(|part| matches!(part, Component::Normal(_))) {
        return None;
    }
    let real_root = root.canonicalize().ok()?;
    let extensions = extensions();
    (inside.ancestors()).find_map(|inside| {
        let dir = root.join(inside);
        extensions.iter().find_map(|extension| {
            let path = dir.join(format!("{program}{extension}"));
            let real = path.canonicalize().ok()?;
            (real.starts_with(&real_root) && can_run(&real)).then_some(path)
        })
    })
}

#[cfg(unix)]
fn can_run(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    path.metadata()
        .is_ok_and(|file| file.is_file() && file.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn can_run(path: &Path) -> bool {
    path.is_file()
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
#[allow(clippy::unwrap_used)]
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
    fn a_program_of_the_folder() {
        use std::os::unix::fs::{PermissionsExt as _, symlink};
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("shop");
        std::fs::create_dir_all(root.join("web/api")).unwrap();
        std::fs::create_dir_all(root.join("tools")).unwrap();
        let write = |path: PathBuf, mode: u32| {
            std::fs::write(&path, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        let find = |name: &str, dir: &str| find_in_folder(name, &root, &root.join(dir));
        // One over the folder is never taken.
        write(tmp.path().join("mvnw"), 0o755);
        assert_eq!(find("mvnw", "web/api"), None);
        write(root.join("mvnw"), 0o755);
        for dir in ["", "web", "web/api"] {
            assert_eq!(find("mvnw", dir), Some(root.join("mvnw")), "{dir}");
        }
        // The nearest one.
        write(root.join("web/mvnw"), 0o755);
        assert_eq!(find("mvnw", "web/api"), Some(root.join("web/mvnw")));
        // Not a file that cannot run, nor a link that goes out, but one that stays is fine.
        write(root.join("web/mvnw"), 0o644);
        assert_eq!(find("mvnw", "web/api"), Some(root.join("mvnw")));
        std::fs::remove_file(root.join("web/mvnw")).unwrap();
        symlink(tmp.path().join("mvnw"), root.join("web/mvnw")).unwrap();
        assert_eq!(find("mvnw", "web"), Some(root.join("mvnw")));
        std::fs::remove_file(root.join("web/mvnw")).unwrap();
        write(root.join("tools/mvnw"), 0o755);
        symlink(root.join("tools/mvnw"), root.join("web/mvnw")).unwrap();
        assert_eq!(find("mvnw", "web"), Some(root.join("web/mvnw")));
        // A folder that is a link out of it.
        symlink(tmp.path(), root.join("out")).unwrap();
        std::fs::remove_file(root.join("mvnw")).unwrap();
        assert_eq!(find("mvnw", "out"), None);
        // Neither a path, nor a folder that is not inside.
        for name in ["tools/mvnw", "../mvnw", "..", ".", "", "/bin/sh"] {
            assert_eq!(find(name, ""), None, "{name}");
        }
        assert_eq!(find("mvnw", "../"), None);
        assert_eq!(find("mvnw", "web/../.."), None);
        assert_eq!(find_in_folder("mvnw", &root, tmp.path()), None);
        assert_eq!(find("tools", ""), None);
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
