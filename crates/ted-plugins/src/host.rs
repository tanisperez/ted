//! The running plugins of the application: each one starts the first time something of it is used,
//! once, whatever it is.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use crate::{Installed, Limits, Plugin, PluginId, Runtime, Stopped};

/// Runs the plugins. Cheap to clone. Making one does nothing: the runtime comes with the first
/// plugin used.
#[derive(Debug, Clone)]
pub struct Host {
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    cache: PathBuf,
    runtime: OnceLock<Runtime>,
}

impl Host {
    /// A host for the plugins installed in the folder `plugins`.
    pub fn new(plugins: &Path) -> Self {
        Self {
            shared: Arc::new(Shared {
                cache: plugins.join(".compiled"),
                runtime: OnceLock::new(),
            }),
        }
    }

    /// The runtime, for installing. It starts a thread the first time.
    pub fn runtime(&self) -> &Runtime {
        self.shared
            .runtime
            .get_or_init(|| Runtime::new(&self.shared.cache))
    }

    /// The plugin `installed`, not started yet. Everything that uses it shares this value, and
    /// the plugin ends when the last one is dropped.
    pub(crate) fn plugin(&self, installed: &Installed) -> Arc<LazyPlugin> {
        Arc::new(LazyPlugin {
            host: self.clone(),
            id: installed.id.clone(),
            dir: installed.dir.clone(),
            plugin: OnceLock::new(),
        })
    }
}

/// A plugin that starts with its first message.
#[derive(Debug)]
pub(crate) struct LazyPlugin {
    host: Host,
    pub id: PluginId,
    dir: PathBuf,
    plugin: OnceLock<Plugin>,
}

impl LazyPlugin {
    /// Sends a message and waits for the answer. Never on the main thread.
    pub fn call_blocking(&self, message: Vec<u8>) -> Result<Vec<u8>, Stopped> {
        self.plugin
            .get_or_init(|| {
                self.host
                    .runtime()
                    .start(&self.id, &self.dir, Limits::default())
            })
            .call_blocking(message)
    }
}
