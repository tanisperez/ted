//! The external plugins (`ted-plugins`): what the installed ones add to ted. A plugin does not run
//! until something of it is used.

use gpui_kit::*;
use ted_plugins::{Host, Installed, LanguageIcon, add_languages, installed};

use super::root::AppView;
use crate::state::config::config_dir;
use crate::state::file_icon::{FileKind, set_added_kinds};
use crate::state::whats_new::VERSION;

/// The folder of the plugins, in the config directory.
const PLUGINS_DIR: &str = "plugins";

impl AppView {
    /// Reads the manifests of the installed plugins in the background and adds their languages.
    /// The files open by then take theirs.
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
            (!languages.is_empty()).then_some(())
        });
        cx.spawn(async move |this, cx| {
            if load.await.is_some() {
                let _ = this.update(cx, |view, cx| view.plugin_languages_changed(cx));
            }
        })
        .detach();
    }

    /// The languages of the plugins changed: the settings, go to definition and the open files
    /// follow.
    fn plugin_languages_changed(&mut self, cx: &mut Context<Self>) {
        self.settings.languages.languages_changed();
        super::languages::set_language_defaults(&self.settings, cx);
        self.update_resolutions();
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
