//! The languages of the plugins (#225), given to telaio-syntax. A plugin that analyzes gets the
//! whole text after each edit, in the background, and answers with colors and links. The format
//! is in `docs/plugins.md`.

use std::ops::Range;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use telaio_syntax::{Analysis, Analyzer, ConfigTarget, Highlight, Language, LanguageDefinition};

use crate::host::LazyPlugin;
use crate::{Host, Installed};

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
            let analyzer = language.analyze.then(|| {
                Arc::new(PluginAnalyzer {
                    plugin: plugin.clone(),
                    language: language.id.to_string(),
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
}

/// The first line of the message. The text follows it.
#[derive(Serialize)]
struct Request<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    language: &'a str,
}

/// The first line of the answer. The colors follow it.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Response {
    /// Start, end, `file`, `type` or `name`, and what it says.
    links: Vec<(usize, usize, String, String)>,
}

impl Analyzer for PluginAnalyzer {
    fn analyze(&self, text: &str) -> Analysis {
        let request = Request {
            kind: "analyze",
            language: &self.language,
        };
        let Ok(mut message) = serde_json::to_vec(&request) else {
            return Analysis::default();
        };
        message.reserve(text.len() + 1);
        message.push(b'\n');
        message.extend_from_slice(text.as_bytes());
        // Why a plugin stopped is logged once, where it runs.
        let Ok(answer) = self.plugin.call_blocking(message) else {
            return Analysis::default();
        };
        read_answer(&answer).unwrap_or_else(|problem| {
            log::warn!("plugin {}: {problem}", self.plugin.id);
            Analysis::default()
        })
    }
}

/// Reads the answer of an analysis: one line of JSON with the links, and the colors as groups of
/// three little endian 32 bit numbers, the start, the end and the class.
fn read_answer(answer: &[u8]) -> Result<Analysis, String> {
    let line = answer.iter().position(|&byte| byte == b'\n');
    let (head, colors) = match line {
        Some(at) => (&answer[..at], &answer[at + 1..]),
        None => (answer, &[][..]),
    };
    let response: Response = serde_json::from_slice(head)
        .map_err(|error| format!("the answer is not valid: {error}"))?;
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
    Ok(Analysis { colors, links })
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
    fn colors_and_links() {
        let bytes = answer(
            r#"{"links":[[4,9,"type","Order"],[12,20,"file","/a.jspf"]]}"#,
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
            }
        );
        assert_eq!(read_answer(b"{}").unwrap(), Analysis::default());
    }

    #[test]
    fn nonsense() {
        for bytes in [
            b"".to_vec(),
            b"hello".to_vec(),
            answer("{}", &[1, 2]),
            answer("{}", &[1, 2, 99]),
            answer(r#"{"links":[[1,2,"place","x"]]}"#, &[]),
        ] {
            assert!(read_answer(&bytes).is_err(), "{bytes:?}");
        }
    }
}
