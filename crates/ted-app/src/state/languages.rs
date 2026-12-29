//! Settings › Languages (#84): what each language changes of the Editor settings, its tab size,
//! whether it inserts spaces and whether it wraps. What a row leaves unset comes from Editor.
//! Plain state, read from and written to the `[languages]` tables of `settings.toml`.
//!
//! What wins, for a file:
//!
//! 1. The indentation detected in the file (it already uses tabs, or 2 spaces).
//! 2. Its language.
//! 3. Editor.
//!
//! ```toml
//! [languages.markdown]
//! tab_size = 2
//! word_wrap = true
//!
//! [languages.makefile]
//! insert_spaces = false
//! ```

use serde::ser::{Serialize, SerializeMap, Serializer};
use telaio_syntax::Language;
use telaio_text::Indent;

/// What a language changes of Editor: `None` inherits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LanguageOverrides {
    pub tab_size: Option<usize>,
    pub insert_spaces: Option<bool>,
    pub word_wrap: Option<bool>,
}

/// The rows of the table, in the order of [`Language::all`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Languages {
    pub rows: Vec<(Language, LanguageOverrides)>,
    /// The rows of languages ted does not know now, by key: the ones of a plugin that is not
    /// loaded. They are kept in the file.
    unknown: Vec<(String, LanguageOverrides)>,
}

/// The rows the table starts with: the languages that behaved differently before #84.
impl Default for Languages {
    fn default() -> Self {
        let row = |language, tab_size, insert_spaces, word_wrap| {
            (
                language,
                LanguageOverrides {
                    tab_size,
                    insert_spaces,
                    word_wrap,
                },
            )
        };
        Languages {
            rows: vec![
                row(Language::PlainText, None, None, Some(true)),
                row(Language::Json, Some(2), None, None),
                row(Language::Make, None, Some(false), None),
                row(Language::Markdown, Some(2), None, Some(true)),
                row(Language::Yaml, Some(2), None, None),
            ],
            unknown: Vec::new(),
        }
    }
}

/// The key of `language` in `[languages]`: its name in lowercase, with `_` for spaces.
pub fn key(language: Language) -> String {
    language.name().to_lowercase().replace(' ', "_")
}

impl Languages {
    /// What `language` changes, if it has a row.
    pub fn get(&self, language: Language) -> LanguageOverrides {
        self.rows
            .iter()
            .find(|(item, _)| *item == language)
            .map(|(_, overrides)| *overrides)
            .unwrap_or_default()
    }

    /// The indentation of a file of `language` that has none to detect.
    pub fn indent(&self, language: Language, tab_size: usize, insert_spaces: bool) -> Indent {
        let overrides = self.get(language);
        match overrides.insert_spaces.unwrap_or(insert_spaces) {
            true => Indent::Spaces(overrides.tab_size.unwrap_or(tab_size).clamp(1, 16) as u8),
            false => Indent::Tabs,
        }
    }

    /// Whether a file of `language` wraps, until Alt+Z says otherwise.
    pub fn wraps(&self, language: Language, word_wrap: bool) -> bool {
        self.get(language).word_wrap.unwrap_or(word_wrap)
    }

    /// Adds a row for `language` that inherits everything. Nothing when it has one.
    pub fn add(&mut self, language: Language) {
        if self.rows.iter().any(|(item, _)| *item == language) {
            return;
        }
        self.rows.push((language, LanguageOverrides::default()));
        self.sort();
    }

    pub fn remove(&mut self, language: Language) {
        self.rows.retain(|(item, _)| *item != language);
    }

    pub fn set(&mut self, language: Language, overrides: LanguageOverrides) {
        if let Some((_, current)) = self.rows.iter_mut().find(|(item, _)| *item == language) {
            *current = overrides;
        }
    }

    /// The languages without a row, for Add language.
    pub fn missing(&self) -> Vec<Language> {
        Language::all()
            .into_iter()
            .filter(|language| !self.rows.iter().any(|(item, _)| item == language))
            .collect()
    }

    fn sort(&mut self) {
        let all = Language::all();
        self.rows
            .sort_by_key(|(language, _)| all.iter().position(|item| item == language));
    }

    /// The languages of the plugins changed: the rows of the new ones are found, and the ones of
    /// the languages that went away wait for them.
    pub fn languages_changed(&mut self) {
        let all = Language::all();
        let (known, gone) = std::mem::take(&mut self.rows)
            .into_iter()
            .partition(|(language, _)| all.contains(language));
        self.rows = known;
        self.unknown
            .extend(gone.into_iter().map(|(language, row)| (key(language), row)));
        self.unknown.retain(
            |(name, row)| match all.iter().find(|item| key(**item) == *name) {
                Some(language) => {
                    self.rows.push((*language, *row));
                    false
                }
                None => true,
            },
        );
        self.sort();
    }

