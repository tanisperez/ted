//! The side panels of the plugins (#226): rows of text, which ted paints, each with what a click
//! does. It is ted that does it. The format is in `docs/plugins.md`.

use std::collections::HashSet;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use url::Url;

use crate::client::PluginClient;
use crate::manifest::is_invisible;
use crate::{Canvas, CommandManifest, Host, Icon, Installed, PanelManifest, Permissions};

/// The most rows a panel shows.
const MAX_ROWS: usize = 20_000;
/// The most rows of a long list, which is not sent whole.
const MAX_LONG: usize = 10_000_000;
/// The most columns of a table, and the most buttons of a row.
const MAX_COLUMNS: usize = 30;
/// The longest text of a row, in characters. The rest is not seen anyway.
const MAX_TEXT: usize = 500;

/// The longest id, value, text or address of an action, in bytes.
const MAX_ACTION: usize = 64 * 1024;

/// A panel of an installed plugin. Cheap to clone.
#[derive(Debug, Clone)]
pub struct PluginPanel {
    pub plugin: PluginClient,
    pub manifest: PanelManifest,
}

/// The panels of `installed`. The plugin does not start until one of them is shown.
pub fn panels(host: &Host, installed: &Installed) -> Vec<PluginPanel> {
    let Ok(manifest) = &installed.manifest else {
        return Vec::new();
    };
    let plugin = PluginClient::new(host, installed, manifest);
    let panel = |panel: &PanelManifest| PluginPanel {
        plugin: plugin.clone(),
        manifest: panel.clone(),
    };
    manifest.panels.iter().map(panel).collect()
}

/// A command of an installed plugin. Cheap to clone.
#[derive(Debug, Clone)]
pub struct PluginCommand {
    pub plugin: PluginClient,
    pub manifest: CommandManifest,
}

/// The commands of `installed`. The plugin does not start until one of them is used.
pub fn commands(host: &Host, installed: &Installed) -> Vec<PluginCommand> {
    let Ok(manifest) = &installed.manifest else {
        return Vec::new();
    };
    let plugin = PluginClient::new(host, installed, manifest);
    let command = |command: &CommandManifest| PluginCommand {
        plugin: plugin.clone(),
        manifest: command.clone(),
    };
    manifest.commands.iter().map(command).collect()
}

impl PluginCommand {
    /// What tells it from the commands and the panels of every plugin.
    pub fn key(&self) -> String {
        format!("{}/{}", self.plugin.id(), self.manifest.id)
    }
}

impl PluginPanel {
    /// What tells it from the panels of every plugin.
    pub fn key(&self) -> String {
        format!("{}/{}", self.plugin.id(), self.manifest.id)
    }
}

/// What a panel shows.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct PanelContent {
    /// The buttons under its title.
    pub bar: Vec<BarItem>,
    /// A click on a row that runs something only selects it. A double click, Enter or its button
    /// run it, and the button only shows in the row selected, under the pointer or running.
    pub select: bool,
    /// The controls of each line.
    pub controls: Vec<Vec<Control>>,
    /// The rows under another one follow it, with one more `depth`.
    pub rows: Vec<Row>,
    /// Shown instead of the rows.
    pub table: Option<Table>,
    /// How many rows a long list has. ted asks for the ones it shows with
    /// [`Message::Rows`](crate::Message::Rows).
    pub total: Option<usize>,
    /// Shown instead of anything else but the controls.
    pub canvas: Option<Canvas>,
    /// Every how many seconds the plugin wants to look again, while the panel shows.
    pub every: Option<u64>,
    /// Shown when there is nothing else.
    pub empty: Option<Empty>,
}

/// What is in the bar of a panel. Without a `text`, ted says what its own buttons do.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum BarItem {
    Button {
        icon: Icon,
        /// Its tooltip.
        text: String,
        action: Action,
        /// Whether what it stands for is on.
        #[serde(default)]
        pressed: bool,
        #[serde(default)]
        disabled: bool,
    },
    /// Looks at the folder and the programs again. The title has no button for it then.
    Refresh {
        #[serde(default)]
        text: String,
    },
    /// Runs the selected row, or stops it.
    Run {
        #[serde(default)]
        text: String,
    },
    /// Closes every row.
    Fold {
        #[serde(default)]
        text: String,
    },
    Separator,
    /// What follows goes to the right.
    Space,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
