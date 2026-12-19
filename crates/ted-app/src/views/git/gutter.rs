//! Fills the editors' git change marks (`telaio_git_ui::gutter`). Only a file the status lists as
//! changed costs a `git diff`; a clean file gets no marks without running git. The diff runs on
//! the background executor and its marks are kept only while the buffer is still the text that
//! was on disk: an edit hides them until the next save.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::*;
use telaio_git::{Change, DiffSource, parse_file_diff};

use crate::state::launch::Target;
use telaio_git_ui::gutter::{GitMarks, gutter_marks};
use telaio_git_ui::state::{ChangeRowKind, change_rows};

use super::super::root::{AppView, DocumentView};
use telaio_editor::views::editor::EditorView;

impl AppView {
    /// Reads the marks of every open editor again, after a status change.
    pub(crate) fn update_all_gutters(&mut self, cx: &mut Context<Self>) {
        let editors: Vec<_> = self
            .documents
            .items()
            .iter()
            .filter_map(|document| document.editor().cloned())
            .collect();
        for editor in editors {
            self.update_gutter(&editor, cx);
        }
    }

    /// Reads the marks of `editor` again, after it was loaded or saved. Only a file's tab has
    /// them: the diff's right side shows its changes itself (#144).
    pub(crate) fn update_gutter(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let file_tab = self
            .documents
            .items()
            .iter()
            .any(|document| document.editor() == Some(editor));
        if !file_tab {
            return;
        }
        let state = &editor.read(cx).state;
        let version = state.buffer.version();
        let path = state.path.clone();
        let dirty = state.has_unsaved();
        let had_marks = state.git_marks.is_some();
        let target = match (&path, self.repo_path_of(path.as_deref(), cx)) {
            (Some(_), Some(repo_path)) if !dirty => Some(repo_path),
            _ => None,
        };
        let Some((repo, repo_path)) = target.and_then(|repo_path| {
            let (repo, status) = self.git.read(cx).state.status()?;
            let changed = status.entries.iter().any(|entry| {
                entry.path == repo_path && !entry.untracked && entry.worktree != Change::Deleted
            });
            changed.then(|| (repo.clone(), repo_path))
        }) else {
            if had_marks {
                editor.update(cx, |editor, cx| {
                    editor.state.git_marks = None;
                    cx.notify();
                });
            }
            return;
        };
        let editor = editor.downgrade();
        cx.spawn(async move |_, cx| {
            let marks = cx
                .background_spawn(async move {
                    repo.diff(&repo_path, &DiffSource::HeadToWorkTree)
                        .map(|patch| gutter_marks(&parse_file_diff(&patch)))
                })
                .await;
            let marks = match marks {
                Ok(marks) => marks,
                Err(error) => {
                    log::warn!("reading the gutter marks failed: {error}");
                    return;
                }
            };
            let _ = editor.update(cx, |editor, cx| {
                if editor.state.buffer.version() == version {
                    editor.state.git_marks = Some(GitMarks {
                        version,
                        marks: Arc::new(marks),
                    });
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The change panel's Show diff: the diff tab of the editor's file, on the change at `line`
    /// (#150).
    pub(crate) fn show_change_diff(
        &mut self,
        editor: &Entity<EditorView>,
        line: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = editor.read(cx).state.path.clone();
        let Some(repo_path) = self.repo_path_of(path.as_deref(), cx) else {
            return;
        };
        let git = &self.git.read(cx).state;
        let Some((repo, status)) = git.status() else {
            return;
        };
        let Some((path, letter)) = change_rows(
            status,
            repo.prefix(),
            &HashSet::new(),
            git.flat,
            &git.selection,
        )
        .into_iter()
        .find_map(|row| match row.kind {
            ChangeRowKind::File { letter, .. } if row.repo_paths.first() == Some(&repo_path) => {
                Some((row.path, letter))
            }
            _ => None,
        }) else {
            return;
        };
        self.open_git_diff(repo_path, path, letter, window, cx);
        if let Some(diff) =
            self.documents
                .items()
                .iter()
                .find_map(|document| match &document.view {
                    DocumentView::Diff(diff) => Some(diff.clone()),
                    _ => None,
                })
        {
            diff.update(cx, |diff, _| diff.land_on_line(line));
        }
    }

    /// Gives the open comparer the checks of its blocks again, after the selection changed.
    pub(crate) fn update_diff_checks(&mut self, cx: &mut App) {
        for document in self.documents.items() {
            if let DocumentView::Diff(diff) = &document.view {
                diff.update(cx, |diff, cx| diff.sync_checks(cx));
            }
        }
    }

    /// The path of `path` relative to the repository root, `/` separated, when it is inside the
    /// open folder's repository.
    fn repo_path_of(&self, path: Option<&Path>, cx: &App) -> Option<String> {
        let (repo, Some(Target::Folder(root))) = (self.git.read(cx).state.repo()?, &self.target)
        else {
            return None;
        };
        let relative = path?.strip_prefix(root).ok()?;
        let mut parts: Vec<String> = Vec::new();
        if !repo.prefix().is_empty() {
            parts.push(repo.prefix().to_string());
        }
        parts.extend(
            relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned()),
        );
        Some(parts.join("/"))
    }
}
