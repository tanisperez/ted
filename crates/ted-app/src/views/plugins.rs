//! The external plugins (`ted-plugins`): what the installed ones add to ted. A plugin does not run
//! until something of it is used.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use ted_plugins::{
    Host, Installed, LanguageIcon, Notice, NoticeKind, PluginClient, PluginCommand, PluginPanel,
    SuggestedKeys, add_languages, commands, installed, panels,
};

use super::plugin_panel::PanelSlot;
use super::root::AppView;
use crate::actions::RunPluginCommand;
use crate::state::config::config_dir;
use crate::state::keymap::{PluginEntry, set_plugin_commands};
use crate::state::whats_new::VERSION;
use crate::theme::Palette;
use ted_ui::{FileKind, set_added_kinds};

/// The folder of the plugins, in the config directory.
const PLUGINS_DIR: &str = "plugins";
/// How long a notice stays, if it is not an error.
const NOTICE_TIME: Duration = Duration::from_secs(5);

/// The commands of the plugins for the open file, by their title and their key, for the menu of
/// the editors.
#[derive(Default)]
pub(crate) struct PluginMenu(pub Vec<(SharedString, SharedString)>);

impl Global for PluginMenu {}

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
            let commands: Vec<_> = (plugins.iter())
                .flat_map(|plugin| commands(&host, plugin))
                .collect();
            Some((!languages.is_empty(), panels, commands))
        });
        cx.spawn(async move |this, cx| {
            let Some((languages, panels, commands)) = load.await else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                if languages {
                    view.plugin_languages_changed(cx);
                }
                if !panels.is_empty() || !commands.is_empty() {
                    view.add_plugin_actions(panels, commands, cx);
                }
            });
        })
        .detach();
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
            .map(|command| (command.manifest.title.clone().into(), command.key().into()));
        cx.set_global(PluginMenu(menu.collect()));
        let slot = |source| PanelSlot { source, view: None };
        self.plugin_panels = panels.into_iter().map(slot).collect();
        self.plugin_commands = commands;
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
