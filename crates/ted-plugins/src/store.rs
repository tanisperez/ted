//! The folder of the installed plugins: one folder per plugin, named by its id. Names that start
//! with a dot are ted's own: what is being installed or removed, and the compiled modules.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use semver::Version;
use tempfile::TempDir;

use crate::{MANIFEST_FILE, Manifest, ManifestError, PluginId};

/// The most a manifest takes.
const MAX_MANIFEST: usize = 64 * 1024;

/// A plugin of the folder, by its manifest alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub id: PluginId,
    pub dir: PathBuf,
    /// Its manifest, or why this ted cannot load it.
    pub manifest: Result<Manifest, ManifestError>,
}

/// The plugins in the folder `plugins`, by id, for the version `ted` of ted. It reads one small
/// file for each and no module. Blocking.
pub fn installed(plugins: &Path, ted: &Version) -> Vec<Installed> {
    let entries = match fs::read_dir(plugins) {
        Ok(entries) => entries,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                log::warn!("cannot read the plugins folder: {error}");
            }
            return Vec::new();
        }
    };
    let mut found: Vec<Installed> = entries
        .flatten()
        .filter_map(|entry| {
            let id = PluginId::new(entry.file_name().to_str()?)?;
            let dir = entry.path();
            if !dir.is_dir() {
                return None;
            }
            let manifest = read_manifest(&dir, &id, ted);
            if let Err(error) = &manifest {
                log::warn!("plugin {id} cannot be loaded: {error}");
            }
            Some(Installed { id, dir, manifest })
        })
        .collect();
    found.sort_by(|a, b| a.id.cmp(&b.id));
    found
}

fn read_manifest(dir: &Path, id: &PluginId, ted: &Version) -> Result<Manifest, ManifestError> {
    let unreadable = |error: io::Error| ManifestError::Unreadable(error.to_string());
    let mut bytes = Vec::new();
    fs::File::open(dir.join(MANIFEST_FILE))
        .map_err(unreadable)?
        .take(MAX_MANIFEST as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(unreadable)?;
    let manifest = Manifest::parse(&manifest_text(&bytes)?, ted)?;
    if manifest.id != *id {
        return Err(ManifestError::Field {
            field: "id",
            problem: "is not the name of its folder",
        });
    }
    Ok(manifest)
}

pub(crate) fn manifest_text(bytes: &[u8]) -> Result<String, ManifestError> {
    if bytes.len() > MAX_MANIFEST {
        return Err(ManifestError::Unreadable("it is too big".into()));
    }
    String::from_utf8(bytes.to_vec())
        .map_err(|_| ManifestError::Unreadable("it is not UTF-8".into()))
}

/// Removes the plugin `id` from the folder `plugins`, with what it kept. Blocking.
pub fn remove(plugins: &Path, id: &PluginId) -> io::Result<()> {
    let trash = temporary(plugins)?;
    // Moved first, so a plugin is never left half removed.
    fs::rename(plugins.join(id.as_str()), trash.path().join(id.as_str()))?;
    if let Err(error) = crate::data::remove(plugins, id) {
        log::warn!("cannot remove what the plugin {id} kept: {error}");
    }
    log::info!("plugin {id} removed");
    trash.close()
}

/// A folder of ours inside `plugins`, so that moving to and from it is a rename.
pub(crate) fn temporary(plugins: &Path) -> io::Result<TempDir> {
    tempfile::Builder::new().prefix(".tmp-").tempdir_in(plugins)
}

/// Puts the folder `new` in `dir`. What `dir` had is removed, or put back if that fails.
pub(crate) fn replace(plugins: &Path, new: TempDir, dir: &Path) -> io::Result<()> {
    let old = temporary(plugins)?;
    let kept = old.path().join("old");
    let had = match fs::rename(dir, &kept) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    if let Err(error) = fs::rename(new.path(), dir) {
        if had && let Err(error) = fs::rename(&kept, dir) {
            // It is not lost: the folder stays, and only its name is wrong.
            log::error!("cannot restore {}: {error}", old.keep().display());
        }
        return Err(error);
    }
    // It is in its place now, so there is nothing left to remove.
    let _ = new.keep();
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const TED: Version = Version::new(2, 0, 0);

    fn add(plugins: &Path, folder: &str, id: &str, api: u32) {
        let dir = plugins.join(folder);
        fs::create_dir_all(&dir).unwrap();
        let text = format!(
            "id = \"{id}\"\nname = \"X\"\nversion = \"1.0.0\"\napi = {api}\n\
             description = \"x\"\nauthor = \"x\"\n"
        );
        fs::write(dir.join(MANIFEST_FILE), text).unwrap();
    }

    #[test]
    fn a_folder_that_does_not_exist_has_no_plugins() {
        let plugins = tempfile::tempdir().unwrap();
        assert!(installed(&plugins.path().join("none"), &TED).is_empty());
    }

    #[test]
    fn the_installed_ones_and_the_ones_that_cannot_be_loaded() {
        let plugins = tempfile::tempdir().unwrap();
        let root = plugins.path();
        add(root, "npm", "npm", 1);
        add(root, "jsp", "jsp", 1);
        add(root, "later", "later", 9);
        add(root, "moved", "other", 1);
        fs::create_dir(root.join("empty")).unwrap();
        add(root, ".tmp-abc", "npm", 1);
        fs::write(root.join("file"), "").unwrap();
        let found: Vec<(String, bool)> = installed(root, &TED)
            .into_iter()
            .map(|plugin| (plugin.id.to_string(), plugin.manifest.is_ok()))
            .collect();
        let expected = [
            ("empty", false),
            ("jsp", true),
            ("later", false),
            ("moved", false),
            ("npm", true),
        ];
        assert_eq!(found, expected.map(|(id, ok)| (id.to_string(), ok)));
    }

    #[test]
    fn removing_one() {
        let plugins = tempfile::tempdir().unwrap();
        add(plugins.path(), "npm", "npm", 1);
        let id = PluginId::new("npm").unwrap();
        remove(plugins.path(), &id).unwrap();
        assert_eq!(fs::read_dir(plugins.path()).unwrap().count(), 0);
        assert!(remove(plugins.path(), &id).is_err());
    }

    #[test]
    fn a_failed_replacement_puts_back_what_there_was() {
        let plugins = tempfile::tempdir().unwrap();
        add(plugins.path(), "npm", "npm", 1);
        let new = temporary(plugins.path()).unwrap();
        fs::remove_dir(new.path()).unwrap();
        let dir = plugins.path().join("npm");
        assert!(replace(plugins.path(), new, &dir).is_err());
        assert!(dir.join(MANIFEST_FILE).is_file());
        assert_eq!(fs::read_dir(plugins.path()).unwrap().count(), 1);
    }
}
