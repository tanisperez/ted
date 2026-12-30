//! What ted says to a plugin that has panels, and what it answers. Every message has the same
//! answer: the panels ted shows now, and what the plugin asks of ted. The format is in
//! `docs/plugins.md`.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::data::{Changes, Values};
use crate::host::LazyPlugin;
use crate::panels::{check_run, clean};
use crate::{
    EditorAccess, Host, Installed, Item, Manifest, PanelContent, Permissions, PluginId, Request,
    RequestError, Response, Run, Stopped,
};

/// An installed plugin that ted talks to. Cheap to clone. It starts with its first message.
#[derive(Debug, Clone)]
pub struct PluginClient {
    pub(crate) plugin: Arc<LazyPlugin>,
    pub name: String,
    pub permissions: Permissions,
    /// Whether it was loaded from the folder of its author, who is told why it fails.
    pub dev: bool,
}

/// The open folder, with what the permissions let the plugin see of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    /// Of ted, as in `es`.
    pub language: String,
    /// The programs of the permissions that are installed.
    pub programs: Vec<String>,
    /// The programs of the permissions that come with the folder, and where each one is: from the
    /// folder and with `/`.
    pub folder_programs: Vec<(String, String)>,
    /// The files with the names of the permissions: the path from the folder, with `/`, and the
    /// text.
    pub files: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub enum Message {
    /// The first one, and when something of the folder changes. With `refresh`, what the plugin
    /// got from its servers is old.
    Folder {
        folder: Arc<Folder>,
        /// What the plugin keeps for the folder.
        data: Values,
        refresh: bool,
    },
    /// The user changed the settings. These are all of them.
    Settings { values: BTreeMap<String, String> },
    /// Another panel shows.
    Show,
    /// The user clicked on something of `panel` that is for the plugin, or changed a control.
    Event {
        panel: String,
        id: String,
        value: String,
        /// What every control of the panel has.
        values: BTreeMap<String, String>,
    },
    /// The user ran a command. Without the permission or an open file, there is no `file`.
    Command {
        id: String,
        value: String,
        file: Option<Box<ActiveFile>>,
    },
    /// The time `panel` asked for has passed.
    Tick { panel: String },
    /// Some rows of the long list of `panel` are about to be seen.
    Rows { panel: String, range: Range<usize> },
    /// The response of the request `id`.
    Response {
        id: String,
        response: Result<Response, RequestError>,
    },
}

/// The file the user has open, for a command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActiveFile {
    /// From the open folder, with `/`. Only its name when it is not there, and empty without one.
    pub path: String,
    /// The name of its language.
    pub language: String,
    /// In bytes, as the selections.
    pub cursor: usize,
    /// In order. An empty one is a cursor.
    pub selections: Vec<Range<usize>>,
    pub text: String,
}

/// A change of the text of the file of the last command.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TextEdit {
    /// In bytes of the text the plugin was given.
    pub start: usize,
    pub end: usize,
    #[serde(default)]
    pub text: String,
}

/// Something the user is told in the status bar.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Notice {
    pub text: String,
    #[serde(default)]
    pub kind: NoticeKind,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoticeKind {
    #[default]
    Info,
    Success,
    Error,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Answer {
    /// The ones shown, by their id.
    pub panels: BTreeMap<String, PanelContent>,
    /// The ones asked for with [`Message::Rows`].
    pub rows: Vec<Item>,
    /// What it asks its servers. The response of each one is another message.
    pub requests: Vec<Request>,
    /// Changes of the file of the last command, in order and apart.
    pub edits: Vec<TextEdit>,
    pub notice: Option<Notice>,
    /// The id of a panel of the plugin to show.
    pub show: Option<String>,
    /// A program to run, as a click on a row does. Only for something the user has done.
    pub run: Option<Run>,
    /// What it wants to keep, for itself and for the folder.
    pub store: Changes,
    pub store_folder: Changes,
}

/// Why there is no answer.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PluginError {
    #[error(transparent)]
    Stopped(#[from] Stopped),
    #[error("its answer is not valid: {0}")]
    Answer(String),
}

/// The first line of a message, with what follows it.
#[derive(Serialize)]
struct Line<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    /// The panels ted shows now.
    panels: &'a [String],
    #[serde(flatten)]
    fields: Fields<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Fields<'a> {
    /// The texts of the files follow the line, one after another.
    Folder {
        name: &'a str,
        language: &'a str,
        programs: &'a [String],
        #[serde(skip_serializing_if = "<[_]>::is_empty")]
        folder_programs: &'a [(String, String)],
        /// The path and the length of each one, in bytes.
        files: Vec<(&'a str, usize)>,
        #[serde(skip_serializing_if = "BTreeMap::is_empty")]
        data: &'a Values,
        refresh: bool,
    },
    Settings {
        values: &'a BTreeMap<String, String>,
    },
    Show {},
    Event {
        panel: &'a str,
        id: &'a str,
        value: &'a str,
        values: &'a BTreeMap<String, String>,
    },
    Command {
        id: &'a str,
        value: &'a str,
        /// Its text follows the line.
        file: Option<FileLine<'a>>,
    },
    Tick {
        panel: &'a str,
    },
    Rows {
        panel: &'a str,
        start: usize,
        end: usize,
    },
    /// The body follows the line.
    Response {
        id: &'a str,
        status: u16,
        headers: &'a [(String, String)],
    },
    Failed {
        id: &'a str,
        error: RequestError,
    },
}

#[derive(Serialize)]
struct FileLine<'a> {
    path: &'a str,
    language: &'a str,
    cursor: usize,
    selections: Vec<(usize, usize)>,
}

