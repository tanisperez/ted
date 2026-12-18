//! The Find in files window (`Ctrl+Shift+F`) and Replace in files (`Ctrl+Shift+R`), from the
//! 0.9.0 design: a floating window over the editor, without dimming it, that can be dragged by its
//! header and pinned. At the top the title, the summary, the pin and the close button; then the
//! query with its toggles (match case, whole words, regular expression) and the replacement with
//! preserve case; then the scope (the folder, a directory or the open files) and the file mask.
//! Below, the matches grouped by file (a file row folds its matches away), the preview of the
//! selected one with the lines around it, and the keys in the footer. Replace shows each change
//! before it is made: the old text struck through and the new one in green.
//!
//! The window never leaves the app's window: a drag stops at its edges, and a smaller window
//! pushes it back in. A double click on the header puts it back in its place. Its height follows
//! the results, up to the room left in the window, until its edges or corners resize it (a
//! double click on one gives it back its own size). The divider between the list and the preview
//! trades height between them; the preview then reads the lines that fit around the match.
//!
//! Enter opens the selected match in its file and closes the window (unless pinned); `Ctrl+Enter`
//! leaves the results in a tab (`views/find_results.rs`); the arrows and Page Up and Down move
//! through the matches while the query has the focus; Escape closes it. A click outside closes it
//! too, unless pinned.
//!
//! The search runs in the background, a batch of files at a time, a short while after the last
//! key. The files open in tabs are searched in their buffers, unsaved changes included. The
//! state and the counting live in `state::find_files`; reading, masks and replacing on disk in
//! `ted_workspace::find_files`. The app opens the results and does the replacing
//! ([`FindFilesEvent`]).

use std::cell::Cell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_workspace::{
    CONTEXT_LINES, ExplorerFilter, FileMask, find_lines, index_files, lines_around, read_text,
};
use telaio_text::{Buffer, SearchQuery};
use telaio_ui::components::{CheckState, PrimaryButton, SecondaryButton, Splitter, TriCheckbox};

use super::explorer::file_icon;
use crate::state::file_icon::file_kind;
use crate::state::find_files::{
    Edges, FileResult, FindFiles, LineSpans, MAX_MATCHES, Part, Rect, Row, Scope, context_syntax,
    list_height, pieces, place, resize, split, window_width,
};
use crate::state::window::FindFilesGeometry;
use crate::theme::PaletteExt;
use crate::theme::metrics::{
    FIND_FILES_ROW_HEIGHT, FIND_FILES_TOP, FIND_FILES_WIDTH, RADIUS_DIALOG,
};

use telaio_editor::SyntaxColors;
use telaio_editor::views::field::Field;
use telaio_editor::views::find::{ToggleCase, ToggleRegex, ToggleWholeWord, toggle};
use telaio_syntax::{Highlight, Language};

actions!(
    find_files,
    [
        /// Opens Find in files (`Ctrl+Shift+F`).
        OpenFindInFiles,
        /// Opens Replace in files (`Ctrl+Shift+R`).
        OpenReplaceInFiles,
        /// Closes the window (Escape in it).
        CloseFindFiles,
        /// Selects the next result (Down in the query).
        NextResult,
        /// Selects the previous result (Up in the query).
        PreviousResult,
        /// Selects the result a page below (Page Down in the query).
        NextPage,
        /// Selects the result a page above (Page Up in the query).
        PreviousPage,
    ]
);

/// The key context of the window.
const CONTEXT: &str = "FindFiles";
/// How long after the last key the search starts.
const DEBOUNCE: Duration = Duration::from_millis(120);
/// Files searched by one background batch, at most, before the results go to the window.
const BATCH_FILES: usize = 64;
/// Time one batch may take before it hands its results over.
const BATCH_TIME: Duration = Duration::from_millis(30);
/// The most files of a folder listed for the search.
const MAX_FILES: usize = 200_000;

/// Heights of the parts of the window, in pixels, borders included: the list's room is what the
/// window has left once these are taken.
const HEADER_HEIGHT: f32 = 44.0;
const FIELD_HEIGHT: f32 = 32.0;
const FIELD_GAP: f32 = 6.0;
/// The scope and the mask, with the space around them.
const TOOLBAR_HEIGHT: f32 = 44.0;
/// Space above and below the rows of the list.
const LIST_PADDING: f32 = 4.0;
const PREVIEW_HEADER_HEIGHT: f32 = 30.0;
const PREVIEW_LINE_HEIGHT: f32 = 21.0;
/// The lines around a match the preview shows.
const PREVIEW_LINES: f32 = 5.0;
const PREVIEW_PADDING: f32 = 6.0;
const FOOTER_HEIGHT: f32 = 44.0;
/// The message shown instead of the list and the preview (no search, no results, searching).
const MESSAGE_HEIGHT: f32 = 78.0;
/// Height of the lines of the preview at first: [`PREVIEW_LINES`] lines.
const DEFAULT_PREVIEW_HEIGHT: f32 = PREVIEW_LINE_HEIGHT * PREVIEW_LINES + 2.0 * PREVIEW_PADDING;
/// The least the divider leaves to the preview: two lines.
const MIN_PREVIEW_HEIGHT: f32 = PREVIEW_LINE_HEIGHT * 2.0 + 2.0 * PREVIEW_PADDING;
/// The fewest rows a resize or the divider leaves to the list.
const MIN_LIST_ROWS: f32 = 2.0;
/// The narrowest the window can be resized to.
const MIN_WIDTH: f32 = 520.0;
/// Thickness of the edges that resize the window, and size of its corners.
const EDGE_HANDLE: f32 = 6.0;
const CORNER_HANDLE: f32 = 10.0;

/// What a drag moves.
#[derive(Debug, Clone, Copy)]
enum DragKind {
    /// The window, by its header.
    Move,
    /// These edges of the window.
    Resize(Edges),
    /// The divider between the list and the preview.
    Split,
}

/// A drag under way, with what it started from.
#[derive(Debug, Clone, Copy)]
struct Drag {
    kind: DragKind,
    /// The pointer when it was pressed.
    start: Point<Pixels>,
    /// The window as it was drawn then.
    rect: Rect,
    /// The preview's and the list's heights then.
    preview: f32,
    list: f32,
    /// The pointer moved since.
    moved: bool,
}

/// A span of a line in its syntax color.
type LineSpan = (std::ops::Range<usize>, Highlight);

/// The preview's lines of one match: its file, its line and how many lines show.
type PreviewKey = (PathBuf, usize, usize);

/// Lines read from the file for a preview taller than the context a match keeps.
struct PreviewLines {
    key: PreviewKey,
    /// Empty when the file could not be read: the match's own context shows instead.
    lines: Vec<(usize, String)>,
    syntax: Vec<LineSpans>,
}

/// Registers the window's key bindings.
pub fn bind_keys(cx: &mut App) {
    #[cfg(target_os = "macos")]
    let (find, replace) = ("cmd-shift-f", "cmd-shift-r");
    #[cfg(not(target_os = "macos"))]
    let (find, replace) = ("ctrl-shift-f", "ctrl-shift-r");
    cx.bind_keys([
        KeyBinding::new(find, OpenFindInFiles, None),
        KeyBinding::new(replace, OpenReplaceInFiles, None),
        KeyBinding::new("alt-c", ToggleCase, Some(CONTEXT)),
        KeyBinding::new("alt-w", ToggleWholeWord, Some(CONTEXT)),
        KeyBinding::new("alt-x", ToggleRegex, Some(CONTEXT)),
        // Anywhere in the window, also after a click on a result.
        KeyBinding::new("escape", CloseFindFiles, Some(CONTEXT)),
    ]);
    // After gpui-kit's own keys of the field, so these win inside the window.
    cx.bind_keys([
        KeyBinding::new("escape", CloseFindFiles, Some("FindFiles > Input")),
        KeyBinding::new("down", NextResult, Some("FindFiles > Input")),
        KeyBinding::new("up", PreviousResult, Some("FindFiles > Input")),
        KeyBinding::new("pagedown", NextPage, Some("FindFiles > Input")),
        KeyBinding::new("pageup", PreviousPage, Some("FindFiles > Input")),
    ]);
}

