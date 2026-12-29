//! The folders where the plugins may run programs (#227): the user is asked the first time in each
//! one. A folder is trusted alone, not the ones inside it. Stored in
//! `<config dir>/ted/trusted-folders.toml`, away from the folders, so none can trust itself.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::config::config_dir;

/// The file, relative to the config directory.
const TRUST_FILE: &str = "trusted-folders.toml";

#[derive(Debug, Default, Serialize, Deserialize)]
struct Trusted {
    #[serde(default)]
    folders: Vec<PathBuf>,
}

/// Whether the user trusts `folder`. Small and rare (once per program run), so it runs where it is
/// called.
pub fn is_trusted(folder: &Path) -> bool {
    config_dir().is_some_and(|base| is_trusted_at(&base, folder))
}

/// Trusts `folder` from now on. An error is only logged: it is asked again the next time.
pub fn trust(folder: &Path) {
    if let Some(base) = config_dir()
        && let Err(error) = trust_at(&base, folder)
    {
        log::warn!("cannot save {TRUST_FILE}: {error}");
    }
}

/// The same folder by another path, a link or `..`, is the same one.
fn real(folder: &Path) -> PathBuf {
    fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf())
}

fn read(base: &Path) -> Trusted {
    let Ok(content) = fs::read_to_string(base.join(TRUST_FILE)) else {
        return Trusted::default();
    };
    toml::from_str(&content).unwrap_or_else(|error| {
        log::warn!("ignoring {TRUST_FILE}: {error}");
        Trusted::default()
    })
}

fn is_trusted_at(base: &Path, folder: &Path) -> bool {
    read(base).folders.contains(&real(folder))
}

fn trust_at(base: &Path, folder: &Path) -> io::Result<()> {
    let mut trusted = read(base);
    trusted.folders.push(real(folder));
    let text = toml::to_string(&trusted).map_err(io::Error::other)?;
    fs::create_dir_all(base)?;
    fs::write(base.join(TRUST_FILE), text)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn each_folder_by_itself() {
        let tmp = tempfile::tempdir().unwrap();
        let (base, shop) = (tmp.path().join("config"), tmp.path().join("shop"));
        fs::create_dir_all(shop.join("web")).unwrap();
        assert!(!is_trusted_at(&base, &shop));
        trust_at(&base, &shop).unwrap();
        assert!(is_trusted_at(&base, &shop));
        assert!(is_trusted_at(&base, &shop.join("web/..")));
        assert!(!is_trusted_at(&base, &shop.join("web")));
        assert!(!is_trusted_at(&base, tmp.path()));
        fs::write(base.join(TRUST_FILE), "folders = 3").unwrap();
        assert!(!is_trusted_at(&base, &shop));
    }
}
