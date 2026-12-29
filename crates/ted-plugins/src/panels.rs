//! The side panels of the plugins (#226). ted gives a plugin the files of the folder it may read,
//! and it answers with what the panel shows: rows of text, which ted paints. A row may have a
//! program, and it is ted that runs it. A panel may also ask a server for something: ted makes the
//! request and asks for the panel again with the response (`http.rs`). The format is in
//! `docs/plugins.md`.

use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::host::LazyPlugin;
use crate::manifest::is_invisible;
use crate::{
    Host, Icon, Installed, PanelManifest, Permissions, Request, RequestError, Response, Stopped,
};

/// The most rows a panel shows.
const MAX_ROWS: usize = 20_000;
/// The longest text of a row, in characters. The rest is not seen anyway.
const MAX_TEXT: usize = 500;

/// A panel of an installed plugin. Cheap to clone.
#[derive(Debug, Clone)]
pub struct PluginPanel {
    plugin: Arc<LazyPlugin>,
    pub manifest: PanelManifest,
    /// The name of the plugin.
    pub name: String,
    pub permissions: Permissions,
    /// How many answers it has given. Held while it answers.
    turns: Arc<Mutex<u64>>,
}

/// The panels of `installed`. The plugin does not start until one of them is shown.
pub fn panels(host: &Host, installed: &Installed) -> Vec<PluginPanel> {
    let Ok(manifest) = &installed.manifest else {
        return Vec::new();
    };
    let plugin = host.plugin(installed);
    let panel = |panel: &PanelManifest| PluginPanel {
        plugin: plugin.clone(),
        manifest: panel.clone(),
        name: manifest.name.clone(),
        permissions: manifest.permissions.clone(),
        turns: Arc::default(),
    };
    manifest.panels.iter().map(panel).collect()
}

/// What a panel is made from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    /// Of ted, as in `es`.
    pub language: String,
    /// The programs of the permissions that are installed.
    pub programs: Vec<String>,
    /// The files with the names of the permissions: the path from the folder, with `/`, and the
    /// text.
    pub files: Vec<(String, String)>,
}

/// What a panel shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct PanelContent {
    pub rows: Vec<Row>,
    /// Shown when there are no rows.
    pub empty: Option<Empty>,
    /// What it asks its servers. Each response makes the panel again.
    pub requests: Vec<Request>,
}

/// What a panel shows, or why not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelAnswer {
    /// It grows with each answer of the panel. Two of them may arrive in another order, as each
    /// one is waited for in its own task.
    pub turn: u64,
    pub content: Result<PanelContent, PanelError>,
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
        /// What a click runs.
        run: Option<Run>,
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

/// Why a panel has nothing to show.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PanelError {
    #[error(transparent)]
    Stopped(#[from] Stopped),
    #[error("its answer is not valid: {0}")]
    Answer(String),
}

/// The first line of the message. The texts of the files follow it, one after another.
#[derive(Serialize)]
struct PanelMessage<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    panel: &'a str,
    name: &'a str,
    language: &'a str,
    programs: &'a [String],
    /// The path and the length of each one, in bytes.
    files: Vec<(&'a str, usize)>,
    refresh: bool,
}

/// The first line of the message with a response. Its body follows it.
#[derive(Serialize)]
struct ResponseMessage<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    panel: &'a str,
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<u16>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    headers: &'a [(String, String)],
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<RequestError>,
}

impl PluginPanel {
    /// Asks the plugin what to show for `folder`, and checks it. With `refresh`, what it got from
    /// its servers is old. Blocking.
    pub fn describe(&self, folder: &Folder, refresh: bool) -> PanelAnswer {
        self.ask(self.message(folder, refresh))
    }

    /// Makes a request of the panel. The response comes through the channel, once, and it is for
    /// [`PluginPanel::respond`].
    pub fn send(
        &self,
        request: Request,
    ) -> async_channel::Receiver<Result<Response, RequestError>> {
        request.send(&self.plugin.id, &self.permissions.http)
    }

    /// Gives the plugin the response of the request `id`, and asks what to show now. Blocking.
    pub fn respond(&self, id: &str, response: &Result<Response, RequestError>) -> PanelAnswer {
        self.ask(self.response_message(id, response))
    }

