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

use super::keymap;
use serde::ser::{Serialize, SerializeMap, Serializer};
use ted_definition::DefinitionSettings;
use ted_format::FormatSettings;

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
        Feature::MarkdownPreview,
        Feature::Minimap,
        Feature::Git,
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
        !matches!(self, Feature::Vim)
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
            Feature::Vim => IconName::Keyboard,
        }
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
        let mut map = serializer.serialize_map(Some(Feature::ALL.len()))?;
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
    fn the_defaults_are_on_but_vim() {
        let features = Features::default();
        for feature in Feature::ALL {
            assert_eq!(
                features.enabled(feature),
                !matches!(feature, Feature::Vim),
                "{feature:?}"
            );
        }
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
        let mut table = toml::Table::new();
        table.insert(
            "features".into(),
            toml::Value::try_from(&features).expect("serialize"),
        );
        let text = toml::to_string_pretty(&table).expect("toml");
        assert_eq!(parse(&text), features);
    }
}
