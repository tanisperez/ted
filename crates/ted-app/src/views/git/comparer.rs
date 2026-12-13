//! The side by side comparer of the diff tab, inspired by IntelliJ's (#144, design `ted 1.1.0`):
//! the index (what the next commit takes) on the left in a read only editor, the file on the
//! right in an editor that can be edited and saved (`Ctrl+S` in the tab), and between them a
//! strip that joins each block of changed lines on one side to its lines on the other, with the
//! block's arrows: `»` puts the right side back as in the index (revert) and `«` takes the block
//! into the index (stage). The two editors scroll together.
//!
//! Both sides are telaio editors, so they lay out only their visible lines. The blocks come from
//! `state::comparer`, computed on the background executor after every edit of the right side, and
//! a result for an older text is dropped (a generation counter).

use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use gpui_kit::prelude::*;
use gpui_kit::*;
use telaio_editor::state::editor::EditorState;
use telaio_editor::state::syntax::Syntax;
use telaio_editor::views::editor::{Decoration, EditorEvent, EditorView};
use telaio_text::Buffer;

use crate::state::comparer::{self, Block, BlockKind};
use crate::theme::{Palette, PaletteExt};

/// Width of the strip between the two sides.
pub(crate) const STRIP_WIDTH: f32 = 64.0;
/// How strong the background of a changed line is, and of its changed words.
const LINE_ALPHA: f32 = 0.14;
const WORD_ALPHA: f32 = 0.38;
/// How far from the top of the editor a block lands when it becomes the current one, as a share
/// of the editor's height.
const LAND_SHARE: f32 = 0.3;

/// The file on disk, as the diff read it, for the right side.
pub(crate) struct WorkFile {
    pub path: PathBuf,
    pub buffer: Buffer,
    pub bom: bool,
    pub lossy: bool,
    pub modified: Option<SystemTime>,
}

/// The two editors and the blocks between them.
pub(crate) struct Comparer {
    pub left: Entity<EditorView>,
    pub right: Entity<EditorView>,
    /// The left side's text, the file in the index.
    base: Arc<str>,
    /// The blocks for the current texts.
    pub blocks: Arc<Vec<Block>>,
    generation: u64,
    task: Option<Task<()>>,
    /// The scroll of each side when it was last seen or set, to tell which one the user moved.
    seen: (f64, f64),
    _subscriptions: Vec<Subscription>,
}

/// Builds an editor for one side, its lines never wrapping (the strip needs one row per line).
fn side_editor(
    mut state: EditorState,
    language: telaio_syntax::Language,
    max_bytes: usize,
    cx: &mut App,
) -> Entity<EditorView> {
    state.syntax = Syntax::new(language, max_bytes);
    state.wrap_override = Some(false);
    state.set_wrap(false);
    cx.new(|cx| {
        let mut editor = super::super::root::new_editor(state, cx);
        // No minimap (the comparer has its own marks) and no folding, which would move the lines
        // of one side away from the other's.
        let mut display = editor.display(cx);
        display.minimap = false;
        display.folding = false;
        display.word_wrap = false;
        editor.set_display(display, cx);
        editor
    })
}

impl Comparer {
    /// Opens the comparer on `base` (the file in the index, empty when it is not there) and `work` (the file
    /// on disk, `None` when it was deleted).
    pub(crate) fn new(
        base: String,
        work: Option<WorkFile>,
        language: telaio_syntax::Language,
        max_bytes: usize,
        cx: &mut Context<super::diff_view::DiffView>,
    ) -> Self {
        let mut left_state = EditorState::new(Buffer::from_text(&base));
        left_state.read_only = true;
        let left = side_editor(left_state, language, max_bytes, cx);
        let right_state = match work {
            Some(work) => {
                let mut state = EditorState::new(work.buffer);
                state.bom = work.bom;
                state.read_only = work.lossy;
                state.path = Some(work.path);
                state.disk_modified = work.modified;
                state
            }
            None => {
                let mut state = EditorState::new(Buffer::default());
                state.read_only = true;
                state
            }
        };
        let right = side_editor(right_state, language, max_bytes, cx);
        let subscriptions = vec![
            cx.subscribe(&right, |view, _, event: &EditorEvent, cx| {
                if matches!(event, EditorEvent::Changed) {
                    view.comparer_text_changed(cx);
                }
            }),
            cx.observe(&left, |view, _, cx| view.comparer_scrolled(false, cx)),
            cx.observe(&right, |view, _, cx| view.comparer_scrolled(true, cx)),
        ];
        let mut comparer = Comparer {
            left,
            right,
            base: base.into(),
            blocks: Arc::default(),
            generation: 0,
            task: None,
            seen: (0.0, 0.0),
            _subscriptions: subscriptions,
        };
        comparer.recompute(cx);
        comparer
    }

