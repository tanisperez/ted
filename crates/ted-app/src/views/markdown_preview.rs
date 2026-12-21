//! The Markdown preview: the document of an editor rendered as the design shows it, a 720 px
//! column with the typography of `docs/design-system.md`. It lives next to the editor (the split
//! view), in its place (the preview view) or in a tab of its own.
//!
//! The text is parsed by `telaio_syntax::parse_markdown` on the background executor, a moment after
//! the last edit, and a result for an older text is dropped (a generation counter). The blocks
//! are a gpui `list`, so only those on screen are laid out, whatever the size of the file. In the
//! split view the preview follows the editor: the block that holds the editor's top line is
//! scrolled to the top.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_syntax::{
    Block, BlockKind, Inline, InlineStyle, MarkdownDocument, parse_markdown, word_count,
};

use crate::state::markdown_view::MarkdownView;
use crate::state::mermaid::{DiagramColors, diagram_key, render_diagram};
use crate::theme::{Palette, PaletteExt};
use telaio_editor::SyntaxColors;

use telaio_editor::views::editor::EditorView;

/// How long the preview waits after an edit before parsing again.
const REPARSE_DELAY: Duration = Duration::from_millis(150);
/// Width of the text column.
const COLUMN_WIDTH: f32 = 720.0;
/// Space around the column: above the first block, at the sides, under the last.
const PADDING_TOP: f32 = 36.0;
const PADDING_X: f32 = 40.0;
const PADDING_BOTTOM: f32 = 80.0;
/// Text size of paragraphs, lists and quotes.
const BODY_SIZE: f32 = 14.0;
/// Text size of code, inline and in blocks.
const CODE_SIZE: f32 = 12.5;
/// Indentation of a list, where its markers sit.
const LIST_INDENT: f32 = 22.0;
/// The narrowest a table column gets before the table scrolls sideways (#125).
const TABLE_COLUMN_MIN_WIDTH: f32 = 120.0;

/// A drawn diagram with its size, or why it could not be drawn.
type Diagram = Result<(Arc<Image>, gpui_kit::Size<f32>), SharedString>;
type Diagrams = HashMap<u64, Diagram>;

/// The CSS colors of `palette` for the diagrams.
fn diagram_colors(palette: &Palette) -> DiagramColors {
    let css = |color: Hsla| {
        let rgba = Rgba::from(color);
        let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!(
            "#{:02x}{:02x}{:02x}",
            byte(rgba.r),
            byte(rgba.g),
            byte(rgba.b)
        )
    };
    DiagramColors {
        dark: palette.dark,
        fg: css(palette.fg),
        fg_muted: css(palette.fg_muted),
        bg: css(palette.bg),
        surface: css(palette.surface),
        raised: css(palette.raised),
        border: css(palette.border),
        border_strong: css(palette.border_strong),
        accent: css(palette.accent),
    }
}

/// The preview of one editor's document.
pub(crate) struct MarkdownPreview {
    editor: Entity<EditorView>,
    /// What the document shows. A preview tab is always `Preview`.
    view: MarkdownView,
    document: Arc<MarkdownDocument>,
    /// The Mermaid diagrams of the document, drawn with the parse, by [`diagram_key`] (#113).
    diagrams: Arc<Diagrams>,
    list: ListState,
    /// The buffer version parsed, or waiting to be parsed.
    parsed: Option<u64>,
    generation: u64,
    _parsing: Option<Task<()>>,
    /// A parse runs on the background executor: a newer text waits for it to finish, so a
    /// big file is never parsed twice at once.
    running: bool,
    sync_scroll: bool,
    /// The editor's top line the preview last followed.
    followed: Option<usize>,
    /// Takes the keys while the editor is hidden, so the window's shortcuts still work.
    focus_handle: FocusHandle,
    /// The code block whose Copy button was just pressed, while it says "Copied".
    copied: Copied,
    _observe: Subscription,
}

/// The id of the code block just copied, shared with its button, and the preview to draw again
/// when it changes.
#[derive(Clone)]
struct Copied {
    block: Rc<RefCell<Option<SharedString>>>,
    view: EntityId,
}