/// What the window asks of the app.
pub enum FindFilesEvent {
    /// Show `offset` (bytes) of the file at `path`, selected.
    Open {
        path: PathBuf,
        offset: std::ops::Range<usize>,
    },
    /// Put these results in a tab, titled with the query.
    OpenTab {
        query: String,
        files: Vec<FileResult>,
    },
    /// Replace, in each file, the matches that start at the given offsets.
    Replace {
        query: SearchQuery,
        with: String,
        preserve_case: bool,
        files: Vec<(PathBuf, Vec<usize>)>,
        /// Ask first (Replace all).
        confirm: bool,
    },
    /// The window closed.
    Close,
}

impl EventEmitter<FindFilesEvent> for FindFilesView {}

/// The window.
pub struct FindFilesView {
    pub(crate) state: FindFiles,
    /// The open folder, `None` in file mode (then only the open files are searched).
    root: Option<PathBuf>,
    excludes: Vec<String>,
    /// The documents open in tabs: their buffers are searched instead of the files on disk.
    open_buffers: Arc<HashMap<PathBuf, Buffer>>,
    query_input: Entity<InputState>,
    replace_input: Entity<InputState>,
    mask_input: Entity<InputState>,
    list_scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    /// Where the window was dragged to (its top left corner in the app's window), `None` for
    /// its own place. Kept for the session, and pushed inside the window when shown.
    origin: Option<Point<Pixels>>,
    /// The size the window was resized to (width, height), `None` for its own: then its height
    /// follows the results.
    size: Option<(f32, f32)>,
    /// Height of the lines of the preview, set with the divider above it.
    preview_height: f32,
    /// The window as drawn last, inside the app's window, and the height of its list.
    drawn: Rect,
    drawn_list: f32,
    /// The size of the area and the least size of the window, as drawn last.
    drawn_area: (f32, f32),
    min_size: (f32, f32),
    /// The drag under way: of the header, an edge or a corner, or the divider.
    drag: Option<Drag>,
    /// The preview's lines read from the file, and the ones being read.
    preview_lines: Option<PreviewLines>,
    preview_loading: Option<PreviewKey>,
    /// The area the window moves in (the app's window), as painted last.
    area: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// How many rows the list showed last, for Page Up and Page Down.
    page_rows: usize,
    _subscriptions: Vec<Subscription>,
}

