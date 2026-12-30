//! What a side panel is made from, and what it shows. ted paints it.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::{Canvas, Control, Table};

/// The open folder, with what the permissions of the manifest let the plugin see of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Folder {
    pub name: String,
    /// The language of ted, `en` or `es`.
    pub language: String,
    /// The programs of `permissions.run` that are installed.
    pub programs: Vec<String>,
    /// The programs of `permissions.run_in_folder` there are.
    pub folder_programs: Vec<FolderProgram>,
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

    /// Whether a [`Run`] of `name`, one of `permissions.run_in_folder`, finds it from the folder
    /// `dir`: ted looks for it there and in the folders above.
    pub fn has_program_in(&self, name: &str, dir: &str) -> bool {
        (self.folder_programs.iter()).any(|program| {
            let over = |rest: &str| rest.is_empty() || rest.starts_with('/');
            program.name == name
                && (program.dir.is_empty() || dir.strip_prefix(&program.dir).is_some_and(over))
        })
    }
}

/// A program that comes with the open folder, as `mvnw`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FolderProgram {
    pub name: String,
    /// The folder it is in, from the open one and with `/`: empty for that one.
    pub dir: String,
}

impl FolderProgram {
    pub fn new(name: impl Into<String>, dir: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            dir: dir.into(),
        }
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
    Calendar,
    Check,
    #[serde(rename = "chevrons-down-up")]
    ChevronsDownUp,
    Clock,
    Cloud,
    #[serde(rename = "cloud-off")]
    CloudOff,
    Code,
    Cog,
    Copy,
    Database,
    Download,
    Edit,
    External,
    File,
    #[serde(rename = "flask-conical-off")]
    FlaskConicalOff,
    Folder,
    #[serde(rename = "folder-cog")]
    FolderCog,
    Globe,
    Info,
    Key,
    Library,
    List,
    Lock,
    Mail,
    /// The "m" of Maven, in the accent color.
    Maven,
    Minus,
    Package,
    Play,
    Plug,
    Plus,
    Refresh,
    Search,
    Send,
    Server,
    Settings,
    #[serde(rename = "square-terminal")]
    SquareTerminal,
    Star,
    Stop,
    Tag,
    Terminal,
    Trash,
    Upload,
    User,
    /// Something is wrong. It has its own color.
    Warning,
}

/// What a color says. ted has one for each in every theme.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum Tone {
    #[default]
    Neutral,
    Info,
    Success,
    Warning,
    Danger,
}

/// What a panel shows: its controls, and under them its rows, its table or its long list. `empty`
/// is for when there are none.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[non_exhaustive]
pub struct Panel {
    /// The buttons under its title.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bar: Vec<BarItem>,
    /// See [`Panel::select`].
    #[serde(skip_serializing_if = "is_false")]
    pub select: bool,
    /// The controls of each line. They stay in place while the rows scroll.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<Vec<Control>>,
    pub rows: Vec<Row>,
    /// Shown instead of the rows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table: Option<Table>,
    /// How many rows a long list has: see [`Panel::long`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<usize>,
    /// Shown instead of anything else but the controls.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canvas: Option<Canvas>,
    /// See [`Panel::every`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub every: Option<u64>,
    pub empty: Option<Empty>,
}

/// What is in the bar of a panel. The texts are the tooltips: with an empty one, ted says what its
/// own buttons do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
#[non_exhaustive]
pub enum BarItem {
    Button {
        icon: Icon,
        text: String,
        action: Action,
        /// Whether what it stands for is on.
        #[serde(skip_serializing_if = "is_false")]
        pressed: bool,
        #[serde(skip_serializing_if = "is_false")]
        disabled: bool,
    },
    /// Looks at the folder and the programs again, instead of the button of the title.
    Refresh {
        text: String,
    },
    /// Runs the selected row, or stops it.
    Run {
        text: String,
    },
    /// Closes every row.
    Fold {
        text: String,
    },
    Separator,
    /// What follows goes to the right.
    Space,
}

impl BarItem {
    pub fn button(icon: Icon, text: impl Into<String>, action: Action) -> Self {
        Self::Button {
            icon,
            text: text.into(),
            action,
            pressed: false,
            disabled: false,
        }
    }

    pub fn refresh(text: impl Into<String>) -> Self {
        Self::Refresh { text: text.into() }
    }

    pub fn run(text: impl Into<String>) -> Self {
        Self::Run { text: text.into() }
    }

    pub fn fold(text: impl Into<String>) -> Self {
        Self::Fold { text: text.into() }
    }

    /// Whether what a button stands for is on, as skipping the tests.
    pub fn pressed(mut self, on: bool) -> Self {
        if let Self::Button { pressed, .. } = &mut self {
            *pressed = on;
        }
        self
    }

    pub fn disabled(mut self, off: bool) -> Self {
        if let Self::Button { disabled, .. } = &mut self {
            *disabled = off;
        }
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
#[non_exhaustive]
// Nearly every row is an item, so a box would only add work.
#[allow(clippy::large_enum_variant)]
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
    /// What tells it from the rows beside it, for ted to remember whether it is open. Without one
    /// it is the text.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub icon: Option<Icon>,
    pub text: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<Badge>,
    /// See [`Item::check`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<bool>,
    /// See [`Item::crossed`].
    #[serde(skip_serializing_if = "is_false")]
    pub crossed: bool,
    pub action: Option<Action>,
    /// More things to do with it, on the right.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<RowButton>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
    /// The rows under it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Item>,
    /// Whether the rows under it show at first. Then the user says.
    #[serde(skip_serializing_if = "is_false")]
    pub open: bool,
    /// The event for when it opens, if the plugin does not have its rows yet.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub on_open: Option<String>,
    /// Whether its text is still on its way.
    #[serde(skip_serializing_if = "is_false")]
    pub loading: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

/// The line of a file of the folder that a row comes from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Place {
    /// From the open folder, with `/`.
    pub path: String,
    /// The first one is 1.
    pub line: usize,
}

/// A short text with a color, at the end of a row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Badge {
    pub text: String,
    pub tone: Tone,
}

