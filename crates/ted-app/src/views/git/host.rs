//! `AppView`'s side of the Git integration: what only ted knows. It gives [`GitModel`] the open
//! folder and the settings, and follows its [`GitEvent`]s into the explorer, the tabs, the gutters
//! and the branch menu.

use std::path::Path;
use std::rc::Rc;

use gpui_kit::component::{Icon, WindowExt as _};
use gpui_kit::prelude::*;
use gpui_kit::*;
use telaio_editor::{EditorState, EditorView};
use telaio_git::{Executable, PullMode};
use telaio_git_ui::HistoryLayout;

use crate::state::features::Feature;
use crate::state::launch::Target;
use crate::state::settings::{GitCommitAction, GitPull, Settings, SettingsCategory};

use super::super::explorer::{ICON_SIZE, file_icon};
use super::super::folder_icon::folder_icon;
use super::super::root::{AppView, DocumentView, SidePanel};
use super::{GitConfig, GitEvent, GitHost, GitModel, GitPanel};
use crate::state::file_icon::file_kind;
use crate::theme::PaletteExt;

/// The start of the message of the stashes ted makes itself on "Stash and check out".
const AUTO_STASH_PREFIX: &str = "ted-auto:";

/// The model's settings, from ted's.
pub(crate) fn git_config(settings: &Settings) -> GitConfig {
    GitConfig {
        executable: match &settings.git_executable {
            Some(path) => Executable::Path(path.clone()),
            None => Executable::Auto,
        },
        fetch_automatically: settings.git_fetch_automatically,
        confirm_push: settings.git_confirm_push,
        confirm_discard: settings.git_confirm_discard,
        enter_pushes: settings.git_commit_action == GitCommitAction::CommitAndPush,
        diff_side_by_side: settings.git_diff_side_by_side,
        highlight_max_bytes: settings.highlight_max_bytes(),
        auto_stash_prefix: AUTO_STASH_PREFIX,
        pull_mode: match settings.git_pull {
            GitPull::FollowConfig => PullMode::FollowConfig,
            GitPull::Merge => PullMode::Merge,
            GitPull::Rebase => PullMode::Rebase,
        },
        ..GitConfig::default()
    }
}

impl AppView {
    fn git_config(&self) -> GitConfig {
        git_config(&self.settings)
    }

    /// The model of this window, following its events, and its panel.
    pub(crate) fn new_git_model(
        config: GitConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<GitModel>, Entity<GitPanel>, Rc<dyn GitHost>) {
        let git = cx.new(|cx| GitModel::new(config, window, cx));
        cx.observe_in(&git, window, |view, _, window, cx| {
            view.follow_branch(window, cx);
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&git, window, |view, _, event, window, cx| {
            view.git_event(*event, window, cx)
        })
        .detach();
        let host: Rc<dyn GitHost> = Rc::new(TedGitHost(cx.weak_entity()));
        let panel = cx.new(|cx| GitPanel::new(git.clone(), host.clone(), cx));
        (git, panel, host)
    }

    fn git_event(&mut self, event: GitEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            GitEvent::StatusChanged => {
                self.reload_git_diff(cx);
                self.update_git_history(cx);
                self.update_all_gutters(cx);
            }
            GitEvent::MarksChanged => {
                let marks = self.git.read(cx).state.marks.clone();
                if let Some((explorer, _)) = &self.explorer {
                    explorer.update(cx, |explorer, cx| explorer.set_git_marks(marks, cx));
                }
            }
            GitEvent::IgnoredDirsChanged => {
                let ignored = self.git.read(cx).state.ignored_dirs.clone();
                if let Some((explorer, _)) = &self.explorer {
                    explorer.update(cx, |explorer, cx| explorer.set_ignored_dirs(ignored, cx));
                }
            }
            // The branch menu follows the model by itself.
            GitEvent::BranchesChanged => {}
            GitEvent::HeadMoved => self.check_disk(window, cx),
            GitEvent::FilesWritten => self.check_disk_all(window, cx),
            GitEvent::SelectionChanged => self.update_diff_checks(cx),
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

    /// Commit, from the global search (#211): shows the Git panel with the focus in the message.
    pub(crate) fn show_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.git.read(cx).state.repo().is_none() {
            return;
        }
        if !(self.explorer_visible && self.side_panel == SidePanel::Git) {
            self.toggle_side_panel(SidePanel::Git, cx);
        }
        let input = self.git.read(cx).commit_input.clone();
        input.update(cx, |input, cx| input.focus(window, cx));
    }

    /// Switch branch, from the global search (#211): opens the branch menu of the status bar.
    pub(crate) fn open_branch_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The menu hangs from the branch, which shows once its status is known.
        if self.git.read(cx).state.branch_label().is_none() {
            return;
        }
        let menu = self.branch_menu.read(cx).menu().clone();
        if menu.read(cx).is_open() {
            return;
        }
        // Closing the menu leaves the focus in its field, which is gone, and the shortcuts would
        // stop working: it goes back to where it was, unless what was picked opened a dialog.
        let previous = window.focused(cx);
        self.branch_menu_closed =
            Some(cx.observe_in(&menu, window, move |view, menu, window, cx| {
                if menu.read(cx).is_open() {
                    return;
                }
                view.branch_menu_closed = None;
                if !window.has_active_dialog(cx) {
                    previous
                        .as_ref()
                        .unwrap_or(&view.focus_handle)
                        .focus(window, cx);
                }
            }));
        menu.update(cx, |menu, cx| menu.open(window, cx));
    }

