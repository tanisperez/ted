//! The syntax themes, a [`SyntaxTheme`] per mode that [`super::install`] passes to telaio, as the
//! setting `syntax_theme` chooses ([`themes`]). The editor paints with them through
//! `telaio_editor::SyntaxColors`.
//!
//! ted's own theme (#152) is Visual Studio Code's Dark+ and Light+ with ted's indigo where VS Code
//! uses its blue: keywords, booleans, `self` and XML tags in the indigo, variables, fields and
//! attributes in a light (dark mode) or deep (light mode) indigo, constants in `accent_text`. The
//! rest keeps VS Code's colors: green comments, orange strings, yellow functions, teal types,
//! light green numbers and magenta flow keywords. Keep them in sync with `docs/design-system.md`.
//!
//! Comments ask for italics, but the bundled Geist Mono has no italic face, so they show
//! upright until it gets one.

use telaio_ui::{SyntaxStyle, SyntaxTheme};

use crate::state::settings::SyntaxThemeChoice;
use telaio_editor::syntax_colors::CONTROL_CAPTURE;

/// The light and the dark colors of a syntax theme.
pub fn themes(choice: SyntaxThemeChoice) -> (SyntaxTheme, SyntaxTheme) {
    match choice {
        SyntaxThemeChoice::Ted => (LIGHT, DARK),
        SyntaxThemeChoice::VsCode => (VSCODE_LIGHT, VSCODE_DARK),
    }
}

/// The light mode syntax colors: Light+ with the accent indigo (`#4f57d8`) for its pure blue.
pub const LIGHT: SyntaxTheme = SyntaxTheme(&[
    ("comment", SyntaxStyle::color("#008000")),
    ("keyword", SyntaxStyle::color("#4f57d8")),
    (CONTROL_CAPTURE, SyntaxStyle::color("#af00db")),
    ("function", SyntaxStyle::color("#795e26")),
    ("property", SyntaxStyle::color("#2a2f8a")),
    ("attribute", SyntaxStyle::color("#e50000")),
    ("string", SyntaxStyle::color("#a31515")),
    ("number", SyntaxStyle::color("#098658")),
    ("type", SyntaxStyle::color("#267f99")),
    ("boolean", SyntaxStyle::color("#4f57d8")),
    ("constant", SyntaxStyle::color("#3f47c4")),
    ("tag", SyntaxStyle::color("#800000")),
    ("variable", SyntaxStyle::color("#2a2f8a")),
    ("variable.special", SyntaxStyle::color("#4f57d8")),
]);

/// The dark mode syntax colors: Dark+ with a light indigo (`#8f95f7`) for its blue.
pub const DARK: SyntaxTheme = SyntaxTheme(&[
    ("comment", SyntaxStyle::color("#6a9955")),
    ("keyword", SyntaxStyle::color("#8f95f7")),
    (CONTROL_CAPTURE, SyntaxStyle::color("#c586c0")),
    ("function", SyntaxStyle::color("#dcdcaa")),
    ("property", SyntaxStyle::color("#c5c8ff")),
    ("attribute", SyntaxStyle::color("#c5c8ff")),
    ("string", SyntaxStyle::color("#ce9178")),
    ("number", SyntaxStyle::color("#b5cea8")),
    ("type", SyntaxStyle::color("#4ec9b0")),
    ("boolean", SyntaxStyle::color("#8f95f7")),
    ("constant", SyntaxStyle::color("#a3a9ff")),
    ("tag", SyntaxStyle::color("#8f95f7")),
    ("variable", SyntaxStyle::color("#c5c8ff")),
    ("variable.special", SyntaxStyle::color("#8f95f7")),
]);

/// Visual Studio Code's Light+: keywords in pure blue, flow keywords in magenta.
const VSCODE_LIGHT: SyntaxTheme = SyntaxTheme(&[
    ("comment", SyntaxStyle::color("#008000")),
    ("keyword", SyntaxStyle::color("#0000ff")),
    (CONTROL_CAPTURE, SyntaxStyle::color("#af00db")),
    ("function", SyntaxStyle::color("#795e26")),
    ("property", SyntaxStyle::color("#001080")),
    ("attribute", SyntaxStyle::color("#e50000")),
    ("string", SyntaxStyle::color("#a31515")),
    ("number", SyntaxStyle::color("#098658")),
    ("type", SyntaxStyle::color("#267f99")),
    ("boolean", SyntaxStyle::color("#0000ff")),
    ("constant", SyntaxStyle::color("#0070c1")),
    ("tag", SyntaxStyle::color("#800000")),
    ("variable", SyntaxStyle::color("#001080")),
    ("variable.special", SyntaxStyle::color("#0000ff")),
]);

