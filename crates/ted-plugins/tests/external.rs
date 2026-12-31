//! The packages of `plugins/external`, as ted loads them. They need `make plugins` first, so they
//! are ignored: `cargo test -p ted-plugins --test external -- --ignored`.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

use pretty_assertions::assert_eq;
use ted_plugins::{
    Action, DevPlugin, Folder, Host, Icon, Item, Message, Package, Place, PluginId, Row, Run,
    Version, add_languages, build, create, installed, panels,
};
use telaio_syntax::{ConfigTarget, Highlight, Language, SyntaxTree};
use telaio_text::Buffer;

fn packages() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/external/target/packages");
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect()
}

/// This ted.
fn ted() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).unwrap()
}

#[test]
#[ignore = "needs make plugins"]
fn every_package_installs() {
    let root = tempfile::tempdir().unwrap();
    let host = Host::new(root.path());
    let packages = packages();
    assert!(!packages.is_empty());
    for path in &packages {
        Package::open(path, &ted())
            .unwrap()
            .install(root.path(), host.runtime())
            .unwrap();
    }
    for plugin in installed(root.path(), &ted()) {
        assert_eq!(plugin.manifest.map(|_| ()), Ok(()), "{}", plugin.id);
    }
}

/// Installs the package of `id` in `root` and gives it back as ted finds it.
fn install(id: &str, root: &Path, host: &Host) -> ted_plugins::Installed {
    let path = packages()
        .into_iter()
        .find(|path| (path.file_name().unwrap().to_str().unwrap()).starts_with(&format!("{id}-")))
        .unwrap();
    Package::open(&path, &ted())
        .unwrap()
        .install(root, host.runtime())
        .unwrap();
    installed(root, &ted()).remove(0)
}

#[test]
#[ignore = "needs make plugins"]
fn npm() {
    let root = tempfile::tempdir().unwrap();
    let host = Host::new(root.path());
    let panel = panels(&host, &install("npm", root.path(), &host)).remove(0);
    let folder = Folder {
        name: "shop".into(),
        language: "en".into(),
        programs: vec!["npm".into()],
        folder_programs: Vec::new(),
        files: vec![(
            "web/package.json".into(),
            r#"{"scripts":{"dev":"vite"}}"#.into(),
        )],
    };
    let show = |folder: Folder| {
        let message = Message::Folder {
            folder: folder.into(),
            data: Default::default(),
            refresh: true,
        };
        let mut answer = (panel.plugin.tell(&message, &["scripts".into()], None)).unwrap();
        answer.panels.remove("scripts").unwrap()
    };
    assert_eq!(
        show(folder).rows,
        [
            Row::Heading {
                icon: Some(Icon::Package),
                text: "web".into(),
                detail: "web".into(),
            },
            Row::Item(Item {
                key: "dev".into(),
                text: "dev".into(),
                detail: "vite".into(),
                action: Some(Action::Run(Run {
                    program: "npm".into(),
                    args: vec!["run".into(), "dev".into()],
                    dir: "web".into(),
                })),
                place: Some(Place {
                    path: "web/package.json".into(),
                    line: 1,
                }),
                ..Item::default()
            }),
        ]
    );
    panel.plugin.restart();
    let nothing = show(Folder::default());
    assert!(nothing.rows.is_empty() && nothing.empty.is_some());
}

#[test]
#[ignore = "needs make plugins"]
fn makefile() {
    let root = tempfile::tempdir().unwrap();
    let host = Host::new(root.path());
    let panel = panels(&host, &install("makefile", root.path(), &host)).remove(0);
    assert!(panel.manifest.gutter);
    let message = Message::Folder {
        folder: Folder {
            name: "shop".into(),
            language: "en".into(),
            programs: vec!["make".into()],
            folder_programs: Vec::new(),
            files: vec![("docs/Makefile".into(), "A = 1\nhtml: a.md\n".into())],
        }
        .into(),
        data: Default::default(),
        refresh: true,
    };
    let answer = (panel.plugin.tell(&message, &["targets".into()], None)).unwrap();
    assert_eq!(
        answer.panels["targets"].rows,
        [
            Row::Heading {
                icon: Some(Icon::Cog),
                text: "docs".into(),
                detail: "docs".into(),
            },
            Row::Item(Item {
                key: "html".into(),
                text: "html".into(),
                detail: "a.md".into(),
                action: Some(Action::Run(Run {
                    program: "make".into(),
                    args: vec!["html".into()],
                    dir: "docs".into(),
                })),
                place: Some(Place {
                    path: "docs/Makefile".into(),
                    line: 2,
                }),
                ..Item::default()
            }),
        ]
    );
}

