//! The diff tab: what changed in one file, from the last commit to the file on disk, as one
//! column with the line numbers of both sides, the added lines in green and the removed ones in
//! red, the changed words emphasized. Each block of changes has a check, whether it goes into the
//! next commit (the selection of #151, as the comparer's checks), and Revert. The patch is read with the whole file as context and parsed (`telaio_git::parse_file_diff`) on the
//! background executor; the rows are a `uniform_list`, so a long file costs only the rows on
//! screen. Long lines scroll sideways under the line numbers and the block's buttons, which stay
//! in place. There is one diff tab: opening another file's diff reuses it.

use std::cell::Cell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::scroll::ScrollbarAxis;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_diff::{CompareEvent, CompareLabels, CompareView, SideLabel, WorkSide};
use telaio_editor::SyntaxColors;
use telaio_git::{
    ApplyTarget, ChangeBlock, DiffSource, FileDiff, FileVersion, GitError, LineKind, Repo,
    block_patch, parse_file_diff,
};
use telaio_ui::components::{
    CheckState, ConfirmDialog, EmptyState, GhostButton, NeutralButtonExt, SecondaryButton,
    TriCheckbox, open_confirm_dialog,
};

use crate::actions::{NextDiffChange, OpenDiffFile, PreviousDiffChange, ToggleDiffCheck};
use crate::state::git_diff::{
    HeaderFit, LineSpans, block_at_row, block_new_line, diff_syntax, expand_tabs, header_fit,
    segments,
};
use crate::state::locale::plural;
use crate::theme::{Palette, PaletteExt};

use super::super::root::AppView;
use super::super::scrollbars::{SCROLLBAR_GUTTER, scrollbar_overlay};
use super::letter_color;

/// Width of the column of the checks, left of the line numbers, where the current block's bar is.
const CHECK_WIDTH: f32 = 22.0;
/// Width of each line number column.
const NUMBER_WIDTH: f32 = 52.0;
/// Width of the column with the sign of a line.
const SIGN_WIDTH: f32 = 16.0;
/// Space after the end of the longest line when scrolled to the right.
const END_PADDING: f32 = 24.0;
/// Height of the header.
const HEADER_HEIGHT: f32 = 40.0;
/// The key context of the diff tab, where `F7`, `Shift+F7` and `F4` are bound (`actions.rs`).
const DIFF_KEY_CONTEXT: &str = "GitDiff";
/// How long the "press again" hint stays under the header.
const EDGE_HINT_TIME: Duration = Duration::from_secs(3);
/// Width of the minimap on the right of the diff (#105).
const MINIMAP_WIDTH: f32 = 64.0;
/// Below this width the diff stays in one column, even side by side (#126).
const SIDE_BY_SIDE_MIN_WIDTH: f32 = 900.0;
/// The least height of a mark on the minimap, so a one-line change is still seen.
const MINIMAP_MIN_MARK: f32 = 2.0;
/// Above this many bytes on a side of the file the diff is shown without syntax colors, as a
/// big response body in Postino.
const HIGHLIGHT_MAX_BYTES: usize = 4 * 1024 * 1024;

/// A patch read and parsed.
struct Loaded {
    diff: Arc<FileDiff>,
    patch: Arc<str>,
    /// The columns of the longest line, as drawn (tabs are four columns).
    longest: usize,
    /// The keys of the comparer's blocks of the same texts (`telaio_diff::state::block_keys`),
    /// which the commit selection is kept by.
    keys: Arc<Vec<u64>>,
    /// Per change block of the patch, the comparer's blocks it covers: usually one.
    members: Arc<Vec<Vec<usize>>>,
    /// The changed rows for the minimap: first row, how many, removed or added.
    marks: Arc<Vec<(usize, usize, LineKind)>>,
    /// Per line, its syntax spans; empty without a grammar.
    syntax: Arc<Vec<LineSpans>>,
    /// The file in `HEAD` and on disk, for the comparer; taken when it is built.
    sides: Option<(String, Option<WorkSide>)>,
    additions: usize,
    deletions: usize,
}

impl Loaded {
    /// Reads `repo_path`'s patch from `HEAD` to the work tree with the whole file as context,
    /// parses it and matches its blocks with the comparer's, which the commit selection uses.
    /// With `commit`, the file's change in that commit instead (#169): nothing to check nor to
    /// compare side by side.
    fn read(repo: &Repo, repo_path: &str, commit: Option<&str>) -> Result<Self, GitError> {
        let source = match commit {
            Some(oid) => DiffSource::Commit(oid.to_string()),
            None => DiffSource::HeadToWorkTree,
        };
        let patch = repo.diff_full(repo_path, &source)?;
        let diff = parse_file_diff(&patch);
        let count = |kind: LineKind| diff.lines.iter().filter(|line| line.kind == kind).count();
        let (additions, deletions) = (count(LineKind::Added), count(LineKind::Removed));
        // The minimap's marks: the removed rows of each block, then its added ones.
        let marks = diff
            .blocks
            .iter()
            .flat_map(|block| {
                [
                    (block.first_line, block.removed, LineKind::Removed),
                    (
                        block.first_line + block.removed,
                        block.added,
                        LineKind::Added,
                    ),
                ]
            })
            .filter(|(_, rows, _)| *rows > 0)
            .collect();
        let longest = diff
            .lines
            .iter()
            .map(|line| {
                line.text
                    .chars()
                    .map(|ch| if ch == '\t' { 4 } else { 1 })
                    .sum()
            })
            .max()
            .unwrap_or(0);
        let (keys, members) = if diff.binary || commit.is_some() {
            (Vec::new(), Vec::new())
        } else {
            selection_blocks(repo, repo_path, &diff)
        };
        let syntax = diff_syntax(
            &diff,
            telaio_syntax::Language::detect(Path::new(repo_path)),
            HIGHLIGHT_MAX_BYTES,
        );
        let sides = (!diff.binary && commit.is_none()).then(|| read_sides(repo, repo_path));
        Ok(Loaded {
            sides,
            marks: Arc::new(marks),
            syntax: Arc::new(syntax),
            diff: Arc::new(diff),
            patch: patch.into(),
            longest,
            keys: Arc::new(keys),
            members: Arc::new(members),
            additions,
            deletions,
        })
    }
}

/// The file in `HEAD` (empty when it is not there) and the file on disk (`None` when it was
/// deleted or is not text), for the comparer (#144). `HEAD`, not the index: what is checked in
/// the comparer goes into the next commit over `HEAD` (#151).
fn read_sides(repo: &Repo, repo_path: &str) -> (String, Option<WorkSide>) {
    let head = repo
        .file_at(repo_path, &FileVersion::Head)
        .ok()
        .flatten()
        .unwrap_or_default();
    let path = repo.root().join(repo_path);
    let work = match ted_workspace::load_file(&path) {
        Ok(ted_workspace::LoadedFile {
            content: ted_workspace::FileContent::Text { buffer, lossy, bom },
            modified,
            ..
        }) => Some(WorkSide {
            buffer,
            bom,
            read_only: lossy,
            path: Some(path),
            modified,
        }),
        _ => None,
    };
    (head, work)
}

