//! What ted says to a plugin that has panels, and what it answers. Every message has the same
//! answer: the panels ted shows now, and what the plugin asks of ted. The format is in
//! `docs/plugins.md`.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::host::LazyPlugin;
use crate::{Item, PanelContent, Permissions, PluginId, Request, RequestError, Response, Stopped};

/// An installed plugin that ted talks to. Cheap to clone. It starts with its first message.
#[derive(Debug, Clone)]
pub struct PluginClient {
    pub(crate) plugin: Arc<LazyPlugin>,
    pub name: String,
    pub permissions: Permissions,
}

/// The open folder, with what the permissions let the plugin see of it.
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

#[derive(Debug, Clone)]
pub enum Message {
    /// The first one, and when something of the folder changes. With `refresh`, what the plugin
    /// got from its servers is old.
    Folder { folder: Arc<Folder>, refresh: bool },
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
    /// Some rows of the long list of `panel` are about to be seen.
    Rows { panel: String, range: Range<usize> },
    /// The response of the request `id`.
    Response {
        id: String,
        response: Result<Response, RequestError>,
    },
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
        /// The path and the length of each one, in bytes.
        files: Vec<(&'a str, usize)>,
        refresh: bool,
    },
    Show {},
    Event {
        panel: &'a str,
        id: &'a str,
        value: &'a str,
        values: &'a BTreeMap<String, String>,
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

impl PluginClient {
    pub fn id(&self) -> &PluginId {
        &self.plugin.id
    }

    /// Sends `message` and checks the answer. `shown` are the ids of the panels ted shows now.
    /// Blocking.
    pub fn tell(&self, message: &Message, shown: &[String]) -> Result<Answer, PluginError> {
        let answer = self.plugin.call_blocking(write(message, shown)?)?;
        self.read(&answer)
            .inspect_err(|problem| log::warn!("plugin {}: {problem}", self.plugin.id))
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

    fn read(&self, answer: &[u8]) -> Result<Answer, PluginError> {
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
        for request in &answer.requests {
            (request.check(&self.permissions.http)).map_err(PluginError::Answer)?;
        }
        Ok(answer)
    }
}

fn write(message: &Message, panels: &[String]) -> Result<Vec<u8>, PluginError> {
    let (kind, fields) = match message {
        Message::Folder { folder, refresh } => (
            "folder",
            Fields::Folder {
                name: &folder.name,
                language: &folder.language,
                programs: &folder.programs,
                files: (folder.files.iter())
                    .map(|(path, text)| (path.as_str(), text.len()))
                    .collect(),
                refresh: *refresh,
            },
        ),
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
    use std::path::{Path, PathBuf};

    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{Host, Installed, ManifestError};

    fn text(message: &Message) -> String {
        String::from_utf8(write(message, &["orders".into()]).unwrap()).unwrap()
    }

    #[test]
    fn the_messages() {
        let folder = Folder {
            name: "shop".into(),
            language: "es".into(),
            programs: vec!["npm".into()],
            files: vec![("a/x".into(), "ñ\n".into()), ("b".into(), "{}".into())],
        };
        assert_eq!(
            text(&Message::Folder {
                folder: Arc::new(folder),
                refresh: true
            }),
            concat!(
                r#"{"type":"folder","panels":["orders"],"name":"shop","language":"es","#,
                r#""programs":["npm"],"files":[["a/x",3],["b",2]],"refresh":true}"#,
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
            dir: PathBuf::from("/nowhere"),
            manifest: Err(ManifestError::Api(0)),
        };
        let client = PluginClient {
            plugin: Host::new(Path::new("/nowhere")).plugin(&installed),
            name: "Orders".into(),
            permissions: Permissions {
                http: vec!["https://a.example".into()],
                ..Permissions::default()
            },
        };
        let read = |answer: String| client.read(answer.as_bytes());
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
    }
}