impl FindFilesView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("find.placeholder")));
        let replace_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("find.replace_placeholder")));
        let mask_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(t!("find_files.mask")));
        let subscriptions = vec![
            cx.subscribe_in(
                &query_input,
                window,
                |this, input, event, window, cx| match event {
                    InputEvent::Change => {
                        this.state.text = input.read(cx).value().to_string();
                        this.search(cx);
                    }
                    InputEvent::PressEnter { secondary, .. } => match secondary {
                        true => this.open_tab(cx),
                        false => this.open_selected(window, cx),
                    },
                    _ => {}
                },
            ),
            cx.subscribe_in(
                &replace_input,
                window,
                |this, _, event, _, cx| match event {
                    InputEvent::Change => cx.notify(),
                    InputEvent::PressEnter { .. } => this.replace_selected(cx),
                    _ => {}
                },
            ),
            cx.subscribe_in(&mask_input, window, |this, input, event, _, cx| {
                if let InputEvent::Change = event {
                    this.state.mask = input.read(cx).value().to_string();
                    this.search(cx);
                }
            }),
        ];
        Self {
            state: FindFiles::default(),
            root: None,
            excludes: Vec::new(),
            open_buffers: Arc::new(HashMap::new()),
            query_input,
            replace_input,
            mask_input,
            list_scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            origin: None,
            size: None,
            preview_height: DEFAULT_PREVIEW_HEIGHT,
            drawn: Rect {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            },
            drawn_list: 0.0,
            drawn_area: (0.0, 0.0),
            min_size: (MIN_WIDTH, 0.0),
            drag: None,
            preview_lines: None,
            preview_loading: None,
            area: Rc::new(Cell::new(None)),
            page_rows: 10,
            _subscriptions: subscriptions,
        }
    }

    /// Shows the window for `root` (the open folder), with `replace` or not, the selected text
    /// in the query when there is one, and the focus in the query. Searches again.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        root: Option<PathBuf>,
        excludes: Vec<String>,
        open_buffers: HashMap<PathBuf, Buffer>,
        replace: bool,
        selected: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.root != root {
            self.state.scope = Scope::default();
        }
        if root.is_none() {
            self.state.scope = Scope::OpenFiles;
        }
        self.root = root;
        self.excludes = excludes;
        self.open_buffers = Arc::new(open_buffers);
        self.state.replace = replace;
        self.query_input.update(cx, |input, cx| {
            if let Some(text) = selected {
                input.set_value(text, window, cx);
            }
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.state.text = self.query_input.read(cx).value().to_string();
        self.search(cx);
    }

    /// The buffers of the open documents changed (a replace): searches again with them.
    pub fn refresh(&mut self, open_buffers: HashMap<PathBuf, Buffer>, cx: &mut Context<Self>) {
        self.open_buffers = Arc::new(open_buffers);
        self.search(cx);
    }

    /// Starts the search over, after [`DEBOUNCE`].
    fn search(&mut self, cx: &mut Context<Self>) {
        let (generation, compiled) = self.state.restart();
        self.preview_lines = None;
        self.preview_loading = None;
        cx.notify();
        let Some((query, mask)) = compiled else {
            return;
        };
        let scope = self.state.scope.clone();
        let root = self.root.clone();
        let excludes = self.excludes.clone();
        let open = Arc::clone(&self.open_buffers);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DEBOUNCE).await;
            let stale = |this: &WeakEntity<Self>, cx: &mut AsyncApp| {
                !matches!(
                    this.read_with(cx, |view, _| view.state.generation == generation),
                    Ok(true)
                )
            };
            if stale(&this, cx) {
                return;
            }
            let started = Instant::now();
            let list_open = Arc::clone(&open);
            let files = cx
                .background_spawn(async move {
                    list_files(&scope, root.as_deref(), &excludes, &list_open)
                })
                .await;
            let total = files.len();
            let files = Arc::new(files);
            let mut next = 0;
            let mut room = MAX_MATCHES;
            while next < total && room > 0 {
                if stale(&this, cx) {
                    return;
                }
                let (batch_files, batch_open) = (Arc::clone(&files), Arc::clone(&open));
                let (batch_query, batch_mask) = (query.clone(), mask.clone());
                let from = next;
                let (results, end) = cx
                    .background_spawn(async move {
                        search_batch(
                            &batch_query,
                            &batch_mask,
                            &batch_files,
                            from,
                            &batch_open,
                            room,
                        )
                    })
                    .await;
                next = end;
                let added = this.update(cx, |view, cx| {
                    let room = view.state.add(generation, results);
                    cx.notify();
                    room
                });
                match added {
                    Ok(left) => room = left,
                    Err(_) => return,
                }
            }
            let _ = this.update(cx, |view, cx| {
                view.state.finish(generation);
                cx.notify();
            });
            log::debug!(
                "searched {next} of {total} files in {:?}",
                started.elapsed()
            );
        })
        .detach();
    }

    fn select_by(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.state.select_by(delta);
        self.reveal_selected();
        cx.notify();
    }

    /// Scrolls the list so the selected row shows, with its file row when it is the first match.
    fn reveal_selected(&mut self) {
        if let Some(row) = self.state.selected {
            let row = match self.state.row(row.saturating_sub(1)) {
                Some(Row::File(_)) => row - 1,
                _ => row,
            };
            self.list_scroll
                .scroll_to_item(row, ScrollStrategy::Nearest);
        }
    }

    /// Starts dragging `kind` from the pointer at `position`.
    fn start_drag(&mut self, kind: DragKind, position: Point<Pixels>) {
        self.drag = Some(Drag {
            kind,
            start: position,
            rect: self.drawn,
            preview: self.preview_height,
            list: self.drawn_list,
            moved: false,
        });
    }

    /// Where the window was left in an earlier session (#186). A place outside a smaller window is
    /// pushed back in when it is drawn.
    pub fn set_geometry(&mut self, geometry: FindFilesGeometry) {
        self.origin = geometry.origin.map(|[x, y]| point(px(x), px(y)));
        self.size = geometry.size.map(|[width, height]| (width, height));
        if let Some(height) = geometry.preview_height {
            self.preview_height = height.max(MIN_PREVIEW_HEIGHT);
        }
    }

    /// Saves where the window is and its size for the next session, off the main thread (#186).
    fn save_geometry(&self, cx: &mut Context<Self>) {
        let geometry = FindFilesGeometry {
            origin: self
                .origin
                .map(|origin| [f32::from(origin.x), f32::from(origin.y)]),
            size: self.size.map(|(width, height)| [width, height]),
            preview_height: (self.preview_height != DEFAULT_PREVIEW_HEIGHT)
                .then_some(self.preview_height),
        };
        cx.background_spawn(async move { crate::state::window::save_find_files(geometry) })
            .detach();
    }

    /// Ends a drag of the window, of one of its edges or of its splitter.
    fn end_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Keeps where it was drawn, inside the window, not where the pointer went past the
        // edge. A click that did not move it changes nothing.
        match self.drag.take() {
            Some(Drag {
                kind: DragKind::Move,
                moved: true,
                ..
            }) => {
                self.origin = Some(point(px(self.drawn.x), px(self.drawn.y)));
                self.save_geometry(cx);
            }
            Some(Drag { moved: true, .. }) => self.save_geometry(cx),
            _ => {}
        }
        // The keys (arrows, Enter, Escape) keep working after a drag.
        self.query_input
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    /// The pointer moved to `position` while dragging.
    fn drag_to(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(mut drag) = self.drag else {
            return;
        };
        let (dx, dy) = (
            f32::from(position.x - drag.start.x),
            f32::from(position.y - drag.start.y),
        );
        if !drag.moved && dx == 0.0 && dy == 0.0 {
            return;
        }
        drag.moved = true;
        match drag.kind {
            DragKind::Move => {
                self.origin = Some(point(px(drag.rect.x + dx), px(drag.rect.y + dy)));
            }
            DragKind::Resize(edges) => {
                let rect = resize(drag.rect, edges, (dx, dy), self.min_size, self.drawn_area);
                self.origin = Some(point(px(rect.x), px(rect.y)));
                self.size = Some((rect.width, rect.height));
            }
            DragKind::Split => {
                // The window keeps its height: what the preview gains, the list loses.
                if self.size.is_none() {
                    self.size = Some((drag.rect.width, drag.rect.height));
                    self.origin = Some(point(px(drag.rect.x), px(drag.rect.y)));
                }
                let min_list = (MIN_LIST_ROWS * FIND_FILES_ROW_HEIGHT + 2.0 * LIST_PADDING + 1.0)
                    .min(drag.list);
                self.preview_height =
                    split(drag.preview, drag.list, dy, MIN_PREVIEW_HEIGHT, min_list);
            }
        }
        // A shorter list keeps the selected row in sight.
        if !matches!(drag.kind, DragKind::Move) {
            self.reveal_selected();
        }
        self.drag = Some(drag);
        cx.notify();
    }

    /// A double click on what `kind` drags: the header puts the window back in its place, an
    /// edge gives it back its own size, the divider gives the preview its first height.
    fn reset(&mut self, kind: DragKind, cx: &mut Context<Self>) {
        self.drag = None;
        match kind {
            DragKind::Move => self.origin = None,
            DragKind::Resize(_) => self.size = None,
            DragKind::Split => self.preview_height = DEFAULT_PREVIEW_HEIGHT,
        }
        self.save_geometry(cx);
    }

    /// The edges and corners that resize the window: bands over its border, half outside it,
    /// drawn after it so they are on top.
    fn render_handles(&mut self, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let edges = |left, right, top, bottom| Edges {
            left,
            right,
            top,
            bottom,
        };
        let sides = [
            ("find-files-left", edges(true, false, false, false)),
            ("find-files-right", edges(false, true, false, false)),
            ("find-files-top", edges(false, false, true, false)),
            ("find-files-bottom", edges(false, false, false, true)),
            ("find-files-top-left", edges(true, false, true, false)),
            ("find-files-top-right", edges(false, true, true, false)),
            ("find-files-bottom-left", edges(true, false, false, true)),
            ("find-files-bottom-right", edges(false, true, false, true)),
        ];
        sides
            .into_iter()
            .map(|(id, which)| {
                let Rect {
                    x,
                    y,
                    width,
                    height,
                } = self.drawn;
                let half = EDGE_HANDLE / 2.0;
                // Each band: its left, top, width and height.
                let (left, top, w, h) = match (which.left, which.right, which.top, which.bottom) {
                    (true, _, false, false) => (
                        x - half,
                        y + CORNER_HANDLE,
                        EDGE_HANDLE,
                        height - 2.0 * CORNER_HANDLE,
                    ),
                    (_, true, false, false) => (
                        x + width - half,
                        y + CORNER_HANDLE,
                        EDGE_HANDLE,
                        height - 2.0 * CORNER_HANDLE,
                    ),
                    // The top edge is thin inside, to leave the header to the drag of the window.
                    (false, false, true, _) => (
                        x + CORNER_HANDLE,
                        y - half,
                        width - 2.0 * CORNER_HANDLE,
                        half + 2.0,
                    ),
                    (false, false, _, true) => (
                        x + CORNER_HANDLE,
                        y + height - half,
                        width - 2.0 * CORNER_HANDLE,
                        EDGE_HANDLE,
                    ),
                    (true, _, true, _) => (x - half, y - half, CORNER_HANDLE, CORNER_HANDLE),
                    (_, true, true, _) => (
                        x + width - CORNER_HANDLE + half,
                        y - half,
                        CORNER_HANDLE,
                        CORNER_HANDLE,
                    ),
                    (true, ..) => (
                        x - half,
                        y + height - CORNER_HANDLE + half,
                        CORNER_HANDLE,
                        CORNER_HANDLE,
                    ),
                    _ => (
                        x + width - CORNER_HANDLE + half,
                        y + height - CORNER_HANDLE + half,
                        CORNER_HANDLE,
                        CORNER_HANDLE,
                    ),
                };
                div()
                    .id(id)
                    .absolute()
                    .occlude()
                    .cursor(edge_cursor(which))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            match event.click_count {
                                2.. => this.reset(DragKind::Resize(which), cx),
                                _ => this.start_drag(DragKind::Resize(which), event.position),
                            }
                            cx.notify();
                        }),
                    )
                    .left(px(left))
                    .top(px(top))
                    .w(px(w))
                    .h(px(h))
            })
            .collect()
    }

    /// How many lines the preview shows, and how many of them go before the match.
    fn preview_line_count(&self) -> (usize, usize) {
        let count = ((self.preview_height - 2.0 * PREVIEW_PADDING) / PREVIEW_LINE_HEIGHT)
            .floor()
            .max(1.0) as usize;
        (count, (count - 1) / 2)
    }

    /// Reads, in the background, the lines the preview shows around the selected match when
    /// they are more than the match keeps, with their colors. A read of another match, or of
    /// another height, drops this one.
    fn load_preview(&mut self, cx: &mut Context<Self>) {
        let Some((file, matched)) = self.state.current() else {
            return;
        };
        let (count, before) = self.preview_line_count();
        let after = count - 1 - before;
        if before <= CONTEXT_LINES && after <= CONTEXT_LINES {
            return;
        }
        let key = (file.path.clone(), matched.line, count);
        if self
            .preview_lines
            .as_ref()
            .is_some_and(|lines| lines.key == key)
            || self.preview_loading.as_ref() == Some(&key)
        {
            return;
        }
        self.preview_loading = Some(key.clone());
        let buffer = self.open_buffers.get(&file.path).cloned();
        let (path, line) = (file.path.clone(), matched.line);
        cx.spawn(async move |this, cx| {
            let (lines, syntax) = cx
                .background_spawn(async move {
                    let Some(buffer) = buffer.or_else(|| read_text(&path)) else {
                        return (Vec::new(), Vec::new());
                    };
                    let lines = lines_around(&buffer, line, before, after);
                    let syntax = context_syntax(Language::detect(&path), &lines);
                    (lines, syntax)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.preview_loading.as_ref() != Some(&key) {
                    return;
                }
                view.preview_loading = None;
                view.preview_lines = Some(PreviewLines { key, lines, syntax });
                cx.notify();
            });
        })
        .detach();
    }

    /// A click on a file row: folds or unfolds its matches.
    fn toggle_file(&mut self, file: u32, cx: &mut Context<Self>) {
        self.state.toggle_file(file);
        cx.notify();
    }

    /// Enter: opens the selected match; the window closes unless pinned.
    fn open_selected(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some((file, matched)) = self.state.current() else {
            return;
        };
        cx.emit(FindFilesEvent::Open {
            path: file.path.clone(),
            offset: matched.offset.clone(),
        });
        if !self.state.pinned {
            cx.emit(FindFilesEvent::Close);
        }
    }

    /// `Ctrl+Enter`: the results in a tab, and the window closes.
    fn open_tab(&mut self, cx: &mut Context<Self>) {
        if self.state.files().is_empty() {
            return;
        }
        cx.emit(FindFilesEvent::OpenTab {
            query: self.state.text.clone(),
            files: self.state.files().to_vec(),
        });
        cx.emit(FindFilesEvent::Close);
    }

    fn replacement(&self, cx: &App) -> String {
        self.replace_input.read(cx).value().to_string()
    }

    /// Replace: the selected match alone.
    fn replace_selected(&mut self, cx: &mut Context<Self>) {
        let (Some(query), Some((file, matched))) = (self.state.query.clone(), self.state.current())
        else {
            return;
        };
        let files = vec![(file.path.clone(), vec![matched.offset.start])];
        cx.emit(FindFilesEvent::Replace {
            query,
            with: self.replacement(cx),
            preserve_case: self.state.preserve_case,
            files,
            confirm: false,
        });
    }

    /// Replace all: every match found, after a question.
    fn replace_all(&mut self, cx: &mut Context<Self>) {
        let Some(query) = self.state.query.clone() else {
            return;
        };
        let files = self
            .state
            .files()
            .iter()
            .map(|file| {
                let starts = file.matches.iter().map(|m| m.offset.start).collect();
                (file.path.clone(), starts)
            })
            .collect::<Vec<_>>();
        if files.is_empty() {
            return;
        }
        cx.emit(FindFilesEvent::Replace {
            query,
            with: self.replacement(cx),
            preserve_case: self.state.preserve_case,
            files,
            confirm: true,
        });
    }

    fn toggle_option(
        &mut self,
        flip: impl FnOnce(&mut telaio_text::SearchOptions),
        cx: &mut Context<Self>,
    ) {
        flip(&mut self.state.options);
        self.search(cx);
    }

    fn set_scope(&mut self, scope: Scope, cx: &mut Context<Self>) {
        self.state.scope = scope;
        self.search(cx);
    }

    /// "Directory…": asks for a directory and searches under it.
    fn pick_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.pop() else { return };
            let _ = this.update(cx, |view, cx| view.set_scope(Scope::Directory(path), cx));
        })
        .detach();
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        // Stops a running search: its next batch sees another generation.
        self.state.generation += 1;
        self.state.searching = false;
        cx.emit(FindFilesEvent::Close);
    }
}

