//! The tabs of each folder, by Git branch (#214): opening a folder brings back the ones it had,
//! and changing branch, from ted or outside it, shows those of the new one. The lists are
//! `state::session`'s. A tab with unsaved changes never closes here, nor one that is not a file
//! (a diff, the history). Restored files are read when their tab first shows, so a folder with
//! many tabs opens as fast as with one.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::*;
use telaio_git::Head;
use telaio_git_ui::state::{GitAvailability, RepoState};

use crate::state::features::Feature;
use crate::state::session::{self, FolderSession, TabList};

use super::root::{AppView, Document};

/// How long the tabs must stay still before they are saved: going through them with `Ctrl+Tab`
/// writes once.
const SAVE_DELAY: Duration = Duration::from_millis(500);

/// The session of the open folder.
#[derive(Default)]
pub(crate) struct Session {
    /// The lists of the folder, `None` without a folder, until they are read, or with the
    /// `restore_tabs` setting off.
    saved: Option<FolderSession>,
    /// The branch the open tabs belong to, `None` until Git says it.
    branch: Option<String>,
    /// The branch of the list shown when the folder opened, before Git said the current one.
    restored: Option<String>,
    /// The restored documents whose file is not read yet.
    unread: HashSet<u64>,
    /// The folder's lists being read, or the files of a list being checked.
    showing: Option<Task<()>>,
    /// The save waiting for [`SAVE_DELAY`].
    saving: Option<Task<()>>,
}

