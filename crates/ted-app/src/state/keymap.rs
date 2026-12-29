//! The keymap (#219): the actions whose keys can be changed, the keys each map gives them (ted's
//! own, VS Code's and Eclipse's, on each system) and the keys of the user's over them. Plain
//! data: `views/keymap.rs` turns it into gpui bindings and draws the Keyboard page of Settings.
//!
//! Keys are written as gpui does (`ctrl-shift-k`, `ctrl-k ctrl-o` for a sequence), in one order of
//! modifiers ([`normalize`]). `settings.toml` has them as people write them (`Ctrl+Shift+K`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError, RwLock};

use rust_i18n::t;
use serde::ser::{Serialize, SerializeMap, Serializer};

/// The map the keys start from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BaseKeymap {
    /// ted's keys, most of them IntelliJ's.
    #[default]
    Ted,
    VsCode,
    Eclipse,
}

impl BaseKeymap {
    pub const ALL: [BaseKeymap; 3] = [BaseKeymap::Ted, BaseKeymap::VsCode, BaseKeymap::Eclipse];

    /// The name in `settings.toml`.
    pub fn key(self) -> &'static str {
        match self {
            BaseKeymap::Ted => "ted",
            BaseKeymap::VsCode => "vscode",
            BaseKeymap::Eclipse => "eclipse",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let text = text.trim().to_ascii_lowercase();
        BaseKeymap::ALL.into_iter().find(|base| base.key() == text)
    }

    /// The name in Settings: a product name, the same in every language.
    pub fn label(self) -> &'static str {
        match self {
            BaseKeymap::Ted => "ted",
            BaseKeymap::VsCode => "VS Code",
            BaseKeymap::Eclipse => "Eclipse",
        }
    }

    pub fn description(self) -> String {
        t!(format!("keymap.description.{}", self.key())).into_owned()
    }
}

/// The groups of the Keyboard page, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Search,
    Code,
    Editor,
    Window,
    Git,
    /// The commands of a plugin, by its name.
    Plugin(&'static str),
}

impl Group {
    /// The ones of ted.
    pub const ALL: [Group; 5] = [
        Group::Search,
        Group::Code,
        Group::Editor,
        Group::Window,
        Group::Git,
    ];

    pub fn label(self) -> String {
        match self {
            Group::Search => t!("keymap.group.search"),
            Group::Code => t!("keymap.group.code"),
            Group::Editor => t!("keymap.group.editor"),
            Group::Window => t!("keymap.group.window"),
            Group::Git => t!("keymap.group.git"),
            Group::Plugin(name) => name.into(),
        }
        .into_owned()
    }
}

/// Where the keys of an action work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Anywhere in the window.
    Window,
    /// With the focus in the editor.
    Editor,
    /// In the editor and in its find bar.
    Find,
}

impl Scope {
    /// The gpui key contexts of the bindings.
    pub fn contexts(self) -> &'static [Option<&'static str>] {
        match self {
            Scope::Window => &[None],
            Scope::Editor => &[Some("Editor")],
            Scope::Find => &[Some("Editor"), Some("FindBar")],
        }
    }
}

/// An action whose keys can be changed.
#[derive(Debug, PartialEq, Eq)]
pub struct Command {
    /// The name in `settings.toml`, and the `shortcuts.action.*` text of its label.
    pub id: &'static str,
    /// The name of the gpui action.
    pub action: &'static str,
    pub group: Group,
    pub scope: Scope,
    /// The keys of each map, apart by ` | `: the first one is the one shown. Empty for none.
    ted: &'static str,
    /// `None` for ted's.
    vscode: Option<&'static str>,
    eclipse: Option<&'static str>,
    /// What it is of a plugin. Its id is the one there.
    pub plugin: Option<PluginTitle>,
}

/// What a command of a plugin does, with its title.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginTitle {
    /// Shows this panel.
    Panel(&'static str),
    /// The plugin does it.
    Command(&'static str),
}

impl Command {
    pub fn label(&self) -> String {
        match self.plugin {
            Some(PluginTitle::Panel(title)) => t!("keymap.show_panel", name = title).into_owned(),
            Some(PluginTitle::Command(title)) => title.into(),
            None => t!(format!("shortcuts.action.{}", self.id)).into_owned(),
        }
    }

    /// The keys `base` gives it, the one shown first.
    fn base_keys(&self, base: BaseKeymap) -> impl Iterator<Item = String> + use<> {
        let keys = match base {
            BaseKeymap::Ted => self.ted,
            BaseKeymap::VsCode => self.vscode.unwrap_or(self.ted),
            BaseKeymap::Eclipse => self.eclipse.unwrap_or(self.ted),
        };
        keys.split(" | ").filter_map(normalize)
    }
}

/// `other` on Linux and Windows, `mac` on macOS.
const fn os(other: &'static str, mac: &'static str) -> &'static str {
    if cfg!(target_os = "macos") {
        mac
    } else {
        other
    }
}

