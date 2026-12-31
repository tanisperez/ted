//! Makefile for ted: a play button beside each target, and a panel with the ones of every Makefile
//! of the folder.

mod parse;
#[cfg(test)]
mod tests;

use parse::targets;
use ted_plugin_api::{Empty, File, Icon, Item, Panel, Plugin, Run, Ted};

const MAKE: &str = "make";
/// The names make looks for, in its order: it only reads the first one there is.
const NAMES: [&str; 3] = ["GNUmakefile", "makefile", "Makefile"];

#[derive(Default)]
pub struct Makefile;

ted_plugin_api::export!(Makefile);

impl Plugin for Makefile {
    fn panel(&mut self, _panel: &str, ted: &mut Ted) -> Panel {
        let folder = ted.folder();
        let texts = Texts::of(&folder.language);
        let empty = |icon, (title, text): (&str, &str)| Empty::new(icon, title).text(text);
        if folder.files.is_empty() {
            return Panel::empty(empty(Icon::Cog, texts.no_makefile));
        }
        if !folder.has_program(MAKE) {
            return Panel::empty(empty(Icon::Warning, texts.no_make).retry());
        }
        let mut panel = Panel::default();
        for file in &folder.files {
            add_file(&mut panel, file, &folder.files, &folder.name);
        }
        if panel.rows.is_empty() {
            return Panel::empty(empty(Icon::Cog, texts.no_targets));
        }
        panel
    }
}

/// Adds the targets of a file. One without any is left out.
fn add_file(panel: &mut Panel, file: &File, files: &[File], folder: &str) {
    let targets = targets(file.text.trim_start_matches('\u{feff}'));
    if targets.is_empty() {
        return;
    }
    let dir = file.dir();
    let name = name(file);
    // make reads another one of its folder, so it has to be told.
    let hidden = (NAMES.iter().take_while(|other| **other != name))
        .any(|other| (files.iter()).any(|file| file.dir() == dir && self::name(file) == *other));
    let title = (dir.rsplit('/').next())
        .filter(|last| !last.is_empty())
        .unwrap_or(folder);
    let detail = match hidden || dir.is_empty() {
        true => &file.path,
        false => dir,
    };
    panel.heading(Icon::Cog, title, detail);
    for target in targets {
        let mut args = Vec::new();
        if hidden {
            args.extend(["-f", name]);
        }
        args.push(&target.name);
        let run = Run::new(MAKE, args).dir(dir);
        panel.item(
            Item::new(&target.name)
                .detail(target.detail())
                .action(run.into())
                .place(&file.path, target.line),
        );
    }
}

fn name(file: &File) -> &str {
    file.path.rsplit('/').next().unwrap_or(&file.path)
}

/// The texts of the panel, each with its title and what is under it.
struct Texts {
    no_makefile: (&'static str, &'static str),
    no_make: (&'static str, &'static str),
    no_targets: (&'static str, &'static str),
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
    no_makefile: ("No Makefile", "This folder has none."),
    no_make: (
        "make was not found",
        "Install it or add it to the PATH, and try again.",
    ),
    no_targets: ("No targets", "No Makefile of this folder has any."),
};

const SPANISH: Texts = Texts {
    no_makefile: ("No hay Makefile", "Esta carpeta no tiene ninguno."),
    no_make: (
        "No se encuentra make",
        "Instálalo o añádelo al PATH, y vuelve a intentarlo.",
    ),
    no_targets: ("No hay objetivos", "Ningún Makefile de esta carpeta tiene."),
};
