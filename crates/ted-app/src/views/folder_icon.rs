//! The folders of the explorer (0.9.0 design, page "ted explorador"): a filled folder in two
//! tones, closed or open, in the theme's `accent_text`. An image, not a gpui `svg`, because gpui
//! paints an `svg` in one flat color; the color goes into the SVG, one image per color and shape.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::*;

/// The closed folder: its body, and a lighter line under the tab.
const CLOSED: &str = r#"<path fill="{c}" d="M2.5 6A1.5 1.5 0 0 1 4 4.5h5.2l2 2.2H20a1.5 1.5 0 0 1 1.5 1.5v10.3A1.5 1.5 0 0 1 20 20H4a1.5 1.5 0 0 1-1.5-1.5z"/><path fill="{c}" fill-opacity=".35" d="M2.5 9h19v1H2.5z"/>"#;

/// The open folder: the back in a lighter tone, the front leaning forward.
const OPEN: &str = r#"<path fill="{c}" fill-opacity=".55" d="M2.5 6A1.5 1.5 0 0 1 4 4.5h5.2l2 2.2H19a1.5 1.5 0 0 1 1.5 1.5V9.5H7a1.6 1.6 0 0 0-1.5 1.1L2.5 18.6z"/><path fill="{c}" d="M5.6 10.6A1.6 1.6 0 0 1 7.1 9.5h14.3a1 1 0 0 1 .95 1.3l-2.4 8a1.6 1.6 0 0 1-1.5 1.2H3.4a1 1 0 0 1-.95-1.3z"/>"#;

thread_local! {
    /// The images made, by shape and color, so gpui's image cache keeps one rasterization each.
    static IMAGES: RefCell<HashMap<(bool, String), Arc<Image>>> = RefCell::new(HashMap::new());
}

/// The SVG of a folder, `open` or closed, in `color` (`#rrggbb`).
fn folder_svg(open: bool, color: &str) -> String {
    let paths = if open { OPEN } else { CLOSED }.replace("{c}", color);
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24">{paths}</svg>"#
    )
}

/// `color` as `#rrggbb`, its alpha left out.
fn hex(color: Hsla) -> String {
    let rgb = color.to_rgb();
    let byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(rgb.r), byte(rgb.g), byte(rgb.b))
}

/// A folder icon, `open` or closed, in `color`, `size` logical pixels square.
pub(crate) fn folder_icon(open: bool, color: Hsla, size: f32) -> Img {
    let key = (open, hex(color));
    let image = IMAGES.with(|images| {
        images
            .borrow_mut()
            .entry(key.clone())
            .or_insert_with(|| {
                Arc::new(Image::from_bytes(
                    ImageFormat::Svg,
                    folder_svg(key.0, &key.1).into_bytes(),
                ))
            })
            .clone()
    });
    img(image).flex_none().size(px(size))
}

#[cfg(test)]
mod tests {
    use gpui_kit::rgba;

    use super::{folder_svg, hex};

    #[test]
    fn the_color_goes_into_every_path() {
        let svg = folder_svg(true, "#a3a9ff");
        assert_eq!(svg.matches("#a3a9ff").count(), 2);
        assert!(!svg.contains("{c}"));
        assert_ne!(folder_svg(false, "#000000"), folder_svg(true, "#000000"));
    }

    #[test]
    fn hex_drops_the_alpha() {
        assert_eq!(hex(rgba(0xa3a9ffcc).into()), "#a3a9ff");
    }
}