/// One more thing to do with a row. ted shows three at most, and the rest in a menu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct RowButton {
    pub icon: Icon,
    /// What it does, for its tooltip and for the menu.
    pub text: String,
    pub action: Action,
}

/// What a click does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
#[non_exhaustive]
pub enum Action {
    /// Runs a program of `permissions.run` or of `permissions.run_in_folder`, or stops it.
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
    /// Runs a command of the plugin, which gets the open file:
    /// [`Plugin::command`](crate::Plugin::command).
    Command { id: String, value: String },
}

/// A program and its arguments. It is not run by a shell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Run {
    pub program: String,
    pub args: Vec<String>,
    /// Where it runs, from the open folder and with `/`: empty for that one. A program of
    /// `permissions.run_in_folder` is looked for here and in the folders above.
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

    /// The buttons under the title of the panel.
    pub fn bar(&mut self, items: impl IntoIterator<Item = BarItem>) {
        self.bar = items.into_iter().collect();
    }

    /// A click on a row that runs something only selects it. A double click, Enter, its button or
    /// the one of the bar run it, and its button only shows in the row that is selected, under the
    /// pointer or running. For a panel with many rows that run something.
    pub fn select(&mut self) {
        self.select = true;
    }

    /// Adds a control in a line of its own.
    pub fn control(&mut self, control: impl Into<Control>) {
        self.controls.push(vec![control.into()]);
    }

    /// Adds a line of controls.
    pub fn controls(&mut self, line: impl IntoIterator<Item = Control>) {
        self.controls.push(line.into_iter().collect());
    }

    pub fn table(&mut self, table: Table) {
        self.table = Some(table);
    }

    /// Asks for [`Plugin::tick`](crate::Plugin::tick) every so many seconds, 5 at least, while the
    /// panel shows and the user is in ted.
    pub fn every(&mut self, seconds: u64) {
        self.every = Some(seconds);
    }

    pub fn canvas(&mut self, canvas: Canvas) {
        self.canvas = Some(canvas);
    }

    /// A list of `total` rows that is not sent whole: ted asks for the ones it shows with
    /// [`Plugin::rows`](crate::Plugin::rows). Its rows have no others under them.
    pub fn long(&mut self, total: usize) {
        self.total = Some(total);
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

    /// A row whose text is still on its way, for a long list.
    pub fn loading() -> Self {
        Self {
            loading: true,
            ..Self::default()
        }
    }

    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn badge(mut self, tone: Tone, text: impl Into<String>) -> Self {
        let text = text.into();
        self.badge = Some(Badge { text, tone });
        self
    }

    /// Adds one more thing to do with it.
    pub fn button(mut self, icon: Icon, text: impl Into<String>, action: Action) -> Self {
        let text = text.into();
        self.buttons.push(RowButton { icon, text, action });
        self
    }

    /// With a box before it, on or off. A click does the action, usually an [`Action::event`], and
    /// the plugin says how the box is in the next panel.
    pub fn check(mut self, on: bool) -> Self {
        self.check = Some(on);
        self
    }

    /// With its text crossed out: it does not count now.
    pub fn crossed(mut self) -> Self {
        self.crossed = true;
        self
    }

    /// It comes from the line `line` of the file `path`, the first one is 1. If it runs something
    /// and the panel has `gutter = true` in the manifest, the line has the same button in the
    /// editor.
    pub fn place(mut self, path: impl Into<String>, line: usize) -> Self {
        let path = path.into();
        self.place = Some(Place { path, line });
        self
    }

    /// Adds a row under it.
    pub fn child(mut self, item: Item) -> Self {
        self.children.push(item);
        self
    }

    /// The rows under it show at first.
    pub fn open(mut self) -> Self {
        self.open = true;
        self
    }

    /// Opening it is the event `id`, with the id of the row as its value. For rows that the
    /// plugin gets only when they are needed.
    pub fn on_open(mut self, id: impl Into<String>) -> Self {
        self.on_open = Some(id.into());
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

    pub fn command(id: impl Into<String>, value: impl Into<String>) -> Self {
        Self::Command {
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

/// What the user did in a panel: a click with an [`Action::Event`], a button, or a control with
/// another value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Event {
    /// The id of the panel in the manifest.
    pub panel: String,
    /// The one of [`Action::Event`], or the one of the control.
    pub id: String,
    /// The one of [`Action::Event`], or what the control has now: a check has `true` or `false`.
    pub value: String,
    /// What every control of the panel has now, by its id.
    pub values: BTreeMap<String, String>,
}

impl Event {
    /// For the tests of a plugin.
    pub fn new(panel: impl Into<String>, id: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            panel: panel.into(),
            id: id.into(),
            value: value.into(),
            values: BTreeMap::new(),
        }
    }

    /// With another control of the panel, for the tests of a plugin.
    pub fn with(mut self, control: impl Into<String>, value: impl Into<String>) -> Self {
        self.values.insert(control.into(), value.into());
        self
    }

    /// What a control of the panel has now. Empty if there is no such control.
    pub fn text(&self, control: &str) -> &str {
        self.values.get(control).map_or("", String::as_str)
    }

    /// Whether a check of the panel is on.
    pub fn is_on(&self, control: &str) -> bool {
        self.text(control) == "true"
    }
}
