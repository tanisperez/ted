//! The play buttons that the panels of the plugins put in the gutter (#252). A panel with `gutter`
//! in the manifest is made while one of its files is open, also with the panel hidden, and its rows
//! that run something say their line.
//!
//! 1. The user opens `package.json`. The plugin is told the folder, as when its panel shows.
//! 2. Its rows say `package.json`, line 5. That line gets a play button, which does as the row.
//! 3. The user writes a line above. The button goes down with its line, by itself.
//! 4. The user saves. The plugin gets the new text, and the buttons are the ones it says.
//!
//! The lines are of the text the plugin was given, so they only count while the editor has that same
//! text: until then the buttons stay as they were.

use std::rc::Rc;

use gpui_kit::*;
use rust_i18n::t;
use ted_plugins::{Action, PanelContent, PluginPanel, Row};
use telaio_editor::gutter::{GutterIcon, GutterIconKind};
use telaio_editor::views::editor::EditorView;

use super::plugin_session::path_in;
use super::root::AppView;
use super::tasks::{TaskKey, Tasks};

/// The icons that are the plugins'. The others are of go to implementations.
const KINDS: [GutterIconKind; 2] = [GutterIconKind::Run, GutterIconKind::Stop];

/// What the buttons of an editor run.
#[derive(Default)]
pub(crate) struct GutterRuns {
    /// [`GutterIcon::id`] is an index here.
    keys: Vec<TaskKey>,
    /// Where they came from: the version of the text and the panels.
    seen: Option<(u64, Vec<Rc<PanelContent>>)>,
}

/// The rows of `content` that run something at a line of the file `path`: the line, from 0, and the
/// row's action. Only the first one of each line.
fn runs_in<'a>(
    content: &'a PanelContent,
    path: &'a str,
) -> impl Iterator<Item = (usize, &'a ted_plugins::Run)> {
    let mut last = Vec::new();
    content.rows.iter().filter_map(move |row| {
        let Row::Item(item) = row else {
            return None;
        };
        let place = item.place.as_ref().filter(|place| place.path == path)?;
        let Some(Action::Run(run)) = &item.action else {
            return None;
        };
        let line = place.line.saturating_sub(1);
        (!last.contains(&line)).then(|| {
            last.push(line);
            (line, run)
        })
    })
}

/// Whether the plugin of `panel` is given the file `path`, by its name.
fn reads(panel: &PluginPanel, path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    (panel.plugin.permissions.read.iter()).any(|other| other == name)
}

/// Whether the text of an editor is `text`, as it is in the disk. The editor keeps the marks of the
/// start and of the line endings apart.
fn same_text(buffer: &telaio_text::Buffer, text: &str) -> bool {
    let text = text.trim_start_matches('\u{feff}');
    let plain = |c: &char| *c != '\r';
    (buffer.rope().chars().filter(plain)).eq(text.chars().filter(plain))
}

impl AppView {
    /// The open editors with a file of the open folder, and its path from it.
    fn editors_in_folder(&self, cx: &App) -> Vec<(Entity<EditorView>, String)> {
        let Some(root) = self.open_folder() else {
            return Vec::new();
        };
        (self.documents.items().iter())
            .filter_map(|document| {
                let editor = document.editor()?;
                let path = path_in(root, editor.read(cx).state.path.as_deref()?)?;
                Some((editor.clone(), path))
            })
            .collect()
    }

    /// The panels that put buttons in the gutter are made while a file of theirs is open. After any
    /// change of the open files, their texts on disk or the plugins.
    pub(crate) fn update_plugin_gutters(&mut self, cx: &mut Context<Self>) {
        let panels: Vec<_> = (self.plugin_panels.iter())
            .map(|slot| slot.source.clone())
            .filter(|source| source.manifest.gutter)
            .collect();
        if panels.is_empty() && self.gutter_runs.is_empty() {
            return;
        }
        let editors = self.editors_in_folder(cx);
        self.gutter_runs
            .retain(|id, _| editors.iter().any(|(editor, _)| editor.entity_id() == *id));
        for source in panels {
            let files: Vec<_> = (editors.iter())
                .map(|(_, path)| path)
                .filter(|path| reads(&source, path))
                .collect();
            let wanted = !files.is_empty();
            let session = match wanted {
                true => Some(self.plugin_session(&source.plugin, cx)),
                false => self.plugin_sessions.get(source.plugin.id()).cloned(),
            };
            if let Some(session) = session {
                session.update(cx, |session, cx| {
                    session.set_gutter(&source.manifest.id, wanted, cx);
                    session.look_for(&files, cx);
                });
            }
        }
        self.show_plugin_gutters(cx);
    }

