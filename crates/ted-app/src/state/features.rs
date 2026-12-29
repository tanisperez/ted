//! The built-in features that can be turned off in Settings (#170): plain state, read from and
//! written to the `[features]` table of `settings.toml`.
//!
//! A feature that costs load time or memory is a [`Feature`]. Off, it costs nothing: the views
//! check [`Features::enabled`] before they build anything for it (an index, a provider, a button,
//! an action). Go to definition also has a table of languages, each with how its definitions are
//! found ([`Resolution`]).
//!
//! ```toml
//! [features.minimap]
//! enabled = true
//!
//! [features.go_to_definition]
//! enabled = true
//!
//! [features.go_to_definition.languages]
//! java = ["full"]
//! python = ["name"]
//! ```

use std::collections::HashSet;

use gpui_kit::assets::IconName;
use rust_i18n::t;

use super::keymap;
use serde::ser::{Serialize, SerializeMap, Serializer};
use telaio_syntax::{Language, has_symbols, has_tags};

use super::format::{self, FormatLanguage};

pub use telaio_app::features::Feature as FeatureInfo;

/// The switches of the features, telaio-app's.
pub type Switches = telaio_app::features::Features<Feature>;

/// A feature that can be turned off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Feature {
    MarkdownPreview,
    Minimap,
    Git,
    GoToDefinition,
    /// Format the file with the language's formatter (#120).
    Format,
    /// JavaServer Pages: their highlighting and go to definition (#180). Off by default.
    Jsp,
    Vim,
}

impl Feature {
    /// In the order Settings lists them.
    pub const ALL: [Feature; 7] = [
        Feature::MarkdownPreview,
        Feature::Minimap,
        Feature::Git,
        Feature::GoToDefinition,
        Feature::Format,
        Feature::Jsp,
        Feature::Vim,
    ];
}

/// Its key, name, description, cost and icon, for telaio-app's switches and Settings cards.
impl telaio_app::features::Feature for Feature {
    const ALL: &'static [Feature] = &Feature::ALL;

    /// Its table in `settings.toml`.
    fn key(self) -> &'static str {
        match self {
            Feature::MarkdownPreview => "markdown_preview",
            Feature::Minimap => "minimap",
            Feature::Git => "git",
            Feature::GoToDefinition => "go_to_definition",
            Feature::Format => "format",
            Feature::Jsp => "jsp",
            Feature::Vim => "vim",
        }
    }

    fn default_enabled(self) -> bool {
        !matches!(self, Feature::Vim | Feature::Jsp)
    }

    fn label(self) -> String {
        t!(format!("features.{}.title", self.key())).into_owned()
    }

    fn description(self) -> String {
        let key = format!("features.{}.description", self.key());
        match self {
            Feature::GoToDefinition => t!(
                key,
                definition = keymap::mention("go_to_definition"),
                usages = keymap::mention("find_usages"),
                symbols = keymap::mention("folder_symbols"),
                back = keymap::mention("navigate_back"),
                forward = keymap::mention("navigate_forward")
            ),
            Feature::Format => t!(key, format = keymap::mention("format_file")),
            _ => t!(key),
        }
        .into_owned()
    }

    /// What having it on costs, for the pill of its card, when it is worth saying.
    fn cost(self) -> Option<String> {
        match self {
            Feature::Git => Some(t!("features.git.cost").into_owned()),
            Feature::GoToDefinition => Some(t!("features.go_to_definition.cost").into_owned()),
            Feature::Format => Some(t!("features.format.cost").into_owned()),
            _ => None,
        }
    }

    fn icon(self) -> IconName {
        match self {
            Feature::MarkdownPreview => IconName::Eye,
            Feature::Minimap => IconName::Map,
            Feature::Git => IconName::GitBranch,
            Feature::GoToDefinition => IconName::MousePointerClick,
            Feature::Format => IconName::WandSparkles,
            Feature::Jsp => IconName::FileCode,
            Feature::Vim => IconName::Keyboard,
        }
    }
}

