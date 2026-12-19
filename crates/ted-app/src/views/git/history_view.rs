//! The history tab, as IntelliJ's Log (#169, option B of the design `ted 1.4.0`): the commit log
//! of the repository with its graph and a search box on top; at the bottom left the selected
//! commit's message and data over its files, and at the bottom right the diff of the selected
//! file, read only (a [`DiffView`] of the commit, in one column or side by side). `Up` and `Down`
//! move through the commits, `F4` opens the file's diff in the diff tab. The log is read in pages
//! of [`PAGE`] commits on the background executor as the list scrolls, and laid out with
//! telaio-git's `GraphLayout` (lanes in `--topo-order`).
//!
//! Since #197 the log is telaio's `VirtualDataTable`, so a long history costs only the rows on
//! screen, with a header whose Author, Date and Id columns resize from their edges (a double click
//! fits one to its content). The panes are split by lines that drag; the widths, heights and
//! columns are kept in `window.toml`. There is one history tab, opened from the Git panel's
//! header.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::scroll::ScrollbarAxis;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_git::{
    CommitDetail, GitError, GraphLayout, GraphRow, LinePart, LogCommit, LogQuery, RefLabelKind,
    Repo,
};
use telaio_ui::components::{
    ColumnResize, DataCell, DataColumn, EmptyState, IconButton, Splitter, SplitterDrag,
    VirtualDataTable, text_field,
};
use telaio_ui::metrics::VIRTUAL_TABLE_ROW_HEIGHT;

use crate::state::commit_message;
use crate::state::locale::plural;
use crate::state::window::HistoryLayout;
use crate::theme::{Palette, PaletteExt};
use crate::views::root::AppView;
use telaio_git_ui::branches::relative_time;

use super::super::scrollbars::scrollbar_overlay;
use super::GitModel;
use super::diff_view::{DiffView, DiffViewEvent, short_oid};
use super::letter_color;

/// How many commits one page of the log holds.
const PAGE: usize = 200;
/// How close to the end of the list the next page starts loading, in rows.
const PREFETCH: usize = 50;
/// How long the search waits after the last keystroke.
const SEARCH_DELAY: Duration = Duration::from_millis(250);
/// Height of a row of the log: the table's, so the graph's lines meet from row to row.
const ROW_HEIGHT: f32 = VIRTUAL_TABLE_ROW_HEIGHT;
/// The x of the first lane's center.
const LANE_ORIGIN: f32 = 14.0;
/// The distance between two lanes' centers.
const LANE_STEP: f32 = 14.0;
/// More lanes than this are drawn on the last one.
const MAX_LANES: usize = 12;
/// The radius of a commit's dot.
const DOT_RADIUS: f32 = 4.0;
/// The width of the lines of the graph.
const STROKE: f32 = 2.0;
/// Height of a file of the selected commit.
const FILE_HEIGHT: f32 = 26.0;
/// The bounds of the log's share of the height when dragged.
const LOG_SHARE_MIN: f32 = 0.15;
const LOG_SHARE_MAX: f32 = 0.85;
/// Height of the toolbar.
const TOOLBAR_HEIGHT: f32 = 40.0;
/// Height of the search box in the toolbar: lower than a form's field, as the title bar's search.
const SEARCH_HEIGHT: f32 = 28.0;
/// How many colors the graph cycles through.
const GRAPH_COLORS: usize = 6;
/// The least width of the message and the files, and the least the diff keeps beside them.
const FILES_WIDTH_MIN: f32 = 200.0;
const DIFF_WIDTH_MIN: f32 = 280.0;
/// The least height of the message, and the least the files keep under it.
const MESSAGE_HEIGHT_MIN: f32 = 48.0;
const FILES_HEIGHT_MIN: f32 = 80.0;
/// Rough widths of a character of the log's text and of the mono ids, to fit a column to its
/// content on a double click of its edge.
const CHAR_WIDTH: f32 = 6.7;
const MONO_CHAR_WIDTH: f32 = 7.2;
/// The bounds of a column fitted to its content.
const FIT_MIN: f32 = 60.0;
const FIT_MAX: f32 = 360.0;

/// A line between two panes that drags (#197).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pane {
    /// The log, over the bottom.
    Log,
    /// The message and the files, left of the diff.
    Files,
    /// The message, over the files.
    Message,
}

/// The x of `lane`'s center.
fn lane_x(lane: usize) -> f32 {
    LANE_ORIGIN + lane.min(MAX_LANES - 1) as f32 * LANE_STEP
}

