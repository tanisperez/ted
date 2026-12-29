//! The small store of a plugin (#246): keys and values it keeps, for itself or for a folder. It is
//! in the folder of the plugins, apart from the one of the plugin, so an update keeps it and
//! removing the plugin takes it away.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

use crate::PluginId;

/// Where the stores are, in the folder of the plugins.
const DATA_DIR: &str = ".data";
/// The most a store takes, in bytes of its keys and values.
const MAX_STORE: usize = 1024 * 1024;

/// What a plugin keeps.
pub type Values = BTreeMap<String, String>;
/// What it changes of it. With `None` the key goes.
pub type Changes = BTreeMap<String, Option<String>>;

#[derive(Debug)]
pub(crate) struct Store {
    dir: PathBuf,
    /// One change at a time.
    writing: Mutex<()>,
}

/// A store as written.
#[derive(Default, Serialize, Deserialize)]
struct File {
    /// The folder it is for, if it is for one.
    folder: Option<PathBuf>,
    values: Values,
}

/// The folder with what the plugin `id` keeps.
fn data_dir(plugins: &Path, id: &PluginId) -> PathBuf {
    plugins.join(DATA_DIR).join(id.as_str())
}

/// Takes away what the plugin `id` kept.
pub(crate) fn remove(plugins: &Path, id: &PluginId) -> io::Result<()> {
    match fs::remove_dir_all(data_dir(plugins, id)) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

impl Store {
    pub fn new(plugins: &Path, id: &PluginId) -> Self {
        Self {
            dir: data_dir(plugins, id),
            writing: Mutex::default(),
        }
    }

    /// What the plugin keeps for `folder`, or for itself. Blocking.
    pub fn read(&self, folder: Option<&Path>) -> Values {
        let path = self.path(folder);
        let text = match fs::read(&path) {
            Ok(text) => text,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    log::warn!("cannot read {}: {error}", path.display());
                }
                return Values::new();
            }
        };
        match serde_json::from_slice::<File>(&text) {
            Ok(file) if file.folder.as_deref() == folder => file.values,
            Ok(_) => Values::new(),
            Err(error) => {
                log::warn!("{} is not valid: {error}", path.display());
                Values::new()
            }
        }
    }

    /// Makes `changes`, all or none. Blocking.
    pub fn write(&self, folder: Option<&Path>, changes: Changes) -> io::Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        let _writing = self.writing.lock().unwrap_or_else(PoisonError::into_inner);
        // Read again: another window of ted may have written.
        let mut values = self.read(folder);
        for (key, value) in changes {
            match value {
                Some(value) => values.insert(key, value),
                None => values.remove(&key),
            };
        }
        let size: usize = (values.iter())
            .map(|(key, value)| key.len() + value.len())
            .sum();
        if size > MAX_STORE {
            return Err(io::Error::other("it keeps more than 1 MB"));
        }
        let file = File {
            folder: folder.map(Path::to_path_buf),
            values,
        };
        fs::create_dir_all(&self.dir)?;
        let mut new = tempfile::NamedTempFile::new_in(&self.dir)?;
        serde_json::to_writer(&mut new, &file)?;
        new.flush()?;
        new.persist(self.path(folder))?;
        Ok(())
    }

    fn path(&self, folder: Option<&Path>) -> PathBuf {
        let name = match folder {
            Some(folder) => format!("{:016x}.json", hash(folder.as_os_str().as_encoded_bytes())),
            None => "plugin.json".to_string(),
        };
        self.dir.join(name)
    }
}

/// FNV-1a: the same in every version, and what the file says of its folder is checked.
fn hash(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn change(key: &str, value: Option<&str>) -> Changes {
        Changes::from([(key.to_string(), value.map(str::to_string))])
    }

    #[test]
    fn each_folder_has_its_own() {
        let plugins = tempfile::tempdir().unwrap();
        let id = PluginId::new("orders").unwrap();
        let store = Store::new(plugins.path(), &id);
        let shop = Path::new("/shop");
        assert_eq!(store.read(None), Values::new());
        store.write(None, change("a", Some("1"))).unwrap();
        store.write(None, change("b", Some("ñ"))).unwrap();
        store.write(Some(shop), change("a", Some("2"))).unwrap();
        // As another ted sees it.
        let other = Store::new(plugins.path(), &id);
        let text = |values: Values| format!("{values:?}");
        assert_eq!(text(other.read(None)), r#"{"a": "1", "b": "ñ"}"#);
        assert_eq!(text(other.read(Some(shop))), r#"{"a": "2"}"#);
        assert_eq!(text(other.read(Some(Path::new("/x")))), "{}");
        store.write(None, change("a", None)).unwrap();
        assert_eq!(text(other.read(None)), r#"{"b": "ñ"}"#);
        remove(plugins.path(), &id).unwrap();
        remove(plugins.path(), &id).unwrap();
        assert_eq!(text(other.read(None)), "{}");
    }

    #[test]
    fn too_much_changes_nothing() {
        let plugins = tempfile::tempdir().unwrap();
        let store = Store::new(plugins.path(), &PluginId::new("orders").unwrap());
        store.write(None, change("a", Some("1"))).unwrap();
        let big = "x".repeat(MAX_STORE);
        assert!(store.write(None, change("b", Some(&big))).is_err());
        assert_eq!(store.read(None).len(), 1);
    }

    #[test]
    fn a_broken_file_is_an_empty_store() {
        let plugins = tempfile::tempdir().unwrap();
        let store = Store::new(plugins.path(), &PluginId::new("orders").unwrap());
        store.write(None, change("a", Some("1"))).unwrap();
        fs::write(store.path(None), "{").unwrap();
        assert_eq!(store.read(None), Values::new());
        store.write(None, change("a", Some("2"))).unwrap();
        assert_eq!(store.read(None).len(), 1);
    }
}