/// The keys of the blocks the commit selection knows for `repo_path` (`HEAD` against the file on
/// disk, found as the comparer and the commit find them, #151), and for each block of `diff` the
/// ones it covers.
fn selection_blocks(repo: &Repo, repo_path: &str, diff: &FileDiff) -> (Vec<u64>, Vec<Vec<usize>>) {
    let head = repo
        .file_at(repo_path, &FileVersion::Head)
        .ok()
        .flatten()
        .unwrap_or_default();
    let disk = std::fs::read_to_string(repo.root().join(repo_path)).unwrap_or_default();
    let blocks = telaio_diff::state::blocks(&head, &disk);
    let keys = telaio_diff::state::block_keys(&head, &disk, &blocks);
    let members = diff
        .blocks
        .iter()
        .map(|block| covered(block, &blocks))
        .collect();
    (keys, members)
}

/// The comparer's blocks a block of the patch covers: those whose lines meet its lines on both
/// sides.
fn covered(block: &ChangeBlock, blocks: &[telaio_diff::Block]) -> Vec<usize> {
    let old_start = (block.old_start as usize).saturating_sub(1);
    let new_start = (block.new_start as usize).saturating_sub(1);
    let old = old_start..old_start + block.removed;
    let new = new_start..new_start + block.added;
    blocks
        .iter()
        .enumerate()
        .filter(|(_, other)| meets(&old, &other.left) && meets(&new, &other.right))
        .map(|(index, _)| index)
        .collect()
}

/// Whether two line ranges share a line, or an empty one sits inside or at the edge of the other.
fn meets(a: &std::ops::Range<usize>, b: &std::ops::Range<usize>) -> bool {
    if a.is_empty() || b.is_empty() {
        (b.start..=b.end).contains(&a.start) || (a.start..=a.end).contains(&b.start)
    } else {
        a.start < b.end && b.start < a.end
    }
}

/// The view of the diff tab.
pub(crate) struct DiffView {
    repo: Repo,
    /// The file, relative to the repository root, `/` separated.
    repo_path: String,
    /// The file, relative to the open folder: what the header shows and what Open file opens.
    path: String,
    /// Its status letter, as in the Git panel.
    letter: char,
    app: WeakEntity<AppView>,
    /// The last read, `None` while the first one runs.
    loaded: Option<Result<Loaded, String>>,
    task: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    /// The sideways scroll of the lines' text, kept by an empty element as wide as the longest
    /// line, under the list.
    text_scroll: ScrollHandle,
    /// Where `F7`, `Shift+F7` and `F4` act.
    focus: FocusHandle,
    /// Focus the tab on the next render: a file was just opened in it.
    focus_pending: bool,
    /// The change block the counter, `F7` and `F4` start from.
    current: usize,
    /// Scroll to [`Self::current`] on the next render, where the layout is known.
    scroll_pending: bool,
    /// Land on the last block of the next file read (`Shift+F7` past the first block).
    land_last: bool,
    /// Land on the block at this line (0 based, of the file on disk) of the next file read: the
    /// change panel's Show diff (#150).
    land_line: Option<usize>,
    /// The "press again" hint while it shows: `true` for the next file, `false` for the previous.
    edge_hint: Option<bool>,
    /// Hides the hint after [`EDGE_HINT_TIME`], a one-shot timer.
    hint_task: Option<Task<()>>,
    /// The width of the diff area in the last frame, for what the header fits.
    area_width: Rc<Cell<f32>>,
    /// The minimap's bounds in the last frame, for a click or a drag on it.
    minimap_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The side by side comparer (telaio's), built once the files are read while the setting is
    /// on (#144).
    pub(crate) comparer: Option<Entity<CompareView>>,
    /// In one column, the check of each of the comparer's blocks of the file (see
    /// [`Loaded::keys`]), from the selection; `None` until it is asked.
    checks: Option<Vec<bool>>,
    /// The block under the pointer, which shows its Revert.
    hovered: Option<usize>,
    /// The commit whose change of the file it shows, read only (#169); `None` for the changes
    /// not committed yet.
    commit: Option<String>,
    /// Whether it is the diff inside the history tab, where `F4` opens it in the diff tab.
    embedded: bool,
}

impl DiffView {
    pub(crate) fn new(
        repo: Repo,
        repo_path: String,
        path: String,
        letter: char,
        app: WeakEntity<AppView>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = DiffView::blank(repo, repo_path, path, letter, app, cx);
        view.reload(cx);
        view
    }

    fn blank(
        repo: Repo,
        repo_path: String,
        path: String,
        letter: char,
        app: WeakEntity<AppView>,
        cx: &mut Context<Self>,
    ) -> Self {
        DiffView {
            repo,
            repo_path,
            path,
            letter,
            app,
            loaded: None,
            task: None,
            scroll: UniformListScrollHandle::new(),
            text_scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            focus_pending: true,
            current: 0,
            scroll_pending: false,
            land_last: false,
            land_line: None,
            edge_hint: None,
            hint_task: None,
            area_width: Rc::new(Cell::new(f32::MAX)),
            minimap_bounds: Rc::default(),
            comparer: None,
            checks: None,
            hovered: None,
            commit: None,
            embedded: false,
        }
    }

    /// The change of `repo_path` in commit `oid`, read only (#169). `embedded` inside the history
    /// tab.
    pub(crate) fn for_commit(
        repo: Repo,
        oid: String,
        repo_path: String,
        letter: char,
        app: WeakEntity<AppView>,
        embedded: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = DiffView::blank(repo, repo_path.clone(), repo_path, letter, app, cx);
        view.commit = Some(oid);
        view.embedded = embedded;
        view.focus_pending = !embedded;
        view.reload(cx);
        view
    }

    /// Whether it shows a commit's change, read only.
    pub(crate) fn is_commit(&self) -> bool {
        self.commit.is_some()
    }

    /// Shows another file of a commit, keeping the view.
    pub(crate) fn show_commit(
        &mut self,
        repo: Repo,
        oid: String,
        repo_path: String,
        letter: char,
        cx: &mut Context<Self>,
    ) {
        if self.repo_path != repo_path || self.commit.as_deref() != Some(oid.as_str()) {
            self.loaded = None;
            self.scroll = UniformListScrollHandle::new();
            self.text_scroll.set_offset(point(px(0.0), px(0.0)));
        }
        self.commit = Some(oid);
        self.focus_pending = !self.embedded;
        self.edge_hint = None;
        self.path = repo_path.clone();
        (self.repo, self.repo_path, self.letter) = (repo, repo_path, letter);
        self.reload(cx);
    }

    /// Where the diff's keys act, for the root to focus when the tab is shown again.
    pub(crate) fn focus_handle(&self) -> &FocusHandle {
        &self.focus
    }

    /// Makes the next file read land on its last block, for `Shift+F7` from the previous file.
    pub(crate) fn land_on_last(&mut self) {
        self.land_last = true;
    }

    /// Makes the next file read land on the block at `line` (0 based, of the file on disk).
    pub(crate) fn land_on_line(&mut self, line: usize) {
        self.land_line = Some(line);
    }