/// How long a Copy button says "Copied".
const COPIED_FOR: Duration = Duration::from_millis(1500);

impl MarkdownPreview {
    pub(crate) fn new(
        editor: Entity<EditorView>,
        view: MarkdownView,
        sync_scroll: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let observe = cx.observe(&editor, |preview, editor, cx| {
            preview.editor_changed(&editor, cx);
        });
        let mut preview = Self {
            editor: editor.clone(),
            view,
            document: Arc::default(),
            diagrams: Arc::default(),
            list: ListState::new(0, ListAlignment::Top, px(400.0)),
            parsed: None,
            generation: 0,
            _parsing: None,
            running: false,
            sync_scroll,
            followed: None,
            focus_handle: cx.focus_handle(),
            copied: Copied {
                block: Rc::default(),
                view: cx.entity_id(),
            },
            _observe: observe,
        };
        preview.editor_changed(&editor, cx);
        preview
    }

    pub(crate) fn editor(&self) -> &Entity<EditorView> {
        &self.editor
    }

    pub(crate) fn view(&self) -> MarkdownView {
        self.view
    }

    /// The words of the document, for the status bar.
    pub(crate) fn words(&self) -> usize {
        self.document.words
    }

    pub(crate) fn set_view(&mut self, view: MarkdownView, cx: &mut Context<Self>) {
        if self.view != view {
            let was_shown = self.view.shows_preview();
            self.view = view;
            // The blocks are only built while the preview shows: build them now, at once.
            if view.shows_preview() && !was_shown && !self.running {
                self.parsed = None;
                self.parse(cx);
            }
            self.followed = None;
            self.follow_editor(cx);
            cx.notify();
        }
    }

    pub(crate) fn set_sync_scroll(&mut self, sync_scroll: bool, cx: &mut Context<Self>) {
        self.sync_scroll = sync_scroll;
        self.followed = None;
        self.follow_editor(cx);
    }

    /// The editor notified: its text may have changed (parse again) or it scrolled (follow it).
    fn editor_changed(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let version = editor.read(cx).state.buffer.version();
        if self.parsed != Some(version) && !self.running {
            self.parse(cx);
        }
        self.follow_editor(cx);
    }

    /// Parses the editor's text in the background, at once the first time and after a short
    /// delay afterwards, so typing fast parses once.
    fn parse(&mut self, cx: &mut Context<Self>) {
        let first = self.parsed.is_none();
        self.parsed = Some(self.editor.read(cx).state.buffer.version());
        self.generation += 1;
        let generation = self.generation;
        self._parsing = Some(cx.spawn(async move |this, cx| {
            if !first {
                cx.background_executor().timer(REPARSE_DELAY).await;
            }
            // The text as it is after the delay, the latest edits included.
            let Ok((buffer, blocks, colors, known)) = this.update(cx, |preview, cx| {
                preview.running = true;
                let buffer = preview.editor.read(cx).state.buffer.clone();
                preview.parsed = Some(buffer.version());
                let colors = diagram_colors(&cx.palette());
                (
                    buffer,
                    preview.view.shows_preview(),
                    colors,
                    preview.diagrams.clone(),
                )
            }) else {
                return;
            };
            let (document, diagrams) = cx
                .background_spawn(async move {
                    let started = std::time::Instant::now();
                    let text = buffer.to_text();
                    // With the preview hidden only the words are needed, for the status bar.
                    let document = match blocks {
                        true => parse_markdown(&text),
                        false => MarkdownDocument {
                            blocks: Vec::new(),
                            words: word_count(&text),
                        },
                    };
                    log::debug!(
                        "parsed the Markdown preview ({} blocks) in {:?}",
                        document.blocks.len(),
                        started.elapsed()
                    );
                    let diagrams = draw_diagrams(&document.blocks, &colors, &known);
                    (document, diagrams)
                })
                .await;
            let _ = this.update(cx, |preview, cx| {
                preview.running = false;
                if preview.generation != generation {
                    return;
                }
                // Edited while it ran, or the preview showed meanwhile and this parse counted
                // only the words: parse again, once this task is done.
                let edited =
                    preview.editor.read(cx).state.buffer.version() != preview.parsed.unwrap_or(0);
                let blocks_missing = preview.view.shows_preview() && !blocks;
                if edited || blocks_missing {
                    if blocks_missing {
                        preview.parsed = None;
                    }
                    let weak = cx.entity().downgrade();
                    cx.defer(move |cx| {
                        let _ = weak.update(cx, |preview, cx| preview.parse(cx));
                    });
                }
                let old = preview.document.blocks.len();
                let new = document.blocks.len();
                preview.document = Arc::new(document);
                preview.diagrams = diagrams;
                // Keeps the scroll position on the same block while typing.
                preview.list.splice(0..old, new);
                preview.followed = None;
                preview.follow_editor(cx);
                cx.notify();
            });
        }));
    }

