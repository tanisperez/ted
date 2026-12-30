//! The external plugins (`ted-plugins`): what the installed ones add to ted. A plugin does not run
//! until something of it is used.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use ted_plugins::{
    Host, Installed, LanguageIcon, Manifest, Notice, NoticeKind, OptionManifest, PluginClient,
    PluginCommand, PluginId, PluginPanel, SuggestedKeys, add_languages, commands, installed,
    panels,
};

use super::plugin_catalog::Catalog;
use super::plugin_install::put;
use super::plugin_panel::{PanelIcon, PanelSlot, plugin_icon};
use super::root::{AppView, SidePanel};
use crate::actions::RunPluginCommand;
use crate::state::config::config_dir;
use crate::state::keymap::{PluginEntry, set_plugin_commands};
use crate::state::whats_new::VERSION;
use crate::theme::Palette;
use ted_ui::{FileKind, set_added_kinds};
use telaio_syntax::Language;

/// The folder of the plugins, in the config directory.
const PLUGINS_DIR: &str = "plugins";
/// How long a notice stays, if it is not an error.
const NOTICE_TIME: Duration = Duration::from_secs(5);

/// The commands of the plugins for the open file, by their title and their key, for the menu of
/// the editors.
#[derive(Default)]
pub(crate) struct PluginMenu(pub Vec<PluginMenuEntry>);

#[derive(Clone)]
pub(crate) struct PluginMenuEntry {
    pub title: SharedString,
    /// The command, as [`PluginCommand::key`] says it.
    pub command: SharedString,
    pub icon: Option<PanelIcon>,
}

impl Global for PluginMenu {}

/// The external plugins of this window.
#[derive(Default)]
pub(crate) struct Plugins {
    host: Option<Host>,
    /// By their id, with the ones off and the ones that are not valid.
    read: Vec<Installed>,
    /// The same, in the language of ted.
    pub installed: Vec<Installed>,
    /// The ones on.
    loaded: HashMap<PluginId, Loaded>,
    /// What the keyring said, `None` until it does.
    secrets: HashMap<PluginId, Option<Secrets>>,
    /// While one is installed from a file.
    pub installing: bool,
    pub catalog: Catalog,
    /// The one loaded from the folder of its author, in place of the installed one.
    pub(super) dev: Option<Installed>,
    /// The options open in Settings.
    pub options: Option<super::plugins_page::OptionsPage>,
}

struct Loaded {
    client: PluginClient,
    languages: Vec<Language>,
}

/// The secret settings of a plugin. Never in a file nor in the log.
pub(crate) struct Secrets {
    pub values: BTreeMap<String, String>,
    /// Whether the system has a keyring. Without one they are gone when ted closes.
    pub keyring: bool,
}

/// The folder of the installed plugins.
pub(super) fn plugins_dir() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join(PLUGINS_DIR))
}

impl Plugins {
    pub fn host(&self) -> Option<Host> {
        self.host.clone()
    }

    pub fn find(&self, id: &PluginId) -> Option<&Installed> {
        self.installed.iter().find(|plugin| plugin.id == *id)
    }

    fn manifest(&self, id: &PluginId) -> Option<&Manifest> {
        self.find(id)?.manifest.as_ref().ok()
    }

    /// The settings of the plugin `id`.
    pub fn options(&self, id: &PluginId) -> &[OptionManifest] {
        self.manifest(id).map_or(&[], |manifest| &manifest.settings)
    }

    /// What the keyring said of the plugin `id`, if it has.
    pub fn secrets(&self, id: &PluginId) -> Option<&Secrets> {
        self.secrets.get(id)?.as_ref()
    }

    fn secret_ids(&self, id: &PluginId) -> Vec<String> {
        (self.options(id).iter().filter(|option| option.is_secret()))
            .map(|option| option.id.clone())
            .collect()
    }
}

/// What the keyring has a secret under.
fn secret_address(plugin: &PluginId, option: &str) -> String {
    format!("ted-plugin://{plugin}/{option}")
}

