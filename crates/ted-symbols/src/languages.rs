//! The full resolution of TypeScript, JavaScript, Python, Kotlin and Rust (#168): the rules of
//! Java, with each language's own idea of a module.
//!
//! - A call on a receiver of known type: the methods of that type (`self.repo.save()` with a
//!   field `repo: Repo` goes to `Repo.save`).
//! - A name qualified with a module (`util.load()`, `crate::orders::load()`): the definitions of
//!   that module's file.
//! - Anything else: the same file, then what an import brings (by the name it is imported
//!   with, so `import { load as l }` takes `l` to `load`), then the same folder (the same
//!   package in Kotlin), then the wildcard imports.
//! - Then every definition of that kind and name, and at last every definition of that name.
//!
//! A module is found from its import as each language writes it: a path relative to the file
//! in TypeScript and JavaScript (`./orders/store`, with its extensions and `index` files), a
//! dotted module in Python (relative to the file with leading dots, otherwise any folder that
//! ends with it), a path from the crate, the current module or a crate of the folder in Rust
//! (`crate::`, `self::`, `super::`), and the package in Kotlin.

use std::path::{Path, PathBuf};

use telaio_syntax::{Import, Language, Reference, ReferenceKind, Symbol, SymbolKind};

use crate::resolve::{FileContext, pick, qualified, same_dir};
use crate::scripts::normalize;
use crate::{IndexedFile, SymbolIndex};

type Candidate<'a> = (&'a IndexedFile, &'a Symbol);

/// The extensions a script import may leave out, in the order they are tried.
const SCRIPT_EXTENSIONS: [&str; 7] = ["ts", "tsx", "d.ts", "js", "jsx", "mjs", "cjs"];

/// Whether `kind` fits what `reference` is, in `language`.
fn fits(language: Language, reference: &Reference, kind: SymbolKind) -> bool {
    match reference.kind {
        // A capitalized name in a script may be a function: a JSX component (`<Button />`) or
        // a constructor function.
        ReferenceKind::Type
            if matches!(
                language,
                Language::JavaScript | Language::TypeScript | Language::Tsx
            ) =>
        {
            kind.is_type() || kind == SymbolKind::Function
        }
        ReferenceKind::Type => kind.is_type(),
        ReferenceKind::Call { .. } => matches!(
            kind,
            SymbolKind::Method | SymbolKind::Function | SymbolKind::Constructor | SymbolKind::Macro
        ),
        ReferenceKind::Name => matches!(kind, SymbolKind::Field | SymbolKind::Constant),
    }
}