    /// In the split view, scrolls the block that holds the editor's top line to the top.
    fn follow_editor(&mut self, cx: &mut Context<Self>) {
        if !self.sync_scroll || self.view != MarkdownView::Split {
            return;
        }
        let top = self.editor.read(cx).state.line_at_y(0.0);
        if self.followed == Some(top) {
            return;
        }
        self.followed = Some(top);
        let Some((item, into)) = self.document.block_at_line(top) else {
            return;
        };
        let height = self
            .list
            .bounds_for_item(item)
            .map(|bounds| bounds.size.height)
            .unwrap_or_default();
        self.list.scroll_to(ListOffset {
            item_ix: item,
            offset_in_item: height * into,
        });
        cx.notify();
    }

    fn render_item(&self, item: usize, window: &mut Window, cx: &mut App) -> AnyElement {
        let Some(block) = self.document.blocks.get(item) else {
            return div().into_any_element();
        };
        let style = PreviewStyle::new(window, cx, self.diagrams.clone(), self.copied.clone());
        let last = item + 1 == self.document.blocks.len();
        let mut ids = 0;
        div()
            .w_full()
            .flex()
            .justify_center()
            .px(px(PADDING_X))
            .when(item == 0, |this| this.pt(px(PADDING_TOP)))
            .when(last, |this| this.pb(px(PADDING_BOTTOM)))
            .child(
                div()
                    .w_full()
                    .max_w(px(COLUMN_WIDTH))
                    .child(render_block(block, item, &mut ids, &style)),
            )
            .into_any_element()
    }
}

impl Focusable for MarkdownPreview {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for MarkdownPreview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let rows = list(
            self.list.clone(),
            cx.processor(|this, item, window, cx| this.render_item(item, window, cx)),
        )
        .size_full();
        let track = palette.bg.opacity(0.0);
        div()
            .track_focus(&self.focus_handle)
            .relative()
            .size_full()
            .bg(palette.sheet)
            .text_color(palette.fg)
            .child(rows)
            .child(
                div().absolute().inset_0().child(
                    Scrollbar::vertical(&self.list)
                        .id("markdown-preview-scrollbar")
                        .mode(ScrollbarMode::Always)
                        .styles(move |styles| {
                            styles
                                .track(|style| style.bg(track).border_color(track))
                                .track_hover(|style| style.bg(track).border_color(track))
                                .track_active(|style| style.bg(track).border_color(track))
                        }),
                ),
            )
    }
}

/// What every block needs to paint itself: the palette, the fonts and the code colors.
struct PreviewStyle {
    palette: Palette,
    /// The drawn Mermaid diagrams, and the colors their keys were made with.
    diagrams: Arc<Diagrams>,
    diagram_colors: DiagramColors,
    ui_font: Font,
    mono_font: Font,
    syntax: SyntaxColors,
    copied: Copied,
}

impl PreviewStyle {
    fn new(window: &Window, cx: &App, diagrams: Arc<Diagrams>, copied: Copied) -> Self {
        let palette = (*cx.palette()).clone();
        let diagram_colors = diagram_colors(&palette);
        let ui_font = window.text_style().font();
        let mono_font = font(cx.theme().mono_font_family.clone());
        let syntax = SyntaxColors::new(&cx.theme().highlight_theme, &palette);
        Self {
            palette,
            diagrams,
            diagram_colors,
            ui_font,
            mono_font,
            syntax,
            copied,
        }
    }
}

