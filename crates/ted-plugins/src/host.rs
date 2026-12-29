//! The running plugins of the application: each one starts the first time something of it is used,
//! once, whatever it is.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use serde::Serialize;

use crate::data::{Store, Values};
use crate::{Installed, Limits, Plugin, PluginId, Runtime, Stopped};

/// Runs the plugins. Cheap to clone. Making one does nothing: the runtime comes with the first
/// plugin used.
#[derive(Debug, Clone)]
pub struct Host {
    shared: Arc<Shared>,
}

#[derive(Debug)]
struct Shared {
    plugins_dir: PathBuf,
    cache: PathBuf,
    runtime: OnceLock<Runtime>,
    /// The plugins in use, so what one adds, languages or panels, shares it.
    plugins: Mutex<HashMap<PluginId, Weak<LazyPlugin>>>,
    /// The language of ted.
    locale: Mutex<String>,
}

impl Host {
    /// A host for the plugins installed in the folder `plugins`.
    pub fn new(plugins: &Path) -> Self {
        Self {
            shared: Arc::new(Shared {
                plugins_dir: plugins.to_path_buf(),
                cache: plugins.join(".compiled"),
                runtime: OnceLock::new(),
                plugins: Mutex::default(),
                locale: Mutex::new("en".into()),
            }),
        }
    }

    /// The language of what the plugins say about a text, from their next answer.
    pub fn set_locale(&self, locale: &str) {
        let shared = &self.shared.locale;
        *shared.lock().unwrap_or_else(PoisonError::into_inner) = locale.to_string();
    }

    /// The runtime, for installing. It starts a thread the first time.
    pub fn runtime(&self) -> &Runtime {
        self.shared
            .runtime
            .get_or_init(|| Runtime::new(&self.shared.cache))
    }

    /// Lets go of the plugin `id`, whose files change: the next use of it starts another one, also
    /// if something still has this one.
    pub fn forget(&self, id: &PluginId) {
        let plugins = &self.shared.plugins;
        (plugins.lock().unwrap_or_else(PoisonError::into_inner)).remove(id);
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
            settings: Mutex::default(),
            store: Store::new(&self.shared.plugins_dir, &installed.id),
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
    /// The values of its settings, for when it starts.
    settings: Mutex<BTreeMap<String, String>>,
    pub store: Store,
}

/// What a plugin is told before anything else.
#[derive(Serialize)]
struct Start<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    settings: &'a BTreeMap<String, String>,
    data: Values,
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
                    let plugin = runtime.start(&self.id, &self.dir, Limits::default());
                    if let Some(start) = self.start_message() {
                        plugin.tell(start);
                    }
                    Arc::new(plugin)
                })
                .clone()
        };
        plugin.call_blocking(message)
    }

    /// The language of ted.
    pub fn locale(&self) -> String {
        let locale = &self.host.shared.locale;
        (locale.lock().unwrap_or_else(PoisonError::into_inner)).clone()
    }

    /// Its settings and what it keeps, if it has any.
    fn start_message(&self) -> Option<Vec<u8>> {
        let settings = self.settings.lock().unwrap_or_else(PoisonError::into_inner);
        let data = self.store.read(None);
        if settings.is_empty() && data.is_empty() {
            return None;
        }
        let start = Start {
            kind: "start",
            settings: &settings,
            data,
        };
        serde_json::to_vec(&start).ok()
    }

    /// The values of its settings from its next start. One running has to be told.
    pub fn set_settings(&self, values: BTreeMap<String, String>) {
        *self.settings.lock().unwrap_or_else(PoisonError::into_inner) = values;
    }

    /// Forgets the one running, or stopped: the next message starts it again.
    pub fn restart(&self) {
        *self.plugin.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::ManifestError;

    #[test]
    fn a_plugin_is_shared_until_its_files_change() {
        let host = Host::new(Path::new("/nowhere"));
        let installed = Installed {
            id: PluginId::new("demo").unwrap(),
            dir: "/nowhere/demo".into(),
            manifest: Err(ManifestError::Unreadable(String::new())),
        };
        let first = host.plugin(&installed);
        assert!(Arc::ptr_eq(&first, &host.plugin(&installed)));
        host.forget(&installed.id);
        assert!(!Arc::ptr_eq(&first, &host.plugin(&installed)));
    }
}