impl SymbolIndex {
    /// [`SymbolIndex::resolve`] for the languages other than Java.
    pub(crate) fn resolve_other(
        &self,
        language: Language,
        from: &FileContext,
        reference: &Reference,
    ) -> Vec<Vec<Candidate<'_>>> {
        let name = reference.name.as_str();
        let candidates: Vec<Candidate> = self.named(name).collect();
        let fitting: Vec<Candidate> = candidates
            .iter()
            .copied()
            .filter(|(_, symbol)| fits(language, reference, symbol.kind))
            .collect();
        let mut groups = Vec::new();
        let mut has_receiver = reference.qualifier.is_some();
        if let ReferenceKind::Call {
            receiver_type,
            has_receiver: receiver,
        } = &reference.kind
        {
            has_receiver |= *receiver;
            if let Some(receiver) = receiver_type {
                // The methods of the type the file means first: `Repo` imported from
                // `./orders/store` before another `Repo` of the folder.
                let type_files = self.type_files(language, from, receiver);
                let of_receiver =
                    |symbol: &Symbol| symbol.container.as_deref() == Some(receiver.as_str());
                groups.push(pick(&fitting, |file, symbol| {
                    of_receiver(symbol) && type_files.contains(&file.path)
                }));
                groups.push(pick(&fitting, |_, symbol| of_receiver(symbol)));
            }
        }
        if let Some(qualifier) = &reference.qualifier {
            let files = self.qualifier_files(language, from, qualifier);
            groups.push(pick(&candidates, |file, _| files.contains(&file.path)));
        }
        if !has_receiver {
            // A name a script imports is that import's, or a package's outside the folder:
            // never another definition that happens to share it.
            let script = matches!(
                language,
                Language::JavaScript | Language::TypeScript | Language::Tsx
            );
            if script && imports_name(from, &reference.name) {
                return vec![self.imported(language, from, reference)];
            }
            groups.push(pick(&fitting, |file, _| file.path == from.path));
            groups.push(self.imported(language, from, reference));
            groups.push(pick(&fitting, |file, _| match language {
                Language::Kotlin => file.package == from.package,
                _ => same_dir(&file.path, &from.path),
            }));
            let wildcards: Vec<&Import> = from
                .imports
                .iter()
                .filter(|import| import.wildcard && import.alias.is_none())
                .collect();
            groups.push(pick(&fitting, |file, _| {
                wildcards.iter().any(|import| match language {
                    Language::Kotlin => file.package.as_ref() == Some(&import.path),
                    _ => self
                        .module_files(language, &from.path, &import.path)
                        .contains(&file.path),
                })
            }));
        }
        groups.push(fitting);
        groups.push(candidates);
        groups
    }

    /// The files that declare the type `name` as `from` sees it.
    fn type_files(&self, language: Language, from: &FileContext, name: &str) -> Vec<PathBuf> {
        let reference = Reference {
            name: name.to_string(),
            range: 0..0,
            kind: ReferenceKind::Type,
            local: None,
            qualifier: None,
        };
        self.resolve_other(language, from, &reference)
            .into_iter()
            .find(|group| !group.is_empty())
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, symbol)| symbol.kind.is_type())
            .map(|(file, _)| file.path.clone())
            .collect()
    }

    /// The definitions an import of `from` brings under the reference's name.
    fn imported(
        &self,
        language: Language,
        from: &FileContext,
        reference: &Reference,
    ) -> Vec<Candidate<'_>> {
        let mut found = Vec::new();
        for import in &from.imports {
            if import.wildcard {
                continue;
            }
            match (&import.name, language) {
                // Kotlin, as Java: the qualified name of what is imported.
                (None, Language::Kotlin) => {
                    let target = import.path.rsplit('.').next().unwrap_or(&import.path);
                    let local = import.alias.as_deref().unwrap_or(target);
                    if local != reference.name {
                        continue;
                    }
                    found.extend(
                        self.named(target)
                            .filter(|(file, symbol)| qualified(file, symbol) == import.path),
                    );
                }
                // `import orders.util`: a module, reached through a qualifier.
                (None, _) => {}
                (Some(target), _) => {
                    let local = import.alias.as_deref().unwrap_or(target);
                    if local != reference.name {
                        continue;
                    }
                    // A default import is known by the name it is given.
                    let target = if target == "default" { local } else { target };
                    let files = self.module_files(language, &from.path, &import.path);
                    found.extend(
                        self.named(target)
                            .filter(|(file, _)| files.contains(&file.path)),
                    );
                }
            }
        }
        found
    }

    /// The files of the module a qualifier names: `util` in `util.load()`, through the imports
    /// of `from` (or a path of its own in Rust).
    fn qualifier_files(
        &self,
        language: Language,
        from: &FileContext,
        qualifier: &str,
    ) -> Vec<PathBuf> {
        match language {
            Language::TypeScript | Language::Tsx | Language::JavaScript => {
                let local = qualifier.split('.').next().unwrap_or(qualifier);
                from.imports
                    .iter()
                    .filter(|import| {
                        import.alias.as_deref() == Some(local)
                            && (import.wildcard || import.name.as_deref() == Some("default"))
                    })
                    .flat_map(|import| self.module_files(language, &from.path, &import.path))
                    .collect()
            }
            Language::Python => from
                .imports
                .iter()
                .filter_map(|import| match &import.name {
                    None if import.alias.as_deref() == Some(qualifier)
                        || (import.alias.is_none() && import.path == qualifier) =>
                    {
                        Some(import.path.clone())
                    }
                    // `from . import store`, then `store.load()`.
                    Some(name) if import.alias.as_deref().unwrap_or(name) == qualifier => {
                        Some(if import.path.ends_with('.') {
                            format!("{}{name}", import.path)
                        } else {
                            format!("{}.{name}", import.path)
                        })
                    }
                    _ => None,
                })
                .flat_map(|module| self.module_files(language, &from.path, &module))
                .collect(),
            Language::Rust => {
                let (first, rest) = qualifier.split_once("::").unwrap_or((qualifier, ""));
                let imported = from.imports.iter().find(|import| {
                    !import.wildcard
                        && import
                            .alias
                            .as_deref()
                            .or(import.name.as_deref())
                            .is_some_and(|local| local == first)
                });
                let mut path = match imported {
                    Some(import) => match (&import.name, import.path.is_empty()) {
                        (Some(name), false) => format!("{}::{name}", import.path),
                        (Some(name), true) => name.clone(),
                        (None, _) => import.path.clone(),
                    },
                    None if matches!(first, "crate" | "self" | "super")
                        || self.crate_src(first).is_some() =>
                    {
                        first.to_string()
                    }
                    None => format!("self::{first}"),
                };
                if !rest.is_empty() {
                    path.push_str("::");
                    path.push_str(rest);
                }
                self.module_files(language, &from.path, &path)
            }
            Language::Kotlin => self
                .files
                .iter()
                .flatten()
                .filter(|file| file.package.as_deref() == Some(qualifier))
                .map(|file| file.path.clone())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The indexed files a module path, as an import of `from` writes it, may be.
    pub(crate) fn module_files(
        &self,
        language: Language,
        from: &Path,
        module: &str,
    ) -> Vec<PathBuf> {
        let candidates = match language {
            Language::TypeScript | Language::Tsx | Language::JavaScript => {
                self.script_modules(from, module)
            }
            Language::Python => self.python_modules(from, module),
            Language::Rust => self.rust_modules(from, module),
            _ => Vec::new(),
        };
        let mut files: Vec<PathBuf> = candidates
            .into_iter()
            .filter(|path| self.by_path.contains_key(path))
            .collect();
        files.dedup();
        files
    }

    fn script_modules(&self, from: &Path, module: &str) -> Vec<PathBuf> {
        if module.starts_with('.') {
            let Some(dir) = from.parent() else {
                return Vec::new();
            };
            return self.script_files(&normalize(&dir.join(module)));
        }
        // The aliases of the nearest jsconfig.json or tsconfig.json.
        let aliased: Vec<PathBuf> = self
            .scripts
            .aliased(from, module)
            .iter()
            .flat_map(|base| self.script_files(base))
            .filter(|path| self.by_path.contains_key(path))
            .collect();
        if !aliased.is_empty() {
            return aliased;
        }
        // `@/orders/store` and other aliases of a source folder with no config: any file that
        // ends so. A bare package (`react`) is not in the folder.
        let rest = module
            .strip_prefix("@/")
            .or_else(|| module.strip_prefix("~/"))
            .unwrap_or(module);
        if !rest.contains('/') && rest.len() == module.len() {
            return Vec::new();
        }
        self.ending_with(|path| {
            let path = path.to_string_lossy();
            let stem = path
                .rsplit_once('.')
                .map_or(path.as_ref(), |(stem, _)| stem);
            let stem = stem.strip_suffix(".d").unwrap_or(stem);
            stem.ends_with(&format!("/{rest}")) || stem.ends_with(&format!("/{rest}/index"))
        })
    }

    /// The files a script module at `base` may be: `base` itself, with each extension, its
    /// `index` files, and the `main` of its `package.json`.
    fn script_files(&self, base: &Path) -> Vec<PathBuf> {
        let mut stems = vec![base.to_path_buf()];
        // `./store.js` in an ES module written in TypeScript is `./store.ts`.
        if let Some(extension) = base.extension().and_then(|extension| extension.to_str())
            && SCRIPT_EXTENSIONS.contains(&extension)
        {
            stems.push(base.with_extension(""));
        }
        let mut paths = vec![base.to_path_buf()];
        for stem in stems {
            for extension in SCRIPT_EXTENSIONS {
                paths.push(with_suffix(&stem, &format!(".{extension}")));
                paths.push(stem.join(format!("index.{extension}")));
            }
        }
        if let Some(main) = self.scripts.main_of(base) {
            paths.push(main.to_path_buf());
            for extension in SCRIPT_EXTENSIONS {
                paths.push(with_suffix(main, &format!(".{extension}")));
                paths.push(main.join(format!("index.{extension}")));
            }
        }
        paths
    }

    fn python_modules(&self, from: &Path, module: &str) -> Vec<PathBuf> {
        let dots = module.chars().take_while(|c| *c == '.').count();
        let segments: Vec<&str> = module[dots..]
            .split('.')
            .filter(|s| !s.is_empty())
            .collect();
        if dots > 0 {
            let mut dir = from.parent().map(Path::to_path_buf).unwrap_or_default();
            for _ in 1..dots {
                dir = dir.parent().map(Path::to_path_buf).unwrap_or_default();
            }
            let base = segments.iter().fold(dir, |dir, segment| dir.join(segment));
            if segments.is_empty() {
                return vec![base.join("__init__.py")];
            }
            return vec![with_suffix(&base, ".py"), base.join("__init__.py")];
        }
        let relative = segments.join("/");
        self.ending_with(|path| {
            let path = path.to_string_lossy();
            path.ends_with(&format!("/{relative}.py"))
                || path.ends_with(&format!("/{relative}/__init__.py"))
        })
    }

    fn rust_modules(&self, from: &Path, module: &str) -> Vec<PathBuf> {
        let segments: Vec<&str> = module.split("::").filter(|s| !s.is_empty()).collect();
        let Some((first, rest)) = segments.split_first() else {
            return Vec::new();
        };
        let mut dir = match *first {
            "crate" => match crate_src_of(from) {
                Some(src) => src,
                None => return Vec::new(),
            },
            "self" => children_dir(from),
            "super" => parent_dir(&children_dir(from)),
            name => match self.crate_src(name) {
                Some(src) => src,
                None => return Vec::new(),
            },
        };
        for segment in rest {
            dir = match *segment {
                "super" => parent_dir(&dir),
                "self" => dir,
                segment => dir.join(segment),
            };
        }
        vec![
            with_suffix(&dir, ".rs"),
            dir.join("mod.rs"),
            dir.join("lib.rs"),
            dir.join("main.rs"),
        ]
    }

    /// The `src` folder of the crate of the folder named `name` (`ted_workspace` is
    /// `ted-workspace/src`), by its `lib.rs`.
    fn crate_src(&self, name: &str) -> Option<PathBuf> {
        self.by_path.keys().find_map(|path| {
            if path.file_name()? != "lib.rs" {
                return None;
            }
            let src = path.parent()?;
            let krate = src.parent()?.file_name()?.to_str()?;
            (src.file_name()? == "src" && krate.replace('-', "_") == name)
                .then(|| src.to_path_buf())
        })
    }

    /// The indexed files whose path passes `keep`, by path.
    fn ending_with(&self, keep: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = self
            .by_path
            .keys()
            .filter(|path| keep(path))
            .cloned()
            .collect();
        paths.sort();
        paths
    }
}

/// `path` with `suffix` added to its last component: `store` and `.ts` give `store.ts`.
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut written = path.as_os_str().to_owned();
    written.push(suffix);
    PathBuf::from(written)
}

