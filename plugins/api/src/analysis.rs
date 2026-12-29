//! What a plugin says about the text of its languages.

use std::ops::Range;

use serde::Serialize;

/// The text of a file of one of the plugin's languages, as it is in the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Document<'a> {
    /// The id of its language in the manifest.
    pub language: &'a str,
    /// The language of ted, as `en`, for what the user reads.
    pub locale: &'a str,
    pub text: &'a str,
}

impl<'a> Document<'a> {
    /// One in English, for the tests of a plugin.
    pub fn new(language: &'a str, text: &'a str) -> Self {
        Self {
            language,
            locale: "en",
            text,
        }
    }

    /// The word around `offset`, or just before it: letters, digits and `_`.
    pub fn word_at(&self, offset: usize) -> Range<usize> {
        let offset = self.text.floor_char_boundary(offset);
        let (before, after) = self.text.split_at(offset);
        let is_word = |c: &char| c.is_alphanumeric() || *c == '_';
        let len = |c: char| c.len_utf8();
        let start: usize = before.chars().rev().take_while(is_word).map(len).sum();
        let end: usize = after.chars().take_while(is_word).map(len).sum();
        offset - start..offset + end
    }
}

/// How bad a [`Problem`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Underlined in red.
    Error,
    /// Underlined in amber.
    Warning,
}

/// Something wrong in a text, with what it says when the pointer is over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub severity: Severity,
    pub message: String,
}

/// What can be written at the cursor, all of it: ted shows what goes with the word being written,
/// and does not ask again until the next word.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Completions {
    /// Where what they replace starts, in the line of the cursor. Without it, the word before the
    /// cursor.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<usize>,
    pub items: Vec<Completion>,
}

impl Completions {
    pub fn push(&mut self, item: Completion) {
        self.items.push(item);
    }
}

/// One row of the menu of [`Completions`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Completion {
    label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    detail: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    documentation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    insert: Option<String>,
}

impl Completion {
    /// One that writes what it shows.
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            ..Self::default()
        }
    }

    /// A few words at the right: a type, `function`.
    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    /// What it is, under the menu while its row is selected.
    pub fn documentation(mut self, documentation: impl Into<String>) -> Self {
        self.documentation = documentation.into();
        self
    }

    /// What it writes, when it is not what it shows.
    pub fn insert(mut self, insert: impl Into<String>) -> Self {
        self.insert = Some(insert.into());
        self
    }
}

/// What there is under the pointer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Hover {
    title: String,
    text: String,
}

impl Hover {
    /// A piece of code: a declaration. It may be empty.
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            text: String::new(),
        }
    }

    /// What it says under it.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }
}

/// What a piece of text is. ted paints it with the colors of its theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Color {
    /// Without color. It hides the one of the grammar.
    Plain = 0,
    Comment = 1,
    Keyword = 2,
    /// A keyword that changes the flow of the program, as `if` or `return`.
    Control = 3,
    Function = 4,
    Property = 5,
    Attribute = 6,
    String = 7,
    Number = 8,
    Type = 9,
    Boolean = 10,
    Constant = 11,
    Tag = 12,
    Variable = 13,
    /// `this`, `self`.
    BuiltinVariable = 14,
}

/// Where go to definition goes from a piece of text. ted looks for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// A path from the folder of the file or, with `/` at the start, from the nearest folder
    /// above that has it.
    File(String),
    /// The name of a class or another type of the open folder.
    Type(String),
    /// The name of anything declared in the open folder.
    Name(String),
}

/// What a plugin finds in a text. The ranges are in bytes. The colors and the links have to be added
/// in order and without overlaps: ted leaves out the others.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Analysis {
    pub colors: Vec<(Range<usize>, Color)>,
    pub links: Vec<(Range<usize>, Link)>,
    /// In any order. Of two in the same place ted keeps the first.
    pub problems: Vec<(Range<usize>, Problem)>,
}

impl Analysis {
    /// Colors a piece of text, over the colors of the grammar. An empty one is ignored.
    pub fn color(&mut self, range: Range<usize>, color: Color) {
        if !range.is_empty() {
            self.colors.push((range, color));
        }
    }

    pub fn link(&mut self, range: Range<usize>, link: Link) {
        self.links.push((range, link));
    }

    /// Underlines a piece of text in red.
    pub fn error(&mut self, range: Range<usize>, message: impl Into<String>) {
        self.problem(range, Severity::Error, message.into());
    }

    /// Underlines a piece of text in amber.
    pub fn warning(&mut self, range: Range<usize>, message: impl Into<String>) {
        self.problem(range, Severity::Warning, message.into());
    }

    fn problem(&mut self, range: Range<usize>, severity: Severity, message: String) {
        self.problems.push((range, Problem { severity, message }));
    }

    /// The answer to ted: a line of JSON with the links and the problems, and the colors in binary.
    pub(crate) fn write(&self, answer: &mut Vec<u8>) {
        let links: Vec<_> = self
            .links
            .iter()
            .map(|(range, link)| {
                let (kind, target) = match link {
                    Link::File(target) => ("file", target),
                    Link::Type(target) => ("type", target),
                    Link::Name(target) => ("name", target),
                };
                (range.start, range.end, kind, target)
            })
            .collect();
        let mut head = serde_json::json!({ "links": links });
        if !self.problems.is_empty() {
            let problems = self.problems.iter().map(|(range, problem)| {
                (range.start, range.end, problem.severity, &problem.message)
            });
            head["problems"] = serde_json::json!(problems.collect::<Vec<_>>());
        }
        answer.extend_from_slice(head.to_string().as_bytes());
        answer.push(b'\n');
        answer.reserve(self.colors.len() * 12);
        for (range, color) in &self.colors {
            for number in [range.start as u32, range.end as u32, *color as u32] {
                answer.extend_from_slice(&number.to_le_bytes());
            }
        }
    }
}
