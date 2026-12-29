//! The messages of ted and their answers, for [`export!`](crate::export).

use std::collections::HashMap;

use serde::Deserialize;

use crate::{File, Folder, Panel, Plugin, RequestError, Response};

/// The plugin with its message and its answer, which stay in memory until the next message.
#[derive(Default)]
pub struct Guest<P> {
    plugin: P,
    message: Vec<u8>,
    answer: Vec<u8>,
    /// The last folder of the panels that ask a server, by the id of the panel: a response makes
    /// the panel again.
    folders: HashMap<String, Folder>,
}

/// The first line of a message. What follows it depends on its type.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Header {
    Analyze {
        language: String,
    },
    Panel {
        panel: String,
        name: String,
        language: String,
        programs: Vec<String>,
        /// The path and the bytes of each one.
        files: Vec<(String, usize)>,
        #[serde(default)]
        refresh: bool,
    },
    Response {
        panel: String,
        id: String,
        #[serde(default)]
        status: u16,
        #[serde(default)]
        headers: Vec<(String, String)>,
        error: Option<RequestError>,
    },
}

impl<P: Plugin> Guest<P> {
    /// Where ted writes its next message, of `len` bytes.
    pub fn message(&mut self, len: usize) -> &mut [u8] {
        self.message.clear();
        self.message.resize(len, 0);
        &mut self.message
    }

    /// Handles the message. A message of a later ted that this API does not know gets `{}`.
    pub fn handle(&mut self) -> &[u8] {
        self.answer.clear();
        let text = std::str::from_utf8(&self.message).unwrap_or_default();
        let (header, body) = text.split_once('\n').unwrap_or((text, ""));
        match serde_json::from_str(header) {
            Ok(Header::Analyze { language }) => {
                (self.plugin.analyze(&language, body)).write(&mut self.answer);
            }
            Ok(Header::Panel {
                panel,
                name,
                language,
                programs,
                files,
                refresh,
            }) => {
                let mut rest = body;
                let files = files.into_iter().map(|(path, len)| {
                    let (text, after) = rest.split_at_checked(len).unwrap_or((rest, ""));
                    rest = after;
                    let text = text.to_string();
                    File { path, text }
                });
                let mut folder = Folder {
                    files: files.collect(),
                    name,
                    language,
                    programs,
                    refresh,
                };
                let shown = self.plugin.panel(&panel, &folder);
                write(&shown, &mut self.answer);
                if !shown.requests.is_empty() || self.folders.contains_key(&panel) {
                    folder.refresh = false;
                    self.folders.insert(panel, folder);
                }
            }
            Ok(Header::Response {
                panel,
                id,
                status,
                headers,
                error,
            }) => {
                let response = match error {
                    Some(error) => Err(error),
                    None => Ok(Response {
                        status,
                        headers,
                        body: body.to_string(),
                    }),
                };
                self.plugin.response(&panel, &id, response);
                match self.folders.get(&panel) {
                    Some(folder) => write(&self.plugin.panel(&panel, folder), &mut self.answer),
                    None => self.answer.extend_from_slice(b"{}"),
                }
            }
            Err(_) => self.answer.extend_from_slice(b"{}"),
        }
        &self.answer
    }
}