/// How go to definition finds the definitions of a language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Resolution {
    /// With the imports, the package and the type of the variable ([`has_symbols`]).
    pub full: bool,
    /// Every definition of that name in the folder ([`has_tags`]). With `full`, only when the full
    /// resolution finds nothing.
    pub by_name: bool,
}

impl Resolution {
    pub const FULL: Resolution = Resolution {
        full: true,
        by_name: false,
    };
    /// The full resolution, and by name when it finds nothing.
    pub const BOTH: Resolution = Resolution {
        full: true,
        by_name: true,
    };
    pub const BY_NAME: Resolution = Resolution {
        full: false,
        by_name: true,
    };

    pub fn any(self) -> bool {
        self.full || self.by_name
    }
}

/// A row of the languages table of go to definition: one or more languages of telaio-syntax that
/// share their definitions (TypeScript and TSX).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DefinitionLanguage {
    Java,
    Kotlin,
    TypeScript,
    JavaScript,
    Python,
    Rust,
    Shell,
    /// Maven POMs (#177).
    Maven,
    /// GitLab CI pipelines (#178).
    GitLabCi,
}

impl DefinitionLanguage {
    /// In the order the Add language menu lists them.
    pub const ALL: [DefinitionLanguage; 9] = [
        DefinitionLanguage::GitLabCi,
        DefinitionLanguage::Java,
        DefinitionLanguage::JavaScript,
        DefinitionLanguage::Kotlin,
        DefinitionLanguage::Maven,
        DefinitionLanguage::Python,
        DefinitionLanguage::Rust,
        DefinitionLanguage::Shell,
        DefinitionLanguage::TypeScript,
    ];

    pub fn key(self) -> &'static str {
        match self {
            DefinitionLanguage::Java => "java",
            DefinitionLanguage::Kotlin => "kotlin",
            DefinitionLanguage::TypeScript => "typescript",
            DefinitionLanguage::JavaScript => "javascript",
            DefinitionLanguage::Python => "python",
            DefinitionLanguage::Rust => "rust",
            DefinitionLanguage::Shell => "shell",
            DefinitionLanguage::Maven => "maven",
            DefinitionLanguage::GitLabCi => "gitlab_ci",
        }
    }

    pub fn parse(key: &str) -> Option<DefinitionLanguage> {
        DefinitionLanguage::ALL
            .into_iter()
            .find(|language| language.key().eq_ignore_ascii_case(key))
    }

    pub fn label(self) -> &'static str {
        match self {
            DefinitionLanguage::Java => "Java",
            DefinitionLanguage::Kotlin => "Kotlin",
            DefinitionLanguage::TypeScript => "TypeScript",
            DefinitionLanguage::JavaScript => "JavaScript",
            DefinitionLanguage::Python => "Python",
            DefinitionLanguage::Rust => "Rust",
            DefinitionLanguage::Shell => "Shell",
            DefinitionLanguage::Maven => "Maven POM",
            DefinitionLanguage::GitLabCi => "GitLab CI",
        }
    }

    /// The languages of telaio-syntax it covers.
    pub fn languages(self) -> &'static [Language] {
        match self {
            DefinitionLanguage::Java => &[Language::Java],
            DefinitionLanguage::Kotlin => &[Language::Kotlin],
            DefinitionLanguage::TypeScript => &[Language::TypeScript, Language::Tsx],
            DefinitionLanguage::JavaScript => &[Language::JavaScript],
            DefinitionLanguage::Python => &[Language::Python],
            DefinitionLanguage::Rust => &[Language::Rust],
            DefinitionLanguage::Shell => &[Language::Shell],
            DefinitionLanguage::Maven => &[Language::Maven],
            DefinitionLanguage::GitLabCi => &[Language::GitLabCi],
        }
    }

    /// The row a file of `language` belongs to.
    pub fn of(language: Language) -> Option<DefinitionLanguage> {
        DefinitionLanguage::ALL
            .into_iter()
            .find(|row| row.languages().contains(&language))
    }

    /// What this build of ted can do for it.
    pub fn supported(self) -> Resolution {
        let language = self.languages()[0];
        Resolution {
            full: has_symbols(language),
            by_name: has_tags(language),
        }
    }
}

