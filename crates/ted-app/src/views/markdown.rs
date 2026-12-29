//! Which documents have a Markdown preview, in the document or in a tab of its own that follows the
//! editor. The preview and its views are ted-markdown's (`plugins/internal/markdown`).
//!
//! A Markdown document gets its [`MarkdownPreview`] the first time it shows, with the view of the
//! `markdown_view` setting. A document whose language is changed to something else keeps it but
//! shows only the editor and no toolbar.

use gpui_kit::prelude::*;
use gpui_kit::*;
use ted_markdown::{MarkdownPreview, MarkdownView, markdown_document, set_view};
use telaio_editor::views::editor::EditorView;
use telaio_syntax::Language;

use crate::actions::CycleMarkdownView;
use crate::state::features::Feature;

use super::root::{AppView, DocumentView};

impl AppView {
    /// The preview of the active document when it is a Markdown editor, made the first time.
    pub(crate) fn ensure_markdown_preview(&mut self, cx: &mut Context<Self>) {
        if !self.feature_on(Feature::MarkdownPreview) {
            return;
        }
        let (view, sync) = (
            self.settings.markdown_view,
            self.settings.markdown_sync_scroll,
        );
        let Some(index) = self.documents.active_index() else {
            return;
        };
        let Some(document) = self.documents.get_mut(index) else {
            return;
        };
        if document.markdown.is_some() {
            return;
        }
        let Some(editor) = document.editor().cloned() else {
            return;
        };
        if editor.read(cx).state.syntax.language != Language::Markdown {
            return;
        }
        document.markdown = Some(cx.new(|cx| MarkdownPreview::new(editor, view, sync, cx)));
    }

    /// The preview of the active document, while it is a Markdown editor.
    pub(crate) fn active_markdown(&self, cx: &App) -> Option<Entity<MarkdownPreview>> {
        if !self.feature_on(Feature::MarkdownPreview) {
            return None;
        }
        let document = self.documents.active()?;
        let editor = document.editor()?;
        if editor.read(cx).state.syntax.language != Language::Markdown {
            return None;
        }
        document.markdown.clone()
    }

    /// The editor of a document: alone, or with its preview and the toolbar for Markdown.
    pub(crate) fn render_editor_document(
        &self,
        editor: &Entity<EditorView>,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(preview) = self.active_markdown(cx) else {
            return div().flex_1().min_h_0().child(editor.clone());
        };
        let weak = cx.weak_entity();
        markdown_document(
            &self.markdown_split,
            editor,
            &preview,
            Box::new(CycleMarkdownView),
            move |window, cx| {
                let _ = weak.update(cx, |view, cx| view.open_markdown_preview_tab(window, cx));
            },
            cx,
        )
    }

    /// `Ctrl+Shift+V`: the next view of the active Markdown document.
    pub(crate) fn cycle_markdown_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(preview) = self.active_markdown(cx) {
            let next = preview.read(cx).view().next();
            set_view(&preview, next, window, cx);
        }
    }

    /// Opens the preview of the active Markdown document in a tab, or shows the one already
    /// open.
    pub(crate) fn open_markdown_preview_tab(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self
            .active_markdown(cx)
            .map(|p| p.read(cx).editor().clone())
        else {
            return;
        };
        if let Some(index) = self.documents.position(|document| {
            matches!(&document.view, DocumentView::Preview(p) if *p.read(cx).editor() == editor)
        }) {
            self.activate_document(index, window, cx);
            return;
        }
        let name = self
            .documents
            .active()
            .map(|document| document.name())
            .unwrap_or_default();
        let sync = self.settings.markdown_sync_scroll;
        let preview = cx.new(|cx| MarkdownPreview::new(editor, MarkdownView::Preview, sync, cx));
        self.open_document_view(DocumentView::Preview(preview), Some(name), window, cx);
    }

    /// The Markdown preview was turned off (#170): drops every preview and closes the preview
    /// tabs, so only the editors are left.
    pub(crate) fn drop_markdown_previews(&mut self, cx: &mut Context<Self>) {
        while let Some(index) = self
            .documents
            .position(|document| matches!(&document.view, DocumentView::Preview(_)))
        {
            self.documents.close(index);
        }
        for index in 0..self.documents.items().len() {
            if let Some(document) = self.documents.get_mut(index) {
                document.markdown = None;
            }
        }
        cx.notify();
    }

    /// Closes the preview tabs of `editor`, whose document was closed.
    pub(crate) fn close_previews_of(&mut self, editor: &Entity<EditorView>, cx: &App) {
        while let Some(index) = self.documents.position(|document| {
            matches!(&document.view, DocumentView::Preview(p) if p.read(cx).editor() == editor)
        }) {
            self.documents.close(index);
        }
    }

    /// The settings changed: the previews follow the editor or stop.
    pub(crate) fn apply_markdown_settings(&mut self, cx: &mut Context<Self>) {
        let sync = self.settings.markdown_sync_scroll;
        let previews: Vec<Entity<MarkdownPreview>> = self
            .documents
            .items()
            .iter()
            .filter_map(|document| match &document.view {
                DocumentView::Preview(preview) => Some(preview.clone()),
                _ => document.markdown.clone(),
            })
            .collect();
        for preview in previews {
            preview.update(cx, |preview, cx| preview.set_sync_scroll(sync, cx));
        }
    }
}