/// The folder of the child modules of a Rust file: its own folder for `lib.rs`, `main.rs` and
/// `mod.rs`, a folder of its name otherwise (`orders.rs` has `orders/`).
fn children_dir(file: &Path) -> PathBuf {
    let dir = file.parent().map(Path::to_path_buf).unwrap_or_default();
    match file.file_name().and_then(|name| name.to_str()) {
        Some("lib.rs" | "main.rs" | "mod.rs") => dir,
        _ => match file.file_stem() {
            Some(stem) => dir.join(stem),
            None => dir,
        },
    }
}

fn parent_dir(dir: &Path) -> PathBuf {
    dir.parent().map(Path::to_path_buf).unwrap_or_default()
}

/// Whether an import of `from` binds `name`, not counting namespace imports.
fn imports_name(from: &FileContext, name: &str) -> bool {
    from.imports.iter().any(|import| {
        !import.wildcard && import.alias.as_deref().or(import.name.as_deref()) == Some(name)
    })
}

/// The `src` folder of the crate a Rust file is in: under the nearest `Cargo.toml`.
fn crate_src_of(file: &Path) -> Option<PathBuf> {
    file.ancestors()
        .skip(1)
        .find(|dir| dir.join("Cargo.toml").is_file())
        .map(|dir| dir.join("src"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tests::write;
    use pretty_assertions::assert_eq;
    use std::collections::HashSet;
    use ted_workspace::ExplorerFilter;
    use telaio_syntax::{file_symbols, reference_at};

    struct Project {
        _dir: tempfile::TempDir,
        root: PathBuf,
        index: SymbolIndex,
    }

    fn project(languages: &[Language], files: &[(&str, &str)]) -> Project {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_path_buf();
        for (path, text) in files {
            write(&root, path, text);
        }
        let index = SymbolIndex::build(
            &ExplorerFilter::new(&root, &[]),
            &root,
            languages.iter().copied().collect::<HashSet<_>>(),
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
            let language = Language::detect(&path);
            let text = std::fs::read_to_string(&path).unwrap();
            let offset = text.match_indices(needle).nth(nth).unwrap().0 + 1;
            let reference = reference_at(language, &text, offset).unwrap();
            let symbols = file_symbols(language, &text).unwrap();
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

    #[test]
    fn typescript_follows_imports_aliases_and_namespaces() {
        let shop = project(
            &[Language::TypeScript],
            &[
                (
                    "src/orders/store.ts",
                    "export function load(id: string) {}\nexport class Repo {\n  save(item: Item) {}\n}\n",
                ),
                ("src/util/index.ts", "export function load(id: string) {}\n"),
                (
                    "src/other/repo.ts",
                    "export class Repo {\n  save(item: Item) {}\n}\n",
                ),
                (
                    "src/cart.ts",
                    "import { load as l, Repo } from './orders/store';\nimport * as util from './util';\nclass Cart {\n  private repo: Repo;\n  add(item: Item) {\n    l('1');\n    util.load('2');\n    this.repo.save(item);\n    const r: Repo = make();\n  }\n}\n",
                ),
            ],
        );
        assert_eq!(
            shop.go("src/cart.ts", "l('1')", 0),
            vec!["src/orders/store.ts:0"]
        );
        assert_eq!(
            shop.go("src/cart.ts", "load('2')", 0),
            vec!["src/util/index.ts:0"]
        );
        assert_eq!(
            shop.go("src/cart.ts", "save(item)", 0),
            vec!["src/orders/store.ts:2"]
        );
        assert_eq!(
            shop.go("src/cart.ts", "Repo = make", 0),
            vec!["src/orders/store.ts:1"]
        );
    }

    #[test]
    fn javascript_follows_require_jsx_folders_and_path_aliases() {
        let app = project(
            &[Language::JavaScript],
            &[
                (
                    "jsconfig.json",
                    "{\n  // Comments, as tsconfig allows.\n  \"compilerOptions\": {\n    \"baseUrl\": \"src\",\n    \"paths\": { \"@components/*\": [\"components/*\"] },\n  }\n}\n",
                ),
                (
                    "src/store.js",
                    "exports.load = function (id) {};\nmodule.exports.save = (item) => {};\n",
                ),
                (
                    "src/orders/index.js",
                    "class Repo {}\nfunction place(cart) {}\nmodule.exports = { Repo, place };\n",
                ),
                (
                    "src/lib/package.json",
                    "{ \"name\": \"lib\", \"main\": \"core/main.js\" }\n",
                ),
                (
                    "src/lib/core/main.js",
                    "function boot() {}\nmodule.exports = boot;\n",
                ),
                ("src/utils.js", "export function format(value) {}\n"),
                (
                    "src/components/Button.jsx",
                    "export default function Button({ label }) {\n  return <button>{label}</button>;\n}\n",
                ),
                ("src/other/Badge.js", "export class Badge {}\n"),
                // The same names elsewhere: the imports must choose.
                (
                    "src/decoy.js",
                    "function load() {}\nfunction save() {}\nfunction place() {}\nclass Repo {}\nfunction boot() {}\nfunction format() {}\nfunction Button() {}\nfunction createError() {}\n",
                ),
                (
                    "src/app.jsx",
                    "const store = require('./store');\nconst { place, Repo: R } = require('./orders');\nconst boot = require('./lib');\nconst createError = require('http-errors');\nimport { format } from 'utils';\nimport Button from '@components/Button';\nfunction Badge() {\n  return null;\n}\nfunction App() {\n  store.load(1);\n  store.save(2);\n  place(3);\n  new R();\n  boot();\n  format(4);\n  createError(5);\n  return <div><Button label=\"a\" /><Badge /></div>;\n}\n",
                ),
            ],
        );
        let go = |needle| app.go("src/app.jsx", needle, 0);
        assert_eq!(go("load(1)"), vec!["src/store.js:0"]);
        assert_eq!(go("save(2)"), vec!["src/store.js:1"]);
        assert_eq!(go("place(3)"), vec!["src/orders/index.js:1"]);
        assert_eq!(go("R()"), vec!["src/orders/index.js:0"]);
        assert_eq!(go("boot()"), vec!["src/lib/core/main.js:0"]);
        assert_eq!(go("format(4)"), vec!["src/utils.js:0"]);
        assert_eq!(go("Button label"), vec!["src/components/Button.jsx:0"]);
        assert_eq!(go("Badge />"), vec!["src/app.jsx:6"]);
        // A name imported from a package outside the folder goes nowhere, not to a namesake.
        assert_eq!(go("createError(5"), Vec::<String>::new());
    }

    #[test]
    fn python_follows_relative_and_absolute_modules() {
        let shop = project(
            &[Language::Python],
            &[
                (
                    "shop/orders/store.py",
                    "def load(path):\n    pass\n\n\nclass Repo:\n    def save(self, item):\n        pass\n",
                ),
                ("shop/util.py", "def load(path):\n    pass\n"),
                (
                    "shop/legacy.py",
                    "class Repo:\n    def save(self, item):\n        pass\n",
                ),
                (
                    "shop/orders/cart.py",
                    "from .store import load as l, Repo\nimport shop.util as u\n\n\nclass Cart:\n    def __init__(self):\n        self.repo = Repo()\n\n    def add(self, item):\n        l(item)\n        u.load(item)\n        self.repo.save(item)\n",
                ),
            ],
        );
        assert_eq!(
            shop.go("shop/orders/cart.py", "l(item)", 0),
            vec!["shop/orders/store.py:0"]
        );
        assert_eq!(
            shop.go("shop/orders/cart.py", "load(item)", 0),
            vec!["shop/util.py:0"]
        );
        assert_eq!(
            shop.go("shop/orders/cart.py", "save(item)", 0),
            vec!["shop/orders/store.py:5"]
        );
        assert_eq!(
            shop.go("shop/orders/cart.py", "Repo()", 0),
            vec!["shop/orders/store.py:4"]
        );
    }

    #[test]
    fn rust_follows_crate_super_and_sibling_modules() {
        let shop = project(
            &[Language::Rust],
            &[
                ("shop/Cargo.toml", "[package]\nname = \"shop\"\n"),
                ("shop/src/lib.rs", "mod orders;\nmod util;\n"),
                ("shop/src/util.rs", "pub fn load() {}\n"),
                (
                    "shop/src/orders/mod.rs",
                    "pub mod store;\nmod cart;\npub fn load() {}\n",
                ),
                (
                    "shop/src/orders/store.rs",
                    "pub struct Repo;\nimpl Repo {\n    pub fn save(&self) {}\n}\n",
                ),
                (
                    "shop/src/orders/cart.rs",
                    "use crate::orders::store::Repo;\nuse crate::util;\n\nstruct Cart {\n    repo: Repo,\n}\n\nimpl Cart {\n    fn add(&self) {\n        util::load();\n        super::load();\n        self.repo.save();\n    }\n}\n",
                ),
                (
                    "other/src/lib.rs",
                    "pub struct Repo;\nimpl Repo {\n    pub fn save(&self) {}\n}\n",
                ),
            ],
        );
        assert_eq!(
            shop.go("shop/src/orders/cart.rs", "load();", 0),
            vec!["shop/src/util.rs:0"]
        );
        assert_eq!(
            shop.go("shop/src/orders/cart.rs", "load();", 1),
            vec!["shop/src/orders/mod.rs:2"]
        );
        assert_eq!(
            shop.go("shop/src/orders/cart.rs", "save();", 0),
            vec!["shop/src/orders/store.rs:2"]
        );
        assert_eq!(
            shop.go("shop/src/orders/cart.rs", "Repo,", 0),
            vec!["shop/src/orders/store.rs:0"]
        );
    }

    #[test]
    fn kotlin_follows_imports_and_the_package() {
        let shop = project(
            &[Language::Kotlin],
            &[
                (
                    "src/shop/util/Checks.kt",
                    "package shop.util\n\nfun require(value: Any) {}\n",
                ),
                (
                    "src/shop/other/Checks.kt",
                    "package shop.other\n\nfun require(value: Any) {}\n",
                ),
                (
                    "src/shop/orders/Repo.kt",
                    "package shop.orders\n\nclass Repo {\n    fun save(item: Item) {}\n}\n",
                ),
                (
                    "src/shop/legacy/Repo.kt",
                    "package shop.legacy\n\nclass Repo {\n    fun save(item: Item) {}\n}\n",
                ),
                (
                    "src/shop/orders/Cart.kt",
                    "package shop.orders\n\nimport shop.util.require\n\nclass Cart(private val repo: Repo) {\n    fun add(item: Item) {\n        require(item)\n        repo.save(item)\n    }\n}\n",
                ),
            ],
        );
        assert_eq!(
            shop.go("src/shop/orders/Cart.kt", "require(item)", 0),
            vec!["src/shop/util/Checks.kt:2"]
        );
        assert_eq!(
            shop.go("src/shop/orders/Cart.kt", "Repo)", 0),
            vec!["src/shop/orders/Repo.kt:2"]
        );
    }
}
