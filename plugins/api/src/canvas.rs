//! A drawing of a panel, for what rows cannot show.

use serde::Serialize;

use crate::{Action, Icon};

/// It takes the width of the panel: its size says how its shapes are measured. The shapes added
/// later are over the others.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Canvas {
    pub width: f32,
    pub height: f32,
    pub shapes: Vec<Shape>,
    /// The event of the pointer and the keys: see [`Canvas::input`].
    pub input: Option<String>,
}

/// What a color is for. Each theme of ted has its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Paint {
    Text,
    Muted,
    Background,
    Raised,
    Border,
    Accent,
    /// The accent, for big areas.
    Soft,
    Info,
    Success,
    Warning,
    Danger,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
#[non_exhaustive]
pub enum Shape {
    Rect(Rect),
    Circle(Circle),
    Line(Line),
    /// `y` is the middle of the line, and `x` its start, its middle or its end.
    Text {
        x: f32,
        y: f32,
        text: String,
        size: f32,
        color: Paint,
        align: Align,
    },
    /// `x` and `y` are its center.
    Icon {
        x: f32,
        y: f32,
        icon: Icon,
        size: f32,
        color: Paint,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub radius: f32,
    pub fill: Option<Paint>,
    pub stroke: Option<Paint>,
    /// What a click does.
    pub action: Option<Action>,
}

/// `x` and `y` are its center.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Circle {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub fill: Option<Paint>,
    pub stroke: Option<Paint>,
    /// What a click does.
    pub action: Option<Action>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Line {
    pub points: Vec<(f32, f32)>,
    pub width: f32,
    pub color: Paint,
    pub dashed: bool,
}

impl Canvas {
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            width,
            height,
            ..Self::default()
        }
    }

    pub fn add(&mut self, shape: impl Into<Shape>) {
        self.shapes.push(shape.into());
    }

    /// A text of one line, with `y` in its middle.
    pub fn text(
        &mut self,
        (x, y): (f32, f32),
        align: Align,
        size: f32,
        color: Paint,
        text: impl Into<String>,
    ) {
        self.shapes.push(Shape::Text {
            x,
            y,
            text: text.into(),
            size,
            color,
            align,
        });
    }

    /// An icon with its center there.
    pub fn icon(&mut self, (x, y): (f32, f32), size: f32, color: Paint, icon: Icon) {
        self.shapes.push(Shape::Icon {
            x,
            y,
            icon,
            size,
            color,
        });
    }

    /// The pointer and the keys are the event `id`. Its value is `down`, `move` or `up` with `x`
    /// and `y`, as in `down 10.0 24.5`, or `key` with its name, as in `key enter`. It moves only
    /// while the button is down.
    pub fn input(&mut self, id: impl Into<String>) {
        self.input = Some(id.into());
    }
}

impl Rect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
            ..Self::default()
        }
    }

    pub fn radius(mut self, radius: f32) -> Self {
        self.radius = radius;
        self
    }

    pub fn fill(mut self, paint: Paint) -> Self {
        self.fill = Some(paint);
        self
    }

    pub fn stroke(mut self, paint: Paint) -> Self {
        self.stroke = Some(paint);
        self
    }

    pub fn action(mut self, action: Action) -> Self {
        self.action = Some(action);
        self
    }
}

impl Circle {
    pub fn new(x: f32, y: f32, radius: f32) -> Self {
        Self {
            x,
            y,
            radius,
            ..Self::default()
        }
    }

    pub fn fill(mut self, paint: Paint) -> Self {
        self.fill = Some(paint);
        self
    }

    pub fn stroke(mut self, paint: Paint) -> Self {
        self.stroke = Some(paint);
        self
    }

    pub fn action(mut self, action: Action) -> Self {
        self.action = Some(action);
        self
    }
}

impl Line {
    pub fn new(points: impl IntoIterator<Item = (f32, f32)>, width: f32, color: Paint) -> Self {
        Self {
            points: points.into_iter().collect(),
            width,
            color,
            dashed: false,
        }
    }

    pub fn dashed(mut self) -> Self {
        self.dashed = true;
        self
    }
}

impl From<Rect> for Shape {
    fn from(rect: Rect) -> Self {
        Self::Rect(rect)
    }
}

impl From<Circle> for Shape {
    fn from(circle: Circle) -> Self {
        Self::Circle(circle)
    }
}

impl From<Line> for Shape {
    fn from(line: Line) -> Self {
        Self::Line(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drawing() {
        let mut canvas = Canvas::new(20.0, 10.0);
        canvas.add(Rect::new(1.0, 2.0, 3.0, 4.0).fill(Paint::Raised));
        canvas.add(Line::new([(0.0, 0.0), (1.0, 1.0)], 2.0, Paint::Accent).dashed());
        canvas.text((5.0, 5.0), Align::Center, 12.0, Paint::Text, "a");
        canvas.input("draw");
        assert_eq!(
            serde_json::to_string(&canvas).unwrap_or_default(),
            concat!(
                r#"{"width":20.0,"height":10.0,"shapes":["#,
                r#"{"type":"rect","x":1.0,"y":2.0,"width":3.0,"height":4.0,"radius":0.0,"fill":"raised","stroke":null,"action":null},"#,
                r#"{"type":"line","points":[[0.0,0.0],[1.0,1.0]],"width":2.0,"color":"accent","dashed":true},"#,
                r#"{"type":"text","x":5.0,"y":5.0,"text":"a","size":12.0,"color":"text","align":"center"}],"input":"draw"}"#
            )
        );
    }
}
