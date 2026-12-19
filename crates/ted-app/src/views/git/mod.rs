//! The Git integration's glue (milestone 0.3.0, ported from Postino): detecting git, discovering
//! the opened folder's repository and reading its status, always on the background executor. The
//! results land in [`AppView::git`] (`telaio_git_ui::state`), which render reads.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::*;
use telaio_git::Executable;

use crate::state::launch::Target;
use telaio_git_ui::state::{
    GitAvailability, RepoState, change_rows, commit_counts, explorer_marks, needs_detection,
    wsl_distro_of,
};

use super::root::{AppView, DocumentView, SidePanel};
use crate::state::features::Feature;

mod branch_menu;
mod branches;
mod diff_view;
mod gutter;
mod history_view;
mod panel;
mod sync;
mod watch;
mod write;

pub(crate) use branch_menu::{MenuContext, new_branch_menu};
pub(crate) use branches::CheckoutChoice;
pub(crate) use diff_view::DiffView;
pub(crate) use history_view::HistoryView;
pub(crate) use panel::letter_color;

/// The git work in flight. Replacing a task drops the previous one, so only the latest result is
/// applied.
#[derive(Default)]
pub(crate) struct GitTasks {
    detect: Option<Task<()>>,
    discover: Option<Task<()>>,
    status: Option<Task<()>>,
    /// The write in flight (`write.rs`); the next one waits for it.
    write: Option<Task<()>>,
    /// The commit box's summary line being read.
    /// The branches being read for the menu (`branches.rs`).
    branches: Option<Task<()>>,
    /// The watcher of the open repository's `.git` folder (`watch.rs`).
    watcher: Option<watch::GitWatcher>,
}

