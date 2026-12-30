//! npm for ted: a panel with the scripts of each `package.json` of the folder. A click runs one, and
//! so does the button of its line in the gutter.

use std::collections::HashMap;

use serde_json::Value;
use ted_plugin_api::{Empty, File, Icon, Item, Panel, Plugin, Run, Ted};

const NPM: &str = "npm";
const MANIFEST: &str = "package.json";

#[derive(Default)]
pub struct Npm;

ted_plugin_api::export!(Npm);

impl Plugin for Npm {
    fn panel(&mut self, _panel: &str, ted: &mut Ted) -> Panel {
        let folder = ted.folder();
        let texts = Texts::of(&folder.language);
        let empty = |icon, (title, text): (&str, &str), retry| {
            let empty = Empty::new(icon, title).text(text);
            Panel::empty(if retry { empty.retry() } else { empty })
        };
        if folder.files.is_empty() {
            return empty(Icon::Package, texts.no_package, false);
        }
        if !folder.has_program(NPM) {
            return empty(Icon::Warning, texts.no_npm, true);
        }
        let mut panel = Panel::default();
        for file in &folder.files {
            add_package(&mut panel, file, &folder.name, texts.broken);
        }
        if panel.rows.is_empty() {
            return empty(Icon::Package, texts.no_scripts, false);
        }
        panel
    }
}

/// Adds a `package.json` with its scripts, in its order. One without scripts is left out.
fn add_package(panel: &mut Panel, file: &File, folder: &str, broken: &str) {
    let dir = file.dir();
    let detail = if dir.is_empty() { MANIFEST } else { dir };
    // The folder names a package with no name, or that cannot be read.
    let named = |name: Option<&str>| {
        let last = dir.rsplit('/').next().filter(|last| !last.is_empty());
        name.filter(|name| !name.is_empty())
            .or(last)
            .unwrap_or(folder)
            .to_string()
    };
    let text = file.text.trim_start_matches('\u{feff}');
    let package: Value = match serde_json::from_str(text) {
        Ok(package) => package,
        Err(error) => {
            panel.heading(Icon::Warning, named(None), detail);
            panel.item(Item::new(broken).detail(error.to_string()));
            return;
        }
    };
    let scripts = package["scripts"].as_object();
    let mut scripts = scripts
        .into_iter()
        .flatten()
        .filter_map(|(name, command)| Some((name, command.as_str()?)))
        // npm would take it for an option.
        .filter(|(name, _)| !name.starts_with('-'))
        .peekable();
    if scripts.peek().is_none() {
        return;
    }
    panel.heading(Icon::Package, named(package["name"].as_str()), detail);
    let lines = script_lines(text);
    for (name, command) in scripts {
        let run = Run::new(NPM, ["run", name]).dir(dir);
        let item = Item::new(name).detail(command).action(run.into());
        panel.item(match lines.get(name) {
            Some(line) => item.place(&file.path, *line),
            None => item,
        });
    }
}

/// The line of each script in the text of a `package.json` that is valid, from 1. Of one written
/// twice, the last, which is the one that counts.
fn script_lines(text: &str) -> HashMap<String, usize> {
    let mut lines = HashMap::new();
    let (mut line, mut depth, mut in_scripts) = (1, 0, false);
    // The last text, with its line. Before a colon it is a key.
    let mut last = None;
    let mut rest = text.char_indices();
    while let Some((start, c)) = rest.next() {
        match c {
            '\n' => line += 1,
            '"' => {
                while let Some((at, c)) = rest.next() {
                    match c {
                        '\\' => drop(rest.next()),
                        '"' => {
                            last = serde_json::from_str::<String>(&text[start..=at]).ok();
                            break;
                        }
                        _ => {}
                    }
                }
            }
            ':' => match (depth, last.take()) {
                (1, Some(key)) => {
                    in_scripts = key == "scripts";
                    if in_scripts {
                        lines.clear();
                    }
                }
                (2, Some(key)) if in_scripts => {
                    lines.insert(key, line);
                }
                _ => {}
            },
            '{' | '[' => depth += 1,
            '}' | ']' => depth -= 1,
            _ => {}
        }
    }
    lines
}

/// The texts of the panel, each with its title and what is under it.
struct Texts {
    no_package: (&'static str, &'static str),
    no_npm: (&'static str, &'static str),
    no_scripts: (&'static str, &'static str),
    broken: &'static str,
}

impl Texts {
    fn of(language: &str) -> &'static Texts {
        match language {
            "es" => &SPANISH,
            _ => &ENGLISH,
        }
    }
}

const ENGLISH: Texts = Texts {
    no_package: ("No package.json", "This folder has no npm project."),
    no_npm: (
        "npm was not found",
        "Install Node.js or add npm to the PATH, and try again.",
    ),
    no_scripts: ("No scripts", "No package.json of this folder has any."),
    broken: "Cannot be read",
};

