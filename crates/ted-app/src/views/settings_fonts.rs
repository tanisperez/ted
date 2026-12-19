//! The font pickers of Settings (#208): the UI font in Appearance and the editor font in Editor,
//! as Postino's, and the preview of the editor font. The lists come from telaio's
//! `fonts::font_options`, with the bundled family first and labelled as such.

use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_editor::LineHeight;
use telaio_ui::components::{
    SearchableSelect, SelectHandle, SelectOption, on_pick, pick, select_state, set_options,
};
use telaio_ui::fonts::font_options;

use super::root::AppView;
use crate::state::settings::{LineHeightChoice, Settings};
use crate::theme::Palette;

/// The bundled families, first in their lists.
const UI_BUNDLED: &str = "Geist";
const MONO_BUNDLED: &str = "Geist Mono";
/// Width of a font picker.
const FONT_SELECT_WIDTH: f32 = 220.0;

/// The two font pickers, alive while Settings is open.
pub(crate) struct FontSelects {
    ui: SelectHandle,
    mono: SelectHandle,
    /// The installed families, read when Settings opens.
    installed: Vec<String>,
    _subscriptions: [Subscription; 2],
}

impl FontSelects {
    /// Reads the installed families and builds both pickers from `settings`.
    pub(crate) fn new(settings: &Settings, window: &mut Window, cx: &mut Context<AppView>) -> Self {
        let installed = cx.text_system().all_font_names();
        let ui = select_state(
            options(UI_BUNDLED, &installed, &settings.ui_font),
            Some(&settings.ui_font),
            true,
            window,
            cx,
        );
        let mono = select_state(
            options(MONO_BUNDLED, &installed, &settings.mono_font),
            Some(&settings.mono_font),
            true,
            window,
            cx,
        );
        let ui_picked = on_pick(&ui, window, cx, |view, name, window, cx| {
            let name = name.to_string();
            if name != view.settings.ui_font {
                view.change(window, cx, |settings| settings.ui_font = name);
            }
        });
        let mono_picked = on_pick(&mono, window, cx, |view, name, window, cx| {
            let name = name.to_string();
            if name != view.settings.mono_font {
                view.change(window, cx, |settings| settings.mono_font = name);
            }
        });
        Self {
            ui,
            mono,
            installed,
            _subscriptions: [ui_picked, mono_picked],
        }
    }

    /// Shows `settings`' families again, with the labels of the current language when
    /// `relabel`. Called after Reset values and a change of language.
    pub(crate) fn refresh(
        &self,
        settings: &Settings,
        relabel: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        if relabel {
            let ui = options(UI_BUNDLED, &self.installed, &settings.ui_font);
            set_options(&self.ui, ui, true, window, cx);
            let mono = options(MONO_BUNDLED, &self.installed, &settings.mono_font);
            set_options(&self.mono, mono, true, window, cx);
        }
        pick(&self.ui, &settings.ui_font, window, cx);
        pick(&self.mono, &settings.mono_font, window, cx);
    }

    /// The picker of the UI font.
    pub(crate) fn ui_picker(&self) -> AnyElement {
        SearchableSelect::new("settings-ui-font", &self.ui)
            .width(FONT_SELECT_WIDTH)
            .into_any_element()
    }

    /// The picker of the editor font, its box drawn in that font.
    pub(crate) fn mono_picker(&self, family: SharedString) -> AnyElement {
        SearchableSelect::new("settings-mono-font", &self.mono)
            .width(FONT_SELECT_WIDTH)
            .mono(family)
            .into_any_element()
    }
}

/// The options of a picker, the bundled family labelled "(bundled)".
fn options(bundled: &str, installed: &[String], current: &str) -> Vec<SelectOption> {
    font_options(bundled, installed, current)
        .into_iter()
        .map(|name| {
            let label = if name == bundled {
                t!("settings.font_bundled", name = name.as_str()).into_owned()
            } else {
                name.clone()
            };
            SelectOption::new(name, label)
        })
        .collect()
}

/// telaio's line height for a choice of the settings.
pub(crate) fn line_height(choice: LineHeightChoice) -> LineHeight {
    match choice {
        LineHeightChoice::Compact => LineHeight::Compact,
        LineHeightChoice::Normal => LineHeight::Normal,
        LineHeightChoice::Relaxed => LineHeight::Relaxed,
    }
}

/// A few lines in the editor font, size and line height, with the characters that tell fonts
/// apart (`0O 1lI`).
pub(crate) fn font_preview(settings: &Settings, palette: &Palette) -> AnyElement {
    let height = line_height(settings.line_height).of(px(settings.mono_font_size));
    let lines: [(&str, bool); 4] = [
        ("fn total(items: &[Item]) -> u64 {", false),
        ("    items.iter().map(|i| i.price).sum()", false),
        ("}", false),
        ("// 0O 1lI {} [] => != \"ted\"", true),
    ];
    v_flex()
        .w_full()
        .py(px(8.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(palette.border)
        .bg(palette.bg)
        .font_family(settings.mono_font.clone())
        .text_size(px(settings.mono_font_size))
        .line_height(height)
        .children(
            lines
                .into_iter()
                .enumerate()
                .map(|(index, (text, comment))| {
                    h_flex()
                        .h(height)
                        .when(index == 1, |row| row.bg(palette.hover))
                        .child(
                            div()
                                .w(px(36.0))
                                .pr(px(12.0))
                                .flex()
                                .justify_end()
                                .text_color(palette.fg_subtle)
                                .child((index + 1).to_string()),
                        )
                        .child(
                            div()
                                .text_color(if comment {
                                    palette.fg_muted
                                } else {
                                    palette.fg
                                })
                                .child(text),
                        )
                }),
        )
        .into_any_element()
}