/// Writing to memory does not fail.
fn write(panel: &Panel, answer: &mut Vec<u8>) {
    let _ = serde_json::to_writer(answer, panel);
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{Analysis, Color, Icon, Item, Link, Request, Run};

    /// Colors the whole text and links it to a file named as the language.
    #[derive(Default)]
    struct Whole;

    impl Plugin for Whole {
        fn analyze(&mut self, language: &str, text: &str) -> Analysis {
            let mut analysis = Analysis::default();
            analysis.color(0..text.len(), Color::Type);
            analysis.link(1..2, Link::File(language.into()));
            analysis
        }

        /// A row for each file, with its text.
        fn panel(&mut self, panel: &str, folder: &Folder) -> Panel {
            let mut shown = Panel::default();
            shown.heading(Icon::Package, panel, &folder.name);
            for file in &folder.files {
                let run = Run::new(&folder.programs[0], [&folder.language]).dir("a");
                shown.item(Item::new(&file.path).detail(&file.text).run(run));
            }
            shown
        }
    }

    fn answer(guest: &mut Guest<Whole>, message: &str) -> Vec<u8> {
        (guest.message(message.len())).copy_from_slice(message.as_bytes());
        guest.handle().to_vec()
    }

    #[test]
    fn an_analysis() {
        let mut guest = Guest::default();
        let message = "{\"type\":\"analyze\",\"language\":\"a\\\"b\"}\nab\ncd";
        let mut expected = b"{\"links\":[[1,2,\"file\",\"a\\\"b\"]]}\n".to_vec();
        for number in [0u32, 5, 9] {
            expected.extend(number.to_le_bytes());
        }
        assert_eq!(answer(&mut guest, message), expected);
        // The next one starts again.
        assert_eq!(answer(&mut guest, message), expected);
    }

    #[test]
    fn a_panel() {
        let message = concat!(
            r#"{"type":"panel","panel":"p","name":"shop","language":"es","programs":["npm"],"#,
            r#""files":[["x",3],["y",1]]}"#,
            "\nñ\n2"
        );
        let expected = concat!(
            r#"{"rows":[{"type":"heading","icon":"package","text":"p","detail":"shop"},"#,
            r#"{"type":"item","text":"x","detail":"ñ\n","run":{"program":"npm","args":["es"],"dir":"a"}},"#,
            r#"{"type":"item","text":"y","detail":"2","run":{"program":"npm","args":["es"],"dir":"a"}}],"#,
            r#""empty":null}"#
        );
        let answer = answer(&mut Guest::default(), message);
        assert_eq!(String::from_utf8_lossy(&answer), expected);
    }

    /// Shows the last response, and asks for it when it has none.
    #[derive(Default)]
    struct Remote(Option<Result<Response, RequestError>>);

    impl Plugin for Remote {
        fn panel(&mut self, _panel: &str, folder: &Folder) -> Panel {
            if folder.refresh {
                self.0 = None;
            }
            let mut shown = Panel::default();
            match &self.0 {
                Some(response) => shown.item(Item::new(format!("{} {response:?}", folder.name))),
                None => shown.request(Request::post("list", "http://a").json("{}")),
            }
            shown
        }

        fn response(&mut self, panel: &str, id: &str, response: Result<Response, RequestError>) {
            assert_eq!((panel, id), ("p", "list"));
            self.0 = Some(response);
        }
    }

    #[test]
    fn a_request_and_its_response() {
        let mut guest = Guest::<Remote>::default();
        let mut answer = |message: &str| {
            (guest.message(message.len())).copy_from_slice(message.as_bytes());
            String::from_utf8_lossy(guest.handle()).into_owned()
        };
        let panel = |refresh: bool| {
            format!(
                r#"{{"type":"panel","panel":"p","name":"shop","language":"en","programs":[],"files":[],"refresh":{refresh}}}"#
            )
        };
        let request = concat!(
            r#"{"rows":[],"empty":null,"requests":[{"id":"list","method":"POST","url":"http://a","#,
            r#""headers":[["content-type","application/json"]],"body":"{}"}]}"#
        );
        assert_eq!(answer(&panel(true)), request);
        let shown = answer(
            "{\"type\":\"response\",\"panel\":\"p\",\"id\":\"list\",\"status\":200,\"headers\":[[\"a\",\"b\"]]}\nñ\n2",
        );
        assert!(shown.contains("shop Ok("), "{shown}");
        assert!(shown.contains("200") && shown.contains("ñ"), "{shown}");
        // It keeps it until the user wants it again.
        assert_eq!(answer(&panel(false)), shown);
        assert_eq!(answer(&panel(true)), request);
        for (error, name) in [("tls", "Tls"), ("something_new", "Failed")] {
            let message =
                format!(r#"{{"type":"response","panel":"p","id":"list","error":"{error}"}}"#);
            assert!(answer(&message).contains(&format!("shop Err({name})")));
        }
    }

    #[test]
    fn a_message_of_another_ted() {
        let mut guest = Guest::default();
        assert_eq!(answer(&mut guest, "{\"type\":\"dance\"}\n"), b"{}");
        assert_eq!(answer(&mut guest, ""), b"{}");
    }
}
