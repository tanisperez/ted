//! `plugin.toml`: who a plugin is, what it needs of ted and what it may do.

use std::collections::BTreeMap;
use std::fmt;

use semver::Version;
use serde::Deserialize;
use telaio_syntax::{CommentDefinition, Language};
use thiserror::Error;

use crate::http::is_server;
use crate::options::{OptionKind, OptionManifest, OptionTable, read_options};

/// The version of the plugin API this ted offers. Experimental in ted 2.0: it may change in any
/// release, and a plugin made for another one is not loaded.
pub const API_VERSION: u32 = 1;

/// Names Windows keeps for devices, so no file or folder can have them.
const RESERVED: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Whether Windows keeps `name`, with or without an extension, for a device.
pub(crate) fn is_reserved(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    RESERVED.iter().any(|word| stem.eq_ignore_ascii_case(word))
}

/// The id of a plugin, which is also the name of its folder: lowercase ASCII letters, digits and
/// single dashes, starting with a letter, 40 characters at most.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PluginId(String);

impl PluginId {
    /// The id, or `None` when `text` is not a valid one.
    pub fn new(text: &str) -> Option<Self> {
        let valid = text.len() <= 40
            && text.starts_with(|first: char| first.is_ascii_lowercase())
            && text
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-'))
            && !text.ends_with('-')
            && !text.contains("--")
            && !is_reserved(text);
        valid.then(|| Self(text.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PluginId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Why a manifest is not accepted.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ManifestError {
    #[error("{0}")]
    Syntax(String),
    #[error("`{field}` {problem}")]
    Field {
        field: &'static str,
        problem: &'static str,
    },
    /// Made for another version of the plugin API.
    #[error("it needs version {0} of the plugin API, and this ted has {API_VERSION}")]
    Api(i64),
    /// Made for a later ted.
    #[error("it needs ted {0} or later")]
    Ted(Version),
    #[error("cannot read it: {0}")]
    Unreadable(String),
}

/// What a plugin may do. The user sees all of it before installing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Permissions {
    /// The programs it may run, by name and never by path.
    pub run: Vec<String>,
    /// The programs of the open folder it may run, as `mvnw`, also by name.
    pub run_in_folder: Vec<String>,
    /// The names of the files of the open folder it is given.
    pub read: Vec<String>,
    /// The servers it may send requests to, as in `https://example.com`.
    pub http: Vec<String>,
    /// The file the user has open, when one of its commands is used.
    pub editor: Option<EditorAccess>,
}

/// What a plugin may do with the text of the open file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EditorAccess {
    Read,
    /// And change it.
    Write,
}

impl Permissions {
    /// Whether it asks for nothing.
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

/// The manifest of a plugin that this ted can load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Manifest {
    pub id: PluginId,
    pub name: String,
    pub version: Version,
    pub description: String,
    pub author: String,
    /// An `https://` address.
    pub homepage: Option<String>,
    pub permissions: Permissions,
    pub languages: Vec<LanguageManifest>,
    pub panels: Vec<PanelManifest>,
    pub commands: Vec<CommandManifest>,
    pub settings: Vec<OptionManifest>,
    /// The texts of above in other languages of ted, as in `es`, by the text.
    translations: Translations,
}

type Translations = BTreeMap<String, BTreeMap<String, String>>;

/// An icon of ted, for the panels and what is in them. The set is part of the API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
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

/// A side panel a plugin adds.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelManifest {
    /// What the messages about it call it.
    pub id: String,
    pub title: String,
    pub icon: Icon,
    #[serde(default)]
    pub keys: SuggestedKeys,
    /// Its rows that run something have a button in the gutter of their file, so ted asks for it
    /// while one of `permissions.read` is open.
    #[serde(default)]
    pub gutter: bool,
}

/// Something a plugin does when the user asks for it: in the global search, with its keys or in the
/// menu of the editor.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandManifest {
    /// What the messages about it call it. No panel of the plugin has the same one.
    pub id: String,
    pub title: String,
    pub icon: Option<Icon>,
    #[serde(default)]
    pub keys: SuggestedKeys,
    /// It is for the open file: it is in the menu of the editor, and only shows with one.
    #[serde(default)]
    pub menu: bool,
}

