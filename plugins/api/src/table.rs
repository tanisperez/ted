//! A table of a panel.

use serde::Serialize;

use crate::{Action, Tone};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Vec<TableRow>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Column {
    pub title: String,
    /// Whether its cells end at the right, as numbers do.
    pub right: bool,
    /// In pixels. Without one it takes the room that is left.
    pub width: Option<u32>,
    /// The event of a click on its title, for the plugin to sort the rows.
    pub sort: Option<String>,
    /// How the rows are sorted by it, if they are.
    pub sorted: Option<Order>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Order {
    Ascending,
    Descending,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct TableRow {
    pub cells: Vec<Cell>,
    /// What a click does.
    pub action: Option<Action>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Cell {
    pub text: String,
    pub tone: Tone,
}

impl Table {
    pub fn new(columns: impl IntoIterator<Item = Column>) -> Self {
        Self {
            columns: columns.into_iter().collect(),
            rows: Vec::new(),
        }
    }

    pub fn row(&mut self, row: TableRow) {
        self.rows.push(row);
    }
}

impl Column {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            ..Self::default()
        }
    }

    pub fn right(mut self) -> Self {
        self.right = true;
        self
    }

    pub fn width(mut self, width: u32) -> Self {
        self.width = Some(width);
        self
    }

    /// A click on its title is the event `id`. The rows are sorted by it now if there is an
    /// `order`.
    pub fn sort(mut self, id: impl Into<String>, order: Option<Order>) -> Self {
        self.sort = Some(id.into());
        self.sorted = order;
        self
    }
}

impl TableRow {
    pub fn new(cells: impl IntoIterator<Item = impl Into<Cell>>) -> Self {
        Self {
            cells: cells.into_iter().map(Into::into).collect(),
            action: None,
        }
    }

    pub fn action(mut self, action: Action) -> Self {
        self.action = Some(action);
        self
    }
}

impl Cell {
    pub fn new(tone: Tone, text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            tone,
        }
    }
}

impl From<&str> for Cell {
    fn from(text: &str) -> Self {
        Self::new(Tone::Neutral, text)
    }
}

impl From<String> for Cell {
    fn from(text: String) -> Self {
        Self::new(Tone::Neutral, text)
    }
}
