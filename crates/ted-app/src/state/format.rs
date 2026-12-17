//! Format the file (#120): the formatter of each language, an external program that reads the
//! text on its standard input and writes it formatted on its standard output. ted brings none.
//! Plain Rust, tested without a window: the table of formatters, splitting a command, looking for
//! its program on the `PATH`, running it, and turning its output into the edits of one undo step.
//!
//! ```toml
//! [features.format]
//! enabled = true
//! on_save = false
//!
//! [features.format.commands]
//! rust = "rustfmt --edition 2024 --emit stdout"
//! javascript = "prettier --stdin-filepath {file}"
//! ```

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use telaio_syntax::Language;
use telaio_text::Edit;

/// A row of the formatters table: one or more languages of telaio-syntax that share a formatter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormatLanguage {
    Rust,
    /// JavaScript, TypeScript, JSON and CSS: prettier.
    Web,
    Python,
    Xml,
    Shell,
    Java,
    Kotlin,
    Toml,
    Yaml,
    Markdown,
    Html,
}

impl FormatLanguage {
    /// In the order the table and the Add language menu list them.
    pub const ALL: [FormatLanguage; 11] = [
        FormatLanguage::Rust,
        FormatLanguage::Web,
        FormatLanguage::Python,
        FormatLanguage::Xml,
        FormatLanguage::Shell,
        FormatLanguage::Html,
        FormatLanguage::Java,
        FormatLanguage::Kotlin,
        FormatLanguage::Markdown,
        FormatLanguage::Toml,
        FormatLanguage::Yaml,
    ];

    /// The rows the table starts with (design `ted 1.5.0`).
    pub const DEFAULTS: [FormatLanguage; 5] = [
        FormatLanguage::Rust,
        FormatLanguage::Web,
        FormatLanguage::Python,
        FormatLanguage::Xml,
        FormatLanguage::Shell,
    ];

    /// Its key in `[features.format.commands]`.
    pub fn key(self) -> &'static str {
        match self {
            FormatLanguage::Rust => "rust",
            FormatLanguage::Web => "javascript",
            FormatLanguage::Python => "python",
            FormatLanguage::Xml => "xml",
            FormatLanguage::Shell => "shell",
            FormatLanguage::Java => "java",
            FormatLanguage::Kotlin => "kotlin",
            FormatLanguage::Toml => "toml",
            FormatLanguage::Yaml => "yaml",
            FormatLanguage::Markdown => "markdown",
            FormatLanguage::Html => "html",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            FormatLanguage::Rust => "Rust",
            FormatLanguage::Web => "JS, TS, JSON, CSS",
            FormatLanguage::Python => "Python",
            FormatLanguage::Xml => "XML, Maven POM",
            FormatLanguage::Shell => "Shell",
            FormatLanguage::Java => "Java",
            FormatLanguage::Kotlin => "Kotlin",
            FormatLanguage::Toml => "TOML",
            FormatLanguage::Yaml => "YAML",
            FormatLanguage::Markdown => "Markdown",
            FormatLanguage::Html => "HTML",
        }
    }

    /// The languages of telaio-syntax it formats.
    pub fn languages(self) -> &'static [Language] {
        match self {
            FormatLanguage::Rust => &[Language::Rust],
            FormatLanguage::Web => &[
                Language::JavaScript,
                Language::TypeScript,
                Language::Tsx,
                Language::Json,
                Language::Css,
            ],
            FormatLanguage::Python => &[Language::Python],
            FormatLanguage::Xml => &[Language::Xml],
            FormatLanguage::Shell => &[Language::Shell],
            FormatLanguage::Java => &[Language::Java],
            FormatLanguage::Kotlin => &[Language::Kotlin],
            FormatLanguage::Toml => &[Language::Toml],
            FormatLanguage::Yaml => &[Language::Yaml],
            FormatLanguage::Markdown => &[Language::Markdown],
            FormatLanguage::Html => &[Language::Html],
        }
    }

    /// The row a file of `language` belongs to.
    pub fn of(language: Language) -> Option<FormatLanguage> {
        FormatLanguage::ALL
            .into_iter()
            .find(|row| row.languages().contains(&language))
    }

    /// The command a new row starts with: the usual formatter of the language.
    pub fn default_command(self) -> &'static str {
        match self {
            FormatLanguage::Rust => "rustfmt --edition 2024 --emit stdout",
            FormatLanguage::Web
            | FormatLanguage::Yaml
            | FormatLanguage::Markdown
            | FormatLanguage::Html => "prettier --stdin-filepath {file}",
            FormatLanguage::Python => "ruff format -",
            FormatLanguage::Xml => "xmllint --format -",
            FormatLanguage::Shell => "shfmt",
            FormatLanguage::Java => "google-java-format -",
            FormatLanguage::Kotlin => "ktfmt -",
            FormatLanguage::Toml => "taplo fmt -",
        }
    }
}