/// VS Code has other keys on Linux and Windows for a few actions: its own ones first, and the
/// others too, which are free.
const fn three(linux: &'static str, windows: &'static str, mac: &'static str) -> &'static str {
    if cfg!(target_os = "windows") {
        windows
    } else {
        os(linux, mac)
    }
}

const fn command(
    id: &'static str,
    action: &'static str,
    group: Group,
    scope: Scope,
    ted: &'static str,
) -> Command {
    Command {
        id,
        action,
        group,
        scope,
        ted,
        vscode: None,
        eclipse: None,
        plugin: None,
    }
}

impl Command {
    const fn vscode(mut self, keys: &'static str) -> Self {
        self.vscode = Some(keys);
        self
    }

    const fn eclipse(mut self, keys: &'static str) -> Self {
        self.eclipse = Some(keys);
        self
    }
}

/// Every action whose keys can be changed, in the order of the Keyboard page. The keys of VS Code
/// are those of its default keybindings on each system, and Eclipse's those of the `plugin.xml`
/// files of its platform and its Java tools. Copy, cut, paste, undo, save, F1 and the keys that
/// move the cursor are the same in the three and stay out of it.
#[rustfmt::skip]
pub const COMMANDS: &[Command] = &[
    command("search", "ted::OpenSearch", Group::Search, Scope::Window, os("ctrl-k", "cmd-k"))
        .vscode(os("ctrl-p | ctrl-shift-p", "cmd-p | cmd-shift-p"))
        .eclipse(os("ctrl-shift-r | ctrl-3", "cmd-shift-r | cmd-3")),
    command("find", "find::OpenFind", Group::Search, Scope::Find, os("ctrl-f", "cmd-f")),
    command("replace", "find::OpenReplace", Group::Search, Scope::Find, os("ctrl-r | ctrl-h", "cmd-r | cmd-alt-f"))
        .vscode(os("ctrl-h", "cmd-alt-f"))
        .eclipse(os("ctrl-r", "cmd-r")),
    command("find_next", "find::FindNext", Group::Search, Scope::Find, "f3")
        .vscode(os("f3", "f3 | cmd-g"))
        .eclipse(os("ctrl-k", "cmd-k")),
    command("find_previous", "find::FindPrevious", Group::Search, Scope::Find, "shift-f3")
        .vscode(os("shift-f3", "shift-f3 | cmd-shift-g"))
        .eclipse(os("ctrl-shift-k", "cmd-shift-k")),
    command("find_in_files", "find_files::OpenFindInFiles", Group::Search, Scope::Window, os("ctrl-shift-f", "cmd-shift-f"))
        .eclipse("ctrl-h"),
    command("replace_in_files", "find_files::OpenReplaceInFiles", Group::Search, Scope::Window, os("ctrl-shift-r", "cmd-shift-r"))
        .vscode(os("ctrl-shift-h", "cmd-shift-h"))
        .eclipse(""),

    command("go_to_definition", "ted::GoToDefinition", Group::Code, Scope::Window, "f12")
        .eclipse("f3"),
    command("go_to_implementations", "ted::GoToImplementations", Group::Code, Scope::Window, os("ctrl-alt-b", "cmd-alt-b"))
        .vscode(os("ctrl-f12", "cmd-f12"))
        .eclipse(os("ctrl-t", "cmd-t")),
    command("find_usages", "ted::FindUsages", Group::Code, Scope::Window, "alt-f7 | shift-f12")
        .vscode("shift-f12")
        .eclipse(os("ctrl-shift-g", "cmd-shift-g")),
    command("file_symbols", "ted::GoToFileSymbol", Group::Code, Scope::Window, os("ctrl-f12", "cmd-f12"))
        .vscode(os("ctrl-shift-o", "cmd-shift-o"))
        .eclipse(os("ctrl-o", "cmd-o")),
    command("folder_symbols", "ted::GoToFolderSymbol", Group::Code, Scope::Window, os("ctrl-t", "cmd-t"))
        .eclipse(os("ctrl-shift-t", "cmd-shift-t")),
    command("complete", "telaio_editor_completion::ShowCompletion", Group::Code, Scope::Editor, "ctrl-space"),
    command("format_file", "ted::FormatFile", Group::Code, Scope::Window, os("ctrl-alt-l", "cmd-alt-l"))
        .vscode(three("ctrl-shift-i | alt-shift-f", "alt-shift-f", "alt-shift-f"))
        .eclipse(os("ctrl-shift-f", "cmd-shift-f")),
    command("navigate_back", "ted::NavigateBack", Group::Code, Scope::Window, os("alt-left", "ctrl--"))
        .vscode(three("alt-left | ctrl-alt--", "alt-left", "ctrl--"))
        .eclipse(os("alt-left", "cmd-alt-left")),
    command("navigate_forward", "ted::NavigateForward", Group::Code, Scope::Window, os("alt-right", "ctrl-shift--"))
        .vscode(three("alt-right | ctrl-shift--", "alt-right", "ctrl-shift--"))
        .eclipse(os("alt-right", "cmd-alt-right")),

    command("duplicate_line", "editor::DuplicateLine", Group::Editor, Scope::Editor, os("ctrl-d", "cmd-d"))
        .vscode(three("ctrl-alt-shift-down | alt-shift-down", "alt-shift-down", "alt-shift-down"))
        .eclipse(os("ctrl-alt-down", "cmd-alt-down")),
    command("delete_line", "editor::DeleteLine", Group::Editor, Scope::Editor, os("ctrl-alt-d", "cmd-alt-d"))
        .vscode(os("ctrl-shift-k", "cmd-shift-k"))
        .eclipse(os("ctrl-d", "cmd-d")),
    command("select_line", "editor::SelectLine", Group::Editor, Scope::Editor, os("ctrl-l", "cmd-l"))
        .eclipse(""),
    command("goto", "goto::OpenGoto", Group::Editor, Scope::Editor, "ctrl-g")
        .eclipse(os("ctrl-l", "cmd-l")),
    command("move_line_up", "editor::MoveLineUp", Group::Editor, Scope::Editor, "alt-up"),
    command("move_line_down", "editor::MoveLineDown", Group::Editor, Scope::Editor, "alt-down"),
    command("toggle_comment", "editor::ToggleComment", Group::Editor, Scope::Editor, os("ctrl-/", "cmd-/"))
        .eclipse(os("ctrl-/ | ctrl-7 | ctrl-shift-c", "cmd-/ | cmd-7 | cmd-shift-c")),
    command("line_below", "editor::InsertLineBelow", Group::Editor, Scope::Editor, os("ctrl-enter", "cmd-enter"))
        .eclipse("shift-enter"),
    command("line_above", "editor::InsertLineAbove", Group::Editor, Scope::Editor, os("ctrl-shift-enter", "cmd-shift-enter")),
    command("indent_line", "editor::IndentLine", Group::Editor, Scope::Editor, os("ctrl-]", "cmd-]")),
    command("outdent_line", "editor::OutdentLine", Group::Editor, Scope::Editor, os("ctrl-[", "cmd-[")),
    command("next_occurrence", "editor::SelectNextOccurrence", Group::Editor, Scope::Editor, os("alt-j", "ctrl-j"))
        .vscode(os("ctrl-d", "cmd-d")),
    command("unselect_occurrence", "editor::UnselectOccurrence", Group::Editor, Scope::Editor, os("alt-shift-j", "ctrl-shift-j")),
    // The shifted characters too: where the platform reports those instead.
    command("fold", "editor::FoldBlock", Group::Editor, Scope::Editor, os("ctrl-shift-[ | ctrl-{", "cmd-alt-[")),
    command("unfold", "editor::UnfoldBlock", Group::Editor, Scope::Editor, os("ctrl-shift-] | ctrl-}", "cmd-alt-]")),
    command("toggle_wrap", "editor::ToggleWrap", Group::Editor, Scope::Editor, "alt-z")
        .eclipse(os("alt-shift-y", "cmd-alt-y")),
    command("change_language", "ted::ChangeLanguage", Group::Editor, Scope::Window, "alt-l"),
    command("markdown_view", "ted::CycleMarkdownView", Group::Editor, Scope::Window, os("ctrl-shift-v", "cmd-shift-v")),
    command("zoom_in", "ted::ZoomIn", Group::Editor, Scope::Window, os("ctrl-= | ctrl-+", "cmd-= | cmd-+")),
    command("zoom_out", "ted::ZoomOut", Group::Editor, Scope::Window, os("ctrl--", "cmd--")),
    command("zoom_reset", "ted::ZoomReset", Group::Editor, Scope::Window, os("ctrl-0", "cmd-0")),

    command("new_file", "ted::NewFile", Group::Window, Scope::Window, os("ctrl-n", "cmd-n")),
    command("new_window", "ted::NewWindow", Group::Window, Scope::Window, os("ctrl-shift-n", "cmd-shift-n")),
    command("open_file", "ted::OpenFile", Group::Window, Scope::Window, os("ctrl-o", "cmd-o"))
        .eclipse(""),
    command("open_folder", "ted::OpenFolder", Group::Window, Scope::Window, os("ctrl-shift-o", "cmd-shift-o"))
        .vscode(os("ctrl-k ctrl-o", "cmd-k cmd-o")),
    command("switcher", "ted::OpenSwitcher", Group::Window, Scope::Window, os("ctrl-p", "cmd-p"))
        .vscode("ctrl-r"),
    command("close_tab", "ted::CloseTab", Group::Window, Scope::Window, os("ctrl-w", "cmd-w")),
    command("next_tab", "ted::NextTab", Group::Window, Scope::Window, "ctrl-tab"),
    command("previous_tab", "ted::PreviousTab", Group::Window, Scope::Window, "ctrl-shift-tab"),
    // gpui names the menu key `menu` on Linux and Windows; Macs have none.
    command("tab_menu", "ted::OpenContextMenu", Group::Window, Scope::Window, "shift-f10 | menu"),
    command("toggle_explorer", "ted::ToggleExplorer", Group::Window, Scope::Window, os("alt-1", "ctrl-1"))
        .vscode(os("ctrl-b", "cmd-b")),
    command("reveal_in_explorer", "ted::RevealInExplorer", Group::Window, Scope::Window, "alt-f1")
        .eclipse(os("alt-shift-w", "cmd-alt-w")),
    command("copy_path", "ted::CopyPath", Group::Window, Scope::Window, os("ctrl-alt-c", "cmd-alt-c")),
    command("reveal", "ted::RevealInFileManager", Group::Window, Scope::Window, os("ctrl-alt-r", "cmd-alt-r")),
    command("settings", "ted::OpenSettings", Group::Window, Scope::Window, os("ctrl-,", "cmd-,")),

    command("toggle_git", "ted::ToggleGit", Group::Git, Scope::Window, os("alt-2", "ctrl-2"))
        .vscode("ctrl-shift-g"),
    command("pull", "ted::GitPull", Group::Git, Scope::Window, os("ctrl-alt-p", "cmd-alt-p")),
    command("push", "ted::GitPush", Group::Git, Scope::Window, os("ctrl-shift-k", "cmd-shift-k"))
        .vscode("")
        .eclipse(""),
    command("new_branch", "ted::NewBranch", Group::Git, Scope::Window, os("ctrl-alt-n", "cmd-alt-n")),
];

/// The panels and the commands of the plugins. They are kept for the life of the process, once each.
static PLUGIN_COMMANDS: RwLock<Vec<&'static Command>> = RwLock::new(Vec::new());

/// A panel or a command of a plugin, to be in the keymap.
pub struct PluginEntry {
    /// The plugin and the panel or the command, with a `/`: no command of ted has one.
    pub id: String,
    pub plugin: String,
    pub title: String,
    pub is_panel: bool,
    /// The keys it suggests on this system, written as in `settings.toml`.
    pub keys: Option<String>,
}

/// Makes `entries` the commands of the plugins, instead of the ones before.
pub fn set_plugin_commands(entries: Vec<PluginEntry>) {
    let mut commands = PLUGIN_COMMANDS
        .write()
        .unwrap_or_else(PoisonError::into_inner);
    let new = entries.into_iter().map(|entry| {
        let keys = entry.keys.as_deref().and_then(|keys| {
            let read = parse_text(keys);
            if read.is_none() {
                log::warn!("{}: {keys:?} are not keys, ignored", entry.id);
            }
            read
        });
        let command = Command {
            id: keep(&entry.id),
            action: match entry.is_panel {
                true => "ted::ShowPluginPanel",
                false => "ted::RunPluginCommand",
            },
            group: Group::Plugin(keep(&entry.plugin)),
            scope: Scope::Window,
            ted: keep(&keys.unwrap_or_default()),
            vscode: None,
            eclipse: None,
            plugin: Some(match entry.is_panel {
                true => PluginTitle::Panel(keep(&entry.title)),
                false => PluginTitle::Command(keep(&entry.title)),
            }),
        };
        match commands.iter().find(|known| ***known == command) {
            Some(known) => *known,
            None => Box::leak(Box::new(command)),
        }
    });
    *commands = new.collect();
}

/// `text` for the life of the process. The same text is kept once.
fn keep(text: &str) -> &'static str {
    static KEPT: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
    let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(known) = kept.get(text) {
        return known;
    }
    let text: &'static str = Box::leak(text.into());
    kept.insert(text);
    text
}