    /// Takes a new read of the files: the last commit's text, and the file on disk when the
    /// right side has no unsaved changes and it differs. Recomputes the blocks always: the right
    /// side may also have been reloaded by the root, which sends no change event.
    pub(crate) fn refresh(
        &mut self,
        base: String,
        work: Option<WorkFile>,
        cx: &mut Context<super::diff_view::DiffView>,
    ) {
        if *self.base != *base {
            self.left
                .update(cx, |editor, cx| editor.set_text(&base, cx));
            self.base = base.into();
        }
        if let Some(work) = work {
            self.right.update(cx, |editor, cx| {
                if editor.state.has_unsaved() || editor.state.disk_modified == work.modified {
                    return;
                }
                editor.state.reload(work.buffer, work.modified);
                cx.notify();
            });
        }
        self.recompute(cx);
    }

    /// Computes the blocks and the changed words of the current texts in the background, then
    /// paints them on both editors.
    pub(crate) fn recompute(&mut self, cx: &mut Context<super::diff_view::DiffView>) {
        self.generation += 1;
        let generation = self.generation;
        let base = self.base.clone();
        let right = self.right.read(cx).text();
        self.task = Some(cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let blocks = comparer::blocks(&base, &right);
                    let words = comparer::changed_words(&base, &right, &blocks);
                    (blocks, words)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                let Some(comparer) = view.comparer.as_mut() else {
                    return;
                };
                if comparer.generation != generation {
                    return;
                }
                let (blocks, (left_words, right_words)) = result;
                let palette = cx.palette();
                comparer.paint(&blocks, left_words, right_words, &palette, cx);
                comparer.blocks = Arc::new(blocks);
                view.comparer_blocks_changed(cx);
                cx.notify();
            });
        }));
    }

    /// Sets the line backgrounds and the changed words of both editors.
    fn paint(
        &self,
        blocks: &[Block],
        left_words: Vec<Range<usize>>,
        right_words: Vec<Range<usize>>,
        palette: &Palette,
        cx: &mut App,
    ) {
        let backgrounds = |right: bool| -> Vec<(Range<usize>, Hsla)> {
            blocks
                .iter()
                .map(|block| {
                    let lines = if right { &block.right } else { &block.left };
                    (
                        lines.clone(),
                        kind_color(block.kind(), palette).opacity(LINE_ALPHA),
                    )
                })
                .filter(|(lines, _)| !lines.is_empty())
                .collect()
        };
        let words = |ranges: Vec<Range<usize>>| -> Vec<Decoration> {
            ranges
                .into_iter()
                .map(|range| Decoration {
                    range,
                    color: None,
                    background: Some(palette.info.opacity(WORD_ALPHA)),
                    wavy_underline: None,
                })
                .collect()
        };
        let (left_lines, right_lines) = (backgrounds(false), backgrounds(true));
        self.left.update(cx, |editor, cx| {
            editor.set_line_backgrounds(left_lines, cx);
            editor.set_decorations(words(left_words), cx);
        });
        self.right.update(cx, |editor, cx| {
            editor.set_line_backgrounds(right_lines, cx);
            editor.set_decorations(words(right_words), cx);
        });
    }

    /// After one side scrolled (`from_right` says which), moves the other to the level line. Does
    /// nothing when neither moved since the last time: the editors also notify for the cursor.
    /// Returns whether anything moved, for the strip to be painted again.
    pub(crate) fn sync_scroll(&mut self, from_right: bool, cx: &mut App) -> bool {
        let left_y = self.left.read(cx).state.scroll_y;
        let right_y = self.right.read(cx).state.scroll_y;
        let moved_left = left_y != self.seen.0;
        let moved_right = right_y != self.seen.1;
        if !moved_left && !moved_right {
            return false;
        }
        let (source, target) = match from_right {
            true => (&self.right, &self.left),
            false => (&self.left, &self.right),
        };
        let source_moved = if from_right { moved_right } else { moved_left };
        if source_moved {
            let line_height = f64::from(source.read(cx).state.viewport.line_height).max(1.0);
            let source_y = source.read(cx).state.scroll_y;
            let level = comparer::map_line(&self.blocks, source_y / line_height, from_right);
            target.update(cx, |editor, cx| {
                let max = editor.state.max_scroll_y();
                let y = (level * line_height).clamp(0.0, max.max(0.0));
                if (editor.state.scroll_y - y).abs() > 0.5 {
                    editor.state.scroll_y = y;
                    cx.notify();
                }
            });
        }
        self.seen = (
            self.left.read(cx).state.scroll_y,
            self.right.read(cx).state.scroll_y,
        );
        true
    }

    /// Scrolls the right side so `block` sits near the top, and the left with it.
    pub(crate) fn show_block(&mut self, block: usize, cx: &mut App) {
        let Some(lines) = self.blocks.get(block).map(|block| block.right.clone()) else {
            return;
        };
        self.right.update(cx, |editor, cx| {
            let state = &mut editor.state;
            let line_height = f64::from(state.viewport.line_height).max(1.0);
            let above = f64::from(state.viewport.height * LAND_SHARE);
            let max = state.max_scroll_y().max(0.0);
            state.scroll_y = (lines.start as f64 * line_height - above).clamp(0.0, max);
            cx.notify();
        });
        self.sync_scroll(true, cx);
    }

    /// Puts `block` back in the right side as in the last commit, as one edit the user can undo.
    /// Only the block's lines are replaced, so the view stays where it is. Returns whether the right side had no unsaved changes before, for the caller to
    /// save it.
    pub(crate) fn revert_block(&mut self, block: usize, cx: &mut App) -> Option<bool> {
        let block = self.blocks.get(block)?.clone();
        let (clean, text) = {
            let editor = self.right.read(cx);
            if editor.state.read_only {
                return None;
            }
            (!editor.state.has_unsaved(), editor.text())
        };
        let (range, lines) = comparer::revert_edit(&self.base, &text, &block);
        self.right.update(cx, |editor, cx| {
            editor
                .state
                .replace(range, &lines, telaio_text::EditKind::Other);
            cx.notify();
        });
        Some(clean)
    }

    /// The patch that takes `block` of the right side into the index, for `git apply --cached`.
    /// The right side need not be saved: the index takes the lines as they are typed.
    pub(crate) fn stage_patch(&self, block: usize, path: &str, cx: &App) -> Option<String> {
        let block = self.blocks.get(block)?;
        let right = self.right.read(cx).text();
        let staged = comparer::staged_text(&self.base, &right, block);
        Some(comparer::index_patch(path, &self.base, &staged))
    }

    /// The y of the top and the bottom of `lines` in an editor, relative to its top.
    fn span(editor: &EditorView, lines: &Range<usize>) -> (f32, f32) {
        let state = &editor.state;
        let line_height = state.viewport.line_height;
        let top = state.line_top(lines.start);
        (top, top + line_height * lines.len() as f32)
    }

    /// Each block's top and bottom on the left and on the right, relative to the editors' top,
    /// for the strip.
    pub(crate) fn geometry(&self, cx: &App) -> Vec<BlockShape> {
        let (left, right) = (self.left.read(cx), self.right.read(cx));
        self.blocks
            .iter()
            .map(|block| {
                let (left_top, left_bottom) = Self::span(left, &block.left);
                let (right_top, right_bottom) = Self::span(right, &block.right);
                BlockShape {
                    kind: block.kind(),
                    left: (left_top, left_bottom),
                    right: (right_top, right_bottom),
                }
            })
            .collect()
    }
}

