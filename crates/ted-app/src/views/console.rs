//! The console under the document, with the output of the programs of the plugins (#227). Only the
//! lines in view are laid out and searched for links.

use std::cell::Cell;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollbarAxis;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_tasks::{Color, Line, Link, Target, TaskState, links};
use telaio_ui::components::{IconButton, Splitter, SplitterDrag};

use super::root::AppView;
use super::scrollbars::scrollbar_overlay;
use super::tasks::{TaskKey, TaskOutput, Tasks, state_text};
use crate::theme::{Palette, PaletteExt};

/// Its height until the user drags its edge, and the least it can have.
pub(crate) const CONSOLE_HEIGHT: f32 = 210.0;
const CONSOLE_HEIGHT_MIN: f32 = 90.0;
/// The least the console leaves to the document, with its tabs.
const DOCUMENT_HEIGHT_MIN: f32 = 140.0;
const HEADER_HEIGHT: f32 = 34.0;
const LINE_HEIGHT: f32 = 19.0;
/// A line of the log that npm and others write before a command.
const COMMAND_MARK: &str = "> ";

pub(crate) enum ConsoleEvent {
    /// A click on a file of the output.
    Open {
        /// Where it may be, the best one first.
        candidates: Vec<PathBuf>,
        /// From 0.
        line: usize,
        /// In characters, from 0.
        column: usize,
    },
    /// The button to run it again.
    Repeat(TaskKey),
}

pub(crate) struct ConsoleView {
    tasks: Entity<Tasks>,
    scroll: UniformListScrollHandle,
    /// The program whose output is laid out, to go to its end when it changes.
    laid_out: Option<u64>,
}

impl EventEmitter<ConsoleEvent> for ConsoleView {}

impl ConsoleView {
    pub fn new(tasks: Entity<Tasks>, cx: &mut Context<Self>) -> Self {
        cx.observe(&tasks, |_, _, cx| cx.notify()).detach();
        cx.subscribe(&tasks, |view, tasks, TaskOutput(id), cx| {
            let tasks = tasks.read(cx);
            if tasks.open && tasks.shown().is_some_and(|entry| entry.id == *id) {
                // It follows the output, unless the user has scrolled up.
                if view.scroll.is_scrolled_to_end() != Some(false) {
                    view.scroll.scroll_to_bottom();
                }
                cx.notify();
            }
        })
        .detach();
        Self {
            tasks,
            scroll: UniformListScrollHandle::new(),
            laid_out: None,
        }
    }

