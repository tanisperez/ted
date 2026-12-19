//! The Git integration (milestone 0.3.0, ported from Postino): [`GitModel`], an entity that
//! detects git, discovers the open folder's repository, reads its status and runs every git
//! command on the background executor, with the plain state of `telaio_git_ui`. `AppView` holds
//! one, gives it the folder and the settings and follows its [`GitEvent`]s; the views read it.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_git::Executable;
use telaio_git_ui::state::{
    GitAvailability, GitState, RepoState, change_rows, commit_counts, explorer_marks,
    needs_detection, wsl_distro_of,
};

mod branch_menu;
mod branches;
mod diff_view;
mod gutter;
mod history_view;
mod host;
mod panel;
mod sync;
mod watch;
mod write;

pub(crate) use branch_menu::{MenuContext, new_branch_menu};
pub(crate) use branches::CheckoutChoice;
pub(crate) use diff_view::DiffView;
pub(crate) use history_view::HistoryView;
pub(crate) use host::git_config;
pub(crate) use panel::{GitHost, GitPanel, letter_color};

/// The git work in flight. Replacing a task drops the previous one, so only the latest result is
/// applied.
#[derive(Default)]
pub(crate) struct GitTasks {
    detect: Option<Task<()>>,
    discover: Option<Task<()>>,
    status: Option<Task<()>>,
    /// The write in flight (`write.rs`); the next one waits for it.
    write: Option<Task<()>>,
    /// The branches being read for the menu (`branches.rs`).
    branches: Option<Task<()>>,
    /// The watcher of the open repository's `.git` folder (`watch.rs`).
    watcher: Option<watch::GitWatcher>,
}

/// What the app's settings say about git, given to the model by the app.
#[derive(Debug, Clone)]
pub(crate) struct GitConfig {
    /// The git executable to use.
    pub executable: Executable,
    /// Whether getting the focus back fetches (at most every five minutes).
    pub fetch_automatically: bool,
    /// Whether a push lists its commits and asks first.
    pub confirm_push: bool,
    /// Whether discarding changes asks first.
    pub confirm_discard: bool,
    /// Whether Ctrl+Enter in the commit message commits and pushes, instead of only committing.
    pub enter_pushes: bool,
    /// The start of the message of the stashes the app makes itself on "Stash and check out",
    /// followed by the branch name. Tells them apart from the user's own stashes.
    pub auto_stash_prefix: &'static str,
}

impl Default for GitConfig {
    fn default() -> Self {
        Self {
            executable: Executable::Auto,
            fetch_automatically: false,
            confirm_push: true,
            confirm_discard: true,
            enter_pushes: false,
            auto_stash_prefix: "auto:",
        }
    }
}

/// What changed in the model, for the app to follow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitEvent {
    /// The status was read and it changed, or a write forced it: the diff, the history and the
    /// gutter marks follow.
    StatusChanged,
    /// The explorer's status letters changed ([`GitState::marks`]).
    MarksChanged,
    /// The folders git ignores whole changed ([`GitState::ignored_dirs`]).
    IgnoredDirsChanged,
    /// The branches were read again.
    BranchesChanged,
    /// A checkout, a pull or a branch command moved `HEAD`: files on disk may have changed.
    HeadMoved,
    /// A write (a discard, a revert) rewrote files of the work tree.
    FilesWritten,
    /// The checks of the next commit changed: the comparer's checks follow.
    SelectionChanged,
}

/// The Git integration of a window: git's availability, the open folder's repository and its
/// status, the panel's rows and selection, the commit box, the command in flight, and the
/// operations that change them, all run on the background executor. The app gives it the folder
/// ([`Self::set_folder`]) and the settings ([`Self::set_config`]), follows its [`GitEvent`]s,
/// and repaints when it notifies.
pub(crate) struct GitModel {
    /// What render reads.
    pub state: GitState,
    /// The folder whose repository is shown, `None` with no folder or with Git off.
    folder: Option<PathBuf>,
    config: GitConfig,
    tasks: GitTasks,
    /// The commit message.
    pub commit_input: Entity<TextareaState>,
    /// The choice of the checkout dialog while it is open.
    pub checkout_choice: CheckoutChoice,
}

