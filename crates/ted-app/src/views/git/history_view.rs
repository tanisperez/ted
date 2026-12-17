//! The history tab, as IntelliJ's Log (#169, option B of the design `ted 1.4.0`): the commit log
//! of the repository with its graph and a search box on top, the files of the selected commit at
//! the bottom left and the diff of the selected file at the bottom right, read only (a
//! [`DiffView`] of the commit). The line between the log and the bottom drags. `Up` and `Down`
//! move through the commits, `F4` opens the file's diff in the diff tab. The log is read in pages of [`PAGE`] commits on
//! the background executor as the list scrolls, and laid out with telaio-git's `GraphLayout`
//! (lanes in `--topo-order`). The rows are a `uniform_list`, so a long history costs only the
//! rows on screen. There is one history tab, opened from the Git panel's header.

use std::cell::Cell;
use std::rc::Rc;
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
use telaio_ui::components::{EmptyState, text_field};

use crate::state::git_branches::relative_time;
use crate::state::locale::plural;
use crate::theme::{Palette, PaletteExt};
use crate::views::root::AppView;

use super::super::scrollbars::{SCROLLBAR_GUTTER, scrollbar_overlay};
use super::super::splitter::{splitter, splitter_row};
use super::diff_view::{DiffView, short_oid};
use super::letter_color;

/// How many commits one page of the log holds.
const PAGE: usize = 200;
/// How close to the end of the list the next page starts loading, in rows.
const PREFETCH: usize = 50;
/// How long the search waits after the last keystroke.
const SEARCH_DELAY: Duration = Duration::from_millis(250);
/// Height of a row of the log.
const ROW_HEIGHT: f32 = 28.0;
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
/// Width of the author column.
const AUTHOR_WIDTH: f32 = 110.0;
/// Width of the date column.
const DATE_WIDTH: f32 = 96.0;
/// Width of the commit id column.
const OID_WIDTH: f32 = 64.0;
/// Width of the files of the selected commit.
const FILES_WIDTH: f32 = 300.0;
/// Height of a file of the selected commit.
const FILE_HEIGHT: f32 = 26.0;
/// The share of the height the log takes at first, and its bounds when dragged.
const LOG_SHARE: f32 = 0.45;
const LOG_SHARE_MIN: f32 = 0.15;
const LOG_SHARE_MAX: f32 = 0.85;
/// Height of the toolbar.
const TOOLBAR_HEIGHT: f32 = 44.0;
/// How many colors the graph cycles through.
const GRAPH_COLORS: usize = 6;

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
    /// The diff of the selected file, made with the first one.
    diff: Option<Entity<DiffView>>,
    app: WeakEntity<AppView>,
    /// The share of the body's height the log takes.
    log_share: f32,
    /// Whether the line between the log and the bottom is being dragged.
    resizing: bool,
    /// The body's bounds in the last frame, for the drag.
    body_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Where `Up`, `Down` and `F4` act: the log.
    focus: FocusHandle,
    _subscription: Subscription,
}

impl HistoryView {
    pub(crate) fn new(
        repo: Repo,
        head: Option<String>,
        app: WeakEntity<AppView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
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
            detail: None,
            detail_task: None,
            head,
            error: None,
            scroll: UniformListScrollHandle::new(),
            files_scroll: ScrollHandle::new(),
            selected_file: None,
            diff: None,
            app,
            log_share: LOG_SHARE,
            resizing: false,
            body_bounds: Rc::default(),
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
        self.commits.extend(commits);
    }

