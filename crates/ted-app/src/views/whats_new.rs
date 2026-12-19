//! The What's new tab: telaio-app's `WhatsNewView`, as Postino's, with the notes embedded in the
//! binary (`state::whats_new::NOTES`). Its "Show after an update" checkbox and Settings share the
//! `show_whats_new` setting.

use gpui_kit::*;
use telaio_app::whats_new::{WhatsNewEvent, WhatsNewView};

use crate::state::whats_new::NOTES;

use super::root::{AppView, DocumentView};

impl AppView {
    /// Opens the What's new tab, or brings it to the front.
    pub(crate) fn open_whats_new(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        log::debug!("opening the what's new tab");
        if let Some(index) = self
            .documents
            .position(|document| matches!(document.view, DocumentView::WhatsNew(_)))
        {
            self.activate_document(index, window, cx);
            cx.notify();
            return;
        }
        let show = self.settings.show_whats_new;
        let view = cx.new(|cx| WhatsNewView::new(&ted_cli::IDENTITY, NOTES, show, cx));
        cx.subscribe_in(&view, window, |this, _, event, window, cx| match event {
            WhatsNewEvent::ShowAfterUpdate(on) => this.set_show_whats_new(*on, window, cx),
        })
        .detach();
        self.open_document_view(
            DocumentView::WhatsNew(view),
            Some(WhatsNewView::tab_title().to_string()),
            window,
            cx,
        );
    }

    /// Turns the What's new tab after an update on or off, from Settings or the tab's checkbox.
    pub(crate) fn set_show_whats_new(
        &mut self,
        enabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings.show_whats_new = enabled;
        self.apply_settings(window, cx);
    }

    /// The checkbox of an open What's new tab follows the setting, also after a reset.
    pub(crate) fn follow_show_whats_new(&mut self, cx: &mut Context<Self>) {
        let on = self.settings.show_whats_new;
        for document in self.documents.items() {
            if let DocumentView::WhatsNew(view) = &document.view {
                view.update(cx, |view, cx| view.set_show_after_update(on, cx));
            }
        }
    }
}
