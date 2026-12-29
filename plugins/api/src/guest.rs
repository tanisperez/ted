//! The messages of ted and their answers, for [`export!`](crate::export).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{Event, File, Folder, Panel, Plugin, Request, RequestError, Response, Ted};

/// The plugin with its message and its answer, which stay in memory until the next message.
#[derive(Default)]
pub struct Guest<P> {
    plugin: P,
    ted: Ted,
    message: Vec<u8>,
    answer: Vec<u8>,
}

/// The first line of a message. What follows it depends on its type.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Header {
    Analyze {
        language: String,
    },
    Folder {
        name: String,
        language: String,
        programs: Vec<String>,
        /// The path and the bytes of each one.
        files: Vec<(String, usize)>,
        refresh: bool,
    },
    Show,
    Event {
        panel: String,
        id: String,
        value: String,
    },
    Response {
        id: String,
        #[serde(default)]
        status: u16,
        #[serde(default)]
        headers: Vec<(String, String)>,
        error: Option<RequestError>,
    },
}

/// The panels ted shows now, in any message.
#[derive(Deserialize)]
struct Shown {
    #[serde(default)]
    panels: Vec<String>,
}

/// The answer of every message but `analyze`.
#[derive(Serialize)]
struct Answer<'a> {
    panels: BTreeMap<&'a str, Panel>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    requests: Vec<Request>,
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
        let (line, body) = text.split_once('\n').unwrap_or((text, ""));
        let Ok(header) = serde_json::from_str(line) else {
            self.answer.extend_from_slice(b"{}");
            return &self.answer;
        };
        let (plugin, ted) = (&mut self.plugin, &mut self.ted);
        match header {
            Header::Analyze { language } => {
                (plugin.analyze(&language, body)).write(&mut self.answer);
                return &self.answer;
            }
            Header::Folder {
                name,
                language,
                programs,
                files,
                refresh,
            } => {
                let mut rest = body;
                let files = files.into_iter().map(|(path, len)| {
                    let (text, after) = rest.split_at_checked(len).unwrap_or((rest, ""));
                    rest = after;
                    File::new(path, text)
                });
                ted.set_folder(Folder {
                    files: files.collect(),
                    name,
                    language,
                    programs,
                });
                if refresh {
                    plugin.refresh(ted);
                }
            }
            Header::Show => {}
            Header::Event { panel, id, value } => {
                plugin.event(&Event { panel, id, value }, ted);
            }
            Header::Response {
                id,
                status,
                headers,
                error,
            } => {
                let response = match error {
                    Some(error) => Err(error),
                    None => Ok(Response {
                        status,
                        headers,
                        body: body.to_string(),
                    }),
                };
                plugin.response(&id, response, ted);
            }
        }
        let shown = serde_json::from_str(line).map_or(Vec::new(), |shown: Shown| shown.panels);
        let panels = (shown.iter())
            .map(|panel| (panel.as_str(), plugin.panel(panel, ted)))
            .collect();
        let answer = Answer {
            panels,
            requests: ted.take_requests(),
        };
        // Writing to memory does not fail.
        let _ = serde_json::to_writer(&mut self.answer, &answer);
        &self.answer
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{Action, Analysis, Color, Empty, Icon, Item, Link, Run};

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
        fn panel(&mut self, panel: &str, ted: &mut Ted) -> Panel {
            let folder = ted.folder();
            let mut shown = Panel::default();
            shown.heading(Icon::Package, panel, &folder.name);
            for file in &folder.files {
                let run = Run::new(&folder.programs[0], [&folder.language]).dir("a");
                shown.item(Item::new(&file.path).detail(&file.text).action(run.into()));
            }
            shown
        }
    }

    fn answer<P: Plugin>(guest: &mut Guest<P>, message: &str) -> String {
        (guest.message(message.len())).copy_from_slice(message.as_bytes());
        String::from_utf8_lossy(guest.handle()).into_owned()
    }

    #[test]
    fn an_analysis() {
        let mut guest = Guest::<Whole>::default();
        let message = "{\"type\":\"analyze\",\"language\":\"a\\\"b\"}\nab\ncd";
        let mut expected = b"{\"links\":[[1,2,\"file\",\"a\\\"b\"]]}\n".to_vec();
        for number in [0u32, 5, 9] {
            expected.extend(number.to_le_bytes());
        }
        let expected = String::from_utf8_lossy(&expected);
        assert_eq!(answer(&mut guest, message), expected);
        // The next one starts again.
        assert_eq!(answer(&mut guest, message), expected);
    }

    #[test]
    fn a_panel() {
        let message = concat!(
            r#"{"type":"folder","panels":["p"],"name":"shop","language":"es","programs":["npm"],"#,
            r#""files":[["x",3],["y",1]],"refresh":true}"#,
            "\nñ\n2"
        );
        let expected = concat!(
            r#"{"panels":{"p":{"rows":[{"type":"heading","icon":"package","text":"p","detail":"shop"},"#,
            r#"{"type":"item","text":"x","detail":"ñ\n","action":{"type":"run","program":"npm","args":["es"],"dir":"a"}},"#,
            r#"{"type":"item","text":"y","detail":"2","action":{"type":"run","program":"npm","args":["es"],"dir":"a"}}],"#,
            r#""empty":null}}}"#
        );
        let mut guest = Guest::<Whole>::default();
        assert_eq!(answer(&mut guest, message), expected);
        // It keeps the folder, and makes only the panels that are shown.
        let show = |panels: &str| format!(r#"{{"type":"show","panels":[{panels}]}}"#);
        assert_eq!(answer(&mut guest, &show("\"p\"")), expected);
        assert_eq!(answer(&mut guest, &show("")), r#"{"panels":{}}"#);
    }

    #[test]
    fn the_actions() {
        let json = |action: Action| serde_json::to_string(&action).unwrap_or_default();
        assert_eq!(
            json(Action::open("a/b")),
            r#"{"type":"open","path":"a/b","line":null}"#
        );
        assert_eq!(
            json(Action::open_at("a/b", 3)),
            r#"{"type":"open","path":"a/b","line":3}"#
        );
        assert_eq!(
            json(Action::link("https://a")),
            r#"{"type":"link","url":"https://a"}"#
        );
        assert_eq!(json(Action::copy("a")), r#"{"type":"copy","text":"a"}"#);
        assert_eq!(
            json(Action::event("a", "1")),
            r#"{"type":"event","id":"a","value":"1"}"#
        );
    }

    /// Shows the last response, and asks for another with each event.
    #[derive(Default)]
    struct Remote(Option<Result<Response, RequestError>>);

    impl Plugin for Remote {
        fn refresh(&mut self, ted: &mut Ted) {
            self.0 = None;
            ted.request(Request::post("list", "http://a").json("{}"));
        }

        fn event(&mut self, event: &Event, ted: &mut Ted) {
            assert_eq!(event, &Event::new("p", "more", "7"));
            ted.request(Request::get("more", format!("http://a/{}", event.value)));
        }

        fn response(&mut self, _: &str, response: Result<Response, RequestError>, _: &mut Ted) {
            self.0 = Some(response);
        }

        fn panel(&mut self, _panel: &str, ted: &mut Ted) -> Panel {
            let title = format!("{} {:?}", ted.folder().name, self.0);
            Panel::empty(Empty::new(Icon::Server, title))
        }
    }

    #[test]
    fn requests_responses_and_events() {
        let mut guest = Guest::<Remote>::default();
        let folder = |refresh: bool| {
            format!(
                r#"{{"type":"folder","panels":["p"],"name":"shop","language":"en","programs":[],"files":[],"refresh":{refresh}}}"#
            )
        };
        let shown = answer(&mut guest, &folder(true));
        let request = concat!(
            r#""requests":[{"id":"list","method":"POST","url":"http://a","#,
            r#""headers":[["content-type","application/json"]],"body":"{}"}]}"#
        );
        assert!(shown.contains("shop None"), "{shown}");
        assert!(shown.ends_with(request), "{shown}");
        let shown = answer(
            &mut guest,
            "{\"type\":\"response\",\"panels\":[\"p\"],\"id\":\"list\",\"status\":200,\"headers\":[[\"a\",\"b\"]]}\nñ\n2",
        );
        assert!(
            shown.contains("shop Some(Ok(") && shown.contains('ñ'),
            "{shown}"
        );
        // Only the user makes what came old.
        assert_eq!(answer(&mut guest, &folder(false)), shown);

        // With its panel hidden it still answers.
        let event = r#"{"type":"event","panels":[],"panel":"p","id":"more","value":"7"}"#;
        assert_eq!(
            answer(&mut guest, event),
            r#"{"panels":{},"requests":[{"id":"more","method":"GET","url":"http://a/7","headers":[],"body":""}]}"#
        );
        for (error, name) in [("tls", "Tls"), ("something_new", "Failed")] {
            let message =
                format!(r#"{{"type":"response","panels":["p"],"id":"more","error":"{error}"}}"#);
            let shown = answer(&mut guest, &message);
            assert!(shown.contains(&format!("Err({name})")), "{shown}");
        }
    }

    #[test]
    fn a_message_of_another_ted() {
        let mut guest = Guest::<Whole>::default();
        assert_eq!(answer(&mut guest, "{\"type\":\"dance\"}\n"), "{}");
        assert_eq!(answer(&mut guest, ""), "{}");
    }
}