    fn ask(&self, message: Result<Vec<u8>, PanelError>) -> PanelAnswer {
        let mut turn = self.turns.lock().unwrap_or_else(PoisonError::into_inner);
        *turn += 1;
        let content = message
            .and_then(|message| Ok(self.plugin.call_blocking(message)?))
            .and_then(|answer| self.read_answer(&answer))
            .inspect_err(|problem| log::warn!("plugin {}: {problem}", self.plugin.id));
        PanelAnswer {
            turn: *turn,
            content,
        }
    }

    /// Starts the plugin again with its next message.
    pub fn restart(&self) {
        self.plugin.restart();
    }

    /// What tells it from the panels of every plugin.
    pub fn key(&self) -> String {
        format!("{}/{}", self.plugin.id, self.manifest.id)
    }

    fn message(&self, folder: &Folder, refresh: bool) -> Result<Vec<u8>, PanelError> {
        let header = PanelMessage {
            kind: "panel",
            panel: &self.manifest.id,
            name: &folder.name,
            language: &folder.language,
            programs: &folder.programs,
            files: (folder.files.iter())
                .map(|(path, text)| (path.as_str(), text.len()))
                .collect(),
            refresh,
        };
        let mut message = first_line(&header)?;
        for (_, text) in &folder.files {
            message.extend_from_slice(text.as_bytes());
        }
        Ok(message)
    }

    fn response_message(
        &self,
        id: &str,
        response: &Result<Response, RequestError>,
    ) -> Result<Vec<u8>, PanelError> {
        let answered = response.as_ref().ok();
        let mut message = first_line(&ResponseMessage {
            kind: "response",
            panel: &self.manifest.id,
            id,
            status: answered.map(|response| response.status),
            headers: answered.map_or(&[], |response| &response.headers),
            error: response.as_ref().err().copied(),
        })?;
        if let Some(response) = answered {
            message.extend_from_slice(response.body.as_bytes());
        }
        Ok(message)
    }

    fn read_answer(&self, answer: &[u8]) -> Result<PanelContent, PanelError> {
        let mut content: PanelContent = serde_json::from_slice(answer)
            .map_err(|error| PanelError::Answer(error.to_string()))?;
        content.rows.truncate(MAX_ROWS);
        for row in &mut content.rows {
            match row {
                Row::Heading { text, detail, .. } => {
                    clean(text);
                    clean(detail);
                }
                Row::Item { text, detail, run } => {
                    clean(text);
                    clean(detail);
                    if let Some(run) = run {
                        self.check_run(run)?;
                    }
                }
            }
        }
        if let Some(empty) = &mut content.empty {
            clean(&mut empty.title);
            clean(&mut empty.text);
        }
        for request in &content.requests {
            (request.check(&self.permissions.http)).map_err(PanelError::Answer)?;
        }
        Ok(content)
    }

    fn check_run(&self, run: &Run) -> Result<(), PanelError> {
        if !self.permissions.run.contains(&run.program) {
            let problem = format!("it has no permission to run {:?}", run.program);
            return Err(PanelError::Answer(problem));
        }
        // On Windows a `\` or a drive would get out of the folder too, and no path has them there.
        let inside = !run.dir.contains(['\\', ':'])
            && (Path::new(&run.dir).components()).all(|part| matches!(part, Component::Normal(_)));
        // The user is shown what runs, so nothing in it can hide.
        let seen = (run.args.iter().chain([&run.dir])).all(|text| !text.contains(is_invisible));
        match inside && seen {
            true => Ok(()),
            false => Err(PanelError::Answer("what it runs is not valid".into())),
        }
    }
}