impl AppView {
    /// Git was turned off (#170): stops reading the repository, forgets it, closes the Git panel
    /// and the diff and history tabs. A write in flight (a commit, a push) still ends.
    pub(crate) fn drop_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.git_tasks.detect = None;
        self.git_tasks.branches = None;
        self.discover_git_repo(cx);
        if self.side_panel == SidePanel::Git {
            self.side_panel = SidePanel::Files;
        }
        let ids: Vec<u64> = self
            .documents
            .items()
            .iter()
            .filter(|document| {
                matches!(
                    &document.view,
                    DocumentView::Diff(_) | DocumentView::History(_)
                )
            })
            .map(|document| document.id)
            .collect();
        // The diff's right side can have unsaved changes: closing it asks, as its cross does.
        for id in ids {
            self.close_document(id, window, cx);
        }
        cx.notify();
    }

    /// The executable the settings ask for.
    fn git_executable(&self) -> Executable {
        match &self.settings.git_executable {
            Some(path) => Executable::Path(path.clone()),
            None => Executable::Auto,
        }
    }

    /// The folder open in the explorer, `None` in file mode and while Git is off (#170).
    fn git_folder(&self) -> Option<&Path> {
        if !self.feature_on(Feature::Git) {
            return None;
        }
        match &self.target {
            Some(Target::Folder(root)) if self.explorer.is_some() => Some(root),
            _ => None,
        }
    }

    /// Detects git again (at startup and when its setting changes), then discovers the open
    /// folder's repository.
    pub(crate) fn detect_git(&mut self, cx: &mut Context<Self>) {
        if !self.feature_on(Feature::Git) {
            return;
        }
        let executable = self.git_executable();
        // A folder inside WSL uses the git of its distribution (`needs_detection`).
        let folder = self.git_folder().map(Path::to_path_buf);
        self.git.detected_for = wsl_distro_of(folder.as_deref());
        self.git.availability = GitAvailability::Detecting;
        self.git_tasks.detect = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(
                    async move { telaio_git::detect_for(&executable, folder.as_deref()) },
                )
                .await;
            let _ = this.update(cx, |view, cx| {
                view.git.availability = match result {
                    Ok(git) => {
                        match git.wsl_distro() {
                            Some(distro) => log::info!(
                                "git {} at {} in WSL {distro}",
                                git.version(),
                                git.path().display()
                            ),
                            None => {
                                log::info!("git {} at {}", git.version(), git.path().display())
                            }
                        }
                        GitAvailability::Ready(git)
                    }
                    Err(error) => {
                        log::warn!("git is not available: {error}");
                        GitAvailability::Missing(Arc::new(error))
                    }
                };
                view.discover_git_repo(cx);
                cx.notify();
            });
        }));
    }

    /// Finds the repository of the open folder, then reads its status. Called when a folder
    /// opens or closes and after git is detected again. Detects git first when the folder needs
    /// another one (a folder in another WSL distribution).
    pub(crate) fn discover_git_repo(&mut self, cx: &mut Context<Self>) {
        if needs_detection(
            self.settings.git_executable.is_none(),
            matches!(self.git.availability, GitAvailability::Detecting),
            self.git.detected_for.as_deref(),
            self.git_folder(),
        ) {
            // Clears the old repository below; the detection discovers the new one when it ends.
            self.detect_git(cx);
        }
        self.git.repo = RepoState::Unknown;
        self.git.branches = None;
        // A new explorer starts without marks.
        self.git.marks = Arc::default();
        self.git.ignored_dirs = Arc::default();
        self.git_tasks.status = None;
        self.git.collapsed.clear();
        self.git.sync.last_fetch = None;
        self.git_tasks.watcher = None;
        self.rebuild_git_rows(cx);
        let Some(root) = self.git_folder().map(Path::to_path_buf) else {
            self.git_tasks.discover = None;
            return;
        };
        let Some(git) = self.git.availability.git().cloned() else {
            self.git_tasks.discover = None;
            return;
        };
        self.git_tasks.discover = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { git.discover(&root) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.git.repo = match result {
                    Ok(Some(repo)) => {
                        log::debug!(
                            "git repository at {}, folder prefix {:?}",
                            repo.root().display(),
                            repo.prefix()
                        );
                        RepoState::Repo { repo, status: None }
                    }
                    Ok(None) => RepoState::NotARepo,
                    Err(error) => {
                        log::warn!("git repository discovery failed: {error}");
                        RepoState::failed(&error)
                    }
                };
                view.watch_git(cx);
                view.refresh_git_status(cx);
                view.load_branches(cx);
                cx.notify();
            });
        }));
    }

    /// The Trust button of an unsafe repository: adds it to `safe.directory` in the user's
    /// global git configuration, then looks for the repository again.
    pub(crate) fn trust_git_directory(&mut self, cx: &mut Context<Self>) {
        let (RepoState::Untrusted(directory), Some(git)) =
            (&self.git.repo, self.git.availability.git().cloned())
        else {
            return;
        };
        let directory = directory.clone();
        log::info!("trusting a repository owned by another user");
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { git.trust_directory(&directory) })
                .await;
            let _ = this.update(cx, |view, cx| match result {
                Ok(()) => view.discover_git_repo(cx),
                Err(error) => {
                    log::warn!("cannot trust the repository: {error}");
                    view.git.repo = RepoState::Error(error.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Reads `git status` again. The view is notified only when the status changed, so calling
    /// this on every focus or file change costs no frame while nothing changes.
    pub(crate) fn refresh_git_status(&mut self, cx: &mut Context<Self>) {
        self.read_git_status(false, cx);
    }

    /// [`Self::refresh_git_status`] after ted wrote to the repository: the diff, the gutters and
    /// the rest are read again even when the status is the same, as after reverting one block of
    /// a file that stays modified (#145).
    pub(crate) fn refresh_git_status_after_write(&mut self, cx: &mut Context<Self>) {
        self.read_git_status(true, cx);
    }

    fn read_git_status(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(repo) = self.git.repo().cloned() else {
            return;
        };
        self.git_tasks.status = Some(cx.spawn(async move |this, cx| {
            let reading = repo.clone();
            let result = cx
                .background_spawn(async move {
                    let started = std::time::Instant::now();
                    let status = reading.status();
                    // Folders git ignores whole, for the explorer's orange (#148). A failure
                    // only leaves them uncolored.
                    let ignored: HashSet<PathBuf> = reading
                        .ignored_dirs()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|dir| reading.root().join(dir))
                        .collect();
                    log::debug!("git status read in {:?}", started.elapsed());
                    (status, ignored)
                })
                .await;
            let (result, ignored) = result;
            let _ = this.update(cx, |view, cx| {
                // The folder may have changed while git ran.
                let same_repo = view
                    .git
                    .repo()
                    .is_some_and(|current| current.root() == repo.root());
                if !same_repo {
                    return;
                }
                if *view.git.ignored_dirs != ignored {
                    let ignored = Arc::new(ignored);
                    view.git.ignored_dirs = ignored.clone();
                    if let Some((explorer, _)) = &view.explorer {
                        explorer.update(cx, |explorer, cx| explorer.set_ignored_dirs(ignored, cx));
                    }
                }
                match result {
                    Ok(status) => {
                        if let RepoState::Repo {
                            status: current, ..
                        } = &mut view.git.repo
                            && (force || current.as_deref() != Some(&status))
                        {
                            *current = Some(Arc::new(status));
                            view.rebuild_git_rows(cx);
                            view.reload_git_diff(cx);
                            view.update_git_history(cx);
                            view.update_all_gutters(cx);
                            // A commit, checkout or fetch made anywhere moves the branches too.
                            view.load_branches(cx);
                            cx.notify();
                        }
                    }
                    Err(error) => {
                        log::warn!("git status failed: {error}");
                        view.git.repo = RepoState::failed(&error);
                        view.rebuild_git_rows(cx);
                        cx.notify();
                    }
                }
            });
        }));
    }

    /// Rebuilds the panel's rows from the last status and the foldings. Never called in render.
    pub(crate) fn rebuild_git_rows(&mut self, cx: &mut App) {
        // A file that is no longer changed forgets its checks.
        if let Some(status) = self.git.status().map(|(_, status)| status.clone()) {
            let changed: HashSet<&str> = status
                .entries
                .iter()
                .map(|entry| entry.path.as_str())
                .collect();
            let mut selection = std::mem::take(&mut self.git.selection);
            selection.retain_changed(&changed);
            self.git.selection = selection;
        }
        let selection = &self.git.selection;
        let (rows, order, counts, marks) = match self.git.status() {
            Some((repo, status)) => (
                change_rows(
                    status,
                    repo.prefix(),
                    &self.git.collapsed,
                    self.git.flat,
                    selection,
                ),
                file_order(&change_rows(
                    status,
                    repo.prefix(),
                    &HashSet::new(),
                    self.git.flat,
                    selection,
                )),
                commit_counts(status, repo.prefix(), selection),
                explorer_marks(status, repo.prefix()),
            ),
            None => (
                Vec::new(),
                Default::default(),
                Default::default(),
                Default::default(),
            ),
        };
        self.git.rows = Arc::new(rows);
        self.git.file_order = Arc::new(order);
        self.git.commit.counts = counts;
        let marks = Arc::new(marks);
        if *marks != *self.git.marks {
            self.git.marks = marks.clone();
            if let Some((explorer, _)) = &self.explorer {
                explorer.update(cx, |explorer, cx| explorer.set_git_marks(marks, cx));
            }
        }
    }
}

/// The place of each file of `rows` among the files, by its path in the repository.
fn file_order(rows: &[telaio_git_ui::state::ChangeRow]) -> HashMap<String, usize> {
    rows.iter()
        .filter(|row| matches!(row.kind, telaio_git_ui::state::ChangeRowKind::File { .. }))
        .filter_map(|row| row.repo_paths.first().cloned())
        .enumerate()
        .map(|(index, path)| (path, index))
        .collect()
}
