//! What the user chooses of each external plugin (#246): whether it is on, and its own settings.
//! They are the `[plugins.*]` tables of `settings.toml`:
//!
//! ```toml
//! [plugins.orders]
//! enabled = true
//!
//! [plugins.orders.settings]
//! team = "north"
//! ```
//!
//! The table of a plugin that is not there stays, and so does a setting it does not have: another
//! version may. The manifest says what is valid (`ted_plugins::option_values`).

use std::collections::BTreeMap;
use std::fmt;

use serde::Serialize;
use ted_plugins::{OptionManifest, PluginId};

#[derive(Clone, PartialEq, Serialize)]
struct PluginTable {
    enabled: bool,
    #[serde(skip_serializing_if = "toml::Table::is_empty")]
    settings: toml::Table,
}

/// The settings go to the log, and what the user writes does not.
impl fmt::Debug for PluginTable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let settings: Vec<_> = self.settings.keys().collect();
        (f.debug_struct("PluginTable")
            .field("enabled", &self.enabled))
        .field("settings", &settings)
        .finish()
    }
}

impl Default for PluginTable {
    fn default() -> Self {
        Self {
            enabled: true,
            settings: toml::Table::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(transparent)]
pub struct PluginSettings(BTreeMap<String, PluginTable>);

impl PluginSettings {
    /// Reads them from the whole file.
    pub fn parse(file: &toml::Table) -> Self {
        let Some(tables) = file.get("plugins").and_then(toml::Value::as_table) else {
            return Self::default();
        };
        let read = tables.iter().filter_map(|(id, table)| {
            let (id, table) = (PluginId::new(id)?, table.as_table()?);
            let settings = table.get("settings").and_then(toml::Value::as_table);
            let table = PluginTable {
                enabled: (table.get("enabled").and_then(toml::Value::as_bool)).unwrap_or(true),
                settings: settings.cloned().unwrap_or_default(),
            };
            Some((id.to_string(), table))
        });
        Self(read.collect())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn enabled(&self, id: &PluginId) -> bool {
        self.0.get(id.as_str()).is_none_or(|table| table.enabled)
    }

    pub fn set_enabled(&mut self, id: &PluginId, enabled: bool) {
        self.0.entry(id.to_string()).or_default().enabled = enabled;
        self.tidy();
    }

    /// The value of each setting of `options`, without the secrets.
    pub fn values(&self, id: &PluginId, options: &[OptionManifest]) -> BTreeMap<String, String> {
        let none = toml::Table::new();
        let table = (self.0.get(id.as_str())).map_or(&none, |table| &table.settings);
        ted_plugins::option_values(options, table)
    }

    /// Changes one setting. A value that is not valid changes nothing, and the default is not
    /// written.
    pub fn set(&mut self, id: &PluginId, option: &OptionManifest, value: &str) {
        let Some(toml) = option.to_toml(value) else {
            return;
        };
        let table = &mut self.0.entry(id.to_string()).or_default().settings;
        match option.default_value() == value {
            true => table.remove(&option.id),
            false => table.insert(option.id.clone(), toml),
        };
        self.tidy();
    }

    /// Forgets a plugin that has been removed.
    pub fn remove(&mut self, id: &PluginId) {
        self.0.remove(id.as_str());
    }

    /// Nothing is written of a plugin that is as it came.
    fn tidy(&mut self) {
        self.0.retain(|_, table| *table != PluginTable::default());
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use pretty_assertions::assert_eq;
    use ted_plugins::OptionKind;

    use super::*;

    fn number() -> OptionManifest {
        OptionManifest {
            id: "page".into(),
            label: "Page".into(),
            detail: String::new(),
            kind: OptionKind::Number {
                default: 50,
                min: 10,
                max: 100,
                step: 10,
            },
        }
    }

    fn parse(text: &str) -> PluginSettings {
        PluginSettings::parse(&text.parse().unwrap())
    }

    fn write(settings: &PluginSettings) -> String {
        toml::to_string(&BTreeMap::from([("plugins", settings)])).unwrap()
    }

    #[test]
    fn a_change_and_its_default() {
        let id = PluginId::new("orders").unwrap();
        let mut settings = PluginSettings::default();
        assert!(settings.enabled(&id));
        settings.set(&id, &number(), "60");
        settings.set(&id, &number(), "7");
        assert_eq!(settings.values(&id, &[number()])["page"], "60");
        let text = write(&settings);
        assert_eq!(
            text,
            "[plugins.orders]\nenabled = true\n\n[plugins.orders.settings]\npage = 60\n"
        );
        assert_eq!(parse(&text), settings);
        settings.set(&id, &number(), "50");
        assert_eq!(settings, PluginSettings::default());
        settings.set_enabled(&id, false);
        assert!(!parse(&write(&settings)).enabled(&id));
        settings.remove(&id);
        assert_eq!(settings, PluginSettings::default());
    }

    #[test]
    fn what_ted_does_not_know_stays() {
        let id = PluginId::new("orders").unwrap();
        let text =
            "[plugins.gone]\nenabled = false\n[plugins.orders.settings]\nnew = 3\npage = \"x\"\n";
        let mut settings = parse(text);
        settings.set(&id, &number(), "20");
        assert_eq!(settings.values(&id, &[number()])["page"], "20");
        let text = write(&settings);
        assert!(
            text.contains("new = 3") && text.contains("[plugins.gone]"),
            "{text}"
        );
        assert_eq!(parse("plugins = 3"), PluginSettings::default());
    }
}
