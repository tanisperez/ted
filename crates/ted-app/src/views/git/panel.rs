//! The Git panel, shown in place of the explorer, as IntelliJ's Commit window (#151): the
//! folder's changed files as a tree with checkboxes that choose what the next commit takes (not
//! the git index, see `telaio_git_ui::selection`), the commit box, and the empty states (git missing, not a repository, no changes). The rows come from
//! `telaio_git_ui::state::change_rows`, rebuilt by [`GitModel::rebuild_rows`] when the status changes,
//! never in render. They are a `uniform_list`, so thousands of untracked files cost only the rows
//! on screen.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollbarAxis;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_ui::components::{
    CheckState, ConfirmDialog, EmptyState, IconButton, PrimaryButton, SecondaryButton,
    SectionLabel, TextArea, TreeRow, TriCheckbox, open_confirm_dialog,
};

use crate::actions::CommitFromMessage;
use telaio_git_ui::sync::{can_commit, can_write_message};

use crate::state::file_icon::file_kind;
use crate::state::locale::plural;
use crate::theme::metrics::{EXPLORER_HEADER_HEIGHT, EXPLORER_LIST_PADDING};
use crate::theme::{Palette, PaletteExt};
use telaio_git_ui::state::{
    ChangeGroup, ChangeRow, ChangeRowKind, Check, GitAvailability, RepoState,
};

use super::super::explorer::{HEADER_BUTTON_SIZE, HEADER_ICON_SIZE, ICON_SIZE, file_icon};
use super::super::folder_icon::folder_icon;
use super::super::scrollbars::{SCROLLBAR_GUTTER, scrollbar_overlay};
use super::super::settings_git::INSTALL_GIT_URL;
use super::{GitEvent, GitModel};

/// Least width of a commit button, enough for the longest "Commit and push…" label: below twice
/// this, the two buttons wrap onto their own rows (Postino #238).
const COMMIT_BUTTON_MIN_WIDTH: f32 = 140.0;

impl GitModel {
    /// Folds or unfolds a group or folder of the panel.
    pub(crate) fn toggle_row(&mut self, key: String, cx: &mut Context<Self>) {
        if !self.state.collapsed.remove(&key) {
            self.state.collapsed.insert(key);
        }
        self.rebuild_rows(cx);
    }

    /// Checks `paths` (repository relative) whole for the next commit, or unchecks them.
    pub(crate) fn set_commit_checks(&mut self, paths: &[String], on: bool, cx: &mut Context<Self>) {
        self.state.selection.set_whole(paths, on);
        self.rebuild_rows(cx);
        cx.emit(GitEvent::SelectionChanged);
    }

    /// Checks or unchecks blocks `blocks` of `path`, whose blocks have `keys` (the comparer's
    /// checks, #151).
    pub(crate) fn set_blocks(
        &mut self,
        path: &str,
        untracked: bool,
        keys: &[u64],
        blocks: &[usize],
        on: bool,
        cx: &mut Context<Self>,
    ) {
        for block in blocks {
            self.state
                .selection
                .set_block(path, untracked, keys, *block, on);
        }
        self.rebuild_rows(cx);
        cx.emit(GitEvent::SelectionChanged);
    }

    /// The check of each block of `path`, whose blocks have `keys` now, for the comparer. The
    /// panel's "2 of 3" follows when the count changed.
    pub(crate) fn block_checks(
        &mut self,
        path: &str,
        untracked: bool,
        keys: &[u64],
        cx: &mut Context<Self>,
    ) -> Vec<bool> {
        let selection = &mut self.state.selection;
        let before = selection.partial_counts(path);
        let checks = selection.block_checks(path, untracked, keys);
        if selection.partial_counts(path) != before {
            self.rebuild_rows(cx);
        }
        checks
    }

    /// Unfolds every group and folder of the panel, or folds them all.
    pub(crate) fn fold_all_rows(&mut self, fold: bool, cx: &mut Context<Self>) {
        if fold {
            let keys: Vec<String> = self
                .state
                .rows
                .iter()
                .filter(|row| !matches!(row.kind, ChangeRowKind::File { .. }))
                .map(|row| row.key.clone())
                .collect();
            self.state.collapsed.extend(keys);
        } else {
            self.state.collapsed.clear();
        }
        self.rebuild_rows(cx);
    }