/// The keys a plugin suggests for a panel or a command, written as in `settings.toml` (`Alt+3`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SuggestedKeys {
    /// On Linux and Windows.
    pub default: Option<String>,
    pub mac: Option<String>,
}

/// The icon of the files of a language, one of ted's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LanguageIcon {
    #[default]
    Code,
    Data,
    Script,
    Text,
    Web,
}

/// The most triggers a language has.
const MAX_TRIGGERS: usize = 20;

/// A language a plugin adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageManifest {
    /// What the messages about it call it.
    pub id: PluginId,
    /// Shown in the status bar, and its key in the settings.
    pub name: String,
    /// Without the dot.
    pub extensions: Vec<String>,
    pub file_names: Vec<String>,
    pub comment: Option<CommentDefinition>,
    /// The language of ted whose grammar colors it.
    pub grammar: Option<Language>,
    pub icon: LanguageIcon,
    /// Whether the plugin reads its files, for more colors, go to definition and the problems.
    pub analyze: bool,
    /// Whether it says how to go on writing.
    pub complete: bool,
    /// What it is asked after, besides the words, as `.`.
    pub triggers: Vec<String>,
    /// Whether it says what is under the pointer.
    pub hover: bool,
}

/// A `[[languages]]` as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LanguageTable {
    id: String,
    name: String,
    #[serde(default)]
    extensions: Vec<String>,
    #[serde(default)]
    file_names: Vec<String>,
    comment: Option<CommentTokens>,
    grammar: Option<String>,
    #[serde(default)]
    icon: LanguageIcon,
    #[serde(default)]
    analyze: bool,
    #[serde(default)]
    complete: bool,
    #[serde(default)]
    triggers: Vec<String>,
    #[serde(default)]
    hover: bool,
}

/// `"//"`, or `["<%--", "--%>"]`.
#[derive(Deserialize)]
#[serde(untagged)]
enum CommentTokens {
    Line(String),
    Block([String; 2]),
}

/// The file as written. A key ted does not know is an error and not ignored: it could be a
/// permission the user would not be told about.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    id: String,
    name: String,
    version: String,
    #[serde(rename = "api")]
    _api: u32,
    #[serde(rename = "ted")]
    _ted: Option<String>,
    description: String,
    author: String,
    homepage: Option<String>,
    #[serde(default)]
    permissions: Permissions,
    #[serde(default)]
    languages: Vec<LanguageTable>,
    #[serde(default)]
    panels: Vec<PanelManifest>,
    #[serde(default)]
    commands: Vec<CommandManifest>,
    #[serde(default)]
    settings: Vec<OptionTable>,
    #[serde(default)]
    translations: Translations,
}