impl AppView {
    /// Reads the manifests of the installed plugins in the background, and adds what the ones on
    /// have. The files open by then take their languages.
    pub(crate) fn load_plugins(&mut self, cx: &mut Context<Self>) {
        let Some(dir) = plugins_dir() else {
            return;
        };
        self.plugins.host = Some(Host::new(&dir));
        let load = cx.background_spawn(async move {
            let version = VERSION.parse().ok()?;
            Some(installed(&dir, &version))
        });
        cx.spawn(async move |this, cx| {
            let Some(installed) = load.await.filter(|installed| !installed.is_empty()) else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                view.plugins.read = installed;
                if let Some(dev) = view.plugins.dev.clone() {
                    put(&mut view.plugins.read, dev);
                }
                view.apply_plugins(cx);
            });
        })
        .detach();
    }

    /// Adds what the plugins that are on have, and takes away what the others had. The ones that
    /// stay go on as they were. Also when the language of ted changes.
    pub(super) fn apply_plugins(&mut self, cx: &mut Context<Self>) {
        self.apply_plugins_with(None, cx);
    }

    /// Adds a plugin that has just been installed. Another version of it ends, and the new one has
    /// its settings.
    pub(super) fn plugin_installed(&mut self, plugin: Installed, cx: &mut Context<Self>) {
        let id = plugin.id.clone();
        // The new one may have other secrets. Without a keyring they are only here.
        if self
            .plugins
            .secrets(&id)
            .is_none_or(|secrets| secrets.keyring)
        {
            self.plugins.secrets.remove(&id);
        }
        self.plugins.catalog.forget(&id);
        self.jsp_installed(&id);
        put(&mut self.plugins.read, plugin);
        self.apply_plugins_with(Some(&id), cx);
    }

    /// [`Self::apply_plugins`], starting `replaced` again, whose files have changed.
    fn apply_plugins_with(&mut self, replaced: Option<&PluginId>, cx: &mut Context<Self>) {
        let Some(host) = self.plugins.host.clone() else {
            return;
        };
        let language = rust_i18n::locale();
        host.set_locale(&language);
        let translated = self.plugins.read.iter().cloned().map(|mut plugin| {
            plugin.manifest = plugin.manifest.map(|read| read.translated(&language));
            plugin
        });
        self.plugins.installed = translated.collect();
        let settings = &self.settings.plugins;
        let on: Vec<_> = (self.plugins.installed.iter())
            .filter(|plugin| plugin.manifest.is_ok() && settings.enabled(&plugin.id))
            .cloned()
            .collect();
        let gone: Vec<_> = (self.plugins.loaded.keys())
            .filter(|id| replaced == Some(*id) || !on.iter().any(|plugin| plugin.id == **id))
            .cloned()
            .collect();
        let mut languages_changed = false;
        for id in &gone {
            languages_changed |= self.unload_plugin(id);
        }
        for plugin in &on {
            if self.plugins.loaded.contains_key(&plugin.id) {
                continue;
            }
            let Some(client) = PluginClient::of(&host, plugin) else {
                continue;
            };
            client.set_settings(self.plugin_values(&plugin.id));
            let languages = add_languages(&host, plugin);
            languages_changed |= !languages.is_empty();
            let loaded = Loaded { client, languages };
            self.plugins.loaded.insert(plugin.id.clone(), loaded);
        }
        set_added_kinds(on.iter().flat_map(file_kinds).collect());
        if languages_changed {
            self.plugin_languages_changed(cx);
        }
        let panels: Vec<_> = on.iter().flat_map(|plugin| panels(&host, plugin)).collect();
        let commands: Vec<_> = (on.iter())
            .flat_map(|plugin| commands(&host, plugin))
            .collect();
        let had = !self.plugin_panels.is_empty() || !self.plugin_commands.is_empty();
        if had || !panels.is_empty() || !commands.is_empty() {
            self.add_plugin_actions(panels, commands, cx);
        }
        cx.notify();
    }

    /// Lets go of the plugin `id`, which ends. Its panels and commands go when they are set again.
    /// Gives whether it had languages.
    fn unload_plugin(&mut self, id: &PluginId) -> bool {
        self.plugin_sessions.remove(id);
        if let Some(host) = &self.plugins.host {
            host.forget(id);
        }
        for slot in &mut self.plugin_panels {
            if slot.source.plugin.id() == id {
                slot.view = None;
            }
        }
        let Some(loaded) = self.plugins.loaded.remove(id) else {
            return false;
        };
        for language in &loaded.languages {
            language.remove();
        }
        !loaded.languages.is_empty()
    }

    pub(crate) fn set_plugin_enabled(
        &mut self,
        id: &PluginId,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.change(window, cx, |settings| settings.plugins.set_enabled(id, on));
        self.apply_plugins(cx);
    }

    /// Removes the plugin `id`, with its settings, its secrets and what it kept.
    pub(super) fn remove_plugin(
        &mut self,
        id: &PluginId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(dir) = plugins_dir() else {
            return;
        };
        for option in self.plugins.secret_ids(id) {
            let delete = cx.delete_credentials(&secret_address(id, &option));
            // Without a keyring there was nothing to delete.
            cx.spawn(async move |_, _| drop(delete.await)).detach();
        }
        self.plugins.secrets.remove(id);
        self.plugins.catalog.forget(id);
        self.plugins.read.retain(|plugin| plugin.id != *id);
        self.change(window, cx, |settings| settings.plugins.remove(id));
        // Before its files: Windows does not delete one in use.
        self.apply_plugins(cx);
        let id = id.clone();
        let removed = cx.background_spawn(async move {
            ted_plugins::remove(&dir, &id)
                .inspect_err(|error| log::warn!("cannot remove the plugin {id}: {error}"))
                .is_ok()
        });
        cx.spawn(async move |this, cx| {
            if !removed.await {
                // Shows it again: it is still there.
                let _ = this.update(cx, |view, cx| view.load_plugins(cx));
            }
        })
        .detach();
    }

    /// The value of each setting of the plugin `id`, with the secrets known.
    fn plugin_values(&self, id: &PluginId) -> BTreeMap<String, String> {
        let mut values = (self.settings.plugins).values(id, self.plugins.options(id));
        if let Some(secrets) = self.plugins.secrets(id) {
            values.extend(secrets.values.clone());
        }
        values
    }

    /// Changes a setting of a plugin that is not a secret, and tells it.
    pub(super) fn set_plugin_option(
        &mut self,
        id: &PluginId,
        option: &OptionManifest,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.settings.plugins.clone();
        self.change(window, cx, |settings| {
            settings.plugins.set(id, option, value)
        });
        if self.settings.plugins != before {
            self.tell_plugin_settings(id, cx);
        }
    }

    fn tell_plugin_settings(&mut self, id: &PluginId, cx: &mut Context<Self>) {
        let values = self.plugin_values(id);
        if let Some(session) = self.plugin_sessions.get(id) {
            session.update(cx, |session, cx| session.set_settings(values, cx));
        } else if let Some(loaded) = self.plugins.loaded.get(id) {
            // Only its languages may be in use: it starts again with the next text.
            loaded.client.set_settings(values);
            loaded.client.restart();
        }
        cx.notify();
    }

    /// Asks the keyring for the secrets of the plugin `id`, once. Gives whether the plugin has to
    /// wait for them. The system may ask the user to open the keyring, so this is for when they are
    /// needed.
    pub(super) fn read_secrets(&mut self, id: &PluginId, cx: &mut Context<Self>) -> bool {
        let options = self.plugins.secret_ids(id);
        if options.is_empty() {
            return false;
        }
        if let Some(secrets) = self.plugins.secrets.get(id) {
            return secrets.is_none();
        }
        self.plugins.secrets.insert(id.clone(), None);
        let id = id.clone();
        cx.spawn(async move |this, cx| {
            let mut secrets = Secrets {
                values: BTreeMap::new(),
                keyring: true,
            };
            for option in options {
                let read = cx.update(|cx| cx.read_credentials(&secret_address(&id, &option)));
                match read.await {
                    Ok(Some((_, value))) => {
                        if let Ok(value) = String::from_utf8(value) {
                            secrets.values.insert(option, value);
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        log::warn!("there is no keyring for the plugin {id}: {error}");
                        secrets.keyring = false;
                        break;
                    }
                }
            }
            let _ = this.update(cx, |view, cx| {
                // It may have been removed meanwhile.
                if let Some(slot @ None) = view.plugins.secrets.get_mut(&id) {
                    *slot = Some(secrets);
                    view.tell_plugin_settings(&id, cx);
                }
            });
        })
        .detach();
        true
    }

    /// Keeps `value` as the secret `option` of the plugin `id`, in the keyring if there is one,
    /// and tells the plugin. An empty one forgets it.
    pub(super) fn set_plugin_secret(
        &mut self,
        id: &PluginId,
        option: &str,
        value: String,
        cx: &mut Context<Self>,
    ) {
        let Some(Some(secrets)) = self.plugins.secrets.get_mut(id) else {
            return;
        };
        let address = secret_address(id, option);
        let write = match value.is_empty() {
            true => {
                secrets.values.remove(option);
                cx.delete_credentials(&address)
            }
            false => {
                let write = cx.write_credentials(&address, option, value.as_bytes());
                secrets.values.insert(option.to_string(), value);
                write
            }
        };
        if secrets.keyring {
            let id = id.clone();
            cx.spawn(async move |this, cx| {
                let Err(error) = write.await else {
                    return;
                };
                log::warn!("the keyring does not keep a secret of the plugin {id}: {error}");
                let _ = this.update(cx, |view, cx| {
                    if let Some(Some(secrets)) = view.plugins.secrets.get_mut(&id) {
                        secrets.keyring = false;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        self.tell_plugin_settings(id, cx);
    }

    /// Starts again a plugin that stopped.
    pub(super) fn restart_plugin(&mut self, id: &PluginId, cx: &mut Context<Self>) {
        if let Some(session) = self.plugin_sessions.get(id) {
            session.update(cx, |session, cx| session.refresh(cx));
        }
        // It said that the plugin had stopped.
        self.hide_notice(cx);
    }

    /// Puts `panels` in the status bar, `commands` in the menu of the editor and both in the keymap
    /// and the global search.
    fn add_plugin_actions(
        &mut self,
        panels: Vec<PluginPanel>,
        commands: Vec<PluginCommand>,
        cx: &mut Context<Self>,
    ) {
        let entry =
            |id, plugin: &PluginClient, title: &str, is_panel, keys: &SuggestedKeys| PluginEntry {
                id,
                plugin: plugin.name.clone(),
                title: title.to_string(),
                is_panel,
                keys: match cfg!(target_os = "macos") {
                    true => keys.mac.clone(),
                    false => keys.default.clone(),
                },
            };
        let mut entries: Vec<_> = (panels.iter())
            .map(|PluginPanel { plugin, manifest }| {
                let id = format!("{}/{}", plugin.id(), manifest.id);
                entry(id, plugin, &manifest.title, true, &manifest.keys)
            })
            .collect();
        entries.extend(commands.iter().map(|command| {
            let PluginCommand { plugin, manifest } = command;
            entry(
                command.key(),
                plugin,
                &manifest.title,
                false,
                &manifest.keys,
            )
        }));
        // The ones of a plugin together, as Settings shows them.
        entries.sort_by(|a, b| a.plugin.cmp(&b.plugin));
        set_plugin_commands(entries);
        let menu = (commands.iter())
            .filter(|command| command.manifest.menu)
            .map(|command| PluginMenuEntry {
                title: command.manifest.title.clone().into(),
                command: command.key().into(),
                icon: command.manifest.icon.map(plugin_icon),
            });
        cx.set_global(PluginMenu(menu.collect()));
        // The ones of the plugins that stay keep their view.
        let mut before = std::mem::take(&mut self.plugin_panels);
        let shown = match self.side_panel {
            SidePanel::Plugin(index) => before.get(index).map(|slot| slot.source.key()),
            _ => None,
        };
        let slot = |source: PluginPanel| {
            let key = source.key();
            let view = (before.iter_mut())
                .find(|slot| slot.source.key() == key)
                .and_then(|slot| slot.view.take());
            PanelSlot { source, view }
        };
        self.plugin_panels = panels.into_iter().map(slot).collect();
        self.plugin_commands = commands;
        if let Some(shown) = shown {
            let index = (self.plugin_panels.iter()).position(|slot| slot.source.key() == shown);
            self.side_panel = index.map_or(SidePanel::Files, SidePanel::Plugin);
        }
        self.update_plugin_panels(cx);
        self.apply_keymap_change(cx);
    }

    /// Runs a command of a plugin, which starts with it if it had not.
    pub(crate) fn run_plugin_command(&mut self, action: &RunPluginCommand, cx: &mut Context<Self>) {
        let command = (self.plugin_commands.iter())
            .find(|command| command.key() == action.command.as_ref())
            .cloned();
        let Some(PluginCommand { plugin, manifest }) = command else {
            return;
        };
        let editor = self.editor().cloned();
        let session = self.plugin_session(&plugin, cx);
        session.update(cx, |session, cx| {
            session.command(manifest.id, action.value.to_string(), editor.as_ref(), cx)
        });
    }

    /// Shows `notice` in the status bar, instead of the one there. An error stays.
    pub(crate) fn show_notice(&mut self, notice: Notice, cx: &mut Context<Self>) {
        let hide = (notice.kind != NoticeKind::Error).then(|| {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(NOTICE_TIME).await;
                let _ = this.update(cx, |view, cx| view.hide_notice(cx));
            })
        });
        self.plugin_notice = Some((notice, hide));
        cx.notify();
    }

    fn hide_notice(&mut self, cx: &mut Context<Self>) {
        if let Some((_, Some(hide))) = self.plugin_notice.take() {
            // This may be its own task.
            hide.detach();
        }
        cx.notify();
    }

    /// The notice of a plugin, for the status bar. A click takes it away.
    pub(super) fn render_notice(
        &self,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (notice, _) = self.plugin_notice.as_ref()?;
        let (icon, color) = match notice.kind {
            NoticeKind::Info => (IconName::Info, palette.accent_text),
            NoticeKind::Success => (IconName::CircleCheck, palette.success),
            NoticeKind::Error => (IconName::CircleAlert, palette.danger),
        };
        let text = SharedString::from(notice.text.clone());
        let whole = text.clone();
        Some(
            h_flex()
                .id("plugin-notice")
                .min_w_0()
                .items_center()
                .gap(px(6.0))
                .cursor_pointer()
                .text_color(palette.fg)
                .child(
                    Icon::new(icon)
                        .with_size(px(13.0))
                        .flex_none()
                        .text_color(color),
                )
                .child(div().min_w_0().truncate().child(text))
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
                .on_click(cx.listener(|view, _, _, cx| view.hide_notice(cx)))
                .into_any_element(),
        )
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