    /// Lists the panel's files with or without their folders.
    pub(crate) fn toggle_flat(&mut self, cx: &mut Context<Self>) {
        self.state.flat = !self.state.flat;
        self.rebuild_rows(cx);
    }

    /// Discards the changes of `paths`, after a confirmation when the setting asks for one.
    pub(crate) fn discard_paths(
        &mut self,
        label: String,
        paths: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(repo) = self.state.repo().cloned() else {
            return;
        };
        // An empty path would cover the whole repository.
        if paths.is_empty() || paths.iter().any(|path| path.is_empty()) {
            return;
        }
        if !self.config.confirm_discard {
            self.run_write(window, cx, move || repo.discard(&paths));
            return;
        }
        let weak = cx.weak_entity();
        open_confirm_dialog(
            window,
            cx,
            ConfirmDialog {
                title: t!("git.discard.title").into(),
                text: t!("git.discard.text", name = label).into(),
                confirm_label: t!("git.discard.confirm").into(),
                destructive: true,
                show_cancel: true,
                icon: None,
                on_confirm: Rc::new(move |window, cx| {
                    let repo = repo.clone();
                    let paths = paths.clone();
                    let _ = weak.update(cx, |model, cx| {
                        model.run_write(window, cx, move || repo.discard(&paths));
                    });
                }),
            },
        );
    }
}

/// What only the app knows, asked by the Git views: its tabs and its Settings.
pub(crate) trait GitHost {
    /// Shows the diff of a changed file (`repo_path` in the repository, `path` in the folder) in
    /// the diff tab.
    fn open_diff(
        &self,
        repo_path: String,
        path: String,
        letter: char,
        window: &mut Window,
        cx: &mut App,
    );

    /// Shows the history tab.
    fn open_history(&self, window: &mut Window, cx: &mut App);

    /// Opens Settings on its Git category.
    fn open_settings(&self, window: &mut Window, cx: &mut App);

    /// The file of the active tab when it is a diff of the work tree, by its path in the
    /// repository: the panel marks its row.
    fn active_diff_path(&self, cx: &App) -> Option<String>;
}

/// The Git panel: the changed files with their checks, the toolbar, the empty states and the
/// commit box, over a [`GitModel`].
pub(crate) struct GitPanel {
    git: Entity<GitModel>,
    host: Rc<dyn GitHost>,
    scroll: UniformListScrollHandle,
}