/// The files to search for `scope`, with the path each one shows: relative to `root` when it is
/// inside it. Honors `.gitignore` and the exclude patterns, as the explorer does.
fn list_files(
    scope: &Scope,
    root: Option<&Path>,
    excludes: &[String],
    open: &HashMap<PathBuf, Buffer>,
) -> Vec<(PathBuf, String)> {
    let shown = |path: &Path| -> String {
        match root.and_then(|root| path.strip_prefix(root).ok()) {
            Some(relative) => relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
            None => path.display().to_string(),
        }
    };
    let walk = |dir: &Path| -> Vec<(PathBuf, String)> {
        let filter = ExplorerFilter::new(dir, excludes);
        let index = index_files(&filter, dir, MAX_FILES);
        (0..index.len())
            .map(|i| {
                let path = index.absolute(i);
                let relative = shown(&path);
                (path, relative)
            })
            .collect()
    };
    match (scope, root) {
        (Scope::Folder, Some(root)) => walk(root),
        (Scope::Directory(dir), _) => walk(dir),
        _ => {
            let mut files: Vec<(PathBuf, String)> = open
                .keys()
                .map(|path| (path.clone(), shown(path)))
                .collect();
            files.sort_by(|a, b| a.1.cmp(&b.1));
            files
        }
    }
}

/// Searches `files` from `from` on, until [`BATCH_FILES`] files, [`BATCH_TIME`] or `room`
/// matches. Returns the files with matches and where the next batch starts.
fn search_batch(
    query: &SearchQuery,
    mask: &FileMask,
    files: &[(PathBuf, String)],
    from: usize,
    open: &HashMap<PathBuf, Buffer>,
    room: usize,
) -> (Vec<FileResult>, usize) {
    let started = Instant::now();
    let mut results = Vec::new();
    let mut found = 0;
    let mut next = from;
    while next < files.len()
        && next - from < BATCH_FILES
        && started.elapsed() < BATCH_TIME
        && found < room
    {
        let (path, relative) = &files[next];
        next += 1;
        if !mask.matches(relative) {
            continue;
        }
        let matches = match open.get(path) {
            Some(buffer) => find_lines(query, buffer, room - found),
            None => match read_text(path) {
                Some(buffer) => find_lines(query, &buffer, room - found),
                None => continue,
            },
        };
        if matches.is_empty() {
            continue;
        }
        found += matches.len();
        // The colors of each match, from the lines around it: a few lines to parse, here in
        // the background, never the whole file.
        let language = Language::detect(path);
        let syntax = matches
            .iter()
            .map(|matched| context_syntax(language, &matched.context))
            .collect();
        results.push(FileResult {
            path: path.clone(),
            relative: relative.clone(),
            matches,
            syntax,
        });
    }
    (results, next)
}

