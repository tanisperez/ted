//! What the author of a plugin needs (#235): a folder to start from, its package, and the plugin of a
//! folder loaded without installing it.

use std::fs;
use std::io::{self, Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

use semver::Version;
use thiserror::Error;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

use crate::{
    InstallError, Installed, MANIFEST_FILE, MODULE_FILE, ModuleError, Package, PackageError,
    PluginId, Runtime,
};

/// The target of Rust a plugin is built for.
const TARGET: &str = "wasm32-unknown-unknown";
/// The files of a plugin that go in its package as they are.
const ASSETS: &str = "assets";
/// Where the plugins loaded from their folder are, in the folder of the installed ones.
const DEV_DIR: &str = ".dev";
const REPOSITORY: &str = "https://github.com/tanisperez/ted";

/// `plugins/template`, whose names are the ones to change.
const TEMPLATE: [(&str, &str); 5] = [
    (
        "plugin.toml",
        include_str!("../../../plugins/template/plugin.toml"),
    ),
    (
        "Cargo.toml",
        include_str!("../../../plugins/template/Cargo.toml"),
    ),
    (
        "README.md",
        include_str!("../../../plugins/template/README.md"),
    ),
    (
        ".gitignore",
        include_str!("../../../plugins/template/gitignore"),
    ),
    (
        "src/lib.rs",
        include_str!("../../../plugins/template/src/lib.rs"),
    ),
];
/// The API in the template, which is in this repository.
const TEMPLATE_API: &str = "{ path = \"../api\" }";

/// Why a plugin was not made or built. For its author, in English.
#[derive(Debug, Error)]
pub enum DevError {
    #[error("`{0}` cannot be the id of a plugin: use a-z, 0-9 and dashes, starting with a letter")]
    Id(String),
    #[error("{} is not empty", .0.display())]
    NotEmpty(PathBuf),
    #[error("cannot use {}: {error}", path.display())]
    File { path: PathBuf, error: io::Error },
    #[error("cannot run cargo: {0}. Rust is at https://rustup.rs")]
    Cargo(io::Error),
    #[error("cargo could not build it. It needs the target: rustup target add {TARGET}")]
    Build,
    #[error("Cargo.toml has no package name")]
    Name,
    #[error("it is not built yet: there is no {}", .0.display())]
    NotBuilt(PathBuf),
    #[error("{0}")]
    Package(#[from] PackageError),
    #[error("its module does not work: {0}")]
    Module(#[from] ModuleError),
    #[error("{0}")]
    Install(#[from] InstallError),
}

fn at(path: &Path) -> impl FnOnce(io::Error) -> DevError {
    let path = path.to_path_buf();
    move |error| DevError::File { path, error }
}

/// Makes a plugin that works in the folder `dir`, new or empty, whose name is its id. `ted` is this
/// version, for the one of the API.
pub fn create(dir: &Path, ted: &Version) -> Result<PluginId, DevError> {
    fs::create_dir_all(dir).map_err(at(dir))?;
    // The name of `.` too.
    let dir = fs::canonicalize(dir).map_err(at(dir))?;
    let name = dir.file_name().unwrap_or_default().to_string_lossy();
    let id = PluginId::new(&name).ok_or_else(|| DevError::Id(name.clone().into_owned()))?;
    if fs::read_dir(&dir).map_err(at(&dir))?.next().is_some() {
        return Err(DevError::NotEmpty(dir));
    }
    // Between two releases there is no tag with this API.
    let version = match ted.pre.is_empty() {
        true => format!("tag = \"v{ted}\""),
        false => "branch = \"main\"".into(),
    };
    let api = format!("{{ git = \"{REPOSITORY}\", {version} }}");
    let words = id.as_str().replace('-', " ");
    let title = words[..1].to_uppercase() + &words[1..];
    let name: String = (id.as_str().split('-'))
        .map(|word| word[..1].to_uppercase() + &word[1..])
        .collect();
    for (path, text) in TEMPLATE {
        let path = dir.join(path);
        let text = text
            .replace(TEMPLATE_API, &api)
            .replace("my-plugin", id.as_str())
            .replace("My plugin", &title)
            .replace("MyPlugin", &name);
        fs::create_dir_all(path.parent().unwrap_or(&dir)).map_err(at(&path))?;
        fs::write(&path, text).map_err(at(&path))?;
    }
    Ok(id)
}

/// Builds the plugin of the folder `dir`, with cargo if it is in Rust, and gives its package, which
/// is in its `target` folder. What cargo says goes to the terminal.
pub fn build(dir: &Path, ted: &Version) -> Result<PathBuf, DevError> {
    if dir.join("Cargo.toml").is_file() {
        let status = Command::new("cargo")
            .args(["build", "--release", "--target", TARGET])
            // Where it is looked for, whatever the settings of the user say.
            .args(["--target-dir", "target"])
            .current_dir(dir)
            .status()
            .map_err(DevError::Cargo)?;
        if !status.success() {
            return Err(DevError::Build);
        }
    }
    let bytes = pack(dir)?;
    let package = Package::read(&bytes, ted)?;
    let target = dir.join("target");
    fs::create_dir_all(&target).map_err(at(&target))?;
    let cache = tempfile::tempdir_in(&target).map_err(at(&target))?;
    Runtime::new(&fs::canonicalize(cache.path()).map_err(at(cache.path()))?)
        .check(package.module())?;
    let manifest = package.manifest();
    let path = target.join(format!("{}-{}.tedplugin", manifest.id, manifest.version));
    fs::write(&path, bytes).map_err(at(&path))?;
    Ok(path)
}

/// Where the module of the plugin of `dir` is: `plugin.wasm`, or what cargo builds.
fn module_path(dir: &Path) -> Result<PathBuf, DevError> {
    let cargo = dir.join("Cargo.toml");
    let module = dir.join(MODULE_FILE);
    if module.is_file() || !cargo.is_file() {
        return Ok(module);
    }
    let text = fs::read_to_string(&cargo).map_err(at(&cargo))?;
    let table: toml::Table = text.parse().map_err(|_| DevError::Name)?;
    let name = (table.get("package"))
        .and_then(|package| package.get("name"))
        .and_then(toml::Value::as_str)
        .ok_or(DevError::Name)?;
    let file = format!("{}.wasm", name.replace('-', "_"));
    Ok(dir.join("target").join(TARGET).join("release").join(file))
}

/// The files of the plugin of `dir`, by their path in the package.
fn files(dir: &Path) -> Result<Vec<(String, PathBuf)>, DevError> {
    fn add(dir: &Path, prefix: &str, files: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            match entry.path().is_dir() {
                true => add(&entry.path(), &format!("{name}/"), files)?,
                false => files.push((name, entry.path())),
            }
        }
        Ok(())
    }
    let mut files = Vec::new();
    let assets = dir.join(ASSETS);
    if assets.is_dir() {
        add(&assets, "", &mut files).map_err(at(&assets))?;
        files.sort();
    }
    let module = module_path(dir)?;
    if !module.is_file() {
        return Err(DevError::NotBuilt(module));
    }
    files.push((MANIFEST_FILE.into(), dir.join(MANIFEST_FILE)));
    files.push((MODULE_FILE.into(), module));
    Ok(files)
}

fn pack(dir: &Path) -> Result<Vec<u8>, DevError> {
    // A fixed date: the same files make the same package.
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(DateTime::default());
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, path) in files(dir)? {
        let content = fs::read(&path).map_err(at(&path))?;
        (writer.start_file(name, options)).map_err(PackageError::from)?;
        writer.write_all(&content).map_err(at(&path))?;
    }
    Ok(writer.finish().map_err(PackageError::from)?.into_inner())
}

/// The plugin of a folder, for its author.
#[derive(Debug)]
pub struct DevPlugin {
    dir: PathBuf,
    /// When its files changed, the last time they were looked at.
    seen: Option<Vec<(PathBuf, SystemTime, u64)>>,
    /// Whether they were loaded as they were then.
    loaded: bool,
}

impl DevPlugin {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            seen: None,
            loaded: true,
        }
    }

    /// Whether to load it: its files have changed and are not changing any more, so it is never one
    /// that is being built. To be asked every moment. Blocking.
    pub fn changed(&mut self) -> bool {
        let seen = files(&self.dir).and_then(|files| {
            let stamp = |path: PathBuf| {
                let data = fs::metadata(&path).map_err(at(&path))?;
                let modified = data.modified().map_err(at(&path))?;
                Ok((path, modified, data.len()))
            };
            files.into_iter().map(|(_, path)| stamp(path)).collect()
        });
        // Without its files there is nothing to load yet: that is the first thing to say.
        let seen: Vec<_> = seen.unwrap_or_default();
        if self.seen.as_ref() != Some(&seen) {
            self.seen = Some(seen);
            self.loaded = false;
            return false;
        }
        !std::mem::replace(&mut self.loaded, true)
    }

    /// Puts it beside the ones installed in the folder `plugins`, not in place of any. Blocking.
    pub fn load(
        &self,
        plugins: &Path,
        ted: &Version,
        runtime: &Runtime,
    ) -> Result<Installed, DevError> {
        let package = Package::read(&pack(&self.dir)?, ted)?;
        Ok(package.install(&plugins.join(DEV_DIR), runtime)?)
    }
}