/// The diagrams of the Mermaid blocks of `blocks`, drawn now unless `known` has them already.
/// Only the ones still in the document are kept. Blocking: runs with the parse.
fn draw_diagrams(blocks: &[Block], colors: &DiagramColors, known: &Diagrams) -> Arc<Diagrams> {
    let mut diagrams = Diagrams::new();
    let mut sources = Vec::new();
    collect_mermaid(blocks, &mut sources);
    for source in sources {
        let key = diagram_key(source, colors);
        if diagrams.contains_key(&key) {
            continue;
        }
        let diagram = match known.get(&key) {
            Some(diagram) => diagram.clone(),
            None => {
                let started = std::time::Instant::now();
                let drawn = render_diagram(source, colors)
                    .map(|drawn| {
                        let image = Image::from_bytes(ImageFormat::Svg, drawn.svg.into_bytes());
                        (Arc::new(image), size(drawn.width, drawn.height))
                    })
                    .map_err(SharedString::from);
                log::debug!("drew a Mermaid diagram in {:?}", started.elapsed());
                drawn
            }
        };
        diagrams.insert(key, diagram);
    }
    Arc::new(diagrams)
}

/// The sources of the Mermaid blocks, inside lists and quotes too.
fn collect_mermaid<'a>(blocks: &'a [Block], out: &mut Vec<&'a str>) {
    for block in blocks {
        match &block.kind {
            BlockKind::Code { fence, text, .. } if fence == "mermaid" => out.push(text),
            BlockKind::Quote(inner) => collect_mermaid(inner, out),
            BlockKind::List(list) => {
                for item in &list.items {
                    collect_mermaid(&item.blocks, out);
                }
            }
            _ => {}
        }
    }
}

/// The Copy button of a code block, floating at its top right while the pointer is over the
/// block: copies `text` as it is and says "Copied" for a moment.
fn copy_button(
    block: ElementId,
    group: SharedString,
    text: String,
    style: &PreviewStyle,
) -> impl IntoElement {
    let palette = &style.palette;
    let key = SharedString::from(block.to_string());
    let done = style.copied.block.borrow().as_ref() == Some(&key);
    let copied = style.copied.clone();
    let (icon, label, color) = match done {
        true => (IconName::Check, t!("markdown.copied"), palette.success),
        false => (IconName::Copy, t!("markdown.copy"), palette.fg_muted),
    };
    let (fg, raised, strong) = (palette.fg, palette.raised, palette.border_strong);
    div()
        .id(SharedString::from(format!("{key}-copy")))
        .absolute()
        .top(px(8.0))
        .right(px(8.0))
        .h(px(24.0))
        .flex()
        .items_center()
        .gap(px(5.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .bg(palette.overlay)
        .border_1()
        .border_color(palette.border)
        .shadow(vec![
            BoxShadow::new(px(0.0), px(2.0), gpui_kit::black().opacity(0.18)).blur_radius(px(8.0)),
        ])
        .font(style.ui_font.clone())
        .text_size(px(12.0))
        .text_color(color)
        .cursor_pointer()
        // Shown with the pointer over the block, and always while it says "Copied".
        .when(!done, |this| {
            this.opacity(0.0)
                .group_hover(group, |style| style.opacity(1.0))
                .hover(move |style| style.text_color(fg).bg(raised).border_color(strong))
        })
        .child(Icon::new(icon).size(px(13.0)))
        .child(SharedString::from(label))
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            *copied.block.borrow_mut() = Some(key.clone());
            cx.notify(copied.view);
            let (copied, key) = (copied.clone(), key.clone());
            cx.spawn(async move |cx| {
                cx.background_executor().timer(COPIED_FOR).await;
                let mut block = copied.block.borrow_mut();
                // A later press on another block owns it now.
                if block.as_ref() == Some(&key) {
                    *block = None;
                    drop(block);
                    cx.update(|cx| cx.notify(copied.view));
                }
            })
            .detach();
        })
}

/// A unique id for an element of block `item`.
fn next_id(item: usize, ids: &mut usize) -> ElementId {
    *ids += 1;
    ElementId::from(SharedString::from(format!("md-{item}-{ids}")))
}