    /// The name of the program. With more than one it opens a menu to change between them.
    fn render_title(&self, palette: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let tasks = self.tasks.read(cx);
        let Some(shown) = tasks.shown() else {
            return div().into_any_element();
        };
        let title = shown.title.clone();
        if tasks.entries().len() < 2 {
            return div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette.fg)
                .whitespace_nowrap()
                .child(title)
                .into_any_element();
        }
        let current = shown.id;
        let entries: Vec<(u64, SharedString, bool)> = (tasks.entries().iter().rev())
            .map(|entry| (entry.id, entry.title.clone(), entry.program.is_running()))
            .collect();
        let tasks = self.tasks.clone();
        Button::new("console-task")
            .ghost()
            .small()
            .ml(px(-8.0))
            .child(
                h_flex()
                    .items_center()
                    .gap(px(4.0))
                    .text_size(px(13.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(palette.fg)
                    .child(title)
                    .child(Icon::new(IconName::ChevronDown).size(px(12.0))),
            )
            .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                entries.iter().fold(menu, |menu, (id, title, running)| {
                    let (id, tasks) = (*id, tasks.clone());
                    let label = match running {
                        true => format!("{title} ({})", t!("tasks.running").to_lowercase()),
                        false => title.to_string(),
                    };
                    menu.item(
                        PopupMenuItem::new(label).checked(id == current).on_click(
                            move |_, _, cx| tasks.update(cx, |tasks, cx| tasks.show(id, cx)),
                        ),
                    )
                })
            })
            .into_any_element()
    }

    fn render_header(&self, palette: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some((id, state, key)) = self
            .tasks
            .read(cx)
            .shown()
            .map(|entry| (entry.id, entry.program.state(), entry.key.clone()))
        else {
            return div().into_any_element();
        };
        let running = state == TaskState::Running;
        let (text, well) = state_text(&state);
        let color = match well {
            Some(false) => palette.danger,
            _ => palette.fg_muted,
        };
        let program = move |view: &Self, cx: &App| {
            let tasks = view.tasks.read(cx);
            let entry = tasks.entries().iter().find(|entry| entry.id == id)?;
            Some(entry.program.clone())
        };
        let title = self.render_title(palette, cx);
        h_flex()
            .h(px(HEADER_HEIGHT))
            .flex_none()
            .items_center()
            .gap(px(8.0))
            .pl(px(14.0))
            .pr(px(8.0))
            .bg(palette.sheet)
            .when(running, |row| {
                row.child(div().size(px(7.0)).rounded_full().bg(palette.success))
            })
            .child(title)
            .children(well.map(|well| {
                let (icon, color) = match well {
                    true => (IconName::CircleCheck, palette.success),
                    false => (IconName::CircleAlert, palette.danger),
                };
                Icon::new(icon).flex_none().size(px(14.0)).text_color(color)
            }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(color)
                    .child(text),
            )
            .child(match running {
                true => IconButton::new("console-stop", IconName::Square)
                    .tooltip(t!("tasks.stop"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(program) = program(view, cx) {
                            program.stop();
                        }
                    })),
                false => IconButton::new("console-repeat", IconName::RefreshCw)
                    .tooltip(t!("tasks.repeat"))
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(ConsoleEvent::Repeat(key.clone()));
                    })),
            })
            .child(
                IconButton::new("console-copy", IconName::Copy)
                    .tooltip(t!("tasks.copy"))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if let Some(program) = program(view, cx) {
                            let text = program.console().text();
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                        }
                    })),
            )
            .child(
                IconButton::new("console-hide", IconName::X)
                    .tooltip(t!("tasks.hide"))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.tasks.update(cx, |tasks, cx| tasks.hide(cx));
                    })),
            )
            .into_any_element()
    }

    /// The lines in `range`.
    fn render_lines(&self, range: Range<usize>, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let palette = cx.palette();
        let colors = ConsoleColors {
            magenta: cx.theme().magenta,
            cyan: cx.theme().cyan,
        };
        let lines: Vec<Line> = {
            let tasks = self.tasks.read(cx);
            let Some(entry) = tasks.shown() else {
                return Vec::new();
            };
            let console = entry.program.console();
            // It may have fewer than when the list was made.
            range
                .clone()
                .map(|index| console.line(index).cloned().unwrap_or_default())
                .collect()
        };
        lines
            .into_iter()
            .zip(range)
            .map(|(line, index)| self.render_line(index, line, &palette, &colors, cx))
            .collect()
    }

    fn render_line(
        &self,
        index: usize,
        line: Line,
        palette: &Palette,
        colors: &ConsoleColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let found = links(&line.text);
        let highlights = line_highlights(&line, &found, palette, colors);
        let row = div()
            .h(px(LINE_HEIGHT))
            .px(px(14.0))
            .whitespace_nowrap()
            .when(line.text.starts_with(COMMAND_MARK), |row| {
                row.text_color(palette.fg_muted)
            });
        let text = StyledText::new(line.text).with_highlights(highlights);
        if found.is_empty() {
            return row.child(text).into_any_element();
        }
        let ranges = found.iter().map(|link| link.range.clone()).collect();
        let view = cx.entity().downgrade();
        row.child(
            InteractiveText::new(("console-line", index), text).on_click(
                ranges,
                move |at, _, cx| {
                    let target = found[at].target.clone();
                    let _ = view.update(cx, |view, cx| view.follow(target, cx));
                },
            ),
        )
        .into_any_element()
    }

    fn follow(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::Url(url) => cx.open_url(&url),
            Target::File { path, line, column } => {
                let tasks = self.tasks.read(cx);
                let Some(entry) = tasks.shown() else { return };
                let dir = entry.key.run.dir_in(&entry.root);
                let candidates = vec![dir.join(&path), entry.root.join(&path)];
                cx.emit(ConsoleEvent::Open {
                    candidates,
                    line: line - 1,
                    column: column.map_or(0, |column| column.saturating_sub(1)),
                });
            }
        }
    }
}

/// The colors the palette does not have.
struct ConsoleColors {
    magenta: Hsla,
    cyan: Hsla,
}

