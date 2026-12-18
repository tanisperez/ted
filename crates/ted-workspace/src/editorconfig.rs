//! Finding and creating the `.editorconfig` file that applies to a document (#119), and reading
//! what the `.editorconfig` files above a file say of it (#185), as the EditorConfig
//! specification does: every file from the file's folder up to the filesystem root, or to the one
//! with `root = true`, the nearer ones winning, and in each file the later sections winning. The
//! globs are the specification's: `*`, `**`, `?`, `[abc]`, `[!abc]`, `{a,b}` and `{1..9}`; one
//! without a `/` matches the file's name in any folder.

use std::io;
use std::path::{Path, PathBuf};

/// The file's name.
pub const EDITORCONFIG: &str = ".editorconfig";

/// The nearest `.editorconfig` from `dir` up to `stop` (included), or to the filesystem root when
/// `stop` is `None` or not above `dir`.
pub fn find_editorconfig(dir: &Path, stop: Option<&Path>) -> Option<PathBuf> {
    let stop = stop.filter(|stop| dir.starts_with(stop));
    let mut current = Some(dir);
    while let Some(folder) = current {
        let candidate = folder.join(EDITORCONFIG);
        if candidate.is_file() {
            return Some(candidate);
        }
        if stop == Some(folder) {
            break;
        }
        current = folder.parent();
    }
    None
}

/// Creates `dir/.editorconfig` with `content`, never replacing one that exists. Returns its path.
pub fn create_editorconfig(dir: &Path, content: &str) -> io::Result<PathBuf> {
    use std::io::Write;
    let path = dir.join(EDITORCONFIG);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    file.write_all(content.as_bytes())?;
    Ok(path)
}

/// How a file indents, from `indent_style`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndentStyle {
    Tab,
    Space,
}

/// `indent_size`: a number of columns, or `tab` for the tab width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndentSize {
    Columns(usize),
    Tab,
}

/// `end_of_line`. `cr` alone is not supported by ted and is left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndOfLine {
    Lf,
    CrLf,
}

/// What the `.editorconfig` files say of one file. `None` where nothing applies (or `unset`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EditorConfig {
    pub indent_style: Option<IndentStyle>,
    pub indent_size: Option<IndentSize>,
    pub tab_width: Option<usize>,
    pub end_of_line: Option<EndOfLine>,
    /// `charset`, lowercase (`utf-8`, `utf-8-bom`, `latin1`, ...).
    pub charset: Option<String>,
    pub trim_trailing_whitespace: Option<bool>,
    pub insert_final_newline: Option<bool>,
    /// `max_line_length`: `Some(0)` for `off`.
    pub max_line_length: Option<usize>,
}

impl EditorConfig {
    /// Whether nothing applies.
    pub fn is_empty(&self) -> bool {
        *self == EditorConfig::default()
    }

    /// Sets `key` to `value` (both lowercase), `unset` clearing it. Unknown keys and values are
    /// ignored.
    fn set(&mut self, key: &str, value: &str) {
        let unset = value == "unset";
        let number = || value.parse::<usize>().ok().filter(|n| *n > 0);
        let flag = || match value {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        };
        match key {
            "indent_style" => {
                self.indent_style = match value {
                    "tab" => Some(IndentStyle::Tab),
                    "space" => Some(IndentStyle::Space),
                    _ if unset => None,
                    _ => return,
                }
            }
            "indent_size" => {
                self.indent_size = match value {
                    "tab" => Some(IndentSize::Tab),
                    _ if unset => None,
                    _ => match number() {
                        Some(columns) => Some(IndentSize::Columns(columns)),
                        None => return,
                    },
                }
            }
            "tab_width" => {
                self.tab_width = match number() {
                    Some(width) => Some(width),
                    None if unset => None,
                    None => return,
                }
            }
            "end_of_line" => {
                self.end_of_line = match value {
                    "lf" => Some(EndOfLine::Lf),
                    "crlf" => Some(EndOfLine::CrLf),
                    _ if unset => None,
                    _ => return,
                }
            }
            "charset" => self.charset = (!unset).then(|| value.to_string()),
            "trim_trailing_whitespace" => {
                self.trim_trailing_whitespace = match flag() {
                    Some(on) => Some(on),
                    None if unset => None,
                    None => return,
                }
            }
            "insert_final_newline" => {
                self.insert_final_newline = match flag() {
                    Some(on) => Some(on),
                    None if unset => None,
                    None => return,
                }
            }
            "max_line_length" => {
                self.max_line_length = match value {
                    "off" => Some(0),
                    _ if unset => None,
                    _ => match number() {
                        Some(length) => Some(length),
                        None => return,
                    },
                }
            }
            _ => {}
        }
    }

