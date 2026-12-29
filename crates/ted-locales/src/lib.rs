//! The checks of the translations, for the tests of ted and of each internal plugin, which has its
//! own `locales` folder.

#![allow(clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// The texts of a language, by key.
pub type Messages = BTreeMap<String, String>;

/// Panics unless both languages have the same keys and placeholders, with no empty text nor em
/// dash, the plural keys come in pairs, and every key that the sources of `src` use exists.
pub fn check(english: &Messages, spanish: &Messages, src: &Path) {
    assert!(!english.is_empty(), "no English messages were loaded");
    for (key, source) in english {
        let text = spanish.get(key);
        let text = text.unwrap_or_else(|| panic!("{key} is missing in es"));
        assert_eq!(placeholders(text), placeholders(source), "{key}");
        for text in [source, text] {
            assert!(!text.trim().is_empty(), "{key} is empty");
            assert!(!text.contains('\u{2014}'), "{key} has an em dash");
        }
        for (one, other) in [(".one", ".other"), (".other", ".one")] {
            if let Some(base) = key.strip_suffix(one) {
                assert!(english.contains_key(&format!("{base}{other}")), "{key}");
            }
        }
    }
    for key in spanish.keys() {
        assert!(english.contains_key(key), "{key} is not in English");
    }
    let mut files = Vec::new();
    rust_files(src, &mut files);
    assert!(!files.is_empty());
    let mut missing = Vec::new();
    for file in files {
        let source = fs::read_to_string(&file).expect("read source");
        for key in literal_keys(&source) {
            if !english.contains_key(&key) {
                missing.push(format!("{}: {key}", file.display()));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "keys missing from locales/: {missing:#?}"
    );
}

/// The `%{name}` placeholders of `text`, sorted.
fn placeholders(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut rest = text;
    while let Some(start) = rest.find("%{") {
        let after = &rest[start + 2..];
        let Some(end) = after.find('}') else { break };
        found.insert(after[..end].to_string());
        rest = &after[end + 1..];
    }
    found
}

/// Every `.rs` file under `dir`, recursively.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).expect("read dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// The literal keys of every `t!` call in `source` whose first argument is a string literal.
fn literal_keys(source: &str) -> Vec<String> {
    let mut keys = Vec::new();
    let mut from = 0;
    while let Some(found) = source[from..].find("t!(\"") {
        let start = from + found;
        let body = start + 4;
        from = body;
        // `format!(`, `assert!(` ... also end in `t!(`: only a standalone `t!` counts.
        let previous = source[..start].chars().next_back();
        if previous.is_some_and(|c| c.is_alphanumeric() || c == '_') {
            continue;
        }
        if let Some(end) = source[body..].find('"') {
            keys.push(source[body..body + end].to_string());
        }
    }
    keys
}