fn render_block(block: &Block, item: usize, ids: &mut usize, style: &PreviewStyle) -> AnyElement {
    let palette = &style.palette;
    match &block.kind {
        BlockKind::Heading { level, text } => {
            let (size, top, bottom) = match level {
                1 => (26.0, 0.0, 14.0),
                2 => (19.0, 28.0, 10.0),
                _ => (15.0, 22.0, 8.0),
            };
            div()
                .mt(px(top))
                .mb(px(bottom))
                .text_size(px(size))
                .line_height(relative(1.3))
                .when(*level == 1, |this| {
                    this.pb(px(10.0)).border_b_1().border_color(palette.border)
                })
                .child(render_inline(
                    text,
                    FontWeight::SEMIBOLD,
                    palette.fg,
                    item,
                    ids,
                    style,
                ))
                .into_any_element()
        }
        BlockKind::Paragraph(text) => div()
            .mb(px(14.0))
            .text_size(px(BODY_SIZE))
            .line_height(relative(1.65))
            .child(render_inline(
                text,
                FontWeight::NORMAL,
                palette.fg,
                item,
                ids,
                style,
            ))
            .into_any_element(),
        BlockKind::List(list) => {
            let items = list.items.iter().enumerate().map(|(index, list_item)| {
                let marker: AnyElement = match list_item.checked {
                    Some(done) => Icon::new(if done {
                        IconName::SquareCheck
                    } else {
                        IconName::Square
                    })
                    .with_size(px(14.0))
                    .text_color(if done {
                        palette.accent_text
                    } else {
                        palette.fg_muted
                    })
                    .into_any_element(),
                    None if list.ordered => div()
                        .text_color(palette.fg_muted)
                        .child(format!("{}.", list.start as usize + index))
                        .into_any_element(),
                    None => div()
                        .text_color(palette.fg_muted)
                        .child("•")
                        .into_any_element(),
                };
                let blocks = list_item
                    .blocks
                    .iter()
                    .map(|inner| render_list_block(inner, palette.fg, item, ids, style))
                    .collect::<Vec<_>>();
                h_flex()
                    .items_start()
                    .my(px(2.0))
                    .child(
                        div()
                            .flex_none()
                            .w(px(LIST_INDENT))
                            .h(px(BODY_SIZE * 1.65))
                            .flex()
                            .items_center()
                            .child(marker),
                    )
                    .child(v_flex().flex_1().min_w_0().children(blocks))
            });
            v_flex()
                .mb(px(14.0))
                .text_size(px(BODY_SIZE))
                .line_height(relative(1.65))
                .children(items)
                .into_any_element()
        }
        BlockKind::Quote(blocks) => div()
            .mb(px(14.0))
            .py(px(2.0))
            .pl(px(14.0))
            .border_l(px(3.0))
            .border_color(palette.border_strong)
            .text_color(palette.fg_muted)
            .children(
                blocks
                    .iter()
                    .map(|inner| render_list_block(inner, palette.fg_muted, item, ids, style)),
            )
            .into_any_element(),
        BlockKind::Code { text, fence, .. }
            if fence == "mermaid"
                && let Some(Ok((image, drawn))) = style
                    .diagrams
                    .get(&diagram_key(text, &style.diagram_colors)) =>
        {
            // At its size, or narrower to fit the preview, keeping its shape.
            div()
                .mb(px(16.0))
                .w_full()
                .flex()
                .justify_center()
                .child(
                    img(image.clone())
                        .w_full()
                        .max_w(px(drawn.width))
                        .aspect_ratio(drawn.width / drawn.height),
                )
                .into_any_element()
        }
        BlockKind::Code { text, fence, .. }
            if fence == "mermaid"
                && let Some(Err(error)) = style
                    .diagrams
                    .get(&diagram_key(text, &style.diagram_colors)) =>
        {
            // The source as code, and why it is not drawn.
            let code = Block {
                kind: BlockKind::Code {
                    language: None,
                    fence: String::new(),
                    text: text.clone(),
                    spans: Vec::new(),
                },
                ..block.clone()
            };
            v_flex()
                .child(render_block(&code, item, ids, style))
                .child(
                    div()
                        .mt(px(-10.0))
                        .mb(px(16.0))
                        .text_size(px(12.0))
                        .text_color(palette.warning)
                        .child(SharedString::from(t!(
                            "markdown.mermaid_error",
                            error = error.as_ref()
                        ))),
                )
                .into_any_element()
        }
        BlockKind::Code { text, spans, .. } => {
            let runs = code_runs(text, spans, style);
            let shown: SharedString = if text.is_empty() {
                " ".into()
            } else {
                text.clone().into()
            };
            let runs = if text.is_empty() {
                vec![run(1, style.mono_font.clone(), palette.fg)]
            } else {
                runs
            };
            let id = next_id(item, ids);
            let group = SharedString::from(format!("{id}-group"));
            div()
                .relative()
                .mb(px(16.0))
                .group(group.clone())
                .child(
                    div()
                        .id(id.clone())
                        .py(px(12.0))
                        .px(px(14.0))
                        .bg(palette.raised)
                        .border_1()
                        .border_color(palette.border)
                        .rounded(px(8.0))
                        .overflow_x_scroll()
                        .text_size(px(CODE_SIZE))
                        .line_height(relative(1.6))
                        .whitespace_nowrap()
                        .child(StyledText::new(shown).with_runs(runs)),
                )
                .child(copy_button(id, group, text.clone(), style))
                .into_any_element()
        }
        BlockKind::Table(table) => {
            let id = next_id(item, ids);
            let columns = table.head.len().max(1);
            // Every cell of a row as tall as the tallest, its text at the top; the row draws the
            // line under it, so the lines stay straight when the cells wrap (#125).
            let mut header = h_flex()
                .items_stretch()
                .bg(palette.surface)
                .border_b_1()
                .border_color(palette.border);
            for column in 0..columns {
                let text = table.head.get(column).cloned().unwrap_or_default();
                header = header.child(table_cell(
                    &text,
                    (12.5, FontWeight::MEDIUM, palette.fg_muted),
                    item,
                    ids,
                    style,
                ));
            }
            let mut rows = Vec::with_capacity(table.rows.len());
            for (index, row) in table.rows.iter().enumerate() {
                let last = index + 1 == table.rows.len();
                let mut line = h_flex()
                    .items_stretch()
                    .when(!last, |this| this.border_b_1().border_color(palette.border));
                for column in 0..columns {
                    let text = row.get(column).cloned().unwrap_or_default();
                    line = line.child(table_cell(
                        &text,
                        (13.0, FontWeight::NORMAL, palette.fg),
                        item,
                        ids,
                        style,
                    ));
                }
                rows.push(line);
            }
            // Never narrower than a readable column each: past the preview's width the table
            // scrolls sideways inside its frame instead of breaking the words.
            div()
                .id(id)
                .mb(px(16.0))
                .border_1()
                .border_color(palette.border)
                .rounded(px(8.0))
                .overflow_x_scroll()
                .child(
                    v_flex()
                        .w_full()
                        .min_w(px(columns as f32 * TABLE_COLUMN_MIN_WIDTH))
                        .child(header)
                        .children(rows),
                )
                .into_any_element()
        }
        BlockKind::Rule => div()
            .my(px(24.0))
            .h(px(1.0))
            .bg(palette.border)
            .into_any_element(),
    }
}

