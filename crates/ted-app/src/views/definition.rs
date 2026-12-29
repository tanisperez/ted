//! ted's side of go to definition (`plugins/internal/definition`): its actions on the active editor,
//! the files, the menus and the usages tabs it opens, and its settings.

use std::path::PathBuf;

use gpui_kit::prelude::*;
use gpui_kit::*;
use ted_definition::{DefinitionEvent, Location, UsagesEvent, UsagesView, cursor_location};
use telaio_editor::views::editor::EditorView;

use super::root::{AppView, DocumentView};
use crate::actions::{
    FindUsages, GoToDefinition, GoToImplementations, NavigateBack, NavigateForward,
};
use crate::state::features::Feature;
use crate::state::launch::Target;

impl AppView {
    /// Gives go to definition its settings and the open folder, which it indexes.
    pub(crate) fn index_symbols(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        let on = self.feature_on(Feature::GoToDefinition);
        let settings = self.settings.features.definition.clone();
        let excludes = self.settings.explorer_exclude.clone();
        self.definitions.update(cx, |definitions, cx| {
            definitions.configure(on, settings);
            definitions.open_folder(root, excludes, cx);
        });
    }

    pub(super) fn definition_event(
        &mut self,
        event: &DefinitionEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            DefinitionEvent::Reveal { path, range } => {
                self.reveal(path.clone(), range.clone(), window, cx)
            }
            DefinitionEvent::Pick {
                position,
                targets,
                from,
            } => {
                let menu = ted_definition::picker_menu(
                    &self.definitions,
                    targets.clone(),
                    from.clone(),
                    cx,
                );
                self.open_keyboard_menu(*position, move |popup, _, _| menu(popup), window, cx);
            }
            DefinitionEvent::OpenUsages(view) => self.show_usages_tab(view.clone(), window, cx),
            DefinitionEvent::SettingsChanged(definition) => {
                self.change_feature(Feature::GoToDefinition, window, cx, |features| {
                    features.definition = definition.clone()
                })
            }
        }
    }

    /// F12: the definition of the identifier at the cursor of the active editor.
    pub(crate) fn on_go_to_definition(
        &mut self,
        _: &GoToDefinition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.editor().cloned() {
            self.definitions.update(cx, |definitions, cx| {
                definitions.go_to_cursor_definition(&editor, window, cx)
            });
        }
    }

    /// Ctrl+Alt+B: what implements the type or the method at the cursor.
    pub(crate) fn on_go_to_implementations(
        &mut self,
        _: &GoToImplementations,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(editor) = self.editor().cloned() {
            self.definitions.update(cx, |definitions, cx| {
                definitions.go_to_implementations(&editor, window, cx)
            });
        }
    }

    /// `Alt+F7` and `Shift+F12`: the uses of the name at the cursor.
    pub(crate) fn on_find_usages(
        &mut self,
        _: &FindUsages,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = self.editor().cloned();
        self.definitions.update(cx, |definitions, cx| {
            definitions.find_usages(editor.as_ref(), window, cx)
        });
    }

    pub(crate) fn on_navigate_back(
        &mut self,
        _: &NavigateBack,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(false, cx);
    }

    pub(crate) fn on_navigate_forward(
        &mut self,
        _: &NavigateForward,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.navigate(true, cx);
    }

    fn navigate(&mut self, forward: bool, cx: &mut Context<Self>) {
        let editor = self.editor().cloned();
        self.definitions.update(cx, |definitions, cx| {
            definitions.navigate(forward, editor.as_ref(), cx)
        });
    }

    /// Goes to a symbol chosen in the search (#174): in `editor` for `@` (`path` is `None`), in its
    /// file for `#`. Back (Alt+Left) returns to `from`.
    pub(crate) fn go_to_symbol(
        &mut self,
        from: Option<Location>,
        path: Option<PathBuf>,
        editor: Option<Entity<EditorView>>,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.definitions
            .update(cx, |definitions, cx| match (path, editor) {
                (Some(path), _) => definitions.jump(from, path, range, cx),
                (None, Some(editor)) => definitions.jump_in(from, &editor, range, window, cx),
                (None, None) => {}
            });
    }

    /// Whether go to definition is on and a folder is open: its index is there, or being built.
    pub(crate) fn definitions_on(&self) -> bool {
        self.feature_on(Feature::GoToDefinition) && matches!(self.target, Some(Target::Folder(_)))
    }

    /// The cursor of the active editor, as a place to come back to.
    pub(crate) fn cursor_location(&self, cx: &App) -> Option<Location> {
        cursor_location(self.editor()?, cx)
    }

    /// Shows `view` in a usages tab, focused.
    fn show_usages_tab(
        &mut self,
        view: Entity<UsagesView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let subscription = cx.subscribe_in(
            &view,
            window,
            |this, view, event: &UsagesEvent, window, cx| match event {
                UsagesEvent::Open { path, offset } => {
                    this.reveal(path.clone(), offset.clone(), window, cx)
                }
                UsagesEvent::Close => {
                    let id = this.documents.items().iter().find_map(|document| {
                        matches!(&document.view, DocumentView::Usages(open) if open == view)
                            .then_some(document.id)
                    });
                    if let Some(id) = id {
                        this.close_unchecked(id, window, cx);
                    }
                }
                UsagesEvent::Pin => {}
            },
        );
        let title = view.read(cx).title();
        self.open_document_view(DocumentView::Usages(view.clone()), Some(title), window, cx);
        if let Some(index) = self.documents.active_index()
            && let Some(document) = self.documents.get_mut(index)
        {
            document._subscription = Some(subscription);
        }
        let focus = view.read(cx).focus_handle(cx);
        focus.focus(window, cx);
    }
}
