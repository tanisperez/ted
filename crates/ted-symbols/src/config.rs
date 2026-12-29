//! Go to definition in a Maven POM and a GitLab CI pipeline (#177, #178), and the links of the
//! languages of the plugins (#225): what telaio-syntax's [`config_reference_at`] or the plugin finds
//! under the cursor, resolved to a file of the folder or to the definitions of that name, those of
//! the same file first.

use std::ops::Range;
use std::path::{Path, PathBuf};

use telaio_syntax::{ConfigTarget, Language, SymbolKind, config_reference_at, config_symbols};

use crate::{SymbolIndex, Target};

/// Whether go to definition reads `language` with [`config_definition`].
pub fn is_config(language: Language) -> bool {
    matches!(language, Language::Maven | Language::GitLabCi)
}

/// The definitions of what is under `offset` of `text`, the file at `path`: `None` when there is
/// nothing to go to there, `Some(Err(name))` when it names something that is not found. `root`
/// is the open folder. Blocking: it may look at the disk.
pub fn config_definition(
    index: Option<&SymbolIndex>,
    root: Option<&Path>,
    language: Language,
    text: &str,
    offset: usize,
    path: &Path,
) -> Option<Result<Vec<Target>, String>> {
    let (range, target) = config_reference_at(language, text, offset)?;
    Some(match target {
        ConfigTarget::Name(name) => {
            let wanted = wanted_kinds(language, text, &range);
            // An `*alias` is an anchor, shown as `&name`; anything else is not.
            let alias = language == Language::GitLabCi && text[..range.start].ends_with('*');
            let fits = |kind: SymbolKind, signature: &str| {
                wanted.is_none_or(|kinds| kinds.contains(&kind))
                    && (language != Language::GitLabCi || signature.starts_with('&') == alias)
            };
            let own: Vec<Target> = config_symbols(language, text)
                .into_iter()
                .filter(|symbol| {
                    symbol.name == name
                        && symbol.name_range != range
                        && fits(symbol.kind, &symbol.signature)
                })
                .map(|symbol| Target {
                    path: path.to_path_buf(),
                    line: symbol.line,
                    name_range: symbol.name_range,
                    kind: symbol.kind,
                    signature: symbol.signature,
                    container: symbol.container,
                })
                .collect();
            if !own.is_empty() {
                return Some(Ok(own));
            }
            let found: Vec<Target> = index
                .map(|index| index.resolve_by_name(path, &name))
                .unwrap_or_default()
                .into_iter()
                .filter(|target| {
                    !(target.path == path && target.name_range == range)
                        && fits(target.kind, &target.signature)
                })
                .collect();
            match found.is_empty() {
                true => Err(name),
                false => Ok(found),
            }
        }
        target => link_definition(index, root, &target, path),
    })
}

/// The definitions a link written in the file at `path` points at, when it says by itself what it
/// is: a file, or a name looked up in the index. `Err` with what it names when it is not found.
/// Blocking: it may look at the disk.
pub fn link_definition(
    index: Option<&SymbolIndex>,
    root: Option<&Path>,
    target: &ConfigTarget,
    path: &Path,
) -> Result<Vec<Target>, String> {
    let (name, only_types) = match target {
        ConfigTarget::File(written) => {
            return match find_file(path, root, written) {
                Some(file) => Ok(vec![Target {
                    path: file,
                    line: 0,
                    name_range: 0..0,
                    kind: SymbolKind::Module,
                    signature: written.clone(),
                    container: None,
                }]),
                None => Err(written.clone()),
            };
        }
        ConfigTarget::Type(name) => (name, true),
        ConfigTarget::Name(name) => (name, false),
    };
    let mut found = index
        .map(|index| index.resolve_by_name(path, name))
        .unwrap_or_default();
    found.retain(|target| !only_types || target.kind.is_type());
    match found.is_empty() {
        true => Err(name.clone()),
        false => Ok(found),
    }
}

/// What a name of a pipeline may be, from where it is written: an `*alias` is an anchor, the
/// value of `stage` a stage, anything else a job or a template. `None`: any kind.
fn wanted_kinds(
    language: Language,
    text: &str,
    range: &Range<usize>,
) -> Option<&'static [SymbolKind]> {
    if language != Language::GitLabCi {
        return None;
    }
    if text[..range.start].ends_with('*') {
        return Some(&[SymbolKind::Template]);
    }
    let line_start = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let key = text[line_start..range.start].trim_start();
    if key.starts_with("stage:") {
        return Some(&[SymbolKind::Stage]);
    }
    Some(&[SymbolKind::Job, SymbolKind::Template, SymbolKind::Variable])
}

