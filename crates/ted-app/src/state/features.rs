//! The built-in features that can be turned off in Settings (#170): plain state, read from and
//! written to the `[features]` table of `settings.toml`.
//!
//! A feature that costs load time or memory is a [`Feature`]. Off, it costs nothing: the views
//! check [`Features::enabled`] before they build anything for it (an index, a provider, a button,
//! an action). The settings of an internal plugin go in its table, read and written by the plugin.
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

use gpui_kit::assets::IconName;
use rust_i18n::t;

use serde::ser::{Serialize, SerializeMap, Serializer};
use ted_definition::DefinitionSettings;
use ted_format::FormatSettings;

use super::whats_new::LastSeen;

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
    Vim,
}

impl Feature {
    /// In the order Settings lists them.
    pub const ALL: [Feature; 6] = [
        Feature::Git,
        Feature::MarkdownPreview,
        Feature::Minimap,
        Feature::GoToDefinition,
        Feature::Format,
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
            Feature::Vim => "vim",
        }
    }

    fn default_enabled(self) -> bool {
        matches!(
            self,
            Feature::Git | Feature::MarkdownPreview | Feature::Minimap
        )
    }

    fn label(self) -> String {
        t!(format!("features.{}.title", self.key())).into_owned()
    }

    fn description(self) -> String {
        t!(format!("features.{}.description", self.key())).into_owned()
    }

    fn icon(self) -> IconName {
        match self {
            Feature::MarkdownPreview => IconName::Eye,
            Feature::Minimap => IconName::Map,
            Feature::Git => IconName::GitBranch,
            Feature::GoToDefinition => IconName::MousePointerClick,
            Feature::Format => IconName::WandSparkles,
            Feature::Vim => IconName::Keyboard,
        }
    }
}

/// The table of JSP before 2.0.0.
const JSP: &str = "jsp";

/// The features on by default before 2.0.0 and off since (#236).
const OFF_SINCE_2: [Feature; 2] = [Feature::GoToDefinition, Feature::Format];

/// Whether the features of [`OFF_SINCE_2`] were on where `last` was the last version that ran.
/// `None` when it already had the defaults of now.
pub fn defaults_before(last: &LastSeen) -> Option<bool> {
    match last {
        LastSeen::FirstRun => Some(false),
        LastSeen::Unrecorded => Some(true),
        LastSeen::Version(version) => {
            let major = version
                .split('.')
                .next()
                .and_then(|major| major.parse().ok());
            major.is_none_or(|major: u32| major < 2).then_some(true)
        }
    }
}

/// `settings`, the text of `settings.toml`, saying whether the features of [`OFF_SINCE_2`] are on,
/// with `on` for the ones it does not say. `None` when it says them all, or is not valid. The rest
/// of the file stays as the user wrote it.
pub fn say_defaults(settings: &str, on: bool) -> Option<String> {
    let mut table: toml::Table = settings.parse().ok()?;
    let mut text = settings.to_string();
    let features = table
        .entry("features")
        .or_insert_with(|| toml::Table::new().into())
        .as_table_mut()?;
    let mut changed = false;
    for feature in OFF_SINCE_2 {
        let key = FeatureInfo::key(feature);
        let entry = features
            .entry(key)
            .or_insert_with(|| toml::Table::new().into())
            .as_table_mut()?;
        if entry.get("enabled").is_some_and(toml::Value::is_bool) {
            continue;
        }
        entry.insert("enabled".into(), on.into());
        if !text.is_empty() {
            text.push_str(if text.ends_with('\n') { "\n" } else { "\n\n" });
        }
        text.push_str(&format!("[features.{key}]\nenabled = {on}\n"));
        changed = true;
    }
    if !changed {
        return None;
    }
    // What is added at the end is not valid if the table was there without `enabled`.
    match text.parse::<toml::Table>() {
        Ok(added) if added == table => Some(text),
        _ => toml::to_string_pretty(&table).ok(),
    }
}

/// Which features are on, and the settings of their plugins.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Features {
    /// Which features are on.
    pub switches: Switches,
    /// The languages of go to definition.
    pub definition: DefinitionSettings,
    /// Format on save and the formatters table (#120).
    pub format: FormatSettings,
    /// JSP was on before it was an external plugin (#230): ted offers it, until the user installs
    /// it or says no. Kept as it was, `[features.jsp] enabled = true`.
    pub had_jsp: bool,
}