impl GitPanel {
    pub(crate) fn new(
        git: Entity<GitModel>,
        host: Rc<dyn GitHost>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&git, |_, _, cx| cx.notify()).detach();
        Self {
            git,
            host,
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Brings the row at `index` into sight.
    pub(crate) fn scroll_to(&self, index: usize) {
        self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
    }

    /// The header's buttons: refresh, discard every change, list or tree, and the history.
    fn render_git_toolbar(&self, cx: &mut Context<Self>) -> AnyElement {
        let (rows, flat) = {
            let git = &self.git.read(cx).state;
            (git.rows.clone(), git.flat)
        };
        let all_paths: Vec<String> = rows
            .iter()
            .filter(|row| matches!(row.kind, ChangeRowKind::Group(_)))
            .flat_map(|row| row.repo_paths.iter().cloned())
            .collect();
        // The toolbar's diff opens the first changed file.
        let first_file = rows.iter().find_map(|row| match row.kind {
            ChangeRowKind::File { letter, .. } => {
                Some((row.repo_paths.first()?.clone(), row.path.clone(), letter))
            }
            _ => None,
        });
        let (grouping_icon, grouping_tooltip) = if flat {
            (IconName::ListTree, t!("git.panel.group_by_folder"))
        } else {
            (IconName::List, t!("git.panel.show_as_list"))
        };
        h_flex()
            .gap(px(2.0))
            .child(
                IconButton::new("git-refresh", IconName::RefreshCw)
                    .icon_size(HEADER_ICON_SIZE)
                    .box_size(HEADER_BUTTON_SIZE)
                    .tooltip(t!("git.panel.refresh"))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.git.update(cx, |git, cx| git.refresh_status(cx))
                    })),
            )
            .child(
                IconButton::new("git-discard-all", IconName::Undo2)
                    .icon_size(HEADER_ICON_SIZE)
                    .box_size(HEADER_BUTTON_SIZE)
                    .tooltip(t!("git.panel.discard_all"))
                    .disabled(all_paths.is_empty())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        let label = t!("git.panel.all_changes").into_owned();
                        let paths = all_paths.clone();
                        view.git
                            .update(cx, |git, cx| git.discard_paths(label, paths, window, cx));
                    })),
            )
            .child(
                IconButton::new("git-show-diff", IconName::GitCompare)
                    .icon_size(HEADER_ICON_SIZE)
                    .box_size(HEADER_BUTTON_SIZE)
                    .tooltip(t!("git.panel.show_diff"))
                    .disabled(first_file.is_none())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if let Some((repo_path, path, letter)) = first_file.clone() {
                            view.host.open_diff(repo_path, path, letter, window, cx);
                        }
                    })),
            )
            .child(
                IconButton::new("git-history", IconName::GitGraph)
                    .icon_size(HEADER_ICON_SIZE)
                    .box_size(HEADER_BUTTON_SIZE)
                    .tooltip(t!("git.panel.history"))
                    .on_click(
                        cx.listener(|view, _, window, cx| view.host.open_history(window, cx)),
                    ),
            )
            .child(
                IconButton::new("git-grouping", grouping_icon)
                    .icon_size(HEADER_ICON_SIZE)
                    .box_size(HEADER_BUTTON_SIZE)
                    .tooltip(grouping_tooltip)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.git.update(cx, |git, cx| git.toggle_flat(cx))
                    })),
            )
            .child(
                IconButton::new("git-expand-all", IconName::ChevronsUpDown)
                    .icon_size(HEADER_ICON_SIZE)
                    .box_size(HEADER_BUTTON_SIZE)
                    .tooltip(t!("git.panel.expand_all"))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.git.update(cx, |git, cx| git.fold_all_rows(false, cx))
                    })),
            )
            .child(
                IconButton::new("git-collapse-all", IconName::ChevronsDownUp)
                    .icon_size(HEADER_ICON_SIZE)
                    .box_size(HEADER_BUTTON_SIZE)
                    .tooltip(t!("git.panel.collapse_all"))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.git.update(cx, |git, cx| git.fold_all_rows(true, cx))
                    })),
            )
            .into_any_element()
    }

    /// Renders the Git panel.
    fn render_git_panel(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette();
        let header = h_flex()
            .h(px(EXPLORER_HEADER_HEIGHT))
            .flex_none()
            .px_3()
            .items_center()
            .justify_between()
            .child(SectionLabel::new(t!("git.panel.title")))
            .children(
                self.git
                    .read(cx)
                    .state
                    .repo()
                    .is_some()
                    .then(|| self.render_git_toolbar(cx)),
            );
        v_flex()
            .id("git-panel")
            .size_full()
            .bg(palette.surface)
            .child(header)
            .child(self.render_git_body(&palette, cx))
            .children(self.render_commit_box(&palette, cx))
            .into_any_element()
    }

    fn render_git_body(&self, palette: &Palette, cx: &mut Context<Self>) -> AnyElement {
        // Cheap clones (`Arc`s), so the model is not borrowed while the listeners are made.
        let (availability, repo, rows) = {
            let git = &self.git.read(cx).state;
            (git.availability.clone(), git.repo.clone(), git.rows.clone())
        };
        match &availability {
            GitAvailability::Detecting => return div().flex_1().into_any_element(),
            GitAvailability::Missing(_) => return render_git_missing(palette, cx),
            GitAvailability::Ready(_) => {}
        }
        match &repo {
            RepoState::Unknown | RepoState::Repo { status: None, .. } => {
                div().flex_1().into_any_element()
            }
            RepoState::NotARepo => panel_empty(
                EmptyState::new(t!("git.empty.not_a_repo"))
                    .icon(Icon::new(IconName::GitBranch))
                    .description(t!("git.empty.not_a_repo_text"))
                    .action(
                        PrimaryButton::new("git-init", t!("git.empty.init"))
                            .icon(Icon::new(IconName::Plus))
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.git
                                    .update(cx, |git, cx| git.init_repository(window, cx))
                            })),
                    ),
            ),
            RepoState::Untrusted(directory) => panel_empty(
                EmptyState::new(t!("git.empty.untrusted"))
                    .icon(Icon::new(IconName::ShieldAlert))
                    .description(t!(
                        "git.empty.untrusted_text",
                        directory = directory.as_str()
                    ))
                    .action(
                        PrimaryButton::new("git-trust", t!("git.empty.trust"))
                            .icon(Icon::new(IconName::ShieldCheck))
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.git.update(cx, |git, cx| git.trust_directory(cx))
                            })),
                    ),
            ),
            RepoState::Error(message) => panel_empty(
                EmptyState::new(t!("git.empty.error"))
                    .icon(Icon::new(IconName::CircleAlert))
                    .description(message.clone()),
            ),
            RepoState::Repo {
                status: Some(status),
                ..
            } => {
                if rows.is_empty() {
                    let description = if status.ahead > 0 {
                        plural("git.empty.ahead", status.ahead as usize)
                    } else {
                        t!("git.empty.clean").into_owned()
                    };
                    return v_flex()
                        .flex_1()
                        .min_h_0()
                        .child(panel_empty(
                            EmptyState::new(t!("git.empty.no_changes"))
                                .icon(Icon::new(IconName::CircleCheck))
                                .description(description),
                        ))
                        .into_any_element();
                }
                // The file of the active diff tab, marked as the active tab is (#194).
                let active = self.host.active_diff_path(cx);
                let rows = uniform_list(
                    "git-panel-rows",
                    rows.len(),
                    cx.processor(move |view, range: std::ops::Range<usize>, _window, cx| {
                        let palette = cx.palette();
                        let rows = view.git.read(cx).state.rows.clone();
                        range
                            .filter_map(|index| rows.get(index).map(|row| (index, row)))
                            // In a block, which takes the list's width: a row alone would only
                            // be as wide as its content, with its status letter right after it.
                            .map(|(index, row)| {
                                div()
                                    .w_full()
                                    .child(render_change_row(
                                        index,
                                        row,
                                        active.as_deref(),
                                        &palette,
                                        cx,
                                    ))
                                    .into_any_element()
                            })
                            .collect()
                    }),
                )
                .track_scroll(&self.scroll)
                .size_full()
                .pl(px(EXPLORER_LIST_PADDING))
                .pr(px(SCROLLBAR_GUTTER))
                .pb_2();
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .child(div().relative().flex_1().min_h_0().child(rows).child(
                        scrollbar_overlay(
                            &self.scroll,
                            ScrollbarAxis::Vertical,
                            "git-panel-scrollbar",
                            palette,
                        ),
                    ))
                    .into_any_element()
            }
        }
    }
}

