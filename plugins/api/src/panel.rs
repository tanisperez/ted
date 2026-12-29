//! What a side panel is made from, and what it shows. ted paints it.

use serde::Serialize;

use crate::Request;

/// The open folder, with what the permissions of the manifest let the plugin see of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    /// The language of ted, `en` or `es`.
    pub language: String,
    /// The programs of `permissions.run` that are installed.
    pub programs: Vec<String>,
    /// The files with a name of `permissions.read`, without the ones of `node_modules` nor the
    /// ones git ignores. Those of the folder itself go first.
    pub files: Vec<File>,
    /// What came from a server is old: the panel opens, or the user wants it again.
    pub refresh: bool,
}

impl Folder {
    pub fn has_program(&self, name: &str) -> bool {
        self.programs.iter().any(|program| program == name)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct File {
    /// From the open folder, with `/`.
    pub path: String,
    pub text: String,
}

impl File {
    /// The folder it is in, from the open one: empty for that one.
    pub fn dir(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(dir, _)| dir)
    }
}

/// An icon of ted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Icon {
    Book,
    Bug,
    Code,
    Database,
    File,
    Folder,
    Globe,
    List,
    Package,
    Server,
    Terminal,
    /// Something is wrong. It has its own color.
    Warning,
}

/// What a panel shows: its rows, or `empty` when there are none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Panel {
    pub rows: Vec<Row>,
    pub empty: Option<Empty>,
    /// What it asks its servers. [`Plugin::response`](crate::Plugin::response) gets the responses.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<Request>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Row {
    Heading {
        icon: Icon,
        text: String,
        detail: String,
    },
    Item(Item),
}

/// A row with a text, a detail after it, and what a click runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Item {
    pub text: String,
    pub detail: String,
    pub run: Option<Run>,
}

/// A program to run, one of `permissions.run`. ted starts it, after asking the user whether the
/// folder is trusted, shows its output and stops it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Run {
    pub program: String,
    pub args: Vec<String>,
    /// Where it runs, from the open folder and with `/`: empty for that one.
    pub dir: String,
}

/// A panel with nothing in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Empty {
    pub icon: Icon,
    pub title: String,
    pub text: String,
    /// Whether it has a button to look at the folder and the programs again.
    pub retry: bool,
}

impl Panel {
    pub fn empty(empty: Empty) -> Self {
        Self {
            empty: Some(empty),
            ..Self::default()
        }
    }

    /// Adds the title of the rows that follow.
    pub fn heading(&mut self, icon: Icon, text: impl Into<String>, detail: impl Into<String>) {
        self.rows.push(Row::Heading {
            icon,
            text: text.into(),
            detail: detail.into(),
        });
    }

    pub fn item(&mut self, item: Item) {
        self.rows.push(Row::Item(item));
    }

    /// Asks a server for something. The same request again does nothing while it has no response,
    /// so a panel can ask for it until it has what it needs.
    pub fn request(&mut self, request: Request) {
        self.requests.push(request);
    }
}

impl Item {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = detail.into();
        self
    }

    pub fn run(mut self, run: Run) -> Self {
        self.run = Some(run);
        self
    }
}

impl Run {
    pub fn new(
        program: impl Into<String>,
        args: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            program: program.into(),
            args: args.into_iter().map(Into::into).collect(),
            dir: String::new(),
        }
    }

    pub fn dir(mut self, dir: impl Into<String>) -> Self {
        self.dir = dir.into();
        self
    }
}
