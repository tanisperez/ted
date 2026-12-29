//! A tree-sitter grammar inside the plugin, for a language ted has no grammar for.

use std::cmp::Reverse;
use std::ops::Range;

use tree_sitter::{
    InputEdit, Language, LanguageError, Parser, Point, Query, QueryCursor, QueryError,
    StreamingIterator, Tree,
};

use crate::{Analysis, Color};

/// A tree-sitter grammar and the query with its colors, the `highlights.scm` of most grammars. The
/// plugin keeps it: it only reads again what has changed since the last text.
///
/// ```ignore
/// #[derive(Default)]
/// struct Go(Option<Grammar>);
///
/// impl Plugin for Go {
///     fn analyze(&mut self, document: &Document, _ted: &Ted) -> Analysis {
///         let grammar = self.0.get_or_insert_with(|| {
///             Grammar::new(tree_sitter_go::LANGUAGE, tree_sitter_go::HIGHLIGHTS_QUERY)
///                 .expect("the grammar and its query go together")
///         });
///         grammar.highlight(document.text)
///     }
/// }
/// ```
pub struct Grammar {
    parser: Parser,
    query: Query,
    /// The color of each capture of the query.
    colors: Vec<Option<Color>>,
    /// Which pattern of the query wins over the same piece of text: the highest one.
    ranks: Vec<usize>,
    last: Option<(Tree, String)>,
}

/// Why a grammar cannot be used.
#[derive(Debug)]
pub enum GrammarError {
    /// It is for another version of tree-sitter.
    Language(LanguageError),
    /// The query is not one of this grammar.
    Query(QueryError),
}

impl std::fmt::Display for GrammarError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GrammarError::Language(error) => error.fmt(f),
            GrammarError::Query(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for GrammarError {}

impl Grammar {
    /// The `LANGUAGE` of the crate of a grammar, and its query.
    pub fn new(language: impl Into<Language>, highlights: &str) -> Result<Self, GrammarError> {
        let language = language.into();
        let mut parser = Parser::new();
        (parser.set_language(&language)).map_err(GrammarError::Language)?;
        let query = Query::new(&language, highlights).map_err(GrammarError::Query)?;
        let colors = query.capture_names().iter().map(|name| color(name));
        // Some queries have the general patterns first and others last, so the ones that say more
        // win, and then the later one.
        let count = query.pattern_count();
        let ranks = (0..count).map(|pattern| {
            let (start, end) = (
                query.start_byte_for_pattern(pattern),
                query.end_byte_for_pattern(pattern),
            );
            let general = is_general(highlights.get(start..end).unwrap_or_default());
            if general { pattern } else { count + pattern }
        });
        Ok(Self {
            ranks: ranks.collect(),
            colors: colors.collect(),
            parser,
            query,
            last: None,
        })
    }

    /// The tree of `text`, for what the plugin wants to find in it.
    pub fn parse(&mut self, text: &str) -> Option<&Tree> {
        let last = self.last.take().map(|(mut tree, before)| {
            if let Some(edit) = edit_between(&before, text) {
                tree.edit(&edit);
            }
            tree
        });
        let tree = self.parser.parse(text, last.as_ref())?;
        let (tree, _) = self.last.insert((tree, text.to_string()));
        Some(tree)
    }

    /// The colors of `text`. The plugin can add links and problems to them.
    pub fn highlight(&mut self, text: &str) -> Analysis {
        self.parse(text);
        let mut analysis = Analysis::default();
        let Some((tree, _)) = &self.last else {
            return analysis;
        };
        let mut cursor = QueryCursor::new();
        let mut captures = cursor.captures(&self.query, tree.root_node(), text.as_bytes());
        let mut found = Vec::new();
        while let Some((matched, index)) = captures.next() {
            let capture = matched.captures()[*index];
            if let Some(color) = self.colors[capture.index as usize] {
                let range = capture.node.byte_range();
                if !range.is_empty() {
                    found.push((range, self.ranks[matched.pattern_index], color));
                }
            }
        }
        paint(found, |range, color| analysis.color(range, color));
        analysis
    }
}

/// The color of a capture by its name, as `function.method`. The first part says it, but for a few.
fn color(name: &str) -> Option<Color> {
    Some(match name {
        "constant.builtin.boolean" => Color::Boolean,
        "variable.builtin" => Color::BuiltinVariable,
        "variable.member" | "string.special.key" => Color::Property,
        name if name.starts_with("keyword.control") => Color::Control,
        name => match name.split('.').next()? {
            "comment" => Color::Comment,
            "keyword" => Color::Keyword,
            "conditional" | "repeat" | "exception" => Color::Control,
            "function" | "method" => Color::Function,
            "property" | "field" => Color::Property,
            "attribute" => Color::Attribute,
            "string" | "escape" | "character" => Color::String,
            "number" | "float" => Color::Number,
            "type" | "constructor" => Color::Type,
            "boolean" => Color::Boolean,
            "constant" => Color::Constant,
            "tag" => Color::Tag,
            "variable" | "parameter" => Color::Variable,
            _ => return None,
        },
    })
}

/// Whether a pattern of a query is only about the kind of a node, as `(string) @string`, with
/// nothing of what is around it nor of its text.
fn is_general(pattern: &str) -> bool {
    let (mut depth, mut deepest) = (0u32, 0);
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ';' => while chars.next().is_some_and(|c| c != '\n') {},
            '"' => {
                while let Some(c) = chars.next().filter(|c| *c != '"') {
                    if c == '\\' {
                        chars.next();
                    }
                }
            }
            _ => {}
        }
        deepest = depth.max(deepest);
    }
    deepest < 2
}

