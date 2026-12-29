//! The in-app updater (#99), as Postino's: ted's [`SETUP`] for telaio-app's `Updater`, which runs
//! the checks, the downloads and the installs (`views/update.rs` holds the glue).
//!
//! The feature exists only in builds made with `TED_UPDATER=github` (the release CI sets it for
//! macOS, Windows and Linux) on a platform `telaio-update` knows. On Linux, a copy the install
//! script installed in a prefix the user can write (`~/.local` by default) downloads and installs
//! updates like macOS and Windows; the other manual installs (the tarball, the AppImage, a script
//! install under `/usr/local`) only announce new versions, and a package managed copy (deb, rpm,
//! Arch) shows nothing.

use telaio_app::update::UpdaterSetup;
use telaio_update::UpdaterConfig;

/// ted's updater: releases of `tanisperez/ted`, `TED_UPDATE_URL` to test an update between
/// pre-releases (`docs/releasing.md`).
pub const UPDATER: UpdaterConfig = UpdaterConfig {
    owner: "tanisperez",
    repo: "ted",
    app_name: "ted",
    dir_name: "ted",
    url_env: "TED_UPDATE_URL",
    version: env!("CARGO_PKG_VERSION"),
};

/// The command that installs ted on Linux and, run again, updates it. The same as on the
/// website.
pub const INSTALL_COMMAND: &str = "curl -fsSL https://ted.tanis.codes/install.sh | bash";

/// What ted tells telaio-app's `Updater`.
pub static SETUP: UpdaterSetup = UpdaterSetup {
    config: UPDATER,
    build_flag: option_env!("TED_UPDATER"),
    install_command: INSTALL_COMMAND,
};
