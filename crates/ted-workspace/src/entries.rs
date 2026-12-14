//! Creating, renaming and deleting files and folders from the explorer's menu (#153).

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

/// Why an entry was not created, renamed or deleted.
#[derive(Debug, thiserror::Error)]
pub enum EntryError {
    /// The name is empty, has a `..` or a root, or ends in a separator.
    #[error("invalid name")]
    InvalidName,
    /// Something with that name is already there.
    #[error("{0} already exists")]
    Exists(PathBuf),
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Trash(String),
}

/// Checks a name typed in the explorer: one or more plain components separated by `/` (a new
/// file may create the folders on its way), never `..`, a root or an empty part.
pub fn check_name(name: &str) -> Result<&Path, EntryError> {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.ends_with('/') || trimmed.ends_with('\\') {
        return Err(EntryError::InvalidName);
    }
    let path = Path::new(trimmed);
    if !path
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
    {
        return Err(EntryError::InvalidName);
    }
    Ok(path)
}

/// Creates the file (or the folder, when `folder`) `name` inside `dir`, with the folders `name`
/// passes through, and returns its path. An entry already there is an error.
pub fn create_entry(dir: &Path, name: &str, folder: bool) -> Result<PathBuf, EntryError> {
    let path = dir.join(check_name(name)?);
    if fs::symlink_metadata(&path).is_ok() {
        return Err(EntryError::Exists(path));
    }
    if folder {
        fs::create_dir_all(&path)?;
    } else {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
    }
    Ok(path)
}

/// Renames `from` to `name` in the same folder and returns the new path. `name` may not hold a
/// separator. An entry already there is an error, unless it is `from` itself with another case
/// on a case insensitive file system.
pub fn rename_entry(from: &Path, name: &str) -> Result<PathBuf, EntryError> {
    let checked = check_name(name)?;
    if checked.components().count() != 1 {
        return Err(EntryError::InvalidName);
    }
    let parent = from.parent().ok_or(EntryError::InvalidName)?;
    let to = parent.join(checked);
    if to == from {
        return Ok(to);
    }
    let same_entry = from.to_string_lossy().to_lowercase() == to.to_string_lossy().to_lowercase();
    if fs::symlink_metadata(&to).is_ok() && !same_entry {
        return Err(EntryError::Exists(to));
    }
    fs::rename(from, &to)?;
    Ok(to)
}

/// Moves `path` (a file or a folder) to the system trash.
pub fn move_to_trash(path: &Path) -> Result<(), EntryError> {
    trash::delete(path).map_err(|error| EntryError::Trash(error.to_string()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn names_with_dots_roots_or_empty_parts_are_refused() {
        for bad in ["", "  ", "../x", "a/../b", "/etc/x", "a/", "./a"] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
        for good in ["a.rs", "src/a.rs", ".gitignore", "a b"] {
            assert!(check_name(good).is_ok(), "{good:?}");
        }
    }

    #[test]
    fn creates_a_file_with_its_folders_and_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let file = create_entry(dir.path(), "src/deep/main.rs", false).unwrap();
        assert_eq!(file, dir.path().join("src/deep/main.rs"));
        assert_eq!(fs::read_to_string(&file).unwrap(), "");

        let folder = create_entry(dir.path(), "docs", true).unwrap();
        assert!(folder.is_dir());

        assert!(matches!(
            create_entry(dir.path(), "docs", false),
            Err(EntryError::Exists(_))
        ));
    }

    #[test]
    fn renames_in_place_and_refuses_a_clash() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        fs::write(&a, "a").unwrap();
        fs::write(dir.path().join("b.txt"), "b").unwrap();

        assert!(matches!(
            rename_entry(&a, "b.txt"),
            Err(EntryError::Exists(_))
        ));
        assert!(matches!(
            rename_entry(&a, "sub/c.txt"),
            Err(EntryError::InvalidName)
        ));
        let c = rename_entry(&a, "c.txt").unwrap();
        assert_eq!(fs::read_to_string(c).unwrap(), "a");
        assert!(!a.exists());
        assert_eq!(
            rename_entry(&dir.path().join("b.txt"), "b.txt").unwrap(),
            dir.path().join("b.txt")
        );
    }
}