impl AppView {
    /// A folder was opened, with no tabs yet: reads its lists and shows the last one used, or
    /// the one of the current branch when Git was faster.
    pub(crate) fn start_session(
        &mut self,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.session = Session::default();
        if !self.settings.restore_tabs {
            return;
        }
        self.session.showing = Some(cx.spawn_in(window, async move |this, cx| {
            let saved = cx
                .background_spawn(async move { session::load(&folder) })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.session.showing = None;
                let branch = view.current_branch(cx);
                let list = branch
                    .and_then(|branch| saved.list(&branch))
                    .or_else(|| saved.lists.first())
                    .cloned();
                view.session.saved = Some(saved);
                match list {
                    Some(list) => {
                        view.session.restored = Some(list.branch.clone());
                        view.show_list(list, Some(Vec::new()), window, cx);
                    }
                    None => view.follow_branch(window, cx),
                }
            });
        }));
    }

    /// The branch whose tabs are the open ones: empty without a repository, `None` while Git has
    /// not said it. A detached `HEAD` (a rebase, a bisect) stays with the branch it comes from.
    fn current_branch(&self, cx: &App) -> Option<String> {
        let previous = || {
            let session = &self.session;
            let branch = session.branch.as_ref().or(session.restored.as_ref());
            Some(branch.cloned().unwrap_or_default())
        };
        if !self.feature_on(Feature::Git) {
            return previous();
        }
        let state = &self.git.read(cx).state;
        match &state.repo {
            RepoState::Repo {
                status: Some(status),
                ..
            } => match &status.head {
                Head::Branch(name) | Head::Unborn(name) => Some(name.clone()),
                Head::Detached(_) => previous(),
            },
            RepoState::Repo { status: None, .. } => None,
            RepoState::Unknown => match state.availability {
                GitAvailability::Missing(_) => previous(),
                _ => None,
            },
            RepoState::NotARepo => Some(String::new()),
            RepoState::Error(_) | RepoState::Untrusted(_) => previous(),
        }
    }

    /// Git's state changed: with another branch, keeps the open tabs as the old one's and shows
    /// the new one's. A branch never seen keeps the open tabs. Cheap while the branch is the same.
    pub(crate) fn follow_branch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.saved.is_none() || self.session.showing.is_some() {
            return;
        }
        let Some(branch) = self.current_branch(cx) else {
            return;
        };
        if self.session.branch.as_ref() == Some(&branch) {
            return;
        }
        let first = self.session.branch.is_none();
        // The tabs of the branch left behind, before they change.
        self.record_tabs();
        self.session.branch = Some(branch.clone());
        let list = self
            .session
            .saved
            .as_ref()
            .and_then(|saved| saved.list(&branch))
            .cloned();
        match list {
            // Already the ones shown.
            Some(_) if first && self.session.restored.as_ref() == Some(&branch) => {
                self.tabs_changed(cx)
            }
            Some(list) => {
                log::debug!("showing the tabs of another branch");
                // Just after opening the folder, only the tabs restored for the wrong branch
                // close, not those the user opened meanwhile.
                let closing = first.then(|| {
                    let restored = self.session.restored.clone().unwrap_or_default();
                    let saved = self.session.saved.as_ref();
                    saved
                        .and_then(|saved| saved.list(&restored))
                        .map(|list| list.files.clone())
                        .unwrap_or_default()
                });
                self.show_list(list, closing, window, cx);
            }
            None => self.tabs_changed(cx),
        }
    }

    /// Shows the files of `list` that still exist, in its order. Of the other tabs, closes the
    /// files in `closing` (every file with `None`).
    fn show_list(
        &mut self,
        list: TabList,
        closing: Option<Vec<PathBuf>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.session.saving = None;
        self.session.showing = Some(cx.spawn_in(window, async move |this, cx| {
            let list = cx
                .background_spawn(async move {
                    let mut list = list;
                    list.files.retain(|path| path.is_file());
                    list
                })
                .await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.session.showing = None;
                view.replace_tabs(list, closing, window, cx);
                // The branch may have changed again meanwhile.
                view.follow_branch(window, cx);
            });
        }));
    }

    fn replace_tabs(
        &mut self,
        list: TabList,
        closing: Option<Vec<PathBuf>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // What the user opened while the folder was being read stays in front, and so does a tab
        // that is not a file.
        let keep_active = self
            .documents
            .active()
            .filter(|document| document.path.is_none() || closing.is_some())
            .map(|document| document.id);
        let mut old = self.documents.clear();
        for path in list.files {
            let open = old
                .iter()
                .position(|document| document.path.as_ref() == Some(&path));
            let document = match open {
                Some(index) => old.remove(index),
                None => {
                    let document = self.unread_document(path);
                    self.session.unread.insert(document.id);
                    document
                }
            };
            self.documents.open(document);
        }
        let mut closed = Vec::new();
        for document in old {
            let closes = document.path.as_ref().is_some_and(|path| {
                closing
                    .as_ref()
                    .is_none_or(|closing| closing.contains(path))
            }) && !document
                .saved_editor(cx)
                .is_some_and(|editor| editor.read(cx).state.has_unsaved());
            if closes {
                self.session.unread.remove(&document.id);
                closed.extend(document.editor().cloned());
            } else {
                self.documents.open(document);
            }
        }
        for editor in &closed {
            self.close_previews_of(editor, cx);
        }
        let active = keep_active
            .and_then(|id| self.documents.position(|document| document.id == id))
            .or_else(|| {
                let active = list.active.as_ref()?;
                self.documents
                    .position(|document| document.path.as_ref() == Some(active))
            })
            .unwrap_or(0);
        self.documents.activate(active);
        self.document_shown(window, cx);
    }

    /// Reads the file of the active tab when it was restored and never shown.
    pub(crate) fn read_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, path)) = self
            .documents
            .active()
            .and_then(|document| Some((document.id, document.path.clone()?)))
        else {
            return;
        };
        if self.session.unread.remove(&id) {
            self.load(id, path, window, cx);
        }
    }

    /// The open tabs, their order or the active one changed: saves them in a moment, in the
    /// background.
    pub(crate) fn tabs_changed(&mut self, cx: &mut Context<Self>) {
        self.update_plugin_gutters(cx);
        if self.session.saved.is_none() || self.session.showing.is_some() {
            return;
        }
        self.session.saving = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let saved = this.update(cx, |view, _| view.record_tabs()).ok().flatten();
            if let Some(saved) = saved {
                cx.background_spawn(async move { session::save(&saved) })
                    .await;
            }
        }));
    }

    /// Notes the open tabs as those of their branch. Returns the session to save when that
    /// changed it.
    fn record_tabs(&mut self) -> Option<FolderSession> {
        // While a list is being shown, the open tabs are still the other branch's.
        if self.session.showing.is_some() {
            return None;
        }
        let files: Vec<PathBuf> = self
            .documents
            .items()
            .iter()
            .filter_map(|document| document.path.clone())
            .collect();
        let active = self
            .documents
            .active()
            .and_then(|document| document.path.clone());
        let branch = self.session.branch.clone()?;
        let saved = self.session.saved.as_mut()?;
        // On a diff or a new document, the file shown before it.
        let active = active.or_else(|| {
            let before = saved.list(&branch)?.active.clone()?;
            files.contains(&before).then_some(before)
        });
        let changed = saved.record(TabList {
            branch,
            active,
            files,
        });
        changed.then(|| saved.clone())
    }

    /// Saves the tabs at once: the folder or the window is about to close.
    pub(crate) fn save_session(&mut self) {
        self.session.saving = None;
        // Whatever changed since the last save, recorded or not: the file is small.
        self.record_tabs();
        if let Some(saved) = self.session.saved.as_ref()
            && !saved.lists.is_empty()
        {
            session::save(saved);
        }
    }

    /// Before the window closes or ted quits: the tabs, and what to open again after an update
    /// (#215).
    pub(crate) fn save_on_exit(&mut self) {
        self.save_session();
        let paths = match self.open_folder() {
            Some(folder) => vec![folder.clone()],
            None => self
                .documents
                .items()
                .iter()
                .filter_map(|document: &Document| document.path.clone())
                .collect(),
        };
        session::save_last_open(paths);
    }

    /// `path` was renamed or moved to `new`: the restored tabs not read yet follow it too.
    pub(crate) fn retarget_unread(&mut self, moved: impl Fn(&Path) -> Option<PathBuf>) {
        for index in 0..self.documents.items().len() {
            if let Some(document) = self.documents.get_mut(index)
                && self.session.unread.contains(&document.id)
                && let Some(new) = document.path.as_deref().and_then(&moved)
            {
                document.path = Some(new);
            }
        }
    }
}
