//! The bar over a JSP that offers its plugin to who had JSP on before 2.0.0, when it was part of ted
//! (#236).

use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::{AnyElement, Context, IntoElement as _};
use rust_i18n::t;
use ted_plugins::PluginId;
use telaio_ui::components::{InlineMessageKind, NoticeBar, PrimaryButton};

use super::root::AppView;
use crate::state::settings::save_settings;

const JSP: &str = "jsp";
/// The files of the plugin.
const EXTENSIONS: [&str; 4] = ["jsp", "jspf", "jspx", "tag"];

fn is_jsp(path: &Path) -> bool {
    (path.extension()).is_some_and(|extension| {
        (EXTENSIONS.iter()).any(|known| extension.eq_ignore_ascii_case(known))
    })
}

impl AppView {
    pub(super) fn render_jsp_offer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.settings.features.had_jsp {
            return None;
        }
        let id = PluginId::new(JSP)?;
        let path = self.documents.active()?.path.as_ref()?;
        if !is_jsp(path) || self.plugins.find(&id).is_some() {
            return None;
        }
        let catalog = &self.plugins.catalog;
        let problem = catalog.problem(&id);
        let installing = catalog.is_installing(&id);
        let label = match (installing, problem) {
            (true, _) => t!("plugins.catalog.installing"),
            (_, Some(_)) => t!("plugins.catalog.retry"),
            _ => t!("plugins.install.accept"),
        };
        let install = PrimaryButton::new("jsp-offer-install", label)
            .disabled(installing)
            .on_click(cx.listener(move |view, _, window, cx| view.install_by_id(&id, window, cx)));
        let (kind, text) = match problem {
            Some(problem) => (InlineMessageKind::Danger, problem.to_string()),
            None => (
                InlineMessageKind::Info,
                t!("plugins.jsp.offer").into_owned(),
            ),
        };
        let weak = cx.weak_entity();
        let bar = NoticeBar::new("jsp-offer", kind, text)
            .icon(IconName::Puzzle)
            .control(install)
            .on_close(move |window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    view.change(window, cx, |settings| settings.features.had_jsp = false)
                });
            });
        Some(bar.into_any_element())
    }

    /// The offer is over once the plugin is there, also if it is removed later.
    pub(super) fn jsp_installed(&mut self, installed: &PluginId) {
        if self.settings.features.had_jsp && installed.as_str() == JSP {
            self.settings.features.had_jsp = false;
            save_settings(&self.settings);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_files_of_jsp() {
        assert!(is_jsp(Path::new("web/pedido.jsp")));
        assert!(is_jsp(Path::new("web/HEAD.JSPF")));
        assert!(!is_jsp(Path::new("web/jsp")));
        assert!(!is_jsp(Path::new("web/pedido.html")));
    }
}
