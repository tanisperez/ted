//! A drawing of a plugin in its panel (#240): shapes, texts and icons with the colors of the theme.
//! It takes the width of the panel, and scrolls if it is taller.

use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use ted_plugins::{Action, Align, Canvas, Paint, Shape};

use super::plugin_panel::{PluginPanelView, plugin_icon};
use crate::theme::Palette;

/// How much bigger than the plugin says a drawing gets in a wide panel.
const MAX_SCALE: f32 = 1.5;
/// Where a text that ends or is centered at a point starts to be laid out.
const TEXT_ROOM: f32 = 2000.0;

fn color(paint: Paint, palette: &Palette) -> Hsla {
    match paint {
        Paint::Text => palette.fg,
        Paint::Muted => palette.fg_muted,
        Paint::Background => palette.bg,
        Paint::Raised => palette.raised,
        Paint::Border => palette.border_strong,
        Paint::Accent => palette.accent,
        Paint::Soft => palette.accent_subtle,
        Paint::Info => palette.info,
        Paint::Success => palette.success,
        Paint::Warning => palette.warning,
        Paint::Danger => palette.danger,
    }
}

impl PluginPanelView {
    /// The event of the pointer and the keys over the drawing, if it wants them.
    pub(super) fn drawing_input(&self) -> Option<String> {
        self.content.as_ref()?.canvas.as_ref()?.input.clone()
    }