impl Render for FindFilesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let replace = self.state.replace;
        let pinned = self.state.pinned;
        let mono = cx.theme().mono_font_family.clone();
        let hover = palette.hover;

        // The size and the place of the window, from the area it moves in.
        let area = self
            .area
            .get()
            .map(|bounds| bounds.size)
            .unwrap_or_else(|| window.viewport_size());
        let (area_width, area_height) = (f32::from(area.width), f32::from(area.height));
        let rows = self.state.row_count();
        let fields_height = match replace {
            true => 2.0 * FIELD_HEIGHT + FIELD_GAP,
            false => FIELD_HEIGHT,
        };
        let top_part = 2.0 + HEADER_HEIGHT + fields_height + TOOLBAR_HEIGHT;
        let fixed = top_part + FOOTER_HEIGHT;
        let min_list = MIN_LIST_ROWS * FIND_FILES_ROW_HEIGHT + 2.0 * LIST_PADDING + 1.0;
        let edge = crate::state::find_files::EDGE;
        // A window resized smaller than its list and its preview takes the height from the
        // preview once the list is at its least.
        if let Some((_, height)) = self.size {
            let room = height.min(area_height - 2.0 * edge)
                - fixed
                - min_list
                - 1.0
                - PREVIEW_HEADER_HEIGHT;
            self.preview_height = self.preview_height.min(room).max(MIN_PREVIEW_HEIGHT);
        }
        let preview_total = 1.0 + PREVIEW_HEADER_HEIGHT + self.preview_height;
        let (width, list_rows_height, message_height) = match self.size {
            // Its own size: as wide as it fits, and as tall as its results.
            None => {
                let list = match rows {
                    0 => 0.0,
                    _ => list_height(
                        rows,
                        FIND_FILES_ROW_HEIGHT,
                        2.0 * LIST_PADDING + 1.0,
                        area_height,
                        FIND_FILES_TOP,
                        fixed + preview_total,
                    ),
                };
                (
                    window_width(FIND_FILES_WIDTH, area_width),
                    list,
                    MESSAGE_HEIGHT,
                )
            }
            // A size of its own: the list takes what the rest leaves.
            Some((width, height)) => {
                let height = height.min(area_height - 2.0 * edge);
                (
                    width.min(area_width - 2.0 * edge),
                    (height - fixed - preview_total).max(min_list),
                    (height - fixed - 1.0).max(MESSAGE_HEIGHT),
                )
            }
        };
        let height = match rows {
            0 => fixed + 1.0 + message_height,
            _ => fixed + list_rows_height + preview_total,
        };
        let (x, y) = place(
            self.origin
                .map(|origin| (f32::from(origin.x), f32::from(origin.y))),
            (width, height),
            (area_width, area_height),
            FIND_FILES_TOP,
        );
        self.drawn = Rect {
            x,
            y,
            width,
            height,
        };
        self.drawn_list = list_rows_height;
        self.drawn_area = (area_width, area_height);
        self.min_size = (
            MIN_WIDTH,
            fixed + min_list + 1.0 + PREVIEW_HEADER_HEIGHT + MIN_PREVIEW_HEIGHT,
        );
        self.page_rows =
            (((list_rows_height - 2.0 * LIST_PADDING) / FIND_FILES_ROW_HEIGHT) as usize).max(1);
        self.load_preview(cx);

        let header = h_flex()
            .id("find-files-header")
            .flex_none()
            .h(px(HEADER_HEIGHT))
            .items_center()
            .gap(px(10.0))
            .pl(px(16.0))
            .pr(px(10.0))
            .cursor_move()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    match event.click_count {
                        // A double click puts the window back in its place, and the focus
                        // back in the query once the click is over.
                        2.. => {
                            this.origin = None;
                            cx.defer_in(window, |this, window, cx| {
                                this.query_input
                                    .update(cx, |input, cx| input.focus(window, cx));
                            });
                        }
                        _ => this.start_drag(DragKind::Move, event.position),
                    }
                    cx.notify();
                }),
            )
            .child(
                Icon::new(match replace {
                    true => IconName::Replace,
                    false => IconName::Search,
                })
                .size(px(14.0))
                .text_color(palette.fg_muted),
            )
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(match replace {
                        true => t!("find_files.title_replace"),
                        false => t!("find_files.title"),
                    }),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(if self.state.invalid.is_some() {
                        palette.danger
                    } else {
                        palette.fg_muted
                    })
                    .child(self.state.summary()),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("find-files-pin")
                    .flex_none()
                    .size(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .text_color(if pinned {
                        palette.accent_text
                    } else {
                        palette.fg_muted
                    })
                    .when(pinned, |button| button.bg(palette.accent_subtle))
                    .when(!pinned, |button| button.hover(move |style| style.bg(hover)))
                    .tooltip(move |window, cx| {
                        let label = match pinned {
                            true => t!("find_files.unpin"),
                            false => t!("find_files.pin"),
                        };
                        Tooltip::new(SharedString::from(label)).build(window, cx)
                    })
                    .child(Icon::new(IconName::Pin).size(px(14.0)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.pinned = !this.state.pinned;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("find-files-close")
                    .flex_none()
                    .size(px(26.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .text_color(palette.fg_muted)
                    .hover(move |style| style.bg(hover))
                    .tooltip(|window, cx| {
                        Tooltip::new(SharedString::from(t!("find.close"))).build(window, cx)
                    })
                    .child(Icon::new(IconName::X).size(px(15.0)))
                    .on_click(cx.listener(|this, _, _, cx| this.close(cx))),
            );

        let options = self.state.options;
        let query_field = Field::new(&self.query_input, FIELD_HEIGHT, 13.0)
            .invalid(self.state.invalid.is_some())
            .suffix(
                toggle(
                    "find-files-case",
                    IconName::CaseSensitive,
                    t!("find.case").into(),
                    &["alt-c"],
                    options.case_sensitive,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_option(|options| options.case_sensitive ^= true, cx)
                })),
            )
            .suffix(
                toggle(
                    "find-files-word",
                    IconName::WholeWord,
                    t!("find.whole_word").into(),
                    &["alt-w"],
                    options.whole_word,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_option(|options| options.whole_word ^= true, cx)
                })),
            )
            .suffix(
                toggle(
                    "find-files-regex",
                    IconName::Regex,
                    t!("find.regex").into(),
                    &["alt-x"],
                    options.regex,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_option(|options| options.regex ^= true, cx)
                })),
            );
        let replace_field = replace.then(|| {
            Field::new(&self.replace_input, FIELD_HEIGHT, 13.0).suffix(
                toggle(
                    "find-files-preserve-case",
                    IconName::CaseUpper,
                    t!("find.preserve_case").into(),
                    &[],
                    self.state.preserve_case,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.state.preserve_case = !this.state.preserve_case;
                    cx.notify();
                })),
            )
        });
        let fields = v_flex()
            .flex_none()
            .gap(px(FIELD_GAP))
            .px(px(12.0))
            .child(h_flex().child(query_field))
            .children(replace_field.map(|field| h_flex().child(field)));

        let scope_item = |id: &'static str, icon: IconName, label: SharedString, on: bool| {
            h_flex()
                .id(id)
                .flex_none()
                .h(px(20.0))
                .items_center()
                .gap(px(6.0))
                .px(px(10.0))
                .rounded(px(5.0))
                .border_1()
                .cursor_pointer()
                .text_color(if on { palette.fg } else { palette.fg_muted })
                .when(on, |item| {
                    item.bg(palette.raised).border_color(palette.border_strong)
                })
                .when(!on, |item| {
                    item.border_color(gpui::transparent_black())
                        .hover(move |style| style.bg(hover))
                })
                .child(Icon::new(icon).size(px(12.0)))
                .child(label)
        };
        let directory_label: SharedString = match &self.state.scope {
            Scope::Directory(dir) => dir
                .file_name()
                .map(|name| format!("{}/", name.to_string_lossy()))
                .unwrap_or_else(|| dir.display().to_string())
                .into(),
            _ => t!("find_files.scope_directory").into(),
        };
        let folder_label: SharedString = self
            .root
            .as_ref()
            .and_then(|root| root.file_name())
            .map(|name| name.to_string_lossy().into_owned().into())
            .unwrap_or_else(|| t!("find_files.scope_folder").into());
        let has_folder = self.root.is_some();
        let scopes = h_flex()
            .flex_none()
            .h(px(26.0))
            .items_center()
            .gap(px(2.0))
            .p(px(2.0))
            .rounded(px(7.0))
            .bg(palette.surface)
            .border_1()
            .border_color(palette.border)
            .text_size(px(12.5))
            .when(has_folder, |row| {
                row.child(
                    scope_item(
                        "find-files-scope-folder",
                        IconName::Folder,
                        folder_label,
                        self.state.scope == Scope::Folder,
                    )
                    .tooltip(|window, cx| {
                        Tooltip::new(SharedString::from(t!("find_files.scope_folder")))
                            .build(window, cx)
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.set_scope(Scope::Folder, cx))),
                )
            })
            .child(
                scope_item(
                    "find-files-scope-directory",
                    IconName::FolderSearch,
                    directory_label,
                    matches!(self.state.scope, Scope::Directory(_)),
                )
                .on_click(cx.listener(|this, _, window, cx| this.pick_directory(window, cx))),
            )
            .child(
                scope_item(
                    "find-files-scope-open",
                    IconName::FileText,
                    t!("find_files.scope_open").into(),
                    self.state.scope == Scope::OpenFiles,
                )
                .on_click(cx.listener(|this, _, _, cx| this.set_scope(Scope::OpenFiles, cx))),
            );
        let toolbar = h_flex()
            .flex_none()
            .h(px(TOOLBAR_HEIGHT))
            .items_center()
            .gap(px(10.0))
            .px(px(12.0))
            .pt(px(8.0))
            .pb(px(10.0))
            .child(scopes)
            .child(div().flex_1())
            .child(
                div()
                    .id("find-files-mask")
                    .flex_none()
                    .w(px(240.0))
                    .tooltip(|window, cx| {
                        Tooltip::new(SharedString::from(t!("find_files.mask_tooltip")))
                            .build(window, cx)
                    })
                    .child(
                        h_flex()
                            .child(Field::new(&self.mask_input, 26.0, 12.0).icon(IconName::Funnel)),
                    ),
            );

        let body = match rows {
            0 => self.render_message(message_height, cx).into_any_element(),
            _ => {
                let list = uniform_list(
                    "find-files-rows",
                    rows,
                    cx.processor(|view, range: std::ops::Range<usize>, _window, cx| {
                        let colors = SyntaxColors::new(&cx.theme().highlight_theme, &cx.palette());
                        range.map(|row| view.render_row(row, &colors, cx)).collect()
                    }),
                )
                .track_scroll(&self.list_scroll)
                .size_full();
                // The divider of every splitter (#161), on the list's bottom edge. Only its press:
                // the drag layer follows the moves of every drag of this window, this one too.
                let divider = Splitter::new("find-files-divider", Axis::Vertical)
                    .at(px(list_rows_height))
                    .on_press(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                        match event.click_count {
                            2.. => this.reset(DragKind::Split, cx),
                            _ => this.start_drag(DragKind::Split, event.position),
                        }
                        cx.notify();
                    }));
                v_flex()
                    .relative()
                    .child(
                        div()
                            .h(px(list_rows_height))
                            .border_t_1()
                            .border_color(palette.border)
                            .py(px(LIST_PADDING))
                            .child(list),
                    )
                    .child(self.render_preview(&mono, cx))
                    .child(divider)
                    .into_any_element()
            }
        };

        let footer = h_flex()
            .flex_none()
            .h(px(FOOTER_HEIGHT))
            .items_center()
            .gap(px(14.0))
            .pl(px(16.0))
            .pr(px(12.0))
            .border_t_1()
            .border_color(palette.border)
            .text_size(px(12.0))
            .text_color(palette.fg_muted)
            .child(key_hint(
                &["\u{2191}", "\u{2193}"],
                t!("find_files.key_choose").into(),
                &palette,
            ))
            .child(key_hint(
                &[ENTER_KEY],
                t!("find_files.key_open").into(),
                &palette,
            ))
            .child(key_hint(
                &["Esc"],
                t!("find_files.key_close").into(),
                &palette,
            ))
            .child(div().flex_1())
            .child(
                TriCheckbox::new(
                    "find-files-new-tab",
                    if self.state.new_tab {
                        CheckState::Checked
                    } else {
                        CheckState::Unchecked
                    },
                )
                .label(t!("find_files.new_tab"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.state.new_tab = !this.state.new_tab;
                    cx.notify();
                })),
            )
            .map(|footer| match replace {
                true => footer
                    .child(
                        SecondaryButton::new("find-files-replace", t!("find_files.replace"))
                            .height(28.0)
                            .disabled(self.state.current().is_none())
                            .on_click(cx.listener(|this, _, _, cx| this.replace_selected(cx))),
                    )
                    .child(
                        PrimaryButton::new(
                            "find-files-replace-all",
                            t!(
                                "find_files.replace_all",
                                count = telaio_app::number::format_integer(
                                    self.state.match_count() as u64
                                )
                            ),
                        )
                        .height(28.0)
                        .disabled(self.state.match_count() == 0)
                        .on_click(cx.listener(|this, _, _, cx| this.replace_all(cx))),
                    ),
                false => footer.child(
                    SecondaryButton::new("find-files-open-tab", t!("find_files.open_tab"))
                        .height(28.0)
                        .key_hint(OPEN_TAB_HINT)
                        .disabled(self.state.files().is_empty())
                        .on_click(cx.listener(|this, _, _, cx| this.open_tab(cx))),
                ),
            });

        let panel = v_flex()
            .id("find-files")
            .key_context(CONTEXT)
            .track_focus(&self.focus_handle)
            .occlude()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(width))
            .bg(palette.overlay)
            .border_1()
            .border_color(palette.border_strong)
            .rounded(px(RADIUS_DIALOG))
            .shadow(palette.shadow.clone())
            .overflow_hidden()
            .text_size(px(13.0))
            .on_action(cx.listener(|this, _: &CloseFindFiles, _, cx| this.close(cx)))
            .on_action(cx.listener(|this, _: &NextResult, _, cx| this.select_by(1, cx)))
            .on_action(cx.listener(|this, _: &PreviousResult, _, cx| this.select_by(-1, cx)))
            .on_action(cx.listener(|this, _: &NextPage, _, cx| {
                let page = this.page_rows as isize;
                this.select_by(page, cx)
            }))
            .on_action(cx.listener(|this, _: &PreviousPage, _, cx| {
                let page = this.page_rows as isize;
                this.select_by(-page, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleCase, _, cx| {
                this.toggle_option(|options| options.case_sensitive ^= true, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleWholeWord, _, cx| {
                this.toggle_option(|options| options.whole_word ^= true, cx)
            }))
            .on_action(cx.listener(|this, _: &ToggleRegex, _, cx| {
                this.toggle_option(|options| options.regex ^= true, cx)
            }))
            .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, _, cx| {
                // The edges that resize it reach a little outside: a press there is not out.
                let Rect {
                    x,
                    y,
                    width,
                    height,
                } = this.drawn;
                let corner = this.area.get().map(|area| area.origin).unwrap_or_default();
                let (px_, py_) = (
                    f32::from(event.position.x - corner.x),
                    f32::from(event.position.y - corner.y),
                );
                let half = EDGE_HANDLE / 2.0;
                let on_edge = px_ >= x - half
                    && px_ <= x + width + half
                    && py_ >= y - half
                    && py_ <= y + height + half;
                if !this.state.pinned && this.drag.is_none() && !on_edge {
                    this.close(cx);
                }
            }))
            .child(header)
            .child(fields)
            .child(toolbar)
            .child(body)
            .child(footer);

        // Measures the area the window moves in, and draws again when it changed size.
        let measured = Rc::clone(&self.area);
        let view = cx.entity_id();
        let measure = canvas(
            move |bounds, _, cx| {
                if measured.get() != Some(bounds) {
                    measured.set(Some(bounds));
                    cx.notify(view);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();

        // While something is dragged, a layer over everything, the window included, follows the
        // pointer: under the window it would miss the moves the window covers.
        let drag = self.drag.map(|drag| {
            div()
                .id("find-files-drag")
                .absolute()
                .inset_0()
                .occlude()
                .cursor(drag_cursor(drag.kind))
                .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, window, cx| {
                    if event.dragging() {
                        this.drag_to(event.position, cx);
                    } else {
                        this.end_drag(window, cx);
                    }
                }))
                // The second press of a double click lands here.
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _, cx| {
                        if event.click_count >= 2
                            && let Some(drag) = this.drag
                        {
                            this.reset(drag.kind, cx);
                            cx.notify();
                        }
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.end_drag(window, cx)),
                )
                // The button may also come up outside the window.
                .on_mouse_up_out(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| this.end_drag(window, cx)),
                )
        });
        div()
            .absolute()
            .inset_0()
            .child(measure)
            .child(panel)
            .children(self.render_handles(cx))
            .children(drag)
    }
}

