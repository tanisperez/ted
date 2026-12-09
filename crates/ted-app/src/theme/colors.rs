//! Colors of ted's own that are not palette tokens, each with its light and dark value (1.0.0
//! design). Keep them in sync with `docs/design-system.md`.

use gpui_kit::component::ActiveTheme;
use gpui_kit::{App, Hsla, rgb};

/// The muted orange of the entries Git ignores in the explorer (#135): legible on `surface` in
/// both modes (4.9:1 light, 6.9:1 dark) and apart from `warning` (modified) and `danger`.
const IGNORED_LIGHT: u32 = 0x9c5f24;
const IGNORED_DARK: u32 = 0xc99a6b;

/// The color of an entry Git ignores, for the current mode.
pub fn ignored(cx: &App) -> Hsla {
    rgb(if cx.theme().is_dark() {
        IGNORED_DARK
    } else {
        IGNORED_LIGHT
    })
    .into()
}
