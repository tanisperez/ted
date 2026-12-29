//! The settings of a plugin (#246): what its manifest declares, which ted draws and keeps in
//! `settings.toml`. The plugin gets every value as a text. The secret ones are for the keyring of
//! the system, and are not here.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::manifest::{ManifestError, PluginId, check_text, field};

/// The biggest number, and the smallest with its sign.
const MAX_NUMBER: i64 = 1_000_000;
/// The most characters of a text the user writes.
const MAX_TEXT: usize = 2000;

/// A setting of a plugin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionManifest {
    pub id: String,
    pub label: String,
    /// Under the label. It may be empty.
    pub detail: String,
    pub kind: OptionKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OptionKind {
    Text {
        default: String,
    },
    Number {
        default: i64,
        min: i64,
        max: i64,
        /// What the buttons add and take.
        step: i64,
    },
    Switch {
        default: bool,
    },
    Choice {
        /// The value and the text of each one.
        options: Vec<(String, String)>,
        default: String,
    },
    /// A password or a token.
    Secret,
}

/// A `[[settings]]` as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OptionTable {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    label: String,
    #[serde(default)]
    detail: String,
    default: Option<toml::Value>,
    options: Option<Vec<(String, String)>>,
    min: Option<i64>,
    max: Option<i64>,
    step: Option<i64>,
}

/// Checks the settings of a plugin.
pub(crate) fn read_options(tables: Vec<OptionTable>) -> Result<Vec<OptionManifest>, ManifestError> {
    let mut read: Vec<OptionManifest> = Vec::with_capacity(tables.len());
    for table in tables {
        if PluginId::new(&table.id).is_none() {
            return Err(field(
                "settings.id",
                "is not lowercase letters, digits and dashes",
            ));
        }
        if read.iter().any(|other| other.id == table.id) {
            return Err(field("settings", "has the same one twice"));
        }
        check_text("settings.label", &table.label, 60)?;
        if !table.detail.is_empty() {
            check_text("settings.detail", &table.detail, 200)?;
        }
        let is_number = table.min.is_some() || table.max.is_some() || table.step.is_some();
        if (is_number && table.kind != "number")
            || (table.options.is_some() && table.kind != "choice")
            || (table.default.is_some() && table.kind == "secret")
        {
            return Err(field("settings", "has something its type does not have"));
        }
        let kind = match table.kind.as_str() {
            "text" => OptionKind::Text {
                default: String::new(),
            },
            "number" => {
                let (min, max) = (table.min.unwrap_or(0), table.max.unwrap_or(MAX_NUMBER));
                let step = table.step.unwrap_or(1);
                if min > max || step < 1 || min < -MAX_NUMBER || max > MAX_NUMBER {
                    return Err(field("settings", "has a number with no valid range"));
                }
                OptionKind::Number {
                    default: min,
                    min,
                    max,
                    step,
                }
            }
            "switch" => OptionKind::Switch { default: false },
            "choice" => {
                let options = table.options.unwrap_or_default();
                for (_, text) in &options {
                    check_text("settings.options", text, 60)?;
                }
                let Some((first, _)) = options.first() else {
                    return Err(field("settings.options", "is empty"));
                };
                OptionKind::Choice {
                    default: first.clone(),
                    options,
                }
            }
            "secret" => OptionKind::Secret,
            _ => {
                return Err(field(
                    "settings.type",
                    "is not text, number, switch, choice nor secret",
                ));
            }
        };
        let mut option = OptionManifest {
            id: table.id,
            label: table.label,
            detail: table.detail,
            kind,
        };
        if let Some(value) = table.default {
            let value = option
                .read(&value)
                .ok_or_else(|| field("settings.default", "is not a value of its type"))?;
            option.set_default(&value);
        }
        read.push(option);
    }
    Ok(read)
}

impl OptionManifest {
    /// The value as the plugin gets it, or `None` when `value` is not one of this setting.
    fn read(&self, value: &toml::Value) -> Option<String> {
        match (&self.kind, value) {
            (OptionKind::Text { .. }, toml::Value::String(text)) => {
                (text.chars().count() <= MAX_TEXT).then(|| text.clone())
            }
            (OptionKind::Number { min, max, .. }, toml::Value::Integer(number)) => {
                (min..=max).contains(&number).then(|| number.to_string())
            }
            (OptionKind::Switch { .. }, toml::Value::Boolean(on)) => Some(on.to_string()),
            (OptionKind::Choice { options, .. }, toml::Value::String(text)) => {
                (options.iter().any(|(value, _)| value == text)).then(|| text.clone())
            }
            _ => None,
        }
    }