/// The pointer while `kind` is dragged.
fn drag_cursor(kind: DragKind) -> CursorStyle {
    match kind {
        DragKind::Move => CursorStyle::ClosedHand,
        DragKind::Split => CursorStyle::ResizeUpDown,
        DragKind::Resize(edges) => edge_cursor(edges),
    }
}

/// The pointer over the edges `edges`.
fn edge_cursor(edges: Edges) -> CursorStyle {
    match (edges.left || edges.right, edges.top || edges.bottom) {
        (true, false) => CursorStyle::ResizeLeftRight,
        (false, _) => CursorStyle::ResizeUpDown,
        (true, true) if edges.left == edges.top => CursorStyle::ResizeUpLeftDownRight,
        (true, true) => CursorStyle::ResizeUpRightDownLeft,
    }
}

/// A key and what it does, for the footer: `[↑] [↓] choose`.
fn key_hint(keys: &[&str], label: SharedString, palette: &crate::theme::Palette) -> Div {
    h_flex()
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .children(keys.iter().map(|key| {
            div()
                .flex()
                .items_center()
                .justify_center()
                .min_w(px(16.0))
                .h(px(16.0))
                .px(px(4.0))
                .border_1()
                .border_color(palette.border_strong)
                .rounded(px(4.0))
                .text_size(px(10.5))
                .child(key.to_string())
        }))
        .child(label)
}