/// Visual Studio Code's Dark+: keywords in its blue, flow keywords in magenta, variables in light
/// blue, functions in yellow, types in teal and strings in orange.
const VSCODE_DARK: SyntaxTheme = SyntaxTheme(&[
    ("comment", SyntaxStyle::color("#6a9955")),
    ("keyword", SyntaxStyle::color("#569cd6")),
    (CONTROL_CAPTURE, SyntaxStyle::color("#c586c0")),
    ("function", SyntaxStyle::color("#dcdcaa")),
    ("property", SyntaxStyle::color("#9cdcfe")),
    ("attribute", SyntaxStyle::color("#9cdcfe")),
    ("string", SyntaxStyle::color("#ce9178")),
    ("number", SyntaxStyle::color("#b5cea8")),
    ("type", SyntaxStyle::color("#4ec9b0")),
    ("boolean", SyntaxStyle::color("#569cd6")),
    ("constant", SyntaxStyle::color("#4fc1ff")),
    ("tag", SyntaxStyle::color("#569cd6")),
    ("variable", SyntaxStyle::color("#9cdcfe")),
    ("variable.special", SyntaxStyle::color("#569cd6")),
]);

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{CONTROL_CAPTURE, DARK, LIGHT, SyntaxThemeChoice, themes};
    use pretty_assertions::assert_eq;
    use telaio_editor::syntax_colors::CAPTURES;

    /// The captures a theme may leave out: they show as the keyword or in the text color.
    const OPTIONAL: [&str; 3] = [CONTROL_CAPTURE, "variable", "variable.special"];

    #[test]
    fn every_theme_colors_what_the_editor_paints() {
        for choice in SyntaxThemeChoice::ALL {
            let (light, dark) = themes(choice);
            for name in CAPTURES.iter().filter(|n| !OPTIONAL.contains(n)) {
                assert!(light.get(name).is_some(), "{choice:?} {name}");
                assert!(dark.get(name).is_some(), "{choice:?} {name}");
            }
        }
    }

    #[test]
    fn both_modes_of_a_theme_color_the_same_captures() {
        let names = |theme: telaio_ui::SyntaxTheme| {
            theme.0.iter().map(|(name, _)| *name).collect::<Vec<_>>()
        };
        for choice in SyntaxThemeChoice::ALL {
            let (light, dark) = themes(choice);
            assert_eq!(names(light), names(dark), "{choice:?}");
        }
    }

    #[test]
    fn the_capture_names_are_the_ones_gpui_kit_knows() {
        // A name gpui-kit does not know would be dropped from the theme without an error.
        for choice in SyntaxThemeChoice::ALL {
            let (_, dark) = themes(choice);
            let entries = dark.0.iter().map(|(name, style)| {
                let value = serde_json::json!({ "color": style.color });
                ((*name).to_string(), value)
            });
            let json = serde_json::Value::Object(entries.collect());
            let parsed: gpui_kit::component::highlighter::SyntaxColors =
                serde_json::from_value(json).unwrap();
            for (name, _) in dark.0 {
                assert!(parsed.style(name).is_some(), "{choice:?} {name}");
            }
        }
    }

    #[test]
    fn ted_is_vs_code_with_the_indigo_for_its_blue() {
        let (vs_light, vs_dark) = themes(SyntaxThemeChoice::VsCode);
        let color = |theme: telaio_ui::SyntaxTheme, capture| theme.get(capture).map(|s| s.color);
        assert_eq!(color(LIGHT, "keyword"), Some("#4f57d8"));
        assert_eq!(color(DARK, "keyword"), Some("#8f95f7"));
        // What VS Code does not paint blue is the same.
        for capture in [
            "comment",
            "function",
            "string",
            "number",
            "type",
            CONTROL_CAPTURE,
        ] {
            assert_eq!(color(LIGHT, capture), color(vs_light, capture), "{capture}");
            assert_eq!(color(DARK, capture), color(vs_dark, capture), "{capture}");
        }
    }
}