    /// Puts the buttons of the last contents in the open editors.
    pub(super) fn show_plugin_gutters(&mut self, cx: &mut Context<Self>) {
        let panels: Vec<_> = (self.plugin_panels.iter())
            .map(|slot| &slot.source)
            .filter(|source| source.manifest.gutter)
            .filter_map(|source| Some((source, self.plugin_sessions.get(source.plugin.id())?)))
            .collect();
        if panels.is_empty() && self.gutter_runs.is_empty() {
            return;
        }
        let mut changed = Vec::new();
        for (editor, path) in self.editors_in_folder(cx) {
            let id = editor.entity_id();
            let version = editor.read(cx).state.buffer.version();
            // `None` when the plugin has another text, or has not answered yet.
            let contents: Option<Vec<_>> = (panels.iter())
                .filter(|(source, _)| reads(source, &path))
                .map(|(source, session)| {
                    let session = session.read(cx);
                    let content = session.content(&source.manifest.id)?.ok()?.clone();
                    // A file left out, as one of `node_modules`, has no buttons.
                    let text = session.known_text(&path);
                    let same =
                        text.is_none_or(|text| same_text(&editor.read(cx).state.buffer, text));
                    same.then(|| (source.key(), content))
                })
                .collect();
            let Some(contents) = contents else {
                continue;
            };
            let runs = self.gutter_runs.get(&id);
            if contents.is_empty() && runs.is_none() {
                continue;
            }
            let seen: Vec<_> = contents
                .iter()
                .map(|(_, content)| content.clone())
                .collect();
            let same = runs
                .and_then(|runs| runs.seen.as_ref())
                .is_some_and(|last| {
                    last.0 == version
                        && last.1.len() == seen.len()
                        && last.1.iter().zip(&seen).all(|(a, b)| Rc::ptr_eq(a, b))
                });
            if same {
                continue;
            }
            let (mut icons, mut keys) = (Vec::new(), Vec::new());
            for (panel, content) in &contents {
                for (line, run) in runs_in(content, &path) {
                    let key = TaskKey {
                        panel: panel.clone(),
                        run: run.clone(),
                    };
                    icons.push(icon_of(line, keys.len(), &key, self.tasks.read(cx)));
                    keys.push(key);
                }
            }
            changed.push((editor, icons, keys, (version, seen)));
        }
        for (editor, icons, keys, seen) in changed {
            let id = editor.entity_id();
            if icons.is_empty() && !self.gutter_runs.contains_key(&id) {
                continue;
            }
            let seen = Some(seen);
            self.gutter_runs.insert(id, GutterRuns { keys, seen });
            editor.update(cx, |editor, cx| {
                editor.replace_gutter_icons(&KINDS, icons, cx);
            });
        }
    }

    /// Something has started or ended: play buttons become stop ones and back, each on the line it
    /// is in now.
    pub(super) fn update_gutter_states(&mut self, cx: &mut Context<Self>) {
        if self.gutter_runs.is_empty() {
            return;
        }
        for (editor, _) in self.editors_in_folder(cx) {
            let Some(runs) = self.gutter_runs.get(&editor.entity_id()) else {
                continue;
            };
            let before = editor.update(cx, |editor, _| editor.gutter_icons().to_vec());
            let tasks = self.tasks.read(cx);
            let icons: Vec<_> = (before.iter())
                .filter(|icon| KINDS.contains(&icon.kind))
                .filter_map(|icon| {
                    Some(icon_of(icon.line, icon.id, runs.keys.get(icon.id)?, tasks))
                })
                .collect();
            if icons.iter().all(|icon| before.contains(icon)) {
                continue;
            }
            editor.update(cx, |editor, cx| {
                editor.replace_gutter_icons(&KINDS, icons, cx);
            });
        }
    }

    /// A click on an icon of the gutter of `editor`.
    pub(super) fn gutter_icon_clicked(
        &mut self,
        editor: &Entity<EditorView>,
        id: usize,
        kind: GutterIconKind,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !KINDS.contains(&kind) {
            return self.definitions.update(cx, |definitions, cx| {
                definitions.on_gutter_arrow(editor, id, position, window, cx)
            });
        }
        let key = (self.gutter_runs.get(&editor.entity_id()))
            .and_then(|runs| runs.keys.get(id))
            .cloned();
        if let Some(key) = key {
            self.toggle_task(key, window, cx);
        }
    }
}

fn icon_of(line: usize, id: usize, key: &TaskKey, tasks: &Tasks) -> GutterIcon {
    let command = key.run.title();
    let (kind, tooltip) = match tasks.find_running(key) {
        Some(_) => (
            GutterIconKind::Stop,
            t!("tasks.stop_command", command = command),
        ),
        None => (
            GutterIconKind::Run,
            t!("tasks.run_command", command = command),
        ),
    };
    GutterIcon {
        line,
        kind,
        id,
        tooltip: tooltip.as_ref().into(),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use ted_plugins::{Action, Item, PanelContent, Place, Row, Run};
    use telaio_text::Buffer;

    use super::{runs_in, same_text};

    #[test]
    fn the_runs_of_a_file() {
        let item = |path: &str, line, program: &str| {
            Row::Item(Item {
                place: Some(Place {
                    path: path.into(),
                    line,
                }),
                action: Some(Action::Run(Run {
                    program: program.into(),
                    args: Vec::new(),
                    dir: String::new(),
                })),
                ..Item::default()
            })
        };
        let mut opens = item("a", 9, "x");
        if let Row::Item(item) = &mut opens {
            item.action = Some(Action::Copy { text: "x".into() });
        }
        let content = PanelContent {
            rows: vec![
                item("a", 3, "x"),
                item("b", 4, "y"),
                item("a", 3, "again"),
                opens,
                item("a", 1, "z"),
            ],
            ..PanelContent::default()
        };
        let runs: Vec<_> = runs_in(&content, "a")
            .map(|(line, run)| (line, run.program.as_str()))
            .collect();
        assert_eq!(runs, [(2, "x"), (0, "z")]);
    }

    #[test]
    fn the_text_of_the_disk() {
        let buffer = Buffer::from_text("a\nñ\n");
        assert!(same_text(&buffer, "\u{feff}a\r\nñ\r\n"));
        assert!(!same_text(&buffer, "a\nñ"));
        assert!(!same_text(&buffer, "a\nn\n"));
    }
}