/// The styles of a line: its colors, and its links over them.
fn line_highlights(
    line: &Line,
    links: &[Link],
    palette: &Palette,
    colors: &ConsoleColors,
) -> Vec<(Range<usize>, HighlightStyle)> {
    let link_style = HighlightStyle {
        color: Some(palette.accent_text),
        underline: Some(UnderlineStyle {
            thickness: px(1.0),
            color: Some(palette.accent_text),
            wavy: false,
        }),
        ..HighlightStyle::default()
    };
    let mut highlights: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut links = links.iter().peekable();
    for span in &line.spans {
        let color = span.style.color.map(|color| match color {
            Color::Red => palette.danger,
            Color::Green => palette.success,
            Color::Yellow => palette.warning,
            Color::Blue => palette.accent_text,
            Color::Magenta => colors.magenta,
            Color::Cyan => colors.cyan,
            Color::White => palette.fg,
            // Black would not be seen in a dark theme.
            Color::Black => palette.fg_muted,
            Color::Gray => palette.fg_subtle,
        });
        let style = HighlightStyle {
            color: color.or(span.style.dim.then_some(palette.fg_muted)),
            font_weight: span.style.bold.then_some(FontWeight::SEMIBOLD),
            ..HighlightStyle::default()
        };
        // What the links leave of it.
        let mut start = span.range.start;
        while start < span.range.end {
            while let Some(link) = links.next_if(|link| link.range.end <= start) {
                highlights.push((link.range.clone(), link_style));
            }
            let next = links.peek().map(|link| link.range.clone());
            let end = next
                .as_ref()
                .map_or(span.range.end, |link| link.start.min(span.range.end));
            if start < end {
                highlights.push((start..end, style));
            }
            start = match next {
                Some(link) if link.start < span.range.end => link.end.max(end),
                _ => end,
            };
        }
    }
    highlights.extend(links.map(|link| (link.range.clone(), link_style)));
    highlights
}

impl Render for ConsoleView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let (id, count, widest) = match self.tasks.read(cx).shown() {
            Some(entry) => {
                let console = entry.program.console();
                (Some(entry.id), console.len(), console.widest())
            }
            None => (None, 0, 0),
        };
        if self.laid_out != id {
            self.laid_out = id;
            self.scroll.scroll_to_bottom();
        }
        let list = uniform_list(
            "console-lines",
            count,
            cx.processor(|view, range: Range<usize>, _, cx| view.render_lines(range, cx)),
        )
        .size_full()
        .with_width_from_item(Some(widest))
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(&self.scroll);
        v_flex()
            .size_full()
            .border_t_1()
            .border_color(palette.border)
            .when(!palette.is_translucent(), |console| console.bg(palette.bg))
            .child(self.render_header(&palette, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    // Not of the list: with it the end is never reached, and it stops following.
                    .py(px(8.0))
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(px(12.0))
                    .line_height(px(LINE_HEIGHT))
                    .text_color(palette.fg)
                    // The wheel wins over the jump to the end that waits for the next frame.
                    .on_scroll(cx.listener(|view, _, _, _| {
                        view.scroll.0.borrow_mut().deferred_scroll_to_item = None;
                    }))
                    .child(list)
                    .child(scrollbar_overlay(
                        &self.scroll,
                        ScrollbarAxis::Vertical,
                        "console-scrollbar",
                        &palette,
                    )),
            )
    }
}

/// How high the console is, and what is needed to drag its edge.
pub(crate) struct ConsoleSize {
    height: f32,
    dragging: bool,
    /// The height the document and the console share, as laid out last.
    room: Rc<Cell<f32>>,
}

impl Default for ConsoleSize {
    fn default() -> Self {
        Self {
            height: CONSOLE_HEIGHT,
            dragging: false,
            room: Rc::new(Cell::new(f32::MAX)),
        }
    }
}

/// `height` with the least for the console and, if there is `room` for both, for the document.
fn console_height_in(height: f32, room: f32) -> f32 {
    let max = (room - DOCUMENT_HEIGHT_MIN).max(CONSOLE_HEIGHT_MIN);
    height.clamp(CONSOLE_HEIGHT_MIN, max)
}

impl AppView {
    /// The height of the console, saved with the window (#251).
    pub fn console_height(&self) -> f32 {
        self.console_size.height
    }

