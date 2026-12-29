//! The side panels of the plugins (#226): rows of text, which ted paints, each with what a click
//! does. It is ted that does it. The format is in `docs/plugins.md`.

use std::path::{Component, Path, PathBuf};

use serde::Deserialize;
use url::Url;

use crate::client::PluginClient;
use crate::manifest::is_invisible;
use crate::{Host, Icon, Installed, PanelManifest, Permissions};

/// The most rows a panel shows.
const MAX_ROWS: usize = 20_000;
/// The longest text of a row, in characters. The rest is not seen anyway.
const MAX_TEXT: usize = 500;

/// The longest id, value, text or address of an action, in bytes.
const MAX_ACTION: usize = 64 * 1024;

/// A panel of an installed plugin. Cheap to clone.
#[derive(Debug, Clone)]
pub struct PluginPanel {
    pub plugin: PluginClient,
    pub manifest: PanelManifest,
}

/// The panels of `installed`. The plugin does not start until one of them is shown.
pub fn panels(host: &Host, installed: &Installed) -> Vec<PluginPanel> {
    let Ok(manifest) = &installed.manifest else {
        return Vec::new();
    };
    let plugin = PluginClient {
        plugin: host.plugin(installed),
        name: manifest.name.clone(),
        permissions: manifest.permissions.clone(),
    };
    let panel = |panel: &PanelManifest| PluginPanel {
        plugin: plugin.clone(),
        manifest: panel.clone(),
    };
    manifest.panels.iter().map(panel).collect()
}

impl PluginPanel {
    /// What tells it from the panels of every plugin.
    pub fn key(&self) -> String {
        format!("{}/{}", self.plugin.id(), self.manifest.id)
    }
}

/// What a panel shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PanelContent {
    pub rows: Vec<Row>,
    /// Shown when there are no rows.
    pub empty: Option<Empty>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Row {
    /// The title of the rows under it.
    Heading {
        icon: Option<Icon>,
        text: String,
        #[serde(default)]
        detail: String,
    },
    Item {
        text: String,
        #[serde(default)]
        detail: String,
        /// What a click does.
        action: Option<Action>,
    },
}

/// What a click does.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Action {
    /// Runs a program, or stops it.
    Run(Run),
    /// Opens a file of the folder.
    Open {
        /// From the open folder, with `/`.
        path: String,
        /// From 1.
        line: Option<usize>,
    },
    /// Opens an address in the browser.
    Link {
        url: String,
    },
    Copy {
        text: String,
    },
    /// Tells the plugin.
    Event {
        id: String,
        #[serde(default)]
        value: String,
    },
}

/// A program of the permissions, in a folder of the open one.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
pub struct Run {
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// From the open folder, with `/`. Empty for the folder itself.
    #[serde(default)]
    pub dir: String,
}

impl Run {
    /// As it would be typed, for the user to see. ted writes it, and not the plugin.
    pub fn title(&self) -> String {
        let mut title = self.program.clone();
        for arg in &self.args {
            title.push(' ');
            match arg.is_empty() || arg.contains(char::is_whitespace) {
                true => title.push_str(&format!("{arg:?}")),
                false => title.push_str(arg),
            }
        }
        title
    }

    /// The folder it runs in.
    pub fn dir_in(&self, folder: &Path) -> PathBuf {
        match self.dir.is_empty() {
            true => folder.to_path_buf(),
            false => folder.join(&self.dir),
        }
    }
}

/// A panel with nothing in it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Empty {
    pub icon: Option<Icon>,
    pub title: String,
    #[serde(default)]
    pub text: String,
    /// Whether it has a button that looks at the folder and the programs again.
    #[serde(default)]
    pub retry: bool,
}

impl PanelContent {
    /// Checks what the plugin may do with `permissions`, and leaves every text as it can be shown.
    pub(crate) fn check(&mut self, permissions: &Permissions) -> Result<(), String> {
        self.rows.truncate(MAX_ROWS);
        for row in &mut self.rows {
            match row {
                Row::Heading { text, detail, .. } => {
                    clean(text);
                    clean(detail);
                }
                Row::Item {
                    text,
                    detail,
                    action,
                } => {
                    clean(text);
                    clean(detail);
                    if let Some(action) = action {
                        action.check(permissions)?;
                    }
                }
            }
        }
        if let Some(empty) = &mut self.empty {
            clean(&mut empty.title);
            clean(&mut empty.text);
        }
        Ok(())
    }
}

impl Action {
    fn check(&self, permissions: &Permissions) -> Result<(), String> {
        let long = match self {
            Action::Run(run) => return check_run(run, permissions),
            Action::Open { path, .. } => {
                return match !path.is_empty() && is_inside(path) {
                    true => Ok(()),
                    false => Err("a file it opens is not in the folder".into()),
                };
            }
            Action::Link { url } => {
                // The user sees where it goes, so nothing in it can hide.
                let web = Url::parse(url)
                    .is_ok_and(|address| matches!(address.scheme(), "http" | "https"));
                if !web || url.contains(is_invisible) {
                    return Err("a link is not an http:// or https:// address".into());
                }
                url.len()
            }
            Action::Copy { text } => text.len(),
            Action::Event { id, value } => id.len() + value.len(),
        };
        match long > MAX_ACTION {
            true => Err("an action is too long".into()),
            false => Ok(()),
        }
    }
}