    /// The columns of one level of indentation, when the files say: `indent_size`, or
    /// `tab_width` for `tab` or alone.
    pub fn indent_columns(&self) -> Option<usize> {
        match self.indent_size {
            Some(IndentSize::Columns(columns)) => Some(columns),
            Some(IndentSize::Tab) | None => self.tab_width,
        }
    }
}

/// What the `.editorconfig` files above `path` say of it. Blocking: reads one small file per
/// folder up to the root, so call it where the file itself is read.
pub fn editorconfig_for(path: &Path) -> EditorConfig {
    // The files from the root down, so the nearer ones are applied last.
    let mut files = Vec::new();
    let mut folder = path.parent();
    while let Some(dir) = folder {
        if let Ok(text) = std::fs::read_to_string(dir.join(EDITORCONFIG)) {
            let file = parse(&text);
            let root = file.root;
            files.push((dir.to_path_buf(), file));
            if root {
                break;
            }
        }
        folder = dir.parent();
    }
    let mut config = EditorConfig::default();
    for (dir, file) in files.iter().rev() {
        let Ok(relative) = path.strip_prefix(dir) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        for (glob, pairs) in &file.sections {
            if glob_matches(glob, &relative) {
                for (key, value) in pairs {
                    config.set(key, value);
                }
            }
        }
    }
    config
}

/// One `.editorconfig` file read: whether it is the root, and its sections in order.
struct ConfigFile {
    root: bool,
    sections: Vec<(String, Vec<(String, String)>)>,
}

/// Reads an `.editorconfig` text: `[glob]` headers, `key = value` pairs (lowercased), comments
/// from `#` or `;` at the start of a line. Pairs before the first header only say `root`.
fn parse(text: &str) -> ConfigFile {
    let mut file = ConfigFile {
        root: false,
        sections: Vec::new(),
    };
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(glob) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            file.sections.push((glob.to_string(), Vec::new()));
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim().to_lowercase(), value.trim().to_lowercase());
        match file.sections.last_mut() {
            Some((_, pairs)) => pairs.push((key, value)),
            None if key == "root" => file.root = value == "true",
            None => {}
        }
    }
    file
}

/// One piece of a glob.
#[derive(Debug, Clone)]
enum Token {
    Char(char),
    /// `?`: one character but `/`.
    One,
    /// `*`: any characters but `/`.
    Star,
    /// `**`: any characters.
    Globstar,
    /// `[...]`: one character of the ranges, or not of them.
    Class(Vec<(char, char)>, bool),
    /// `{3..12}`: a whole number in the range.
    Number(i64, i64),
    /// `{a,b}`: one of the alternatives.
    Either(Vec<Vec<Token>>),
}

/// Whether `glob` (a section's header) matches `relative`, the file's path from the folder of the
/// `.editorconfig`, with `/` between folders.
fn glob_matches(glob: &str, relative: &str) -> bool {
    let anchored = match glob.strip_prefix('/') {
        Some(rest) => rest.to_string(),
        None if glob.contains('/') => glob.to_string(),
        None => format!("**/{glob}"),
    };
    let chars: Vec<char> = anchored.chars().collect();
    let (tokens, _) = tokenize(&chars, 0, false);
    let text: Vec<char> = relative.chars().collect();
    matches(&tokens, &text)
}

