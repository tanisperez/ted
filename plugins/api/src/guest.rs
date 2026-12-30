//! The messages of ted and their answers, for [`export!`](crate::export).

use std::collections::BTreeMap;
use std::sync::{Once, OnceLock};

use serde::{Deserialize, Serialize};

use crate::context::Asked;
use crate::{
    Document, Event, File, Folder, FolderProgram, Item, Notice, OpenFile, Panel, Plugin, Request,
    RequestError, Response, Run, Ted,
};

/// The message of the panic that stopped the plugin, with its place in the code.
static PANIC: OnceLock<String> = OnceLock::new();

/// Keeps the message of a panic for [`last_panic`].
pub fn keep_panics() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        std::panic::set_hook(Box::new(|panic| {
            let _ = PANIC.set(panic.to_string());
        }));
    });
}

pub fn last_panic() -> &'static str {
    PANIC.get().map_or("", String::as_str)
}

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
    /// Before anything else, if there is something in it.
    Start {
        #[serde(default)]
        settings: BTreeMap<String, String>,
        #[serde(default)]
        data: BTreeMap<String, String>,
    },
    Settings {
        values: BTreeMap<String, String>,
    },
    Analyze {
        language: String,
        #[serde(default)]
        locale: String,
    },
    Complete {
        language: String,
        #[serde(default)]
        locale: String,
        offset: usize,
    },
    Hover {
        language: String,
        #[serde(default)]
        locale: String,
        offset: usize,
    },
    Folder {
        name: String,
        language: String,
        programs: Vec<String>,
        /// The name and the folder of each one.
        #[serde(default)]
        folder_programs: Vec<(String, String)>,
        /// The path and the bytes of each one.
        files: Vec<(String, usize)>,
        #[serde(default)]
        data: BTreeMap<String, String>,
        refresh: bool,
    },
    Show,
    Event {
        panel: String,
        id: String,
        value: String,
        #[serde(default)]
        values: BTreeMap<String, String>,
    },
    Command {
        id: String,
        value: String,
        file: Option<FileLine>,
    },
    Tick {
        panel: String,
    },
    Rows {
        panel: String,
        start: usize,
        end: usize,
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

/// The open file. Its text follows the line.
#[derive(Deserialize)]
struct FileLine {
    path: String,
    language: String,
    cursor: usize,
    selections: Vec<(usize, usize)>,
}

/// The panels ted shows now, in any message.
#[derive(Deserialize)]
struct Shown {
    #[serde(default)]
    panels: Vec<String>,
}

fn document<'a>(language: &'a str, locale: &'a str, text: &'a str) -> Document<'a> {
    Document {
        language,
        locale,
        text,
    }
}

/// The answer of every message but the ones about the text of a language.
#[derive(Serialize)]
struct Answer<'a> {
    panels: BTreeMap<&'a str, Panel>,
    /// The ones asked for with `rows`.
    #[serde(skip_serializing_if = "Option::is_none")]
    rows: Option<Vec<Item>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    requests: Vec<Request>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    edits: Vec<Edit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    notice: Option<Notice>,
    /// A panel to show.
    #[serde(skip_serializing_if = "Option::is_none")]
    show: Option<String>,
    /// A program to run.
    #[serde(skip_serializing_if = "Option::is_none")]
    run: Option<Run>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    store: BTreeMap<String, Option<String>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    store_folder: BTreeMap<String, Option<String>>,
}

#[derive(Serialize)]
struct Edit {
    start: usize,
    end: usize,
    text: String,
}