/// The commands of ted and then the plugins'.
pub fn commands() -> Vec<&'static Command> {
    let plugins = PLUGIN_COMMANDS
        .read()
        .unwrap_or_else(PoisonError::into_inner);
    COMMANDS.iter().chain(plugins.iter().copied()).collect()
}

/// The command named `id`.
pub fn find(id: &str) -> Option<&'static Command> {
    commands().into_iter().find(|command| command.id == id)
}

/// The keys of each command, the one shown first.
pub type Resolved = Vec<(&'static Command, Vec<String>)>;

/// The `[keymap]` table of `settings.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Keymap {
    pub base: BaseKeymap,
    /// The keys of the user's by command, normalized. Empty for none.
    pub custom: BTreeMap<&'static str, String>,
}

/// Another command that has the keys asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Owner {
    pub id: &'static str,
    /// Whether it keeps other keys without these.
    pub keeps_others: bool,
}

impl Keymap {
    /// The keys of each command, the one shown first. No two commands share keys, and none starts
    /// another one's sequence: the user's keys win over the map's, and the map's over the ones a
    /// plugin suggests. A command whose shown keys are taken is left with none, as Settings says
    /// when they are taken.
    pub fn resolve(&self) -> Resolved {
        let mut resolved: Resolved = (commands().into_iter())
            .map(|command| (command, Vec::new()))
            .collect();
        let mut taken: Vec<String> = Vec::new();
        for (command, keys) in &mut resolved {
            if let Some(custom) = self.custom.get(command.id)
                && !custom.is_empty()
                && !taken.iter().any(|other| collide(other, custom))
            {
                taken.push(custom.clone());
                keys.push(custom.clone());
            }
        }
        // The keys shown go before the other ones: Ctrl+H replaces in ted and VS Code alone.
        for (plugins, shown) in [(false, true), (false, false), (true, true)] {
            for (command, keys) in &mut resolved {
                if command.plugin.is_some() != plugins
                    || self.custom.contains_key(command.id)
                    || (!shown && keys.is_empty())
                {
                    continue;
                }
                let base: Vec<String> = command.base_keys(self.base).collect();
                let candidates = match shown {
                    true => base.into_iter().take(1).collect::<Vec<_>>(),
                    false => base.into_iter().skip(1).collect(),
                };
                for candidate in candidates {
                    if !taken.iter().any(|other| collide(other, &candidate)) {
                        taken.push(candidate.clone());
                        keys.push(candidate);
                    }
                }
            }
        }
        resolved
    }