/// One cell of a table, its text at the top. `look` is the text size, weight and color.
fn table_cell(
    text: &Inline,
    look: (f32, FontWeight, Hsla),
    item: usize,
    ids: &mut usize,
    style: &PreviewStyle,
) -> Div {
    let (size, weight, color) = look;
    div()
        .flex_1()
        .min_w_0()
        .py(px(7.0))
        .px(px(12.0))
        .text_size(px(size))
        .child(render_inline(text, weight, color, item, ids, style))
}

/// A block inside a list item or a quote: a paragraph there has no space under it, so the
/// items of a tight list stay together.
fn render_list_block(
    block: &Block,
    color: Hsla,
    item: usize,
    ids: &mut usize,
    style: &PreviewStyle,
) -> AnyElement {
    match &block.kind {
        BlockKind::Paragraph(text) => div()
            .child(render_inline(
                text,
                FontWeight::NORMAL,
                color,
                item,
                ids,
                style,
            ))
            .into_any_element(),
        _ => render_block(block, item, ids, style),
    }
}

/// Text with its styles: bold, italic, code, struck through, links (clickable, with their target
/// in a tooltip) and the text of images.
fn render_inline(
    inline: &Inline,
    weight: FontWeight,
    color: Hsla,
    item: usize,
    ids: &mut usize,
    style: &PreviewStyle,
) -> AnyElement {
    let mut base = style.ui_font.clone();
    base.weight = weight;
    let mut runs = Vec::new();
    let mut links: Vec<(Range<usize>, String)> = Vec::new();
    let mut at = 0;
    for span in &inline.spans {
        if span.range.start > at {
            runs.push(run(span.range.start - at, base.clone(), color));
        }
        runs.push(styled_run(
            span.range.len(),
            &span.style,
            &base,
            color,
            style,
        ));
        if let Some(url) = &span.style.link {
            links.push((span.range.clone(), url.clone()));
        }
        at = span.range.end;
    }
    if inline.text.len() > at {
        runs.push(run(inline.text.len() - at, base, color));
    }
    if inline.text.is_empty() {
        return div().into_any_element();
    }
    let text = StyledText::new(SharedString::from(inline.text.clone())).with_runs(runs);
    if links.is_empty() {
        return text.into_any_element();
    }
    let hints = links.clone();
    let (ranges, urls): (Vec<_>, Vec<_>) = links.into_iter().unzip();
    InteractiveText::new(next_id(item, ids), text)
        .on_click(ranges, move |index, _, cx| {
            // Only web and mail links: a relative link has no file to open here.
            if let Some(url) = urls.get(index)
                && (url.starts_with("http://")
                    || url.starts_with("https://")
                    || url.starts_with("mailto:"))
            {
                cx.open_url(url);
            }
        })
        .tooltip(move |index, window, cx| {
            let (_, url) = hints.iter().find(|(range, _)| range.contains(&index))?;
            Some(Tooltip::new(SharedString::from(url.clone())).build(window, cx))
        })
        .into_any_element()
}

