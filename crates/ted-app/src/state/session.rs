//! The open files of each folder, by Git branch (#214), and what was open when ted last closed,
//! for the first start after an update (#215). One small file per folder under
//! `<config dir>/ted/sessions/`, so windows with different folders never write over each other.
//! Reading or writing them never interrupts the user: errors are only logged.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::config::config_dir;

/// The folder of the sessions, relative to the config directory.
const SESSIONS_DIR: &str = "sessions";
/// What was open when ted last closed, relative to the config directory.
const LAST_OPEN_FILE: &str = "last-open.toml";
/// How many branches a folder remembers: the last ones used.
const MAX_BRANCHES: usize = 50;

/// The files open in one branch, in tab order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabList {
    /// The branch, empty for a folder without Git.
    #[serde(default)]
    pub branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<PathBuf>,
    #[serde(default)]
    pub files: Vec<PathBuf>,
}

/// The lists of one folder, the last branch used first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderSession {
    #[serde(default)]
    pub folder: PathBuf,
    #[serde(default)]
    pub lists: Vec<TabList>,
}

impl FolderSession {
    /// The list of `branch`, if it was ever saved.
    pub fn list(&self, branch: &str) -> Option<&TabList> {
        self.lists.iter().find(|list| list.branch == branch)
    }

    /// Puts `list` first, in place of its branch's. Returns whether that changed anything.
    pub fn record(&mut self, list: TabList) -> bool {
        if self.lists.first() == Some(&list) {
            return false;
        }
        self.lists.retain(|other| other.branch != list.branch);
        self.lists.insert(0, list);
        self.lists.truncate(MAX_BRANCHES);
        true
    }
}

/// Reads the session of `folder`, empty when there is none. Blocking.
pub fn load(folder: &Path) -> FolderSession {
    let empty = || FolderSession {
        folder: folder.to_path_buf(),
        lists: Vec::new(),
    };
    config_dir().map_or_else(empty, |base| {
        read::<FolderSession>(&session_path(&base, folder))
            // Another folder with the same hash.
            .filter(|session| session.folder == folder)
            .unwrap_or_else(empty)
    })
}

/// Saves `session`. Blocking.
pub fn save(session: &FolderSession) {
    if let Some(base) = config_dir() {
        write(&session_path(&base, &session.folder), session);
    }
}

/// What a window had open when it closed: its folder, or its files without one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastOpen {
    #[serde(default)]
    pub paths: Vec<PathBuf>,
}

/// Saves what was open when the window closed. Blocking.
pub fn save_last_open(paths: Vec<PathBuf>) {
    if let Some(base) = config_dir() {
        write(&base.join(LAST_OPEN_FILE), &LastOpen { paths });
    }
}

/// What was open when ted last closed and still exists. Blocking.
pub fn last_open() -> Vec<PathBuf> {
    config_dir()
        .and_then(|base| read::<LastOpen>(&base.join(LAST_OPEN_FILE)))
        .map(|last| last.paths)
        .unwrap_or_default()
        .into_iter()
        .filter(|path| path.exists())
        .collect()
}

fn session_path(base: &Path, folder: &Path) -> PathBuf {
    let hash = fnv1a(folder.as_os_str().as_encoded_bytes());
    base.join(SESSIONS_DIR).join(format!("{hash:016x}.toml"))
}

/// FNV-1a: the standard library's hasher may change between Rust versions, and these names must
/// not.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    let content = fs::read_to_string(path).ok()?;
    toml::from_str(&content)
        .inspect_err(|error| log::warn!("ignoring {}: {error}", path.display()))
        .ok()
}

/// Writes a temporary file and renames it, so a crash never leaves half a session.
fn write<T: Serialize>(path: &Path, value: &T) {
    let result = toml::to_string(value)
        .map_err(|error| error.to_string())
        .and_then(|text| {
            if let Some(dir) = path.parent() {
                fs::create_dir_all(dir).map_err(|error| error.to_string())?;
            }
            let temporary = path.with_extension(format!("{}.tmp", std::process::id()));
            fs::write(&temporary, text)
                .and_then(|()| fs::rename(&temporary, path))
                .map_err(|error| error.to_string())
        });
    if let Err(error) = result {
        log::warn!("cannot save {}: {error}", path.display());
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn list(branch: &str, files: &[&str]) -> TabList {
        TabList {
            branch: branch.to_string(),
            active: files.first().map(PathBuf::from),
            files: files.iter().map(PathBuf::from).collect(),
        }
    }

    #[test]
    fn each_branch_keeps_its_own_list_and_the_last_goes_first() {
        let mut session = FolderSession::default();
        assert!(session.record(list("main", &["/a", "/b"])));
        assert!(session.record(list("feature", &["/c"])));
        assert!(!session.record(list("feature", &["/c"])));
        assert_eq!(session.list("main"), Some(&list("main", &["/a", "/b"])));
        assert_eq!(session.lists[0].branch, "feature");
        assert!(session.record(list("main", &[])));
        assert_eq!(session.lists.len(), 2);
        assert_eq!(session.lists[0], list("main", &[]));
        assert_eq!(session.list("other"), None);
        for index in 0..60 {
            session.record(list(&format!("b{index}"), &[]));
        }
        assert_eq!(session.lists.len(), MAX_BRANCHES);
    }

    #[test]
    fn a_session_round_trips_and_a_broken_file_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let folder = Path::new("/home/me/ted");
        let path = session_path(dir.path(), folder);
        assert_eq!(read::<FolderSession>(&path), None);
        let mut session = FolderSession {
            folder: folder.to_path_buf(),
            lists: Vec::new(),
        };
        session.record(list("", &["/home/me/ted/a b.txt"]));
        session.record(list("feature/x", &[]));
        write(&path, &session);
        assert_eq!(read(&path), Some(session));
        // Nothing but the session is left behind.
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
        fs::write(&path, "lists = 3").unwrap();
        assert_eq!(read::<FolderSession>(&path), None);
    }

    #[test]
    fn the_file_name_of_a_folder_is_stable() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}