    /// The keys the map alone shows for `command`.
    pub fn base_key(&self, command: &Command) -> Option<String> {
        command.base_keys(self.base).next()
    }

    /// Another command that has `keys`, or a sequence that starts with them.
    pub fn owner(&self, id: &str, keys: &str) -> Option<Owner> {
        let resolved = self.resolve();
        let (command, held) = resolved.iter().find(|(command, held)| {
            command.id != id && held.iter().any(|key| collide(key, keys))
        })?;
        Some(Owner {
            id: command.id,
            keeps_others: !collide(&held[0], keys),
        })
    }

    /// Gives `keys` to `id`, empty for none, taking them from whoever has them. The keys of the
    /// map are not kept as the user's.
    pub fn assign(&mut self, id: &'static str, keys: String) {
        // One of the user's would win over the map's again: it is left with none.
        for (other, custom) in &mut self.custom {
            if *other != id && !keys.is_empty() && collide(custom, &keys) {
                custom.clear();
            }
        }
        self.custom.remove(id);
        let resolved = self.resolve();
        let from_map = (resolved.iter().find(|(command, _)| command.id == id))
            .and_then(|(_, keys)| keys.first().cloned());
        if from_map.unwrap_or_default() != keys {
            self.custom.insert(id, keys);
        }
    }