impl Manifest {
    /// Reads a manifest for the version `ted` of ted. The versions are checked before anything
    /// else, so a plugin for a later ted says so instead of failing on a key this one lacks.
    pub fn parse(text: &str, ted: &Version) -> Result<Self, ManifestError> {
        let syntax = |error: toml::de::Error| ManifestError::Syntax(error.message().to_string());
        let table: toml::Table = text.parse().map_err(syntax)?;
        if let Some(api) = table.get("api").and_then(toml::Value::as_integer)
            && api != i64::from(API_VERSION)
        {
            return Err(ManifestError::Api(api));
        }
        if let Some(needed) = table.get("ted").and_then(toml::Value::as_str) {
            let needed = short_version(needed)
                .ok_or_else(|| field("ted", "is not a version, as in \"2.0\""))?;
            // A development build counts as its release.
            if (ted.major, ted.minor, ted.patch) < (needed.major, needed.minor, needed.patch) {
                return Err(ManifestError::Ted(needed));
            }
        }
        let file: File = toml::from_str(text).map_err(syntax)?;
        check_text("name", &file.name, 40)?;
        check_text("description", &file.description, 200)?;
        check_text("author", &file.author, 80)?;
        if let Some(homepage) = &file.homepage {
            check_text("homepage", homepage, 200)?;
            if !homepage.starts_with("https://") {
                return Err(field("homepage", "is not an https:// address"));
            }
        }
        check_names("permissions.run", &file.permissions.run)?;
        check_names("permissions.run_in_folder", &file.permissions.run_in_folder)?;
        let own = &file.permissions.run;
        if (file.permissions.run_in_folder.iter()).any(|program| own.contains(program)) {
            // Its rows would not say which of the two runs.
            return Err(field("permissions.run_in_folder", "has one of `run`"));
        }
        check_names("permissions.read", &file.permissions.read)?;
        if !file.permissions.http.iter().all(|text| is_server(text)) {
            return Err(field(
                "permissions.http",
                "has something that is not a server, as in \"https://example.com\"",
            ));
        }
        let panels = check_panels(file.panels, &file.permissions)?;
        let commands = check_commands(file.commands, &panels, &file.permissions)?;
        let mut manifest = Self {
            id: PluginId::new(&file.id).ok_or_else(|| {
                field(
                    "id",
                    "is not lowercase letters, digits and dashes, 40 at most",
                )
            })?,
            name: file.name,
            version: Version::parse(&file.version)
                .map_err(|_| field("version", "is not a version, as in \"1.0.0\""))?,
            description: file.description,
            author: file.author,
            homepage: file.homepage,
            permissions: file.permissions,
            languages: read_languages(file.languages)?,
            panels,
            commands,
            settings: read_options(file.settings)?,
            translations: BTreeMap::new(),
        };
        manifest.check_translations(&file.translations)?;
        manifest.translations = file.translations;
        Ok(manifest)
    }

    /// The texts the user is shown, but the names: they are the same in every language.
    fn texts(&mut self) -> Vec<&mut String> {
        let mut texts = vec![&mut self.description];
        texts.extend(self.panels.iter_mut().map(|panel| &mut panel.title));
        texts.extend(self.commands.iter_mut().map(|command| &mut command.title));
        for setting in &mut self.settings {
            texts.extend([&mut setting.label, &mut setting.detail]);
            if let OptionKind::Choice { options, .. } = &mut setting.kind {
                texts.extend(options.iter_mut().map(|(_, text)| text));
            }
        }
        texts
    }

    fn check_translations(&mut self, translations: &Translations) -> Result<(), ManifestError> {
        let texts: Vec<String> = self.texts().into_iter().map(|text| text.clone()).collect();
        for (text, translation) in translations.values().flatten() {
            if !texts.contains(text) {
                return Err(field("translations", "has a text that is not in it"));
            }
            check_text("translations", translation, 200)?;
        }
        Ok(())
    }

    /// The same in `language`. What is not translated stays as it is.
    pub fn translated(&self, language: &str) -> Self {
        let mut manifest = self.clone();
        if let Some(translations) = self.translations.get(language) {
            for text in manifest.texts() {
                if let Some(translation) = translations.get(text.as_str()) {
                    text.clone_from(translation);
                }
            }
        }
        manifest
    }
}

/// Checks the panels of a plugin.
fn check_panels(
    panels: Vec<PanelManifest>,
    permissions: &Permissions,
) -> Result<Vec<PanelManifest>, ManifestError> {
    for (index, panel) in panels.iter().enumerate() {
        if PluginId::new(&panel.id).is_none() {
            return Err(field(
                "panels.id",
                "is not lowercase letters, digits and dashes",
            ));
        }
        if panels[..index].iter().any(|other| other.id == panel.id) {
            return Err(field("panels", "has the same one twice"));
        }
        check_text("panels.title", &panel.title, 40)?;
        check_keys("panels.keys", &panel.keys)?;
        if panel.gutter && permissions.read.is_empty() {
            return Err(field("panels.gutter", "needs `permissions.read`"));
        }
    }
    Ok(panels)
}