impl<'a> Answer<'a> {
    fn new(panels: BTreeMap<&'a str, Panel>, rows: Option<Vec<Item>>, asked: Asked) -> Self {
        let edits = asked.edits.into_iter().map(|(range, text)| Edit {
            start: range.start,
            end: range.end,
            text,
        });
        Self {
            panels,
            rows,
            requests: asked.requests,
            edits: edits.collect(),
            notice: asked.notice,
            show: asked.show,
            run: asked.run,
            store: asked.store,
            store_folder: asked.store_folder,
        }
    }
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
            Header::Analyze { language, locale } => {
                let document = document(&language, &locale, body);
                (plugin.analyze(&document, ted)).write(&mut self.answer);
                return &self.answer;
            }
            Header::Complete {
                language,
                locale,
                offset,
            } => {
                let document = document(&language, &locale, body);
                let completions = plugin.complete(&document, offset, ted);
                let _ = serde_json::to_writer(&mut self.answer, &completions);
                return &self.answer;
            }
            Header::Hover {
                language,
                locale,
                offset,
            } => {
                let hover = plugin.hover(&document(&language, &locale, body), offset, ted);
                let answer = serde_json::json!({ "hover": hover });
                let _ = serde_json::to_writer(&mut self.answer, &answer);
                return &self.answer;
            }
            Header::Start { settings, data } => {
                ted.set_settings(settings);
                ted.set_data(data);
                self.answer.extend_from_slice(b"{}");
                return &self.answer;
            }
            Header::Settings { values } => {
                ted.set_settings(values);
                plugin.settings_changed(ted);
            }
            Header::Folder {
                name,
                language,
                programs,
                folder_programs,
                files,
                data,
                refresh,
            } => {
                let mut rest = body;
                let files = files.into_iter().map(|(path, len)| {
                    let (text, after) = rest.split_at_checked(len).unwrap_or((rest, ""));
                    rest = after;
                    File::new(path, text)
                });
                let folder = Folder {
                    files: files.collect(),
                    name,
                    language,
                    programs,
                    folder_programs: (folder_programs.into_iter())
                        .map(|(name, dir)| FolderProgram { name, dir })
                        .collect(),
                };
                ted.set_folder(folder, data);
                if refresh {
                    plugin.refresh(ted);
                }
            }
            Header::Show => {}
            Header::Event {
                panel,
                id,
                value,
                values,
            } => {
                let event = Event {
                    panel,
                    id,
                    value,
                    values,
                };
                plugin.event(&event, ted);
            }
            Header::Command { id, value, file } => {
                ted.set_file(file.map(|file| {
                    OpenFile {
                        path: file.path,
                        language: file.language,
                        text: body.to_string(),
                        cursor: file.cursor,
                        selections: (file.selections.into_iter())
                            .map(|(start, end)| start..end)
                            .collect(),
                    }
                }));
                plugin.command(&id, &value, ted);
            }
            Header::Tick { panel } => plugin.tick(&panel, ted),
            // The panels stay as they are, or asking for rows would never end.
            Header::Rows { panel, start, end } => {
                let rows = plugin.rows(&panel, start..end.max(start), ted);
                let answer = Answer::new(BTreeMap::new(), Some(rows), ted.take_asked());
                let _ = serde_json::to_writer(&mut self.answer, &answer);
                return &self.answer;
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
        let answer = Answer::new(panels, None, ted.take_asked());
        // Writing to memory does not fail.
        let _ = serde_json::to_writer(&mut self.answer, &answer);
        &self.answer
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{
        Action, Analysis, BarItem, Button, Check, Choice, Color, Column, Completion, Completions,
        Empty, Hover, Icon, Link, Order, Table, TableRow, Text, Tone,
    };

    /// Colors the whole text and links it to a file named as the language.
    #[derive(Default)]
    struct Whole;

    impl Plugin for Whole {
        fn analyze(&mut self, document: &Document, _: &Ted) -> Analysis {
            let mut analysis = Analysis::default();
            analysis.color(0..document.text.len(), Color::Type);
            analysis.link(1..2, Link::File(document.language.into()));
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

    /// Knows one word, `SUMA`, and nothing of the others.
    #[derive(Default)]
    struct Words;

    impl Plugin for Words {
        fn analyze(&mut self, document: &Document, _: &Ted) -> Analysis {
            let mut analysis = Analysis::default();
            analysis.error(0..1, document.locale);
            analysis.warning(1..2, "b");
            analysis
        }

        fn complete(&mut self, document: &Document, offset: usize, ted: &Ted) -> Completions {
            let mut completions = Completions::default();
            completions.push(Completion::new("SUMA").detail(ted.setting("detail")));
            completions.push(
                Completion::new("SUBSTR")
                    .insert("SUBSTR(")
                    .documentation("d"),
            );
            completions.start = Some(document.word_at(offset).start);
            completions
        }

        fn hover(&mut self, document: &Document, offset: usize, _: &Ted) -> Option<Hover> {
            let word = &document.text[document.word_at(offset)];
            (word == "SUMA").then(|| Hover::new("SUMA FIXED").text("Line 2"))
        }
    }

    #[test]
    fn problems_completion_and_hover() {
        let mut guest = Guest::<Words>::default();
        let mut ask = |head: &str| answer(&mut guest, &format!("{{{head}}}\n = SUMA;"));
        assert_eq!(ask(r#""type":"start","settings":{"detail":"total"}"#), "{}");
        assert_eq!(
            ask(r#""type":"analyze","language":"pli","locale":"es""#),
            "{\"links\":[],\"problems\":[[0,1,\"error\",\"es\"],[1,2,\"warning\",\"b\"]]}\n"
        );
        assert_eq!(
            ask(r#""type":"complete","language":"pli","locale":"es","offset":5"#),
            concat!(
                r#"{"start":3,"items":[{"label":"SUMA","detail":"total"},"#,
                r#"{"label":"SUBSTR","documentation":"d","insert":"SUBSTR("}]}"#
            )
        );
        let hover = r#""type":"hover","language":"pli","locale":"es","offset":"#;
        let expected = r#"{"hover":{"title":"SUMA FIXED","text":"Line 2"}}"#;
        assert_eq!(ask(&format!("{hover}4")), expected);
        assert_eq!(ask(&format!("{hover}0")), r#"{"hover":null}"#);
        assert_eq!(ask(&format!("{hover}99")), r#"{"hover":null}"#);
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

    /// Filters a long list with its controls.
    #[derive(Default)]
    struct Long {
        filter: String,
        mine: bool,
    }

    impl Plugin for Long {
        fn event(&mut self, event: &Event, _: &mut Ted) {
            self.filter = event.text("filter").to_string();
            self.mine = event.is_on("mine");
        }

        fn panel(&mut self, _: &str, _: &mut Ted) -> Panel {
            let mut panel = Panel::default();
            panel.control(Text::new("filter").value(&self.filter));
            panel.controls([
                Check::new("mine", "Mine", self.mine).into(),
                Button::new("new", "New").icon(Icon::Plus).primary().into(),
            ]);
            panel.long(5);
            panel
        }

        fn rows(&mut self, _: &str, range: std::ops::Range<usize>, _: &mut Ted) -> Vec<Item> {
            range.map(|index| Item::new(index.to_string())).collect()
        }
    }

    #[test]
    fn controls_and_long_lists() {
        let mut guest = Guest::<Long>::default();
        let event = r#"{"type":"event","panels":["p"],"panel":"p","id":"filter","value":"a","values":{"filter":"a","mine":"true"}}"#;
        assert_eq!(
            answer(&mut guest, event),
            concat!(
                r#"{"panels":{"p":{"controls":[[{"type":"text","id":"filter","label":"","placeholder":"","value":"a","lines":1,"error":""}],"#,
                r#"[{"type":"check","id":"mine","label":"Mine","value":true},"#,
                r#"{"type":"button","id":"new","text":"New","icon":"plus","primary":true,"disabled":false}]],"#,
                r#""rows":[],"total":5,"empty":null}}}"#
            )
        );
        let rows = r#"{"type":"rows","panels":["p"],"panel":"p","start":3,"end":5}"#;
        assert_eq!(
            answer(&mut guest, rows),
            r#"{"panels":{},"rows":[{"text":"3","detail":"","action":null},{"text":"4","detail":"","action":null}]}"#
        );
    }

    #[test]
    fn a_tree_and_a_table() {
        let item = Item::new("A-1")
            .id("1")
            .icon(Icon::Package)
            .badge(Tone::Success, "Sent")
            .button(Icon::Copy, "Copy", Action::copy("A-1"))
            .child(Item::new("3 x Cup"))
            .open()
            .on_open("lines");
        assert_eq!(
            serde_json::to_string(&item).unwrap_or_default(),
            concat!(
                r#"{"id":"1","icon":"package","text":"A-1","detail":"","badge":{"text":"Sent","tone":"success"},"action":null,"#,
                r#""buttons":[{"icon":"copy","text":"Copy","action":{"type":"copy","text":"A-1"}}],"#,
                r#""children":[{"text":"3 x Cup","detail":"","action":null}],"open":true,"on_open":"lines"}"#
            )
        );
        let total = Column::new("Total").right().width(80);
        let mut table = Table::new([
            Column::new("Id"),
            total.sort("sort", Some(Order::Descending)),
        ]);
        table.row(TableRow::new(["A-1", "3"]).action(Action::event("a", "")));
        assert_eq!(
            serde_json::to_string(&table).unwrap_or_default(),
            concat!(
                r#"{"columns":[{"title":"Id","right":false,"width":null,"sort":null,"sorted":null},"#,
                r#"{"title":"Total","right":true,"width":80,"sort":"sort","sorted":"descending"}],"#,
                r#""rows":[{"cells":[{"text":"A-1","tone":"neutral"},{"text":"3","tone":"neutral"}],"action":{"type":"event","id":"a","value":""}}]}"#
            )
        );
        let choice = Choice::new("state").option("all", "All").value("all");
        assert_eq!(
            serde_json::to_string(&crate::Control::from(choice)).unwrap_or_default(),
            r#"{"type":"choice","id":"state","label":"","options":[["all","All"]],"value":"all"}"#
        );
    }

    /// Quotes what is selected, and shows its panel for anything else.
    #[derive(Default)]
    struct Quote;

    impl Plugin for Quote {
        fn command(&mut self, id: &str, _: &str, ted: &mut Ted) {
            match (id, ted.file()) {
                ("quote", Some(file)) => {
                    for range in &file.selections {
                        ted.replace(range.end..range.end, "'");
                        ted.replace(range.start..range.start, "'");
                    }
                    ted.notice(Notice::success(format!(
                        "{} {}",
                        file.path,
                        file.selected()
                    )));
                }
                _ => ted.show_panel("p"),
            }
        }

        fn panel(&mut self, _: &str, _: &mut Ted) -> Panel {
            let mut panel = Panel::default();
            panel.every(30);
            panel
        }

        fn tick(&mut self, panel: &str, ted: &mut Ted) {
            ted.notice(Notice::error(panel));
        }
    }

    #[test]
    fn commands_edits_and_notices() {
        let mut guest = Guest::<Quote>::default();
        let command = concat!(
            r#"{"type":"command","panels":[],"id":"quote","value":"","file":"#,
            r#"{"path":"a","language":"Text","cursor":3,"selections":[[0,3],[4,6]]}}"#,
            "\nñu ab"
        );
        assert_eq!(
            answer(&mut guest, command),
            concat!(
                r#"{"panels":{},"edits":[{"start":0,"end":0,"text":"'"},{"start":3,"end":3,"text":"'"},"#,
                r#"{"start":4,"end":4,"text":"'"},{"start":6,"end":6,"text":"'"}],"#,
                r#""notice":{"text":"a ñu","kind":"success"}}"#
            )
        );
        let command = r#"{"type":"command","panels":[],"id":"find","value":"","file":null}"#;
        assert_eq!(answer(&mut guest, command), r#"{"panels":{},"show":"p"}"#);
        let tick = r#"{"type":"tick","panels":["p"],"panel":"p"}"#;
        assert_eq!(
            answer(&mut guest, tick),
            r#"{"panels":{"p":{"rows":[],"every":30,"empty":null}},"notice":{"text":"p","kind":"error"}}"#
        );
    }

    /// Counts how many times it has been told of something.
    #[derive(Default)]
    struct Count;

    impl Plugin for Count {
        fn settings_changed(&mut self, ted: &mut Ted) {
            let count: usize = ted
                .stored("count")
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            ted.store("count", (count + 1).to_string());
            ted.store_for_folder("page", ted.number("page").to_string());
            ted.forget("old");
            assert!(ted.is_on("tell") && ted.setting("other").is_empty());
            assert_eq!(ted.stored_for_folder("seen"), Some("yes"));
        }
    }

    #[test]
    fn settings_and_what_is_stored() {
        let mut guest = Guest::<Count>::default();
        let start = r#"{"type":"start","settings":{"page":"50"},"data":{"count":"4","old":"x"}}"#;
        assert_eq!(answer(&mut guest, start), "{}");
        let folder = r#"{"type":"folder","panels":[],"name":"","language":"en","programs":[],"files":[],"data":{"seen":"yes"},"refresh":false}"#;
        assert_eq!(answer(&mut guest, folder), r#"{"panels":{}}"#);
        let change = |page: u8| {
            format!(
                r#"{{"type":"settings","panels":[],"values":{{"page":"{page}","tell":"true"}}}}"#
            )
        };
        let expected = |count: u8, page: u8| {
            format!(
                r#"{{"panels":{{}},"store":{{"count":"{count}","old":null}},"store_folder":{{"page":"{page}"}}}}"#
            )
        };
        assert_eq!(answer(&mut guest, &change(60)), expected(5, 60));
        assert_eq!(answer(&mut guest, &change(70)), expected(6, 70));
    }

    /// Skips the tests, with a button and a row, and runs what is written.
    #[derive(Default)]
    struct Goals {
        skip: bool,
    }

    impl Plugin for Goals {
        fn event(&mut self, event: &Event, ted: &mut Ted) {
            match event.id.as_str() {
                "skip" => self.skip = !self.skip,
                _ => ted.run(Run::new("mvn", event.text("goal").split(' '))),
            }
        }

        fn panel(&mut self, _: &str, _: &mut Ted) -> Panel {
            let skip = Action::event("skip", "");
            let mut panel = Panel::default();
            panel.bar([
                BarItem::refresh("Again"),
                BarItem::run(""),
                BarItem::Separator,
                BarItem::button(Icon::FlaskConicalOff, "Skip", skip.clone()).pressed(self.skip),
                BarItem::Space,
                BarItem::fold("Close"),
            ]);
            panel.select();
            panel.item(Item::new("Skip").check(self.skip).action(skip));
            let test = Item::new("test");
            panel.item(if self.skip { test.crossed() } else { test });
            panel
        }
    }

    #[test]
    fn a_bar_checks_and_running() {
        let mut guest = Guest::<Goals>::default();
        let mut event = |id: &str| {
            let message = format!(
                r#"{{"type":"event","panels":["p"],"panel":"p","id":"{id}","value":"","values":{{"goal":"clean install"}}}}"#
            );
            answer(&mut guest, &message)
        };
        assert_eq!(
            event("skip"),
            concat!(
                r#"{"panels":{"p":{"bar":[{"type":"refresh","text":"Again"},{"type":"run","text":""},{"type":"separator"},"#,
                r#"{"type":"button","icon":"flask-conical-off","text":"Skip","action":{"type":"event","id":"skip","value":""},"pressed":true},"#,
                r#"{"type":"space"},{"type":"fold","text":"Close"}],"select":true,"#,
                r#""rows":[{"type":"item","text":"Skip","detail":"","check":true,"action":{"type":"event","id":"skip","value":""}},"#,
                r#"{"type":"item","text":"test","detail":"","crossed":true,"action":null}],"empty":null}}}"#
            )
        );
        let run = r#""run":{"program":"mvn","args":["clean","install"],"dir":""}}"#;
        assert!(event("go").ends_with(run));
    }

    /// Says from which folders it finds `mvnw`.
    #[derive(Default)]
    struct Finds;

    impl Plugin for Finds {
        fn panel(&mut self, _: &str, ted: &mut Ted) -> Panel {
            let folder = ted.folder();
            let dirs = ["", "web", "web/api", "webs", "core"];
            let found = dirs.map(|dir| folder.has_program_in("mvnw", dir).to_string());
            assert!(!folder.has_program_in("gradlew", "web"));
            Panel::empty(Empty::new(Icon::Info, found.join(" ")))
        }
    }

    #[test]
    fn the_programs_of_the_folder() {
        let mut guest = Guest::<Finds>::default();
        let mut found = |programs: &str| {
            let message = format!(
                r#"{{"type":"folder","panels":["p"],"name":"","language":"en","programs":[],{programs}"files":[],"refresh":false}}"#
            );
            answer(&mut guest, &message)
        };
        let web = found(r#""folder_programs":[["mvnw","web"]],"#);
        assert!(web.contains("false true true false false"), "{web}");
        let root = found(r#""folder_programs":[["mvnw",""]],"#);
        assert!(root.contains("true true true true true"), "{root}");
        // A ted that does not say them.
        assert!(found("").contains("false false false false false"));
    }

    #[test]
    fn a_message_of_another_ted() {
        let mut guest = Guest::<Whole>::default();
        assert_eq!(answer(&mut guest, "{\"type\":\"dance\"}\n"), "{}");
        assert_eq!(answer(&mut guest, ""), "{}");
    }
}