    /// The first block that reaches `line` of the file on disk, or comes after it.
    fn block_at_line(&self, line: usize, cx: &App) -> Option<usize> {
        match (&self.loaded, self.comparer_shown(cx)) {
            (_, Some(comparer)) => comparer
                .read(cx)
                .blocks()
                .iter()
                .position(|block| block.right.end.max(block.right.start + 1) > line),
            (Some(Ok(loaded)), None) => loaded.diff.blocks.iter().position(|block| {
                let start = (block.new_start as usize).saturating_sub(1);
                start + block.added.max(1) > line
            }),
            _ => None,
        }
    }

    /// Whether the diff shows its two sides side by side now: the setting, in a wide enough tab.
    fn side_active(&self, cx: &App) -> bool {
        self.commit.is_none()
            && self.area_width.get() >= SIDE_BY_SIDE_MIN_WIDTH
            && self
                .app
                .upgrade()
                .is_some_and(|app| app.read(cx).settings.git_diff_side_by_side)
    }

    /// Shows the diff side by side or in one column, remembered in the settings.
    fn set_side_by_side(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.app.update(cx, |app, cx| {
            app.change(window, cx, |settings| settings.git_diff_side_by_side = on)
        });
        // The comparer is fed by the reads; one made while it was off brings it up to date.
        if on {
            self.reload(cx);
        }
        self.scroll_pending = true;
        cx.notify();
    }

    fn block_count(&self, cx: &App) -> usize {
        match (&self.loaded, self.comparer_shown(cx)) {
            (_, Some(comparer)) => comparer.read(cx).blocks().len(),
            (Some(Ok(loaded)), None) => loaded.diff.blocks.len(),
            _ => 0,
        }
    }

    /// The comparer, when the diff shows side by side now.
    fn comparer_shown(&self, cx: &App) -> Option<&Entity<CompareView>> {
        self.comparer.as_ref().filter(|_| self.side_active(cx))
    }

