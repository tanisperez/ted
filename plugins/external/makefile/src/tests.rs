use pretty_assertions::assert_eq;
use ted_plugin_api::{Action, Folder, Row};

use super::*;

/// The line, the name and the detail of each target.
fn read(text: &str) -> Vec<(usize, String, String)> {
    (targets(text).into_iter())
        .map(|target| (target.line, target.name.clone(), target.detail().into()))
        .collect()
}

fn names(text: &str) -> Vec<String> {
    (targets(text).into_iter())
        .map(|target| target.name)
        .collect()
}

fn show(files: &[(&str, &str)], programs: &[&str]) -> Panel {
    let mut folder = Folder::new("work");
    folder.programs = programs.iter().map(|program| program.to_string()).collect();
    folder.files = (files.iter())
        .map(|(path, text)| File::new(*path, *text))
        .collect();
    Makefile.panel("targets", &mut Ted::new(folder))
}

/// Each row in a line: the headings with `#`, and what the others run and where they are.
fn lines(panel: &Panel) -> Vec<String> {
    let line = |row: &Row| match row {
        Row::Heading { text, detail, .. } => format!("# {text} ({detail})"),
        Row::Item(item) => match (&item.action, &item.place) {
            (Some(Action::Run(run)), Some(place)) => format!(
                "{} {} in {:?}, {}:{}",
                run.program,
                run.args.join(" "),
                run.dir,
                place.path,
                place.line
            ),
            _ => String::new(),
        },
        _ => String::new(),
    };
    panel.rows.iter().map(line).collect()
}

#[test]
fn the_targets_with_their_lines() {
    let text = "\
.PHONY: build test

CC := gcc
build: main.o ## Build it all
\t$(CC) -o app main.o

test: build
\t# The slow ones too
\t@-./run-tests --all: yes

all: build test
clean: ; rm -f app
main.o app.o: main.c \\
    main.h
\t$(CC) \\
  -c: main.c
";
    let row = |line, name: &str, detail: &str| (line, name.to_string(), detail.to_string());
    assert_eq!(
        read(text),
        [
            row(4, "build", "Build it all"),
            row(7, "test", "./run-tests --all: yes"),
            row(11, "all", "build test"),
            row(12, "clean", "rm -f app"),
            row(13, "main.o", "$(CC) -c: main.c"),
            row(13, "app.o", "$(CC) -c: main.c"),
        ]
    );
    // The same with the line endings of Windows.
    assert_eq!(read(&text.replace('\n', "\r\n")), read(text));
}

#[test]
fn what_is_not_a_target() {
    for text in [
        "A = b: c",
        "A := b",
        "A ::= b",
        "A :::= b",
        "A ?= b:c",
        "A != date +%H:%M",
        "$(info a: b)",
        "%.o: %.c",
        ".SUFFIXES: .c",
        ".c.o:",
        "$(BUILD)/app: main.c",
        "*.x: y",
        "-n: x",
        "debug: CFLAGS = -g",
        "debug: private CFLAGS += -g",
        "include a:b",
        "export A = b:c",
        "ifeq (a:b,c)",
        "# a: b",
        "\ta: b",
        "define T\na: b\nendef",
        "override define T\na: b\nendef",
        "",
    ] {
        assert_eq!(names(text), [""; 0], "{text}");
    }
}

#[test]
fn strange_targets() {
    for (text, wanted) in [
        ("a:", &["a"][..]),
        ("a::b", &["a"]),
        ("a b &: c", &["a", "b"]),
        ("  a : b", &["a"]),
        ("a: $(SRC:.c=.o)", &["a"]),
        ("a: ; X=1 run", &["a"]),
        ("a: b # c = d", &["a"]),
        ("$(X) a %.o: b", &["a"]),
        ("export: x", &["export"]),
        (".venv:", &[".venv"]),
        (".env.local: .env", &[".env.local"]),
        ("build/app: x", &["build/app"]),
        ("a.o b.o: %.o: %.c", &["a.o", "b.o"]),
        (".RECIPEPREFIX = >\na:\n> b: c\nd:", &["a", "d"]),
        ("define A\ndefine B\nendef\nx:\nendef\ny:", &["y"]),
        ("a: b \\", &["a"]),
        ("ñandú: x", &["ñandú"]),
    ] {
        assert_eq!(names(text), wanted, "{text}");
    }
}

#[test]
fn a_target_with_several_rules() {
    let text = "a: b ## Help\n\na:\n\trun\na: c\nb::\n\tone\nb::\n\ttwo\n";
    let targets = targets(text);
    let found: Vec<_> = (targets.iter())
        .map(|target| (target.line, target.name.as_str(), target.command.as_str()))
        .collect();
    assert_eq!(found, [(3, "a", "run"), (6, "b", "one")]);
    assert_eq!(targets[0].help, "Help");
}

#[test]
fn a_recipe_with_a_condition() {
    let text = "a:\nifeq ($(OS),x)\n\tone\nelse\n\ttwo\nendif\nb:\n";
    let row = |line, name: &str, detail: &str| (line, name.to_string(), detail.to_string());
    assert_eq!(read(text), [row(1, "a", "one"), row(7, "b", "")]);
}

#[test]
fn the_rows() {
    let panel = show(
        &[
            ("Makefile", "\u{feff}run:\n"),
            ("docs/api/Makefile", "\nhtml:\n"),
            ("lib/Makefile", "a:\n"),
            ("lib/GNUmakefile", "b:\n"),
            ("empty/Makefile", "A = 1\n"),
        ],
        &["make"],
    );
    assert_eq!(
        lines(&panel),
        [
            "# work (Makefile)",
            "make run in \"\", Makefile:1",
            "# api (docs/api)",
            "make html in \"docs/api\", docs/api/Makefile:2",
            "# lib (lib/Makefile)",
            "make -f Makefile a in \"lib\", lib/Makefile:1",
            "# lib (lib)",
            "make b in \"lib\", lib/GNUmakefile:1",
        ]
    );
}

#[test]
fn nothing_to_show() {
    let title = |panel: Panel| panel.empty.map(|empty| (empty.title, empty.retry));
    let file = [("Makefile", "A = 1")];
    assert_eq!(title(show(&[], &[])), Some(("No Makefile".into(), false)));
    assert_eq!(
        title(show(&file, &[])),
        Some(("make was not found".into(), true))
    );
    assert_eq!(
        title(show(&file, &["make"])),
        Some(("No targets".into(), false))
    );
}
