//! What a side panel is made from, and what it shows. ted paints it.

use serde::Serialize;

/// The open folder, with what the permissions of the manifest let the plugin see of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Folder {
    pub name: String,
    /// The language of ted, `en` or `es`.
    pub language: String,
    /// The programs of `permissions.run` that are installed.
    pub programs: Vec<String>,
    /// The files with a name of `permissions.read`, without the ones of `node_modules` nor the
    /// ones git ignores. Those of the folder itself go first.
    pub files: Vec<File>,
}

impl Folder {
    /// An empty one, with ted in English. For the tests of a plugin.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            language: "en".into(),
            ..Self::default()
        }
    }

    pub fn has_program(&self, name: &str) -> bool {
        self.programs.iter().any(|program| program == name)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct File {
    /// From the open folder, with `/`.
    pub path: String,
    pub text: String,
}

impl File {
    pub fn new(path: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            text: text.into(),
        }
    }

    /// The folder it is in, from the open one: empty for that one.
    pub fn dir(&self) -> &str {
        self.path.rsplit_once('/').map_or("", |(dir, _)| dir)
    }
}

/// An icon of ted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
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
#[non_exhaustive]
pub struct Panel {
    pub rows: Vec<Row>,
    pub empty: Option<Empty>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
#[non_exhaustive]
pub enum Row {
    Heading {
        icon: Icon,
        text: String,
        detail: String,
    },
    Item(Item),
}

/// A row with a text, a detail after it, and what a click does.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Item {
    pub text: String,
    pub detail: String,
    pub action: Option<Action>,
}

/// What a click does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
#[non_exhaustive]
pub enum Action {
    /// Runs a program of `permissions.run`, or stops it.
    Run(Run),
    /// Opens a file of the folder.
    Open {
        /// From the open folder, with `/`.
        path: String,
        /// The first one is 1.
        line: Option<usize>,
    },
    /// Opens an `https://` or `http://` address in the browser.
    Link { url: String },
    /// Copies a text.
    Copy { text: String },
    /// Tells the plugin: [`Plugin::event`](crate::Plugin::event).
    Event {
        id: String,
        /// Anything the plugin needs to know what was clicked.
        value: String,
    },
}

/// A program and its arguments. It is not run by a shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Run {
    pub program: String,
    pub args: Vec<String>,
    /// Where it runs, from the open folder and with `/`: empty for that one.
    pub dir: String,
}

/// A panel with nothing in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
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
            rows: Vec::new(),
            empty: Some(empty),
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
}

impl Empty {
    pub fn new(icon: Icon, title: impl Into<String>) -> Self {
        Self {
            icon,
            title: title.into(),
            text: String::new(),
            retry: false,
        }
    }

    /// Says more under the title.
    pub fn text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }

    /// With a button to look at the folder and the programs again.
    pub fn retry(mut self) -> Self {
        self.retry = true;
        self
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

    /// What a click does.
    pub fn action(mut self, action: Action) -> Self {
        self.action = Some(action);
        self
    }
}

impl Action {
    pub fn open(path: impl Into<String>) -> Self {
        Self::Open {
            path: path.into(),
            line: None,
        }
    }

    /// The first line is 1.
    pub fn open_at(path: impl Into<String>, line: usize) -> Self {
        Self::Open {
            path: path.into(),
            line: Some(line),
        }
    }

    pub fn link(url: impl Into<String>) -> Self {
        Self::Link { url: url.into() }
    }

    pub fn copy(text: impl Into<String>) -> Self {
        Self::Copy { text: text.into() }
    }

    pub fn event(id: impl Into<String>, value: impl Into<String>) -> Self {
        Self::Event {
            id: id.into(),
            value: value.into(),
        }
    }
}

impl From<Run> for Action {
    fn from(run: Run) -> Self {
        Self::Run(run)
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

/// What the user did in a panel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Event {
    /// The id of the panel in the manifest.
    pub panel: String,
    /// The one of [`Action::Event`].
    pub id: String,
    pub value: String,
}

impl Event {
    /// For the tests of a plugin.
    pub fn new(panel: impl Into<String>, id: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            panel: panel.into(),
            id: id.into(),
            value: value.into(),
        }
    }
}
