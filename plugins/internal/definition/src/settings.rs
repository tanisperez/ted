//! The settings of go to definition, kept in its table of `settings.toml`: the languages it works
//! in, each with how its definitions are found.
//!
//! ```toml
//! [features.go_to_definition]
//! enabled = true
//!
//! [features.go_to_definition.languages]
//! java = ["full"]
//! python = ["name"]
//! ```

use std::collections::HashSet;

use telaio_syntax::{Language, has_symbols, has_tags};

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

/// The languages table, in the order of [`DefinitionLanguage::ALL`].
#[derive(Debug, Clone, PartialEq)]
pub struct DefinitionSettings {
    pub languages: Vec<(DefinitionLanguage, Resolution)>,
}

impl Default for DefinitionSettings {
    fn default() -> Self {
        DefinitionSettings {
            languages: vec![
                (DefinitionLanguage::GitLabCi, Resolution::BY_NAME),
                (DefinitionLanguage::Java, Resolution::FULL),
                (DefinitionLanguage::JavaScript, Resolution::BOTH),
                (DefinitionLanguage::Maven, Resolution::BY_NAME),
                (DefinitionLanguage::Python, Resolution::BOTH),
                (DefinitionLanguage::TypeScript, Resolution::BOTH),
            ],
        }
    }
}

impl DefinitionSettings {
    /// Reads them from their table. Without its languages, the default ones.
    pub fn read(table: &toml::Table) -> DefinitionSettings {
        let Some(languages) = table.get("languages").and_then(toml::Value::as_table) else {
            return DefinitionSettings::default();
        };
        let mut settings = DefinitionSettings {
            languages: languages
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
                .collect(),
        };
        settings.sort();
        settings
    }

    /// Writes them in their table.
    pub fn write(&self, table: &mut toml::Table) {
        let mut languages = toml::Table::new();
        for (row, resolution) in &self.languages {
            let mut kinds = Vec::new();
            if resolution.full {
                kinds.push(toml::Value::from("full"));
            }
            if resolution.by_name {
                kinds.push(toml::Value::from("name"));
            }
            languages.insert(row.key().into(), toml::Value::Array(kinds));
        }
        table.insert("languages".into(), toml::Value::Table(languages));
    }

    /// How it works in a file of `language`: `None` when the language is not in the table or none
    /// of its checks is on.
    pub fn resolution(&self, language: Language) -> Option<Resolution> {
        // The links of a plugin's language are the plugin's, to files and to names of the folder.
        if let Language::Custom(_) = language {
            return Some(Resolution::BY_NAME);
        }
        let row = DefinitionLanguage::of(language)?;
        let supported = row.supported();
        self.languages
            .iter()
            .find(|(candidate, _)| *candidate == row)
            .map(|(_, resolution)| Resolution {
                full: resolution.full && supported.full,
                by_name: resolution.by_name && supported.by_name,
            })
            .filter(|resolution| resolution.any())
    }

    /// The languages the index of a folder parses: every one it works in.
    pub(crate) fn indexed(&self) -> HashSet<Language> {
        self.languages
            .iter()
            .flat_map(|(row, _)| row.languages())
            .copied()
            .filter(|language| self.resolution(*language).is_some())
            .collect()
    }

    /// Adds `row` with what it supports, the full resolution and the name as fallback where both
    /// exist. Nothing when it is already in the table.
    pub fn add(&mut self, row: DefinitionLanguage) {
        if self.languages.iter().all(|(item, _)| *item != row) {
            self.languages.push((row, row.supported()));
            self.sort();
        }
    }

    fn sort(&mut self) {
        self.languages
            .sort_by_key(|(row, _)| DefinitionLanguage::ALL.iter().position(|item| item == row));
    }

    pub(crate) fn remove(&mut self, row: DefinitionLanguage) {
        self.languages.retain(|(item, _)| *item != row);
    }

    pub(crate) fn set(&mut self, row: DefinitionLanguage, resolution: Resolution) {
        if let Some((_, current)) = self.languages.iter_mut().find(|(item, _)| *item == row) {
            *current = resolution;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn the_languages_at_first() {
        let settings = DefinitionSettings::default();
        for (language, resolution) in [
            (Language::Java, Some(Resolution::FULL)),
            (Language::Tsx, Some(Resolution::BOTH)),
            (Language::Python, Some(Resolution::BOTH)),
            (Language::JavaScript, Some(Resolution::BOTH)),
            (Language::Rust, None),
        ] {
            assert_eq!(settings.resolution(language), resolution, "{language:?}");
        }
        assert_eq!(
            settings.indexed(),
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
    fn they_come_back_as_they_were_written() {
        let mut settings = DefinitionSettings::default();
        settings.add(DefinitionLanguage::Rust);
        settings.set(DefinitionLanguage::Java, Resolution::BOTH);
        settings.remove(DefinitionLanguage::Python);
        let mut table = toml::Table::new();
        settings.write(&mut table);
        assert_eq!(
            table["languages"]["java"],
            toml::Value::from(vec!["full", "name"])
        );
        assert_eq!(DefinitionSettings::read(&table), settings);
    }

    #[test]
    fn unchecked_or_unknown_means_no_definitions() {
        let mut settings = DefinitionSettings::default();
        settings.set(DefinitionLanguage::Java, Resolution::default());
        assert_eq!(settings.resolution(Language::Java), None);
        let table = "[languages]\njava = [\"name\", \"bogus\"]\ncobol = [\"full\"]\n";
        let settings = DefinitionSettings::read(&table.parse().unwrap_or_default());
        assert_eq!(
            settings.languages,
            [(DefinitionLanguage::Java, Resolution::BY_NAME)]
        );
    }
}
