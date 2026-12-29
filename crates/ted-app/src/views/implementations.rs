//! Go to implementations (#217) and the gutter's arrows between an interface and what implements
//! it (#218), over go to definition's index (`ted_symbols::SymbolIndex::implementations`).
//!
//! Ctrl+Alt+B on a type, a method or a call goes to what implements it: at once when there is one,
//! else through the floating window of Find usages (`views/usages.rs`) with only that list. The
//! arrows are worked out in the background when a file opens, when it is saved, shortly after it
//! is edited and when the index changes; between two of those they follow the edits.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_symbols::{Inheritance, SymbolIndex, Target, has_supertypes};
use telaio_editor::gutter::{GutterIcon, GutterIconKind};
use telaio_editor::views::editor::EditorView;

use super::root::AppView;
use super::usages::ListKind;
use crate::actions::GoToImplementations;
use crate::state::definitions::Location;
use crate::state::locale::plural;

/// The arrows are worked out again this long after the last edit.
const REFRESH_AFTER: Duration = Duration::from_millis(400);
/// A file over this size gets no arrows, as it is not in the index.
const MAX_BYTES: usize = 2 * 1024 * 1024;

/// The arrows of one editor.
#[derive(Default)]
pub(crate) struct Arrows {
    /// What each arrow leads to: a [`GutterIcon::id`] is an index here.
    marks: Vec<Inheritance>,
    /// The search under way. A new one drops it.
    task: Option<Task<()>>,
}