impl PluginClient {
    /// The one of `installed`, which does not start until it is told something.
    pub fn of(host: &Host, installed: &Installed) -> Option<Self> {
        let manifest = installed.manifest.as_ref().ok()?;
        Some(Self::new(host, installed, manifest))
    }

    pub(crate) fn new(host: &Host, installed: &Installed, manifest: &Manifest) -> Self {
        Self {
            plugin: host.plugin(installed),
            name: manifest.name.clone(),
            permissions: manifest.permissions.clone(),
            dev: crate::dev::is_dev(&installed.dir),
        }
    }

    pub fn id(&self) -> &PluginId {
        &self.plugin.id
    }

    /// Sends `message` and checks the answer. `shown` are the ids of the panels ted shows now, and
    /// `root` the open folder: what the plugin keeps is written here, before the next message.
    /// Blocking.
    pub fn tell(
        &self,
        message: &Message,
        shown: &[String],
        root: Option<&Path>,
    ) -> Result<Answer, PluginError> {
        let answer = self.plugin.call_blocking(write(message, shown)?)?;
        let asked = matches!(message, Message::Event { .. } | Message::Command { .. });
        let mut answer = self
            .read(&answer, asked)
            .inspect_err(|problem| log::warn!("plugin {}: {problem}", self.plugin.id))?;
        let kept = |folder, changes| {
            if let Err(error) = self.plugin.store.write(folder, changes) {
                log::warn!("plugin {} cannot keep its data: {error}", self.plugin.id);
            }
        };
        kept(None, std::mem::take(&mut answer.store));
        let folder = std::mem::take(&mut answer.store_folder);
        if root.is_some() {
            kept(root, folder);
        }
        Ok(answer)
    }

    /// What the plugin keeps for the folder `root`. Blocking.
    pub fn folder_data(&self, root: Option<&Path>) -> Values {
        root.map_or_else(Values::new, |root| self.plugin.store.read(Some(root)))
    }

    /// The values of its settings from its next start. One that runs has to be told with
    /// [`Message::Settings`], or start again.
    pub fn set_settings(&self, values: BTreeMap<String, String>) {
        self.plugin.set_settings(values);
    }

    /// Makes a request. The response comes through the channel, once, and it is for
    /// [`Message::Response`].
    pub fn send(
        &self,
        request: Request,
    ) -> async_channel::Receiver<Result<Response, RequestError>> {
        request.send(&self.plugin.id, &self.permissions.http)
    }

    /// Starts the plugin again with its next message, which has to be the folder.
    pub fn restart(&self) {
        self.plugin.restart();
    }