/// Paints each piece with the innermost of the colors over it: `(range, rank, color)`, where the
/// ranges are apart or one inside of the other. For the same range the highest rank wins.
fn paint(mut found: Vec<(Range<usize>, usize, Color)>, mut color: impl FnMut(Range<usize>, Color)) {
    found.sort_by_key(|(range, rank, _)| (range.start, Reverse(range.end), *rank));
    let mut open: Vec<(usize, Color)> = Vec::new();
    let mut at = 0;
    let mut close = |open: &mut Vec<(usize, Color)>, at: &mut usize, until: usize| {
        while let Some((end, painted)) = open.pop_if(|(end, _)| *end <= until) {
            color(*at..end.max(*at), painted);
            *at = end.max(*at);
        }
        if let Some((_, painted)) = open.last()
            && *at < until
        {
            color(*at..until, *painted);
        }
        *at = until;
    };
    for (range, _, painted) in found {
        close(&mut open, &mut at, range.start);
        open.push((range.end, painted));
    }
    close(&mut open, &mut at, usize::MAX);
}

/// What changed from `before` to `after`, as one edit. `None` if they are the same.
fn edit_between(before: &str, after: &str) -> Option<InputEdit> {
    if before == after {
        return None;
    }
    let same = |a: &u8, b: &u8| a == b;
    let count =
        |pairs: &mut dyn Iterator<Item = (u8, u8)>| pairs.take_while(|(a, b)| same(a, b)).count();
    let mut start = count(&mut before.bytes().zip(after.bytes()));
    while !before.is_char_boundary(start) || !after.is_char_boundary(start) {
        start -= 1;
    }
    let (old, new) = (&before[start..], &after[start..]);
    let mut end = count(&mut old.bytes().rev().zip(new.bytes().rev()));
    while !old.is_char_boundary(old.len() - end) || !new.is_char_boundary(new.len() - end) {
        end -= 1;
    }
    let (old_end, new_end) = (before.len() - end, after.len() - end);
    Some(InputEdit {
        start_byte: start,
        old_end_byte: old_end,
        new_end_byte: new_end,
        start_position: point(before, start),
        old_end_position: point(before, old_end),
        new_end_position: point(after, new_end),
    })
}

fn point(text: &str, offset: usize) -> Point {
    let before = &text.as_bytes()[..offset];
    let row = before.iter().filter(|&&byte| byte == b'\n').count();
    let line = before.iter().rposition(|&byte| byte == b'\n');
    Point::new(row, offset - line.map_or(0, |at| at + 1))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn json() -> Grammar {
        Grammar::new(
            tree_sitter_json::LANGUAGE,
            tree_sitter_json::HIGHLIGHTS_QUERY,
        )
        .unwrap()
    }

    #[test]
    fn colors_of_a_grammar() {
        let text = r#"{"a": [1, "b\n"]} // c"#;
        let analysis = json().highlight(text);
        let colors: Vec<_> = (analysis.colors.into_iter())
            .map(|(range, color)| (&text[range], color))
            .collect();
        assert_eq!(
            colors,
            [
                ("\"a\"", Color::Property),
                ("1", Color::Number),
                ("\"b", Color::String),
                ("\\n", Color::String),
                ("\"", Color::String),
                ("// c", Color::Comment),
            ]
        );
    }

    #[test]
    fn the_next_text_gives_the_same_as_from_nothing() {
        let texts = [
            "{\"a\": 1}",
            "{\"añ\": 1,\n \"b\": [true]}",
            "{\"aé\": 1,\n \"b\": [true]}",
            "{\"aé\": 1,\n \"b\": [true]}",
            "[]",
            "",
            "[[1, 2], \"x\"]",
        ];
        let mut grammar = json();
        for text in texts {
            assert_eq!(grammar.highlight(text), json().highlight(text), "{text}");
        }
    }

    #[test]
    fn general_patterns() {
        for general in [
            "(string) @string",
            "[\"(\" \")\" (a)] @b ; ((c))",
            "\"\\\"((\" @a",
        ] {
            assert!(is_general(general), "{general}");
        }
        for other in ["(pair key: (_) @a)", "((a) @b (#eq? @b \"c\"))"] {
            assert!(!is_general(other), "{other}");
        }
    }

    #[test]
    fn the_innermost_color_wins() {
        let found = vec![
            (0..10, 0, Color::String),
            (2..4, 1, Color::Number),
            (2..4, 2, Color::Type),
            (4..5, 0, Color::Tag),
            (12..14, 0, Color::Comment),
        ];
        let mut painted = Vec::new();
        paint(found, |range, color| {
            if !range.is_empty() {
                painted.push((range, color));
            }
        });
        assert_eq!(
            painted,
            [
                (0..2, Color::String),
                (2..4, Color::Type),
                (4..5, Color::Tag),
                (5..10, Color::String),
                (12..14, Color::Comment),
            ]
        );
    }

    #[test]
    fn a_query_of_another_grammar() {
        let wrong = Grammar::new(tree_sitter_json::LANGUAGE, "(function) @function");
        assert!(matches!(wrong, Err(GrammarError::Query(_))));
    }
}