/// Whether the plugin in `dir` was loaded from the folder of its author.
pub(crate) fn is_dev(dir: &Path) -> bool {
    dir.parent().is_some_and(|parent| parent.ends_with(DEV_DIR))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{Manifest, installed};

    const TED: Version = Version::new(2, 0, 0);
    const MODULE: &str = r#"(module (memory (export "memory") 1)
        (func (export "ted_alloc") (param i32) (result i32) i32.const 0)
        (func (export "ted_handle") (param i32 i32) (result i64) i64.const 0))"#;

    #[test]
    fn a_new_plugin_has_its_names() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("shop-orders");
        assert_eq!(create(&dir, &TED).unwrap().as_str(), "shop-orders");
        let read = |file: &str| fs::read_to_string(dir.join(file)).unwrap();
        let manifest = Manifest::parse(&read("plugin.toml"), &TED).unwrap();
        assert_eq!(manifest.name, "Shop orders");
        let cargo = read("Cargo.toml");
        assert!(cargo.contains("name = \"shop-orders\""));
        assert!(cargo.contains("ted\", tag = \"v2.0.0\" }"), "{cargo}");
        assert!(read("src/lib.rs").contains("struct ShopOrders;"));
        for (file, _) in TEMPLATE {
            let text = read(file).to_lowercase();
            for name in ["my-plugin", "my plugin", "myplugin", "../api"] {
                assert!(!text.contains(name), "{file} has {name}");
            }
        }
        // Never over something.
        assert!(matches!(create(&dir, &TED), Err(DevError::NotEmpty(_))));
        let wrong = root.path().join("Shop Orders");
        assert!(matches!(create(&wrong, &TED), Err(DevError::Id(_))));

        let dev = root.path().join("next");
        create(&dev, &Version::parse("2.1.0-dev").unwrap()).unwrap();
        let cargo = fs::read_to_string(dev.join("Cargo.toml")).unwrap();
        assert!(cargo.contains("branch = \"main\""));
    }

    #[test]
    fn the_plugin_of_a_folder() {
        let root = tempfile::tempdir().unwrap();
        let (dir, plugins) = (root.path().join("demo"), root.path().join("plugins"));
        create(&dir, &TED).unwrap();
        let runtime = Runtime::new(&root.path().join("cache"));
        let mut plugin = DevPlugin::new(dir.clone());
        // It says once that it is not built.
        assert_eq!([plugin.changed(), plugin.changed()], [false, true]);
        assert!(!plugin.changed());
        let load = |plugin: &DevPlugin| plugin.load(&plugins, &TED, &runtime);
        assert!(matches!(load(&plugin), Err(DevError::NotBuilt(_))));

        let built = module_path(&dir).unwrap();
        fs::create_dir_all(built.parent().unwrap()).unwrap();
        fs::write(&built, wat::parse_str(MODULE).unwrap()).unwrap();
        fs::create_dir_all(dir.join("assets/icons")).unwrap();
        fs::write(dir.join("assets/icons/a.svg"), "<svg/>").unwrap();
        assert_eq!([plugin.changed(), plugin.changed()], [false, true]);
        let loaded = load(&plugin).unwrap();
        assert_eq!(loaded.id.as_str(), "demo");
        assert!(is_dev(&loaded.dir));
        assert!(loaded.dir.join("icons/a.svg").is_file());
        // It is not one of the installed.
        assert_eq!(installed(&plugins, &TED), []);
        assert!(!is_dev(&plugins.join("demo")));
        assert!(!plugin.changed());

        fs::write(dir.join("plugin.toml"), "id = 3").unwrap();
        assert_eq!([plugin.changed(), plugin.changed()], [false, true]);
        assert!(matches!(load(&plugin), Err(DevError::Package(_))));
    }

    #[test]
    fn one_that_is_not_in_rust() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("demo");
        create(&dir, &TED).unwrap();
        fs::remove_file(dir.join("Cargo.toml")).unwrap();
        assert!(matches!(build(&dir, &TED), Err(DevError::NotBuilt(_))));
        fs::write(dir.join(MODULE_FILE), wat::parse_str("(module)").unwrap()).unwrap();
        assert!(matches!(build(&dir, &TED), Err(DevError::Module(_))));
        fs::write(dir.join(MODULE_FILE), wat::parse_str(MODULE).unwrap()).unwrap();
        let package = build(&dir, &TED).unwrap();
        assert!(package.ends_with("target/demo-0.1.0.tedplugin"));
        let first = fs::read(&package).unwrap();
        build(&dir, &TED).unwrap();
        assert!(first == fs::read(&package).unwrap(), "the same package");
    }
}