    /// `asked` says whether the user has done something for it.
    fn read(&self, answer: &[u8], asked: bool) -> Result<Answer, PluginError> {
        let mut answer: Answer = serde_json::from_slice(answer)
            .map_err(|error| PluginError::Answer(error.to_string()))?;
        for panel in answer.panels.values_mut() {
            panel
                .check(&self.permissions)
                .map_err(PluginError::Answer)?;
        }
        for item in &mut answer.rows {
            item.check(&self.permissions).map_err(PluginError::Answer)?;
        }
        if !answer.edits.is_empty() {
            if self.permissions.editor != Some(EditorAccess::Write) {
                let problem = "it writes in the open file without the permission";
                return Err(PluginError::Answer(problem.into()));
            }
            let mut last = 0;
            for edit in &answer.edits {
                if edit.start < last || edit.end < edit.start {
                    let problem = "its changes of the file are not in order";
                    return Err(PluginError::Answer(problem.into()));
                }
                last = edit.end;
            }
        }
        if let Some(run) = &answer.run {
            if !asked {
                let problem = "it runs a program that nobody asked for";
                return Err(PluginError::Answer(problem.into()));
            }
            check_run(run, &self.permissions).map_err(PluginError::Answer)?;
        }
        if let Some(notice) = &mut answer.notice {
            clean(&mut notice.text);
        }
        for request in &answer.requests {
            (request.check(&self.permissions.http)).map_err(PluginError::Answer)?;
        }
        Ok(answer)
    }
}

