//! The languages of the plugins (#225), given to telaio-syntax. A plugin that analyzes gets the
//! whole text after each edit, in the background, and answers with colors, links and problems. It
//! is also asked how to go on writing and what is under the pointer (#248). The format is in
//! `docs/plugins.md`.

use std::ops::Range;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use telaio_syntax::{
    Analysis, Analyzer, Completion, Completions, ConfigTarget, Highlight, HoverText, Language,
    LanguageDefinition, Problem, Services, Severity,
};

use crate::host::LazyPlugin;
use crate::manifest::is_invisible;
use crate::panels::clean;
use crate::{Host, Installed};

/// The most problems of a text, and the most rows to go on writing.
const MAX_PROBLEMS: usize = 10_000;
const MAX_COMPLETIONS: usize = 5_000;
/// The longest text of what a row writes and of what is under the pointer, in characters.
const MAX_LONG_TEXT: usize = 4_000;

/// Adds the languages of `installed`, from where the editor and the settings see them. The plugin
/// does not start until a file of one of them is opened. They are gone with [`Language::remove`].
pub fn add_languages(host: &Host, installed: &Installed) -> Vec<Language> {
    let Ok(manifest) = &installed.manifest else {
        return Vec::new();
    };
    let plugin = host.plugin(installed);
    manifest
        .languages
        .iter()
        .map(|language| {
            let services = Services {
                completes: language.complete,
                triggers: language.triggers.clone(),
                hovers: language.hover,
            };
            let asked = language.analyze || language.complete || language.hover;
            let analyzer = asked.then(|| {
                Arc::new(PluginAnalyzer {
                    plugin: plugin.clone(),
                    language: language.id.to_string(),
                    analyzes: language.analyze,
                    services,
                }) as Arc<dyn Analyzer>
            });
            Language::add(LanguageDefinition {
                id: format!("{}/{}", installed.id, language.id),
                name: language.name.clone(),
                extensions: language.extensions.clone(),
                file_names: language.file_names.clone(),
                comment: language.comment.clone(),
                grammar: language.grammar,
                analyzer,
            })
        })
        .collect()
}

struct PluginAnalyzer {
    plugin: Arc<LazyPlugin>,
    language: String,
    analyzes: bool,
    services: Services,
}

/// The first line of the message. The text follows it.
#[derive(Serialize)]
struct Request<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    language: &'a str,
    locale: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<usize>,
}