#[test]
#[ignore = "needs make plugins"]
fn maven() {
    let root = tempfile::tempdir().unwrap();
    let host = Host::new(root.path());
    let panel = panels(&host, &install("maven", root.path(), &host)).remove(0);
    let shown = ["projects".to_string()];
    let pom = |name: &str, more: &str| {
        format!("<project><artifactId>{name}</artifactId>{more}</project>")
    };
    let message = Message::Folder {
        folder: Folder {
            name: "shop".into(),
            language: "en".into(),
            programs: Vec::new(),
            folder_programs: vec![("mvnw".into(), String::new())],
            files: vec![
                (
                    "pom.xml".into(),
                    pom("shop", "<modules><module>web</module></modules>"),
                ),
                ("web/pom.xml".into(), pom("web", "")),
            ],
        }
        .into(),
        data: Default::default(),
        refresh: true,
    };
    let answer = panel.plugin.tell(&message, &shown, None).unwrap();
    let content = &answer.panels["projects"];
    assert!(content.select && !content.bar.is_empty());
    let run = |args: &[&str]| Run {
        program: "mvnw".into(),
        args: args.iter().map(|arg| arg.to_string()).collect(),
        dir: String::new(),
    };
    let runs = |wanted: &Run| {
        (content.rows.iter()).any(
            |row| matches!(row, Row::Item(item) if item.action == Some(Action::Run(wanted.clone()))),
        )
    };
    assert!(runs(&run(&["test"])));
    assert!(runs(&run(&["test", "-pl", "web", "-am"])));

    let event = Message::Event {
        panel: "projects".into(),
        id: "run".into(),
        value: String::new(),
        values: [("goal".to_string(), "clean install".to_string())].into(),
    };
    let answer = panel.plugin.tell(&event, &shown, None).unwrap();
    assert_eq!(answer.run, Some(run(&["clean", "install"])));
}

#[test]
#[ignore = "needs make plugins"]
fn jsp() {
    let root = tempfile::tempdir().unwrap();
    let host = Host::new(root.path());
    let path = packages()
        .into_iter()
        .find(|path| {
            path.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("jsp-")
        })
        .unwrap();
    Package::open(&path, &ted())
        .unwrap()
        .install(root.path(), host.runtime())
        .unwrap();
    add_languages(&host, &installed(root.path(), &ted())[0]);
    let language = Language::detect(Path::new("index.jsp"));
    assert_eq!(language.name(), "JSP");

    let page = "<div>\n<%@ include file=\"head.jspf\" %>\n<% if (user != null) { new Cart(); } %>\n\
                <p>${user.name}</p>\n</div>\n";
    let buffer = Buffer::from_text(page);
    let tree = SyntaxTree::parse(language, &buffer, None, usize::MAX).unwrap();
    let spans = tree.highlights(&buffer, 0..page.len());
    let color = |text: &str| {
        let at = page.find(text).unwrap();
        let span = spans.iter().find(|span| span.range.contains(&at));
        span.map(|span| span.highlight)
    };
    assert_eq!(color("div"), Some(Highlight::Tag));
    assert_eq!(color("if"), Some(Highlight::Keyword));
    assert_eq!(color("user"), Some(Highlight::Variable));
    assert_eq!(color("${"), Some(Highlight::Keyword));
    assert_eq!(color("Cart"), Some(Highlight::Function));
    let link = |text: &str| tree.link_at(page.find(text).unwrap()).map(|(_, link)| link);
    assert_eq!(link("head"), Some(ConfigTarget::File("head.jspf".into())));
    assert_eq!(link("Cart"), Some(ConfigTarget::Type("Cart".into())));
    assert_eq!(link("user"), None);
}

/// What `--new-plugin` makes, built as its author does, with the API of this repository.
#[test]
#[ignore = "needs the wasm32 target"]
fn a_new_plugin_works() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("shop-notes");
    create(&dir, &ted()).unwrap();
    let cargo = dir.join("Cargo.toml");
    let api = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/api");
    let text: String = (std::fs::read_to_string(&cargo).unwrap().lines())
        .map(|line| match line.starts_with("ted-plugin-api") {
            true => format!("ted-plugin-api = {{ path = '{}' }}\n", api.display()),
            false => format!("{line}\n"),
        })
        .collect();
    std::fs::write(&cargo, text).unwrap();
    let tests = Command::new("cargo").arg("test").current_dir(&dir).status();
    assert!(tests.unwrap().success());

    build(&dir, &ted()).unwrap();
    let plugins = root.path().join("plugins");
    let host = Host::new(&plugins);
    let load = || {
        let loaded = DevPlugin::new(dir.clone()).load(&plugins, &ted(), host.runtime());
        panels(&host, &loaded.unwrap()).remove(0)
    };
    let message = Message::Folder {
        folder: Folder {
            files: vec![("README.md".into(), "# Shop\n\n## Orders\n".into())],
            ..Folder::default()
        }
        .into(),
        data: Default::default(),
        refresh: true,
    };
    let panel = load();
    let mut answer = (panel.plugin.tell(&message, &["headings".into()], None)).unwrap();
    assert_eq!(answer.panels.remove("headings").unwrap().rows.len(), 3);
    drop(panel);

    // Its author knows why it fails, and where.
    let code = dir.join("src/lib.rs");
    let text = std::fs::read_to_string(&code).unwrap();
    let broken = text.replace("if panel.rows.is_empty() {", "if panic!(\"the panel\") {");
    std::fs::write(&code, broken).unwrap();
    build(&dir, &ted()).unwrap();
    host.forget(&PluginId::new("shop-notes").unwrap());
    let failed = (load().plugin.tell(&message, &["headings".into()], None)).unwrap_err();
    let failed = failed.to_string().replace('\\', "/");
    assert!(failed.contains("src/lib.rs:"), "{failed}");
    assert!(failed.contains("the panel"), "{failed}");
}
