//! The running plugins of the application: each one starts the first time something of it is used,
//! once, whatever it is.

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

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
    /// The plugins in use, so what one adds, languages or panels, shares it.
    plugins: Mutex<HashMap<PluginId, Weak<LazyPlugin>>>,
}

impl Host {
    /// A host for the plugins installed in the folder `plugins`.
    pub fn new(plugins: &Path) -> Self {
        Self {
            shared: Arc::new(Shared {
                cache: plugins.join(".compiled"),
                runtime: OnceLock::new(),
                plugins: Mutex::default(),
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
        let plugins = &self.shared.plugins;
        let mut plugins = plugins.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(plugin) = plugins.get(&installed.id).and_then(Weak::upgrade)
            && plugin.dir == installed.dir
        {
            return plugin;
        }
        let plugin = Arc::new(LazyPlugin {
            host: self.clone(),
            id: installed.id.clone(),
            dir: installed.dir.clone(),
            plugin: Mutex::default(),
        });
        plugins.insert(installed.id.clone(), Arc::downgrade(&plugin));
        plugin
    }
}

/// A plugin that starts with its first message.
pub(crate) struct LazyPlugin {
    host: Host,
    pub id: PluginId,
    dir: PathBuf,
    plugin: Mutex<Option<Arc<Plugin>>>,
}

impl fmt::Debug for LazyPlugin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LazyPlugin({})", self.id)
    }
}

impl LazyPlugin {
    /// Sends a message and waits for the answer. Never on the main thread.
    pub fn call_blocking(&self, message: Vec<u8>) -> Result<Vec<u8>, Stopped> {
        let plugin = {
            let mut plugin = self.plugin.lock().unwrap_or_else(PoisonError::into_inner);
            plugin
                .get_or_insert_with(|| {
                    let runtime = self.host.runtime();
                    Arc::new(runtime.start(&self.id, &self.dir, Limits::default()))
                })
                .clone()
        };
        plugin.call_blocking(message)
    }

    /// Forgets the one running, or stopped: the next message starts it again.
    pub fn restart(&self) {
        *self.plugin.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}
