//! Which definitions a reference means, best first. Java rules (#168), the other languages in
//! `languages.rs`:
//!
//! - A type: the same file, then the explicit `import`, then the same package, then a wildcard
//!   `import`, then any type of that name. The first group that has one wins.
//! - A call on a receiver of known type: the methods of that type. Otherwise, a call without
//!   receiver looks in the same file, then in the static imports, then everywhere.
//! - Any other name: fields and constants, the same file first, then the static imports.
//!
//! What is left with more than one candidate goes to the picker, so the order matters: the same
//! file first, then by path.

use std::ops::Range;
use std::path::{Path, PathBuf};

use telaio_syntax::{Import, Language, Reference, ReferenceKind, Symbol, SymbolKind};

use crate::{IndexedFile, SymbolIndex};

/// The file the reference is in, as its editor holds it now (it may not be saved).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileContext {
    pub path: PathBuf,
    pub package: Option<String>,
    pub imports: Vec<Import>,
}

/// A definition to go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub path: PathBuf,
    /// Line of the name, 0 based.
    pub line: usize,
    /// Byte range of the name in its file.
    pub name_range: Range<usize>,
    pub kind: SymbolKind,
    /// `save(Order order)`, or the name.
    pub signature: String,
    /// The type it is declared in.
    pub container: Option<String>,
}

impl Target {
    pub(crate) fn of(file: &IndexedFile, symbol: &Symbol) -> Target {
        Target {
            path: file.path.clone(),
            line: symbol.line,
            name_range: symbol.name_range.clone(),
            kind: symbol.kind,
            signature: symbol.signature.clone(),
            container: symbol.container.clone(),
        }
    }
}

/// The dotted name of a symbol: its package, its container and its name (`a.b.Outer.Inner`).
pub(crate) fn qualified(file: &IndexedFile, symbol: &Symbol) -> String {
    let mut name = String::new();
    if let Some(package) = &file.package {
        name.push_str(package);
        name.push('.');
    }
    if let Some(container) = &symbol.container {
        name.push_str(container);
        name.push('.');
    }
    name.push_str(&symbol.name);
    name
}

impl SymbolIndex {
    /// The definitions `reference`, found in `from`, means, best first. Empty when the index has
    /// none (a class of the JDK or of a jar). A reference to a local variable or a parameter
    /// (`reference.local`) is resolved by the caller in its own file.
    pub fn resolve(&self, from: &FileContext, reference: &Reference) -> Vec<Target> {
        let language = Language::detect(&from.path);
        let groups = if language == Language::Java {
            self.resolve_java(from, reference)
        } else {
            self.resolve_other(language, from, reference)
        };
        let Some(best) = groups.into_iter().find(|group| !group.is_empty()) else {
            return Vec::new();
        };
        let mut targets: Vec<Target> = best
            .into_iter()
            .map(|(file, symbol)| Target::of(file, symbol))
            .collect();
        targets.sort_by(|a, b| {
            (a.path != from.path, &a.path, a.line).cmp(&(b.path != from.path, &b.path, b.line))
        });
        // `app.param = function param() {}` declares `param` twice on one line.
        targets.dedup_by(|a, b| a.path == b.path && a.line == b.line);
        targets
    }

