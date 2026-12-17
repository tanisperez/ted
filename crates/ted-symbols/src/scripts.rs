//! What a script import may name besides a relative path (#176): the path aliases of a
//! `jsconfig.json` or `tsconfig.json` (`compilerOptions.baseUrl` and `paths`), and the `main` of a
//! local `package.json` when a folder is imported. Read with the index, in the background.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// The files read here, by name.
pub(crate) fn is_config(path: &Path) -> bool {
    matches!(
        path.file_name().and_then(|name| name.to_str()),
        Some("package.json" | "jsconfig.json" | "tsconfig.json")
    )
}

/// The aliases of one `jsconfig.json` or `tsconfig.json`.
#[derive(Debug, Clone, Default, PartialEq)]
struct Aliases {
    /// `baseUrl`, from the config's folder: a bare `utils` is `<base>/utils`.
    base: Option<PathBuf>,
    /// What `paths` are relative to: `baseUrl`, or the config's folder.
    paths_root: PathBuf,
    /// `"@components/*": ["components/*"]`, in the order written.
    paths: Vec<(String, Vec<String>)>,
}

/// The script configuration of a folder.
#[derive(Debug, Clone, Default)]
pub(crate) struct ScriptConfig {
    /// By the path of the config file.
    aliases: BTreeMap<PathBuf, Aliases>,
    /// The `main` of each `package.json`, by its folder.
    mains: BTreeMap<PathBuf, PathBuf>,
}

impl ScriptConfig {
    /// Reads `path` again, or forgets it when it is gone or cannot be read.
    pub(crate) fn reload(&mut self, path: &Path) {
        let Some(dir) = path.parent() else {
            return;
        };
        let value = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| parse_jsonc(&text));
        if path.file_name().is_some_and(|name| name == "package.json") {
            self.mains.remove(dir);
            let main = value
                .as_ref()
                .and_then(|value| value.get("main")?.as_str().map(str::to_string));
            if let Some(main) = main {
                self.mains
                    .insert(dir.to_path_buf(), normalize(&dir.join(main)));
            }
            return;
        }
        self.aliases.remove(path);
        let Some(options) = value
            .as_ref()
            .and_then(|value| value.get("compilerOptions"))
        else {
            return;
        };
        let base = options
            .get("baseUrl")
            .and_then(|base| base.as_str())
            .map(|base| normalize(&dir.join(base)));
        let paths = options
            .get("paths")
            .and_then(|paths| paths.as_object())
            .map(|paths| {
                paths
                    .iter()
                    .map(|(pattern, targets)| {
                        let targets = targets
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|target| target.as_str().map(str::to_string))
                            .collect();
                        (pattern.clone(), targets)
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.aliases.insert(
            path.to_path_buf(),
            Aliases {
                paths_root: base.clone().unwrap_or_else(|| dir.to_path_buf()),
                base,
                paths,
            },
        );
    }

    /// The paths `module` may be without its extension, through the aliases of the nearest
    /// config above `from`: every matching `paths` entry, then `baseUrl`.
    pub(crate) fn aliased(&self, from: &Path, module: &str) -> Vec<PathBuf> {
        let Some(aliases) = self
            .aliases
            .iter()
            .filter(|(config, _)| config.parent().is_some_and(|dir| from.starts_with(dir)))
            .max_by_key(|(config, _)| config.components().count())
            .map(|(_, aliases)| aliases)
        else {
            return Vec::new();
        };
        let mut found = Vec::new();
        for (pattern, targets) in &aliases.paths {
            let Some(star) = matched(pattern, module) else {
                continue;
            };
            for target in targets {
                let target = target.replacen('*', star, 1);
                found.push(normalize(&aliases.paths_root.join(target)));
            }
        }
        if let Some(base) = &aliases.base {
            found.push(normalize(&base.join(module)));
        }
        found
    }

    /// The `main` of the `package.json` of `dir`, if it has one.
    pub(crate) fn main_of(&self, dir: &Path) -> Option<&Path> {
        self.mains.get(dir).map(PathBuf::as_path)
    }
}

/// What the `*` of `pattern` stands for in `module`, or `""` for an exact pattern that matches.
fn matched<'a>(pattern: &str, module: &'a str) -> Option<&'a str> {
    match pattern.split_once('*') {
        Some((prefix, suffix)) => module
            .strip_prefix(prefix)?
            .strip_suffix(suffix)
            .filter(|star| !star.is_empty() || suffix.is_empty()),
        None => (pattern == module).then_some(""),
    }
}

/// JSON with the comments and trailing commas `tsconfig.json` allows.
fn parse_jsonc(text: &str) -> Option<serde_json::Value> {
    let mut plain = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            plain.push(c);
            if c == '\\' {
                if let Some(escaped) = chars.next() {
                    plain.push(escaped);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                plain.push(c);
            }
            ('/', Some('/')) => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        plain.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            (',', _) => {
                // A comma followed only by whitespace and a closing bracket is dropped.
                let rest: String = chars.clone().take_while(|c| c.is_whitespace()).collect();
                let after = chars.clone().nth(rest.chars().count());
                if !matches!(after, Some('}' | ']')) {
                    plain.push(c);
                }
            }
            _ => plain.push(c),
        }
    }
    serde_json::from_str(&plain).ok()
}

/// `path` without `.` and `..`, as written (no links followed).
pub(crate) fn normalize(path: &Path) -> PathBuf {
    let mut normal = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normal.pop();
            }
            other => normal.push(other),
        }
    }
    normal
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn jsonc_drops_comments_and_trailing_commas() {
        let value = parse_jsonc(
            "{\n  // a comment\n  \"a\": \"//not/a/comment\", /* block */\n  \"b\": [1, 2,],\n}\n",
        )
        .unwrap();
        assert_eq!(value["a"], "//not/a/comment");
        assert_eq!(value["b"], serde_json::json!([1, 2]));
    }

    #[test]
    fn patterns_match_with_and_without_a_star() {
        assert_eq!(
            matched("@components/*", "@components/Button"),
            Some("Button")
        );
        assert_eq!(matched("@components/*", "@other/Button"), None);
        assert_eq!(matched("~config", "~config"), Some(""));
        assert_eq!(matched("~config", "~config/x"), None);
    }
}