/// The view of the history tab.
pub(crate) struct HistoryView {
    repo: Repo,
    /// The commits read so far, newest first.
    commits: Vec<LogCommit>,
    /// The graph of each commit, same order. Empty while searching: a filtered log has no graph.
    graph: Vec<Arc<GraphRow>>,
    layout: GraphLayout,
    /// The widest row so far, in lanes.
    lanes: usize,
    /// Whether the last page came back short: nothing more to read.
    complete: bool,
    /// The page being read; replacing it drops a stale one.
    page: Option<Task<()>>,
    /// Bumped on every new query, so a page of an older one is dropped.
    generation: u64,
    /// What the search box held when the log was read.
    text: String,
    search: Entity<InputState>,
    search_task: Option<Task<()>>,
    /// The selected commit and its detail, once read.
    selected: Option<String>,
    /// Where the selected commit is in `commits`, once read.
    selected_index: Option<usize>,
    detail: Option<Result<Arc<CommitDetail>, String>>,
    detail_task: Option<Task<()>>,
    /// The commit `HEAD` pointed at when the log was read.
    head: Option<String>,
    error: Option<String>,
    scroll: UniformListScrollHandle,
    /// The scroll of the files of the selected commit.
    files_scroll: ScrollHandle,
    /// The selected file of the selected commit, an index in its files.
    selected_file: Option<usize>,
    /// F7 of the diff stepping to the commit's next file.
    diff_subscription: Option<Subscription>,
    /// The diff of the selected file, made with the first one.
    diff: Option<Entity<DiffView>>,
    app: WeakEntity<AppView>,
    /// The window's Git model, for the embedded diff.
    git: WeakEntity<GitModel>,
    /// The panes' sizes and the columns' widths, kept in `window.toml`.
    panes: HistoryLayout,
    /// The line being dragged.
    dragging: Option<Pane>,
    /// The scroll of the selected commit's message.
    message_scroll: ScrollHandle,
    /// The web page of the remote, to link the `#123` of the messages, once read.
    issues_url: Option<String>,
    /// Where `Up`, `Down` and `F4` act: the log.
    focus: FocusHandle,
    _subscription: Subscription,
}

