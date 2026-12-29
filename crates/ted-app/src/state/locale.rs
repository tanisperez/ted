//! The UI language. `telaio-app` knows four languages; ted is translated into two, English (the
//! source and fallback) and Spanish, so this module narrows the `language` setting and the system
//! detection to those. The translations live in `crates/ted-app/locales/` and are looked up with
//! `t!`.
//!
//! The locale is process wide (`rust_i18n::set_locale`), so no test may call [`apply`]: tests
//! that need a language pass `locale = "xx"` to `t!` instead.

use serde::Serialize;

pub use telaio_app::language::{Language, apply, match_language, system_locales};

/// The translation of the plural keys `<key>.one` and `<key>.other` for `count`, with `count`
/// available in the text as `%{count}`, formatted for the current language (`1,234`).
pub fn plural(key: &str, count: usize) -> String {
    telaio_app::plural!(key, count)
}

/// The languages ted is translated into, in the order the Settings dropdown lists them.
pub const LANGUAGES: [Language; 2] = [Language::English, Language::Spanish];

/// The `language` setting: follow the system or force one language. Stored in `settings.toml`
/// as `language = "auto" | "en" | "es"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LanguageChoice {
    /// Use the first system language ted supports, English if none.
    #[default]
    Auto,
    /// Always English.
    En,
    /// Always Spanish.
    Es,
}

impl LanguageChoice {
    /// Parses a value as read from the settings file, case-insensitive. Returns `None` for
    /// anything else, so the caller can fall back to the default.
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(LanguageChoice::Auto),
            "en" => Some(LanguageChoice::En),
            "es" => Some(LanguageChoice::Es),
            _ => None,
        }
    }

    /// The forced language, `None` for [`LanguageChoice::Auto`].
    pub fn language(self) -> Option<Language> {
        match self {
            LanguageChoice::Auto => None,
            LanguageChoice::En => Some(Language::English),
            LanguageChoice::Es => Some(Language::Spanish),
        }
    }
}

/// The first language of `preferred` (most wanted first) that ted is translated into, English
/// when there is none.
pub fn detect(preferred: impl IntoIterator<Item = String>) -> Language {
    preferred
        .into_iter()
        .filter_map(|tag| match_language(&tag))
        .find(|language| LANGUAGES.contains(language))
        .unwrap_or(Language::English)
}

/// The language ted speaks for `choice`: the forced one, or the system's.
pub fn resolve(choice: LanguageChoice) -> Language {
    choice
        .language()
        .unwrap_or_else(|| detect(system_locales().iter().cloned()))
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::collections::BTreeMap;
    use std::path::Path;

    /// Every message of `locale` defined by ted's own tables (not gpui-component's).
    fn messages(locale: &str) -> BTreeMap<String, String> {
        crate::_rust_i18n_backend()
            .messages_for_locale(locale)
            .unwrap_or_default()
            .into_iter()
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn detection_only_picks_a_translated_language() {
        let tags = |list: &[&str]| list.iter().map(|tag| tag.to_string()).collect::<Vec<_>>();
        assert_eq!(detect(tags(&["es_ES.UTF-8"])), Language::Spanish);
        assert_eq!(detect(tags(&["gl-ES", "es-ES"])), Language::Spanish);
        assert_eq!(detect(tags(&["it-IT"])), Language::English);
        assert_eq!(detect(tags(&[])), Language::English);
    }

    #[test]
    fn language_choices_parse_case_insensitively() {
        assert_eq!(LanguageChoice::parse("ES"), Some(LanguageChoice::Es));
        assert_eq!(LanguageChoice::parse("auto"), Some(LanguageChoice::Auto));
        assert_eq!(LanguageChoice::parse("gl"), None);
    }

    #[test]
    fn the_translations_are_complete() {
        ted_locales::check(
            &messages("en"),
            &messages("es"),
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        );
    }
}