// Nearly every row is an item, so a box would only add work.
#[allow(clippy::large_enum_variant)]
pub enum Row {
    /// The title of the rows under it.
    Heading {
        icon: Option<Icon>,
        text: String,
        #[serde(default)]
        detail: String,
    },
    Item(Item),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Item {
    /// What tells it from the ones beside it. Without one it is the text.
    pub id: Option<String>,
    pub icon: Option<Icon>,
    pub text: String,
    pub detail: String,
    pub badge: Option<Badge>,
    /// A box before it, on or off. A click on it does the action.
    pub check: Option<bool>,
    /// Its text is crossed out: it does not count now.
    pub crossed: bool,
    /// What a click does.
    pub action: Option<Action>,
    pub buttons: Vec<RowButton>,
    /// The line it comes from. One that runs something has a button in its gutter, in a panel with
    /// `gutter`.
    pub place: Option<Place>,
    /// The rows under it. None in a checked answer: they follow it.
    pub children: Vec<Item>,
    /// Whether the rows under it show at first.
    pub open: bool,
    /// The event for when it opens.
    pub on_open: Option<String>,
    /// The plugin does not have its text yet.
    pub loading: bool,
    /// Its id after the ones of the rows it is under.
    #[serde(skip)]
    pub key: String,
    /// How many rows it is under.
    #[serde(skip)]
    pub depth: usize,
    /// Whether it opens and closes.
    #[serde(skip)]
    pub branch: bool,
}

/// A line of a file of the folder.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Place {
    /// From the open folder, with `/`.
    pub path: String,
    /// From 1.
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Badge {
    pub text: String,
    #[serde(default)]
    pub tone: Tone,
}

/// What a color says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    #[default]
    Neutral,
    Info,
    Success,
    Warning,
    Danger,
}