/// Where a block is drawn in the strip.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BlockShape {
    pub kind: BlockKind,
    pub left: (f32, f32),
    pub right: (f32, f32),
}

impl BlockShape {
    /// The y where the block's buttons are centered: the middle of its two sides.
    pub(crate) fn middle(&self) -> f32 {
        (self.left.0 + self.left.1 + self.right.0 + self.right.1) / 4.0
    }
}

/// The color of a block: blue when modified, green when added, red when removed.
pub(crate) fn kind_color(kind: BlockKind, palette: &Palette) -> Hsla {
    match kind {
        BlockKind::Modified => palette.info,
        BlockKind::Added => palette.success,
        BlockKind::Removed => palette.danger,
    }
}

/// The strip's shapes: per block, a band from its lines on the left to its lines on the right
/// with curved edges, and a 2 px line on a side with no lines. The current block is stronger.
pub(crate) fn paint_strip(
    bounds: Bounds<Pixels>,
    shapes: &[BlockShape],
    current: usize,
    palette: &Palette,
    window: &mut Window,
) {
    let (x0, x1) = (bounds.left(), bounds.right());
    let mid = (x0 + x1) / 2.0;
    let y = |offset: f32| bounds.top() + px(offset);
    for (index, shape) in shapes.iter().enumerate() {
        let color = kind_color(shape.kind, palette);
        let strong = index == current;
        // A side with no lines: a thin band, so the shape still shows where they would go.
        let widen = |(top, bottom): (f32, f32)| match bottom - top < 2.0 {
            true => (top - 1.0, top + 1.0),
            false => (top, bottom),
        };
        let (lt, lb) = widen(shape.left);
        let (rt, rb) = widen(shape.right);
        if lb.max(rb) < 0.0 || lt.min(rt) > f32::from(bounds.size.height) {
            continue;
        }
        let mut band = PathBuilder::fill();
        band.move_to(point(x0, y(lt)));
        band.cubic_bezier_to(point(x1, y(rt)), point(mid, y(lt)), point(mid, y(rt)));
        band.line_to(point(x1, y(rb)));
        band.cubic_bezier_to(point(x0, y(lb)), point(mid, y(rb)), point(mid, y(lb)));
        band.close();
        if let Ok(path) = band.build() {
            window.paint_path(path, color.opacity(if strong { 0.34 } else { 0.2 }));
        }
        let width = if strong { 1.5 } else { 1.0 };
        for (from, to) in [(lt, rt), (lb, rb)] {
            let mut edge = PathBuilder::stroke(px(width));
            edge.move_to(point(x0, y(from)));
            edge.cubic_bezier_to(point(x1, y(to)), point(mid, y(from)), point(mid, y(to)));
            if let Ok(path) = edge.build() {
                window.paint_path(path, color);
            }
        }
    }
}