fn write(message: &Message, panels: &[String]) -> Result<Vec<u8>, PluginError> {
    let (kind, fields) = match message {
        Message::Folder {
            folder,
            data,
            refresh,
        } => (
            "folder",
            Fields::Folder {
                name: &folder.name,
                language: &folder.language,
                programs: &folder.programs,
                folder_programs: &folder.folder_programs,
                files: (folder.files.iter())
                    .map(|(path, text)| (path.as_str(), text.len()))
                    .collect(),
                data,
                refresh: *refresh,
            },
        ),
        Message::Settings { values } => ("settings", Fields::Settings { values }),
        Message::Show => ("show", Fields::Show {}),
        Message::Event {
            panel,
            id,
            value,
            values,
        } => (
            "event",
            Fields::Event {
                panel,
                id,
                value,
                values,
            },
        ),
        Message::Command { id, value, file } => (
            "command",
            Fields::Command {
                id,
                value,
                file: file.as_ref().map(|file| FileLine {
                    path: &file.path,
                    language: &file.language,
                    cursor: file.cursor,
                    selections: (file.selections.iter())
                        .map(|range| (range.start, range.end))
                        .collect(),
                }),
            },
        ),
        Message::Tick { panel } => ("tick", Fields::Tick { panel }),
        Message::Rows { panel, range } => (
            "rows",
            Fields::Rows {
                panel,
                start: range.start,
                end: range.end,
            },
        ),
        Message::Response { id, response } => (
            "response",
            match response {
                Ok(response) => Fields::Response {
                    id,
                    status: response.status,
                    headers: &response.headers,
                },
                Err(error) => Fields::Failed { id, error: *error },
            },
        ),
    };
    let line = Line {
        kind,
        panels,
        fields,
    };
    let mut bytes =
        serde_json::to_vec(&line).map_err(|error| PluginError::Answer(error.to_string()))?;
    bytes.push(b'\n');
    match message {
        Message::Folder { folder, .. } => {
            for (_, text) in &folder.files {
                bytes.extend_from_slice(text.as_bytes());
            }
        }
        Message::Command {
            file: Some(file), ..
        } => bytes.extend_from_slice(file.text.as_bytes()),
        Message::Response {
            response: Ok(response),
            ..
        } => bytes.extend_from_slice(response.body.as_bytes()),
        _ => {}
    }
    Ok(bytes)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ManifestError;

    fn text(message: &Message) -> String {
        String::from_utf8(write(message, &["orders".into()]).unwrap()).unwrap()
    }

    #[test]
    fn the_messages() {
        let folder = Folder {
            name: "shop".into(),
            language: "es".into(),
            programs: vec!["npm".into()],
            folder_programs: vec![("mvnw".into(), "a".into())],
            files: vec![("a/x".into(), "ñ\n".into()), ("b".into(), "{}".into())],
        };
        assert_eq!(
            text(&Message::Folder {
                folder: Arc::new(folder),
                data: Values::from([("a".into(), "1".into())]),
                refresh: true
            }),
            concat!(
                r#"{"type":"folder","panels":["orders"],"name":"shop","language":"es","#,
                r#""programs":["npm"],"folder_programs":[["mvnw","a"]],"files":[["a/x",3],["b",2]],"#,
                r#""data":{"a":"1"},"refresh":true}"#,
                "\nñ\n{}"
            )
        );
        assert_eq!(
            text(&Message::Show),
            "{\"type\":\"show\",\"panels\":[\"orders\"]}\n"
        );
        let event = Message::Event {
            panel: "orders".into(),
            id: "detail".into(),
            value: "7".into(),
            values: BTreeMap::from([("mine".into(), "true".into())]),
        };
        assert_eq!(
            text(&event).trim_end(),
            r#"{"type":"event","panels":["orders"],"panel":"orders","id":"detail","value":"7","values":{"mine":"true"}}"#
        );
        let rows = Message::Rows {
            panel: "orders".into(),
            range: 3..5,
        };
        assert_eq!(
            text(&rows).trim_end(),
            r#"{"type":"rows","panels":["orders"],"panel":"orders","start":3,"end":5}"#
        );
        let command = |file| Message::Command {
            id: "find".into(),
            value: String::new(),
            file,
        };
        assert_eq!(
            text(&command(None)).trim_end(),
            r#"{"type":"command","panels":["orders"],"id":"find","value":"","file":null}"#
        );
        let file = ActiveFile {
            path: "a.txt".into(),
            language: "Text".into(),
            cursor: 2,
            selections: vec![0..2, 3..3],
            text: "ab\nc".into(),
        };
        assert_eq!(
            text(&command(Some(Box::new(file)))),
            concat!(
                r#"{"type":"command","panels":["orders"],"id":"find","value":"","file":"#,
                r#"{"path":"a.txt","language":"Text","cursor":2,"selections":[[0,2],[3,3]]}}"#,
                "\nab\nc"
            )
        );
        let response = |response| Message::Response {
            id: "list".into(),
            response,
        };
        let answered = Response {
            status: 200,
            headers: vec![("x-total".into(), "3".into())],
            body: "[1]\n".into(),
        };
        assert_eq!(
            text(&response(Ok(answered))),
            concat!(
                r#"{"type":"response","panels":["orders"],"id":"list","status":200,"#,
                r#""headers":[["x-total","3"]]}"#,
                "\n[1]\n"
            )
        );
        assert_eq!(
            text(&response(Err(RequestError::TooLarge))).trim_end(),
            r#"{"type":"response","panels":["orders"],"id":"list","error":"too_large"}"#
        );
    }

    #[test]
    fn the_answers() {
        let installed = Installed {
            id: PluginId::new("orders").unwrap(),
            dir: "/nowhere".into(),
            manifest: Err(ManifestError::Api(0)),
        };
        let mut client = PluginClient {
            dev: false,
            plugin: Host::new(Path::new("/nowhere")).plugin(&installed),
            name: "Orders".into(),
            permissions: Permissions {
                http: vec!["https://a.example".into()],
                ..Permissions::default()
            },
        };
        let read = |answer: String| client.read(answer.as_bytes(), true);
        assert_eq!(read("{}".into()), Ok(Answer::default()));
        assert!(read("[1".into()).is_err());
        let ask = |url: &str| read(format!(r#"{{"requests":[{{"id":"a","url":"{url}"}}]}}"#));
        let answer = ask("https://a.example/x").unwrap();
        assert_eq!(answer.requests[0].method, crate::Method::Get);
        assert!(ask("https://b.example/x").is_err());
        let run = |action: &str| {
            read(format!(
                r#"{{"panels":{{"orders":{{"rows":[{{"type":"item","text":"x","action":{action}}}]}}}}}}"#
            ))
        };
        assert!(run(r#"{"type":"event","id":"a"}"#).is_ok());
        assert!(run(r#"{"type":"run","program":"sh"}"#).is_err());

        let edits = r#"{"edits":[{"start":0,"end":2,"text":"x"},{"start":2,"end":2}]}"#;
        client.permissions.editor = Some(EditorAccess::Read);
        assert!(client.read(edits.as_bytes(), false).is_err());
        client.permissions.editor = Some(EditorAccess::Write);
        assert_eq!(client.read(edits.as_bytes(), false).unwrap().edits.len(), 2);
        let mixed = br#"{"edits":[{"start":3,"end":4},{"start":0,"end":1}]}"#;
        assert!(client.read(mixed, false).is_err());
        // Nothing runs by itself, nor without the permission.
        client.permissions.run = vec!["mvn".into()];
        let run = br#"{"run":{"program":"mvn","args":["test"]}}"#;
        assert_eq!(
            client.read(run, true).unwrap().run.unwrap().title(),
            "mvn test"
        );
        assert!(client.read(run, false).is_err());
        assert!(client.read(br#"{"run":{"program":"sh"}}"#, true).is_err());
        let notice = client.read(br#"{"notice":{"text":"a\u202eb","kind":"error"}}"#, false);
        let notice = notice.unwrap().notice.unwrap();
        assert_eq!(
            (notice.text.as_str(), notice.kind),
            ("a b", NoticeKind::Error)
        );
    }
}
