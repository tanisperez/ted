//! The drawings of the plugins' panels (#240). ted paints them with the colors of its theme.

use serde::Deserialize;

use crate::panels::clean;
use crate::{Action, Icon, Permissions};

/// The most shapes of a drawing.
const MAX_SHAPES: usize = 2000;
/// The most points of all its lines.
const MAX_POINTS: usize = 50_000;
/// The longest side, and the farthest a shape can be.
const MAX_SIDE: f32 = 20_000.0;

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Canvas {
    pub width: f32,
    pub height: f32,
    #[serde(default)]
    pub shapes: Vec<Shape>,
    /// The event of the pointer and the keys.
    pub input: Option<String>,
}

/// What a color is for. Each theme has its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Shape {
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        #[serde(default)]
        radius: f32,
        fill: Option<Paint>,
        stroke: Option<Paint>,
        action: Option<Action>,
    },
    /// `x` and `y` are its center.
    Circle {
        x: f32,
        y: f32,
        radius: f32,
        fill: Option<Paint>,
        stroke: Option<Paint>,
        action: Option<Action>,
    },
    Line {
        points: Vec<(f32, f32)>,
        width: f32,
        color: Paint,
        #[serde(default)]
        dashed: bool,
    },
    /// `y` is the middle of the line, and `x` its start, its middle or its end.
    Text {
        x: f32,
        y: f32,
        text: String,
        size: f32,
        color: Paint,
        #[serde(default)]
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

impl Canvas {
    pub(crate) fn check(&mut self, permissions: &Permissions) -> Result<(), String> {
        let side = |side: f32| (1.0..=MAX_SIDE).contains(&side);
        if !side(self.width) || !side(self.height) {
            return Err("a drawing has no valid size".into());
        }
        self.shapes.truncate(MAX_SHAPES);
        let place = |value: f32| value.is_finite() && value.abs() <= MAX_SIDE;
        let size = |value: f32| (0.0..=MAX_SIDE).contains(&value);
        let mut points = 0;
        for shape in &mut self.shapes {
            let (valid, action) = match shape {
                Shape::Rect {
                    x,
                    y,
                    width,
                    height,
                    radius,
                    action,
                    ..
                } => (
                    place(*x) && place(*y) && size(*width) && size(*height) && size(*radius),
                    action.as_ref(),
                ),
                Shape::Circle {
                    x,
                    y,
                    radius,
                    action,
                    ..
                } => (place(*x) && place(*y) && size(*radius), action.as_ref()),
                Shape::Line {
                    points: line,
                    width,
                    ..
                } => {
                    points += line.len();
                    let valid = line.iter().all(|(x, y)| place(*x) && place(*y));
                    (valid && size(*width) && points <= MAX_POINTS, None)
                }
                Shape::Text {
                    x, y, text, size, ..
                } => {
                    clean(text);
                    (place(*x) && place(*y) && (1.0..=500.0).contains(size), None)
                }
                Shape::Icon { x, y, size, .. } => {
                    (place(*x) && place(*y) && (1.0..=500.0).contains(size), None)
                }
            };
            if !valid {
                return Err("a shape of a drawing is not valid".into());
            }
            if let Some(action) = action {
                action.check(permissions)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn draw(size: &str, shapes: &str) -> Result<(), String> {
        let text = format!(r#"{{"width":{size},"height":10,"shapes":[{shapes}]}}"#);
        let mut canvas: Canvas = serde_json::from_str(&text).unwrap();
        canvas.check(&Permissions::default())
    }

    #[test]
    fn only_what_can_be_painted() {
        assert!(draw("10", "").is_ok());
        assert!(draw("0", "").is_err());
        assert!(draw("1e9", "").is_err());
        let rect = |x: &str, more: &str| {
            draw(
                "10",
                &format!(r#"{{"type":"rect","x":{x},"y":0,"width":5,"height":5{more}}}"#),
            )
        };
        assert!(rect("-3", "").is_ok());
        assert!(rect("1e30", "").is_err());
        assert!(rect("0", r#","action":{"type":"copy","text":"a"}"#).is_ok());
        assert!(rect("0", r#","action":{"type":"run","program":"sh"}"#).is_err());
        let text = r#"{"type":"text","x":0,"y":0,"text":"a","size":0,"color":"text"}"#;
        assert!(draw("10", text).is_err());
        let line = r#"{"type":"line","points":[[0,0],[1,1e10]],"width":1,"color":"text"}"#;
        assert!(draw("10", line).is_err());
    }
}