/// The Enter key, as the footer shows it.
#[cfg(target_os = "macos")]
const ENTER_KEY: &str = "\u{21b5}";
#[cfg(not(target_os = "macos"))]
const ENTER_KEY: &str = "Enter";

/// The key that leaves the results in a tab, as the footer shows it.
#[cfg(target_os = "macos")]
const OPEN_TAB_HINT: &str = "\u{2318}\u{21b5}";
#[cfg(not(target_os = "macos"))]
const OPEN_TAB_HINT: &str = "Ctrl+Enter";

impl FindFilesView {
    /// One row of the results: a file (its icon, name, folder and count, a click folds it), or a
    /// match (its line number and its line).
    fn render_row(&self, row: usize, colors: &SyntaxColors, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette();
        let hover = palette.hover;
        match self.state.row(row) {
            Some(Row::File(index)) => {
                let Some(file) = self.state.files().get(index as usize) else {
                    return div().h(px(FIND_FILES_ROW_HEIGHT)).into_any_element();
                };
                let (icon, color) = file_icon(file_kind(file.name()), &palette);
                let collapsed = self.state.is_collapsed(index);
                h_flex()
                    .id(("find-files-file", row))
                    .w_full()
                    .h(px(FIND_FILES_ROW_HEIGHT))
                    .items_center()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .text_size(px(12.5))
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .child(
                        Icon::new(match collapsed {
                            true => IconName::ChevronRight,
                            false => IconName::ChevronDown,
                        })
                        .size(px(12.0))
                        .text_color(palette.fg_subtle),
                    )
                    .child(Icon::new(icon).size(px(13.0)).text_color(color))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .child(file.name().to_string()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(palette.fg_muted)
                            .child(file.dir().to_string()),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(11.5))
                            .text_color(palette.fg_muted)
                            .child(telaio_app::number::format_integer(file.matches.len() as u64)),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.toggle_file(index, cx);
                        this.query_input
                            .update(cx, |input, cx| input.focus(window, cx));
                    }))
                    .into_any_element()
            }
            Some(Row::Match(_, index)) => {
                let Some((result, matched)) = self.state.match_at(row) else {
                    return div().h(px(FIND_FILES_ROW_HEIGHT)).into_any_element();
                };
                let selected = self.state.selected == Some(row);
                let replacement =
                    self.preview_replacement(&matched.text[matched.range.clone()], cx);
                let text = match_text(
                    &matched.text,
                    &matched.range,
                    true,
                    result.line_spans(index as usize),
                    replacement.as_deref(),
                    selected,
                    colors,
                    &palette,
                );
                h_flex()
                    .id(("find-files-row", row))
                    .relative()
                    .w_full()
                    .h(px(FIND_FILES_ROW_HEIGHT))
                    .items_center()
                    .gap(px(12.0))
                    .pl(px(40.0))
                    .pr(px(16.0))
                    .cursor_pointer()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(px(12.5))
                    .when(selected, |row| {
                        row.bg(palette.accent_subtle).child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(2.0))
                                .bg(palette.accent),
                        )
                    })
                    .when(!selected, |row| row.hover(move |style| style.bg(hover)))
                    .child(
                        div()
                            .flex_none()
                            .min_w(px(36.0))
                            .text_right()
                            .text_color(palette.fg_muted)
                            .child((matched.line + 1).to_string()),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(text))
                    .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                        this.state.selected = Some(row);
                        // The keys (arrows, Enter, Escape) keep working after a click.
                        this.query_input
                            .update(cx, |input, cx| input.focus(window, cx));
                        cx.notify();
                        if event.click_count() > 1 {
                            this.open_selected(window, cx);
                        }
                    }))
                    .into_any_element()
            }
            None => div().h(px(FIND_FILES_ROW_HEIGHT)).into_any_element(),
        }
    }

    /// What shows instead of the list when there is none: searching, no results, or how to start.
    fn render_message(&self, height: f32, cx: &mut Context<Self>) -> Div {
        let palette = cx.palette();
        let (icon, text) = if self.state.searching {
            (Some(IconName::LoaderCircle), t!("find_files.searching"))
        } else if self.state.query.is_some() || self.state.invalid.is_some() {
            (None, t!("find.no_results"))
        } else {
            (None, t!("find_files.type_to_search"))
        };
        h_flex()
            .h(px(1.0 + height))
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .border_t_1()
            .border_color(palette.border)
            .text_size(px(12.0))
            .text_color(palette.fg_muted)
            .children(icon.map(|icon| Icon::new(icon).size(px(14.0))))
            .child(text)
    }

    /// The replacement of `matched` while Replace in files shows, for the preview of the change.
    fn preview_replacement(&self, matched: &str, cx: &App) -> Option<String> {
        if !self.state.replace {
            return None;
        }
        let query = self.state.query.as_ref()?;
        Some(query.replacement(matched, &self.replacement(cx), self.state.preserve_case))
    }

    /// The preview of the selected match: its file and the lines around it.
    fn render_preview(&self, mono: &SharedString, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette();
        let Some((file, matched)) = self.state.current() else {
            return div()
                .h(px(1.0 + PREVIEW_HEADER_HEIGHT + self.preview_height))
                .flex()
                .items_center()
                .justify_center()
                .border_t_1()
                .border_color(palette.border)
                .bg(palette.bg)
                .text_size(px(12.0))
                .text_color(palette.fg_subtle)
                .child(t!("find_files.preview_empty"))
                .into_any_element();
        };
        let replacement = self.preview_replacement(&matched.text[matched.range.clone()], cx);
        let colors = SyntaxColors::new(&cx.theme().highlight_theme, &palette);
        let index = self
            .state
            .selected
            .and_then(|row| match self.state.row(row) {
                Some(Row::Match(_, index)) => Some(index as usize),
                _ => None,
            })
            .unwrap_or_default();
        // The lines read for this height when there are, else the context the match keeps.
        let (count, before) = self.preview_line_count();
        let after = count - 1 - before;
        let read = self.preview_lines.as_ref().filter(|read| {
            read.key == (file.path.clone(), matched.line, count) && !read.lines.is_empty()
        });
        let shown: Vec<(&(usize, String), &[LineSpan])> = match read {
            Some(read) => read
                .lines
                .iter()
                .enumerate()
                .map(|(line, text)| (text, read.syntax.get(line).map_or(&[][..], Vec::as_slice)))
                .collect(),
            None => matched
                .context
                .iter()
                .enumerate()
                .filter(|(_, (number, _))| {
                    number + before >= matched.line && *number <= matched.line + after
                })
                .map(|(line, text)| (text, file.context_spans(index, line)))
                .collect(),
        };
        let lines = shown.into_iter().map(|((number, text), spans)| {
            let current = *number == matched.line;
            let content = match current {
                true => match_text(
                    &matched.text,
                    &matched.range,
                    false,
                    // The spans fit the text only when the line was not cut around the match.
                    if *text == matched.text { spans } else { &[] },
                    replacement.as_deref(),
                    true,
                    &colors,
                    &palette,
                ),
                false => syntax_text(text, spans, &colors),
            };
            h_flex()
                .h(px(PREVIEW_LINE_HEIGHT))
                .when(current, |line| line.bg(palette.hover))
                .child(
                    div()
                        .flex_none()
                        .w(px(52.0))
                        .pr(px(14.0))
                        .text_right()
                        .text_color(if current {
                            palette.fg
                        } else {
                            palette.fg_subtle
                        })
                        .child((number + 1).to_string()),
                )
                .child(div().flex_1().min_w_0().truncate().child(content))
        });
        v_flex()
            .child(
                h_flex()
                    .h(px(1.0 + PREVIEW_HEADER_HEIGHT))
                    .items_center()
                    .gap(px(8.0))
                    .px(px(16.0))
                    .border_t_1()
                    .border_color(palette.border)
                    .bg(palette.surface)
                    .text_size(px(12.0))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .child(file.name().to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(palette.fg_muted)
                            .child(file.dir().to_string()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(palette.fg_muted)
                            .child(t!("find_files.line", line = matched.line + 1)),
                    ),
            )
            .child(
                v_flex()
                    .h(px(self.preview_height))
                    .overflow_hidden()
                    .py(px(PREVIEW_PADDING))
                    .bg(palette.bg)
                    .font_family(mono.clone())
                    .text_size(px(12.5))
                    .whitespace_nowrap()
                    .children(lines),
            )
            .into_any_element()
    }
}