impl HistoryView {
    pub(crate) fn new(
        repo: Repo,
        head: Option<String>,
        app: WeakEntity<AppView>,
        git: WeakEntity<GitModel>,
        layout: HistoryLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let reading = repo.clone();
        cx.spawn(async move |this, cx| {
            let url = cx
                .background_spawn(async move { reading.issues_url() })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.issues_url = url;
                cx.notify();
            });
        })
        .detach();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t!("git.log.search")));
        let subscription = cx.subscribe(&search, |view, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                view.search_changed(cx);
            }
        });
        let mut view = HistoryView {
            repo,
            commits: Vec::new(),
            graph: Vec::new(),
            layout: GraphLayout::new(),
            lanes: 1,
            complete: false,
            page: None,
            generation: 0,
            text: String::new(),
            search,
            search_task: None,
            selected: None,
            selected_index: None,
            detail: None,
            detail_task: None,
            head,
            error: None,
            scroll: UniformListScrollHandle::new(),
            files_scroll: ScrollHandle::new(),
            selected_file: None,
            diff_subscription: None,
            diff: None,
            app,
            git,
            panes: layout,
            dragging: None,
            message_scroll: ScrollHandle::new(),
            issues_url: None,
            focus: cx.focus_handle(),
            _subscription: subscription,
        };
        view.restart(cx);
        view
    }

    /// The tab's name.
    pub(crate) fn title() -> String {
        t!("git.log.tab").into_owned()
    }

    /// Reads the log again from the start when `HEAD` moved (a commit, a checkout, a pull).
    pub(crate) fn head_changed(&mut self, head: Option<String>, cx: &mut Context<Self>) {
        if head != self.head {
            self.head = head;
            self.restart(cx);
        }
    }

    /// Forgets what was read and reads the first page of the current query.
    fn restart(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.selected_index = None;
        self.commits.clear();
        self.graph.clear();
        self.layout = GraphLayout::new();
        self.lanes = 1;
        self.complete = false;
        self.error = None;
        self.page = None;
        self.load_page(cx);
        cx.notify();
    }

    /// The search text changed: read the log again once the typing stops.
    fn search_changed(&mut self, cx: &mut Context<Self>) {
        self.search_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DELAY).await;
            let _ = this.update(cx, |view, cx| {
                let text = view.search.read(cx).value().trim().to_string();
                if text != view.text {
                    view.text = text;
                    view.restart(cx);
                }
            });
        }));
    }

    /// Reads the next page, unless one is being read or there is nothing more.
    fn load_page(&mut self, cx: &mut Context<Self>) {
        if self.page.is_some() || self.complete {
            return;
        }
        let repo = self.repo.clone();
        let query = LogQuery {
            text: (!self.text.is_empty()).then(|| self.text.clone()),
            skip: self.commits.len(),
            limit: PAGE,
            ..LogQuery::default()
        };
        let generation = self.generation;
        self.page = Some(cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { repo.log(&query) }).await;
            let _ = this.update(cx, |view, cx| {
                if view.generation != generation {
                    return;
                }
                view.page = None;
                match result {
                    Ok(commits) => {
                        view.add_page(commits);
                        // The newest commit, selected at once as IntelliJ does.
                        if view.selected.is_none()
                            && let Some(first) = view.commits.first()
                        {
                            let oid = first.oid.clone();
                            view.select(oid, cx);
                        }
                    }
                    Err(error) => {
                        log::warn!("reading the log failed: {error}");
                        view.error = Some(error.to_string());
                        view.complete = true;
                    }
                }
                cx.notify();
            });
        }));
    }

    /// Appends a page and lays out its graph (only without a search: a filtered log has holes).
    fn add_page(&mut self, commits: Vec<LogCommit>) {
        self.complete = commits.len() < PAGE;
        if self.text.is_empty() {
            for commit in &commits {
                let row = self.layout.push(&commit.oid, &commit.parents);
                self.lanes = self.lanes.max(row.width);
                self.graph.push(Arc::new(row));
            }
        }
        let start = self.commits.len();
        self.commits.extend(commits);
        if self.selected_index.is_none()
            && let Some(oid) = &self.selected
        {
            self.selected_index = self.commits[start..]
                .iter()
                .position(|commit| &commit.oid == oid)
                .map(|at| start + at);
        }
    }

    /// Selects a commit and reads its detail.
    fn select(&mut self, oid: String, cx: &mut Context<Self>) {
        if self.selected.as_deref() == Some(oid.as_str()) {
            return;
        }
        self.selected_index = self.commits.iter().position(|commit| commit.oid == oid);
        self.selected = Some(oid.clone());
        self.detail = None;
        self.message_scroll.set_offset(point(px(0.0), px(0.0)));
        self.selected_file = None;
        let repo = self.repo.clone();
        self.detail_task = Some(cx.spawn(async move |this, cx| {
            let reading = oid.clone();
            let result = cx
                .background_spawn(async move { repo.commit_detail(&reading) })
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.selected.as_deref() != Some(oid.as_str()) {
                    return;
                }
                view.detail = Some(
                    result
                        .map(Arc::new)
                        .map_err(|error: GitError| error.to_string()),
                );
                view.select_file(0, cx);
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Shows file `index` of the selected commit in the diff.
    fn select_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let (Some(oid), Some(Ok(detail))) = (self.selected.clone(), &self.detail) else {
            return;
        };
        let Some(file) = detail.files.get(index) else {
            return;
        };
        self.selected_file = Some(index);
        let (repo, path, letter) = (self.repo.clone(), file.path.clone(), file.letter);
        match &self.diff {
            Some(diff) => diff.update(cx, |diff, cx| diff.show_commit(repo, oid, path, letter, cx)),
            None => {
                let (app, git) = (self.app.clone(), self.git.clone());
                let diff = cx.new(|cx| {
                    DiffView::for_commit(repo, oid, path, letter, app, git, cx).embedded()
                });
                self.diff_subscription =
                    Some(cx.subscribe(&diff, |view, _, event, cx| match event {
                        DiffViewEvent::StepFile(forward) => view.step_file(*forward, cx),
                    }));
                self.diff = Some(diff);
            }
        }
        cx.notify();
    }

    /// F7 past the last change of a file, or Shift+F7 before the first: the next or previous file
    /// of the commit, selected and scrolled into sight (#194). The diff lands on the last change
    /// going back.
    fn step_file(&mut self, forward: bool, cx: &mut Context<Self>) {
        let (Some(at), Some(Ok(detail))) = (self.selected_file, &self.detail) else {
            return;
        };
        let count = detail.files.len();
        let next = match forward {
            true => (at + 1 < count).then_some(at + 1),
            false => at.checked_sub(1),
        };
        let Some(next) = next else {
            return;
        };
        if !forward && let Some(diff) = &self.diff {
            diff.update(cx, |diff, _| diff.land_on_last());
        }
        self.select_file(next, cx);
        self.files_scroll.scroll_to_item(next);
    }

    /// `Up` and `Down`: the previous or next commit of the log.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let at = self
            .selected
            .as_ref()
            .and_then(|oid| self.commits.iter().position(|commit| &commit.oid == oid));
        let next = match at {
            None => 0,
            Some(at) if forward => (at + 1).min(self.commits.len().saturating_sub(1)),
            Some(at) => at.saturating_sub(1),
        };
        if let Some(commit) = self.commits.get(next) {
            let oid = commit.oid.clone();
            self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
            self.select(oid, cx);
        }
    }

    /// `F4`: the selected file's diff in the diff tab.
    fn open_in_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(oid), Some(Ok(detail)), Some(index)) =
            (self.selected.clone(), &self.detail, self.selected_file)
        else {
            return;
        };
        let Some(file) = detail.files.get(index) else {
            return;
        };
        let (path, letter, app) = (file.path.clone(), file.letter, self.app.clone());
        window.defer(cx, move |window, cx| {
            let _ = app.update(cx, |app, cx| {
                app.open_commit_diff(oid, path, letter, window, cx)
            });
        });
    }

    /// Keeps the layout for the next history tab and the next run, once a drag ends.
    fn save_layout(&mut self, cx: &mut Context<Self>) {
        let layout = self.panes;
        let _ = self.app.update(cx, |app, _| app.history_layout = layout);
        cx.background_spawn(async move { crate::state::window::save_history(layout) })
            .detach();
    }

    /// A drag or a double click on the edge of a column of the log.
    fn resize_column(&mut self, resize: ColumnResize, cx: &mut Context<Self>) {
        match resize {
            ColumnResize::Drag { column, width } => {
                if let Some(slot) = self.column_width(column) {
                    *slot = width;
                    cx.notify();
                }
            }
            ColumnResize::End { .. } => self.save_layout(cx),
            ColumnResize::Fit { column } => {
                let width = self.fitted_width(column);
                if let (Some(width), Some(slot)) = (width, self.column_width(column)) {
                    *slot = width;
                    self.save_layout(cx);
                    cx.notify();
                }
            }
        }
    }

    /// The width of column `column` of the log (1 Author, 2 Date, 3 Id).
    fn column_width(&mut self, column: usize) -> Option<&mut f32> {
        match column {
            1 => Some(&mut self.panes.author_width),
            2 => Some(&mut self.panes.date_width),
            3 => Some(&mut self.panes.id_width),
            _ => None,
        }
    }

    /// The width that shows the longest text of column `column` among the commits read.
    fn fitted_width(&self, column: usize) -> Option<f32> {
        let now = now_seconds();
        let (chars, char_width) = match column {
            1 => (
                self.commits
                    .iter()
                    .map(|commit| commit.author_name.chars().count())
                    .max(),
                CHAR_WIDTH,
            ),
            2 => (
                self.commits
                    .iter()
                    .map(|commit| relative_time(commit.date, now).chars().count())
                    .max(),
                CHAR_WIDTH,
            ),
            3 => (
                self.commits
                    .iter()
                    .map(|commit| commit.short.chars().count())
                    .max(),
                MONO_CHAR_WIDTH,
            ),
            _ => return None,
        };
        Some((chars.unwrap_or(0) as f32 * char_width + 8.0).clamp(FIT_MIN, FIT_MAX))
    }

    /// The cells of the rows in `range` of the log, reading the next page near the end.
    fn table_rows(
        &mut self,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<Vec<DataCell>> {
        if range.end + PREFETCH >= self.commits.len() {
            self.load_page(cx);
        }
        let palette = cx.palette();
        let mono = cx.theme().mono_font_family.clone();
        let graph_width = self.graph_width();
        let now = now_seconds();
        range
            .filter_map(|index| self.commits.get(index).map(|commit| (index, commit)))
            .map(|(index, commit)| {
                let graph = self.graph.get(index).cloned();
                let selected = self.selected_index == Some(index);
                row_cells(
                    commit,
                    graph,
                    graph_width,
                    selected,
                    now,
                    &palette,
                    mono.clone(),
                )
            })
            .collect()
    }

    /// The width of the graph column.
    fn graph_width(&self) -> f32 {
        if self.graph.is_empty() {
            0.0
        } else {
            lane_x(self.lanes.max(1) - 1) + LANE_ORIGIN
        }
    }

    fn render_toolbar(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let count = if self.complete {
            plural("git.log.commits", self.commits.len())
        } else {
            plural("git.log.commits_more", self.commits.len())
        };
        h_flex()
            .flex_none()
            .h(px(TOOLBAR_HEIGHT))
            .px_3()
            .gap(px(12.0))
            .items_center()
            .border_b_1()
            .border_color(palette.border)
            .child(
                div()
                    .w(px(280.0))
                    .child(text_field(&self.search, cx).h(px(SEARCH_HEIGHT))),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(palette.fg_subtle)
                    .child(count),
            )
    }

    /// The files of the selected commit: a list with the status letter, the name, the folder in
    /// gray and the counts, under "3 files · a1f3c9e".
    fn render_files(&self, palette: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let body = match &self.detail {
            None => div().into_any_element(),
            Some(Err(error)) => div()
                .p(px(12.0))
                .text_size(px(12.0))
                .text_color(palette.danger)
                .child(error.clone())
                .into_any_element(),
            Some(Ok(detail)) => {
                let mono = cx.theme().mono_font_family.clone();
                v_flex()
                    .children(detail.files.iter().enumerate().map(|(index, file)| {
                        let (folder, name) = match file.path.rsplit_once('/') {
                            Some((folder, name)) => (format!("{folder}/"), name.to_string()),
                            None => (String::new(), file.path.clone()),
                        };
                        let selected = self.selected_file == Some(index);
                        let hover = palette.hover;
                        h_flex()
                            .id(("history-file", index))
                            .h(px(FILE_HEIGHT))
                            .px(px(10.0))
                            .gap(px(8.0))
                            .items_center()
                            .text_size(px(12.5))
                            .cursor_pointer()
                            .when(selected, |row| row.bg(palette.list_active))
                            .when(!selected, |row| row.hover(move |style| style.bg(hover)))
                            .child(
                                div()
                                    .flex_none()
                                    .w(px(12.0))
                                    .font_family(mono.clone())
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(letter_color(file.letter, palette))
                                    .child(file.letter.to_string()),
                            )
                            .child(div().flex_none().max_w(px(170.0)).truncate().child(name))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(palette.fg_subtle)
                                    .child(folder),
                            )
                            .child(render_counts(file, palette, mono.clone()))
                            .on_click(
                                cx.listener(move |view, _, _, cx| view.select_file(index, cx)),
                            )
                    }))
                    .into_any_element()
            }
        };
        let header = match (&self.detail, &self.selected) {
            (Some(Ok(detail)), Some(oid)) => format!(
                "{} \u{b7} {}",
                plural("git.log.files", detail.files.len()),
                short_oid(oid)
            ),
            _ => String::new(),
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                div()
                    .flex_none()
                    .h(px(30.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_b_1()
                    .border_color(palette.border)
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette.fg_subtle)
                    .child(header),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        div()
                            .id("history-files")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.files_scroll)
                            .child(body),
                    )
                    .child(scrollbar_overlay(
                        &self.files_scroll,
                        ScrollbarAxis::Vertical,
                        "history-files-scrollbar",
                        palette,
                    )),
            )
            .into_any_element()
    }

    /// A line between two panes: dragging it resizes them, a double click puts back the first
    /// size, and the release keeps the layout.
    fn render_splitter(
        &self,
        pane: Pane,
        at: Length,
        axis: Axis,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = match pane {
            Pane::Log => "history-split",
            Pane::Files => "history-files-split",
            Pane::Message => "history-message-split",
        };
        Splitter::new(id, axis)
            .at(at)
            .dragging(self.dragging == Some(pane))
            .on_press(cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                if event.click_count >= 2 {
                    let first = HistoryLayout::default();
                    match pane {
                        Pane::Log => view.panes.log_share = first.log_share,
                        Pane::Files => view.panes.files_width = first.files_width,
                        Pane::Message => view.panes.message_height = first.message_height,
                    }
                    view.save_layout(cx);
                } else {
                    view.dragging = Some(pane);
                }
                cx.notify();
            }))
            .on_drag(cx.listener(move |view, drag: &SplitterDrag, _, cx| {
                if drag.length <= px(0.0) {
                    return;
                }
                let (offset, length) = (f32::from(drag.offset), f32::from(drag.length));
                let bounded = |value: f32, min: f32, max: f32| value.min(max).max(min);
                match pane {
                    Pane::Log => {
                        view.panes.log_share = drag.share().clamp(LOG_SHARE_MIN, LOG_SHARE_MAX)
                    }
                    Pane::Files => {
                        view.panes.files_width =
                            bounded(offset, FILES_WIDTH_MIN, length - DIFF_WIDTH_MIN)
                    }
                    Pane::Message => {
                        view.panes.message_height =
                            bounded(offset, MESSAGE_HEIGHT_MIN, length - FILES_HEIGHT_MIN)
                    }
                }
                cx.notify();
            }))
            .on_release(cx.listener(|view, _, _, cx| {
                view.dragging = None;
                view.save_layout(cx);
                cx.notify();
            }))
    }

    /// The selected commit's message, its subject in bold over its body, then its author, date,
    /// id (with a copy button) and parents (a click selects one), scrolling when long.
    fn render_message(&self, palette: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(Ok(detail)) = &self.detail else {
            return div()
                .flex_none()
                .h(px(self.panes.message_height))
                .into_any_element();
        };
        let (subject, body) = commit_message::split(&detail.message);
        let mono = cx.theme().mono_font_family.clone();
        let label = |text: String| {
            div()
                .flex_none()
                .w(px(56.0))
                .text_color(palette.fg_subtle)
                .child(text)
        };
        let field = |name: &str| {
            h_flex()
                .gap(px(8.0))
                .items_center()
                .child(label(t!(name).into_owned()))
        };
        let oid = detail.oid.clone();
        let copy = IconButton::new("history-copy-id", IconName::Copy)
            .box_size(20.0)
            .icon_size(12.0)
            .tooltip(t!("git.log.copy_id").into_owned())
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(oid.clone()))
            });
        let parents = detail.parents.iter().enumerate().map(|(index, parent)| {
            let oid = parent.clone();
            div()
                .id(("history-parent", index))
                .font_family(mono.clone())
                .text_color(palette.accent_text)
                .cursor_pointer()
                .hover(|style| style.underline())
                .child(short_oid(parent).to_string())
                .on_click(cx.listener(move |view, _, _, cx| view.select_parent(oid.clone(), cx)))
        });
        let date = chrono::DateTime::from_timestamp(detail.date, 0)
            .map(|date| {
                date.with_timezone(&chrono::Local)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            })
            .unwrap_or_default();
        let content =
            v_flex()
                .p(px(12.0))
                .gap(px(10.0))
                .text_size(px(12.5))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.fg)
                        .child(self.linked("history-subject", subject, palette)),
                )
                .when(!body.is_empty(), |content| {
                    content.child(div().text_color(palette.fg_muted).child(self.linked(
                        "history-body",
                        body,
                        palette,
                    )))
                })
                .child(
                    v_flex()
                        .gap(px(4.0))
                        .text_size(px(12.0))
                        .child(
                            field("git.log.author").child(div().min_w_0().truncate().child(
                                format!("{} <{}>", detail.author_name, detail.author_email),
                            )),
                        )
                        .child(field("git.log.date").child(date))
                        .child(
                            field("git.log.commit")
                                .child(
                                    div()
                                        .font_family(mono.clone())
                                        .child(short_oid(&detail.oid).to_string()),
                                )
                                .child(copy),
                        )
                        .when(!detail.parents.is_empty(), |fields| {
                            fields.child(field("git.log.parent").gap(px(8.0)).children(parents))
                        }),
                );
        div()
            .relative()
            .flex_none()
            .h(px(self.panes.message_height))
            .child(
                div()
                    .id("history-message")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.message_scroll)
                    .child(content),
            )
            .child(scrollbar_overlay(
                &self.message_scroll,
                ScrollbarAxis::Vertical,
                "history-message-scrollbar",
                palette,
            ))
            .into_any_element()
    }

    /// `text` with its `#123` linked to their issue, when the remote has a web page.
    fn linked(&self, id: &'static str, text: &str, palette: &Palette) -> AnyElement {
        let refs = match &self.issues_url {
            Some(_) => commit_message::issue_refs(text),
            None => Vec::new(),
        };
        if refs.is_empty() {
            return div().child(text.to_string()).into_any_element();
        }
        let style = HighlightStyle {
            color: Some(palette.accent_text),
            underline: Some(UnderlineStyle {
                thickness: px(1.0),
                color: Some(palette.accent_text.opacity(0.5)),
                wavy: false,
            }),
            ..HighlightStyle::default()
        };
        let styled = StyledText::new(text.to_string())
            .with_highlights(refs.iter().map(|(range, _)| (range.clone(), style)));
        let base = self.issues_url.clone().unwrap_or_default();
        let issues = if base.contains("gitlab.com") {
            format!("{base}/-/issues")
        } else {
            format!("{base}/issues")
        };
        let numbers: Vec<u64> = refs.iter().map(|(_, number)| *number).collect();
        InteractiveText::new(id, styled)
            .on_click(
                refs.into_iter().map(|(range, _)| range).collect(),
                move |index, _, cx| {
                    if let Some(number) = numbers.get(index) {
                        cx.open_url(&format!("{issues}/{number}"));
                    }
                },
            )
            .into_any_element()
    }

    /// A click on a parent of the selected commit: selects it, scrolled into sight when it was
    /// read.
    fn select_parent(&mut self, oid: String, cx: &mut Context<Self>) {
        if let Some(index) = self.commits.iter().position(|commit| commit.oid == oid) {
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        }
        self.select(oid, cx);
    }
}