/// The tokens of `chars` from `at`, up to the end or, `inside` braces, up to a `,` or `}` at this
/// level. Returns them and where they stopped.
fn tokenize(chars: &[char], mut at: usize, inside: bool) -> (Vec<Token>, usize) {
    let mut tokens = Vec::new();
    while let Some(&ch) = chars.get(at) {
        match ch {
            ',' | '}' if inside => return (tokens, at),
            '\\' => {
                at += 1;
                if let Some(&escaped) = chars.get(at) {
                    tokens.push(Token::Char(escaped));
                }
                at += 1;
            }
            '?' => {
                tokens.push(Token::One);
                at += 1;
            }
            '*' => {
                if chars.get(at + 1) == Some(&'*') {
                    // `**/` also matches no folder at all.
                    if chars.get(at + 2) == Some(&'/') {
                        let optional = vec![Token::Globstar, Token::Char('/')];
                        tokens.push(Token::Either(vec![optional, Vec::new()]));
                        at += 3;
                    } else {
                        tokens.push(Token::Globstar);
                        at += 2;
                    }
                } else {
                    tokens.push(Token::Star);
                    at += 1;
                }
            }
            '[' => match class(chars, at + 1) {
                Some((token, next)) => {
                    tokens.push(token);
                    at = next;
                }
                None => {
                    tokens.push(Token::Char('['));
                    at += 1;
                }
            },
            '{' => match braces(chars, at + 1) {
                Some((token, next)) => {
                    tokens.push(token);
                    at = next;
                }
                None => {
                    tokens.push(Token::Char('{'));
                    at += 1;
                }
            },
            _ => {
                tokens.push(Token::Char(ch));
                at += 1;
            }
        }
    }
    (tokens, at)
}

/// A `[...]` from just after its `[`: the token and where it ends, `None` without a `]`.
fn class(chars: &[char], start: usize) -> Option<(Token, usize)> {
    let mut at = start;
    let negated = matches!(chars.get(at), Some('!') | Some('^'));
    if negated {
        at += 1;
    }
    let mut ranges = Vec::new();
    let mut first = true;
    while let Some(&ch) = chars.get(at) {
        if ch == ']' && !first {
            return Some((Token::Class(ranges, negated), at + 1));
        }
        first = false;
        if chars.get(at + 1) == Some(&'-')
            && let Some(&end) = chars.get(at + 2)
            && end != ']'
        {
            ranges.push((ch, end));
            at += 3;
        } else {
            ranges.push((ch, ch));
            at += 1;
        }
    }
    None
}

/// A `{...}` from just after its `{`: a number range or alternatives, and where it ends. `None`
/// without a closing `}`.
fn braces(chars: &[char], start: usize) -> Option<(Token, usize)> {
    let close = (start..chars.len()).find(|&at| chars[at] == '}')?;
    let inner: String = chars[start..close].iter().collect();
    if let Some((low, high)) = inner.split_once("..")
        && let (Ok(low), Ok(high)) = (low.parse::<i64>(), high.parse::<i64>())
    {
        return Some((Token::Number(low.min(high), low.max(high)), close + 1));
    }
    let mut options = Vec::new();
    let mut at = start;
    loop {
        let (tokens, next) = tokenize(chars, at, true);
        options.push(tokens);
        match chars.get(next) {
            Some(',') => at = next + 1,
            Some('}') => return Some((Token::Either(options), next + 1)),
            _ => return None,
        }
    }
}