    /// Selects a commit and reads its detail.
    fn select(&mut self, oid: String, cx: &mut Context<Self>) {
        if self.selected.as_deref() == Some(oid.as_str()) {
            return;
        }
        self.selected = Some(oid.clone());
        self.detail = None;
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
                let app = self.app.clone();
                self.diff =
                    Some(cx.new(|cx| DiffView::for_commit(repo, oid, path, letter, app, true, cx)));
            }
        }
        cx.notify();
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
            .child(div().w(px(280.0)).child(text_field(&self.search, cx)))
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
            .flex_none()
            .w(px(FILES_WIDTH))
            .h_full()
            .border_r_1()
            .border_color(palette.border)
            .bg(palette.surface)
            .child(
                div()
                    .flex_none()
                    .h(px(30.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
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

    /// Ends the drag of the line between the log and the bottom, if one is going on.
    fn end_resize(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.resizing) {
            cx.notify();
        }
    }

    /// The line between the log and the bottom: drag it to share the height, double click it
    /// for the first share.
    fn render_divider(&self, cx: &mut Context<Self>) -> impl IntoElement {
        splitter_row(relative(self.log_share)).child(
            splitter("history-split", Axis::Vertical).on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, _, cx| {
                    if event.click_count >= 2 {
                        view.log_share = LOG_SHARE;
                    } else {
                        view.resizing = true;
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            ),
        )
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
            let rows = uniform_list(
                "history-rows",
                self.commits.len(),
                cx.processor(|view, range: std::ops::Range<usize>, _window, cx| {
                    if range.end + PREFETCH >= view.commits.len() {
                        view.load_page(cx);
                    }
                    let palette = cx.palette();
                    let graph_width = view.graph_width();
                    let now = now_seconds();
                    range
                        .filter_map(|index| view.commits.get(index).map(|commit| (index, commit)))
                        .map(|(index, commit)| {
                            let graph = view.graph.get(index).cloned();
                            let selected = view.selected.as_deref() == Some(commit.oid.as_str());
                            render_row(
                                index,
                                commit,
                                graph,
                                graph_width,
                                selected,
                                now,
                                &palette,
                                cx,
                            )
                        })
                        .collect()
                }),
            )
            .track_scroll(&self.scroll)
            .size_full()
            .pr(px(SCROLLBAR_GUTTER));
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(rows)
                .child(scrollbar_overlay(
                    &self.scroll,
                    ScrollbarAxis::Vertical,
                    "history-scrollbar",
                    &palette,
                ))
                .into_any_element()
        };
        let bounds = self.body_bounds.clone();
        let diff = match &self.diff {
            Some(diff) if self.selected_file.is_some() => {
                div().flex_1().min_w_0().h_full().child(diff.clone())
            }
            _ => div().flex_1().min_w_0().h_full(),
        };
        let bottom = h_flex()
            .flex_1()
            .min_h_0()
            .border_t_1()
            .border_color(palette.border)
            .child(self.render_files(&palette, cx))
            .child(diff);
        let body = v_flex()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                canvas(move |area, _, _| bounds.set(Some(area)), |_, _, _, _| {})
                    .absolute()
                    .inset_0(),
            )
            .child(
                v_flex()
                    .id("history-log")
                    .flex_none()
                    .h(relative(self.log_share))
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
            .child(self.render_divider(cx))
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                // The button came up where no release reached this view (outside the window).
                if view.resizing && !event.dragging() {
                    view.end_resize(cx);
                    return;
                }
                if view.resizing
                    && let Some(bounds) = view.body_bounds.get()
                    && bounds.size.height > px(0.0)
                {
                    let share = f32::from(event.position.y - bounds.origin.y)
                        / f32::from(bounds.size.height);
                    view.log_share = share.clamp(LOG_SHARE_MIN, LOG_SHARE_MAX);
                    cx.notify();
                }
            }))
            // Both: the splitter's band occludes and follows the pointer, so the button usually
            // comes up over it, where this view does not read as hovered.
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| view.end_resize(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|view, _, _, cx| view.end_resize(cx)),
            );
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

/// One commit of the log: its graph, its branches and tags, its subject, author, date and id.
#[allow(clippy::too_many_arguments)]
fn render_row(
    index: usize,
    commit: &LogCommit,
    graph: Option<Arc<GraphRow>>,
    graph_width: f32,
    selected: bool,
    now: i64,
    palette: &Palette,
    cx: &mut Context<HistoryView>,
) -> AnyElement {
    let mono = cx.theme().mono_font_family.clone();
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
        palette.list_active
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
    let oid = commit.oid.clone();
    let hover = palette.hover;
    h_flex()
        .id(("history-row", index))
        .w_full()
        .h(px(ROW_HEIGHT))
        .pr_3()
        .gap(px(12.0))
        .items_center()
        .text_size(px(12.5))
        .cursor_pointer()
        .when(selected, |row| row.bg(palette.list_active))
        .when(!selected, |row| row.hover(move |style| style.bg(hover)))
        .when(graph.is_none(), |row| row.pl_3())
        .children(graph)
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .gap(px(6.0))
                .items_center()
                .children(badges)
                .child(div().min_w_0().truncate().child(commit.subject.clone())),
        )
        .child(
            div()
                .flex_none()
                .w(px(AUTHOR_WIDTH))
                .truncate()
                .text_color(palette.fg_muted)
                .child(commit.author_name.clone()),
        )
        .child(
            div()
                .flex_none()
                .w(px(DATE_WIDTH))
                .truncate()
                .text_color(palette.fg_subtle)
                .child(relative_time(commit.date, now)),
        )
        .child(
            div()
                .flex_none()
                .w(px(OID_WIDTH))
                .font_family(mono)
                .text_size(px(11.5))
                .text_color(palette.fg_subtle)
                .child(commit.short.clone()),
        )
        .on_click(cx.listener(move |view, _, window, cx| {
            view.focus.focus(window, cx);
            view.select(oid.clone(), cx);
        }))
        .into_any_element()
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