/// Which features are on, and the languages of go to definition.
#[derive(Debug, Clone, PartialEq)]
pub struct Features {
    /// Which features are on.
    pub switches: Switches,
    /// The languages table, in the order of [`DefinitionLanguage::ALL`].
    pub definition_languages: Vec<(DefinitionLanguage, Resolution)>,
    /// Format the file each time it is saved (#120).
    pub format_on_save: bool,
    /// The formatters table, in the order of [`FormatLanguage::ALL`].
    pub format_commands: Vec<(FormatLanguage, String)>,
}

impl Default for Features {
    fn default() -> Self {
        Features {
            switches: Switches::default(),
            definition_languages: vec![
                (DefinitionLanguage::GitLabCi, Resolution::BY_NAME),
                (DefinitionLanguage::Java, Resolution::FULL),
                (DefinitionLanguage::JavaScript, Resolution::BOTH),
                (DefinitionLanguage::Maven, Resolution::BY_NAME),
                (DefinitionLanguage::Python, Resolution::BOTH),
                (DefinitionLanguage::TypeScript, Resolution::BOTH),
            ],
            format_on_save: false,
            format_commands: format::default_commands(),
        }
    }
}

impl Features {
    pub fn enabled(&self, feature: Feature) -> bool {
        self.switches.enabled(feature)
    }

    pub fn set(&mut self, feature: Feature, on: bool) {
        self.switches.set(feature, on);
    }

    /// How go to definition works in a file of `language`: `None` when it is off, the language is
    /// not in the table or none of its checks is on.
    pub fn definition_resolution(&self, language: Language) -> Option<Resolution> {
        if !self.enabled(Feature::GoToDefinition) {
            return None;
        }
        // A JSP goes to its includes and to the classes of the folder, by name, while JSP is on.
        if language == Language::Jsp {
            return self.enabled(Feature::Jsp).then_some(Resolution::BY_NAME);
        }
        // The links of a plugin's language are the plugin's, to files and to names of the folder.
        if let Language::Custom(_) = language {
            return Some(Resolution::BY_NAME);
        }
        let row = DefinitionLanguage::of(language)?;
        let supported = row.supported();
        self.definition_languages
            .iter()
            .find(|(candidate, _)| *candidate == row)
            .map(|(_, resolution)| Resolution {
                full: resolution.full && supported.full,
                by_name: resolution.by_name && supported.by_name,
            })
            .filter(|resolution| resolution.any())
    }

    /// The formatter of a file of `language`: `None` while Format is off or the language has no
    /// row.
    pub fn format_command(&self, language: Language) -> Option<&str> {
        if !self.enabled(Feature::Format) {
            return None;
        }
        let row = FormatLanguage::of(language)?;
        self.format_commands
            .iter()
            .find(|(item, _)| *item == row)
            .map(|(_, command)| command.as_str())
            .filter(|command| !command.trim().is_empty())
    }

    /// Adds `row` with its usual formatter. Nothing when it is already in the table.
    pub fn add_formatter(&mut self, row: FormatLanguage) {
        if self.format_commands.iter().any(|(item, _)| *item == row) {
            return;
        }
        self.format_commands
            .push((row, row.default_command().to_string()));
        self.format_commands
            .sort_by_key(|(row, _)| FormatLanguage::ALL.iter().position(|item| item == row));
    }

    pub fn remove_formatter(&mut self, row: FormatLanguage) {
        self.format_commands.retain(|(item, _)| *item != row);
    }

    pub fn set_formatter(&mut self, row: FormatLanguage, command: String) {
        if let Some((_, current)) = self
            .format_commands
            .iter_mut()
            .find(|(item, _)| *item == row)
        {
            *current = command;
        }
    }

    /// The languages the index of a folder parses: every language go to definition works in.
    pub fn indexed_languages(&self) -> HashSet<Language> {
        let mut languages = HashSet::new();
        for (row, _) in &self.definition_languages {
            for language in row.languages() {
                if self.definition_resolution(*language).is_some() {
                    languages.insert(*language);
                }
            }
        }
        languages
    }