fn check_keys(name: &'static str, keys: &SuggestedKeys) -> Result<(), ManifestError> {
    for keys in [&keys.default, &keys.mac].into_iter().flatten() {
        check_text(name, keys, 40)?;
    }
    Ok(())
}

/// Checks the commands of a plugin.
fn check_commands(
    commands: Vec<CommandManifest>,
    panels: &[PanelManifest],
    permissions: &Permissions,
) -> Result<Vec<CommandManifest>, ManifestError> {
    for (index, command) in commands.iter().enumerate() {
        if PluginId::new(&command.id).is_none() {
            return Err(field(
                "commands.id",
                "is not lowercase letters, digits and dashes",
            ));
        }
        // Both are names of the keymap.
        if commands[..index].iter().any(|other| other.id == command.id)
            || panels.iter().any(|panel| panel.id == command.id)
        {
            return Err(field("commands", "has the id of another one or of a panel"));
        }
        check_text("commands.title", &command.title, 60)?;
        check_keys("commands.keys", &command.keys)?;
        if command.menu && permissions.editor.is_none() {
            return Err(field("commands.menu", "needs `permissions.editor`"));
        }
    }
    Ok(commands)
}

/// Checks the languages of a plugin.
fn read_languages(tables: Vec<LanguageTable>) -> Result<Vec<LanguageManifest>, ManifestError> {
    let mut languages: Vec<LanguageManifest> = Vec::with_capacity(tables.len());
    for table in tables {
        let id = PluginId::new(&table.id).ok_or_else(|| {
            field(
                "languages.id",
                "is not lowercase letters, digits and dashes",
            )
        })?;
        check_text("languages.name", &table.name, 40)?;
        let same = |other: &str| other.to_lowercase() == table.name.to_lowercase();
        if languages
            .iter()
            .any(|other| other.id == id || same(&other.name))
        {
            return Err(field("languages", "has the same one twice"));
        }
        if Language::ALL.iter().any(|language| same(language.name())) {
            return Err(field("languages.name", "is one of ted's own languages"));
        }
        if table.extensions.is_empty() && table.file_names.is_empty() {
            return Err(field(
                "languages",
                "has one with no extensions nor file names",
            ));
        }
        check_names("languages.extensions", &table.extensions)?;
        check_names("languages.file_names", &table.file_names)?;
        let grammar = table
            .grammar
            .map(|name| {
                (Language::ALL.into_iter())
                    .find(|language| language.has_grammar() && key(language.name()) == name)
                    .ok_or_else(|| field("languages.grammar", "is not a language of ted"))
            })
            .transpose()?;
        let comment = table.comment.map(|comment| match comment {
            CommentTokens::Line(token) => CommentDefinition::Line(token),
            CommentTokens::Block([start, end]) => CommentDefinition::Block(start, end),
        });
        let tokens = match &comment {
            Some(CommentDefinition::Line(token)) => vec![token],
            Some(CommentDefinition::Block(start, end)) => vec![start, end],
            None => Vec::new(),
        };
        for token in tokens {
            check_text("languages.comment", token, 10)?;
        }
        if !table.complete && !table.triggers.is_empty() {
            return Err(field("languages.triggers", "needs complete"));
        }
        if table.triggers.len() > MAX_TRIGGERS {
            return Err(field("languages.triggers", "has too many"));
        }
        for trigger in &table.triggers {
            check_text("languages.triggers", trigger, 5)?;
        }
        languages.push(LanguageManifest {
            id,
            name: table.name,
            extensions: table.extensions,
            file_names: table.file_names,
            comment,
            grammar,
            icon: table.icon,
            analyze: table.analyze,
            complete: table.complete,
            triggers: table.triggers,
            hover: table.hover,
        });
    }
    Ok(languages)
}

