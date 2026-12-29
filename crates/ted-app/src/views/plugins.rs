//! The external plugins (`ted-plugins`): what the installed ones add to ted. A plugin does not run
//! until something of it is used.

use gpui_kit::*;
use ted_plugins::{Host, Installed, LanguageIcon, PluginPanel, add_languages, installed, panels};

use super::plugin_panel::PanelSlot;
use super::root::AppView;
use crate::state::config::config_dir;
use crate::state::keymap::{PanelCommand, set_plugin_commands};
use crate::state::whats_new::VERSION;
use ted_ui::{FileKind, set_added_kinds};

/// The folder of the plugins, in the config directory.
const PLUGINS_DIR: &str = "plugins";

impl AppView {
    /// Reads the manifests of the installed plugins in the background and adds their languages
    /// and panels. The files open by then take theirs.
    pub(crate) fn load_plugins(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = config_dir().map(|dir| dir.join(PLUGINS_DIR)) else {
            return;
        };
        let load = cx.background_spawn(async move {
            let version = VERSION.parse().ok()?;
            let plugins = installed(&dir, &version);
            let host = Host::new(&dir);
            let languages: Vec<_> = plugins
                .iter()
                .flat_map(|plugin| add_languages(&host, plugin))
                .collect();
            set_added_kinds(plugins.iter().flat_map(file_kinds).collect());
            let panels: Vec<_> = (plugins.iter())
                .flat_map(|plugin| panels(&host, plugin))
                .collect();
            Some((!languages.is_empty(), panels))
        });
        cx.spawn(async move |this, cx| {
            let Some((languages, panels)) = load.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                if languages {
                    view.plugin_languages_changed(cx);
                }
                if !panels.is_empty() {
                    view.add_plugin_panels(panels, cx);
                }
            });
        })
        .detach();
    }

    /// Puts `panels` in the status bar and in the keymap.
    fn add_plugin_panels(&mut self, panels: Vec<PluginPanel>, cx: &mut Context<Self>) {
        let commands = panels.iter().map(|panel| {
            let keys = &panel.manifest.keys;
            PanelCommand {
                id: panel.key(),
                plugin: panel.plugin.name.clone(),
                title: panel.manifest.title.clone(),
                keys: match cfg!(target_os = "macos") {
                    true => keys.mac.clone(),
                    false => keys.default.clone(),
                },
            }
        });
        set_plugin_commands(commands.collect());
        let slot = |source| PanelSlot { source, view: None };
        self.plugin_panels = panels.into_iter().map(slot).collect();
        self.apply_keymap_change(cx);
    }

    /// The languages of the plugins changed: the settings, go to definition and the open files
    /// follow.
    fn plugin_languages_changed(&mut self, cx: &mut Context<Self>) {
        self.settings.languages.languages_changed();
        super::languages::set_language_defaults(&self.settings, cx);
        self.definitions
            .update(cx, |definitions, _| definitions.update_resolutions());
        self.detect_languages_again(cx);
        // The icons of the explorer and the tabs.
        cx.notify();
    }
}

/// The files of the languages of `plugin`, with the kind of their icon.
fn file_kinds(plugin: &Installed) -> Vec<(String, FileKind)> {
    let Ok(manifest) = &plugin.manifest else {
        return Vec::new();
    };
    manifest
        .languages
        .iter()
        .flat_map(|language| {
            let kind = match language.icon {
                LanguageIcon::Code => FileKind::Code,
                LanguageIcon::Data => FileKind::Data,
                LanguageIcon::Script => FileKind::Script,
                LanguageIcon::Text => FileKind::Text,
                LanguageIcon::Web => FileKind::Web,
            };
            let extensions = (language.extensions.iter()).map(|name| format!(".{name}"));
            extensions
                .chain(language.file_names.iter().cloned())
                .map(move |name| (name.to_lowercase(), kind))
        })
        .collect()
}