    /// Adds `row` with what it supports, the full resolution and the name as fallback where both
    /// exist. Nothing when it is already in the table.
    pub fn add_definition_language(&mut self, row: DefinitionLanguage) {
        if self
            .definition_languages
            .iter()
            .any(|(item, _)| *item == row)
        {
            return;
        }
        self.definition_languages.push((row, row.supported()));
        self.sort_definition_languages();
    }

    fn sort_definition_languages(&mut self) {
        self.definition_languages
            .sort_by_key(|(row, _)| DefinitionLanguage::ALL.iter().position(|item| item == row));
    }

    pub fn remove_definition_language(&mut self, row: DefinitionLanguage) {
        self.definition_languages.retain(|(item, _)| *item != row);
    }

    pub fn set_definition_resolution(&mut self, row: DefinitionLanguage, resolution: Resolution) {
        if let Some((_, current)) = self
            .definition_languages
            .iter_mut()
            .find(|(item, _)| *item == row)
        {
            *current = resolution;
        }
    }

    /// Reads the `[features]` table of `settings.toml`. A feature or a field missing or of the
    /// wrong type keeps its default. `legacy` is the whole file, for the keys of the features
    /// before #170 (`minimap`, `vim_mode`).
    pub fn parse(legacy: &toml::Table) -> Features {
        let mut features = Features::default();
        let table = legacy.get("features").and_then(toml::Value::as_table);
        features.switches = Switches::parse(|key| {
            let entry = table
                .and_then(|table| table.get(key))
                .and_then(toml::Value::as_table)
                .and_then(|entry| entry.get("enabled"))
                .and_then(toml::Value::as_bool);
            // The keys of the features before #170, when the table does not say.
            let old = match key {
                "minimap" => legacy.get("minimap"),
                "vim" => legacy.get("vim_mode"),
                _ => None,
            };
            entry.or_else(|| old.and_then(toml::Value::as_bool))
        });
        let Some(table) = table else {
            return features;
        };
        let languages = table
            .get(Feature::GoToDefinition.key())
            .and_then(toml::Value::as_table)
            .and_then(|entry| entry.get("languages"))
            .and_then(toml::Value::as_table);
        let format = table
            .get(Feature::Format.key())
            .and_then(toml::Value::as_table);
        if let Some(on) = format
            .and_then(|entry| entry.get("on_save"))
            .and_then(toml::Value::as_bool)
        {
            features.format_on_save = on;
        }
        if let Some(commands) = format
            .and_then(|entry| entry.get("commands"))
            .and_then(toml::Value::as_table)
        {
            features.format_commands = FormatLanguage::ALL
                .into_iter()
                .filter_map(|row| {
                    let command = commands.get(row.key())?.as_str()?;
                    Some((row, command.to_string()))
                })
                .collect();
        }
        if let Some(languages) = languages {
            features.definition_languages = languages
                .iter()
                .filter_map(|(key, value)| {
                    let row = DefinitionLanguage::parse(key)?;
                    let kinds = value.as_array()?;
                    let has = |kind: &str| kinds.iter().any(|item| item.as_str() == Some(kind));
                    Some((
                        row,
                        Resolution {
                            full: has("full"),
                            by_name: has("name"),
                        },
                    ))
                })
                .collect();
            features.sort_definition_languages();
        }
        features
    }
}

