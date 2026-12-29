//! `.tedplugin`: a zip with the manifest, the module and the rest of the files of a plugin. It is
//! untrusted input: all of it is checked in memory before the first byte is written to disk.

use std::collections::HashSet;
use std::fs;
use std::io::{self, Cursor, Read};
use std::path::Path;

use semver::Version;
use thiserror::Error;
use zip::ZipArchive;
use zip::result::ZipError;

use crate::manifest::is_reserved;
use crate::store::{self, Installed};
use crate::{MANIFEST_FILE, MODULE_FILE, Manifest, ManifestError, ModuleError, Runtime};

/// The most a package takes, as it is.
pub(crate) const MAX_PACKAGE: u64 = 32 * 1024 * 1024;
/// The most its files take together.
const MAX_UNPACKED: u64 = 128 * 1024 * 1024;
/// The most files and folders it has.
const MAX_ENTRIES: usize = 1000;
/// The longest path inside it. Short enough for the limit of Windows.
const MAX_PATH: usize = 120;

/// Why a package is not accepted.
#[derive(Debug, Error)]
pub enum PackageError {
    #[error("cannot read the file: {0}")]
    Io(#[from] io::Error),
    #[error("it is not a ted plugin: {0}")]
    Zip(#[from] ZipError),
    #[error("it has no `{0}`")]
    Missing(&'static str),
    #[error("it takes more than ted accepts")]
    TooBig,
    #[error("`{0}` is not a valid path")]
    Path(String),
    #[error("`{0}` is a link")]
    Link(String),
    #[error("`{0}` is there twice")]
    Twice(String),
    #[error("its `{MANIFEST_FILE}` is not valid: {0}")]
    Manifest(#[from] ManifestError),
}

/// Why a package was not installed. What was installed before stays as it was.
#[derive(Debug, Error)]
pub enum InstallError {
    #[error("its module does not work: {0}")]
    Module(#[from] ModuleError),
    #[error("cannot write its files: {0}")]
    Io(#[from] io::Error),
}

/// A package read and checked, in memory, so what is installed is what was checked.
#[derive(Debug)]
pub struct Package {
    manifest: Manifest,
    module: Vec<u8>,
    /// The rest of the files by their path in the package, the manifest included.
    files: Vec<(String, Vec<u8>)>,
}

impl Package {
    /// Reads the package in `path` for the version `ted` of ted.
    pub fn open(path: &Path, ted: &Version) -> Result<Self, PackageError> {
        let mut bytes = Vec::new();
        fs::File::open(path)?
            .take(MAX_PACKAGE + 1)
            .read_to_end(&mut bytes)?;
        Self::read(&bytes, ted)
    }

    /// Reads a package already in memory, as a download whose hash was checked.
    pub fn read(bytes: &[u8], ted: &Version) -> Result<Self, PackageError> {
        Self::read_within(bytes, ted, MAX_UNPACKED)
    }

    fn read_within(bytes: &[u8], ted: &Version, most: u64) -> Result<Self, PackageError> {
        if bytes.len() as u64 > MAX_PACKAGE {
            return Err(PackageError::TooBig);
        }
        let mut archive = ZipArchive::new(Cursor::new(bytes))?;
        if archive.len() > MAX_ENTRIES {
            return Err(PackageError::TooBig);
        }
        // The library keeps one entry per name, so equal names are not seen below.
        if archive.has_duplicate_names() {
            return Err(PackageError::Twice("a file".into()));
        }
        let (mut seen, mut files, mut left) = (HashSet::new(), Vec::new(), most);
        for index in 0..archive.len() {
            let entry = archive.by_index(index)?;
            let name = entry.name()?.into_owned();
            if entry.is_symlink() {
                return Err(PackageError::Link(name));
            }
            let path = name.strip_suffix('/').unwrap_or(&name);
            if !is_safe(path) {
                return Err(PackageError::Path(name));
            }
            // Windows and macOS do not tell `Icon.svg` from `icon.svg`.
            if !seen.insert(path.to_lowercase()) {
                return Err(PackageError::Twice(name));
            }
            if entry.is_dir() {
                continue;
            }
            // Counted as it is read: the size an entry declares can be false.
            let mut content = Vec::new();
            entry.take(left + 1).read_to_end(&mut content)?;
            left = left
                .checked_sub(content.len() as u64)
                .ok_or(PackageError::TooBig)?;
            files.push((name, content));
        }
        let module = files
            .iter()
            .position(|(name, _)| name == MODULE_FILE)
            .map(|at| files.swap_remove(at).1);
        let manifest = files
            .iter()
            .find(|(name, _)| name == MANIFEST_FILE)
            .ok_or(PackageError::Missing(MANIFEST_FILE))?;
        let manifest = Manifest::parse(&store::manifest_text(&manifest.1)?, ted)?;
        Ok(Self {
            manifest,
            module: module.ok_or(PackageError::Missing(MODULE_FILE))?,
            files,
        })
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub(crate) fn module(&self) -> &[u8] {
        &self.module
    }

    /// Installs it in the folder `plugins`, in place of any other version. The module is compiled
    /// first, so its first use finds it in the cache of `runtime`, and one that does not work
    /// changes nothing. Blocking, and compiling may take a second.
    pub fn install(&self, plugins: &Path, runtime: &Runtime) -> Result<Installed, InstallError> {
        runtime.check(&self.module)?;
        fs::create_dir_all(plugins)?;
        let staging = store::temporary(plugins)?;
        fs::write(staging.path().join(MODULE_FILE), &self.module)?;
        for (name, content) in &self.files {
            let path = staging.path().join(name);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(path, content)?;
        }
        let dir = plugins.join(self.manifest.id.as_str());
        store::replace(plugins, staging, &dir)?;
        log::info!(
            "plugin {} {} installed",
            self.manifest.id,
            self.manifest.version
        );
        Ok(Installed {
            id: self.manifest.id.clone(),
            dir,
            manifest: Ok(self.manifest.clone()),
        })
    }
}

/// Whether `path` stays inside the folder it is unpacked in, and exists the same way on Linux,
/// Windows and macOS.
fn is_safe(path: &str) -> bool {
    path.len() <= MAX_PATH
        && path.split('/').all(|part| {
            !part.is_empty()
                // This also leaves out `.` and `..`.
                && !part.ends_with(['.', ' '])
                && !part.contains(|c: char| c.is_control() || r#"\:*?"<>|"#.contains(c))
                && !is_reserved(part)
        })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::io::Write;

    use pretty_assertions::assert_eq;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    use super::*;

    const MANIFEST: &str = "id = \"demo\"\nname = \"Demo\"\nversion = \"1.0.0\"\napi = 1\n\
                            description = \"A demo.\"\nauthor = \"ted\"\n";

    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in files {
            writer
                .start_file(*name, SimpleFileOptions::default())
                .unwrap();
            writer.write_all(content).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn read(bytes: &[u8]) -> Result<Package, PackageError> {
        Package::read(bytes, &Version::new(2, 0, 0))
    }

    /// A working package and one more file.
    fn with(name: &str) -> Result<Package, PackageError> {
        read(&zip(&[
            (MANIFEST_FILE, MANIFEST.as_bytes()),
            (MODULE_FILE, b"\0asm"),
            (name, b"x"),
        ]))
    }

    #[test]
    fn a_package() {
        let package = with("icons/demo.svg").unwrap();
        assert_eq!(package.manifest().id.as_str(), "demo");
        assert_eq!(package.module, b"\0asm");
        let mut names: Vec<_> = package
            .files
            .iter()
            .map(|(name, _)| name.as_str())
            .collect();
        names.sort_unstable();
        assert_eq!(names, ["icons/demo.svg", MANIFEST_FILE]);
    }

    #[test]
    fn what_it_must_have() {
        assert!(matches!(read(b"hello"), Err(PackageError::Zip(_))));
        assert!(matches!(read(b""), Err(PackageError::Zip(_))));
        assert!(matches!(
            read(&zip(&[(MODULE_FILE, b"")])),
            Err(PackageError::Missing(MANIFEST_FILE))
        ));
        assert!(matches!(
            read(&zip(&[(MANIFEST_FILE, MANIFEST.as_bytes())])),
            Err(PackageError::Missing(MODULE_FILE))
        ));
        assert!(matches!(
            read(&zip(&[(MANIFEST_FILE, b"id = 1"), (MODULE_FILE, b"")])),
            Err(PackageError::Manifest(_))
        ));
    }

    #[test]
    fn paths_out_of_its_folder_or_not_valid_everywhere() {
        for name in [
            "../evil",
            "a/../../evil",
            "/etc/passwd",
            "a//b",
            "./a",
            "a\\b",
            "..\\evil",
            "C:evil",
            "a.txt:stream",
            "nul",
            "icons/CON.svg",
            "a.",
            "a ",
            "a\nb",
        ] {
            assert!(!is_safe(name), "{name:?}");
        }
        assert!(!is_safe(&"a".repeat(MAX_PATH + 1)));
        for name in ["README.md", "icons/npm.svg", ".hidden", "queries/ñ.scm"] {
            assert!(is_safe(name), "{name:?}");
        }
        assert!(matches!(with("../evil"), Err(PackageError::Path(_))));
        assert!(matches!(with("/evil"), Err(PackageError::Path(_))));
    }

    #[test]
    fn a_link() {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        writer
            .add_symlink("icon.svg", "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
        let bytes = writer.finish().unwrap().into_inner();
        assert!(matches!(read(&bytes), Err(PackageError::Link(_))));
    }

    #[test]
    fn the_same_file_twice() {
        assert!(matches!(with("PLUGIN.toml"), Err(PackageError::Twice(_))));
        // The writer refuses equal names, so one is renamed in the bytes.
        let mut bytes = zip(&[("aaaa", b"1"), ("bbbb", b"2")]);
        while let Some(at) = bytes.windows(4).position(|window| window == b"bbbb") {
            bytes[at..at + 4].copy_from_slice(b"aaaa");
        }
        assert!(matches!(read(&bytes), Err(PackageError::Twice(_))));
    }

    #[test]
    fn sizes() {
        let zeros = vec![0; 100_000];
        let bytes = zip(&[
            (MANIFEST_FILE, MANIFEST.as_bytes()),
            (MODULE_FILE, b""),
            ("zeros", &zeros),
        ]);
        let ted = Version::new(2, 0, 0);
        assert!(bytes.len() < 2000);
        assert!(Package::read_within(&bytes, &ted, 101_000).is_ok());
        assert!(matches!(
            Package::read_within(&bytes, &ted, 100_000),
            Err(PackageError::TooBig)
        ));
        let names: Vec<String> = (0..=MAX_ENTRIES).map(|n| n.to_string()).collect();
        let many: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b""[..])).collect();
        assert!(matches!(read(&zip(&many)), Err(PackageError::TooBig)));
    }

    #[test]
    fn a_damaged_file() {
        let mut bytes = zip(&[(MANIFEST_FILE, MANIFEST.as_bytes()), (MODULE_FILE, b"")]);
        let at = 30 + MANIFEST_FILE.len() + 4;
        bytes[at] ^= 0xff;
        assert!(read(&bytes).is_err());
    }
}
