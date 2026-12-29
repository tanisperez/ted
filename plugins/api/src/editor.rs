//! The open file, and what the user is told.

use std::ops::Range;

use serde::Serialize;

/// The file the user had open when a command was used.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct OpenFile {
    /// From the open folder, with `/`. Only its name when it is not there, and empty when it has
    /// not been saved yet.
    pub path: String,
    /// The name of its language, as in the status bar.
    pub language: String,
    pub text: String,
    /// Where the cursor is, in bytes of the text.
    pub cursor: usize,
    /// What is selected, in order. An empty range is a cursor: there is always one at least.
    pub selections: Vec<Range<usize>>,
}

impl OpenFile {
    /// One with `selection` selected. For the tests of a plugin.
    pub fn new(path: impl Into<String>, text: impl Into<String>, selection: Range<usize>) -> Self {
        Self {
            path: path.into(),
            text: text.into(),
            cursor: selection.end,
            selections: vec![selection],
            ..Self::default()
        }
    }

    /// The text of the first selection, empty if nothing is selected.
    pub fn selected(&self) -> &str {
        let range = self.selections.first().cloned().unwrap_or_default();
        self.text.get(range).unwrap_or_default()
    }
}

/// A line for the status bar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Notice {
    pub text: String,
    pub kind: NoticeKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum NoticeKind {
    Info,
    Success,
    /// It stays until the user clicks on it or another notice comes.
    Error,
}

impl Notice {
    pub fn info(text: impl Into<String>) -> Self {
        Self::new(NoticeKind::Info, text.into())
    }

    /// Something the user asked for is done.
    pub fn success(text: impl Into<String>) -> Self {
        Self::new(NoticeKind::Success, text.into())
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self::new(NoticeKind::Error, text.into())
    }

    fn new(kind: NoticeKind, text: String) -> Self {
        Self { text, kind }
    }
}
