//! The plain parts of go to definition (#168), tested without a window: which word Ctrl
//! underlines, and the Back and Forward history of the jumps (Alt+Left, Alt+Right).

use std::ops::Range;
use std::path::PathBuf;

/// The Java keywords and literals: never a link.
const JAVA_KEYWORDS: &[&str] = &[
    "abstract",
    "assert",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "const",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "false",
    "final",
    "finally",
    "float",
    "for",
    "goto",
    "if",
    "implements",
    "import",
    "instanceof",
    "int",
    "interface",
    "long",
    "native",
    "new",
    "null",
    "package",
    "permits",
    "private",
    "protected",
    "public",
    "record",
    "return",
    "sealed",
    "short",
    "static",
    "strictfp",
    "super",
    "switch",
    "synchronized",
    "this",
    "throw",
    "throws",
    "transient",
    "true",
    "try",
    "var",
    "void",
    "volatile",
    "while",
    "yield",
];

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// The identifier of `line` around byte `column`, as a byte range of the line. `None` on
/// anything else (spaces, punctuation, a number).
pub fn word_at(line: &str, column: usize) -> Option<Range<usize>> {
    let column = column.min(line.len());
    if !line.is_char_boundary(column) {
        return None;
    }
    let start = line[..column]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_word_char(*c))
        .last()
        .map_or(column, |(at, _)| at);
    let end = line[column..]
        .char_indices()
        .find(|(_, c)| !is_word_char(*c))
        .map_or(line.len(), |(at, _)| column + at);
    let word = &line[start..end];
    let first = word.chars().next()?;
    (!first.is_ascii_digit()).then_some(start..end)
}

/// Whether Ctrl should underline `word`: not a keyword, and either some definition has its name
/// (`known`) or it looks like a variable (lowercase first letter), which the index does not hold
/// but the file itself declares. A capitalized name that no definition has is a class of the JDK
/// or of a jar: nothing to go to.
pub fn is_link(word: &str, known: bool) -> bool {
    if JAVA_KEYWORDS.contains(&word) {
        return false;
    }
    known || word.starts_with(|c: char| c.is_lowercase() || c == '_')
}

/// A place in a file: where a jump left from or landed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Location {
    pub path: PathBuf,
    /// Byte offset of the cursor.
    pub offset: usize,
}

/// At most this many places are kept to go back to.
const MAX_HISTORY: usize = 100;

/// Back and Forward over the jumps, as in a browser: a new jump clears Forward.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct NavHistory {
    back: Vec<Location>,
    forward: Vec<Location>,
}

impl NavHistory {
    /// A jump leaves `from`.
    pub fn jumped(&mut self, from: Location) {
        if self.back.last() != Some(&from) {
            self.back.push(from);
        }
        if self.back.len() > MAX_HISTORY {
            self.back.remove(0);
        }
        self.forward.clear();
    }

    /// Where Back goes from `current`, which Forward then returns to.
    pub fn back(&mut self, current: Option<Location>) -> Option<Location> {
        let target = self.back.pop()?;
        self.forward.extend(current);
        Some(target)
    }

    /// Where Forward goes from `current`, which Back then returns to.
    pub fn forward(&mut self, current: Option<Location>) -> Option<Location> {
        let target = self.forward.pop()?;
        self.back.extend(current);
        Some(target)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn the_word_around_a_column() {
        let line = "    orders.save(order);";
        assert_eq!(word_at(line, 12), Some(11..15));
        assert_eq!(word_at(line, 11), Some(11..15));
        // At the end of a word, as a cursor after it.
        assert_eq!(word_at(line, 15), Some(11..15));
        assert_eq!(word_at(line, 2), None);
        assert_eq!(word_at("x = 42;", 5), None);
        assert_eq!(word_at("ñandú = 1", 2), Some(0..7));
        assert_eq!(word_at("$el", 1), Some(0..3));
    }

    #[test]
    fn links_skip_keywords_and_unknown_types() {
        assert!(is_link("save", false));
        assert!(is_link("OrderRepository", true));
        assert!(!is_link("String", false));
        assert!(!is_link("return", true));
    }

    fn at(path: &str, offset: usize) -> Location {
        Location {
            path: PathBuf::from(path),
            offset,
        }
    }

    #[test]
    fn back_and_forward() {
        let mut history = NavHistory::default();
        history.jumped(at("A.java", 10));
        history.jumped(at("B.java", 20));
        // Now in C.java.
        assert_eq!(history.back(Some(at("C.java", 5))), Some(at("B.java", 20)));
        assert_eq!(history.back(Some(at("B.java", 20))), Some(at("A.java", 10)));
        assert_eq!(history.back(Some(at("A.java", 10))), None);
        assert_eq!(
            history.forward(Some(at("A.java", 10))),
            Some(at("B.java", 20))
        );
        // A new jump clears Forward.
        history.jumped(at("B.java", 20));
        assert_eq!(history.forward(Some(at("D.java", 0))), None);
    }
}