/// The formatters table, with its defaults.
pub fn default_commands() -> Vec<(FormatLanguage, String)> {
    FormatLanguage::DEFAULTS
        .iter()
        .map(|row| (*row, row.default_command().to_string()))
        .collect()
}

/// The words of `command`, split at spaces outside quotes, with `{file}` replaced by `file`.
pub fn split_command(command: &str, file: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for character in command.chars() {
        match (quote, character) {
            (Some(open), _) if character == open => quote = None,
            (None, '"' | '\'') => {
                quote = Some(character);
                started = true;
            }
            (None, character) if character.is_whitespace() => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            (_, character) => {
                word.push(character);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
        .into_iter()
        .map(|word| word.replace("{file}", file))
        .collect()
}

/// The program of `command`, found on the `PATH` (or the path written, when it has a folder).
pub fn find_program(program: &str) -> Option<PathBuf> {
    let written = Path::new(program);
    if written.components().count() > 1 {
        return written.is_file().then(|| written.to_path_buf());
    }
    let extensions: Vec<String> = if cfg!(windows) {
        std::env::var("PATHEXT")
            .unwrap_or_else(|_| ".EXE;.CMD;.BAT".into())
            .split(';')
            .map(str::to_lowercase)
            .collect()
    } else {
        vec![String::new()]
    };
    std::env::split_paths(&std::env::var_os("PATH")?).find_map(|dir| {
        extensions.iter().find_map(|extension| {
            let path = dir.join(format!("{program}{extension}"));
            path.is_file().then_some(path)
        })
    })
}

/// Why a file could not be formatted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// The command is empty.
    NoCommand,
    /// Its program is not on the `PATH`.
    NotInstalled(String),
    /// It ran and failed: its message, and the line (from 1) it names, when it names one.
    Failed {
        program: String,
        message: String,
        line: Option<usize>,
    },
}

/// Runs `command` on `text`, the file at `file`, in `dir`, and returns the formatted text.
/// Blocking: run it in the background.
pub fn run(command: &str, file: &Path, dir: &Path, text: &str) -> Result<String, FormatError> {
    let words = split_command(command, &file.to_string_lossy());
    let Some((program, args)) = words.split_first() else {
        return Err(FormatError::NoCommand);
    };
    let Some(found) = find_program(program) else {
        return Err(FormatError::NotInstalled(program.clone()));
    };
    let failed = |message: String| FormatError::Failed {
        program: program.clone(),
        line: line_of(&message),
        message,
    };
    let mut child = Command::new(found)
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| failed(error.to_string()))?;
    // Written from a thread, so a formatter that answers before reading everything cannot block
    // the pipes.
    let input = text.to_string();
    let mut stdin = child.stdin.take();
    let writer = std::thread::spawn(move || {
        if let Some(stdin) = stdin.as_mut() {
            let _ = stdin.write_all(input.as_bytes());
        }
    });
    let output = child
        .wait_with_output()
        .map_err(|error| failed(error.to_string()))?;
    let _ = writer.join();
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let message = match message.is_empty() {
            true => String::from_utf8_lossy(&output.stdout).trim().to_string(),
            false => message,
        };
        return Err(FormatError::Failed {
            program: program.clone(),
            line: line_of(&message),
            message: first_line(&message),
        });
    }
    String::from_utf8(output.stdout).map_err(|error| failed(error.to_string()))
}

/// The first line of a formatter's message, for the strip above the editor, without the
/// `error:` most formatters start with.
fn first_line(message: &str) -> String {
    let line = message
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    line.strip_prefix("error:")
        .or_else(|| line.strip_prefix("Error:"))
        .unwrap_or(line)
        .trim()
        .to_string()
}