impl GitPanel {
    /// The commit box under the rows: the message, Amend, the summary line and the two commit
    /// buttons.
    fn render_commit_box(&self, palette: &Palette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let model = self.git.read(cx);
        let git = &model.state;
        git.status()?;
        let running = git.sync.running.is_some();
        let counts = git.commit.counts;
        let amend = git.commit.amend;
        let commit_input = model.commit_input.clone();
        let message = commit_input.read(cx).value();
        let enabled = can_commit(&message, counts, amend, running);

        let message_box = div()
            .key_context("CommitMessage")
            .on_action(cx.listener(|view, _: &CommitFromMessage, window, cx| {
                let push = view.git.read(cx).config().enter_pushes;
                view.git.update(cx, |git, cx| git.commit(push, window, cx));
            }))
            .child(TextArea::new(&commit_input).disabled(!can_write_message(counts, amend)));
        let amend_box = TriCheckbox::new(
            "git-amend",
            if amend {
                CheckState::Checked
            } else {
                CheckState::Unchecked
            },
        )
        .label(t!("git.commit.amend"))
        .disabled(running)
        .on_click(cx.listener(|view, _, window, cx| {
            view.git.update(cx, |git, cx| git.toggle_amend(window, cx))
        }));
        // What goes in, as IntelliJ counts it: "1 modified, 1 new".
        let mut parts = Vec::new();
        if counts.modified > 0 {
            parts.push(plural("git.commit.modified", counts.modified));
        }
        if counts.new > 0 {
            parts.push(plural("git.commit.new", counts.new));
        }
        let summary = div()
            .text_size(px(12.0))
            .text_color(palette.fg_subtle)
            .child(parts.join(", "));
        let commit = PrimaryButton::new("git-commit", t!("git.commit.commit"))
            .icon(Icon::new(IconName::GitCommitHorizontal))
            .full_width()
            .disabled(!enabled)
            .on_click(cx.listener(|view, _, window, cx| {
                view.git.update(cx, |git, cx| git.commit(false, window, cx))
            }));
        let commit_and_push =
            SecondaryButton::new("git-commit-push", t!("git.commit.commit_and_push"))
                .icon(Icon::new(IconName::ArrowUp))
                .full_width()
                .disabled(!enabled)
                .on_click(cx.listener(|view, _, window, cx| {
                    view.git.update(cx, |git, cx| git.commit(true, window, cx))
                }));
        Some(
            v_flex()
                .flex_none()
                .gap(px(8.0))
                .p(px(10.0))
                .border_t_1()
                .border_color(palette.border)
                .child(message_box)
                .child(
                    h_flex()
                        .flex_wrap()
                        .items_center()
                        .gap_x(px(14.0))
                        .gap_y(px(4.0))
                        .text_size(px(12.0))
                        .text_color(palette.fg_muted)
                        .child(div().flex_1().child(amend_box))
                        .child(summary),
                )
                // The two buttons always have the same width: halves of the row when both labels
                // fit, one under the other at full width on a narrow panel, so no label is cut.
                .child(
                    h_flex()
                        .flex_wrap()
                        .gap(px(6.0))
                        .child(commit_button_slot().child(commit))
                        .child(commit_button_slot().child(commit_and_push)),
                )
                .into_any_element(),
        )
    }
}