    /// The candidates of a Java reference, in groups: the first that has any wins.
    fn resolve_java(
        &self,
        from: &FileContext,
        reference: &Reference,
    ) -> Vec<Vec<(&IndexedFile, &Symbol)>> {
        let same_file = |file: &IndexedFile| file.path == from.path;
        let candidates: Vec<(&IndexedFile, &Symbol)> = self.named(&reference.name).collect();
        match &reference.kind {
            ReferenceKind::Type => {
                let types: Vec<_> = candidates
                    .iter()
                    .copied()
                    .filter(|(_, symbol)| symbol.kind.is_type())
                    .collect();
                vec![
                    pick(&types, |file, _| same_file(file)),
                    pick(&types, |file, symbol| {
                        from.imports.iter().any(|import| {
                            !import.wildcard && import.path == qualified(file, symbol)
                        })
                    }),
                    pick(&types, |file, _| {
                        file.package == from.package && same_dir(&file.path, &from.path)
                    }),
                    pick(&types, |file, _| file.package == from.package),
                    pick(&types, |file, _| {
                        from.imports.iter().any(|import| {
                            import.wildcard && Some(&import.path) == file.package.as_ref()
                        })
                    }),
                    types.clone(),
                    // `new Order(...)` on a name with no type of that name: its constructors.
                    candidates.clone(),
                ]
            }
            ReferenceKind::Call {
                receiver_type,
                has_receiver,
            } => {
                let methods: Vec<_> = candidates
                    .iter()
                    .copied()
                    .filter(|(_, symbol)| {
                        matches!(symbol.kind, SymbolKind::Method | SymbolKind::Constructor)
                    })
                    .collect();
                let mut groups = Vec::new();
                if let Some(receiver) = receiver_type {
                    groups.push(pick(&methods, |_, symbol| {
                        symbol.container.as_deref() == Some(receiver.as_str())
                    }));
                }
                if !has_receiver {
                    groups.push(pick(&methods, |file, _| same_file(file)));
                    groups.push(pick(&methods, |file, symbol| {
                        static_import(&from.imports, file, symbol)
                    }));
                }
                groups.push(methods);
                groups
            }
            ReferenceKind::Name => {
                let values: Vec<_> = candidates
                    .iter()
                    .copied()
                    .filter(|(_, symbol)| {
                        matches!(symbol.kind, SymbolKind::Field | SymbolKind::Constant)
                    })
                    .collect();
                vec![
                    pick(&values, |file, _| same_file(file)),
                    pick(&values, |file, symbol| {
                        static_import(&from.imports, file, symbol)
                    }),
                    values.clone(),
                    candidates.clone(),
                ]
            }
        }
    }
}

impl SymbolIndex {
    /// Every definition named `name`, for a language resolved by name: the file `from` first,
    /// then its folder, then by path.
    pub fn resolve_by_name(&self, from: &Path, name: &str) -> Vec<Target> {
        let mut targets: Vec<Target> = self
            .named(name)
            .map(|(file, symbol)| Target::of(file, symbol))
            .collect();
        targets.sort_by(|a, b| {
            let rank = |target: &Target| {
                (
                    target.path != from,
                    !same_dir(&target.path, from),
                    target.path.clone(),
                    target.line,
                )
            };
            rank(a).cmp(&rank(b))
        });
        targets.dedup();
        targets
    }
}

/// The candidates that `keep` accepts.
pub(crate) fn pick<'a>(
    candidates: &[(&'a IndexedFile, &'a Symbol)],
    keep: impl Fn(&IndexedFile, &Symbol) -> bool,
) -> Vec<(&'a IndexedFile, &'a Symbol)> {
    candidates
        .iter()
        .copied()
        .filter(|(file, symbol)| keep(file, symbol))
        .collect()
}

/// Whether two files are in the same folder: a package split between `main` and `test` keeps
/// the main one first.
pub(crate) fn same_dir(a: &Path, b: &Path) -> bool {
    a.parent() == b.parent()
}

/// Whether an `import static` names `symbol` (`a.b.Checks.require`, or `a.b.Checks.*`).
fn static_import(imports: &[Import], file: &IndexedFile, symbol: &Symbol) -> bool {
    let Some(container) = &symbol.container else {
        return false;
    };
    let owner = match &file.package {
        Some(package) => format!("{package}.{container}"),
        None => container.clone(),
    };
    imports
        .iter()
        .filter(|import| import.is_static)
        .any(|import| {
            if import.wildcard {
                import.path == owner
            } else {
                import.path == format!("{owner}.{}", symbol.name)
            }
        })
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tests::write;
    use pretty_assertions::assert_eq;
    use ted_workspace::ExplorerFilter;
    use telaio_syntax::{Language, file_symbols, reference_at};

    struct Project {
        _dir: tempfile::TempDir,
        root: PathBuf,
        index: SymbolIndex,
    }

    fn project(files: &[(&str, &str)]) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        for (path, text) in files {
            write(&root, path, text);
        }
        let index = SymbolIndex::build(
            &ExplorerFilter::new(&root, &[]),
            &root,
            crate::tests::java(),
        );
        Project {
            _dir: dir,
            root,
            index,
        }
    }

    impl Project {
        /// The targets of the identifier at the `nth` match of `needle` in `relative`, as
        /// `file:line` pairs relative to the root.
        fn go(&self, relative: &str, needle: &str, nth: usize) -> Vec<String> {
            let path = self.root.join(relative);
            let text = std::fs::read_to_string(&path).unwrap();
            let offset = text.match_indices(needle).nth(nth).unwrap().0 + 1;
            let reference = reference_at(Language::Java, &text, offset).unwrap();
            let symbols = file_symbols(Language::Java, &text).unwrap();
            let from = FileContext {
                path,
                package: symbols.package,
                imports: symbols.imports,
            };
            self.index
                .resolve(&from, &reference)
                .into_iter()
                .map(|target| {
                    let relative = target.path.strip_prefix(&self.root).unwrap();
                    format!("{}:{}", relative.display(), target.line)
                })
                .collect()
        }
    }

    const REPO: &str = "package shop.orders;\npublic interface OrderRepository {\n    void save(Order order);\n}\n";
    const CUSTOMERS: &str = "package shop.customers;\npublic class CustomerRepository {\n    public void save(Customer customer) {}\n}\n";
    const ORDER: &str = "package shop.orders;\npublic class Order {\n    public static Order from(Cart cart) { return null; }\n}\n";
    const OTHER_ORDER: &str = "package shop.legacy;\npublic class Order {}\n";
    const SERVICE: &str = r#"package shop.orders;