/// The first line number a formatter's message names: `line 42`, `:42:` or `42:7`.
fn line_of(message: &str) -> Option<usize> {
    let lower = message.to_lowercase();
    if let Some(at) = lower.find("line ") {
        let digits: String = lower[at + 5..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        if let Ok(line) = digits.parse() {
            return Some(line);
        }
    }
    message.split(':').skip(1).find_map(|part| {
        let part = part.trim();
        (!part.is_empty() && part.chars().all(|ch| ch.is_ascii_digit()))
            .then(|| part.parse().ok())
            .flatten()
    })
}

/// The edits that turn `old` into `new`, a line block at a time, sorted by start: what
/// `EditorState::apply_cleanup` applies as one undo step, so the cursors keep their lines.
pub fn line_edits(old: &str, new: &str) -> Vec<Edit> {
    use similar::{DiffOp, TextDiff};
    let diff = TextDiff::from_lines(old, new);
    let old_lines: Vec<&str> = diff.old_slices().to_vec();
    let new_lines: Vec<&str> = diff.new_slices().to_vec();
    let mut starts = Vec::with_capacity(old_lines.len() + 1);
    let mut offset = 0;
    for line in &old_lines {
        starts.push(offset);
        offset += line.len();
    }
    starts.push(offset);
    let mut edits = Vec::new();
    for op in diff.ops() {
        let (old_range, new_range) = match *op {
            DiffOp::Equal { .. } => continue,
            DiffOp::Delete {
                old_index,
                old_len,
                new_index,
            } => (old_index..old_index + old_len, new_index..new_index),
            DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => (old_index..old_index, new_index..new_index + new_len),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => (
                old_index..old_index + old_len,
                new_index..new_index + new_len,
            ),
        };
        edits.push(Edit {
            start: starts[old_range.start],
            old_text: old_lines[old_range].concat(),
            new_text: new_lines[new_range].concat(),
        });
    }
    edits
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn apply(old: &str, edits: &[Edit]) -> String {
        let mut text = old.to_string();
        for edit in edits.iter().rev() {
            assert_eq!(
                &text[edit.start..edit.start + edit.old_text.len()],
                edit.old_text
            );
            text.replace_range(edit.start..edit.start + edit.old_text.len(), &edit.new_text);
        }
        text
    }

    #[test]
    fn commands_split_at_spaces_outside_quotes() {
        assert_eq!(
            split_command("prettier --stdin-filepath {file}", "/a b/x.ts"),
            ["prettier", "--stdin-filepath", "/a b/x.ts"]
        );
        assert_eq!(
            split_command("  sh -c 'fmt \"x\"' ''", ""),
            ["sh", "-c", "fmt \"x\"", ""]
        );
        assert!(split_command("   ", "").is_empty());
    }

    #[test]
    fn the_table_starts_with_the_design_rows() {
        let rows: Vec<&str> = default_commands()
            .iter()
            .map(|(row, _)| row.key())
            .collect();
        assert_eq!(rows, ["rust", "javascript", "python", "xml", "shell"]);
        assert_eq!(FormatLanguage::of(Language::Tsx), Some(FormatLanguage::Web));
        assert_eq!(FormatLanguage::of(Language::Log), None);
    }

    #[test]
    fn line_edits_rebuild_the_new_text() {
        let old = "fn main(){\nlet a=1;\n  let b = 2;\n}\n";
        let new = "fn main() {\n    let a = 1;\n    let b = 2;\n}\n";
        let edits = line_edits(old, new);
        assert_eq!(apply(old, &edits), new);
        assert!(line_edits(new, new).is_empty());
        let grown = "a\nb\n";
        assert_eq!(
            apply(grown, &line_edits(grown, "a\nx\ny\nb\n")),
            "a\nx\ny\nb\n"
        );
        assert_eq!(apply(grown, &line_edits(grown, "b\n")), "b\n");
    }

    #[test]
    fn a_message_names_its_line() {
        assert_eq!(line_of("error: expected `;` at line 42"), Some(42));
        assert_eq!(line_of("<stdin>:7:3: unexpected token"), Some(7));
        assert_eq!(line_of("something went wrong"), None);
        let rustfmt = "error: this file contains an unclosed delimiter\n --> <stdin>:1:19\n  |";
        assert_eq!(line_of(rustfmt), Some(1));
        assert_eq!(
            first_line(rustfmt),
            "this file contains an unclosed delimiter"
        );
    }

    #[cfg(unix)]
    #[test]
    fn runs_a_command_on_the_text() {
        let dir = std::env::temp_dir();
        let file = dir.join("x.txt");
        assert_eq!(run("tr a-z A-Z", &file, &dir, "abc\n"), Ok("ABC\n".into()));
        assert_eq!(
            run("no-such-formatter-ted -", &file, &dir, ""),
            Err(FormatError::NotInstalled("no-such-formatter-ted".into()))
        );
        assert!(matches!(
            run("sh -c 'echo bad line 3 >&2; exit 1'", &file, &dir, ""),
            Err(FormatError::Failed { line: Some(3), .. })
        ));
    }
}