    fn set_default(&mut self, value: &str) {
        match &mut self.kind {
            OptionKind::Text { default } | OptionKind::Choice { default, .. } => {
                *default = value.to_string();
            }
            OptionKind::Number { default, .. } => *default = value.parse().unwrap_or(*default),
            OptionKind::Switch { default } => *default = value == "true",
            OptionKind::Secret => {}
        }
    }

    /// What it has until the user changes it. Empty for a secret.
    pub fn default_value(&self) -> String {
        match &self.kind {
            OptionKind::Text { default } | OptionKind::Choice { default, .. } => default.clone(),
            OptionKind::Number { default, .. } => default.to_string(),
            OptionKind::Switch { default } => default.to_string(),
            OptionKind::Secret => String::new(),
        }
    }

    /// `value` for `settings.toml`, or `None` when it is not one of this setting. A secret never
    /// is.
    pub fn to_toml(&self, value: &str) -> Option<toml::Value> {
        let value = match &self.kind {
            OptionKind::Text { .. } | OptionKind::Choice { .. } => value.into(),
            OptionKind::Number { .. } => value.parse::<i64>().ok()?.into(),
            OptionKind::Switch { .. } => value.parse::<bool>().ok()?.into(),
            OptionKind::Secret => return None,
        };
        self.read(&value).map(|_| value)
    }

    pub fn is_secret(&self) -> bool {
        self.kind == OptionKind::Secret
    }
}

/// The value of each setting of `options`, the ones of `table` and the default of the others. The
/// secrets are not among them.
pub fn option_values(options: &[OptionManifest], table: &toml::Table) -> BTreeMap<String, String> {
    (options.iter().filter(|option| !option.is_secret()))
        .map(|option| {
            let value = table.get(&option.id).and_then(|value| option.read(value));
            let value = value.unwrap_or_else(|| option.default_value());
            (option.id.clone(), value)
        })
        .collect()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn read(text: &str) -> Result<Vec<OptionManifest>, ManifestError> {
        #[derive(Deserialize)]
        struct File {
            settings: Vec<OptionTable>,
        }
        read_options(toml::from_str::<File>(text).unwrap().settings)
    }

    const ALL: &str = r#"
        settings = [
            { id = "team", type = "text", label = "Team", default = "north" },
            { id = "page", type = "number", label = "Page", default = 50, min = 10, max = 100, step = 10 },
            { id = "tell", type = "switch", label = "Tell", default = true },
            { id = "order", type = "choice", label = "Order", options = [["new", "Newest"], ["old", "Oldest"]] },
            { id = "token", type = "secret", label = "Token" },
        ]"#;

    #[test]
    fn the_values_and_their_defaults() {
        let options = read(ALL).unwrap();
        let values = |text: &str| {
            let values = option_values(&options, &text.parse().unwrap());
            values.into_values().collect::<Vec<_>>().join(" ")
        };
        assert_eq!(values(""), "new 50 north true");
        assert_eq!(
            values("order = \"old\"\npage = 20\nteam = \"south\"\ntell = false"),
            "old 20 south false"
        );
        // Not a value of theirs.
        assert_eq!(
            values("order = \"none\"\npage = 5\nteam = 3\ntoken = \"x\""),
            "new 50 north true"
        );
    }

    #[test]
    fn what_is_written() {
        let options = read(ALL).unwrap();
        let written = |at: usize, value: &str| options[at].to_toml(value);
        assert_eq!(written(0, "a"), Some("a".into()));
        assert_eq!(written(1, "60"), Some(60.into()));
        assert_eq!(written(1, "600"), None);
        assert_eq!(written(2, "false"), Some(false.into()));
        assert_eq!(written(3, "other"), None);
        assert_eq!(written(4, "secret"), None);
    }

    #[test]
    fn what_is_not_valid() {
        let one = |text: &str| read(&format!("settings = [{{ label = \"A\", {text} }}]")).is_ok();
        assert!(one(r#"id = "a", type = "text""#));
        assert!(!one(r#"id = "A", type = "text""#));
        assert!(!one(r#"id = "a", type = "color""#));
        assert!(!one(r#"id = "a", type = "text", default = 3"#));
        assert!(!one(r#"id = "a", type = "text", min = 3"#));
        assert!(!one(r#"id = "a", type = "number", min = 3, max = 1"#));
        assert!(!one(r#"id = "a", type = "number", max = 2000000"#));
        assert!(!one(r#"id = "a", type = "number", default = -1"#));
        assert!(!one(r#"id = "a", type = "choice""#));
        assert!(!one(r#"id = "a", type = "secret", default = "x""#));
    }
}