/// The box of one of the commit buttons: it grows from [`COMMIT_BUTTON_MIN_WIDTH`], so both
/// share a row equally or each fills its own.
fn commit_button_slot() -> Div {
    div()
        .flex_grow(1.0)
        .flex_basis(px(COMMIT_BUTTON_MIN_WIDTH))
        .min_w(px(COMMIT_BUTTON_MIN_WIDTH))
}

/// Git is not installed, too old or failed to run.
fn render_git_missing(palette: &Palette, cx: &mut Context<GitPanel>) -> AnyElement {
    panel_empty(
        EmptyState::new(t!("git.empty.missing"))
            .icon(Icon::new(IconName::CircleAlert))
            .description(t!("git.empty.missing_text"))
            .action(
                v_flex()
                    .items_center()
                    .gap_2()
                    .child(
                        SecondaryButton::new("git-open-settings", t!("git.empty.open_settings"))
                            .icon(Icon::new(IconName::Settings))
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.host.open_settings(window, cx)
                            })),
                    )
                    .child(
                        div()
                            .id("git-install-link")
                            .text_size(px(12.0))
                            .text_color(palette.accent_text)
                            .cursor_pointer()
                            .hover(|style| style.underline())
                            .child(t!("settings.git.install"))
                            .on_click(|_, _, cx| cx.open_url(INSTALL_GIT_URL)),
                    ),
            ),
    )
}

/// An empty state laid out inside the panel, with side padding so its text wraps.
fn panel_empty(state: EmptyState) -> AnyElement {
    div()
        .flex_1()
        .min_h_0()
        .px(px(16.0))
        .child(state)
        .into_any_element()
}

/// The status letter's color: modified amber, added and untracked green, deleted and conflicts
/// red, renamed blue. Shared with the explorer.
pub(crate) fn letter_color(letter: char, palette: &Palette) -> Hsla {
    match letter {
        'A' | 'U' => palette.success,
        'D' | '!' => palette.danger,
        'R' => palette.info,
        _ => palette.warning,
    }
}

/// The checkbox state of a [`Check`].
fn check_state(check: Check) -> CheckState {
    match check {
        Check::On => CheckState::Checked,
        Check::Off => CheckState::Unchecked,
        Check::Partial => CheckState::Mixed,
    }
}