fn styled_run(
    len: usize,
    inline: &InlineStyle,
    base: &Font,
    plain: Hsla,
    style: &PreviewStyle,
) -> TextRun {
    let palette = &style.palette;
    let mut font = if inline.code {
        style.mono_font.clone()
    } else {
        base.clone()
    };
    if inline.strong {
        font.weight = FontWeight::SEMIBOLD;
    }
    if inline.emphasis || inline.image {
        font.style = FontStyle::Italic;
    }
    let color = if inline.link.is_some() {
        palette.accent_text
    } else if inline.image {
        palette.fg_muted
    } else {
        plain
    };
    TextRun {
        len,
        font,
        color,
        background_color: inline.code.then_some(palette.raised),
        underline: None,
        strikethrough: inline.strikethrough.then_some(StrikethroughStyle {
            thickness: px(1.0),
            color: Some(color),
        }),
    }
}

/// The runs of a code block: its highlighted ranges in their syntax colors, the rest plain.
fn code_runs(
    text: &str,
    spans: &[telaio_syntax::HighlightSpan],
    style: &PreviewStyle,
) -> Vec<TextRun> {
    let plain = style.palette.fg;
    let mut runs = Vec::new();
    let mut at = 0;
    for span in spans {
        let range = span.range.start.max(at)..span.range.end.min(text.len());
        if range.start >= range.end {
            continue;
        }
        if range.start > at {
            runs.push(run(range.start - at, style.mono_font.clone(), plain));
        }
        let color = style.syntax.get(span.highlight).unwrap_or(plain);
        runs.push(run(range.len(), style.mono_font.clone(), color));
        at = range.end;
    }
    if text.len() > at {
        runs.push(run(text.len() - at, style.mono_font.clone(), plain));
    }
    runs
}

fn run(len: usize, font: Font, color: Hsla) -> TextRun {
    TextRun {
        len,
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}