    /// Reads the `[languages]` tables of `settings.toml`. Missing, the defaults; present, it is
    /// the whole table, so a row removed stays removed. A value of the wrong type is left out, and
    /// the row of a language ted does not know waits for the plugin that brings it.
    pub fn parse(table: &toml::Table) -> Languages {
        let Some(languages) = table.get("languages").and_then(toml::Value::as_table) else {
            return Languages::default();
        };
        let mut parsed = Languages {
            rows: Vec::new(),
            unknown: languages
                .iter()
                .filter_map(|(name, entry)| {
                    let entry = entry.as_table()?;
                    let tab_size = entry
                        .get("tab_size")
                        .and_then(toml::Value::as_integer)
                        .filter(|size| (1..=16).contains(size))
                        .map(|size| size as usize);
                    let flag = |name: &str| entry.get(name).and_then(toml::Value::as_bool);
                    Some((
                        name.clone(),
                        LanguageOverrides {
                            tab_size,
                            insert_spaces: flag("insert_spaces"),
                            word_wrap: flag("word_wrap"),
                        },
                    ))
                })
                .collect(),
        };
        parsed.languages_changed();
        parsed
    }
}

/// `[languages.<key>]` with the values a row sets; a row that inherits everything is an empty
/// table, so it stays in the table.
impl Serialize for Languages {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.rows.len() + self.unknown.len()))?;
        let rows = (self.rows.iter()).map(|(language, overrides)| (key(*language), overrides));
        let unknown = (self.unknown.iter()).map(|(name, overrides)| (name.clone(), overrides));
        for (name, overrides) in rows.chain(unknown) {
            let mut entry = toml::Table::new();
            if let Some(size) = overrides.tab_size {
                entry.insert("tab_size".into(), (size as i64).into());
            }
            if let Some(on) = overrides.insert_spaces {
                entry.insert("insert_spaces".into(), on.into());
            }
            if let Some(on) = overrides.word_wrap {
                entry.insert("word_wrap".into(), on.into());
            }
            map.serialize_entry(&name, &entry)?;
        }
        map.end()
    }
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn parse(text: &str) -> Languages {
        Languages::parse(&text.parse::<toml::Table>().expect("toml"))
    }

    #[test]
    fn the_defaults_are_the_languages_that_behaved_differently() {
        let languages = Languages::default();
        assert_eq!(
            languages.indent(Language::Markdown, 4, true),
            Indent::Spaces(2)
        );
        assert_eq!(languages.indent(Language::Make, 4, true), Indent::Tabs);
        assert_eq!(languages.indent(Language::Rust, 4, true), Indent::Spaces(4));
        assert_eq!(languages.indent(Language::Rust, 8, false), Indent::Tabs);
        assert!(languages.wraps(Language::PlainText, false));
        assert!(!languages.wraps(Language::Rust, false));
        assert!(languages.wraps(Language::Rust, true));
        assert_eq!(key(Language::PlainText), "plain_text");
        assert_eq!(key(Language::Make), "makefile");
    }

    #[test]
    fn they_round_trip_through_toml_and_a_removed_row_stays_removed() {
        let mut languages = Languages::default();
        languages.remove(Language::Markdown);
        languages.add(Language::Java);
        languages.set(
            Language::Java,
            LanguageOverrides {
                tab_size: Some(2),
                ..LanguageOverrides::default()
            },
        );
        languages.add(Language::Css);
        let mut table = toml::Table::new();
        table.insert(
            "languages".into(),
            toml::Value::try_from(&languages).expect("serialize"),
        );
        let text = toml::to_string_pretty(&table).expect("toml");
        assert_eq!(parse(&text), languages);
        assert!(!parse(&text).wraps(Language::Markdown, false));
        assert_eq!(parse(""), Languages::default());
        let odd =
            parse("[languages.rust]\ntab_size = 99\nword_wrap = \"yes\"\n[languages.cobol]\n");
        assert_eq!(
            odd.rows,
            vec![(Language::Rust, LanguageOverrides::default())]
        );
    }

    #[test]
    fn the_row_of_a_plugin_waits_for_it() {
        let mut languages = parse("[languages.settings_test]\ntab_size = 3\n");
        assert!(languages.rows.is_empty());
        let kept = toml::to_string_pretty(&languages).expect("toml");
        assert!(kept.contains("[settings_test]") && kept.contains("tab_size = 3"));

        let language = Language::add(telaio_syntax::LanguageDefinition {
            id: "settings-test".into(),
            name: "Settings test".into(),
            extensions: vec!["settingstest".into()],
            ..Default::default()
        });
        languages.languages_changed();
        assert_eq!(languages.indent(language, 4, true), Indent::Spaces(3));
        assert_eq!(toml::to_string_pretty(&languages).expect("toml"), kept);

        language.remove();
        languages.languages_changed();
        assert!(languages.rows.is_empty());
        assert_eq!(toml::to_string_pretty(&languages).expect("toml"), kept);
    }
}