impl EventEmitter<GitEvent> for GitModel {}

impl GitModel {
    pub(crate) fn new(config: GitConfig, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let commit_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(t!("git.commit.placeholder"))
                .auto_grow(3, 10)
        });
        // The commit buttons are enabled by the message, so its edits repaint the panel.
        cx.subscribe(&commit_input, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            state: GitState::default(),
            folder: None,
            config,
            tasks: GitTasks::default(),
            commit_input,
            checkout_choice: CheckoutChoice::default(),
        }
    }

    /// The settings changed. Detecting git again is the caller's choice ([`Self::detect`]).
    pub(crate) fn set_config(&mut self, config: GitConfig) {
        self.config = config;
    }

    /// The settings the model was given.
    pub(crate) fn config(&self) -> &GitConfig {
        &self.config
    }

    /// Shows the repository of `folder` (`None`: no folder, file mode, or Git off), discovering
    /// it again.
    pub(crate) fn set_folder(&mut self, folder: Option<PathBuf>, cx: &mut Context<Self>) {
        self.folder = folder;
        self.discover(cx);
    }

    /// Sets the folder without discovering it, for a detection that discovers when it ends.
    pub(crate) fn set_folder_quietly(&mut self, folder: Option<PathBuf>) {
        self.folder = folder;
    }

    /// Git was turned off: stops reading the repository and forgets it. A write in flight (a
    /// commit, a push) still ends.
    pub(crate) fn clear(&mut self, cx: &mut Context<Self>) {
        self.tasks.detect = None;
        self.tasks.branches = None;
        self.set_folder(None, cx);
    }

    /// Detects git again (at startup and when its setting changes), then discovers the open
    /// folder's repository.
    pub(crate) fn detect(&mut self, cx: &mut Context<Self>) {
        let executable = self.config.executable.clone();
        // A folder inside WSL uses the git of its distribution (`needs_detection`).
        let folder = self.folder.clone();
        self.state.detected_for = wsl_distro_of(folder.as_deref());
        self.state.availability = GitAvailability::Detecting;
        self.tasks.detect = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(
                    async move { telaio_git::detect_for(&executable, folder.as_deref()) },
                )
                .await;
            let _ = this.update(cx, |model, cx| {
                model.state.availability = match result {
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
                model.discover(cx);
                cx.notify();
            });
        }));
    }

    /// Finds the repository of the folder, then reads its status. Called when a folder opens or
    /// closes and after git is detected again. Detects git first when the folder needs another
    /// one (a folder in another WSL distribution).
    fn discover(&mut self, cx: &mut Context<Self>) {
        if needs_detection(
            matches!(self.config.executable, Executable::Auto),
            matches!(self.state.availability, GitAvailability::Detecting),
            self.state.detected_for.as_deref(),
            self.folder.as_deref(),
        ) {
            // Clears the old repository below; the detection discovers the new one when it ends.
            self.detect(cx);
        }
        self.state.repo = RepoState::Unknown;
        self.state.branches = None;
        // A new explorer starts without marks.
        self.state.marks = Arc::default();
        self.state.ignored_dirs = Arc::default();
        self.tasks.status = None;
        self.state.collapsed.clear();
        self.state.sync.last_fetch = None;
        self.tasks.watcher = None;
        self.rebuild_rows(cx);
        cx.notify();
        let Some(root) = self.folder.clone() else {
            self.tasks.discover = None;
            return;
        };
        let Some(git) = self.state.availability.git().cloned() else {
            self.tasks.discover = None;
            return;
        };
        self.tasks.discover = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { git.discover(&root) })
                .await;
            let _ = this.update(cx, |model, cx| {
                model.state.repo = match result {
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
                model.watch(cx);
                model.refresh_status(cx);
                model.load_branches(cx);
                cx.notify();
            });
        }));
    }

    /// The Trust button of an unsafe repository: adds it to `safe.directory` in the user's
    /// global git configuration, then looks for the repository again.
    pub(crate) fn trust_directory(&mut self, cx: &mut Context<Self>) {
        let (RepoState::Untrusted(directory), Some(git)) =
            (&self.state.repo, self.state.availability.git().cloned())
        else {
            return;
        };
        let directory = directory.clone();
        log::info!("trusting a repository owned by another user");
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { git.trust_directory(&directory) })
                .await;
            let _ = this.update(cx, |model, cx| match result {
                Ok(()) => model.discover(cx),
                Err(error) => {
                    log::warn!("cannot trust the repository: {error}");
                    model.state.repo = RepoState::Error(error.to_string());
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Reads `git status` again. The model notifies only when the status changed, so calling
    /// this on every focus or file change costs no frame while nothing changes.
    pub(crate) fn refresh_status(&mut self, cx: &mut Context<Self>) {
        self.read_status(false, cx);
    }

    /// [`Self::refresh_status`] after the app wrote to the repository: the diff, the gutters and
    /// the rest are read again even when the status is the same, as after reverting one block of
    /// a file that stays modified (#145).
    pub(crate) fn refresh_status_after_write(&mut self, cx: &mut Context<Self>) {
        self.read_status(true, cx);
    }

    fn read_status(&mut self, force: bool, cx: &mut Context<Self>) {
        let Some(repo) = self.state.repo().cloned() else {
            return;
        };
        self.tasks.status = Some(cx.spawn(async move |this, cx| {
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
            let _ = this.update(cx, |model, cx| {
                // The folder may have changed while git ran.
                let same_repo = model
                    .state
                    .repo()
                    .is_some_and(|current| current.root() == repo.root());
                if !same_repo {
                    return;
                }
                if *model.state.ignored_dirs != ignored {
                    model.state.ignored_dirs = Arc::new(ignored);
                    cx.emit(GitEvent::IgnoredDirsChanged);
                }
                match result {
                    Ok(status) => {
                        if let RepoState::Repo {
                            status: current, ..
                        } = &mut model.state.repo
                            && (force || current.as_deref() != Some(&status))
                        {
                            *current = Some(Arc::new(status));
                            model.rebuild_rows(cx);
                            cx.emit(GitEvent::StatusChanged);
                            // A commit, checkout or fetch made anywhere moves the branches too.
                            model.load_branches(cx);
                            cx.notify();
                        }
                    }
                    Err(error) => {
                        log::warn!("git status failed: {error}");
                        model.state.repo = RepoState::failed(&error);
                        model.rebuild_rows(cx);
                        cx.notify();
                    }
                }
            });
        }));
    }

    /// Rebuilds the panel's rows from the last status, the foldings and the selection. Never
    /// called in render. Notifies, and emits [`GitEvent::MarksChanged`] when the explorer's
    /// letters changed.
    pub(crate) fn rebuild_rows(&mut self, cx: &mut Context<Self>) {
        let git = &mut self.state;
        // A file that is no longer changed forgets its checks.
        if let Some(status) = git.status().map(|(_, status)| status.clone()) {
            let changed: HashSet<&str> = status
                .entries
                .iter()
                .map(|entry| entry.path.as_str())
                .collect();
            git.selection.retain_changed(&changed);
        }
        let selection = &git.selection;
        let (rows, order, counts, marks) = match git.status() {
            Some((repo, status)) => (
                change_rows(status, repo.prefix(), &git.collapsed, git.flat, selection),
                file_order(&change_rows(
                    status,
                    repo.prefix(),
                    &HashSet::new(),
                    git.flat,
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
        git.rows = Arc::new(rows);
        git.file_order = Arc::new(order);
        git.commit.counts = counts;
        if marks != *git.marks {
            git.marks = Arc::new(marks);
            cx.emit(GitEvent::MarksChanged);
        }
        cx.notify();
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
