//! The line of a match (Find in files, Find usages), in its syntax colors and with the match tinted.

use std::ops::Range;

use gpui_kit::prelude::*;
use gpui_kit::*;
use telaio_editor::SyntaxColors;
use telaio_syntax::Highlight;
use telaio_ui::Palette;

/// The text of a match's line, in its syntax colors: the match tinted (strong when `strong`),
/// or, with a `replacement`, the old text struck through and the new one in green. `trim` leaves
/// the indentation out, for the rows of the list. `syntax` is the line's spans.
#[allow(clippy::too_many_arguments)]
pub fn match_text(
    text: &str,
    range: &Range<usize>,
    trim: bool,
    syntax: &[(Range<usize>, Highlight)],
    replacement: Option<&str>,
    strong: bool,
    colors: &SyntaxColors,
    palette: &Palette,
) -> AnyElement {
    let (shown, pieces) = pieces(text, range, trim, syntax, replacement);
    let highlights: Vec<_> = pieces
        .into_iter()
        .filter_map(|piece| {
            let color = piece.highlight.and_then(|highlight| colors.get(highlight));
            let style = match piece.part {
                Part::Plain => HighlightStyle {
                    color: Some(color?),
                    ..Default::default()
                },
                Part::Match => HighlightStyle {
                    color,
                    background_color: Some(if strong {
                        palette.accent.opacity(0.45)
                    } else {
                        palette.warning.opacity(0.24)
                    }),
                    ..Default::default()
                },
                Part::Old => HighlightStyle {
                    color: Some(palette.fg_subtle),
                    strikethrough: Some(StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(palette.fg_subtle),
                    }),
                    ..Default::default()
                },
                Part::New => HighlightStyle {
                    background_color: Some(palette.success.opacity(0.2)),
                    ..Default::default()
                },
            };
            Some((piece.range, style))
        })
        .collect();
    StyledText::new(shown)
        .with_highlights(highlights)
        .into_any_element()
}

/// What a piece of a drawn line is, besides its syntax color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part {
    Plain,
    /// The match.
    Match,
    /// The match that a replace takes out, struck through.
    Old,
    /// The text a replace puts in.
    New,
}

/// A piece of a line as drawn: its byte range in the drawn text, its syntax class and its part.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Piece {
    range: Range<usize>,
    highlight: Option<Highlight>,
    part: Part,
}

/// The line `text` as drawn, with the match at `range`: the indentation left out with `trim`,
/// and `replacement` put after the match when a replace shows. Returns the drawn text and its
/// pieces, in order and without gaps, where the syntax class or the part changes. `syntax`
/// holds sorted, non-overlapping byte ranges of `text`.
fn pieces(
    text: &str,
    range: &Range<usize>,
    trim: bool,
    syntax: &[(Range<usize>, Highlight)],
    replacement: Option<&str>,
) -> (String, Vec<Piece>) {
    let len = text.len();
    let indent = match trim {
        true => len - text.trim_start().len(),
        false => 0,
    };
    let start = range.start.min(len).max(indent);
    let end = range.end.clamp(start, len);
    let mut shown = String::with_capacity(len - indent + replacement.map_or(0, str::len));
    let mut pieces = Vec::new();
    // Adds `text[from..to]` cut where the syntax changes, as `part`.
    let add = |pieces: &mut Vec<Piece>, shown: &mut String, from: usize, to: usize, part: Part| {
        let mut at = from;
        for (span, highlight) in syntax {
            if span.end <= at || at >= to {
                continue;
            }
            if span.start >= to {
                break;
            }
            if span.start > at {
                push(pieces, shown, &text[at..span.start], None, part);
                at = span.start;
            }
            let until = span.end.min(to);
            push(pieces, shown, &text[at..until], Some(*highlight), part);
            at = until;
        }
        if at < to {
            push(pieces, shown, &text[at..to], None, part);
        }
    };
    add(&mut pieces, &mut shown, indent, start, Part::Plain);
    match replacement {
        Some(new) => {
            add(&mut pieces, &mut shown, start, end, Part::Old);
            push(&mut pieces, &mut shown, new, None, Part::New);
        }
        None => add(&mut pieces, &mut shown, start, end, Part::Match),
    }
    add(&mut pieces, &mut shown, end, len, Part::Plain);
    (shown, pieces)
}

/// Appends `text` to `shown` as one piece, joined to the last one when it is styled the same.
fn push(
    pieces: &mut Vec<Piece>,
    shown: &mut String,
    text: &str,
    highlight: Option<Highlight>,
    part: Part,
) {
    if text.is_empty() {
        return;
    }
    let from = shown.len();
    shown.push_str(text);
    match pieces.last_mut() {
        Some(last)
            if last.highlight == highlight && last.part == part && last.range.end == from =>
        {
            last.range.end = shown.len();
        }
        _ => pieces.push(Piece {
            range: from..shown.len(),
            highlight,
            part,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::{Highlight, Part, Piece, Range, pieces};
    use pretty_assertions::assert_eq;

    fn piece(range: Range<usize>, highlight: Option<Highlight>, part: Part) -> Piece {
        Piece {
            range,
            highlight,
            part,
        }
    }

    #[test]
    fn pieces_leave_the_indentation_out_and_keep_the_colors() {
        let syntax = [(4..6, Highlight::Keyword), (7..11, Highlight::Function)];
        let (shown, got) = pieces("    fn find()", &(7..11), true, &syntax, None);
        assert_eq!(shown, "fn find()");
        assert_eq!(
            got,
            vec![
                piece(0..2, Some(Highlight::Keyword), Part::Plain),
                piece(2..3, None, Part::Plain),
                piece(3..7, Some(Highlight::Function), Part::Match),
                piece(7..9, None, Part::Plain),
            ]
        );
    }

    #[test]
    fn pieces_of_a_replace_put_the_new_text_after_the_old() {
        let syntax = [(0..3, Highlight::Keyword), (4..12, Highlight::String)];
        let (shown, got) = pieces("let \"status\";", &(5..11), false, &syntax, Some("estado"));
        assert_eq!(shown, "let \"statusestado\";");
        assert_eq!(
            got,
            vec![
                piece(0..3, Some(Highlight::Keyword), Part::Plain),
                piece(3..4, None, Part::Plain),
                piece(4..5, Some(Highlight::String), Part::Plain),
                piece(5..11, Some(Highlight::String), Part::Old),
                piece(11..17, None, Part::New),
                piece(17..18, Some(Highlight::String), Part::Plain),
                piece(18..19, None, Part::Plain),
            ]
        );
    }
}
