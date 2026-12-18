//! What an `.editorconfig` (#185) changes of a document, over the settings and the language
//! table: its indentation (over what was detected in the text), its ruler, the line ending and
//! the byte order mark of a file with no line break yet, and the cleanup on save. The width a tab
//! character is drawn with stays the one of Editor, as with the language table: `tab_width` only
//! gives the size of a level when `indent_size` does not.

use ted_workspace::{EditorConfig, EndOfLine, IndentStyle};
use telaio_text::{Indent, LineEnding};

/// The indentation the files ask for, `None` when they say nothing. `current` is the document's
/// own, for an `indent_size` without `indent_style`; `tab_size` the setting, for an
/// `indent_style = space` without a size.
pub fn indent(config: &EditorConfig, current: Indent, tab_size: usize) -> Option<Indent> {
    let columns = config
        .indent_columns()
        .map(|columns| columns.clamp(1, 16) as u8);
    match config.indent_style {
        Some(IndentStyle::Tab) => Some(Indent::Tabs),
        Some(IndentStyle::Space) => Some(Indent::Spaces(
            columns.unwrap_or(tab_size.clamp(1, 16) as u8),
        )),
        None => match (current, columns) {
            (Indent::Spaces(_), Some(columns)) => Some(Indent::Spaces(columns)),
            _ => None,
        },
    }
}

/// The line ending the files ask for.
pub fn line_ending(config: &EditorConfig) -> Option<LineEnding> {
    config.end_of_line.map(|ending| match ending {
        EndOfLine::Lf => LineEnding::Lf,
        EndOfLine::CrLf => LineEnding::CrLf,
    })
}

/// Whether a new file starts with a byte order mark: `utf-8-bom` yes, `utf-8` no. Other charsets
/// are not supported by ted and say nothing.
pub fn bom(config: &EditorConfig) -> Option<bool> {
    match config.charset.as_deref() {
        Some("utf-8-bom") => Some(true),
        Some("utf-8") => Some(false),
        _ => None,
    }
}

/// Whether saving trims the trailing whitespace and ends the file with a line break: the files'
/// say, else the settings.
pub fn cleanup(config: &EditorConfig, trim: bool, final_newline: bool) -> (bool, bool) {
    (
        config.trim_trailing_whitespace.unwrap_or(trim),
        config.insert_final_newline.unwrap_or(final_newline),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use ted_workspace::IndentSize;

    #[test]
    fn the_indentation_follows_the_style_and_the_size() {
        let mut config = EditorConfig::default();
        assert_eq!(indent(&config, Indent::Spaces(4), 4), None);
        config.indent_style = Some(IndentStyle::Tab);
        assert_eq!(indent(&config, Indent::Spaces(4), 4), Some(Indent::Tabs));
        config.indent_style = Some(IndentStyle::Space);
        assert_eq!(indent(&config, Indent::Tabs, 4), Some(Indent::Spaces(4)));
        config.indent_size = Some(IndentSize::Columns(2));
        assert_eq!(indent(&config, Indent::Tabs, 4), Some(Indent::Spaces(2)));
        config.indent_size = Some(IndentSize::Tab);
        config.tab_width = Some(8);
        assert_eq!(indent(&config, Indent::Tabs, 4), Some(Indent::Spaces(8)));
        // A size alone resizes spaces, and leaves tabs alone.
        config.indent_style = None;
        config.indent_size = Some(IndentSize::Columns(3));
        assert_eq!(
            indent(&config, Indent::Spaces(4), 4),
            Some(Indent::Spaces(3))
        );
        assert_eq!(indent(&config, Indent::Tabs, 4), None);
    }

    #[test]
    fn the_files_win_over_the_settings_on_save() {
        let mut config = EditorConfig::default();
        assert_eq!(cleanup(&config, true, false), (true, false));
        config.trim_trailing_whitespace = Some(false);
        config.insert_final_newline = Some(true);
        assert_eq!(cleanup(&config, true, false), (false, true));
        config.charset = Some("utf-8-bom".into());
        assert_eq!(bom(&config), Some(true));
        config.charset = Some("latin1".into());
        assert_eq!(bom(&config), None);
        config.end_of_line = Some(EndOfLine::CrLf);
        assert_eq!(line_ending(&config), Some(LineEnding::CrLf));
    }
}
