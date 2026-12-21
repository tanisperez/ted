//! Go to implementations (#217) and the gutter marks between an interface and what implements it
//! (#218): who extends or implements a type, and which methods of theirs implement one of its
//! methods. From what each file says ([`telaio_syntax::Supertype`]), each name resolved as go to
//! definition does, so two interfaces of the same name in different packages stay apart. Java,
//! TypeScript, JavaScript and Rust.
//!
//! A type is told apart by its file, its name and its container, never by its position: the
//! index is as old as the last save, and the open file may have moved since.

use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;

use telaio_syntax::{FileSymbols, Import, Language, Supertype, Symbol, SymbolKind, file_symbols};

use crate::{FileContext, IndexedFile, SymbolIndex, Target};

/// The inheritance of one declaration of a file: a type or a method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inheritance {
    /// Line of the name, 0 based.
    pub line: usize,
    pub name_range: Range<usize>,
    /// What it implements or overrides, one level up.
    pub up: Vec<Target>,
    /// What implements or overrides it, at any depth.
    pub down: Vec<Target>,
}

/// One type that extends or implements another: a file and the entry of its `supertypes`.
type Subtype<'a> = (&'a IndexedFile, &'a Supertype);

impl SymbolIndex {
    /// What implements `target`, a type or a method: the classes, or their methods, at any depth.
    /// An interface that extends another is looked through, not listed. Sorted by path.
    pub fn implementations(&self, target: &Target) -> Vec<Target> {
        let Some(owner) = self.type_of(target) else {
            return Vec::new();
        };
        self.implementations_in(target, &self.subtypes(&owner))
    }

    fn implementations_in(&self, target: &Target, subtypes: &[Subtype]) -> Vec<Target> {
        let mut found: Vec<Target> = subtypes
            .iter()
            .filter(|(file, entry)| kind_of(file, entry) != SymbolKind::Interface)
            .flat_map(|(file, entry)| {
                if target.kind.is_type() {
                    vec![type_target(file, entry)]
                } else {
                    members(file, entry, target)
                }
            })
            .collect();
        sort(&mut found);
        found
    }

    /// What `target`, a type or a method, implements or overrides: the types it names, or the
    /// nearest declaration of the method in each branch above.
    pub fn supers(&self, target: &Target) -> Vec<Target> {
        let Some(file) = self.file(&target.path) else {
            return Vec::new();
        };
        self.supers_in(file, target)
    }

    fn supers_in(&self, file: &IndexedFile, target: &Target) -> Vec<Target> {
        let mut found = Vec::new();
        if target.kind.is_type() {
            for entry in &file.supertypes {
                if entry.subtype_range == target.name_range {
                    found.extend(self.supertypes_of(file, entry));
                }
            }
        } else {
            let mut seen = HashSet::new();
            let mut pending: Vec<Target> = file
                .supertypes
                .iter()
                .filter(|entry| is_member(entry, &target.name_range, target.container.as_deref()))
                .flat_map(|entry| self.supertypes_of(file, entry))
                .collect();
            while let Some(above) = pending.pop() {
                if !seen.insert((above.path.clone(), above.name_range.start)) {
                    continue;
                }
                let Some(file) = self.file(&above.path) else {
                    continue;
                };
                let name = type_name(&above);
                let declared: Vec<Target> = file
                    .symbols
                    .iter()
                    .filter(|symbol| {
                        symbol.container.as_deref().map(simple) == Some(name)
                            && same_method(symbol, target)
                    })
                    .map(|symbol| Target::of(file, symbol))
                    .collect();
                if declared.is_empty() {
                    pending.extend(
                        file.supertypes
                            .iter()
                            .filter(|entry| entry.subtype_range == above.name_range)
                            .flat_map(|entry| self.supertypes_of(file, entry)),
                    );
                }
                found.extend(declared);
            }
        }
        sort(&mut found);
        found
    }