fn check_run(run: &Run, permissions: &Permissions) -> Result<(), String> {
    if !permissions.run.contains(&run.program) {
        return Err(format!("it has no permission to run {:?}", run.program));
    }
    // The user is shown what runs, so nothing in it can hide.
    let seen = (run.args.iter()).all(|text| !text.contains(is_invisible));
    match seen && is_inside(&run.dir) {
        true => Ok(()),
        false => Err("what it runs is not valid".into()),
    }
}

/// Whether `path`, from the open folder and with `/`, stays in it.
fn is_inside(path: &str) -> bool {
    // On Windows a `\\` or a drive would get out of the folder too, and no path has them there.
    !path.contains(['\\', ':'])
        && !path.contains(is_invisible)
        && (Path::new(path).components()).all(|part| matches!(part, Component::Normal(_)))
}

/// Leaves `text` in one line that can be shown.
fn clean(text: &mut String) {
    if text.chars().count() > MAX_TEXT {
        *text = text.chars().take(MAX_TEXT).collect();
        text.push('…');
    }
    if text.contains(is_invisible) {
        *text = text.replace(is_invisible, " ");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn read(answer: &str) -> Result<PanelContent, String> {
        let permissions = Permissions {
            run: vec!["npm".into()],
            ..Permissions::default()
        };
        let mut content: PanelContent = serde_json::from_str(answer).unwrap();
        content.check(&permissions).map(|()| content)
    }

    #[test]
    fn the_content() {
        let content = read(
            r#"{"rows":[
            {"type":"heading","icon":"package","text":"shop","detail":"package.json"},
            {"type":"item","text":"de\nv","action":
                {"type":"run","program":"npm","args":["run","de v"],"dir":"a/b"}},
            {"type":"item","text":"x"}]}"#,
        );
        let run = Run {
            program: "npm".into(),
            args: vec!["run".into(), "de v".into()],
            dir: "a/b".into(),
        };
        assert_eq!(run.title(), "npm run \"de v\"");
        assert_eq!(run.dir_in(Path::new("/p")), Path::new("/p/a/b"));
        assert_eq!(
            content.unwrap().rows,
            [
                Row::Heading {
                    icon: Some(Icon::Package),
                    text: "shop".into(),
                    detail: "package.json".into(),
                },
                Row::Item {
                    text: "de v".into(),
                    detail: String::new(),
                    action: Some(Action::Run(run)),
                },
                Row::Item {
                    text: "x".into(),
                    detail: String::new(),
                    action: None,
                },
            ]
        );
        assert_eq!(read("{}"), Ok(PanelContent::default()));
    }

    fn act(action: serde_json::Value) -> Result<PanelContent, String> {
        let row = serde_json::json!({"type": "item", "text": "x", "action": action});
        read(&serde_json::json!({ "rows": [row] }).to_string())
    }

    #[test]
    fn it_runs_only_what_it_may_and_inside_the_folder() {
        let run = |program: &str, arg: &str, dir: &str| {
            act(serde_json::json!({"type": "run", "program": program, "args": [arg], "dir": dir}))
        };
        assert!(run("npm", "run", "").is_ok());
        assert!(run("npm", "run", "packages/a b").is_ok());
        for (program, arg, dir) in [
            ("sh", "run", ""),
            ("/usr/bin/npm", "run", ""),
            ("npm", "run", ".."),
            ("npm", "run", "a/../.."),
            ("npm", "run", "/etc"),
            ("npm", "run", "C:/x"),
            ("npm", "run", "..\\x"),
            ("npm", "a\u{202e}b", ""),
            ("npm", "a\nb", ""),
        ] {
            assert!(run(program, arg, dir).is_err(), "{program} {arg} {dir}");
        }
    }

    #[test]
    fn it_opens_only_files_of_the_folder_and_web_pages() {
        let open = |path: &str| act(serde_json::json!({"type": "open", "path": path, "line": 3}));
        assert!(open("src/a b.rs").is_ok());
        for path in ["", "..", "../x", "/etc/passwd", "a/../../x", "C:/x", "a\\b"] {
            assert!(open(path).is_err(), "{path}");
        }
        let link = |url: &str| act(serde_json::json!({"type": "link", "url": url}));
        assert!(link("https://a.example/x?y").is_ok());
        for url in [
            "",
            "a.example",
            "file:///etc/passwd",
            "javascript:x",
            "https://a\u{202e}b",
        ] {
            assert!(link(url).is_err(), "{url}");
        }
        let copy = |len: usize| act(serde_json::json!({"type": "copy", "text": "x".repeat(len)}));
        assert!(copy(MAX_ACTION).is_ok());
        assert!(copy(MAX_ACTION + 1).is_err());
    }

    #[test]
    fn long_texts_are_cut() {
        let mut text = "ñ".repeat(MAX_TEXT + 1);
        clean(&mut text);
        assert_eq!(text.chars().count(), MAX_TEXT + 1);
        assert!(text.ends_with('…'));
    }
}