/// The file a path written in `from` names: relative to its folder, or for one that starts with
/// `/`, relative to the nearest folder above it that has it (a web root), up to `root`.
fn find_file(from: &Path, root: Option<&Path>, written: &str) -> Option<PathBuf> {
    let dir = from.parent()?;
    match written.strip_prefix('/') {
        None => {
            let candidate = normalize(&dir.join(written));
            candidate.is_file().then_some(candidate)
        }
        Some(rest) => {
            for folder in dir.ancestors() {
                let candidate = folder.join(rest);
                if candidate.is_file() {
                    return Some(candidate);
                }
                if root.is_some_and(|root| folder == root) {
                    break;
                }
            }
            None
        }
    }
}

/// `a/b/../c` as `a/c`, without touching the disk.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn write(root: &Path, files: &[(&str, &str)]) {
        for (name, text) in files {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
    }

    #[test]
    fn a_pom_goes_to_its_property_module_and_parent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        let pom = "<project>\n<parent><artifactId>shop</artifactId></parent>\n<modules><module>core</module></modules>\n<properties><v>1</v></properties>\n<version>${v}</version>\n</project>\n";
        write(
            root,
            &[
                ("shop/pom.xml", "<project/>\n"),
                ("shop/orders/pom.xml", pom),
                ("shop/orders/core/pom.xml", "<project/>\n"),
            ],
        );
        let path = root.join("shop/orders/pom.xml");
        let go = |needle: &str| {
            let offset = pom.find(needle).unwrap() + 2;
            config_definition(None, Some(root), Language::Maven, pom, offset, &path)
        };
        let target = go("${v}").unwrap().unwrap();
        assert_eq!(
            (target[0].line, &pom[target[0].name_range.clone()]),
            (3, "v")
        );
        assert_eq!(
            go("core</module>").unwrap().unwrap()[0].path,
            root.join("shop/orders/core/pom.xml")
        );
        assert_eq!(
            go("shop</").unwrap().unwrap()[0].path,
            root.join("shop/pom.xml")
        );
        assert_eq!(go("project>\n<parent"), None);
    }

    #[test]
    fn a_pipeline_tells_anchors_stages_and_jobs_apart() {
        let ci = "stages: [build]\n.base: &build\n  image: x\nbuild:\n  stage: build\n  <<: *build\nlint:\n  needs: [build]\n";
        let path = Path::new("/p/.gitlab-ci.yml");
        let go = |needle: &str| {
            let offset = ci.rfind(needle).unwrap() + 1;
            config_definition(None, None, Language::GitLabCi, ci, offset, path)
                .unwrap()
                .unwrap()
                .into_iter()
                .map(|target| (target.kind, target.line))
                .collect::<Vec<_>>()
        };
        assert_eq!(go("*build"), vec![(SymbolKind::Template, 1)]);
        assert_eq!(go("build\n  <<"), vec![(SymbolKind::Stage, 0)]);
        assert_eq!(go("build]\n"), vec![(SymbolKind::Job, 3)]);
    }

    #[test]
    fn a_link_to_a_file_is_found_from_the_web_root() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        write(
            root,
            &[("web/WEB-INF/footer.jsp", ""), ("web/shop/header.jspf", "")],
        );
        let path = root.join("web/shop/index.jsp");
        let go = |written: &str| {
            let target = ConfigTarget::File(written.into());
            link_definition(None, Some(root), &target, &path).map(|targets| targets[0].path.clone())
        };
        assert_eq!(go("header.jspf"), Ok(root.join("web/shop/header.jspf")));
        assert_eq!(
            go("/WEB-INF/footer.jsp"),
            Ok(root.join("web/WEB-INF/footer.jsp"))
        );
        assert_eq!(go("other.jsp"), Err("other.jsp".into()));
    }

    #[test]
    fn a_link_to_a_type_leaves_the_rest_out() {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path();
        write(
            root,
            &[
                ("a/Order.java", "package a; class Order {}"),
                ("b/Shop.java", "package b; class Shop { void Order() {} }"),
            ],
        );
        let filter = ted_workspace::ExplorerFilter::new(root, &[]);
        let index = SymbolIndex::build(&filter, root, [Language::Java].into());
        let count = |target: ConfigTarget| {
            link_definition(Some(&index), Some(root), &target, &root.join("x.jsp"))
                .map(|targets| targets.len())
        };
        assert_eq!(count(ConfigTarget::Type("Order".into())), Ok(1));
        assert_eq!(count(ConfigTarget::Name("Order".into())), Ok(2));
        assert_eq!(count(ConfigTarget::Type("Nope".into())), Err("Nope".into()));
    }
}