    /// The inheritance of every type and method of `text`, the file at `path` as its editor holds
    /// it now: what the gutter marks. Only the declarations that have some. Blocking: a parse of
    /// the file.
    pub fn inheritance(&self, path: &Path, text: &str) -> Vec<Inheritance> {
        let language = Language::detect(path);
        if !self.languages.contains(&language) || !has_supertypes(language) {
            return Vec::new();
        }
        let Some(symbols) = file_symbols(language, text) else {
            return Vec::new();
        };
        let file = IndexedFile::new(path.to_path_buf(), symbols, None);
        // The subtypes of each type of the file, found once for the type and its methods.
        let types: Vec<(Target, Vec<Subtype>)> = file
            .symbols
            .iter()
            .filter(|symbol| symbol.kind.is_type())
            .map(|symbol| {
                let target = Target::of(&file, symbol);
                let subtypes = self.subtypes(&target);
                (target, subtypes)
            })
            .collect();
        let mut found = Vec::new();
        for symbol in &file.symbols {
            let target = Target::of(&file, symbol);
            let is_type = symbol.kind.is_type();
            if !is_type && !is_method(symbol.kind) {
                continue;
            }
            let subtypes = types.iter().find(|(owner, _)| match is_type {
                true => owner.name_range == target.name_range,
                false => symbol.container.as_deref().map(simple) == Some(type_name(owner)),
            });
            let down = subtypes
                .map(|(_, subtypes)| self.implementations_in(&target, subtypes))
                .unwrap_or_default();
            let up = self.supers_in(&file, &target);
            if !up.is_empty() || !down.is_empty() {
                found.push(Inheritance {
                    line: symbol.line,
                    name_range: symbol.name_range.clone(),
                    up,
                    down,
                });
            }
        }
        // `impl Trait for Type` declares nothing in Rust: its mark goes on the `impl` itself.
        for entry in &file.supertypes {
            let declared = file
                .symbols
                .iter()
                .any(|symbol| symbol.name_range == entry.subtype_range);
            let up = match declared {
                true => Vec::new(),
                false => self.supertypes_of(&file, entry),
            };
            if !up.is_empty() {
                found.push(Inheritance {
                    line: entry.line,
                    name_range: entry.subtype_range.clone(),
                    up,
                    down: Vec::new(),
                });
            }
        }
        found.sort_by_key(|mark| mark.name_range.start);
        found
    }

    /// Whether some type of the folder extends or implements one named `name`. Cheap.
    pub fn has_subtypes(&self, name: &str) -> bool {
        self.by_supertype.contains_key(name)
    }

    fn file(&self, path: &Path) -> Option<&IndexedFile> {
        self.files.get(*self.by_path.get(path)?)?.as_ref()
    }

    /// The type `target` is, or the one its method is declared in.
    fn type_of(&self, target: &Target) -> Option<Target> {
        if target.kind.is_type() {
            return Some(target.clone());
        }
        if !is_method(target.kind) {
            return None;
        }
        let container = simple(target.container.as_deref()?);
        let file = self.file(&target.path)?;
        let owner = file
            .symbols
            .iter()
            .find(|symbol| symbol.kind.is_type() && symbol.name == container)?;
        Some(Target::of(file, owner))
    }

    /// Every type that extends or implements `owner`, at any depth, each once.
    fn subtypes(&self, owner: &Target) -> Vec<Subtype<'_>> {
        let mut found: Vec<Subtype> = Vec::new();
        let mut seen = HashSet::new();
        let mut pending = vec![owner.clone()];
        while let Some(above) = pending.pop() {
            for &(id, entry) in self
                .by_supertype
                .get(type_name(&above))
                .into_iter()
                .flatten()
            {
                let Some(file) = self.files.get(id as usize).and_then(Option::as_ref) else {
                    continue;
                };
                let Some(subtype) = file.supertypes.get(entry as usize) else {
                    continue;
                };
                if seen.contains(&(id, subtype.body.start))
                    || !self
                        .supertypes_of(file, subtype)
                        .iter()
                        .any(|named| same_type(named, &above))
                {
                    continue;
                }
                seen.insert((id, subtype.body.start));
                found.push((file, subtype));
                // An `impl` in Rust is not a type others extend.
                if Language::detect(&file.path) != Language::Rust {
                    pending.push(type_target(file, subtype));
                }
            }
        }
        found
    }

    /// The types the supertype of `entry`, written in `file`, means.
    fn supertypes_of(&self, file: &IndexedFile, entry: &Supertype) -> Vec<Target> {
        let context = FileContext {
            path: file.path.clone(),
            package: file.package.clone(),
            imports: file.imports.clone(),
        };
        let mut found = self.resolve(&context, &entry.supertype);
        found.retain(|target| target.kind.is_type());
        // Java says where an imported type comes from: one of a library is not the folder's type
        // of the same name.
        if Language::detect(&file.path) == Language::Java
            && let Some(import) = file.imports.iter().find(|import| {
                !import.wildcard
                    && !import.is_static
                    && import.path.rsplit('.').next() == Some(entry.supertype.name.as_str())
            })
        {
            found.retain(|target| {
                self.file(&target.path).is_some_and(|owner| {
                    owner
                        .package
                        .as_deref()
                        .is_none_or(|package| import.path.starts_with(package))
                })
            });
        }
        found
    }
}

