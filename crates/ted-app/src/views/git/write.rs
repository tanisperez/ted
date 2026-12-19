//! The git commands that change the repository (discard, revert a block, init) on [`GitModel`]:
//! they run one at a time on the background executor, and the status is read again when each one
//! ends. A failure shows git's own message in a notification. Then `AppView`'s side: opening the
//! diff and history tabs.

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_git::GitError;

use std::collections::HashSet;

use crate::state::git_diff::neighbour;
use crate::state::launch::Target;
use telaio_git_ui::state::{ChangeRowKind, RepoState, change_rows};

use super::super::root::DocumentView;
use super::{DiffView, GitEvent, GitModel, HistoryView};

use super::super::root::AppView;

impl GitModel {
    /// Runs `write` on the background executor after the write in flight, if any, then reads the
    /// status again. A failure shows git's own message in a notification.
    pub(crate) fn run_write(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        write: impl FnOnce() -> Result<(), GitError> + Send + 'static,
    ) {
        let previous = self.tasks.write.take();
        self.tasks.write = Some(cx.spawn_in(window, async move |this, cx| {
            if let Some(previous) = previous {
                previous.await;
            }
            let result = cx.background_spawn(async move { write() }).await;
            let _ = this.update_in(cx, |model, window, cx| {
                if let Err(error) = result {
                    show_error(&error.to_string(), window, cx);
                }
                model.refresh_status_after_write(cx);
                // A discard or a revert rewrote files that may be open in other tabs.
                cx.emit(GitEvent::FilesWritten);
                cx.notify();
            });
        }));
    }

    /// Runs `git init` in the folder, then discovers the new repository.
    pub(crate) fn init_repository(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(git), Some(root)) = (self.state.availability.git().cloned(), self.folder.clone())
        else {
            return;
        };
        if !matches!(self.state.repo, RepoState::NotARepo) {
            return;
        }
        self.tasks.write = Some(cx.spawn_in(window, async move |this, cx| {
            let result = cx.background_spawn(async move { git.init(&root) }).await;
            let _ = this.update_in(cx, |model, window, cx| {
                match result {
                    Ok(()) => log::info!("initialized a git repository in the folder"),
                    Err(error) => show_error(&error.to_string(), window, cx),
                }
                model.discover(cx);
                cx.notify();
            });
        }));
    }
}

/// Shows a failed git command: its own message, verbatim, in a notification.
pub(crate) fn show_error(message: &str, window: &mut Window, cx: &mut App) {
    log::warn!("git command failed: {message}");
    window.push_notification(
        Notification::error(message.to_string()).title(t!("git.error.title").into_owned()),
        cx,
    );
}

impl AppView {
    /// Shows the diff of a changed file in the diff tab, opening it or reusing it.
    pub(crate) fn open_git_diff(
        &mut self,
        repo_path: String,
        path: String,
        letter: char,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.git.read(cx).state.repo().cloned() else {
            return;
        };
        if let Some(index) = self
            .documents
            .position(|document| matches!(document.view, DocumentView::Diff(_)))
        {
            // Another file in the same tab: unsaved edits of the comparer's right side first.
            let unsaved: Vec<_> = self.documents.items()[index]
                .saved_editor(cx)
                .into_iter()
                .collect();
            self.confirm_discard(unsaved, window, cx, move |this, window, cx| {
                if let Some(document) = this.documents.get_mut(index)
                    && let DocumentView::Diff(diff) = &document.view
                {
                    let diff = diff.clone();
                    let title = diff.update(cx, |diff, cx| {
                        diff.show(repo, repo_path, path, letter, cx);
                        diff.title()
                    });
                    document.title = Some(title);
                }
                this.activate_document(index, window, cx);
                cx.notify();
            });
            return;
        }
        let app = cx.weak_entity();
        let git = self.git.downgrade();
        let diff = cx.new(|cx| DiffView::new(repo, repo_path, path, letter, app, git, cx));
        let title = diff.read(cx).title();
        self.open_document_view(DocumentView::Diff(diff), Some(title), window, cx);
    }

    /// Shows the change of `repo_path` in commit `oid` in the diff tab, read only (`F4` from the
    /// history, #169), opening the tab or reusing it.
    pub(crate) fn open_commit_diff(
        &mut self,
        oid: String,
        repo_path: String,
        letter: char,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.git.read(cx).state.repo().cloned() else {
            return;
        };
        if let Some(index) = self
            .documents
            .position(|document| matches!(document.view, DocumentView::Diff(_)))
        {
            let unsaved: Vec<_> = self.documents.items()[index]
                .saved_editor(cx)
                .into_iter()
                .collect();
            self.confirm_discard(unsaved, window, cx, move |this, window, cx| {
                if let Some(document) = this.documents.get_mut(index)
                    && let DocumentView::Diff(diff) = &document.view
                {
                    let diff = diff.clone();
                    let title = diff.update(cx, |diff, cx| {
                        diff.show_commit(repo, oid, repo_path, letter, cx);
                        diff.title()
                    });
                    document.title = Some(title);
                }
                this.activate_document(index, window, cx);
                cx.notify();
            });
            return;
        }
        let app = cx.weak_entity();
        let git = self.git.downgrade();
        let diff =
            cx.new(|cx| DiffView::for_commit(repo, oid, repo_path, letter, app, git, false, cx));
        let title = diff.read(cx).title();
        self.open_document_view(DocumentView::Diff(diff), Some(title), window, cx);
    }