/// `[features.<key>] enabled = ...`, and the languages of go to definition.
impl Serialize for Features {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(Feature::ALL.len()))?;
        for feature in Feature::ALL {
            let mut entry = toml::Table::new();
            entry.insert("enabled".into(), self.enabled(feature).into());
            if feature == Feature::GoToDefinition {
                let mut languages = toml::Table::new();
                for (row, resolution) in &self.definition_languages {
                    let mut kinds = Vec::new();
                    if resolution.full {
                        kinds.push(toml::Value::from("full"));
                    }
                    if resolution.by_name {
                        kinds.push(toml::Value::from("name"));
                    }
                    languages.insert(row.key().into(), toml::Value::Array(kinds));
                }
                entry.insert("languages".into(), toml::Value::Table(languages));
            }
            if feature == Feature::Format {
                entry.insert("on_save".into(), self.format_on_save.into());
                let mut commands = toml::Table::new();
                for (row, command) in &self.format_commands {
                    commands.insert(row.key().into(), command.clone().into());
                }
                entry.insert("commands".into(), toml::Value::Table(commands));
            }
            map.serialize_entry(feature.key(), &entry)?;
        }
        map.end()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn parse(text: &str) -> Features {
        Features::parse(&text.parse::<toml::Table>().expect("toml"))
    }

    #[test]
    fn the_defaults_are_on_but_vim_and_java_typescript_python() {
        let features = Features::default();
        for feature in Feature::ALL {
            assert_eq!(
                features.enabled(feature),
                !matches!(feature, Feature::Vim | Feature::Jsp),
                "{feature:?}"
            );
        }
        assert_eq!(
            features.definition_resolution(Language::Java),
            Some(Resolution::FULL)
        );
        assert_eq!(
            features.definition_resolution(Language::Tsx),
            Some(Resolution::BOTH)
        );
        assert_eq!(
            features.definition_resolution(Language::Python),
            Some(Resolution::BOTH)
        );
        assert_eq!(
            features.definition_resolution(Language::JavaScript),
            Some(Resolution::BOTH)
        );
        assert_eq!(features.definition_resolution(Language::Rust), None);
        assert_eq!(
            features.indexed_languages(),
            HashSet::from([
                Language::Maven,
                Language::GitLabCi,
                Language::Java,
                Language::JavaScript,
                Language::TypeScript,
                Language::Tsx,
                Language::Python
            ])
        );
    }

    #[test]
    fn the_keys_before_features_still_count() {
        let features = parse("minimap = false\nvim_mode = true\n");
        assert!(!features.enabled(Feature::Minimap));
        assert!(features.enabled(Feature::Vim));
        let features = parse("vim_mode = true\n[features.vim]\nenabled = false\n");
        assert!(!features.enabled(Feature::Vim));
    }

    #[test]
    fn they_round_trip_through_toml() {
        let mut features = Features::default();
        features.set(Feature::Git, false);
        features.add_definition_language(DefinitionLanguage::Rust);
        features.set_definition_resolution(DefinitionLanguage::Java, Resolution::BOTH);
        features.remove_definition_language(DefinitionLanguage::Python);
        features.format_on_save = true;
        features.add_formatter(FormatLanguage::Toml);
        features.remove_formatter(FormatLanguage::Shell);
        features.set_formatter(FormatLanguage::Rust, "rustfmt".into());
        let mut table = toml::Table::new();
        table.insert(
            "features".into(),
            toml::Value::try_from(&features).expect("serialize"),
        );
        let text = toml::to_string_pretty(&table).expect("toml");
        assert!(
            text.contains("java = [\n    \"full\",\n    \"name\",\n]")
                || text.contains("java = [\"full\", \"name\"]"),
            "{text}"
        );
        assert_eq!(parse(&text), features);
    }

    #[test]
    fn a_formatter_per_language_while_format_is_on() {
        let mut features = Features::default();
        assert!(!features.format_on_save);
        assert_eq!(
            features.format_command(Language::Tsx),
            Some("prettier --stdin-filepath {file}")
        );
        assert_eq!(features.format_command(Language::Java), None);
        features.set_formatter(FormatLanguage::Rust, "  ".into());
        assert_eq!(features.format_command(Language::Rust), None);
        features.set(Feature::Format, false);
        assert_eq!(features.format_command(Language::Python), None);
    }

    #[test]
    fn off_or_unchecked_means_no_definitions() {
        let mut features = Features::default();
        features.set_definition_resolution(DefinitionLanguage::Java, Resolution::default());
        assert_eq!(features.definition_resolution(Language::Java), None);
        let mut features = Features::default();
        features.set(Feature::GoToDefinition, false);
        assert_eq!(features.definition_resolution(Language::Java), None);
        assert!(features.indexed_languages().is_empty());
        let features = parse(
            "[features.go_to_definition.languages]\njava = [\"name\", \"bogus\"]\ncobol = [\"full\"]\n",
        );
        assert_eq!(
            features.definition_languages,
            vec![(DefinitionLanguage::Java, Resolution::BY_NAME)]
        );
    }
}
