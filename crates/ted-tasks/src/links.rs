//! The addresses and the places of files in a line of output.

use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// `http://` or `https://`.
    Url(String),
    /// A file as it is written, with its line and column from 1.
    File {
        path: String,
        line: usize,
        column: Option<usize>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub range: Range<usize>,
    pub target: Target,
}

/// What cannot be in a path or an address, as programs write them.
fn separates(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '`' | '(' | ')' | '<' | '>' | '[' | ']' | '|'
        )
}

/// The links of `text`, in order: addresses, and files with a line (`src/a.ts:12:5`,
/// `src/a.ts(12,5)`, `src/A.java:[12,5]`). It does not look at the disk.
pub fn links(text: &str) -> Vec<Link> {
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(start) = text[at..].find(|c| !separates(c)).map(|skip| at + skip) {
        let end = text[start..]
            .find(separates)
            .map_or(text.len(), |len| start + len);
        at = end;
        let word = &text[start..end];
        if word.starts_with("http://") || word.starts_with("https://") {
            let word = word.trim_end_matches(['.', ',', ';', ':', '!', '?']);
            found.push(Link {
                range: start..start + word.len(),
                target: Target::Url(word.to_string()),
            });
        } else if let Some((path, line, column, len)) = place(word) {
            found.push(Link {
                range: start..start + len,
                target: Target::File {
                    path: path.to_string(),
                    line,
                    column,
                },
            });
        } else if is_file(word)
            && let Some((line, column, len)) = place_in_parentheses(&text[end..])
        {
            at = end + len;
            found.push(Link {
                range: start..at,
                target: Target::File {
                    path: word.to_string(),
                    line,
                    column,
                },
            });
        } else if let Some(path) = word.strip_suffix(':').filter(|path| is_file(path))
            && let Some((line, column, len)) = place_in_brackets(&text[end..])
        {
            at = end + len;
            found.push(Link {
                range: start..at,
                target: Target::File {
                    path: without_slash_before_drive(path).to_string(),
                    line,
                    column: Some(column),
                },
            });
        }
    }
    found
}

/// `src/a.ts:12:5` or `src/a.ts:12`, and maybe a `:` after it, with the length of all but that.
fn place(word: &str) -> Option<(&str, usize, Option<usize>, usize)> {
    let word = word.trim_end_matches([':', ',', '.', ';']);
    let (rest, last) = word.rsplit_once(':')?;
    let last = number(last)?;
    if let Some((path, line)) = rest.rsplit_once(':')
        && let Some(line) = number(line)
    {
        return is_file(path).then_some((path, line, Some(last), word.len()));
    }
    is_file(rest).then_some((rest, last, None, word.len()))
}

/// `(12,5)`, as TypeScript writes it.
fn place_in_parentheses(text: &str) -> Option<(usize, Option<usize>, usize)> {
    let inside = text.strip_prefix('(')?;
    let inside = &inside[..inside.find(')')?];
    let (line, column) = match inside.split_once(',') {
        Some((line, column)) => (line, Some(number(column)?)),
        None => (inside, None),
    };
    Some((number(line)?, column, inside.len() + 2))
}

/// `[12,5]`, as Maven writes it after the file and a `:`. It always has both.
fn place_in_brackets(text: &str) -> Option<(usize, usize, usize)> {
    let inside = text.strip_prefix('[')?;
    let inside = &inside[..inside.find(']')?];
    let (line, column) = inside.split_once(',')?;
    Some((number(line)?, number(column)?, inside.len() + 2))
}

/// `C:/shop/A.java` from `/C:/shop/A.java`, as Maven writes it on Windows.
fn without_slash_before_drive(path: &str) -> &str {
    match path.as_bytes() {
        [b'/', drive, b':', b'/', ..] if drive.is_ascii_alphabetic() => &path[1..],
        _ => path,
    }
}

fn number(text: &str) -> Option<usize> {
    let digits = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    digits
        .then(|| text.parse().ok())
        .flatten()
        .filter(|&number| number > 0)
}

/// Whether `path` ends in a name with an extension, which starts with a letter: not `12` nor
/// `127.0.0.1`. Or in a Makefile, which make names in its errors (`[Makefile:12: test] Error 1`).
fn is_file(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    if matches!(name, "Makefile" | "makefile" | "GNUmakefile") {
        return true;
    }
    name.rsplit_once('.').is_some_and(|(_, extension)| {
        extension.starts_with(|c: char| c.is_ascii_alphabetic())
            && extension.chars().all(char::is_alphanumeric)
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// Each link as its text and its target.
    fn found(text: &str) -> Vec<(&str, Target)> {
        links(text)
            .into_iter()
            .map(|link| (&text[link.range], link.target))
            .collect()
    }

    fn file(path: &str, line: usize, column: impl Into<Option<usize>>) -> Target {
        Target::File {
            path: path.into(),
            line,
            column: column.into(),
        }
    }

    #[test]
    fn files() {
        assert_eq!(
            found("  at f (src/a b/c.ts:3:4) ./x/y.test.ts:12: bad"),
            [
                ("b/c.ts:3:4", file("b/c.ts", 3, 4)),
                ("./x/y.test.ts:12", file("./x/y.test.ts", 12, None)),
            ]
        );
        assert_eq!(
            found("src/main.ts(7,12): error TS2322"),
            [("src/main.ts(7,12)", file("src/main.ts", 7, 12))]
        );
        assert_eq!(
            found(r"C:\p\a.js:9:1"),
            [(r"C:\p\a.js:9:1", file(r"C:\p\a.js", 9, 1))]
        );
    }

    #[test]
    fn makefiles() {
        assert_eq!(
            found("make: *** [Makefile:12: test] Error 1"),
            [("Makefile:12", file("Makefile", 12, None))]
        );
        assert_eq!(
            found("lib/makefile:3: *** missing separator.  Stop."),
            [("lib/makefile:3", file("lib/makefile", 3, None))]
        );
        assert_eq!(found("test:12: Makefile: 3"), []);
    }

    #[test]
    fn files_as_maven_writes_them() {
        assert_eq!(
            found("[ERROR] /shop/src/main/java/App.java:[12,5] cannot find symbol"),
            [(
                "/shop/src/main/java/App.java:[12,5]",
                file("/shop/src/main/java/App.java", 12, 5)
            )]
        );
        assert_eq!(
            found("[WARNING] /C:/shop/App.kt:[3,14] x"),
            [("/C:/shop/App.kt:[3,14]", file("C:/shop/App.kt", 3, 14))]
        );
    }

    #[test]
    fn addresses() {
        let url = |text: &str| Target::Url(text.into());
        assert_eq!(
            found("Local: http://localhost:5173/, see <https://a.b/c?d=1>."),
            [
                ("http://localhost:5173/", url("http://localhost:5173/")),
                ("https://a.b/c?d=1", url("https://a.b/c?d=1")),
            ]
        );
    }

    #[test]
    fn what_is_not_a_link() {
        for text in [
            "12:30:45 ready",
            "localhost:3000 127.0.0.1:80",
            "src/a.ts (12 tests)",
            "a.ts:0 a.ts:x :3 ::",
            "file.ts",
            "[12,5]",
            "done: [12,5] App.java: [12,5]",
            "App.java:[12] App.java:[x,5] App.java:[-1,-1] App.java:[12,5",
            "",
        ] {
            assert_eq!(found(text), [], "{text}");
        }
    }
}