/// Whether `tokens` match all of `text`.
fn matches(tokens: &[Token], text: &[char]) -> bool {
    let Some((first, rest)) = tokens.split_first() else {
        return text.is_empty();
    };
    match first {
        Token::Char(ch) => text.first() == Some(ch) && matches(rest, &text[1..]),
        Token::One => text.first().is_some_and(|ch| *ch != '/') && matches(rest, &text[1..]),
        Token::Star => {
            for end in 0..=text.len() {
                if matches(rest, &text[end..]) {
                    return true;
                }
                if text.get(end) == Some(&'/') {
                    break;
                }
            }
            false
        }
        Token::Globstar => (0..=text.len()).any(|end| matches(rest, &text[end..])),
        Token::Class(ranges, negated) => {
            text.first().is_some_and(|ch| {
                let inside = ranges.iter().any(|(low, high)| low <= ch && ch <= high);
                inside != *negated && *ch != '/'
            }) && matches(rest, &text[1..])
        }
        Token::Number(low, high) => {
            let sign = usize::from(text.first() == Some(&'-'));
            let digits = text[sign..]
                .iter()
                .take_while(|ch| ch.is_ascii_digit())
                .count();
            (1..=digits).any(|count| {
                let number: String = text[..sign + count].iter().collect();
                number
                    .parse::<i64>()
                    .is_ok_and(|number| *low <= number && number <= *high)
                    && matches(rest, &text[sign + count..])
            })
        }
        Token::Either(options) => options.iter().any(|option| {
            let mut joined = option.clone();
            joined.extend_from_slice(rest);
            matches(&joined, text)
        }),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn finds_the_nearest_up_to_the_stop() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let deep = root.join("a").join("b");
        fs::create_dir_all(&deep).unwrap();
        assert_eq!(find_editorconfig(&deep, Some(root)), None);
        fs::write(root.join(EDITORCONFIG), "root = true\n").unwrap();
        assert_eq!(
            find_editorconfig(&deep, Some(root)),
            Some(root.join(EDITORCONFIG))
        );
        fs::write(root.join("a").join(EDITORCONFIG), "").unwrap();
        assert_eq!(
            find_editorconfig(&deep, Some(root)),
            Some(root.join("a").join(EDITORCONFIG))
        );
        // Not past the stop.
        assert_eq!(find_editorconfig(&deep, Some(&deep)), None);
    }

    #[test]
    fn creates_once() {
        let tmp = tempfile::tempdir().unwrap();
        let path = create_editorconfig(tmp.path(), "root = true\n").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "root = true\n");
        assert!(create_editorconfig(tmp.path(), "x").is_err());
    }

    #[test]
    fn globs_follow_the_specification() {
        let yes = |glob: &str, path: &str| assert!(glob_matches(glob, path), "{glob} {path}");
        let no = |glob: &str, path: &str| assert!(!glob_matches(glob, path), "{glob} {path}");
        yes("*", "a.rs");
        yes("*", "src/deep/a.rs");
        yes("*.rs", "src/a.rs");
        no("*.rs", "src/a.rsx");
        yes("*.{js,ts}", "web/app.ts");
        no("*.{js,ts}", "web/app.tsx");
        yes("Makefile", "sub/Makefile");
        yes("/Makefile", "Makefile");
        no("/Makefile", "sub/Makefile");
        yes("src/*.rs", "src/a.rs");
        no("src/*.rs", "src/deep/a.rs");
        yes("src/**.rs", "src/deep/a.rs");
        yes("src/**/a.rs", "src/a.rs");
        yes("file[0-9].txt", "file7.txt");
        no("file[!0-9].txt", "file7.txt");
        yes("file?.txt", "fileA.txt");
        yes("v{1..3}.md", "v2.md");
        no("v{1..3}.md", "v12.md");
        yes("{package.json,.travis.yml}", ".travis.yml");
        yes("\\*.md", "*.md");
        no("\\*.md", "a.md");
    }

    #[test]
    fn nearer_files_and_later_sections_win_up_to_the_root() {
        let tmp = tempfile::tempdir().unwrap();
        let top = tmp.path();
        let project = top.join("project");
        let src = project.join("src");
        fs::create_dir_all(&src).unwrap();
        // Above the root: never read.
        fs::write(top.join(EDITORCONFIG), "[*]\nmax_line_length = 80\n").unwrap();
        fs::write(
            project.join(EDITORCONFIG),
            "# Top\nroot = true\n\n[*]\nindent_style = space\nindent_size = 4\n\
             end_of_line = LF\ninsert_final_newline = true\n\n[*.rs]\nindent_size = 2\n\
             [Makefile]\nindent_style = tab\n",
        )
        .unwrap();
        fs::write(
            src.join(EDITORCONFIG),
            "[*.rs]\ntrim_trailing_whitespace = true\nindent_size = unset\ntab_width = 8\n",
        )
        .unwrap();
        let config = editorconfig_for(&src.join("main.rs"));
        assert_eq!(config.indent_style, Some(IndentStyle::Space));
        assert_eq!(config.indent_size, None);
        assert_eq!(config.indent_columns(), Some(8));
        assert_eq!(config.end_of_line, Some(EndOfLine::Lf));
        assert_eq!(config.trim_trailing_whitespace, Some(true));
        assert_eq!(config.insert_final_newline, Some(true));
        assert_eq!(config.max_line_length, None);
        let make = editorconfig_for(&project.join("Makefile"));
        assert_eq!(make.indent_style, Some(IndentStyle::Tab));
        assert_eq!(make.indent_columns(), Some(4));
        assert!(editorconfig_for(&top.join("alone.txt")).max_line_length == Some(80));
    }

    #[test]
    fn values_that_are_not_understood_are_ignored() {
        let mut config = EditorConfig::default();
        config.set("indent_size", "0");
        config.set("end_of_line", "cr");
        config.set("max_line_length", "off");
        config.set("charset", "utf-8-bom");
        config.set("no_such_key", "1");
        assert_eq!(config.indent_size, None);
        assert_eq!(config.end_of_line, None);
        assert_eq!(config.max_line_length, Some(0));
        assert_eq!(config.charset.as_deref(), Some("utf-8-bom"));
    }
}