/// One row of the panel: a group header, a folder or a file.
fn render_change_row(
    index: usize,
    row: &ChangeRow,
    active: Option<&str>,
    palette: &Palette,
    cx: &mut Context<GitPanel>,
) -> AnyElement {
    let check = row.check;
    let paths = row.repo_paths.clone();
    let checkbox = {
        let paths = paths.clone();
        // Checked turns off; unchecked or in part checks everything under the row.
        TriCheckbox::new(("git-check", index), check_state(check)).on_click(cx.listener(
            move |view, _, _, cx| {
                cx.stop_propagation();
                view.git.update(cx, |git, cx| {
                    git.set_commit_checks(&paths, check != Check::On, cx)
                });
            },
        ))
    };
    let discard_label = match &row.kind {
        ChangeRowKind::Group(_) => t!("git.panel.all_changes").into_owned(),
        _ => row.path.clone(),
    };
    let discard = IconButton::new(("git-discard", index), IconName::Undo2)
        .box_size(22.0)
        .tooltip(t!("git.panel.discard"))
        .on_click(cx.listener(move |view, _, window, cx| {
            cx.stop_propagation();
            let (label, paths) = (discard_label.clone(), paths.clone());
            view.git
                .update(cx, |git, cx| git.discard_paths(label, paths, window, cx));
        }));
    let mono = cx.theme().mono_font_family.clone();
    let count = |count: usize| {
        div()
            .font_family(mono.clone())
            .text_size(px(11.0))
            .text_color(palette.fg_subtle)
            .child(telaio_app::number::format_integer(count as u64))
    };

    match &row.kind {
        ChangeRowKind::Group(group) => {
            let label = match group {
                ChangeGroup::Changes => t!("git.panel.changes"),
                ChangeGroup::Unversioned => t!("git.panel.unversioned"),
            };
            let key = row.key.clone();
            TreeRow::new(("git-row", index), label)
                .folder(row.expanded)
                .leading(checkbox)
                .trailing(discard)
                .suffix(count(row.count))
                .on_click(cx.listener(move |view, _, _, cx| {
                    let key = key.clone();
                    view.git.update(cx, |git, cx| git.toggle_row(key, cx))
                }))
                .into_any_element()
        }
        ChangeRowKind::Folder => {
            let key = row.key.clone();
            TreeRow::new(("git-row", index), row.label.clone())
                .depth(row.depth)
                .folder(row.expanded)
                .leading(
                    h_flex()
                        .gap(px(6.0))
                        .items_center()
                        .child(checkbox)
                        .child(folder_icon(row.expanded, palette.accent_text, ICON_SIZE)),
                )
                .trailing(discard)
                .suffix(count(row.count))
                .on_click(cx.listener(move |view, _, _, cx| {
                    let key = key.clone();
                    view.git.update(cx, |git, cx| git.toggle_row(key, cx))
                }))
                .into_any_element()
        }
        ChangeRowKind::File { letter, deleted } => {
            let letter_element = div()
                .w(px(12.0))
                .font_family(mono.clone())
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(letter_color(*letter, palette))
                .child(letter.to_string());
            // The explorer's icon for the file's type, at its size (#142).
            let (icon, color) = file_icon(file_kind(&row.label), palette);
            let leading = h_flex()
                .gap(px(6.0))
                .items_center()
                .child(checkbox)
                .child(Icon::new(icon).size(px(ICON_SIZE)).text_color(color));
            // In part: "2 of 3 changes", in italics.
            let suffix = h_flex()
                .gap(px(8.0))
                .items_center()
                .children(row.partial.map(|(chosen, total)| {
                    div()
                        .italic()
                        .text_size(px(11.5))
                        .text_color(palette.fg_subtle)
                        .whitespace_nowrap()
                        .child(t!("git.panel.partial", chosen = chosen, total = total))
                }))
                .child(letter_element);
            let path = row.path.clone();
            let repo_path = row.repo_paths.first().cloned().unwrap_or_default();
            let selected = active == Some(repo_path.as_str());
            let (letter, deleted) = (*letter, *deleted);
            // A flat list (depth 1) names the folder each file is in.
            let folder = (row.depth == 1)
                .then(|| {
                    row.path
                        .rsplit_once('/')
                        .map(|(folder, _)| folder.to_string())
                })
                .flatten();
            TreeRow::new(("git-row", index), row.label.clone())
                .depth(row.depth)
                .when_some(folder, |row, folder| row.detail(folder))
                .selected(selected)
                .strikethrough(deleted)
                .leading(leading)
                .trailing(discard)
                .suffix(suffix)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.host
                        .open_diff(repo_path.clone(), path.clone(), letter, window, cx);
                }))
                .into_any_element()
        }
    }
}

impl Render for GitPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_git_panel(cx)
    }
}