    /// Reads the `[keymap]` table. An unknown command and keys that say nothing are left out.
    pub fn parse(table: &toml::Table) -> Self {
        let Some(keymap) = table.get("keymap").and_then(toml::Value::as_table) else {
            return Keymap::default();
        };
        let base = keymap
            .get("base")
            .and_then(toml::Value::as_str)
            .and_then(BaseKeymap::parse)
            .unwrap_or_default();
        let mut custom = BTreeMap::new();
        for (id, value) in keymap
            .get("custom")
            .and_then(toml::Value::as_table)
            .into_iter()
            .flatten()
        {
            let keys = value.as_str().and_then(|text| match text.trim() {
                "" => Some(String::new()),
                text => parse_text(text),
            });
            // The plugins are not loaded yet, or one is off: its keys are kept for when it is back.
            let known = match id.contains('/') {
                true => Some(keep(id)),
                false => find(id).map(|command| command.id),
            };
            match (known, keys) {
                (Some(id), Some(keys)) => {
                    custom.insert(id, keys);
                }
                _ => log::warn!("settings.toml: keymap.custom.{id} is not valid, ignored"),
            }
        }
        Keymap { base, custom }
    }
}

impl Serialize for Keymap {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("base", self.base.key())?;
        if !self.custom.is_empty() {
            let custom: BTreeMap<&str, String> = self
                .custom
                .iter()
                .map(|(id, keys)| (*id, file_text(keys)))
                .collect();
            map.serialize_entry("custom", &custom)?;
        }
        map.end()
    }
}

/// Whether two keys cannot both be used: they are the same, or one starts the other's sequence.
fn collide(one: &str, other: &str) -> bool {
    if one.is_empty() || other.is_empty() {
        return false;
    }
    let (mut one, mut other) = (one.split(' '), other.split(' '));
    loop {
        match (one.next(), other.next()) {
            (Some(one), Some(other)) if one != other => return false,
            (Some(_), Some(_)) => {}
            _ => return true,
        }
    }
}

/// One keystroke: its modifiers and its key.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stroke {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    /// Command on macOS, the Windows or Super key elsewhere.
    pub cmd: bool,
    pub key: String,
}