    /// `F7` and `Shift+F7`: the next or previous block, or, pressed again at the last or first
    /// one, the next or previous changed file (Postino #224).
    fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let count = self.block_count(cx);
        let next = if forward {
            (self.current + 1 < count).then_some(self.current + 1)
        } else {
            self.current.checked_sub(1).filter(|_| count > 0)
        };
        if let Some(next) = next {
            self.current = next;
            self.scroll_pending = true;
            self.edge_hint = None;
            cx.notify();
            return;
        }
        // A commit's file has no neighbours in the Git panel.
        if self.commit.is_some() {
            return;
        }
        if self.edge_hint == Some(forward) {
            self.edge_hint = None;
            let (app, repo_path) = (self.app.clone(), self.repo_path.clone());
            // Deferred: opening the file shows it in this same view.
            window.defer(cx, move |window, cx| {
                let _ = app.update(cx, |app, cx| {
                    app.open_neighbour_diff(&repo_path, forward, window, cx)
                });
            });
            cx.notify();
            return;
        }
        self.edge_hint = Some(forward);
        self.hint_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(EDGE_HINT_TIME).await;
            let _ = this.update(cx, |view, cx| {
                view.edge_hint = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// A click or a drag at `y` on the minimap centers the diff on that point of the file.
    fn scroll_minimap(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let (Some(bounds), Some(Ok(loaded))) = (self.minimap_bounds.get(), &self.loaded) else {
            return;
        };
        let height = f32::from(bounds.size.height);
        if height <= 0.0 {
            return;
        }
        let fraction = (f32::from(y - bounds.origin.y) / height).clamp(0.0, 1.0);
        let count = loaded.diff.lines.len();
        let row = ((fraction * count as f32) as usize).min(count.saturating_sub(1));
        self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        cx.notify();
    }

    /// The minimap: the whole file in the height of the diff, with the removed and added rows
    /// marked in their colors and the visible part as a box (#105, design `ted 0.7.0`). It paints
    /// only the marks, one per side of a block, never the lines.
    fn render_minimap(
        &self,
        loaded: &Loaded,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let marks = loaded.marks.clone();
        let count = loaded.diff.lines.len().max(1) as f32;
        let scroll = self.scroll.clone();
        let cell = self.minimap_bounds.clone();
        let (added, removed) = (palette.success, palette.danger);
        let (viewport_fill, viewport_border) = (palette.hover, palette.border_strong);
        let painter = canvas(
            move |bounds, _, _| cell.set(Some(bounds)),
            move |bounds, _, window, _| {
                let height = f32::from(bounds.size.height);
                for (first, rows, kind) in marks.iter() {
                    let top = *first as f32 / count * height;
                    let tall = (*rows as f32 / count * height).max(MINIMAP_MIN_MARK);
                    let color = if *kind == LineKind::Added {
                        added
                    } else {
                        removed
                    };
                    window.paint_quad(fill(
                        Bounds::new(
                            point(bounds.origin.x, bounds.origin.y + px(top)),
                            size(bounds.size.width, px(tall)),
                        ),
                        color,
                    ));
                }
                // The visible part, from the list's last layout.
                let state = scroll.0.borrow();
                if let Some(item) = state.last_item_size {
                    let content = f32::from(item.contents.height);
                    if content > f32::from(item.item.height) && content > 0.0 {
                        let offset = -f32::from(state.base_handle.offset().y);
                        let top = offset / content * height;
                        let tall = f32::from(item.item.height) / content * height;
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(bounds.origin.x, bounds.origin.y + px(top)),
                                    size(bounds.size.width, px(tall.max(4.0))),
                                ),
                                viewport_fill,
                            )
                            .border_widths(px(1.0))
                            .border_color(viewport_border),
                        );
                    }
                }
            },
        )
        .size_full();
        div()
            .id("diff-minimap")
            .flex_none()
            .w(px(MINIMAP_WIDTH))
            .h_full()
            .border_l_1()
            .border_color(palette.border)
            .cursor_pointer()
            .child(painter)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|view, event: &MouseDownEvent, _, cx| {
                    view.scroll_minimap(event.position.y, cx)
                }),
            )
            .on_mouse_move(cx.listener(|view, event: &MouseMoveEvent, _, cx| {
                if event.pressed_button == Some(MouseButton::Left) {
                    view.scroll_minimap(event.position.y, cx);
                }
            }))
            .into_any_element()
    }

    /// A click on a changed line makes its block the current one.
    fn select_row(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(Ok(loaded)) = &self.loaded else {
            return;
        };
        if let Some(block) = block_at_row(&loaded.diff, row) {
            self.current = block;
            self.edge_hint = None;
            cx.notify();
        }
    }

    /// `F4` and Open file: the file in the editor, at the line of the current change.
    fn open_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // A commit's change: from the history, in the diff tab; in the diff tab, nowhere.
        if let Some(oid) = self.commit.clone() {
            if self.embedded {
                let (app, repo_path, letter) =
                    (self.app.clone(), self.repo_path.clone(), self.letter);
                window.defer(cx, move |window, cx| {
                    let _ = app.update(cx, |app, cx| {
                        app.open_commit_diff(oid, repo_path, letter, window, cx)
                    });
                });
            }
            return;
        }
        if self.letter == 'D' {
            return;
        }
        let line = match (&self.loaded, self.comparer_shown(cx)) {
            (_, Some(comparer)) => comparer
                .read(cx)
                .blocks()
                .get(self.current)
                .map(|block| block.right.start),
            (Some(Ok(loaded)), None) => block_new_line(&loaded.diff, self.current),
            _ => None,
        };
        let (app, path) = (self.app.clone(), self.path.clone());
        window.defer(cx, move |window, cx| {
            let _ = app.update(cx, |app, cx| {
                app.open_changed_file_at(&path, line, window, cx)
            });
        });
    }

    /// The tab's name: the file name.
    pub(crate) fn title(&self) -> String {
        let name = self.path.rsplit('/').next().unwrap_or(&self.path);
        match &self.commit {
            Some(oid) => t!("git.diff.tab_commit", name = name, oid = short_oid(oid)).into_owned(),
            None => t!("git.diff.tab", name = name).into_owned(),
        }
    }

    /// Shows another file, keeping the tab.
    pub(crate) fn show(
        &mut self,
        repo: Repo,
        repo_path: String,
        path: String,
        letter: char,
        cx: &mut Context<Self>,
    ) {
        if self.repo_path != repo_path || self.commit.is_some() {
            self.commit = None;
            self.loaded = None;
            self.comparer = None;
            self.checks = None;
            self.hovered = None;
            self.scroll = UniformListScrollHandle::new();
            self.text_scroll.set_offset(point(px(0.0), px(0.0)));
        }
        self.focus_pending = true;
        self.edge_hint = None;
        (self.repo, self.repo_path, self.path, self.letter) = (repo, repo_path, path, letter);
        self.reload(cx);
    }

    /// Reads the patch again (after a status change). The rows stay until the new ones arrive.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        let repo = self.repo.clone();
        let repo_path = self.repo_path.clone();
        let commit = self.commit.clone();
        // A new file starts on its first block (or its last, from Shift+F7); a reload of the same
        // one keeps the current block.
        let fresh = self.loaded.is_none();
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { Loaded::read(&repo, &repo_path, commit.as_deref()) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.loaded = Some(result.map_err(|error| {
                    log::warn!("reading a diff failed: {error}");
                    error.to_string()
                }));
                view.update_comparer(cx);
                view.sync_checks(cx);
                let count = view.block_count(cx);
                if fresh {
                    let last = std::mem::take(&mut view.land_last);
                    let line = view.land_line.take();
                    view.current = match (last, line) {
                        (true, _) => count.saturating_sub(1),
                        (false, Some(line)) => view.block_at_line(line, cx).unwrap_or(0),
                        (false, None) => 0,
                    };
                    view.scroll_pending = count > 0;
                } else {
                    view.current = view.current.min(count.saturating_sub(1));
                }
                cx.notify();
            });
        }));
    }

    /// The patch of change block `index`.
    fn block(&self, index: usize) -> Option<(Repo, String)> {
        let Some(Ok(loaded)) = &self.loaded else {
            return None;
        };
        let patch = block_patch(&loaded.patch, &loaded.diff, index)?;
        Some((self.repo.clone(), patch))
    }

    /// The check of change block `block` in one column: on when every block of the selection it
    /// covers is checked, mixed when some are. `None` without checks.
    fn block_check(&self, block: usize) -> Option<CheckState> {
        let (Some(Ok(loaded)), Some(checks)) = (&self.loaded, &self.checks) else {
            return None;
        };
        let members = loaded
            .members
            .get(block)
            .filter(|members| !members.is_empty())?;
        let on = members
            .iter()
            .filter(|member| checks.get(**member).copied().unwrap_or(false))
            .count();
        Some(if on == members.len() {
            CheckState::Checked
        } else if on == 0 {
            CheckState::Unchecked
        } else {
            CheckState::Mixed
        })
    }

    /// Checks change block `block` for the next commit, or unchecks it (#167).
    fn toggle_block(&mut self, block: usize, cx: &mut Context<Self>) {
        let Some(state) = self.block_check(block) else {
            return;
        };
        let Some(Ok(loaded)) = &self.loaded else {
            return;
        };
        let on = state != CheckState::Checked;
        let (keys, members) = (loaded.keys.clone(), loaded.members[block].clone());
        if let Some(checks) = &mut self.checks {
            for member in &members {
                if let Some(check) = checks.get_mut(*member) {
                    *check = on;
                }
            }
        }
        self.current = block;
        let (path, untracked) = (self.repo_path.clone(), self.letter == 'U');
        if let Some(app) = self.app.upgrade() {
            cx.defer(move |cx| {
                app.update(cx, |app, cx| {
                    for member in members {
                        app.git
                            .selection
                            .set_block(&path, untracked, &keys, member, on);
                    }
                    app.rebuild_git_rows(cx);
                    app.update_diff_checks(cx);
                    cx.notify();
                });
            });
        }
        cx.notify();
    }

    /// `Space`: checks or unchecks the current block, in one column.
    fn toggle_current(&mut self, cx: &mut Context<Self>) {
        if self.comparer_shown(cx).is_none() {
            self.toggle_block(self.current, cx);
        }
    }

    /// Puts change block `index` back as it was in the last commit, in the work tree. Asks first
    /// when the setting says so.
    fn revert_block(&mut self, index: usize, window: &mut Window, cx: &mut App) {
        let Some((repo, block)) = self.block(index) else {
            return;
        };
        let target = ApplyTarget::WorkTree;
        let app = self.app.clone();
        let confirm = app
            .upgrade()
            .is_some_and(|app| app.read(cx).settings.git_confirm_discard);
        let revert = move |window: &mut Window, cx: &mut App| {
            let (repo, block) = (repo.clone(), block.clone());
            let _ = app.update(cx, |app, cx| {
                app.run_git_write(window, cx, move || repo.apply(&block, target, true));
            });
        };
        if !confirm {
            revert(window, cx);
            return;
        }
        open_confirm_dialog(
            window,
            cx,
            ConfirmDialog {
                title: t!("git.diff.revert_title").into(),
                text: t!("git.diff.revert_text").into(),
                confirm_label: t!("git.diff.revert").into(),
                destructive: true,
                show_cancel: true,
                icon: None,
                on_confirm: Rc::new(revert),
            },
        );
    }

    fn render_header(&self, palette: &Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self
            .path
            .rsplit('/')
            .next()
            .unwrap_or(&self.path)
            .to_string();
        let folder = self
            .path
            .rsplit_once('/')
            .map(|(folder, _)| format!("{folder}/"))
            .unwrap_or_default();
        let summary = match (&self.loaded, self.comparer_shown(cx)) {
            // Side by side, what is left between the index and the file being edited.
            (Some(Ok(_)), Some(comparer)) => {
                let blocks = comparer.read(cx).blocks();
                let added = blocks.iter().map(|block| block.right.len()).sum();
                let removed = blocks.iter().map(|block| block.left.len()).sum();
                Some((added, removed, blocks.len()))
            }
            (Some(Ok(loaded)), None) => {
                Some((loaded.additions, loaded.deletions, loaded.diff.blocks.len()))
            }
            _ => None,
        };
        let mono = cx.theme().mono_font_family.clone();
        // Inside the history the buttons are icons: the file's name needs the room.
        let full = !self.embedded && header_fit(self.area_width.get()) == HeaderFit::Full;
        let navigation = summary
            .filter(|(_, _, blocks)| *blocks > 0)
            .map(|(_, _, blocks)| self.render_navigation(blocks, full, palette, cx));
        let read_only = self.commit.as_ref().map(|oid| {
            div()
                .flex_none()
                .px(px(6.0))
                .py(px(1.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(palette.border_strong)
                .text_size(px(11.0))
                .text_color(palette.fg_muted)
                .whitespace_nowrap()
                .child(t!("git.diff.commit_read_only", oid = short_oid(oid)).into_owned())
        });
        let shows_open = match &self.commit {
            Some(_) => self.embedded,
            None => self.letter != 'D',
        };
        let open_label = if self.commit.is_some() {
            t!("git.diff.open_tab")
        } else {
            t!("git.diff.open_file")
        };
        let open_file = shows_open.then(|| {
            let open = cx.listener(|view, _: &ClickEvent, window, cx| view.open_file(window, cx));
            if full {
                SecondaryButton::new("diff-open-file", open_label.clone())
                    .icon(Icon::new(IconName::FileText))
                    .key_hint("F4")
                    .on_click(open)
                    .into_any_element()
            } else {
                Button::new("diff-open-file")
                    .neutral_bordered(cx, palette.raised, palette.border_strong, palette.fg_muted)
                    .size(px(28.0))
                    .rounded(px(7.0))
                    .icon(Icon::new(IconName::FileText).size(px(13.0)))
                    .tooltip_with_action(open_label.clone(), &OpenDiffFile, Some(DIFF_KEY_CONTEXT))
                    .on_click(open)
                    .into_any_element()
            }
        });
        h_flex()
            .flex_none()
            .h(px(HEADER_HEIGHT))
            .px_3()
            .gap(px(10.0))
            .items_center()
            .border_b_1()
            .border_color(palette.border)
            .child(
                div()
                    .font_family(mono.clone())
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(letter_color(self.letter, palette))
                    .child(self.letter.to_string()),
            )
            // The folder gives way first, then the name: nothing overlaps (Postino #289).
            .child(
                h_flex()
                    .min_w_0()
                    .flex_shrink(1.0)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(
                        div()
                            .min_w_0()
                            .flex_shrink(1.0)
                            .overflow_hidden()
                            .text_ellipsis()
                            .text_color(palette.fg_subtle)
                            .child(folder),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(name),
                    ),
            )
            .children(summary.map(|(additions, deletions, blocks)| {
                h_flex()
                    .gap(px(6.0))
                    .font_family(mono)
                    .text_size(px(11.5))
                    .child(
                        div()
                            .text_color(palette.success)
                            .child(format!("+{additions}")),
                    )
                    .child(
                        div()
                            .text_color(palette.danger)
                            .child(format!("\u{2212}{deletions}")),
                    )
                    .when(blocks == 0, |summary| {
                        summary.child(
                            div()
                                .text_color(palette.fg_subtle)
                                .child(plural("git.diff.blocks", blocks)),
                        )
                    })
                    .flex_none()
                    .whitespace_nowrap()
            }))
            .children(self.render_commit_checks(palette, cx))
            .children(read_only)
            .child(div().flex_1())
            .children(self.render_layout_toggle(palette, cx))
            .children(navigation)
            .children(open_file)
    }

    /// In one column or side by side (#126): two icons in one bordered box, the chosen one lit.
    /// Only where the tab is wide enough for two sides.
    fn render_layout_toggle(
        &self,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.commit.is_some()
            || self.area_width.get() < SIDE_BY_SIDE_MIN_WIDTH
            || !matches!(&self.loaded, Some(Ok(loaded)) if !loaded.diff.lines.is_empty())
        {
            return None;
        }
        let side = self.side_active(cx);
        let option = |id: &'static str,
                      icon: IconName,
                      tooltip: String,
                      on: bool,
                      cx: &mut Context<Self>| {
            Button::new(id)
                .neutral_ghost(
                    cx,
                    if on {
                        palette.accent_text
                    } else {
                        palette.fg_muted
                    },
                )
                .size(px(26.0))
                .rounded(px(0.0))
                .when(on, |button| button.bg(palette.accent_subtle))
                .icon(Icon::new(icon).size(px(14.0)))
                .tooltip(tooltip)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.set_side_by_side(id == "diff-side-by-side", window, cx)
                }))
        };
        Some(
            h_flex()
                .flex_none()
                .border_1()
                .border_color(palette.border_strong)
                .rounded(px(7.0))
                .overflow_hidden()
                .child(option(
                    "diff-inline",
                    IconName::Rows2,
                    t!("git.diff.inline").into_owned(),
                    !side,
                    cx,
                ))
                .child(div().w(px(1.0)).h(px(26.0)).bg(palette.border_strong))
                .child(option(
                    "diff-side-by-side",
                    IconName::Columns2,
                    t!("git.diff.side_by_side").into_owned(),
                    side,
                    cx,
                ))
                .into_any_element(),
        )
    }

    /// The counter and the Previous and Next buttons, in one bordered box, with the "press
    /// again" hint under them.
    fn render_navigation(
        &self,
        blocks: usize,
        full: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let step = |id: &'static str,
                    icon: IconName,
                    label: Option<String>,
                    tooltip: String,
                    action: &dyn Action,
                    forward: bool,
                    cx: &mut Context<Self>| {
            Button::new(id)
                .neutral_ghost(cx, palette.fg_muted)
                .h(px(26.0))
                .px(px(if label.is_some() { 8.0 } else { 6.0 }))
                .rounded(px(0.0))
                .icon(Icon::new(icon).size(px(14.0)))
                .when_some(label, |button, label| button.label(label))
                .tooltip_with_action(tooltip, action, Some(DIFF_KEY_CONTEXT))
                .on_click(cx.listener(move |view, _, window, cx| view.step(forward, window, cx)))
        };
        let previous = step(
            "diff-previous",
            IconName::ChevronUp,
            full.then(|| t!("git.diff.previous").into_owned()),
            t!("git.diff.previous_tooltip").into_owned(),
            &PreviousDiffChange,
            false,
            cx,
        );
        let next = step(
            "diff-next",
            IconName::ChevronDown,
            full.then(|| t!("git.diff.next").into_owned()),
            t!("git.diff.next_tooltip").into_owned(),
            &NextDiffChange,
            true,
            cx,
        );
        let (current, total) = (self.current + 1, blocks);
        let counter = if full && total == 1 {
            t!("git.diff.position_one", current = current, total = total)
        } else if full {
            t!("git.diff.position", current = current, total = total)
        } else {
            t!("git.diff.position_short", current = current, total = total)
        };
        // Deferred, so it paints over the lines below the header.
        let hint = self.edge_hint.map(|forward| {
            let text = if forward {
                t!("git.diff.hint_next")
            } else {
                t!("git.diff.hint_previous")
            };
            deferred(
                div()
                    .absolute()
                    .top(px(34.0))
                    .right_0()
                    .px(px(8.0))
                    .py(px(5.0))
                    .rounded(px(6.0))
                    .bg(palette.raised)
                    .border_1()
                    .border_color(palette.border_strong)
                    .shadow_md()
                    .text_size(px(12.0))
                    .text_color(palette.fg)
                    .whitespace_nowrap()
                    .child(text.into_owned()),
            )
            .with_priority(1)
        });
        h_flex()
            .relative()
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(palette.fg_subtle)
                    .whitespace_nowrap()
                    .child(counter.into_owned()),
            )
            .child(
                h_flex()
                    .h(px(28.0))
                    .items_center()
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(palette.border_strong)
                    .bg(palette.raised)
                    .overflow_hidden()
                    .child(previous)
                    .child(div().w(px(1.0)).h_full().bg(palette.border_strong))
                    .child(next),
            )
            .children(hint)
            .into_any_element()
    }
}