/// How the settings and the manifests write the name of a language: in lowercase, with `_` for
/// spaces.
fn key(name: &str) -> String {
    name.to_lowercase().replace(' ', "_")
}

pub(crate) fn field(field: &'static str, problem: &'static str) -> ManifestError {
    ManifestError::Field { field, problem }
}

/// `2`, `2.4` or `2.4.1`.
fn short_version(text: &str) -> Option<Version> {
    let missing = 2usize.checked_sub(text.matches('.').count())?;
    Version::parse(&format!("{text}{}", ".0".repeat(missing))).ok()
}

/// A text the user is shown: one line, with nothing that hides or reorders what it says.
pub(crate) fn check_text(name: &'static str, text: &str, most: usize) -> Result<(), ManifestError> {
    if text.trim().is_empty() {
        return Err(field(name, "is empty"));
    }
    if text.chars().count() > most {
        return Err(field(name, "is too long"));
    }
    if text.chars().any(is_invisible) {
        return Err(field(name, "has characters that are not seen"));
    }
    Ok(())
}

/// Control characters, and the ones of Unicode that take no room or change the direction.
pub(crate) fn is_invisible(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// Names of programs or files: never a path, and only what can be read as it is.
fn check_names(name: &'static str, names: &[String]) -> Result<(), ManifestError> {
    let valid = |text: &String| {
        text.len() <= 100
            && text.starts_with(|first: char| first.is_ascii_alphanumeric() || first == '.')
            && !text.ends_with('.')
            && text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-+".contains(&byte))
    };
    if names.iter().all(valid) {
        Ok(())
    } else {
        Err(field(name, "has something that is not a plain name"))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const NPM: &str = r#"
id = "npm"
name = "npm"
version = "1.0.0"
api = 1
ted = "2.0"
description = "Run the scripts of every package.json."
author = "The ted project"
homepage = "https://ted.tanis.codes/plugins/npm"

[permissions]
run = ["npm"]
read = ["package.json"]
"#;

    fn parse(text: &str) -> Result<Manifest, ManifestError> {
        Manifest::parse(text, &Version::new(2, 0, 0))
    }

    #[test]
    fn translations() {
        let manifest = |translation: &str| {
            Manifest::parse(
                &format!(
                    "id = \"a\"\nname = \"A\"\nversion = \"1.0.0\"\napi = 1\n\
                     description = \"Orders\"\nauthor = \"x\"\n\
                     settings = [{{ id = \"o\", type = \"choice\", label = \"Order\", \
                     options = [[\"new\", \"Newest\"]] }}]\n[translations.es]\n{translation}"
                ),
                &Version::new(2, 0, 0),
            )
        };
        let read = manifest("Orders = \"Pedidos\"\nNewest = \"Nuevos\"").unwrap();
        let mut spanish = read.translated("es");
        assert_eq!(spanish.texts(), ["Pedidos", "Order", "", "Nuevos"]);
        assert_eq!(read.translated("en"), read);
        assert!(manifest("Other = \"Otro\"").is_err());
        assert!(manifest("Orders = \"\"").is_err());
    }

    #[test]
    fn a_whole_manifest() {
        let manifest = parse(NPM).unwrap();
        assert_eq!(manifest.id.as_str(), "npm");
        assert_eq!(manifest.version, Version::new(1, 0, 0));
        assert_eq!(manifest.permissions.run, ["npm"]);
        assert_eq!(manifest.permissions.read, ["package.json"]);
        assert!(!manifest.permissions.is_empty());
    }

    #[test]
    fn a_later_ted_is_named_before_any_key_it_adds() {
        let text = NPM.replace("ted = \"2.0\"", "ted = \"2.4\"\nthemes = [\"a\"]");
        assert_eq!(parse(&text), Err(ManifestError::Ted(Version::new(2, 4, 0))));
        let text = NPM.replace("api = 1", "api = 2\nthemes = [\"a\"]");
        assert_eq!(parse(&text), Err(ManifestError::Api(2)));
    }

    #[test]
    fn a_development_build_counts_as_its_release() {
        let dev = Version::parse("2.0.0-dev").unwrap();
        assert!(Manifest::parse(NPM, &dev).is_ok());
    }

    #[test]
    fn short_versions() {
        assert_eq!(short_version("2"), Some(Version::new(2, 0, 0)));
        assert_eq!(short_version("2.4"), Some(Version::new(2, 4, 0)));
        assert_eq!(short_version("2.4.1"), Some(Version::new(2, 4, 1)));
        assert_eq!(short_version("2.4.1.0"), None);
        assert_eq!(short_version(""), None);
    }

    #[test]
    fn an_unknown_key_or_permission_is_an_error() {
        let error = parse(&NPM.replace("run =", "network ="));
        assert!(
            matches!(&error, Err(ManifestError::Syntax(text)) if text.contains("network")),
            "{error:?}"
        );
        assert!(parse(&format!("wrong = 1\n{NPM}")).is_err());
        assert!(parse(&NPM.replace("api = 1\n", "")).is_err());
    }

    const PLI: &str = r#"
[[languages]]
id = "pli"
name = "PL/I"
extensions = ["pli", "pl1"]
file_names = ["PLIBUILD"]
comment = ["/*", "*/"]
grammar = "html"
icon = "web"
analyze = true
complete = true
triggers = [".", "->"]
hover = true
"#;

    #[test]
    fn a_language() {
        let manifest = parse(&format!("{NPM}{PLI}")).unwrap();
        assert_eq!(
            manifest.languages,
            [LanguageManifest {
                id: PluginId::new("pli").unwrap(),
                name: "PL/I".into(),
                extensions: vec!["pli".into(), "pl1".into()],
                file_names: vec!["PLIBUILD".into()],
                comment: Some(CommentDefinition::Block("/*".into(), "*/".into())),
                grammar: Some(Language::Html),
                icon: LanguageIcon::Web,
                analyze: true,
                complete: true,
                triggers: vec![".".into(), "->".into()],
                hover: true,
            }]
        );
        let line = PLI.replace(r#"["/*", "*/"]"#, r#""--""#);
        assert_eq!(
            parse(&format!("{NPM}{line}")).unwrap().languages[0].comment,
            Some(CommentDefinition::Line("--".into()))
        );
    }

    #[test]
    fn programs_of_the_folder() {
        let text =
            |names: &str| NPM.replace("read = ", &format!("run_in_folder = {names}\nread = "));
        let manifest = parse(&text("[\"mvnw\"]")).unwrap();
        assert_eq!(manifest.permissions.run_in_folder, ["mvnw"]);
        for names in ["[\"npm\"]", "[\"./mvnw\"]", "[\"a/mvnw\"]", "[\"..\"]"] {
            assert!(parse(&text(names)).is_err(), "{names}");
        }
    }

    #[test]
    fn panels() {
        let panel = "[[panels]]\nid = \"scripts\"\ntitle = \"npm\"\nicon = \"package\"\n";
        let keys = "keys = { default = \"Alt+3\", mac = \"Ctrl+3\" }\n";
        let manifest = parse(&format!("{NPM}{panel}{keys}")).unwrap();
        assert_eq!(
            manifest.panels,
            [PanelManifest {
                id: "scripts".into(),
                title: "npm".into(),
                icon: Icon::Package,
                keys: SuggestedKeys {
                    default: Some("Alt+3".into()),
                    mac: Some("Ctrl+3".into()),
                },
                gutter: false,
            }]
        );
        assert!(parse(&format!("{NPM}{panel}")).is_ok());
        let gutter = format!("{NPM}{panel}gutter = true\n");
        assert!(parse(&gutter).unwrap().panels[0].gutter);
        assert!(parse(&gutter.replace("read = ", "# ")).is_err());
        assert!(parse(&format!("{NPM}{panel}{panel}")).is_err());
        for (from, to) in [
            ("scripts", "../a"),
            ("npm", ""),
            ("package", "rocket"),
            ("icon", "image"),
        ] {
            let text = panel.replacen(from, to, 1);
            assert!(parse(&format!("{NPM}{text}")).is_err(), "{to}");
        }
    }

    #[test]
    fn a_language_that_is_not_valid() {
        for (from, to) in [
            ("\"PL/I\"", "\"java\""),
            ("\"pli\"\n", "\"P L\"\n"),
            ("\"html\"", "\"cobol\""),
            ("\"html\"", "\"log\""),
            ("\"pl1\"", "\"a/b\""),
            ("[\"/*\", \"*/\"]", "\"\""),
            ("\"web\"", "\"/tmp/a.svg\""),
            ("analyze", "color"),
            ("complete = true\n", ""),
            ("\"->\"", "\"\""),
        ] {
            let text = PLI.replacen(from, to, 1);
            assert_ne!(text, PLI, "{from}");
            assert!(parse(&format!("{NPM}{text}")).is_err(), "{to}");
        }
        assert!(parse(&format!("{NPM}{PLI}{PLI}")).is_err());
        let nameless = "[[languages]]\nid = \"x\"\nname = \"X\"\n";
        assert!(parse(&format!("{NPM}{nameless}")).is_err());
    }

    #[test]
    fn ids() {
        for id in ["npm", "jsp", "ibm-pli", "x2"] {
            assert!(PluginId::new(id).is_some(), "{id}");
        }
        for id in [
            "",
            "Npm",
            "2x",
            "-a",
            "a-",
            "a--b",
            "a.b",
            "../a",
            "a/b",
            "ñu",
            "con",
            "com1",
            &"a".repeat(41),
        ] {
            assert!(PluginId::new(id).is_none(), "{id}");
        }
    }

    #[test]
    fn texts_cannot_hide_anything() {
        for name in ["", "  ", "two\\nlines", "a\\u202Eb", "zero\\u200Bwidth"] {
            let text = NPM.replace("name = \"npm\"", &format!("name = \"{name}\""));
            assert!(
                matches!(
                    parse(&text),
                    Err(ManifestError::Field { field: "name", .. })
                ),
                "{name}"
            );
        }
    }

    #[test]
    fn the_servers() {
        let with = |servers: &str| {
            parse(&NPM.replace(
                "[permissions]",
                &format!("[permissions]\nhttp = [{servers}]"),
            ))
        };
        let manifest = with(r#""https://a.example", "http://server:8080""#).unwrap();
        assert_eq!(
            manifest.permissions.http,
            ["https://a.example", "http://server:8080"]
        );
        for server in ["*", "a.example", "https://a.example/x", "https://*.example"] {
            assert!(
                matches!(
                    with(&format!("{server:?}")),
                    Err(ManifestError::Field {
                        field: "permissions.http",
                        ..
                    })
                ),
                "{server}"
            );
        }
    }

    #[test]
    fn a_program_or_a_file_is_a_name_and_not_a_path() {
        for name in ["", "/bin/sh", "../x", "a b", "sh -c", "C:x", "..", "a\\\\b"] {
            let text = NPM.replace("run = [\"npm\"]", &format!("run = [\"{name}\"]"));
            assert!(
                matches!(
                    parse(&text),
                    Err(ManifestError::Field {
                        field: "permissions.run",
                        ..
                    })
                ),
                "{name}"
            );
        }
        for name in ["g++", ".nvmrc", "python3.12"] {
            let text = NPM.replace("run = [\"npm\"]", &format!("run = [\"{name}\"]"));
            assert!(parse(&text).is_ok(), "{name}");
        }
    }
}