impl Stroke {
    /// Reads one keystroke, its parts apart by `separator`: gpui's `-` or the `+` of
    /// `settings.toml`. The key itself may be the separator (`ctrl--`, `Ctrl++`).
    fn parse(text: &str, separator: char) -> Option<Stroke> {
        let mut stroke = Stroke::default();
        let mut rest = text;
        while let Some(at) = rest.find(separator).filter(|at| *at > 0) {
            let (name, after) = (&rest[..at], &rest[at + 1..]);
            if after.is_empty() {
                return None;
            }
            match name.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => stroke.ctrl = true,
                "alt" | "option" => stroke.alt = true,
                "shift" => stroke.shift = true,
                "cmd" | "command" | "super" | "win" => stroke.cmd = true,
                _ => return None,
            }
            rest = after;
        }
        let key = rest.to_lowercase();
        let single = key.chars().count() == 1;
        if !(single || function_key(&key) || NAMED_KEYS.contains(&key.as_str())) {
            return None;
        }
        stroke.key = key;
        Some(stroke)
    }

    /// As gpui writes it, the modifiers always in the same order.
    pub fn to_gpui(&self) -> String {
        let mut text = String::new();
        for (on, name) in [
            (self.ctrl, "ctrl-"),
            (self.alt, "alt-"),
            (self.shift, "shift-"),
            (self.cmd, "cmd-"),
        ] {
            if on {
                text.push_str(name);
            }
        }
        text.push_str(&self.key);
        text
    }

    /// Whether it can be a shortcut: without Ctrl, Alt or Cmd it would take a key from typing,
    /// but for the function keys.
    pub fn is_shortcut(&self) -> bool {
        self.ctrl || self.alt || self.cmd || function_key(&self.key)
    }
}

/// The keys with a name that a shortcut may have.
const NAMED_KEYS: [&str; 15] = [
    "enter",
    "space",
    "tab",
    "escape",
    "backspace",
    "delete",
    "insert",
    "home",
    "end",
    "pageup",
    "pagedown",
    "up",
    "down",
    "left",
    "right",
];

fn function_key(key: &str) -> bool {
    key == "menu"
        || key
            .strip_prefix('f')
            .and_then(|number| number.parse::<u8>().ok())
            .is_some_and(|number| (1..=24).contains(&number))
}

fn strokes(keys: &str) -> Vec<Stroke> {
    keys.split(' ')
        .filter_map(|stroke| Stroke::parse(stroke, '-'))
        .collect()
}

/// Keys written as gpui does, with the modifiers in order. `None` when they say nothing.
fn normalize(keys: &str) -> Option<String> {
    let parsed: Option<Vec<String>> = keys
        .split_whitespace()
        .map(|stroke| Stroke::parse(stroke, '-').map(|stroke| stroke.to_gpui()))
        .collect();
    parsed
        .filter(|strokes| !strokes.is_empty())
        .map(|strokes| strokes.join(" "))
}

/// The keys of a text of `settings.toml` (`Ctrl+K Ctrl+O`).
fn parse_text(text: &str) -> Option<String> {
    let parsed: Option<Vec<String>> = text
        .split_whitespace()
        .map(|stroke| Stroke::parse(stroke, '+').map(|stroke| stroke.to_gpui()))
        .collect();
    parsed
        .filter(|strokes| !strokes.is_empty())
        .map(|strokes| strokes.join(" "))
}

/// A word with its first letter in upper case.
fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The keys as `settings.toml` has them: in words, the same on every language and system.
fn file_text(keys: &str) -> String {
    let words = |stroke: Stroke| {
        let mut words = Vec::new();
        for (on, name) in [
            (stroke.ctrl, "Ctrl"),
            (stroke.alt, "Alt"),
            (stroke.shift, "Shift"),
            (stroke.cmd, "Cmd"),
        ] {
            if on {
                words.push(name.to_string());
            }
        }
        words.push(capitalized(&stroke.key));
        words.join("+")
    };
    let texts: Vec<String> = strokes(keys).into_iter().map(words).collect();
    texts.join(" ")
}

/// The name of a key as it is shown.
fn key_name(key: &str) -> String {
    match key {
        "up" => "\u{2191}".into(),
        "down" => "\u{2193}".into(),
        "left" => "\u{2190}".into(),
        "right" => "\u{2192}".into(),
        "enter" => t!("keymap.key.enter").into_owned(),
        "space" => t!("keymap.key.space").into_owned(),
        "pageup" => "PgUp".into(),
        "pagedown" => "PgDn".into(),
        "escape" => "Esc".into(),
        key => capitalized(key),
    }
}

/// The names of a stroke's keys, in words, as the shortcuts sheet has them.
fn stroke_names(stroke: &Stroke) -> Vec<String> {
    let mac = cfg!(target_os = "macos");
    let mut names = Vec::new();
    for (on, name) in [
        (stroke.ctrl, "Ctrl"),
        (stroke.alt, if mac { "Option" } else { "Alt" }),
        (stroke.shift, "Shift"),
        (stroke.cmd, if mac { "Cmd" } else { "Super" }),
    ] {
        if on {
            names.push(name.to_string());
        }
    }
    names.push(key_name(&stroke.key));
    names
}

/// The keys as they are shown in a text, a menu or a chip: `Ctrl+Shift+K`, `⇧⌘K` on macOS.
pub fn display(keys: &str) -> String {
    let shown = |stroke: Stroke| {
        if !cfg!(target_os = "macos") {
            return stroke_names(&stroke).join("+");
        }
        let mut text = String::new();
        for (on, glyph) in [
            (stroke.ctrl, '\u{2303}'),
            (stroke.alt, '\u{2325}'),
            (stroke.shift, '\u{21e7}'),
            (stroke.cmd, '\u{2318}'),
        ] {
            if on {
                text.push(glyph);
            }
        }
        text.push_str(&key_name(&stroke.key));
        text
    };
    let texts: Vec<String> = strokes(keys).into_iter().map(shown).collect();
    texts.join(" ")
}