impl Render for DiffView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let comparing = matches!(&self.loaded, Some(Ok(loaded))
            if !loaded.diff.binary && !loaded.diff.lines.is_empty())
            && self.comparer_shown(cx).is_some();
        let body = if comparing {
            self.render_comparer(cx)
        } else {
            self.render_lines(&palette, window, cx)
        };
        if std::mem::take(&mut self.focus_pending) {
            self.focus.focus(window, cx);
        }
        self.render_frame(body, &palette, cx)
    }
}

impl DiffView {
    /// The diff in one column: a list of the patch's lines.
    fn render_lines(
        &mut self,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = palette.clone();
        match &self.loaded {
            None => div().flex_1().into_any_element(),
            Some(Err(error)) => div()
                .flex_1()
                .child(
                    EmptyState::new(t!("git.diff.error"))
                        .icon(Icon::new(IconName::CircleAlert))
                        .description(error.clone()),
                )
                .into_any_element(),
            Some(Ok(loaded)) if loaded.diff.binary => div()
                .flex_1()
                .child(EmptyState::new(t!("git.diff.binary")).icon(Icon::new(IconName::File)))
                .into_any_element(),
            Some(Ok(loaded)) if loaded.diff.lines.is_empty() => div()
                .flex_1()
                .child(
                    EmptyState::new(t!("git.diff.no_changes"))
                        .icon(Icon::new(IconName::CircleCheck)),
                )
                .into_any_element(),
            Some(Ok(loaded)) => {
                let count = loaded.diff.lines.len();
                let theme = cx.theme();
                let text_system = window.text_system();
                let char_width = text_system
                    .advance(
                        text_system.resolve_font(&font(theme.mono_font_family.clone())),
                        theme.mono_font_size,
                        '0',
                    )
                    .map_or(theme.mono_font_size * 0.6, |advance| advance.width);
                let text_width = char_width * loaded.longest as f32
                    + px(CHECK_WIDTH + NUMBER_WIDTH * 2.0 + SIGN_WIDTH + END_PADDING);
                let mut lines = uniform_list(
                    "diff-lines",
                    count,
                    cx.processor(|view, range: std::ops::Range<usize>, _window, cx| {
                        let palette = cx.palette();
                        let colors = SyntaxColors::new(&cx.theme().highlight_theme, &palette);
                        let Some(Ok(loaded)) = &view.loaded else {
                            return Vec::new();
                        };
                        let diff = loaded.diff.clone();
                        let syntax = loaded.syntax.clone();
                        let current = diff.blocks.get(view.current).map(|block| {
                            block.first_line..block.first_line + block.removed + block.added
                        });
                        range
                            .filter_map(|index| diff.lines.get(index).map(|line| (index, line)))
                            .map(|(index, line)| {
                                let block = diff
                                    .blocks
                                    .iter()
                                    .position(|block| block.first_line == index);
                                let check = block.and_then(|block| {
                                    view.block_check(block).map(|state| {
                                        TriCheckbox::new(("diff-check", block), state)
                                            .on_click(cx.listener(move |view, _, _, cx| {
                                                view.toggle_block(block, cx)
                                            }))
                                            .into_any_element()
                                    })
                                });
                                let actions = block
                                    .filter(|_| view.commit.is_none())
                                    .filter(|block| {
                                        view.hovered == Some(*block) || view.current == *block
                                    })
                                    .map(|block| render_block_actions(block, cx));
                                let row_block = block_at_row(&diff, index);
                                let scroll_x = view.text_scroll.offset().x;
                                let spans = syntax.get(index).map_or(&[][..], Vec::as_slice);
                                let style = LineStyle {
                                    palette: &palette,
                                    colors: &colors,
                                    current: current
                                        .as_ref()
                                        .is_some_and(|rows| rows.contains(&index)),
                                };
                                div()
                                    .id(("diff-row", index))
                                    .on_click(
                                        cx.listener(move |view, _, _, cx| {
                                            view.select_row(index, cx)
                                        }),
                                    )
                                    .on_hover(cx.listener(move |view, hovered: &bool, _, cx| {
                                        if *hovered && view.hovered != row_block {
                                            view.hovered = row_block;
                                            cx.notify();
                                        }
                                    }))
                                    .child(render_line(
                                        index, line, spans, check, actions, scroll_x, style, cx,
                                    ))
                                    .into_any_element()
                            })
                            .collect()
                    }),
                )
                .track_scroll(&self.scroll)
                .size_full()
                // The block buttons and the last line stay clear of the scrollbars.
                .pr(px(SCROLLBAR_GUTTER))
                .pb(px(SCROLLBAR_GUTTER));
                // A sideways wheel moves the text, not the lines.
                lines.style().restrict_scroll_to_axis = Some(true);
                if std::mem::take(&mut self.scroll_pending)
                    && let Some(block) = loaded.diff.blocks.get(self.current)
                {
                    self.scroll
                        .scroll_to_item(block.first_line, ScrollStrategy::Center);
                }
                let minimap = self.render_minimap(loaded, &palette, cx);
                let list_area = div()
                    .id("diff-list-area")
                    .on_hover(cx.listener(|view, hovered: &bool, _, cx| {
                        if !*hovered && view.hovered.take().is_some() {
                            cx.notify();
                        }
                    }))
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        div()
                            .id("diff-text-scroll")
                            .absolute()
                            .inset_0()
                            .overflow_x_scroll()
                            .restrict_scroll_to_axis()
                            .track_scroll(&self.text_scroll)
                            .child(div().h_full().w(text_width)),
                    )
                    .child(lines)
                    .child(scrollbar_overlay(
                        &self.scroll,
                        ScrollbarAxis::Vertical,
                        "diff-vertical-scrollbar",
                        &palette,
                    ))
                    .child(scrollbar_overlay(
                        &self.text_scroll,
                        ScrollbarAxis::Horizontal,
                        "diff-horizontal-scrollbar",
                        &palette,
                    ));
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .child(list_area)
                    .child(minimap)
                    .into_any_element()
            }
        }
    }

    /// The tab around the diff: its header and its keys.
    fn render_frame(
        &mut self,
        body: AnyElement,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        // The area's width, for the header of the next frame; a change renders again.
        let width = self.area_width.clone();
        let id = cx.entity_id();
        let measure = canvas(
            move |bounds, _, cx| {
                let now = f32::from(bounds.size.width);
                if (width.get() - now).abs() > 0.5 {
                    width.set(now);
                    cx.notify(id);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();
        v_flex()
            .id("diff-view")
            .relative()
            .size_full()
            .bg(palette.bg)
            .track_focus(&self.focus)
            .key_context(DIFF_KEY_CONTEXT)
            .on_action(
                cx.listener(|view, _: &NextDiffChange, window, cx| view.step(true, window, cx)),
            )
            .on_action(
                cx.listener(|view, _: &PreviousDiffChange, window, cx| {
                    view.step(false, window, cx)
                }),
            )
            .on_action(cx.listener(|view, _: &OpenDiffFile, window, cx| view.open_file(window, cx)))
            .on_action(cx.listener(|view, _: &ToggleDiffCheck, _, cx| view.toggle_current(cx)))
            .child(measure)
            .child(self.render_header(palette, cx))
            .child(body)
    }
}

/// Revert, for change block `block`: shown while the pointer is over it or it is the current one.
fn render_block_actions(block: usize, cx: &mut Context<DiffView>) -> AnyElement {
    h_flex()
        .gap(px(4.0))
        .child(
            GhostButton::new(("diff-revert", block), t!("git.diff.revert")).on_click(
                cx.listener(move |view, _, window, cx| view.revert_block(block, window, cx)),
            ),
        )
        .into_any_element()
}

/// One line of the diff: the old and new line numbers, the sign, the text with its changed words
/// emphasized, and the block's buttons on its first line.
/// The colors a line is drawn with, looked up once per frame.
#[derive(Clone, Copy)]
struct LineStyle<'a> {
    palette: &'a Palette,
    colors: &'a SyntaxColors,
    /// Whether the line is in the current block: an accent bar on its left edge.
    current: bool,
}

#[allow(clippy::too_many_arguments)]
fn render_line(
    index: usize,
    line: &telaio_git::DiffLine,
    syntax: &[(std::ops::Range<usize>, telaio_syntax::Highlight)],
    check: Option<AnyElement>,
    actions: Option<AnyElement>,
    scroll_x: Pixels,
    style: LineStyle,
    cx: &App,
) -> AnyElement {
    let palette = style.palette;
    let (tint, emphasis, sign, sign_color) = kind_style(line.kind, palette);
    let theme = cx.theme();
    let mono = theme.mono_font_family.clone();
    let size = theme.mono_font_size;
    let number = |number: Option<u32>| {
        div()
            .flex_none()
            .w(px(NUMBER_WIDTH))
            .pr(px(10.0))
            .text_right()
            .text_color(palette.fg_subtle)
            .child(number.map(|n| n.to_string()).unwrap_or_default())
    };
    // Tabs are drawn as four spaces; `segments` moves the ranges to match.
    let text: SharedString = expand_tabs(&line.text).into();
    let highlights: Vec<_> = segments(&line.text, syntax, &line.emphasis)
        .into_iter()
        .map(|segment| {
            (
                segment.range,
                HighlightStyle {
                    color: segment
                        .highlight
                        .and_then(|highlight| style.colors.get(highlight)),
                    background_color: segment.emphasis.then_some(emphasis),
                    ..Default::default()
                },
            )
        })
        .collect();
    h_flex()
        .id(("diff-line", index))
        .w_full()
        .h(px(f32::from(size) * 1.6))
        .items_center()
        .font_family(mono)
        .text_size(size)
        .when_some(tint, |row, tint| row.bg(tint))
        .relative()
        .when(style.current, |row| {
            row.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.0))
                    .bg(palette.accent),
            )
        })
        .child(
            h_flex()
                .flex_none()
                .w(px(CHECK_WIDTH))
                .h_full()
                .items_center()
                .justify_center()
                .children(check),
        )
        .child(number(line.old_number))
        .child(number(line.new_number))
        .child(
            div()
                .flex_none()
                .w(px(SIGN_WIDTH))
                .text_color(sign_color)
                .child(sign),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(
                    div()
                        .ml(scroll_x)
                        .child(StyledText::new(text).with_highlights(highlights)),
                ),
        )
        .children(actions.map(|actions| {
            div()
                .flex_none()
                .pr_2()
                .font_family(theme.font_family.clone())
                .text_size(theme.font_size)
                .child(actions)
        }))
        .into_any_element()
}