    pub(super) fn render_drawing(
        &self,
        drawing: &Canvas,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let width = self.drawing_width.get();
        let known = self.drawing_width.clone();
        let view = cx.weak_entity();
        let measure = canvas(
            move |bounds, _, cx| {
                let width = f32::from(bounds.size.width);
                if known.replace(width) != width {
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |_, cx| cx.notify());
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full();
        let scale = match width > 0.0 {
            true => (width / drawing.width).min(MAX_SCALE),
            false => 1.0,
        };
        let shapes = (drawing.shapes.iter().enumerate())
            .map(|(index, shape)| self.render_shape(index, shape, scale, palette, cx));
        let mut sheet = div()
            .id("plugin-sheet")
            .relative()
            .flex_none()
            .w(px(drawing.width * scale))
            .h(px(drawing.height * scale))
            .overflow_hidden()
            .children(shapes);
        if let Some(input) = drawing.input.clone() {
            sheet = self.follow_pointer(sheet, input, scale, cx);
        }
        div()
            .id("plugin-drawing")
            .relative()
            .size_full()
            .overflow_y_scroll()
            .child(measure)
            .child(sheet)
            .into_any_element()
    }

    /// Tells the plugin when the button goes down on the drawing, moves and goes up.
    fn follow_pointer(
        &self,
        sheet: Stateful<Div>,
        input: String,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let origin = std::rc::Rc::new(std::cell::Cell::new(Point::<Pixels>::default()));
        let place = {
            let origin = origin.clone();
            move |kind: &str, at: Point<Pixels>| {
                let at = at - origin.get();
                let (x, y) = (f32::from(at.x) / scale, f32::from(at.y) / scale);
                format!("{kind} {x:.1} {y:.1}")
            }
        };
        let (down, moved, up) = (place.clone(), place.clone(), place);
        let (down_input, move_input, up_input) = (input.clone(), input.clone(), input);
        let (out, out_input) = (up.clone(), up_input.clone());
        sheet
            .child(
                canvas(
                    move |bounds, _, _| origin.set(bounds.origin),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                    view.drawing_pressed = true;
                    view.tell(down_input.clone(), down("down", event.position), cx);
                }),
            )
            .on_mouse_move(cx.listener(move |view, event: &MouseMoveEvent, _, cx| {
                // One at a time: the plugin gets where the pointer is, not all of its way.
                let ready = view.session.read(cx).answered_events() >= view.last_event;
                if view.drawing_pressed && ready {
                    view.tell(move_input.clone(), moved("move", event.position), cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseUpEvent, _, cx| {
                    if std::mem::take(&mut view.drawing_pressed) {
                        view.tell(up_input.clone(), up("up", event.position), cx);
                    }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseUpEvent, _, cx| {
                    if std::mem::take(&mut view.drawing_pressed) {
                        view.tell(out_input.clone(), out("up", event.position), cx);
                    }
                }),
            )
    }

    fn render_shape(
        &self,
        index: usize,
        shape: &Shape,
        scale: f32,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let at = |x: f32, y: f32| div().absolute().left(px(x * scale)).top(px(y * scale));
        match shape {
            Shape::Rect {
                x,
                y,
                width,
                height,
                radius,
                fill,
                stroke,
                action,
            } => {
                let shape = at(*x, *y)
                    .w(px(width * scale))
                    .h(px(height * scale))
                    .rounded(px(radius * scale));
                self.painted(shape, index, *fill, *stroke, action, palette, cx)
            }
            Shape::Circle {
                x,
                y,
                radius,
                fill,
                stroke,
                action,
            } => {
                let shape = at(x - radius, y - radius)
                    .size(px(radius * 2.0 * scale))
                    .rounded_full();
                self.painted(shape, index, *fill, *stroke, action, palette, cx)
            }
            Shape::Line {
                points,
                width,
                color: paint,
                dashed,
            } => {
                let (points, dashed) = (points.clone(), *dashed);
                let (width, stroke) = (px(width * scale), color(*paint, palette));
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let mut path = PathBuilder::stroke(width);
                        if dashed {
                            path = path.dash_array(&[width * 2.0, width * 2.0]);
                        }
                        for (index, (x, y)) in points.iter().enumerate() {
                            let to = bounds.origin + point(px(x * scale), px(y * scale));
                            match index {
                                0 => path.move_to(to),
                                _ => path.line_to(to),
                            }
                        }
                        if let Ok(path) = path.build() {
                            window.paint_path(path, stroke);
                        }
                    },
                )
                .absolute()
                .size_full()
                .into_any_element()
            }
            Shape::Text {
                x,
                y,
                text,
                size,
                color: paint,
                align,
            } => {
                let (height, room) = (size * 1.4, TEXT_ROOM);
                let line = match align {
                    Align::Left => at(*x, y - height / 2.0),
                    Align::Center => at(x - room / 2.0, y - height / 2.0)
                        .w(px(room * scale))
                        .flex()
                        .justify_center(),
                    Align::Right => at(x - room, y - height / 2.0)
                        .w(px(room * scale))
                        .flex()
                        .justify_end(),
                };
                line.whitespace_nowrap()
                    .text_size(px(size * scale))
                    .line_height(px(height * scale))
                    .text_color(color(*paint, palette))
                    .child(text.clone())
                    .into_any_element()
            }
            Shape::Icon {
                x,
                y,
                icon,
                size,
                color: paint,
            } => at(x - size / 2.0, y - size / 2.0)
                .child(
                    Icon::new(plugin_icon(*icon))
                        .size(px(size * scale))
                        .text_color(color(*paint, palette)),
                )
                .into_any_element(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn painted(
        &self,
        shape: Div,
        index: usize,
        fill: Option<Paint>,
        stroke: Option<Paint>,
        action: &Option<Action>,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let accent = palette.accent;
        shape
            .id(("plugin-shape", index))
            .when_some(fill, |shape, fill| shape.bg(color(fill, palette)))
            .when_some(stroke, |shape, stroke| {
                shape.border_1().border_color(color(stroke, palette))
            })
            .when_some(action.clone(), |shape, action| {
                shape
                    .cursor_pointer()
                    .hover(move |shape| shape.border_color(accent))
                    .on_click(
                        cx.listener(move |view, _, window, cx| {
                            view.act(action.clone(), window, cx)
                        }),
                    )
            })
            .into_any_element()
    }
}
