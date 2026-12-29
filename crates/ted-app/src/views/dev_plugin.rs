//! `--dev-plugin`: a plugin loaded from the folder of its author, and again each time it is built
//! (#235). It is not installed: it is gone when ted opens without the option.

use std::path::PathBuf;
use std::time::Duration;

use gpui_kit::*;
use rust_i18n::t;
use ted_plugins::{DevPlugin, Notice, NoticeKind};

use super::plugin_install::ted_version;
use super::plugins::plugins_dir;
use super::root::AppView;

/// How often its files are looked at. Only in a ted opened with the option.
const LOOK: Duration = Duration::from_millis(500);

impl AppView {
    /// Loads the plugin of the folder `dir` when its files change, starting now. The one who asks for
    /// it is its author, so there is no question about what it may do.
    pub(crate) fn follow_dev_plugin(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let (Some(plugins), Some(ted), Some(host)) =
            (plugins_dir(), ted_version(), self.plugins.host())
        else {
            return;
        };
        log::info!("following the plugin of {}", dir.display());
        let mut plugin = DevPlugin::new(dir);
        cx.spawn(async move |this, cx| {
            loop {
                let (plugins, ted, host) = (plugins.clone(), ted.clone(), host.clone());
                let (back, loaded) = cx
                    .background_spawn(async move {
                        let loaded =
                            (plugin.changed()).then(|| plugin.load(&plugins, &ted, host.runtime()));
                        (plugin, loaded)
                    })
                    .await;
                plugin = back;
                if let Some(loaded) = loaded {
                    let shown = this.update(cx, |view, cx| {
                        let (kind, text) = match loaded {
                            Ok(installed) => {
                                let text = match &installed.manifest {
                                    Ok(it) => t!(
                                        "plugins.dev.loaded",
                                        name = it.name,
                                        version = it.version
                                    ),
                                    Err(error) => t!("plugins.dev.failed", error = error),
                                };
                                view.plugins.dev = Some(installed.clone());
                                view.plugin_installed(installed, cx);
                                (NoticeKind::Success, text)
                            }
                            Err(error) => {
                                log::warn!("the plugin was not loaded: {error}");
                                (NoticeKind::Error, t!("plugins.dev.failed", error = error))
                            }
                        };
                        let text = text.into_owned();
                        view.show_notice(Notice { text, kind }, cx);
                    });
                    if shown.is_err() {
                        break;
                    }
                }
                cx.background_executor().timer(LOOK).await;
                if this.upgrade().is_none() {
                    break;
                }
            }
        })
        .detach();
    }
}
