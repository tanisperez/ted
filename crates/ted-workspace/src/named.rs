//! The files of a folder with certain names, for the plugins (#226): every `package.json`, say.

use std::fs;
use std::path::{Path, PathBuf};

use crate::{ExplorerFilter, index_files};

/// The most files found.
const MAX_FOUND: usize = 500;
/// The most files looked at.
const MAX_INDEXED: usize = 1_000_000;
/// Larger ones are left out.
const MAX_FILE_BYTES: u64 = 1024 * 1024;
/// All of them together.
const MAX_BYTES: usize = 16 * 1024 * 1024;
/// Packages of others: they are many, and none is of the project.
const DEPENDENCIES: &str = "node_modules";

/// The files of a folder with some names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedFiles {
    root: PathBuf,
    names: Vec<String>,
    /// The folders with one of them, from the root and with `/`, and always the root itself.
    dirs: Vec<String>,
}

impl NamedFiles {
    /// Looks for `names` in the whole of `root`, without what the explorer hides (`excludes`, the
    /// `.gitignore`s). Blocking, and slow in a big folder.
    pub fn find(root: &Path, excludes: &[String], names: &[String]) -> Self {
        let mut excludes = excludes.to_vec();
        excludes.push(DEPENDENCIES.into());
        let mut dirs = vec![String::new()];
        if !names.is_empty() {
            let index = index_files(&ExplorerFilter::new(root, &excludes), root, MAX_INDEXED);
            let mut found = 0;
            for at in 0..index.len() {
                let path = index.get(at);
                let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
                if names.iter().any(|wanted| wanted == name) {
                    if !dirs.iter().any(|other| other == dir) {
                        dirs.push(dir.to_string());
                    }
                    found += 1;
                    if found == MAX_FOUND {
                        log::info!("more than {MAX_FOUND} files for a plugin, the rest are left");
                        break;
                    }
                }
            }
        }
        Self {
            root: root.to_path_buf(),
            names: names.to_vec(),
            dirs,
        }
    }

    /// The folders to watch: a change in them may change [`NamedFiles::read`].
    pub fn dirs(&self) -> impl Iterator<Item = PathBuf> {
        self.dirs.iter().map(|dir| match dir.is_empty() {
            true => self.root.clone(),
            false => self.root.join(dir),
        })
    }

    /// The path of each file, from the root and with `/`, and its text. The ones of the root go
    /// first. Blocking.
    pub fn read(&self) -> Vec<(String, String)> {
        let mut files = Vec::new();
        let mut bytes = 0;
        for dir in &self.dirs {
            for name in &self.names {
                let path = match dir.is_empty() {
                    true => name.clone(),
                    false => format!("{dir}/{name}"),
                };
                if self.has_alike(name) && !is_named(&self.root.join(dir), name) {
                    continue;
                }
                let Some(text) = read(&self.root.join(&path)) else {
                    continue;
                };
                bytes += text.len();
                if bytes > MAX_BYTES {
                    log::warn!("the files for a plugin are too big, the rest are left");
                    return files;
                }
                files.push((path, text));
            }
        }
        files
    }

    /// Whether another name only differs in its case, as `Makefile` and `makefile`.
    fn has_alike(&self, name: &str) -> bool {
        (self.names.iter()).any(|other| other != name && other.eq_ignore_ascii_case(name))
    }
}

/// Whether `dir` has a file with that very name. Windows and macOS open `Makefile` as `makefile`
/// too, and the same file would come twice.
fn is_named(dir: &Path, name: &str) -> bool {
    fs::read_dir(dir).is_ok_and(|entries| entries.flatten().any(|entry| entry.file_name() == name))
}

fn read(path: &Path) -> Option<String> {
    let file = fs::metadata(path).ok()?;
    if !file.is_file() || file.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_ones_of_the_project() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for (path, text) in [
            ("package.json", "root"),
            ("a/readme.md", ""),
            ("a/b/package.json", "b"),
            ("node_modules/x/package.json", "x"),
            ("a/node_modules/y/package.json", "y"),
            ("dist/package.json", "dist"),
            (".gitignore", "dist\n"),
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let files = NamedFiles::find(root, &[], &["package.json".into()]);
        let pair = |path: &str, text: &str| (path.to_string(), text.to_string());
        assert_eq!(
            files.read(),
            [pair("package.json", "root"), pair("a/b/package.json", "b")]
        );
        assert_eq!(
            files.dirs().collect::<Vec<_>>(),
            [root.to_path_buf(), root.join("a/b")]
        );
        // One that goes and comes back.
        fs::remove_file(root.join("a/b/package.json")).unwrap();
        assert_eq!(files.read().len(), 1);
        fs::write(root.join("a/b/package.json"), "again").unwrap();
        assert_eq!(files.read()[1].1, "again");
    }

    #[test]
    fn names_that_differ_in_their_case() {
        let tmp = tempfile::tempdir().unwrap();
        let names = ["Makefile".into(), "makefile".into()];
        fs::write(tmp.path().join("makefile"), "a:").unwrap();
        let files = NamedFiles::find(tmp.path(), &[], &names);
        // Once, and with its own name, also where the case does not count.
        assert_eq!(files.read(), [("makefile".to_string(), "a:".to_string())]);
    }

    #[test]
    fn a_folder_with_none_gets_its_first_one() {
        let tmp = tempfile::tempdir().unwrap();
        let files = NamedFiles::find(tmp.path(), &[], &["package.json".into()]);
        assert!(files.read().is_empty());
        fs::write(tmp.path().join("package.json"), "{}").unwrap();
        assert_eq!(files.read().len(), 1);
    }
}