/// The first line of the answer. The colors follow it.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Response {
    /// Start, end, `file`, `type` or `name`, and what it says.
    links: Vec<(usize, usize, String, String)>,
    /// Start, end, how bad it is and what it says.
    problems: Vec<(usize, usize, ProblemKind, String)>,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ProblemKind {
    Error,
    Warning,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct CompletionAnswer {
    start: Option<usize>,
    items: Vec<CompletionLine>,
}

#[derive(Deserialize)]
struct CompletionLine {
    label: String,
    #[serde(default)]
    detail: String,
    #[serde(default)]
    documentation: String,
    /// What it shows, without one.
    insert: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct HoverAnswer {
    hover: Option<HoverLine>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct HoverLine {
    title: String,
    text: String,
}

impl PluginAnalyzer {
    /// Sends the text to the plugin. `None` if it has stopped: why is logged once, where it runs.
    fn ask(&self, kind: &'static str, text: &str, offset: Option<usize>) -> Option<Vec<u8>> {
        let request = Request {
            kind,
            language: &self.language,
            locale: self.plugin.locale(),
            offset,
        };
        let mut message = serde_json::to_vec(&request).ok()?;
        message.reserve(text.len() + 1);
        message.push(b'\n');
        message.extend_from_slice(text.as_bytes());
        self.plugin.call_blocking(message).ok()
    }

    /// What an answer says, or nothing if it is not valid.
    fn checked<T: Default>(&self, answer: Result<T, String>) -> T {
        answer.unwrap_or_else(|problem| {
            log::warn!("plugin {}: {problem}", self.plugin.id);
            T::default()
        })
    }
}

impl Analyzer for PluginAnalyzer {
    fn analyze(&self, text: &str) -> Analysis {
        if !self.analyzes {
            return Analysis::default();
        }
        let Some(answer) = self.ask("analyze", text, None) else {
            return Analysis::default();
        };
        self.checked(read_answer(&answer))
    }

    fn services(&self) -> Services {
        self.services.clone()
    }

    fn complete(&self, text: &str, offset: usize) -> Completions {
        let Some(answer) = self.ask("complete", text, Some(offset)) else {
            return Completions::default();
        };
        self.checked(read_completions(&answer))
    }

    fn hover(&self, text: &str, offset: usize) -> Option<HoverText> {
        let answer = self.ask("hover", text, Some(offset))?;
        self.checked(read_hover(&answer))
    }
}

fn read_json<T: DeserializeOwned>(answer: &[u8]) -> Result<T, String> {
    serde_json::from_slice(answer).map_err(|error| format!("the answer is not valid: {error}"))
}

fn read_completions(answer: &[u8]) -> Result<Completions, String> {
    let mut answer: CompletionAnswer = read_json(answer)?;
    answer.items.truncate(MAX_COMPLETIONS);
    let items = answer.items.into_iter().map(|mut line| {
        let insert = line.insert.unwrap_or_else(|| line.label.clone());
        clean(&mut line.label);
        clean(&mut line.detail);
        Completion {
            label: line.label,
            detail: line.detail,
            documentation: clean_lines(line.documentation),
            insert,
        }
    });
    let fits =
        |item: &Completion| !item.label.is_empty() && item.insert.chars().count() <= MAX_LONG_TEXT;
    Ok(Completions {
        start: answer.start,
        items: items.filter(fits).collect(),
    })
}

fn read_hover(answer: &[u8]) -> Result<Option<HoverText>, String> {
    let answer: HoverAnswer = read_json(answer)?;
    Ok(answer.hover.map(|hover| HoverText {
        title: clean_lines(hover.title),
        text: clean_lines(hover.text),
    }))
}

/// `text` as it can be shown, with its lines.
fn clean_lines(text: String) -> String {
    let mut out: String = text.trim_end().chars().take(MAX_LONG_TEXT).collect();
    if out.contains(is_hidden) {
        out = out.replace(is_hidden, " ");
    }
    out
}

fn is_hidden(c: char) -> bool {
    c != '\n' && is_invisible(c)
}

/// Reads the answer of an analysis: one line of JSON with the links and the problems, and the
/// colors as groups of three little endian 32 bit numbers, the start, the end and the class.
fn read_answer(answer: &[u8]) -> Result<Analysis, String> {
    let line = answer.iter().position(|&byte| byte == b'\n');
    let (head, colors) = match line {
        Some(at) => (&answer[..at], &answer[at + 1..]),
        None => (answer, &[][..]),
    };
    let mut response: Response = read_json(head)?;
    let (groups, rest) = colors.as_chunks::<12>();
    if !rest.is_empty() {
        return Err("the colors are not in groups of three numbers".into());
    }
    let colors = groups
        .iter()
        .map(|group| {
            let number = |at: usize| {
                u32::from_le_bytes([group[at], group[at + 1], group[at + 2], group[at + 3]])
            };
            let range = number(0) as usize..number(4) as usize;
            Ok((range, class(number(8))?))
        })
        .collect::<Result<_, String>>()?;
    let links = response
        .links
        .into_iter()
        .map(|(start, end, kind, text)| {
            let target = match kind.as_str() {
                "file" => ConfigTarget::File(text),
                "type" => ConfigTarget::Type(text),
                "name" => ConfigTarget::Name(text),
                _ => return Err(format!("there are no links to a {kind:?}")),
            };
            Ok((start..end, target))
        })
        .collect::<Result<Vec<(Range<usize>, ConfigTarget)>, String>>()?;
    response.problems.truncate(MAX_PROBLEMS);
    let problem = |(start, end, kind, mut message): (usize, usize, ProblemKind, String)| {
        clean(&mut message);
        let severity = match kind {
            ProblemKind::Error => Severity::Error,
            ProblemKind::Warning => Severity::Warning,
        };
        (start..end, Problem { severity, message })
    };
    Ok(Analysis {
        colors,
        links,
        problems: response.problems.into_iter().map(problem).collect(),
    })
}

/// The classes by their number. They are part of the API: new ones go at the end.
fn class(number: u32) -> Result<Option<Highlight>, String> {
    Ok(Some(match number {
        0 => return Ok(None),
        1 => Highlight::Comment,
        2 => Highlight::Keyword,
        3 => Highlight::Control,
        4 => Highlight::Function,
        5 => Highlight::Property,
        6 => Highlight::Attribute,
        7 => Highlight::String,
        8 => Highlight::Number,
        9 => Highlight::Type,
        10 => Highlight::Boolean,
        11 => Highlight::Constant,
        12 => Highlight::Tag,
        13 => Highlight::Variable,
        14 => Highlight::BuiltinVariable,
        _ => return Err(format!("there is no color {number}")),
    }))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn answer(head: &str, numbers: &[u32]) -> Vec<u8> {
        let mut bytes = head.as_bytes().to_vec();
        bytes.push(b'\n');
        bytes.extend(numbers.iter().flat_map(|number| number.to_le_bytes()));
        bytes
    }

    #[test]
    fn colors_links_and_problems() {
        let bytes = answer(
            r#"{"links":[[4,9,"type","Order"],[12,20,"file","/a.jspf"]],"problems":[[2,4,"warning","a\nb"]]}"#,
            &[0, 2, 2, 2, 4, 0, 4, 9, 9],
        );
        assert_eq!(
            read_answer(&bytes).unwrap(),
            Analysis {
                colors: vec![
                    (0..2, Some(Highlight::Keyword)),
                    (2..4, None),
                    (4..9, Some(Highlight::Type)),
                ],
                links: vec![
                    (4..9, ConfigTarget::Type("Order".into())),
                    (12..20, ConfigTarget::File("/a.jspf".into())),
                ],
                problems: vec![(
                    2..4,
                    Problem {
                        severity: Severity::Warning,
                        message: "a b".into(),
                    }
                )],
            }
        );
        assert_eq!(read_answer(b"{}").unwrap(), Analysis::default());
    }

    #[test]
    fn completions_and_hover() {
        let long = "x".repeat(MAX_LONG_TEXT + 1);
        let bytes = format!(
            r#"{{"start":3,"items":[{{"label":"SUMA","detail":"a\nb"}},{{"label":""}},
            {{"label":"IF","insert":"IF\n","documentation":"one\n\u0007two\n"}},
            {{"label":"L","insert":"{long}"}}]}}"#
        );
        let item = |label: &str, detail: &str, documentation: &str, insert: &str| Completion {
            label: label.into(),
            detail: detail.into(),
            documentation: documentation.into(),
            insert: insert.into(),
        };
        assert_eq!(
            read_completions(bytes.as_bytes()).unwrap(),
            Completions {
                start: Some(3),
                items: vec![
                    item("SUMA", "a b", "", "SUMA"),
                    item("IF", "", "one\n two", "IF\n"),
                ],
            }
        );
        assert_eq!(read_completions(b"{}").unwrap(), Completions::default());
        assert!(read_completions(b"[1").is_err());
        let hover = read_hover(br#"{"hover":{"title":"SUMA FIXED"}}"#).unwrap();
        assert_eq!(hover.unwrap().title, "SUMA FIXED");
        assert_eq!(read_hover(br#"{"hover":null}"#).unwrap(), None);
    }

    #[test]
    fn nonsense() {
        for bytes in [
            b"".to_vec(),
            b"hello".to_vec(),
            answer("{}", &[1, 2]),
            answer("{}", &[1, 2, 99]),
            answer(r#"{"links":[[1,2,"place","x"]]}"#, &[]),
            answer(r#"{"problems":[[1,2,"bad","x"]]}"#, &[]),
        ] {
            assert!(read_answer(&bytes).is_err(), "{bytes:?}");
        }
    }
}