    /// Shows the history tab, opening it when needed.
    pub(crate) fn open_git_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((repo, head)) = self
            .git
            .read(cx)
            .state
            .status()
            .map(|(repo, status)| (repo.clone(), status.head_oid.clone()))
        else {
            return;
        };
        if let Some(index) = self
            .documents
            .position(|document| matches!(document.view, DocumentView::History(_)))
        {
            self.activate_document(index, window, cx);
            cx.notify();
            return;
        }
        let app = cx.weak_entity();
        let layout = self.history_layout;
        let git = self.git.downgrade();
        let history = cx.new(|cx| HistoryView::new(repo, head, app, git, layout, window, cx));
        self.open_document_view(
            DocumentView::History(history),
            Some(HistoryView::title()),
            window,
            cx,
        );
    }

    /// Tells the history tab where `HEAD` is now: it reads the log again when it moved.
    pub(crate) fn update_git_history(&mut self, cx: &mut Context<Self>) {
        let head = self
            .git
            .read(cx)
            .state
            .status()
            .and_then(|(_, status)| status.head_oid.clone());
        for document in self.documents.items() {
            if let DocumentView::History(history) = &document.view {
                let head = head.clone();
                history.update(cx, |history, cx| history.head_changed(head, cx));
            }
        }
    }

    /// Reads the diff tab's patch again, after a status change.
    pub(crate) fn reload_git_diff(&mut self, cx: &mut Context<Self>) {
        for document in self.documents.items() {
            if let DocumentView::Diff(diff) = &document.view
                && !diff.read(cx).is_commit()
            {
                diff.update(cx, |diff, cx| diff.reload(cx));
            }
        }
    }

    /// Opens a changed file of the panel in its tab. `path` is relative to the open folder.
    pub(crate) fn open_changed_file_at(
        &mut self,
        path: &str,
        line: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(Target::Folder(root)) = &self.target else {
            return;
        };
        let path = root.join(path);
        let open = self
            .documents
            .position(|document| document.path.as_deref() == Some(path.as_path()));
        let loaded = open.and_then(|index| {
            let document = self.documents.items().get(index)?;
            document.editor().cloned().map(|editor| (index, editor))
        });
        match (loaded, line) {
            (Some((index, editor)), Some(line)) => {
                self.activate_document(index, window, cx);
                super::super::find_files_app::cursor_to_line(&editor, line, window, cx);
            }
            (_, line) => {
                self.pending_line = line.map(|line| (path.clone(), line));
                self.open_path(&path, window, cx);
            }
        }
    }

    /// `F7` past the last block, or `Shift+F7` before the first: the diff of the next or previous
    /// changed file in the Git panel's order, folded folders included, landing on its first block
    /// (or its last, going back). Nothing past the first or last file.
    pub(crate) fn open_neighbour_diff(
        &mut self,
        repo_path: &str,
        forward: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let git = &self.git.read(cx).state;
        let Some((repo, status)) = git.status() else {
            return;
        };
        let files: Vec<(String, String, char)> = change_rows(
            status,
            repo.prefix(),
            &HashSet::new(),
            git.flat,
            &git.selection,
        )
        .into_iter()
        .filter_map(|row| match row.kind {
            ChangeRowKind::File { letter, .. } => {
                let repo_path = row.repo_paths.first()?.clone();
                Some((repo_path, row.path, letter))
            }
            _ => None,
        })
        .collect();
        let Some(current) = files.iter().position(|(path, _, _)| path == repo_path) else {
            return;
        };
        let Some((repo_path, path, letter)) = neighbour(&files, current, forward).cloned() else {
            return;
        };
        if !forward
            && let Some(diff) =
                self.documents
                    .items()
                    .iter()
                    .find_map(|document| match &document.view {
                        DocumentView::Diff(diff) => Some(diff.clone()),
                        _ => None,
                    })
        {
            diff.update(cx, |diff, _| diff.land_on_last());
        }
        // The panel follows: its row is selected and brought into sight (#194), while the focus
        // stays in the diff for F7 to go on.
        if let Some(index) = self
            .git
            .read(cx)
            .state
            .rows
            .iter()
            .position(|row| row.repo_paths.first() == Some(&repo_path))
        {
            self.git_scroll
                .scroll_to_item(index, ScrollStrategy::Nearest);
        }
        self.open_git_diff(repo_path, path, letter, window, cx);
    }

    /// The file of the active tab when it is a diff of the work tree, by its path in the
    /// repository.
    pub(crate) fn active_diff_path(&self, cx: &App) -> Option<String> {
        match &self.documents.active()?.view {
            DocumentView::Diff(diff) => diff.read(cx).working_repo_path().map(str::to_string),
            _ => None,
        }
    }
}