/// The keys in use, by command: the texts of the menus, the tooltips and the shortcuts sheet read
/// them. Process wide, as the language.
static ACTIVE: RwLock<Resolved> = RwLock::new(Vec::new());

/// Makes `resolved` ([`Keymap::resolve`]) the keys every text shows.
pub fn set_active(resolved: Resolved) {
    if let Ok(mut active) = ACTIVE.write() {
        *active = resolved;
    }
}

/// The keys the command `id` shows now, as gpui writes them.
fn active_key(id: &str) -> Option<String> {
    let active = ACTIVE.read().ok()?;
    match active.is_empty() {
        // Before the settings are applied, and in the tests.
        true => find(id)?.base_keys(BaseKeymap::Ted).next(),
        false => {
            let (_, keys) = active.iter().find(|(command, _)| command.id == id)?;
            keys.first().cloned()
        }
    }
}

/// The keys of the command `id` for a menu, empty when it has none.
pub fn hint(id: &str) -> String {
    active_key(id)
        .map(|keys| display(&keys))
        .unwrap_or_default()
}

/// The keys of the command `id` inside a sentence, or that it has none.
pub fn mention(id: &str) -> String {
    match hint(id) {
        keys if keys.is_empty() => format!("({})", t!("keymap.none_inline")),
        keys => keys,
    }
}

/// `text` with the keys of the command `id` in brackets, when it has some.
pub fn with_keys(text: impl std::fmt::Display, id: &str) -> String {
    match hint(id) {
        keys if keys.is_empty() => text.to_string(),
        keys => format!("{text} ({keys})"),
    }
}