    /// Restores the saved height of the console.
    pub fn set_console_height(&mut self, height: f32, cx: &mut Context<Self>) {
        if height.is_finite() {
            self.console_size.height = console_height_in(height, f32::MAX);
            cx.notify();
        }
    }

    /// The document, with the console under it while it is open.
    pub(super) fn render_with_console(&self, document: Div, cx: &mut Context<Self>) -> Div {
        let column = v_flex().flex_1().min_w_0().h_full();
        if !self.tasks.read(cx).open {
            return column.child(document.min_w_0());
        }
        let room = self.console_size.room.clone();
        column
            .on_children_prepainted(move |bounds, _, _| {
                let heights = bounds.iter().map(|bounds| f32::from(bounds.size.height));
                room.set(heights.sum());
            })
            .child(document.min_w_0().min_h(px(DOCUMENT_HEIGHT_MIN)))
            .child(
                div()
                    .relative()
                    // It gives way in a window made smaller, and has its height again later.
                    .flex_shrink(1.0)
                    .h(px(self.console_size.height))
                    .min_h(px(CONSOLE_HEIGHT_MIN))
                    .child(self.console.clone())
                    // On its top edge, over the document too.
                    .child(self.render_console_splitter(cx)),
            )
    }

    fn render_console_splitter(&self, cx: &mut Context<Self>) -> Splitter {
        Splitter::new("console-resize", Axis::Vertical)
            .dragging(self.console_size.dragging)
            .on_press(cx.listener(|this, _, _, cx| {
                this.console_size.dragging = true;
                cx.notify();
            }))
            .on_drag(cx.listener(|this, drag: &SplitterDrag, _, cx| {
                // Its bottom edge does not move.
                let height = f32::from(drag.length - drag.offset);
                let size = &mut this.console_size;
                size.height = console_height_in(height, size.room.get());
                cx.notify();
            }))
            .on_release(cx.listener(|this, _, _, cx| {
                this.console_size.dragging = false;
                let height = this.console_size.height.round();
                cx.background_spawn(
                    async move { crate::state::window::save_console_height(height) },
                )
                .detach();
                cx.notify();
            }))
    }

    pub(crate) fn console_event(
        &mut self,
        event: &ConsoleEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ConsoleEvent::Repeat(key) => self.run_task(key.clone(), window, cx),
            ConsoleEvent::Open {
                candidates,
                line,
                column,
            } => {
                let (candidates, place) = (candidates.clone(), (*line, *column));
                cx.spawn_in(window, async move |this, cx| {
                    let name = candidates.first().map(|path| name_of(path));
                    let found = cx
                        .background_spawn(async move {
                            candidates.into_iter().find(|path| path.is_file())
                        })
                        .await;
                    let _ = this.update_in(cx, |view, window, cx| match found {
                        Some(path) => view.open_at(plain(&path), Some(place), window, cx),
                        None => {
                            let text = t!("tasks.no_file", name = name.unwrap_or_default());
                            window.push_notification(Notification::warning(text.into_owned()), cx);
                        }
                    });
                })
                .detach();
            }
        }
    }
}

fn name_of(path: &Path) -> String {
    crate::state::launch::display_name(path)
}

/// Without the `.` and `..` of the output, so the file is the one of its tab.
fn plain(path: &Path) -> PathBuf {
    let mut plain = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                plain.pop();
            }
            part => plain.push(part),
        }
    }
    plain
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{CONSOLE_HEIGHT_MIN, DOCUMENT_HEIGHT_MIN, console_height_in, plain};

    #[test]
    fn the_console_and_the_document_have_a_least_height() {
        assert_eq!(console_height_in(200.0, 600.0), 200.0);
        assert_eq!(console_height_in(5.0, 600.0), CONSOLE_HEIGHT_MIN);
        assert_eq!(console_height_in(590.0, 600.0), 600.0 - DOCUMENT_HEIGHT_MIN);
        // No room for both.
        assert_eq!(console_height_in(200.0, 100.0), CONSOLE_HEIGHT_MIN);
    }

    #[test]
    fn paths_of_the_output() {
        assert_eq!(
            plain(Path::new("/p/./web/../src/a.ts")),
            Path::new("/p/src/a.ts")
        );
    }
}