impl Features {
    pub fn enabled(&self, feature: Feature) -> bool {
        self.switches.enabled(feature)
    }

    pub fn set(&mut self, feature: Feature, on: bool) {
        self.switches.set(feature, on);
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
        features.had_jsp = (table.get(JSP).and_then(toml::Value::as_table))
            .and_then(|jsp| jsp.get("enabled"))
            .and_then(toml::Value::as_bool)
            .unwrap_or_default();
        let format = table
            .get(Feature::Format.key())
            .and_then(toml::Value::as_table);
        if let Some(definition) = table
            .get(Feature::GoToDefinition.key())
            .and_then(toml::Value::as_table)
        {
            features.definition = DefinitionSettings::read(definition);
        }
        if let Some(format) = format {
            features.format = FormatSettings::read(format);
        }
        features
    }
}

/// `[features.<key>] enabled = ...`, and the settings of each plugin.
impl Serialize for Features {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(None)?;
        for feature in Feature::ALL {
            let mut entry = toml::Table::new();
            entry.insert("enabled".into(), self.enabled(feature).into());
            if feature == Feature::GoToDefinition {
                self.definition.write(&mut entry);
            }
            if feature == Feature::Format {
                self.format.write(&mut entry);
            }
            map.serialize_entry(feature.key(), &entry)?;
        }
        if self.had_jsp {
            map.serialize_entry(
                JSP,
                &toml::Table::from_iter([("enabled".into(), true.into())]),
            )?;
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
    fn a_new_install_has_git_the_preview_and_the_minimap() {
        let features = Features::default();
        let on = Feature::ALL.into_iter().filter(|it| features.enabled(*it));
        assert_eq!(
            on.collect::<Vec<_>>(),
            [Feature::Git, Feature::MarkdownPreview, Feature::Minimap]
        );
    }

    #[test]
    fn an_update_keeps_what_was_on_without_saying_it() {
        let version = |version: &str| LastSeen::Version(version.into());
        assert_eq!(defaults_before(&LastSeen::FirstRun), Some(false));
        assert_eq!(defaults_before(&LastSeen::Unrecorded), Some(true));
        assert_eq!(defaults_before(&version("1.9.0")), Some(true));
        assert_eq!(defaults_before(&version("2.0.0")), None);
        assert_eq!(defaults_before(&version("10.1.0")), None);

        let on = |text: &str| {
            let features = parse(text);
            (
                features.enabled(Feature::GoToDefinition),
                features.enabled(Feature::Format),
            )
        };
        let nothing = say_defaults("", true).expect("changed");
        assert_eq!(on(&nothing), (true, true));
        assert_eq!(
            on(&say_defaults("", false).expect("changed")),
            (false, false)
        );
        // Written once, and never again.
        assert_eq!(say_defaults(&nothing, false), None);

        // What the user wrote stays, with its comments.
        let mine = "# mine\ntheme = \"dark\"\n\n[features.format]\nenabled = false # slow";
        let said = say_defaults(mine, true).expect("changed");
        assert!(said.starts_with(mine), "{said}");
        assert_eq!(on(&said), (true, false));

        // A table without its switch, and one in a line.
        for text in [
            "[features.go_to_definition.languages]\nrust = [\"full\"]\n",
            "features = { format = { on_save = true } }",
        ] {
            let said = say_defaults(text, true).expect("changed");
            assert_eq!(on(&said), (true, true), "{said}");
            let (before, after) = (parse(text), parse(&said));
            assert_eq!(before.definition, after.definition);
            assert_eq!(before.format, after.format);
        }
        // Not ours to mend.
        assert_eq!(say_defaults("theme = ", true), None);
        assert_eq!(say_defaults("features = 3", true), None);
    }

    #[test]
    fn jsp_is_remembered_until_it_is_offered() {
        assert!(!Features::default().had_jsp);
        assert!(!parse("[features.jsp]\nenabled = false\n").had_jsp);
        assert!(parse("[features.jsp]\nenabled = true\n").had_jsp);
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
        features
            .definition
            .add(ted_definition::DefinitionLanguage::Rust);
        features.format.on_save = true;
        features.had_jsp = true;
        let mut table = toml::Table::new();
        table.insert(
            "features".into(),
            toml::Value::try_from(&features).expect("serialize"),
        );
        let text = toml::to_string_pretty(&table).expect("toml");
        assert_eq!(parse(&text), features);
    }
}
