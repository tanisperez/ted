//! The rows of the menu with several definitions.

use std::path::Path;

use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use ted_symbols::Target;
use telaio_ui::Palette;

/// Width of the text of a row of the picker: long paths are cut with an ellipsis.
pub(crate) const PICKER_TEXT_WIDTH: f32 = 480.0;

/// The name a target was looked up by: its signature up to the parameters.
pub(crate) fn target_name(target: &Target) -> String {
    target
        .signature
        .split('(')
        .next()
        .unwrap_or(&target.signature)
        .to_string()
}

/// What a row of the picker shows.
pub(crate) struct PickerRow {
    signature: SharedString,
    container: Option<SharedString>,
    /// `File.java:42`.
    location: SharedString,
    /// The folder of the file, relative to the open folder.
    folder: SharedString,
}

impl PickerRow {
    pub(crate) fn new(target: &Target, root: Option<&Path>) -> Self {
        let path = root
            .and_then(|root| target.path.strip_prefix(root).ok())
            .unwrap_or(&target.path);
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let folder = path
            .parent()
            .map(|folder| folder.display().to_string())
            .unwrap_or_default();
        Self {
            signature: target.signature.clone().into(),
            container: target.container.clone().map(SharedString::from),
            location: format!("{name}:{}", target.line + 1).into(),
            folder: folder.into(),
        }
    }
}

pub(crate) fn render_row(row: &PickerRow, palette: &Palette) -> Div {
    v_flex()
        .w(px(PICKER_TEXT_WIDTH))
        .py(px(3.0))
        .gap(px(1.0))
        .child(
            h_flex()
                .gap(px(6.0))
                .min_w_0()
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(PICKER_TEXT_WIDTH * 0.7))
                        .truncate()
                        .child(row.signature.clone()),
                )
                .children(row.container.clone().map(|container| {
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(palette.fg_subtle)
                        .child(container)
                })),
        )
        .child(
            h_flex()
                .gap(px(6.0))
                .min_w_0()
                .text_size(px(11.5))
                .text_color(palette.fg_subtle)
                .child(div().flex_shrink_0().child(row.location.clone()))
                .child(div().min_w_0().truncate().child(row.folder.clone())),
        )
}
