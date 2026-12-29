//! External plugins (#224): the `.tedplugin` package and its manifest, the plugins installed in a
//! folder, and the runtime that runs one as WebAssembly on its own thread. No gpui.
//!
//! Everything here may read files or compile, so nothing is meant for the main thread except
//! [`Plugin::call`], which only queues. See `docs/plugins.md` for the format and the protocol.

mod client;
mod host;
mod http;
mod languages;
mod manifest;
mod package;
mod panels;
mod runtime;
mod store;

pub use client::{Answer, Folder, Message, PluginClient, PluginError};
pub use host::Host;
pub use http::{Method, Request, RequestError, Requests, Response};
pub use languages::add_languages;
pub use manifest::{
    API_VERSION, Icon, LanguageIcon, LanguageManifest, Manifest, ManifestError, PanelKeys,
    PanelManifest, Permissions, PluginId,
};
pub use package::{InstallError, Package, PackageError};
pub use panels::{Action, Empty, PanelContent, PluginPanel, Row, Run, panels};
pub use runtime::{Limits, ModuleError, Plugin, Runtime, Stopped};
pub use semver::Version;
pub use store::{Installed, installed, remove};

/// The manifest, at the root of a package.
const MANIFEST_FILE: &str = "plugin.toml";
/// The WebAssembly module, at the root of a package.
const MODULE_FILE: &str = "plugin.wasm";