impl AppView {
    /// Ctrl+Alt+B: what implements the type or the method at the cursor.
    pub(crate) fn on_go_to_implementations(
        &mut self,
        _: &GoToImplementations,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor().cloned() else {
            return;
        };
        let (text, language, path, offset) = {
            let editor = editor.read(cx);
            let state = &editor.state;
            (
                editor.text(),
                state.syntax.language,
                state.path.clone(),
                state.buffer.position_to_offset(state.cursor),
            )
        };
        let resolution = self
            .settings
            .features
            .definition_resolution(language)
            .filter(|resolution| resolution.full && has_supertypes(language));
        let (Some(resolution), Some(path)) = (resolution, path) else {
            self.show_definition_notice(t!("implementations.unavailable").into_owned().into(), cx);
            return;
        };
        let shared = Arc::clone(&self.definitions.index);
        let from = Location {
            path: path.clone(),
            offset,
        };
        let find = cx.background_spawn(async move {
            let (name, targets) = super::definition::usage_target(
                &shared, resolution, language, &text, offset, None, path,
            )?;
            let found = shared
                .read()
                .ok()
                .and_then(|index| Some(implementations_of(index.as_ref()?, &targets)))
                .unwrap_or_default();
            match (found.is_empty(), targets.into_iter().next()) {
                (false, Some(target)) => Ok((name, target, found)),
                _ => Err(name),
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let found = find.await;
            let _ = this.update_in(cx, |view, window, cx| match found {
                Ok((name, target, found)) => {
                    let position = editor
                        .read(cx)
                        .cursor_anchor()
                        .unwrap_or_else(|| window.mouse_position());
                    view.open_or_list(
                        ListKind::Implementations,
                        name,
                        target,
                        found,
                        from,
                        editor,
                        position,
                        window,
                        cx,
                    )
                }
                Err(name) => view.show_definition_notice(
                    t!("implementations.none", name = name).into_owned().into(),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Goes to the only one of `found`, or lists them in the floating window at `position`.
    #[allow(clippy::too_many_arguments)]
    fn open_or_list(
        &mut self,
        kind: ListKind,
        name: String,
        target: Target,
        found: Vec<Target>,
        from: Location,
        editor: Entity<EditorView>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let [only] = found.as_slice() {
            self.go_to_symbol(
                Some(from),
                Some(only.path.clone()),
                None,
                only.name_range.clone(),
                window,
                cx,
            );
            return;
        }
        self.open_targets_popup(kind, name, target, found, editor, position, window, cx);
    }

    /// A click on an arrow of `editor`'s gutter.
    pub(crate) fn on_gutter_arrow(
        &mut self,
        editor: &Entity<EditorView>,
        id: usize,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mark) = self
            .definitions
            .arrows
            .get(&editor.entity_id())
            .and_then(|arrows| arrows.marks.get(id))
            .cloned()
        else {
            return;
        };
        let (path, text) = {
            let editor = editor.read(cx);
            (editor.state.path.clone(), editor.text())
        };
        let Some(path) = path else {
            return;
        };
        let name = text
            .get(mark.name_range.clone())
            .unwrap_or_default()
            .to_string();
        let (kind, found) = match mark.down.is_empty() {
            true => (ListKind::Supers, mark.up),
            false => (ListKind::Implementations, mark.down),
        };
        let Some(first) = found.first() else {
            return;
        };
        // What the arrow is on, for the window's header.
        let target = Target {
            path: path.clone(),
            line: mark.line,
            name_range: mark.name_range.clone(),
            kind: first.kind,
            signature: match first.kind.is_type() {
                true => name.clone(),
                false => first.signature.clone(),
            },
            container: None,
        };
        let from = Location {
            path,
            offset: mark.name_range.start,
        };
        self.open_or_list(
            kind,
            name,
            target,
            found,
            from,
            editor.clone(),
            position,
            window,
            cx,
        );
    }

    /// Works out the arrows of every open editor again: the index was built or changed.
    pub(crate) fn update_all_arrows(&mut self, cx: &mut Context<Self>) {
        let editors: Vec<Entity<EditorView>> = self
            .documents
            .items()
            .iter()
            .filter_map(|document| document.editor().cloned())
            .collect();
        // Those of the closed ones go.
        self.definitions
            .arrows
            .retain(|id, _| editors.iter().any(|editor| editor.entity_id() == *id));
        for editor in editors {
            self.update_arrows(&editor, None, cx);
        }
    }

    /// The text of `editor` changed: its arrows are worked out again in a moment.
    pub(crate) fn arrows_edited(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        self.update_arrows(editor, Some(REFRESH_AFTER), cx);
    }

    /// Works out the arrows of `editor` in the background, after `delay`.
    pub(crate) fn update_arrows(
        &mut self,
        editor: &Entity<EditorView>,
        delay: Option<Duration>,
        cx: &mut Context<Self>,
    ) {
        let (language, path, bytes) = {
            let state = &editor.read(cx).state;
            (
                state.syntax.language,
                state.path.clone(),
                state.buffer.len(),
            )
        };
        let shown = has_supertypes(language)
            && bytes <= MAX_BYTES
            && self.definitions_on()
            && self
                .settings
                .features
                .definition_resolution(language)
                .is_some_and(|resolution| resolution.full);
        let id = editor.entity_id();
        let Some(path) = path.filter(|_| shown) else {
            if self.definitions.arrows.remove(&id).is_some() {
                editor.update(cx, |editor, cx| {
                    editor.set_gutter_icons(Vec::new(), cx);
                    editor.set_gutter_icons_column(false, cx);
                });
            }
            return;
        };
        // The column stays from the start, so the text never moves when the arrows arrive.
        editor.update(cx, |editor, cx| editor.set_gutter_icons_column(true, cx));
        let shared = Arc::clone(&self.definitions.index);
        let weak = editor.downgrade();
        let task = cx.spawn(async move |this, cx| {
            if let Some(delay) = delay {
                cx.background_executor().timer(delay).await;
            }
            let Ok((text, version)) = weak.read_with(cx, |editor, _| {
                (
                    editor.state.buffer.rope().clone(),
                    editor.state.buffer.version(),
                )
            }) else {
                return;
            };
            let marks = cx
                .background_spawn(async move {
                    let index = shared.read().ok()?;
                    Some(index.as_ref()?.inheritance(&path, &text.to_string()))
                })
                .await;
            // Still being built: the index calls again when it is ready.
            let Some(marks) = marks else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                let Some(editor) = weak.upgrade() else {
                    return;
                };
                // Edited meanwhile: the next pass is on its way.
                if editor.read(cx).state.buffer.version() != version {
                    return;
                }
                let icons = icons_of(&marks);
                if let Some(arrows) = view.definitions.arrows.get_mut(&id) {
                    arrows.marks = marks;
                }
                editor.update(cx, |editor, cx| editor.set_gutter_icons(icons, cx));
            });
        });
        self.definitions.arrows.entry(id).or_default().task = Some(task);
    }
}

/// What implements any of `targets`, each once.
pub(crate) fn implementations_of(index: &SymbolIndex, targets: &[Target]) -> Vec<Target> {
    let mut found: Vec<Target> = Vec::new();
    for target in targets {
        for implementation in index.implementations(target) {
            if !found.contains(&implementation) {
                found.push(implementation);
            }
        }
    }
    found
}

/// An arrow for each mark: down when something implements it, else up.
fn icons_of(marks: &[Inheritance]) -> Vec<GutterIcon> {
    marks
        .iter()
        .enumerate()
        .map(|(id, mark)| {
            let (kind, tooltip) = match mark.down.is_empty() {
                false => (
                    GutterIconKind::Implemented,
                    plural("implementations.count", mark.down.len()),
                ),
                true => (
                    GutterIconKind::Implements,
                    t!("implementations.implements", name = names(&mark.up)).into_owned(),
                ),
            };
            GutterIcon {
                line: mark.line,
                kind,
                id,
                tooltip: tooltip.into(),
            }
        })
        .collect()
}

/// `OrderRepository.save, Closer.save`.
fn names(targets: &[Target]) -> String {
    targets
        .iter()
        .map(|target| {
            let name = target
                .signature
                .split('(')
                .next()
                .unwrap_or(&target.signature);
            match &target.container {
                Some(container) if !target.kind.is_type() => format!("{container}.{name}"),
                _ => name.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::{icons_of, names};
    use pretty_assertions::assert_eq;
    use std::path::PathBuf;
    use ted_symbols::{Inheritance, Target};
    use telaio_editor::gutter::GutterIconKind;
    use telaio_syntax::SymbolKind;

    fn method(container: &str) -> Target {
        Target {
            path: PathBuf::from("A.java"),
            line: 3,
            name_range: 10..14,
            kind: SymbolKind::Method,
            signature: "save(Order order)".into(),
            container: Some(container.into()),
        }
    }

    #[test]
    fn names_a_method_with_its_type() {
        assert_eq!(
            names(&[method("Repo"), method("Sink")]),
            "Repo.save, Sink.save"
        );
    }

    #[test]
    fn a_middle_class_points_down() {
        let mark = |up: Vec<Target>, down: Vec<Target>| Inheritance {
            line: 1,
            name_range: 0..1,
            up,
            down,
        };
        let icons = icons_of(&[
            mark(vec![method("Repo")], vec![method("Jdbc")]),
            mark(vec![method("Repo")], Vec::new()),
        ]);
        let kinds: Vec<_> = icons.iter().map(|icon| (icon.id, icon.kind)).collect();
        assert_eq!(
            kinds,
            [
                (0, GutterIconKind::Implemented),
                (1, GutterIconKind::Implements)
            ]
        );
    }
}
