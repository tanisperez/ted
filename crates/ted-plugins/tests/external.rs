//! The packages of `plugins/external`, as ted loads them. They need `make plugins` first, so they
//! are ignored: `cargo test -p ted-plugins --test external -- --ignored`.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use pretty_assertions::assert_eq;
use ted_plugins::{Host, Package, Version, add_languages, installed};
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