/// The tint, the emphasis of the changed words, the sign and its color of a line of `kind`.
fn kind_style(kind: LineKind, palette: &Palette) -> (Option<Hsla>, Hsla, &'static str, Hsla) {
    match kind {
        LineKind::Added => (
            Some(palette.success.opacity(0.10)),
            palette.success.opacity(0.28),
            "+",
            palette.success,
        ),
        LineKind::Removed => (
            Some(palette.danger.opacity(0.10)),
            palette.danger.opacity(0.28),
            "\u{2212}",
            palette.danger,
        ),
        LineKind::Context => (None, palette.hover, " ", palette.fg_subtle),
    }
}

impl DiffView {
    /// Builds the comparer from a new read, or gives it the new texts, while the setting is on.
    fn update_comparer(&mut self, cx: &mut Context<Self>) {
        let wanted = self
            .app
            .upgrade()
            .is_some_and(|app| app.read(cx).settings.git_diff_side_by_side);
        let Some(Ok(loaded)) = &mut self.loaded else {
            return;
        };
        if !wanted || loaded.diff.binary || self.commit.is_some() {
            return;
        }
        let Some((index, work)) = loaded.sides.take() else {
            return;
        };
        if let Some(comparer) = &self.comparer {
            comparer.update(cx, |comparer, cx| comparer.refresh(index, work, cx));
            return;
        }
        let language = telaio_syntax::Language::detect(Path::new(&self.repo_path));
        let max_bytes = self.app.upgrade().map_or(HIGHLIGHT_MAX_BYTES, |app| {
            app.read(cx).settings.highlight_max_bytes()
        });
        let head = self.app.upgrade().and_then(|app| {
            let app = app.read(cx);
            app.git
                .status()
                .and_then(|(_, status)| status.head_oid.clone())
        });
        let labels = CompareLabels {
            left: SideLabel {
                icon: IconName::Lock,
                title: "HEAD".into(),
                detail: match head {
                    Some(hash) => t!("git.diff.head_detail", hash = hash),
                    None => t!("git.diff.read_only_side"),
                }
                .into_owned()
                .into(),
            },
            right: SideLabel {
                icon: IconName::Pencil,
                title: t!("git.diff.work_side").into_owned().into(),
                detail: t!("git.diff.editable").into_owned().into(),
            },
            right_unsaved: t!("git.diff.unsaved").into_owned().into(),
            right_read_only: t!("git.diff.read_only").into_owned().into(),
            revert: t!("git.diff.revert_block").into_owned().into(),
        };
        let comparer = cx.new(|cx| {
            CompareView::new(
                index,
                work,
                language,
                max_bytes,
                labels,
                super::super::root::new_editor,
                cx,
            )
        });
        if let Some(split) = self.app.upgrade().and_then(|app| app.read(cx).diff_split) {
            comparer.update(cx, |comparer, cx| comparer.set_split(split, cx));
        }
        cx.subscribe(&comparer, |view, comparer, event: &CompareEvent, cx| {
            match event {
                CompareEvent::BlocksChanged => {
                    let count = view.block_count(cx);
                    view.current = view.current.min(count.saturating_sub(1));
                    view.sync_checks(cx);
                }
                // A block chosen for the next commit, or not (#151).
                CompareEvent::CheckToggled { block, checked } => {
                    let keys = comparer.read(cx).keys().clone();
                    let (path, untracked) = (view.repo_path.clone(), view.letter == 'U');
                    let (block, checked) = (*block, *checked);
                    if let Some(app) = view.app.upgrade() {
                        cx.defer(move |cx| {
                            app.update(cx, |app, cx| {
                                app.git
                                    .selection
                                    .set_block(&path, untracked, &keys, block, checked);
                                app.rebuild_git_rows(cx);
                                app.update_diff_checks(cx);
                                cx.notify();
                            });
                        });
                    }
                }
                // Remembered while ted runs, for the next comparer.
                CompareEvent::SplitChanged(split) => {
                    let split = *split;
                    if let Some(app) = view.app.upgrade() {
                        cx.defer(move |cx| app.update(cx, |app, _| app.diff_split = Some(split)));
                    }
                }
                CompareEvent::CurrentChanged(block) => {
                    view.current = *block;
                    view.edge_hint = None;
                }
                // The block was put back as in the index. When the right side had no unsaved
                // changes it is saved at once, so the file, the Git panel and the open tab
                // follow. It does not ask: Ctrl+Z undoes it.
                CompareEvent::Reverted { clean } => {
                    // Deferred: saving needs the window, and the root is being updated now.
                    if *clean && let Some(window) = cx.active_window() {
                        let (right, app) = (comparer.read(cx).right().clone(), view.app.clone());
                        cx.defer(move |cx| {
                            let _ = window.update(cx, |_, window, cx| {
                                let _ = app.update(cx, |app, cx| {
                                    app.save_editor(right, window, cx).detach();
                                });
                            });
                        });
                    }
                }
            }
            cx.notify();
        })
        .detach();
        self.comparer = Some(comparer);
    }