impl Render for HistoryView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let list = if let Some(error) = &self.error {
            div()
                .flex_1()
                .child(
                    EmptyState::new(t!("git.log.error"))
                        .icon(Icon::new(IconName::CircleAlert))
                        .description(error.clone()),
                )
                .into_any_element()
        } else if self.commits.is_empty() && self.page.is_none() {
            let title = if self.text.is_empty() {
                t!("git.log.empty")
            } else {
                t!("git.log.no_match")
            };
            div()
                .flex_1()
                .child(EmptyState::new(title).icon(Icon::new(IconName::GitGraph)))
                .into_any_element()
        } else {
            let this = cx.entity().downgrade();
            let click = this.clone();
            let resize = this.clone();
            VirtualDataTable::new("history-table", self.commits.len(), move |range, _, cx| {
                this.update(cx, |view, cx| view.table_rows(range, cx))
                    .unwrap_or_default()
            })
            .column(DataColumn::new(t!("git.log.col_message")))
            .column(
                DataColumn::new(t!("git.log.col_author"))
                    .width(self.panes.author_width)
                    .resizable(),
            )
            .column(
                DataColumn::new(t!("git.log.col_date"))
                    .width(self.panes.date_width)
                    .resizable(),
            )
            .column(
                DataColumn::new(t!("git.log.col_id"))
                    .width(self.panes.id_width)
                    .resizable(),
            )
            .frameless(true)
            .selected(self.selected_index)
            .track_scroll(&self.scroll)
            .on_row_click(move |index, _, window, cx| {
                let _ = click.update(cx, |view, cx| {
                    view.focus.focus(window, cx);
                    if let Some(commit) = view.commits.get(index) {
                        let oid = commit.oid.clone();
                        view.select(oid, cx);
                    }
                });
            })
            .on_resize(move |event, _, cx| {
                let _ = resize.update(cx, |view, cx| view.resize_column(event, cx));
            })
            .into_any_element()
        };
        let diff = match &self.diff {
            Some(diff) if self.selected_file.is_some() => {
                div().flex_1().min_w_0().h_full().child(diff.clone())
            }
            _ => div().flex_1().min_w_0().h_full(),
        };
        let left = v_flex()
            .relative()
            .flex_none()
            .w(px(self.panes.files_width))
            .h_full()
            .border_r_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .child(self.render_message(&palette, cx))
            .child(self.render_files(&palette, cx))
            .when(matches!(self.detail, Some(Ok(_))), |left| {
                left.child(self.render_splitter(
                    Pane::Message,
                    px(self.panes.message_height).into(),
                    Axis::Vertical,
                    cx,
                ))
            });
        let bottom = h_flex()
            .relative()
            .flex_1()
            .min_h_0()
            .border_t_1()
            .border_color(palette.border)
            .child(left)
            .child(diff)
            .child(self.render_splitter(
                Pane::Files,
                px(self.panes.files_width).into(),
                Axis::Horizontal,
                cx,
            ));
        let body = v_flex()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                v_flex()
                    .id("history-log")
                    .flex_none()
                    .h(relative(self.panes.log_share))
                    .min_h_0()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                        match event.keystroke.key.as_str() {
                            "up" => view.step(false, cx),
                            "down" => view.step(true, cx),
                            "f4" => view.open_in_tab(window, cx),
                            _ => return,
                        }
                        cx.stop_propagation();
                    }))
                    .child(list),
            )
            .child(bottom)
            .child(self.render_splitter(
                Pane::Log,
                relative(self.panes.log_share).into(),
                Axis::Vertical,
                cx,
            ));
        v_flex()
            .id("history-view")
            .size_full()
            .bg(palette.bg)
            .child(self.render_toolbar(&palette, cx))
            .child(body)
    }
}

