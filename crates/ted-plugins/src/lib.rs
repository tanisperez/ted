//! External plugins (#224): the `.tedplugin` package and its manifest, the plugins installed in a
//! folder, and the runtime that runs one as WebAssembly on its own thread. No gpui.
//!
//! Everything here may read files or compile, so nothing is meant for the main thread except
//! [`Plugin::call`], which only queues. See `docs/plugins.md` for the format and the protocol.

mod canvas;
mod catalog;
mod client;
mod data;
mod dev;
mod host;
mod http;
mod languages;
mod manifest;
mod options;
mod package;
mod panels;
mod runtime;
mod store;

pub use canvas::{Align, Canvas, Paint, Shape};
pub use catalog::{CatalogError, CatalogPlugin, DownloadError, NotOffered, Release, catalog};
pub use client::{
    ActiveFile, Answer, Folder, Message, Notice, NoticeKind, PluginClient, PluginError, TextEdit,
};
pub use data::{Changes, Values};
pub use dev::{DevError, DevPlugin, build, create};
pub use host::Host;
pub use http::{Method, Request, RequestError, Requests, Response};
pub use languages::add_languages;
pub use manifest::{
    API_VERSION, CommandManifest, EditorAccess, Icon, LanguageIcon, LanguageManifest, Manifest,
    ManifestError, PanelManifest, Permissions, PluginId, SuggestedKeys,
};
pub use options::{OptionKind, OptionManifest, option_values};
pub use package::{InstallError, Package, PackageError};
pub use panels::{
    Action, Badge, BarItem, Cell, Column, Control, Empty, Item, Order, PanelContent, Place,
    PluginCommand, PluginPanel, Row, RowButton, Run, Table, TableRow, Tone, commands, panels,
    visible_rows,
};
pub use runtime::{Limits, ModuleError, Plugin, Runtime, Stopped};
pub use semver::Version;
pub use store::{Installed, installed, remove};

/// The manifest, at the root of a package.
const MANIFEST_FILE: &str = "plugin.toml";
/// The WebAssembly module, at the root of a package.
const MODULE_FILE: &str = "plugin.wasm";