/// The line of JSON that starts a message.
fn first_line(header: &impl Serialize) -> Result<Vec<u8>, PanelError> {
    let mut line =
        serde_json::to_vec(header).map_err(|error| PanelError::Answer(error.to_string()))?;
    line.push(b'\n');
    Ok(line)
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
    use crate::{PanelKeys, PluginId};

    fn panel() -> PluginPanel {
        let installed = Installed {
            id: PluginId::new("npm").unwrap(),
            dir: PathBuf::from("/nowhere"),
            manifest: Err(crate::ManifestError::Api(0)),
        };
        PluginPanel {
            plugin: Host::new(Path::new("/nowhere")).plugin(&installed),
            manifest: PanelManifest {
                id: "scripts".into(),
                title: "npm".into(),
                icon: Icon::Package,
                keys: PanelKeys::default(),
            },
            name: "npm".into(),
            permissions: Permissions {
                run: vec!["npm".into()],
                read: Vec::new(),
                http: vec!["https://a.example".into()],
            },
            turns: Arc::default(),
        }
    }

    #[test]
    fn the_message() {
        let folder = Folder {
            name: "shop".into(),
            language: "es".into(),
            programs: vec!["npm".into()],
            files: vec![("a/x".into(), "ñ\n".into()), ("b".into(), "{}".into())],
        };
        let expected = concat!(
            r#"{"type":"panel","panel":"scripts","name":"shop","language":"es","#,
            r#""programs":["npm"],"files":[["a/x",3],["b",2]],"refresh":true}"#,
            "\nñ\n{}"
        );
        assert_eq!(panel().message(&folder, true).unwrap(), expected.as_bytes());
    }

    #[test]
    fn the_answer() {
        let answer = r#"{"rows":[
            {"type":"heading","icon":"package","text":"shop","detail":"package.json"},
            {"type":"item","text":"de\nv","run":{"program":"npm","args":["run","de v"],"dir":"a/b"}},
            {"type":"item","text":"x"}]}"#;
        let content = panel().read_answer(answer.as_bytes()).unwrap();
        let run = Run {
            program: "npm".into(),
            args: vec!["run".into(), "de v".into()],
            dir: "a/b".into(),
        };
        assert_eq!(run.title(), "npm run \"de v\"");
        assert_eq!(run.dir_in(Path::new("/p")), Path::new("/p/a/b"));
        assert_eq!(
            content.rows,
            [
                Row::Heading {
                    icon: Some(Icon::Package),
                    text: "shop".into(),
                    detail: "package.json".into(),
                },
                Row::Item {
                    text: "de v".into(),
                    detail: String::new(),
                    run: Some(run),
                },
                Row::Item {
                    text: "x".into(),
                    detail: String::new(),
                    run: None,
                },
            ]
        );
        assert_eq!(panel().read_answer(b"{}").unwrap(), PanelContent::default());
    }

    #[test]
    fn it_runs_only_what_it_may_and_inside_the_folder() {
        let answer = |program: &str, arg: &str, dir: &str| {
            let run = serde_json::json!({"program": program, "args": [arg], "dir": dir});
            let row = serde_json::json!({"type": "item", "text": "x", "run": run});
            let answer = serde_json::json!({ "rows": [row] }).to_string();
            panel().read_answer(answer.as_bytes())
        };
        assert!(answer("npm", "run", "").is_ok());
        assert!(answer("npm", "run", "packages/a b").is_ok());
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
            assert!(answer(program, arg, dir).is_err(), "{program} {arg} {dir}");
        }
    }

    #[test]
    fn the_message_with_a_response() {
        let mut response = Ok(Response {
            status: 200,
            headers: vec![("x-total".into(), "3".into())],
            body: "[1]\n".into(),
        });
        assert_eq!(
            panel().response_message("list", &response).unwrap(),
            concat!(
                r#"{"type":"response","panel":"scripts","id":"list","status":200,"#,
                r#""headers":[["x-total","3"]]}"#,
                "\n[1]\n"
            )
            .as_bytes()
        );
        response = Err(RequestError::TooLarge);
        assert_eq!(
            panel().response_message("list", &response).unwrap(),
            b"{\"type\":\"response\",\"panel\":\"scripts\",\"id\":\"list\",\"error\":\"too_large\"}\n"
        );
    }

    #[test]
    fn it_asks_only_its_servers() {
        let answer = |url: &str| {
            let request = serde_json::json!({"id": "a", "url": url});
            let answer = serde_json::json!({ "requests": [request] }).to_string();
            panel().read_answer(answer.as_bytes())
        };
        let content = answer("https://a.example/x").unwrap();
        assert_eq!(content.requests[0].method, crate::Method::Get);
        assert!(answer("https://b.example/x").is_err());
    }

    #[test]
    fn long_texts_are_cut() {
        let mut text = "ñ".repeat(MAX_TEXT + 1);
        clean(&mut text);
        assert_eq!(text.chars().count(), MAX_TEXT + 1);
        assert!(text.ends_with('…'));
    }
}