/// The current unix time, in seconds.
fn now_seconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() as i64)
}

/// The colors the graph's lanes cycle through.
fn graph_colors(palette: &Palette) -> [Hsla; GRAPH_COLORS] {
    [
        palette.accent_text,
        palette.success,
        palette.warning,
        palette.info,
        palette.danger,
        palette.fg_muted,
    ]
}

/// The cells of one commit of the log: its graph, its branches and tags and its subject, then
/// its author, date and id.
fn row_cells(
    commit: &LogCommit,
    graph: Option<Arc<GraphRow>>,
    graph_width: f32,
    selected: bool,
    now: i64,
    palette: &Palette,
    mono: SharedString,
) -> Vec<DataCell> {
    let is_head = commit.refs.iter().any(|r| r.kind == RefLabelKind::Head);
    let badges = commit.refs.iter().map(|label| {
        let (color, icon) = match label.kind {
            RefLabelKind::Head => (palette.accent_text, IconName::GitBranch),
            RefLabelKind::Local => (palette.success, IconName::GitBranch),
            RefLabelKind::Remote => (palette.info, IconName::Cloud),
            RefLabelKind::Tag => (palette.warning, IconName::Tag),
        };
        h_flex()
            .flex_none()
            .h(px(18.0))
            .px(px(6.0))
            .gap(px(4.0))
            .items_center()
            .rounded(px(4.0))
            .border_1()
            .border_color(color.opacity(0.5))
            .text_size(px(11.0))
            .text_color(color)
            .child(Icon::new(icon).with_size(px(11.0)))
            .child(label.name.clone())
    });
    let colors = graph_colors(palette);
    let hollow = if selected {
        palette.bg.blend(palette.list_active)
    } else {
        palette.bg
    };
    let graph = graph.map(|row| {
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| paint_graph(bounds, &row, &colors, is_head, hollow, window),
        )
        .flex_none()
        .w(px(graph_width))
        .h(px(ROW_HEIGHT))
    });
    let message = h_flex()
        .min_w_0()
        .overflow_hidden()
        .gap(px(6.0))
        .items_center()
        .children(graph)
        .children(badges)
        .child(div().min_w_0().truncate().child(commit.subject.clone()));
    vec![
        DataCell::element(message),
        DataCell::text(commit.author_name.clone()).color(palette.fg_muted),
        DataCell::text(relative_time(commit.date, now)).color(palette.fg_subtle),
        DataCell::element(
            div()
                .font_family(mono)
                .text_size(px(11.5))
                .text_color(palette.fg_subtle)
                .child(commit.short.clone()),
        ),
    ]
}