    /// Makes the Git page of the Settings modal, when it opens.
    pub(crate) fn create_git_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let git = self.git.clone();
        let page = cx.new(|cx| telaio_git_ui::GitSettings::new(git, "ted", window, cx));
        cx.subscribe_in(&page, window, |view, _, event, window, cx| match event {
            telaio_git_ui::GitSettingsEvent::Changed(config) => {
                let settings = &mut view.settings;
                settings.git_executable = match &config.executable {
                    Executable::Auto => None,
                    Executable::Path(path) => Some(path.clone()),
                };
                settings.git_fetch_automatically = config.fetch_automatically;
                settings.git_confirm_push = config.confirm_push;
                settings.git_confirm_discard = config.confirm_discard;
                settings.git_commit_action = if config.enter_pushes {
                    GitCommitAction::CommitAndPush
                } else {
                    GitCommitAction::Commit
                };
                settings.git_pull = match config.pull_mode {
                    PullMode::FollowConfig => GitPull::FollowConfig,
                    PullMode::Merge => GitPull::Merge,
                    PullMode::Rebase => GitPull::Rebase,
                };
                view.apply_settings(window, cx);
            }
            telaio_git_ui::GitSettingsEvent::Detect => view.detect_git(cx),
        })
        .detach();
        self.git_settings = Some(page);
    }

    /// Detects git again (at startup, when Git is turned on and when its setting changes), then
    /// discovers the open folder's repository.
    pub(crate) fn detect_git(&mut self, cx: &mut Context<Self>) {
        if !self.feature_on(Feature::Git) {
            return;
        }
        let (config, folder) = (self.git_config(), self.git_folder().map(Path::to_path_buf));
        self.git.update(cx, |git, cx| {
            git.set_config(config);
            git.set_folder_quietly(folder);
            git.detect(cx);
        });
    }

    /// The open folder changed: shows its repository.
    pub(crate) fn discover_git_repo(&mut self, cx: &mut Context<Self>) {
        let (config, folder) = (self.git_config(), self.git_folder().map(Path::to_path_buf));
        self.git.update(cx, |git, cx| {
            git.set_config(config);
            git.set_folder(folder, cx);
        });
    }

    /// Git was turned off (#170): forgets the repository, closes the Git panel and the diff and
    /// history tabs.
    pub(crate) fn drop_git(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.git.update(cx, |git, cx| git.clear(cx));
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
}

/// ted's answers to the Git views.
struct TedGitHost(WeakEntity<AppView>);

impl GitHost for TedGitHost {
    fn open_diff(
        &self,
        repo_path: String,
        path: String,
        letter: char,
        window: &mut Window,
        cx: &mut App,
    ) {
        let _ = self.0.update(cx, |view, cx| {
            view.open_git_diff(repo_path, path, letter, window, cx)
        });
    }

    fn open_history(&self, window: &mut Window, cx: &mut App) {
        let _ = self
            .0
            .update(cx, |view, cx| view.open_git_history(window, cx));
    }

    fn open_commit_diff(
        &self,
        oid: String,
        repo_path: String,
        letter: char,
        window: &mut Window,
        cx: &mut App,
    ) {
        let _ = self.0.update(cx, |view, cx| {
            view.open_commit_diff(oid, repo_path, letter, window, cx)
        });
    }

    fn open_neighbour_diff(
        &self,
        repo_path: &str,
        forward: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let _ = self.0.update(cx, |view, cx| {
            view.open_neighbour_diff(repo_path, forward, window, cx)
        });
    }

    fn open_file_at(&self, path: &str, line: Option<usize>, window: &mut Window, cx: &mut App) {
        let _ = self.0.update(cx, |view, cx| {
            view.open_changed_file_at(path, line, window, cx)
        });
    }

    fn set_diff_side_by_side(&self, on: bool, window: &mut Window, cx: &mut App) {
        let _ = self.0.update(cx, |view, cx| {
            view.change(window, cx, |settings| settings.git_diff_side_by_side = on)
        });
    }

    fn save_editor(&self, editor: Entity<EditorView>, window: &mut Window, cx: &mut App) {
        let _ = self.0.update(cx, |view, cx| {
            view.save_editor(editor, window, cx).detach();
        });
    }

    /// ted's editor: its menu and display settings.
    fn new_editor(&self, state: EditorState, cx: &mut Context<EditorView>) -> EditorView {
        super::super::root::new_editor(state, cx)
    }

    /// Kept for the next history tab and, off the main thread, for the next run.
    fn history_layout_changed(&self, layout: HistoryLayout, cx: &mut App) {
        let _ = self.0.update(cx, |view, _| view.history_layout = layout);
        cx.background_spawn(async move { crate::state::window::save_history(layout) })
            .detach();
    }

    fn open_settings(&self, window: &mut Window, cx: &mut App) {
        let _ = self.0.update(cx, |view, cx| {
            view.settings_category = SettingsCategory::Git;
            view.open_settings(window, cx);
        });
    }

    fn active_diff_path(&self, cx: &App) -> Option<String> {
        self.0.upgrade()?.read(cx).active_diff_path(cx)
    }

    /// The explorer's icon for the file's type (#142).
    fn file_icon(&self, path: &str, cx: &App) -> AnyElement {
        let name = path.rsplit('/').next().unwrap_or(path);
        let (icon, color) = file_icon(file_kind(name), &cx.palette());
        Icon::new(icon)
            .size(px(ICON_SIZE))
            .text_color(color)
            .into_any_element()
    }

    /// The explorer's two tone folder.
    fn folder_icon(&self, open: bool, cx: &App) -> AnyElement {
        folder_icon(open, cx.palette().accent_text, ICON_SIZE).into_any_element()
    }
}