/// The keys of the command `id` one by one, for the chips of the shortcuts sheet.
pub fn chips(id: &str) -> Vec<String> {
    let keys = active_key(id).unwrap_or_default();
    strokes(&keys).iter().flat_map(stroke_names).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(keymap: &Keymap, id: &str) -> String {
        let resolved = keymap.resolve();
        let (_, keys) = (resolved.iter().find(|(command, _)| command.id == id))
            .unwrap_or_else(|| panic!("no command {id}"));
        keys.first().cloned().unwrap_or_default()
    }

    fn keymap(base: BaseKeymap) -> Keymap {
        Keymap {
            base,
            ..Keymap::default()
        }
    }

    #[test]
    fn the_commands_have_one_id_a_label_and_keys_that_read() {
        for (index, command) in COMMANDS.iter().enumerate() {
            assert!(!command.label().contains("shortcuts."), "{}", command.id);
            assert!(!COMMANDS[..index].iter().any(|other| other.id == command.id));
            for keys in [Some(command.ted), command.vscode, command.eclipse] {
                for key in keys
                    .unwrap_or_default()
                    .split(" | ")
                    .filter(|key| !key.is_empty())
                {
                    assert!(normalize(key).is_some(), "{}: {key}", command.id);
                }
            }
        }
    }

    #[test]
    fn no_map_gives_the_same_keys_twice() {
        for base in BaseKeymap::ALL {
            let mut all: Vec<(&str, String)> = Vec::new();
            for command in COMMANDS {
                for key in command.base_keys(base) {
                    if let Some((other, _)) = all.iter().find(|(_, held)| collide(held, &key)) {
                        panic!("{base:?}: {key} is both {other} and {}", command.id);
                    }
                    all.push((command.id, key));
                }
            }
        }
    }

    #[test]
    fn each_map_has_its_keys() {
        if cfg!(target_os = "macos") {
            return;
        }
        let eclipse = keymap(BaseKeymap::Eclipse);
        assert_eq!(shown(&eclipse, "go_to_definition"), "f3");
        assert_eq!(shown(&eclipse, "delete_line"), "ctrl-d");
        assert_eq!(shown(&eclipse, "open_file"), "");
        assert_eq!(shown(&eclipse, "move_line_up"), "alt-up");
        let vscode = keymap(BaseKeymap::VsCode);
        assert_eq!(shown(&vscode, "search"), "ctrl-p");
        assert_eq!(shown(&vscode, "open_folder"), "ctrl-k ctrl-o");
        assert_eq!(shown(&Keymap::default(), "find_usages"), "alt-f7");
    }

    #[test]
    fn the_users_keys_win_and_leave_the_other_without() {
        let mut keymap = keymap(BaseKeymap::Ted);
        let taken = shown(&keymap, "duplicate_line");
        assert_eq!(
            keymap.owner("find_usages", &taken),
            Some(Owner {
                id: "duplicate_line",
                keeps_others: false
            })
        );
        keymap.assign("find_usages", taken.clone());
        assert_eq!(shown(&keymap, "find_usages"), taken);
        assert_eq!(shown(&keymap, "duplicate_line"), "");
        // Back to the map: both have theirs, and nothing is kept.
        keymap.assign("find_usages", "alt-f7".into());
        assert_eq!(keymap, Keymap::default());
        assert_eq!(shown(&keymap, "duplicate_line"), taken);
    }

    #[test]
    fn taking_the_users_key_of_another_leaves_it_with_none() {
        let mut keymap = Keymap::default();
        keymap.assign("push", "ctrl-alt-k".into());
        keymap.assign("pull", "ctrl-alt-k".into());
        assert_eq!(shown(&keymap, "pull"), "ctrl-alt-k");
        assert_eq!(keymap.custom.get("push").map(String::as_str), Some(""));
        keymap.assign("open_file", String::new());
        assert_eq!(shown(&keymap, "open_file"), "");
    }

    #[test]
    fn a_second_key_is_taken_and_the_first_kept() {
        let mut keymap = Keymap::default();
        let owner = keymap
            .owner("push", "shift-f12")
            .unwrap_or_else(|| panic!("no owner"));
        assert_eq!((owner.id, owner.keeps_others), ("find_usages", true));
        keymap.assign("push", "shift-f12".into());
        assert_eq!(shown(&keymap, "find_usages"), "alt-f7");
    }

    /// One test for all of it: the commands of the plugins are of the whole process.
    #[test]
    fn the_panels_of_the_plugins() {
        let panel = |id: &str, keys: &str| PluginEntry {
            id: id.into(),
            plugin: "Tests".into(),
            title: "tests".into(),
            is_panel: !id.ends_with("wrong"),
            keys: Some(keys.into()),
        };
        let (free, taken) = ("ctrl-alt-shift-f9", "alt-2");
        set_plugin_commands(vec![
            panel("t/free", "Ctrl+Alt+Shift+F9"),
            panel(
                "t/taken",
                if cfg!(target_os = "macos") {
                    "Ctrl+2"
                } else {
                    "Alt+2"
                },
            ),
            panel("t/wrong", "Hyper+1"),
        ]);
        let mut keymap = Keymap::default();
        assert_eq!(shown(&keymap, "t/free"), free);
        assert_eq!(shown(&keymap, "t/taken"), "");
        assert_eq!(shown(&keymap, "t/wrong"), "");
        if !cfg!(target_os = "macos") {
            assert_eq!(shown(&keymap, "toggle_git"), taken);
        }
        // Other keys, which wait in the file while the plugin is not there.
        keymap.assign(keep("t/free"), "ctrl-alt-shift-f8".into());
        let text = toml::to_string(&BTreeMap::from([("keymap", &keymap)])).unwrap_or_default();
        set_plugin_commands(Vec::new());
        assert!(find("t/free").is_none());
        let table: toml::Table = text.parse().unwrap_or_default();
        let read = Keymap::parse(&table);
        assert_eq!(read, keymap);
        set_plugin_commands(vec![panel("t/free", "Ctrl+Alt+Shift+F9")]);
        assert_eq!(shown(&read, "t/free"), "ctrl-alt-shift-f8");
        set_plugin_commands(Vec::new());
    }

    #[test]
    fn a_sequence_collides_with_its_start() {
        assert!(collide("ctrl-k ctrl-o", "ctrl-k"));
        assert!(collide("ctrl-k", "ctrl-k ctrl-o"));
        assert!(!collide("ctrl-k ctrl-o", "ctrl-k ctrl-s"));
        assert!(!collide("", "ctrl-k"));
    }

    #[test]
    fn keys_read_and_write_as_people_do() {
        for (text, keys) in [
            ("Ctrl+Shift+K", "ctrl-shift-k"),
            ("shift+ctrl+k", "ctrl-shift-k"),
            ("Ctrl+K Ctrl+O", "ctrl-k ctrl-o"),
            ("Ctrl++", "ctrl-+"),
            ("Ctrl+-", "ctrl--"),
            ("Alt+F7", "alt-f7"),
            ("Alt+Left", "alt-left"),
            ("Ctrl+ñ", "ctrl-ñ"),
        ] {
            assert_eq!(parse_text(text).as_deref(), Some(keys), "{text}");
            assert_eq!(parse_text(&file_text(keys)).as_deref(), Some(keys));
            assert_eq!(normalize(keys).as_deref(), Some(keys));
        }
        assert_eq!(parse_text("Ctrl+"), None);
        assert_eq!(parse_text("Hyper+K"), None);
        assert_eq!(parse_text("Ctrl+Banana"), None);
        assert_eq!(file_text("ctrl-shift-k"), "Ctrl+Shift+K");
    }

    #[test]
    fn typing_keys_are_not_shortcuts() {
        let stroke = |keys: &str| Stroke::parse(keys, '-').unwrap_or_else(|| panic!("{keys}"));
        assert!(!stroke("a").is_shortcut());
        assert!(!stroke("shift-a").is_shortcut());
        assert!(!stroke("shift-enter").is_shortcut());
        assert!(stroke("f5").is_shortcut());
        assert!(stroke("ctrl-a").is_shortcut());
    }
}