/// Whether the files of `language` say what their types extend and implement.
pub fn has_supertypes(language: Language) -> bool {
    matches!(
        language,
        Language::Java
            | Language::TypeScript
            | Language::Tsx
            | Language::JavaScript
            | Language::Rust
    )
}

/// The name a supertype is declared with: `Repo` for `import { Repo as Store }` and
/// `implements Store`.
pub(crate) fn declared_name<'a>(imports: &'a [Import], entry: &'a Supertype) -> &'a str {
    let written = entry.supertype.name.as_str();
    imports
        .iter()
        .find(|import| import.alias.as_deref() == Some(written))
        .and_then(|import| import.name.as_deref())
        .filter(|name| *name != "default")
        .unwrap_or(written)
}

fn is_method(kind: SymbolKind) -> bool {
    matches!(kind, SymbolKind::Method | SymbolKind::Function)
}

fn same_type(a: &Target, b: &Target) -> bool {
    a.path == b.path && a.signature == b.signature && a.container == b.container
}

/// The simple name of a type as a container writes it: `Memory` in `crate::Memory<T>`.
fn simple(container: &str) -> &str {
    let base = container.split('<').next().unwrap_or(container);
    base.rsplit(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .next()
        .unwrap_or(base)
}

/// The name of a type's target.
fn type_name(target: &Target) -> &str {
    target
        .signature
        .split(['(', '<'])
        .next()
        .unwrap_or(&target.signature)
}

/// The kind of the type of `entry`: an `impl` has no declaration of its own.
fn kind_of(file: &IndexedFile, entry: &Supertype) -> SymbolKind {
    declaration_of(file, entry).map_or(SymbolKind::Type, |symbol| symbol.kind)
}

fn declaration_of<'a>(file: &'a IndexedFile, entry: &Supertype) -> Option<&'a Symbol> {
    file.symbols
        .iter()
        .find(|symbol| symbol.name_range == entry.subtype_range)
}

fn type_target(file: &IndexedFile, entry: &Supertype) -> Target {
    match declaration_of(file, entry) {
        Some(symbol) => Target::of(file, symbol),
        None => Target {
            path: file.path.clone(),
            line: entry.line,
            name_range: entry.subtype_range.clone(),
            kind: SymbolKind::Type,
            signature: entry.subtype.clone(),
            container: None,
        },
    }
}

/// Whether what is declared at `range` in `container` is a member of the type of `entry`, not of
/// one nested in it.
fn is_member(entry: &Supertype, range: &Range<usize>, container: Option<&str>) -> bool {
    entry.body.start <= range.start
        && range.end <= entry.body.end
        && container.map(simple) == Some(entry.subtype.as_str())
}

/// The methods of the type of `entry` that implement `method`.
fn members(file: &IndexedFile, entry: &Supertype, method: &Target) -> Vec<Target> {
    file.symbols
        .iter()
        .filter(|symbol| {
            is_member(entry, &symbol.name_range, symbol.container.as_deref())
                && same_method(symbol, method)
        })
        .map(|symbol| Target::of(file, symbol))
        .collect()
}

/// Whether `symbol` is the method `method` by its name and, in Java, where it can be overloaded,
/// its number of parameters.
fn same_method(symbol: &Symbol, method: &Target) -> bool {
    is_method(symbol.kind)
        && symbol.name == type_name(method)
        && (Language::detect(&method.path) != Language::Java
            || parameters(&symbol.signature) == parameters(&method.signature))
}

/// How many parameters a signature has: `save(Map<K, V> all, int n)` has two.
fn parameters(signature: &str) -> usize {
    let Some((_, list)) = signature.split_once('(') else {
        return 0;
    };
    let list = list.strip_suffix(')').unwrap_or(list);
    if list.trim().is_empty() {
        return 0;
    }
    let mut depth = 0usize;
    let mut count = 1;
    for c in list.chars() {
        match c {
            '<' | '(' | '[' | '{' => depth += 1,
            '>' | ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => count += 1,
            _ => {}
        }
    }
    count
}