const SPANISH: Texts = Texts {
    no_package: (
        "No hay package.json",
        "Esta carpeta no tiene ningún proyecto de npm.",
    ),
    no_npm: (
        "No se encuentra npm",
        "Instala Node.js o añade npm al PATH, y vuelve a intentarlo.",
    ),
    no_scripts: (
        "No hay scripts",
        "Ningún package.json de esta carpeta tiene.",
    ),
    broken: "No se puede leer",
};

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use ted_plugin_api::{Action, Folder, Row};

    use super::*;

    fn show(files: &[(&str, &str)], programs: &[&str]) -> Panel {
        let mut folder = Folder::new("work");
        folder.programs = programs.iter().map(|program| program.to_string()).collect();
        folder.files = (files.iter())
            .map(|(path, text)| File::new(*path, *text))
            .collect();
        Npm.panel("scripts", &mut Ted::new(folder))
    }

    /// Each row in a line: the headings with `#`, and what the others run.
    fn lines(panel: &Panel) -> Vec<String> {
        let line = |row: &Row| match row {
            Row::Heading { text, detail, .. } => format!("# {text} ({detail})"),
            Row::Item(item) => {
                let run = match &item.action {
                    Some(Action::Run(run)) => {
                        let (program, args) = (&run.program, run.args.join(" "));
                        format!(" -> {program} {args} in {:?}", run.dir)
                    }
                    _ => String::new(),
                };
                format!("{}: {}{run}", item.text, item.detail)
            }
            _ => String::new(),
        };
        panel.rows.iter().map(line).collect()
    }

    #[test]
    fn the_scripts_in_their_order() {
        let root = r#"{"name":"shop","scripts":{"dev":"vite","build":"vite build","a":"x"}}"#;
        let mail = "\u{feff}{\"scripts\":{\"test\":\"vitest\"}}";
        let panel = show(
            &[
                ("package.json", root),
                ("packages/empty/package.json", r#"{"name":"empty"}"#),
                ("packages/mail/package.json", mail),
            ],
            &["npm"],
        );
        assert_eq!(
            lines(&panel),
            [
                "# shop (package.json)",
                "dev: vite -> npm run dev in \"\"",
                "build: vite build -> npm run build in \"\"",
                "a: x -> npm run a in \"\"",
                "# mail (packages/mail)",
                "test: vitest -> npm run test in \"packages/mail\"",
            ]
        );
    }

    #[test]
    fn the_line_of_each_script() {
        let text = r#"{
  "config": { "scripts": { "no": "x" } },
  "scripts": {
    "de\"v": "echo \\", "two": "a: b",

    "again": "1",
    "again": "{ \"no\": 1 }"
  },
  "files": ["scripts"], "other": { "no": "" }
}"#;
        let mut lines: Vec<_> = script_lines(text).into_iter().collect();
        lines.sort();
        let line = |name: &str, line| (name.to_string(), line);
        assert_eq!(lines, [line("again", 7), line("de\"v", 4), line("two", 4)]);
        let panel = show(&[("a/package.json", text)], &["npm"]);
        let places: Vec<_> = (panel.rows.iter())
            .filter_map(|row| match row {
                Row::Item(item) => item.place.as_ref(),
                _ => None,
            })
            .map(|place| (place.path.as_str(), place.line))
            .collect();
        let path = "a/package.json";
        assert_eq!(places, [(path, 4), (path, 4), (path, 7)]);
    }

    #[test]
    fn one_that_cannot_be_read() {
        let panel = show(&[("package.json", "{\"scripts\": {")], &["npm"]);
        let lines = lines(&panel);
        assert_eq!(lines[0], "# work (package.json)");
        assert!(lines[1].starts_with("Cannot be read: EOF"), "{lines:?}");
    }

    #[test]
    fn strange_scripts() {
        let text = r#"{"name":"","scripts":{"--prefix":"x","n":1,"ok":"y"}}"#;
        assert_eq!(
            lines(&show(&[("package.json", text)], &["npm"])),
            ["# work (package.json)", "ok: y -> npm run ok in \"\""]
        );
        for text in ["[]", "3", r#"{"scripts":["a"]}"#] {
            let panel = show(&[("package.json", text)], &["npm"]);
            assert_eq!(
                panel.empty.map(|empty| empty.title),
                Some("No scripts".into())
            );
        }
    }

    #[test]
    fn nothing_to_show() {
        let title = |panel: Panel| panel.empty.map(|empty| (empty.title, empty.retry));
        assert_eq!(
            title(show(&[], &[])),
            Some(("No package.json".into(), false))
        );
        assert_eq!(
            title(show(&[("package.json", "{}")], &[])),
            Some(("npm was not found".into(), true))
        );
    }
}
