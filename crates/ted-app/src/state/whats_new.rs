//! The What's new tab (#92): the release notes of the running version, embedded at build time
//! from `release-notes/X.Y.Z.md` (`build.rs`), the same file the GitHub release is created
//! from. It opens by itself once after an update, never on a first install nor on a pre-release
//! build. The rules and the view are telaio-app's
//! (`telaio_app::whats_new`); `views/whats_new.rs` opens the tab.

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/release_notes.rs"));
}

/// The release notes of this version, `None` when `release-notes/X.Y.Z.md` does not exist (a
/// development build before the notes are written).
pub const NOTES: Option<&str> = embedded::NOTES;

/// The running version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// When the tab opens by itself and which versions are recorded: telaio-app's, as Postino.
pub use telaio_app::whats_new::{LastSeen, opens_at_startup, records};