import shop.legacy.*;
import static shop.util.Checks.require;

public class OrderService {
    private final OrderRepository orders;

    public Order place(Cart cart) {
        Order order = Order.from(cart);
        require(order);
        orders.save(order);
        log(order);
        return order;
    }

    private void log(Order order) {}
}
"#;
    const CHECKS: &str = "package shop.util;\npublic class Checks {\n    public static void require(Object value) {}\n}\n";
    const LOGGER: &str =
        "package shop.util;\npublic class Logger {\n    public void log(Object value) {}\n}\n";

    fn shop() -> Project {
        project(&[
            ("src/shop/orders/OrderRepository.java", REPO),
            ("src/shop/customers/CustomerRepository.java", CUSTOMERS),
            ("src/shop/orders/Order.java", ORDER),
            ("src/shop/legacy/Order.java", OTHER_ORDER),
            ("src/shop/orders/OrderService.java", SERVICE),
            ("src/shop/util/Checks.java", CHECKS),
            ("src/shop/util/Logger.java", LOGGER),
        ])
    }

    #[test]
    fn a_type_of_the_same_package_wins_over_a_wildcard_import() {
        let shop = shop();
        assert_eq!(
            shop.go("src/shop/orders/OrderService.java", "Order order =", 0),
            vec!["src/shop/orders/Order.java:1"]
        );
    }

    #[test]
    fn a_call_on_a_typed_field_goes_to_that_types_method() {
        let shop = shop();
        assert_eq!(
            shop.go("src/shop/orders/OrderService.java", "save(", 0),
            vec!["src/shop/orders/OrderRepository.java:2"]
        );
    }

    #[test]
    fn a_static_call_goes_to_the_method_of_that_type() {
        let shop = shop();
        assert_eq!(
            shop.go("src/shop/orders/OrderService.java", "from(cart)", 0),
            vec!["src/shop/orders/Order.java:2"]
        );
    }

    #[test]
    fn a_call_without_receiver_prefers_the_same_file_then_static_imports() {
        let shop = shop();
        assert_eq!(
            shop.go("src/shop/orders/OrderService.java", "log(order)", 0),
            vec!["src/shop/orders/OrderService.java:16"]
        );
        assert_eq!(
            shop.go("src/shop/orders/OrderService.java", "require(", 0),
            vec!["src/shop/util/Checks.java:2"]
        );
    }

    #[test]
    fn an_unknown_receiver_lists_every_method_of_that_name() {
        let shop = project(&[
            ("src/shop/orders/OrderRepository.java", REPO),
            ("src/shop/customers/CustomerRepository.java", CUSTOMERS),
            (
                "src/shop/Main.java",
                "package shop;\nclass Main { void run() { repository().save(null); } }\n",
            ),
        ]);
        assert_eq!(
            shop.go("src/shop/Main.java", "save(", 0),
            vec![
                "src/shop/customers/CustomerRepository.java:2",
                "src/shop/orders/OrderRepository.java:2",
            ]
        );
    }
}