fn sort(targets: &mut Vec<Target>) {
    targets.sort_by(|a, b| (&a.path, a.name_range.start).cmp(&(&b.path, b.name_range.start)));
    targets.dedup();
}

impl IndexedFile {
    pub(crate) fn new(
        path: std::path::PathBuf,
        symbols: FileSymbols,
        modified: Option<std::time::SystemTime>,
    ) -> IndexedFile {
        IndexedFile {
            path,
            package: symbols.package,
            // Only the supertypes need them later: most files have none.
            imports: match symbols.supertypes.is_empty() {
                true => Vec::new(),
                false => symbols.imports,
            },
            symbols: symbols.symbols,
            supertypes: symbols.supertypes,
            modified,
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tests::write;
    use pretty_assertions::assert_eq;
    use std::path::PathBuf;
    use ted_workspace::ExplorerFilter;

    struct Project {
        _dir: tempfile::TempDir,
        root: PathBuf,
        index: SymbolIndex,
    }

    fn project(files: &[(&str, &str)]) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        for (path, text) in files {
            write(&root, path, text);
        }
        let languages = [
            Language::Java,
            Language::TypeScript,
            Language::Tsx,
            Language::JavaScript,
            Language::Rust,
        ];
        let index = SymbolIndex::build(
            &ExplorerFilter::new(&root, &[]),
            &root,
            languages.into_iter().collect(),
        );
        Project {
            _dir: dir,
            root,
            index,
        }
    }

    impl Project {
        fn target(&self, relative: &str, name: &str) -> Target {
            self.index
                .definitions_named(name)
                .into_iter()
                .find(|target| target.path == self.root.join(relative))
                .unwrap()
        }

        fn show(&self, targets: &[Target]) -> Vec<String> {
            targets
                .iter()
                .map(|target| {
                    let path = target.path.strip_prefix(&self.root).unwrap();
                    format!("{}:{}", path.display(), target.line + 1)
                })
                .collect()
        }

        fn down(&self, relative: &str, name: &str) -> Vec<String> {
            self.show(&self.index.implementations(&self.target(relative, name)))
        }

        fn up(&self, relative: &str, name: &str) -> Vec<String> {
            self.show(&self.index.supers(&self.target(relative, name)))
        }
    }

    const REPO: &str = "package orders;\npublic interface Repo<T> {\n    void save(T order);\n    void save(T order, boolean flush);\n    T find(long id);\n}\n";

    fn shop() -> Project {
        project(&[
            ("orders/Repo.java", REPO),
            (
                "orders/jdbc/JdbcRepo.java",
                "package orders.jdbc;\nimport orders.Repo;\npublic class JdbcRepo extends Half {\n    public void save(Order order) {}\n    public void save(Order order, boolean flush) {}\n}\n",
            ),
            (
                "orders/jdbc/Half.java",
                "package orders.jdbc;\nimport orders.Repo;\nabstract class Half implements Repo<Order> {\n    public Order find(long id) { return null; }\n}\n",
            ),
            (
                "orders/Sub.java",
                "package orders;\ninterface Sub extends Repo<Order> {\n    void save(Order order);\n}\nclass Memory implements Sub {\n    public void save(Order order) {}\n    class Inner { void save(Order order) {} }\n}\n",
            ),
            // Not ours: another Repo, a library's Repo and a class that shares the method.
            (
                "legacy/Repo.java",
                "package legacy;\npublic interface Repo { void save(Object o); }\n",
            ),
            (
                "legacy/Old.java",
                "package legacy;\nclass Old implements Repo { public void save(Object o) {} }\n",
            ),
            (
                "lib/Uses.java",
                "package lib;\nimport org.library.Repo;\nclass Uses implements Repo { public void save(Object o) {} }\n",
            ),
            (
                "orders/Other.java",
                "package orders;\nclass Other { void save(Object o) {} }\n",
            ),
        ])
    }

    #[test]
    fn java_types_and_methods() {
        let shop = shop();
        assert_eq!(
            shop.down("orders/Repo.java", "Repo"),
            [
                "orders/Sub.java:5",
                "orders/jdbc/Half.java:3",
                "orders/jdbc/JdbcRepo.java:3",
            ]
        );
        // The overload with one parameter: neither the other overload nor `Inner`'s.
        assert_eq!(
            shop.down("orders/Repo.java", "save"),
            ["orders/Sub.java:6", "orders/jdbc/JdbcRepo.java:4"]
        );
        assert_eq!(
            shop.down("orders/Repo.java", "find"),
            ["orders/jdbc/Half.java:4"]
        );
        assert_eq!(shop.down("legacy/Repo.java", "Repo"), ["legacy/Old.java:2"]);
        assert!(shop.down("orders/Other.java", "save").is_empty());
    }

    #[test]
    fn java_up() {
        let shop = shop();
        // Through `Half`, which does not declare it.
        assert_eq!(
            shop.up("orders/jdbc/JdbcRepo.java", "save"),
            ["orders/Repo.java:3"]
        );
        assert_eq!(
            shop.up("orders/jdbc/Half.java", "Half"),
            ["orders/Repo.java:2"]
        );
        assert!(shop.up("orders/Other.java", "save").is_empty());
        assert!(shop.up("lib/Uses.java", "Uses").is_empty());
    }

    #[test]
    fn typescript() {
        let shop = project(&[
            (
                "src/store.ts",
                "export interface Repo {\n  save(order: Order): void;\n}\nexport abstract class Base {\n  abstract close(): void;\n}\n",
            ),
            (
                "src/jdbc.ts",
                "import { Repo as Store, Base } from './store';\nexport class Jdbc extends Base implements Store {\n  save(order: Order) {}\n  close() {}\n}\n",
            ),
            (
                "src/other.ts",
                "import { Repo } from 'library';\nclass Other implements Repo {\n  save() {}\n}\n",
            ),
        ]);
        assert_eq!(shop.down("src/store.ts", "Repo"), ["src/jdbc.ts:2"]);
        assert_eq!(shop.down("src/store.ts", "save"), ["src/jdbc.ts:3"]);
        assert_eq!(shop.down("src/store.ts", "close"), ["src/jdbc.ts:4"]);
        assert_eq!(shop.up("src/jdbc.ts", "save"), ["src/store.ts:2"]);
    }

    #[test]
    fn rust() {
        let shop = project(&[
            ("Cargo.toml", "[package]\nname = \"shop\"\n"),
            ("src/lib.rs", "pub mod store;\npub mod jdbc;\n"),
            (
                "src/store.rs",
                "pub trait Repo {\n    fn save(&self);\n    fn close(&self) {}\n}\n",
            ),
            (
                "src/jdbc.rs",
                "use crate::store::Repo;\npub struct Jdbc<T>(T);\nimpl<T> Repo for Jdbc<T> {\n    fn save(&self) {}\n}\nimpl<T> Jdbc<T> {\n    fn save(&self) {}\n}\n",
            ),
        ]);
        assert_eq!(shop.down("src/store.rs", "Repo"), ["src/jdbc.rs:3"]);
        assert_eq!(shop.down("src/store.rs", "save"), ["src/jdbc.rs:4"]);
        assert!(shop.down("src/store.rs", "close").is_empty());
        let path = shop.root.join("src/jdbc.rs");
        let text = std::fs::read_to_string(&path).unwrap();
        let marks: Vec<(usize, usize)> = shop
            .index
            .inheritance(&path, &text)
            .into_iter()
            .map(|mark| (mark.line + 1, mark.up.len()))
            .collect();
        assert_eq!(marks, [(3, 1), (4, 1)]);
    }

    #[test]
    fn the_marks_follow_the_text_of_the_editor() {
        let shop = shop();
        let path = shop.root.join("orders/Repo.java");
        // Three lines typed above since the last save.
        let text = format!("//\n//\n//\n{REPO}");
        let marks: Vec<(usize, usize, usize)> = shop
            .index
            .inheritance(&path, &text)
            .into_iter()
            .map(|mark| (mark.line + 1, mark.up.len(), mark.down.len()))
            .collect();
        assert_eq!(marks, [(5, 0, 3), (6, 0, 2), (7, 0, 1), (8, 0, 1)]);
    }

    #[test]
    fn a_removed_file_leaves_no_implementation() {
        let mut shop = shop();
        shop.index
            .update(&shop.root.join("orders/jdbc/Half.java"), None);
        assert_eq!(shop.down("orders/Repo.java", "Repo"), ["orders/Sub.java:5"]);
    }

    #[test]
    fn counts_the_parameters() {
        assert_eq!(parameters("save()"), 0);
        assert_eq!(parameters("save"), 0);
        assert_eq!(parameters("save(Order order)"), 1);
        assert_eq!(parameters("save(Map<K, V> all, int n)"), 2);
    }
}
