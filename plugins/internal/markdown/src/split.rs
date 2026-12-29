//! A Markdown document as the design shows it: the editor, the editor with the preview at its right,
//! or the preview alone, with the floating toolbar that chooses it at the top right.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_editor::views::editor::EditorView;
use telaio_ui::components::{Splitter, SplitterDrag};
use telaio_ui::{Palette, PaletteExt};

use crate::preview::MarkdownPreview;
use crate::view::{MarkdownView, split_share};

/// Size of a toolbar button.
const TOOL_WIDTH: f32 = 26.0;
const TOOL_HEIGHT: f32 = 24.0;

/// How the split view of a window is shared, for all its documents.
pub struct MarkdownSplit {
    /// The editor's share, 0.5 at first and kept for the window (#102).
    share: f32,
    /// Whether the divider is being dragged.
    dragging: bool,
}

impl Default for MarkdownSplit {
    fn default() -> Self {
        MarkdownSplit {
            share: 0.5,
            dragging: false,
        }
    }
}

/// A Markdown document: `editor`, its `preview` or both, and the toolbar. `next_view` is the action
/// its tooltips name the keys of, and `open_tab` opens the preview in a tab.
pub fn markdown_document(
    split: &Entity<MarkdownSplit>,
    editor: &Entity<EditorView>,
    preview: &Entity<MarkdownPreview>,
    next_view: Box<dyn Action>,
    open_tab: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let view = preview.read(cx).view();
    let palette = cx.palette();
    let both = view == MarkdownView::Split;
    let share = split.read(cx).share;
    h_flex()
        .relative()
        .flex_1()
        .min_h_0()
        .when(view.shows_editor(), |row| {
            row.child(
                div()
                    .when(both, |pane| pane.flex_none().w(relative(share)))
                    .when(!both, |pane| pane.flex_1())
                    .min_w_0()
                    .h_full()
                    .child(editor.clone()),
            )
        })
        // The room of the line; its handle comes after the preview, to be above both panes.
        .when(both, |row| row.child(div().flex_none().h_full().w(px(1.0))))
        .when(view.shows_preview(), |row| {
            row.child(div().flex_1().min_w_0().h_full().child(preview.clone()))
        })
        .when(both, |row| {
            row.child(split.read(cx).render_divider(split, &palette))
        })
        .child(render_toolbar(
            preview,
            view,
            &palette,
            Rc::from(next_view),
            open_tab,
        ))
}

/// A handler that changes `split`.
fn in_split<E: 'static>(
    split: &Entity<MarkdownSplit>,
    change: impl Fn(&mut MarkdownSplit, &E, &mut Context<MarkdownSplit>) + 'static,
) -> impl Fn(&E, &mut Window, &mut App) + 'static {
    let split = split.clone();
    move |event, _, cx| split.update(cx, |split, cx| change(split, event, cx))
}

impl MarkdownSplit {
    /// The line between the editor and the preview of the split view: drag it to share the
    /// width, double click it for half and half (#102, design `ted 0.7.0`). The divider of every
    /// splitter (#161), with the editor's share beside it while it is dragged.
    fn render_divider(
        &self,
        split: &Entity<MarkdownSplit>,
        palette: &Palette,
    ) -> impl IntoElement + use<> {
        let share = self.share;
        let active = self.dragging;
        let percent = (share * 100.0).round() as u32;
        Splitter::new("markdown-split-divider", Axis::Horizontal)
            .at(relative(share))
            .dragging(active)
            .on_press(in_split(split, |this, event: &MouseDownEvent, cx| {
                if event.click_count >= 2 {
                    this.share = 0.5;
                } else {
                    this.dragging = true;
                }
                cx.notify();
            }))
            .on_drag(in_split(split, |this, drag: &SplitterDrag, cx| {
                this.share = split_share(f32::from(drag.offset), f32::from(drag.length));
                cx.notify();
            }))
            .on_release(in_split(split, |this, _, cx| {
                this.dragging = false;
                cx.notify();
            }))
            .when(active, |divider| {
                divider.child(
                    div()
                        .absolute()
                        .top(relative(0.5))
                        .right(px(8.0))
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(5.0))
                        .bg(palette.raised)
                        .border_1()
                        .border_color(palette.border_strong)
                        .text_size(px(11.0))
                        .text_color(palette.fg_muted)
                        .whitespace_nowrap()
                        .child(format!("{percent} %")),
                )
            })
    }
}

/// Shows `view` and moves the focus where the keys should go: the preview when the editor is
/// hidden, the editor otherwise.
pub fn set_view(
    preview: &Entity<MarkdownPreview>,
    view: MarkdownView,
    window: &mut Window,
    cx: &mut App,
) {
    preview.update(cx, |preview, cx| preview.set_view(view, cx));
    let focus = match view {
        MarkdownView::Preview => preview.read(cx).focus_handle(cx),
        _ => preview.read(cx).editor().read(cx).focus_handle().clone(),
    };
    focus.focus(window, cx);
}

/// The floating toolbar at the top right: the three views and "open the preview in a tab".
fn render_toolbar(
    preview: &Entity<MarkdownPreview>,
    current: MarkdownView,
    palette: &Palette,
    next_view: Rc<dyn Action>,
    open_tab: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let hover = palette.hover;
    let tools = MarkdownView::ALL.into_iter().map(|view| {
        let selected = view == current;
        let icon = match view {
            MarkdownView::Editor => IconName::Code,
            MarkdownView::Split => IconName::Columns2,
            MarkdownView::Preview => IconName::Eye,
        };
        let tooltip = SharedString::from(view.tooltip());
        let (preview, next_view) = (preview.clone(), next_view.clone());
        tool(
            SharedString::from(format!("markdown-view-{view:?}")),
            icon,
            if selected {
                palette.accent_text
            } else {
                palette.fg_muted
            },
            hover,
        )
        .when(selected, |button| button.bg(palette.accent_subtle))
        .tooltip(move |window, cx| {
            Tooltip::new(tooltip.clone())
                .action(&*next_view, None)
                .build(window, cx)
        })
        .on_click(move |_, window, cx| set_view(&preview, view, window, cx))
    });
    let open_tab_hint = SharedString::from(t!("markdown.open_in_tab"));
    div()
        .absolute()
        .top(px(10.0))
        .right(px(22.0))
        .flex()
        .items_center()
        .gap(px(2.0))
        .p(px(3.0))
        .rounded(px(8.0))
        .bg(palette.overlay)
        .border_1()
        .border_color(palette.border)
        .shadow(vec![
            BoxShadow::new(px(0.0), px(4.0), gpui_kit::black().opacity(0.22)).blur_radius(px(14.0)),
        ])
        .children(tools)
        .child(div().w(px(1.0)).h(px(16.0)).mx(px(3.0)).bg(palette.border))
        .child(
            tool(
                "markdown-open-tab".into(),
                IconName::SquareArrowOutUpRight,
                palette.fg_muted,
                hover,
            )
            .tooltip(move |window, cx| Tooltip::new(open_tab_hint.clone()).build(window, cx))
            .on_click(move |_, window, cx| open_tab(window, cx)),
        )
}

/// One toolbar button.
fn tool(id: SharedString, icon: IconName, color: Hsla, hover: Hsla) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(TOOL_WIDTH))
        .h(px(TOOL_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.0))
        .cursor_pointer()
        .text_color(color)
        .hover(move |style| style.bg(hover))
        .child(Icon::new(icon).with_size(px(14.0)).text_color(color))
}