/// One more thing to do with a row.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct RowButton {
    pub icon: Icon,
    pub text: String,
    pub action: Action,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Control {
    Text {
        id: String,
        #[serde(default)]
        label: String,
        #[serde(default)]
        placeholder: String,
        /// Before what is written, as the name of a program. The field is of code then.
        #[serde(default)]
        prefix: String,
        #[serde(default)]
        value: String,
        /// How many it shows. A field of one line has 0 or 1.
        #[serde(default)]
        lines: usize,
        /// What is wrong with it.
        #[serde(default)]
        error: String,
    },
    Choice {
        id: String,
        #[serde(default)]
        label: String,
        /// The value and the text of each one.
        options: Vec<(String, String)>,
        #[serde(default)]
        value: String,
    },
    Check {
        id: String,
        label: String,
        #[serde(default)]
        value: bool,
    },
    Button {
        id: String,
        text: String,
        icon: Option<Icon>,
        #[serde(default)]
        primary: bool,
        #[serde(default)]
        disabled: bool,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Vec<TableRow>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Column {
    pub title: String,
    pub right: bool,
    /// In pixels.
    pub width: Option<u32>,
    /// The event of a click on its title.
    pub sort: Option<String>,
    pub sorted: Option<Order>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Order {
    Ascending,
    Descending,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct TableRow {
    pub cells: Vec<Cell>,
    pub action: Option<Action>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Cell {
    pub text: String,
    pub tone: Tone,
}

/// What a click does.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Action {
    /// Runs a program, or stops it.
    Run(Run),
    /// Opens a file of the folder.
    Open {
        /// From the open folder, with `/`.
        path: String,
        /// From 1.
        line: Option<usize>,
    },
    /// Opens an address in the browser.
    Link {
        url: String,
    },
    Copy {
        text: String,
    },
    /// Tells the plugin.
    Event {
        id: String,
        #[serde(default)]
        value: String,
    },
    /// Runs a command of the plugin.
    Command {
        id: String,
        #[serde(default)]
        value: String,
    },
}

/// A program of the permissions, in a folder of the open one.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
pub struct Run {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// From the open folder, with `/`. Empty for the folder itself.
    #[serde(default)]
    pub dir: String,
}

impl Run {
    /// As it would be typed, for the user to see. ted writes it, and not the plugin.
    pub fn title(&self) -> String {
        let mut title = self.program.clone();
        for arg in &self.args {
            title.push(' ');
            match arg.is_empty() || arg.contains(char::is_whitespace) {
                true => title.push_str(&format!("{arg:?}")),
                false => title.push_str(arg),
            }
        }
        title
    }

    /// The folder it runs in.
    pub fn dir_in(&self, folder: &Path) -> PathBuf {
        match self.dir.is_empty() {
            true => folder.to_path_buf(),
            false => folder.join(&self.dir),
        }
    }
}

/// A panel with nothing in it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Empty {
    pub icon: Option<Icon>,
    pub title: String,
    #[serde(default)]
    pub text: String,
    /// Whether it has a button that looks at the folder and the programs again.
    #[serde(default)]
    pub retry: bool,
}

impl PanelContent {
    /// Checks what the plugin may do with `permissions`, leaves every text as it can be shown and
    /// puts the rows under others after them.
    pub(crate) fn check(&mut self, permissions: &Permissions) -> Result<(), String> {
        let mut rows = Vec::with_capacity(self.rows.len());
        for row in std::mem::take(&mut self.rows) {
            match row {
                Row::Heading {
                    icon,
                    mut text,
                    mut detail,
                } => {
                    clean(&mut text);
                    clean(&mut detail);
                    rows.push(Row::Heading { icon, text, detail });
                }
                Row::Item(item) => item.flatten("", 0, permissions, &mut rows)?,
            }
        }
        rows.truncate(MAX_ROWS);
        self.rows = rows;
        self.total = self.total.map(|total| total.min(MAX_LONG));
        self.bar.truncate(MAX_COLUMNS);
        for item in &mut self.bar {
            match item {
                BarItem::Button { text, action, .. } => {
                    clean(text);
                    action.check(permissions)?;
                }
                BarItem::Refresh { text } | BarItem::Run { text } | BarItem::Fold { text } => {
                    clean(text)
                }
                BarItem::Separator | BarItem::Space => {}
            }
        }
        self.check_controls()?;
        if let Some(table) = &mut self.table {
            table.check(permissions)?;
        }
        if let Some(canvas) = &mut self.canvas {
            canvas.check(permissions)?;
        }
        if let Some(empty) = &mut self.empty {
            clean(&mut empty.title);
            clean(&mut empty.text);
        }
        Ok(())
    }

    fn check_controls(&mut self) -> Result<(), String> {
        let mut ids = HashSet::new();
        for control in self.controls.iter_mut().flatten() {
            let id = match control {
                Control::Text {
                    id,
                    label,
                    placeholder,
                    prefix,
                    error,
                    ..
                } => {
                    clean(label);
                    clean(prefix);
                    clean(placeholder);
                    clean(error);
                    id
                }
                Control::Choice {
                    id,
                    label,
                    options,
                    value,
                } => {
                    clean(label);
                    options.iter_mut().for_each(|(_, text)| clean(text));
                    if !options.iter().any(|(option, _)| option == value) {
                        *value = (options.first())
                            .map(|(option, _)| option.clone())
                            .ok_or("a choice has no options")?;
                    }
                    id
                }
                Control::Check { id, label, .. } => {
                    clean(label);
                    id
                }
                Control::Button { id, text, .. } => {
                    clean(text);
                    id
                }
            };
            if !ids.insert(id.clone()) {
                return Err(format!("two controls have the id {id:?}"));
            }
        }
        Ok(())
    }

    /// Whether there is something but `empty` under the controls.
    pub fn has_rows(&self) -> bool {
        self.canvas.is_some()
            || self.table.is_some()
            || self.total.is_some_and(|total| total > 0)
            || !self.rows.is_empty()
    }
}

impl Item {
    /// Checks one that is alone, with nothing under it.
    pub(crate) fn check(&mut self, permissions: &Permissions) -> Result<(), String> {
        clean(&mut self.text);
        clean(&mut self.detail);
        if let Some(badge) = &mut self.badge {
            clean(&mut badge.text);
        }
        if let Some(action) = &self.action {
            action.check(permissions)?;
        }
        self.buttons.truncate(MAX_COLUMNS);
        for button in &mut self.buttons {
            clean(&mut button.text);
            button.action.check(permissions)?;
        }
        Ok(())
    }

    /// Adds it to `rows` with the ones under it. serde_json limits how deep they go.
    fn flatten(
        mut self,
        parent: &str,
        depth: usize,
        permissions: &Permissions,
        rows: &mut Vec<Row>,
    ) -> Result<(), String> {
        self.check(permissions)?;
        let key = match parent.is_empty() {
            true => self.own_id().to_string(),
            false => format!("{parent}\n{}", self.own_id()),
        };
        let children = std::mem::take(&mut self.children);
        self.branch = !children.is_empty() || self.on_open.is_some();
        self.key = key.clone();
        self.depth = depth;
        rows.push(Row::Item(self));
        (children.into_iter()).try_for_each(|item| item.flatten(&key, depth + 1, permissions, rows))
    }

    /// The id the plugin gave it, or its text.
    pub fn own_id(&self) -> &str {
        self.id.as_deref().unwrap_or(&self.text)
    }
}

impl Table {
    fn check(&mut self, permissions: &Permissions) -> Result<(), String> {
        self.columns.truncate(MAX_COLUMNS);
        self.rows.truncate(MAX_ROWS);
        for column in &mut self.columns {
            clean(&mut column.title);
            column.width = column.width.map(|width| width.clamp(24, 1000));
        }
        for row in &mut self.rows {
            row.cells.truncate(self.columns.len());
            row.cells.iter_mut().for_each(|cell| clean(&mut cell.text));
            if let Some(action) = &row.action {
                action.check(permissions)?;
            }
        }
        Ok(())
    }
}

/// The rows that show, by their index: those that are not under a closed one. `is_open` says what
/// the user did with a row, by its [`Item::key`], if anything.
pub fn visible_rows(rows: &[Row], is_open: impl Fn(&str) -> Option<bool>) -> Vec<usize> {
    let mut visible = Vec::with_capacity(rows.len());
    let mut closed = None;
    for (index, row) in rows.iter().enumerate() {
        if let Row::Item(item) = row {
            if closed.is_some_and(|depth| item.depth > depth) {
                continue;
            }
            closed =
                (item.branch && !is_open(&item.key).unwrap_or(item.open)).then_some(item.depth);
        } else {
            closed = None;
        }
        visible.push(index);
    }
    visible
}

impl Action {
    pub(crate) fn check(&self, permissions: &Permissions) -> Result<(), String> {
        let long = match self {
            Action::Run(run) => return check_run(run, permissions),
            Action::Open { path, .. } => {
                return match !path.is_empty() && is_inside(path) {
                    true => Ok(()),
                    false => Err("a file it opens is not in the folder".into()),
                };
            }
            Action::Link { url } => {
                // The user sees where it goes, so nothing in it can hide.
                let web = Url::parse(url)
                    .is_ok_and(|address| matches!(address.scheme(), "http" | "https"));
                if !web || url.contains(is_invisible) {
                    return Err("a link is not an http:// or https:// address".into());
                }
                url.len()
            }
            Action::Copy { text } => text.len(),
            Action::Event { id, value } | Action::Command { id, value } => id.len() + value.len(),
        };
        match long > MAX_ACTION {
            true => Err("an action is too long".into()),
            false => Ok(()),
        }
    }
}

pub(crate) fn check_run(run: &Run, permissions: &Permissions) -> Result<(), String> {
    let programs = [&permissions.run, &permissions.run_in_folder];
    if !programs.iter().any(|names| names.contains(&run.program)) {
        return Err(format!("it has no permission to run {:?}", run.program));
    }
    // The user is shown what runs, so nothing in it can hide.
    let seen = (run.args.iter()).all(|text| !text.contains(is_invisible));
    match seen && is_inside(&run.dir) {
        true => Ok(()),
        false => Err("what it runs is not valid".into()),
    }
}

/// Whether `path`, from the open folder and with `/`, stays in it.
fn is_inside(path: &str) -> bool {
    // On Windows a `\\` or a drive would get out of the folder too, and no path has them there.
    !path.contains(['\\', ':'])
        && !path.contains(is_invisible)
        && (Path::new(path).components()).all(|part| matches!(part, Component::Normal(_)))
}

/// Leaves `text` in one line that can be shown.
pub(crate) fn clean(text: &mut String) {
    if text.chars().count() > MAX_TEXT {
        *text = text.chars().take(MAX_TEXT).collect();
        text.push('…');
    }
    if text.contains(is_invisible) {
        *text = text.replace(is_invisible, " ");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn read(answer: &str) -> Result<PanelContent, String> {
        let permissions = Permissions {
            run: vec!["npm".into()],
            run_in_folder: vec!["mvnw".into()],
            ..Permissions::default()
        };
        let mut content: PanelContent = serde_json::from_str(answer).unwrap();
        content.check(&permissions).map(|()| content)
    }

    #[test]
    fn the_content() {
        let content = read(
            r#"{"rows":[
            {"type":"heading","icon":"package","text":"shop","detail":"package.json"},
            {"type":"item","text":"de\nv","action":
                {"type":"run","program":"npm","args":["run","de v"],"dir":"a/b"}},
            {"type":"item","text":"x"}]}"#,
        );
        let run = Run {
            program: "npm".into(),
            args: vec!["run".into(), "de v".into()],
            dir: "a/b".into(),
        };
        assert_eq!(run.title(), "npm run \"de v\"");
        assert_eq!(run.dir_in(Path::new("/p")), Path::new("/p/a/b"));
        assert_eq!(
            content.unwrap().rows,
            [
                Row::Heading {
                    icon: Some(Icon::Package),
                    text: "shop".into(),
                    detail: "package.json".into(),
                },
                Row::Item(Item {
                    key: "de v".into(),
                    text: "de v".into(),
                    action: Some(Action::Run(run)),
                    ..Item::default()
                }),
                Row::Item(Item {
                    key: "x".into(),
                    text: "x".into(),
                    ..Item::default()
                }),
            ]
        );
        assert_eq!(read("{}"), Ok(PanelContent::default()));
    }

    fn act(action: serde_json::Value) -> Result<PanelContent, String> {
        let row = serde_json::json!({"type": "item", "text": "x", "action": action});
        read(&serde_json::json!({ "rows": [row] }).to_string())
    }

    #[test]
    fn it_runs_only_what_it_may_and_inside_the_folder() {
        let run = |program: &str, arg: &str, dir: &str| {
            act(serde_json::json!({"type": "run", "program": program, "args": [arg], "dir": dir}))
        };
        assert!(run("npm", "run", "").is_ok());
        assert!(run("npm", "run", "packages/a b").is_ok());
        assert!(run("mvnw", "test", "core").is_ok());
        for (program, arg, dir) in [
            ("sh", "run", ""),
            ("/usr/bin/npm", "run", ""),
            ("./mvnw", "test", ""),
            ("core/mvnw", "test", ""),
            ("mvnw", "test", "../other"),
            ("npm", "run", ".."),
            ("npm", "run", "a/../.."),
            ("npm", "run", "/etc"),
            ("npm", "run", "C:/x"),
            ("npm", "run", "..\\x"),
            ("npm", "a\u{202e}b", ""),
            ("npm", "a\nb", ""),
        ] {
            assert!(run(program, arg, dir).is_err(), "{program} {arg} {dir}");
        }
    }

    #[test]
    fn it_opens_only_files_of_the_folder_and_web_pages() {
        let open = |path: &str| act(serde_json::json!({"type": "open", "path": path, "line": 3}));
        assert!(open("src/a b.rs").is_ok());
        for path in ["", "..", "../x", "/etc/passwd", "a/../../x", "C:/x", "a\\b"] {
            assert!(open(path).is_err(), "{path}");
        }
        let link = |url: &str| act(serde_json::json!({"type": "link", "url": url}));
        assert!(link("https://a.example/x?y").is_ok());
        for url in [
            "",
            "a.example",
            "file:///etc/passwd",
            "javascript:x",
            "https://a\u{202e}b",
        ] {
            assert!(link(url).is_err(), "{url}");
        }
        let copy = |len: usize| act(serde_json::json!({"type": "copy", "text": "x".repeat(len)}));
        assert!(copy(MAX_ACTION).is_ok());
        assert!(copy(MAX_ACTION + 1).is_err());
    }

    #[test]
    fn rows_under_others() {
        let content = read(
            r#"{"rows":[
            {"type":"item","text":"a","id":"1","open":true,"children":[
                {"text":"b","children":[{"text":"c"}]},
                {"text":"d"}]},
            {"type":"item","text":"e","on_open":"more"},
            {"type":"heading","text":"f"},
            {"type":"item","text":"g"}]}"#,
        )
        .unwrap();
        let shown = |is_open: &dyn Fn(&str) -> Option<bool>| {
            let text = |index: usize| match &content.rows[index] {
                Row::Heading { text, .. } => text.clone(),
                Row::Item(item) => format!("{}{}", item.text, item.depth),
            };
            let rows = visible_rows(&content.rows, is_open);
            rows.into_iter().map(text).collect::<Vec<_>>().join(" ")
        };
        assert_eq!(shown(&|_| None), "a0 b1 d1 e0 f g0");
        assert_eq!(shown(&|_| Some(true)), "a0 b1 c2 d1 e0 f g0");
        assert_eq!(shown(&|id| (id == "1").then_some(false)), "a0 e0 f g0");
        assert_eq!(
            shown(&|id| (id == "1\nb").then_some(true)),
            "a0 b1 c2 d1 e0 f g0"
        );
        let Row::Item(item) = &content.rows[1] else {
            panic!("it is not an item");
        };
        assert_eq!((item.own_id(), item.branch), ("b", true));
        // What is under another one is checked too.
        let hidden = r#"{"rows":[{"type":"item","text":"a","children":[
            {"text":"b","action":{"type":"run","program":"sh"}}]}]}"#;
        assert!(read(hidden).is_err());
        let button = r#"{"rows":[{"type":"item","text":"a","buttons":[
            {"icon":"play","text":"b","action":{"type":"run","program":"sh"}}]}]}"#;
        assert!(read(button).is_err());
    }

    #[test]
    fn the_bar() {
        let bar = |item: &str| read(&format!(r#"{{"bar":[{item}],"select":true}}"#));
        let button = |action: &str| {
            bar(&format!(
                r#"{{"type":"button","icon":"cloud-off","text":"a\nb","action":{action},"pressed":true}}"#
            ))
        };
        let content = button(r#"{"type":"event","id":"a"}"#).unwrap();
        assert!(content.select);
        let BarItem::Button {
            icon,
            text,
            pressed: true,
            disabled: false,
            ..
        } = &content.bar[0]
        else {
            panic!("it is not a button");
        };
        assert_eq!((*icon, text.as_str()), (Icon::CloudOff, "a b"));
        assert!(button(r#"{"type":"run","program":"sh"}"#).is_err());
        for kind in ["refresh", "run", "fold", "separator", "space"] {
            assert!(bar(&format!(r#"{{"type":"{kind}"}}"#)).is_ok(), "{kind}");
        }
    }

    #[test]
    fn the_controls_and_tables() {
        let choice = |options: &str| {
            read(&format!(
                r#"{{"controls":[[{{"type":"choice","id":"a","options":{options},"value":"z"}}]]}}"#
            ))
        };
        let content = choice(r#"[["x","X\n"],["y","Y"]]"#).unwrap();
        let Control::Choice { options, value, .. } = &content.controls[0][0] else {
            panic!("it is not a choice");
        };
        assert_eq!((value.as_str(), options[0].1.as_str()), ("x", "X "));
        assert!(choice("[]").is_err());
        let twice =
            r#"{"controls":[[{"type":"text","id":"a"}],[{"type":"button","id":"a","text":"b"}]]}"#;
        assert!(read(twice).is_err());
        let table = read(
            r#"{"table":{"columns":[{"title":"a","width":5}],"rows":[{"cells":[{"text":"1"},{"text":"2"}]}]}}"#,
        );
        let table = table.unwrap().table.unwrap();
        assert_eq!(
            (table.columns[0].width, table.rows[0].cells.len()),
            (Some(24), 1)
        );
        let run = r#"{"table":{"rows":[{"action":{"type":"run","program":"sh"}}]}}"#;
        assert!(read(run).is_err());
    }

    #[test]
    fn long_texts_are_cut() {
        let mut text = "ñ".repeat(MAX_TEXT + 1);
        clean(&mut text);
        assert_eq!(text.chars().count(), MAX_TEXT + 1);
        assert!(text.ends_with('…'));
    }
}