    /// Gives the comparer the checks of its blocks from the selection, and counts them for the
    /// Git panel (#151).
    pub(crate) fn sync_checks(&mut self, cx: &mut Context<Self>) {
        self.sync_inline_checks(cx);
        let (Some(comparer), Some(app)) = (self.comparer.clone(), self.app.upgrade()) else {
            return;
        };
        let keys = comparer.read(cx).keys().clone();
        let (path, untracked) = (self.repo_path.clone(), self.letter == 'U');
        cx.defer(move |cx| {
            let checks = app.update(cx, |app, cx| {
                let before = app.git.selection.partial_counts(&path);
                let checks = app.git.selection.block_checks(&path, untracked, &keys);
                if app.git.selection.partial_counts(&path) != before {
                    app.rebuild_git_rows(cx);
                    cx.notify();
                }
                checks
            });
            comparer.update(cx, |comparer, cx| comparer.set_checks(Some(checks), cx));
        });
    }

    /// The checks of the one column view from the selection (#167).
    fn sync_inline_checks(&mut self, cx: &mut Context<Self>) {
        let (Some(Ok(loaded)), Some(app)) = (&self.loaded, self.app.upgrade()) else {
            return;
        };
        if self.commit.is_some() {
            return;
        }
        let keys = loaded.keys.clone();
        let (path, untracked) = (self.repo_path.clone(), self.letter == 'U');
        let view = cx.entity().downgrade();
        cx.defer(move |cx| {
            let checks = app.update(cx, |app, cx| {
                let before = app.git.selection.partial_counts(&path);
                let checks = app.git.selection.block_checks(&path, untracked, &keys);
                if app.git.selection.partial_counts(&path) != before {
                    app.rebuild_git_rows(cx);
                    cx.notify();
                }
                checks
            });
            let _ = view.update(cx, |view, cx| {
                view.checks = Some(checks);
                cx.notify();
            });
        });
    }