/// The text of a match's line, in its syntax colors: the match tinted (strong when `strong`),
/// or, with a `replacement`, the old text struck through and the new one in green. `trim` leaves
/// the indentation out, for the rows of the list. `syntax` is the line's spans.
#[allow(clippy::too_many_arguments)]
pub(crate) fn match_text(
    text: &str,
    range: &std::ops::Range<usize>,
    trim: bool,
    syntax: &[(std::ops::Range<usize>, Highlight)],
    replacement: Option<&str>,
    strong: bool,
    colors: &SyntaxColors,
    palette: &crate::theme::Palette,
) -> AnyElement {
    let (shown, pieces) = pieces(text, range, trim, syntax, replacement);
    let highlights: Vec<_> = pieces
        .into_iter()
        .filter_map(|piece| {
            let color = piece.highlight.and_then(|highlight| colors.get(highlight));
            let style = match piece.part {
                Part::Plain => HighlightStyle {
                    color: Some(color?),
                    ..Default::default()
                },
                Part::Match => HighlightStyle {
                    color,
                    background_color: Some(if strong {
                        palette.accent.opacity(0.45)
                    } else {
                        palette.warning.opacity(0.24)
                    }),
                    ..Default::default()
                },
                Part::Old => HighlightStyle {
                    color: Some(palette.fg_subtle),
                    strikethrough: Some(StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(palette.fg_subtle),
                    }),
                    ..Default::default()
                },
                Part::New => HighlightStyle {
                    background_color: Some(palette.success.opacity(0.2)),
                    ..Default::default()
                },
            };
            Some((piece.range, style))
        })
        .collect();
    StyledText::new(shown)
        .with_highlights(highlights)
        .into_any_element()
}

/// A line of the preview in its syntax colors.
fn syntax_text(
    text: &str,
    syntax: &[(std::ops::Range<usize>, Highlight)],
    colors: &SyntaxColors,
) -> AnyElement {
    let highlights: Vec<_> = syntax
        .iter()
        .filter(|(range, _)| range.end <= text.len())
        .filter_map(|(range, highlight)| {
            let color = colors.get(*highlight)?;
            Some((
                range.clone(),
                HighlightStyle {
                    color: Some(color),
                    ..Default::default()
                },
            ))
        })
        .collect();
    StyledText::new(text.to_string())
        .with_highlights(highlights)
        .into_any_element()
}