/// "+6 −3", or "bin" for a binary file.
fn render_counts(file: &telaio_git::CommitFile, palette: &Palette, mono: SharedString) -> Div {
    let row = h_flex()
        .flex_none()
        .gap(px(4.0))
        .font_family(mono)
        .text_size(px(11.5));
    if file.binary {
        return row.text_color(palette.fg_subtle).child("bin");
    }
    row.when(file.additions > 0, |row| {
        row.child(
            div()
                .text_color(palette.success)
                .child(format!("+{}", file.additions)),
        )
    })
    .when(file.deletions > 0, |row| {
        row.child(
            div()
                .text_color(palette.danger)
                .child(format!("\u{2212}{}", file.deletions)),
        )
    })
}

/// Paints the lanes of `row` and its dot inside `bounds` (one row of the list). Lines are 2 px
/// strokes: straight when the lane stays, a cubic curve between the edge of the row and the dot
/// when it moves. The dot of the commit `HEAD` points at is hollow.
fn paint_graph(
    bounds: Bounds<Pixels>,
    row: &GraphRow,
    colors: &[Hsla; GRAPH_COLORS],
    is_head: bool,
    hollow: Hsla,
    window: &mut Window,
) {
    let top = bounds.origin.y;
    let middle = top + bounds.size.height / 2.0;
    let bottom = top + bounds.size.height;
    let x = |lane: usize| bounds.origin.x + px(lane_x(lane));
    let color_of = |index: usize| colors[index % GRAPH_COLORS];
    for line in &row.lines {
        let (start, end) = match line.part {
            LinePart::Top => (point(x(line.from), top), point(x(line.to), middle)),
            LinePart::Bottom => (point(x(line.from), middle), point(x(line.to), bottom)),
        };
        let mut path = PathBuilder::stroke(px(STROKE));
        path.move_to(start);
        if line.from == line.to {
            path.line_to(end);
        } else {
            let reach = (end.y - start.y) * 0.6;
            path.cubic_bezier_to(
                end,
                point(start.x, start.y + reach),
                point(end.x, end.y - reach),
            );
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color_of(line.color));
        }
    }
    let radius = px(DOT_RADIUS);
    let color = color_of(row.color);
    window.paint_quad(quad(
        Bounds {
            origin: point(x(row.lane) - radius, middle - radius),
            size: size(radius * 2.0, radius * 2.0),
        },
        radius,
        if is_head { hollow } else { color },
        px(STROKE),
        color,
        BorderStyle::Solid,
    ));
}