    /// "In the commit: 2 of 3", with a check that takes every block or none (#151, #167).
    fn render_commit_checks(
        &self,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let checks = match self.comparer_shown(cx) {
            Some(comparer) => comparer.read(cx).checks()?.to_vec(),
            None => self.checks.clone()?,
        };
        if checks.is_empty() {
            return None;
        }
        let chosen = checks.iter().filter(|on| **on).count();
        let state = if chosen == checks.len() {
            CheckState::Checked
        } else if chosen == 0 {
            CheckState::Unchecked
        } else {
            CheckState::Mixed
        };
        let (path, all) = (self.repo_path.clone(), chosen == checks.len());
        let app = self.app.clone();
        Some(
            h_flex()
                .flex_none()
                .gap(px(6.0))
                .items_center()
                .text_size(px(12.0))
                .text_color(palette.fg_muted)
                .whitespace_nowrap()
                .child(
                    TriCheckbox::new("diff-commit-all", state).on_click(move |_, _, cx| {
                        let _ = app.update(cx, |app, cx| {
                            app.git
                                .selection
                                .set_whole(std::slice::from_ref(&path), !all);
                            app.rebuild_git_rows(cx);
                            app.update_diff_checks(cx);
                            cx.notify();
                        });
                    }),
                )
                .child(t!("git.diff.in_commit"))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(palette.fg)
                        .child(t!("git.diff.of", chosen = chosen, total = checks.len())),
                )
                .into_any_element(),
        )
    }

    /// The comparer, scrolled to the current block when the navigation moved.
    fn render_comparer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let Some(comparer) = self.comparer.clone() else {
            return div().flex_1().into_any_element();
        };
        if std::mem::take(&mut self.scroll_pending) {
            let current = self.current;
            comparer.update(cx, |comparer, cx| comparer.set_current(current, cx));
        }
        div().flex_1().min_h_0().child(comparer).into_any_element()
    }
}

/// The short form of a commit id, as the log shows it.
pub(crate) fn short_oid(oid: &str) -> &str {
    oid.get(..7).unwrap_or(oid)
}

#[cfg(test)]
mod tests {
    use super::{covered, parse_file_diff};

    #[test]
    fn a_patch_block_covers_the_comparer_blocks_it_meets() {
        let head = "a\nb\nc\nd\ne\n";
        let disk = "a\nB\nc\nd\ne\nf\n";
        let patch = "--- a/x\n+++ b/x\n@@ -1,5 +1,6 @@\n a\n-b\n+B\n c\n d\n e\n+f\n";
        let diff = parse_file_diff(patch);
        let blocks = telaio_diff::state::blocks(head, disk);
        assert_eq!(blocks.len(), 2);
        let members: Vec<Vec<usize>> = diff
            .blocks
            .iter()
            .map(|block| covered(block, &blocks))
            .collect();
        assert_eq!(members, vec![vec![0], vec![1]]);
    }
}
