//! Go to definition (#168): the index of every definition of a folder and the resolution of the
//! reference under a cursor against it. No gpui: [`SymbolIndex::build`] and
//! [`SymbolIndex::update`] are blocking and run on the background executor.
//!
//! The flow:
//!
//! 1. The folder opens: [`SymbolIndex::build`] lists its files as the explorer does (honoring
//!    `.gitignore` and the exclude patterns), parses those of the languages it is given on several
//!    threads and keeps their definitions, and for the languages with symbols
//!    ([`telaio_syntax::has_symbols`]) their package and imports too. The others get their
//!    definitions by name only ([`telaio_syntax::file_tags`]). spring-framework (9 302 Java files)
//!    takes about one second on eight threads.
//! 2. A file changes on disk: [`SymbolIndex::update`] parses it again (about 0.4 ms). The app
//!    watches [`SymbolIndex::take_folders`], and for each folder the watcher reports,
//!    [`SymbolIndex::scan`] reads what changed in it and [`SymbolIndex::apply`] puts it in the
//!    index (#192).
//! 3. Ctrl+click: [`telaio_syntax::reference_at`] tells what the identifier is, from the text of
//!    the editor, and [`SymbolIndex::resolve`] returns its definitions, best first. In a language
//!    resolved by name, [`SymbolIndex::resolve_by_name`] returns every definition of that name.

mod config;
mod implementations;
mod kind;
mod languages;
mod resolve;
mod scripts;
mod usages;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Instant, SystemTime};

use ted_workspace::{EntryKind, ExplorerFilter, index_files, list_dir, modified_time};
use telaio_syntax::{
    FileSymbols, Import, Language, Supertype, Symbol, file_symbols, file_tags, has_symbols,
};

pub use config::{config_definition, is_config, link_definition};
pub use implementations::{Inheritance, has_supertypes};
pub use kind::kind_letter;
pub use resolve::{FileContext, Target};
pub use usages::{Usage, UsageRules};

/// At most this many files are listed for the index, as Find in files.
pub const MAX_FILES: usize = 200_000;
/// Files over this size are not indexed: generated code, not something to jump into.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
/// At most this many threads parse at once.
const MAX_THREADS: usize = 8;

/// One indexed file.
#[derive(Debug, Clone)]
struct IndexedFile {
    path: PathBuf,
    package: Option<String>,
    /// Kept only with supertypes, to resolve them.
    imports: Vec<Import>,
    symbols: Vec<Symbol>,
    /// What its types extend and implement (#217).
    supertypes: Vec<Supertype>,
    /// When the file was modified as it was parsed, `None` when unknown (parsed from a buffer).
    modified: Option<SystemTime>,
}

/// The definitions of every file of a folder in the languages it indexes.
#[derive(Debug, Default, Clone)]
pub struct SymbolIndex {
    root: PathBuf,
    languages: HashSet<Language>,
    /// A removed file leaves `None`, so the ids in `by_name` stay valid.
    files: Vec<Option<IndexedFile>>,
    by_path: HashMap<PathBuf, usize>,
    /// Every definition by its name: (file, symbol in that file).
    by_name: HashMap<Box<str>, Vec<(u32, u32)>>,
    /// Every type that extends or implements one of this name: (file, entry of its supertypes).
    by_supertype: HashMap<Box<str>, Vec<(u32, u32)>>,
    /// The path aliases and package mains of the scripts of the folder.
    scripts: scripts::ScriptConfig,
    /// The folders listed by the build, for the app to watch ([`Self::take_folders`]).
    folders: Vec<PathBuf>,
}

/// What changed on disk in some folders of an index, read by [`SymbolIndex::scan`] without
/// changing the index, for [`SymbolIndex::apply`] to put in it.
#[derive(Debug, Default)]
pub struct DiskChanges {
    /// Files gone, or under a folder that is gone.
    removed: Vec<PathBuf>,
    /// Files new or modified, parsed (`None`: no longer parses, dropped).
    parsed: Vec<(PathBuf, Option<FileSymbols>, Option<SystemTime>)>,
    /// Configuration files of the scripts to read again.
    scripts: Vec<PathBuf>,
    /// The new folders, to watch from now on.
    folders: Vec<PathBuf>,
}

impl DiskChanges {
    /// Whether nothing changed for the index.
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty()
            && self.parsed.is_empty()
            && self.scripts.is_empty()
            && self.folders.is_empty()
    }
}

/// Every folder between `root` (included) and the files of `paths`, sorted.
fn folders_of<'a>(root: &Path, paths: impl Iterator<Item = &'a Path>) -> Vec<PathBuf> {
    let mut folders: HashSet<PathBuf> = HashSet::new();
    folders.insert(root.to_path_buf());
    for path in paths {
        let mut dir = path.parent();
        while let Some(folder) = dir {
            // A folder already in holds its parents too.
            if !folder.starts_with(root) || !folders.insert(folder.to_path_buf()) {
                break;
            }
            dir = folder.parent();
        }
    }
    let mut folders: Vec<PathBuf> = folders.into_iter().collect();
    folders.sort();
    folders
}

/// The definitions of `text`, a file in `language`, in the order they appear: the outline of the
/// open file for `@` in the search (#174). Empty when the language has neither symbols nor tags.
/// Blocking.
pub fn outline(language: Language, text: &str) -> Vec<Symbol> {
    let mut symbols = parse_source(language, text)
        .map(|parsed| parsed.symbols)
        .unwrap_or_default();
    symbols.sort_by_key(|symbol| symbol.name_range.start);
    symbols
}

/// The definitions of `text`, a file in `language`: with its package and imports when the
/// language has symbols, by name only otherwise. `None` when the language has neither. Blocking.
fn parse_source(language: Language, text: &str) -> Option<FileSymbols> {
    if has_symbols(language) {
        return file_symbols(language, text);
    }
    file_tags(language, text).map(|symbols| FileSymbols {
        symbols,
        ..FileSymbols::default()
    })
}

impl SymbolIndex {
    /// Lists and parses every file under `root` that `filter` lets through and whose language is
    /// one of `languages`. Blocking.
    pub fn build(
        filter: &ExplorerFilter,
        root: &Path,
        languages: HashSet<Language>,
    ) -> SymbolIndex {
        let started = Instant::now();
        let mut index = SymbolIndex {
            root: root.to_path_buf(),
            languages,
            ..SymbolIndex::default()
        };
        if index.languages.is_empty() {
            return index;
        }
        let listed = index_files(filter, root, MAX_FILES);
        let all: Vec<PathBuf> = (0..listed.len())
            .map(|index| listed.absolute(index))
            .collect();
        index.folders = folders_of(root, all.iter().map(PathBuf::as_path));
        if index.reads_script_config() {
            for path in (0..listed.len()).map(|index| listed.absolute(index)) {
                if scripts::is_config(&path) {
                    index.scripts.reload(&path);
                }
            }
        }
        let paths: Vec<PathBuf> = (0..listed.len())
            .map(|index| listed.absolute(index))
            .filter(|path| index.indexes(path))
            .collect();
        let parsed = parse_all(&paths);
        for (path, parsed) in paths.into_iter().zip(parsed) {
            if let Some((symbols, modified)) = parsed {
                index.insert(path, symbols, modified);
            }
        }
        log::info!(
            "symbols: {} files, {} definitions in {:.0?}",
            index.by_path.len(),
            index.by_name.values().map(Vec::len).sum::<usize>(),
            started.elapsed()
        );
        index
    }

    /// The folders to watch for the index to follow the disk: those the build listed, given once.
    pub fn take_folders(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.folders)
    }

    /// Reads what changed directly in each of `dirs` since the index last saw it: files whose
    /// modification time is not the one parsed, new files and folders (a new folder whole),
    /// files and folders gone. Changes nothing: [`Self::apply`] does. Blocking, it reads and
    /// parses: call it with the index shared for reading only.
    pub fn scan(&self, filter: &ExplorerFilter, dirs: &[PathBuf]) -> DiskChanges {
        let mut changes = DiskChanges::default();
        let mut to_parse: Vec<PathBuf> = Vec::new();
        for dir in dirs.iter().filter(|dir| dir.starts_with(&self.root)) {
            // A folder that is gone lists nothing: everything under it goes.
            let entries = list_dir(filter, dir).unwrap_or_default();
            let present: HashSet<&Path> =
                entries.iter().map(|entry| entry.path.as_path()).collect();
            for path in self.by_path.keys() {
                let gone = path
                    .strip_prefix(dir)
                    .ok()
                    .and_then(|rest| rest.components().next())
                    .is_some_and(|first| !present.contains(dir.join(first).as_path()));
                if gone {
                    changes.removed.push(path.clone());
                }
            }
            for entry in &entries {
                match entry.kind {
                    EntryKind::File => {
                        if scripts::is_config(&entry.path) && self.reads_script_config() {
                            changes.scripts.push(entry.path.clone());
                        } else if self.indexes(&entry.path) {
                            let known = self
                                .by_path
                                .get(&entry.path)
                                .and_then(|id| self.files[*id].as_ref())
                                .and_then(|file| file.modified);
                            if known.is_none() || known != modified_time(&entry.path) {
                                to_parse.push(entry.path.clone());
                            }
                        }
                    }
                    EntryKind::Dir => {
                        if entry.is_symlink || entry.name == ".git" {
                            continue;
                        }
                        // A folder with files in the index is watched already.
                        if self
                            .by_path
                            .keys()
                            .any(|path| path.starts_with(&entry.path))
                        {
                            continue;
                        }
                        let listed = index_files(filter, &entry.path, MAX_FILES);
                        let all: Vec<PathBuf> = (0..listed.len())
                            .map(|index| listed.absolute(index))
                            .collect();
                        changes
                            .folders
                            .extend(folders_of(&entry.path, all.iter().map(PathBuf::as_path)));
                        for path in all {
                            if scripts::is_config(&path) && self.reads_script_config() {
                                changes.scripts.push(path);
                            } else if self.indexes(&path) {
                                to_parse.push(path);
                            }
                        }
                    }
                }
            }
        }
        let parsed = parse_all(&to_parse);
        for (path, parsed) in to_parse.into_iter().zip(parsed) {
            match parsed {
                Some((symbols, modified)) => changes.parsed.push((path, Some(symbols), modified)),
                None => changes.parsed.push((path, None, None)),
            }
        }
        changes
    }

    /// Puts in the index what [`Self::scan`] read, and returns the new folders to watch.
    pub fn apply(&mut self, changes: DiskChanges) -> Vec<PathBuf> {
        let DiskChanges {
            removed,
            parsed,
            scripts,
            folders,
        } = changes;
        for path in &removed {
            self.remove(path);
        }
        for (path, symbols, modified) in parsed {
            self.remove(&path);
            if let Some(symbols) = symbols {
                self.insert(path, symbols, modified);
            }
        }
        for path in &scripts {
            self.scripts.reload(path);
        }
        folders
    }

    /// Whether `path` is a file the index parses, by its name.
    pub fn indexes(&self, path: &Path) -> bool {
        self.languages.contains(&Language::detect(path))
    }

    /// Whether it reads `jsconfig.json`, `tsconfig.json` and `package.json`: when it indexes a
    /// script language.
    fn reads_script_config(&self) -> bool {
        [Language::JavaScript, Language::TypeScript, Language::Tsx]
            .iter()
            .any(|language| self.languages.contains(language))
    }

    /// The folder it indexes.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// How many files it holds.
    pub fn file_count(&self) -> usize {
        self.by_path.len()
    }

    /// Whether some definition has this name. Cheap: a hash lookup.
    pub fn has_name(&self, name: &str) -> bool {
        self.by_name.contains_key(name)
    }

    /// Every name defined in the folder, each once, in no order: what `#` in the search ranks
    /// (#174).
    pub fn names(&self) -> Vec<&str> {
        self.by_name.keys().map(|name| &**name).collect()
    }

    /// Every definition named `name`, in no order.
    pub fn definitions_named(&self, name: &str) -> Vec<Target> {
        self.by_name
            .get(name)
            .into_iter()
            .flatten()
            .filter_map(|&(file, symbol)| {
                let file = self.files.get(file as usize)?.as_ref()?;
                Some(Target::of(file, file.symbols.get(symbol as usize)?))
            })
            .collect()
    }

    /// Parses `path` again from `text`, or drops it when `text` is `None` (the file is gone) or
    /// its language is not indexed.
    pub fn update(&mut self, path: &Path, text: Option<&str>) {
        self.remove(path);
        let language = Language::detect(path);
        if !self.languages.contains(&language) {
            return;
        }
        if let Some(symbols) = text.and_then(|text| parse_source(language, text)) {
            self.insert(path.to_path_buf(), symbols, None);
        }
    }

    /// Reads `path` from disk and parses it again ([`Self::update`]), or reads it as the
    /// configuration of the scripts. Blocking.
    pub fn reload(&mut self, path: &Path) {
        if scripts::is_config(path) && self.reads_script_config() {
            self.scripts.reload(path);
            return;
        }
        if !self.indexes(path) {
            return;
        }
        self.remove(path);
        let language = Language::detect(path);
        if let Some((text, modified)) = read_source(path)
            && let Some(symbols) = parse_source(language, &text)
        {
            self.insert(path.to_path_buf(), symbols, modified);
        }
    }

    fn insert(&mut self, path: PathBuf, symbols: FileSymbols, modified: Option<SystemTime>) {
        let id = self.files.len();
        for (index, symbol) in symbols.symbols.iter().enumerate() {
            self.by_name
                .entry(symbol.name.as_str().into())
                .or_default()
                .push((id as u32, index as u32));
        }
        for (index, entry) in symbols.supertypes.iter().enumerate() {
            let name = implementations::declared_name(&symbols.imports, entry);
            self.by_supertype
                .entry(name.into())
                .or_default()
                .push((id as u32, index as u32));
        }
        self.by_path.insert(path.clone(), id);
        self.files
            .push(Some(IndexedFile::new(path, symbols, modified)));
    }

    fn remove(&mut self, path: &Path) {
        let Some(id) = self.by_path.remove(path) else {
            return;
        };
        let Some(file) = self.files[id].take() else {
            return;
        };
        for symbol in &file.symbols {
            if let Some(entries) = self.by_name.get_mut(symbol.name.as_str()) {
                entries.retain(|(file, _)| *file as usize != id);
                if entries.is_empty() {
                    self.by_name.remove(symbol.name.as_str());
                }
            }
        }
        for entry in &file.supertypes {
            let name = implementations::declared_name(&file.imports, entry);
            if let Some(entries) = self.by_supertype.get_mut(name) {
                entries.retain(|(file, _)| *file as usize != id);
                if entries.is_empty() {
                    self.by_supertype.remove(name);
                }
            }
        }
    }

    /// Every definition named `name`, with its file.
    fn named<'a>(&'a self, name: &str) -> impl Iterator<Item = (&'a IndexedFile, &'a Symbol)> {
        self.by_name
            .get(name)
            .into_iter()
            .flatten()
            .filter_map(|(file, symbol)| {
                let file = self.files.get(*file as usize)?.as_ref()?;
                Some((file, file.symbols.get(*symbol as usize)?))
            })
    }
}

/// The text of a source file, `None` when it cannot be read, is too big or is not UTF-8.
/// The text of `path` and when it was modified, `None` when it is too big or unreadable.
fn read_source(path: &Path) -> Option<(String, Option<SystemTime>)> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_FILE_BYTES {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    Some((text, meta.modified().ok()))
}

/// A file parsed, with the modified time it was read at.
type Parsed = (FileSymbols, Option<SystemTime>);

/// Parses `paths` on up to [`MAX_THREADS`] threads, each taking the next file as it finishes one.
fn parse_all(paths: &[PathBuf]) -> Vec<Option<Parsed>> {
    let threads = std::thread::available_parallelism()
        .map(|count| count.get())
        .unwrap_or(1)
        .clamp(1, MAX_THREADS)
        .min(paths.len().max(1));
    let next = AtomicUsize::new(0);
    let mut results: Vec<Option<Parsed>> = vec![None; paths.len()];
    let parsed: Vec<Vec<(usize, Parsed)>> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|_| {
                scope.spawn(|| {
                    let mut out = Vec::new();
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(path) = paths.get(index) else {
                            break;
                        };
                        let language = Language::detect(path);
                        if let Some((text, modified)) = read_source(path)
                            && let Some(symbols) = parse_source(language, &text)
                        {
                            out.push((index, (symbols, modified)));
                        }
                    }
                    out
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap_or_default())
            .collect()
    });
    for (index, symbols) in parsed.into_iter().flatten() {
        results[index] = Some(symbols);
    }
    results
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    pub(crate) fn java() -> HashSet<Language> {
        HashSet::from([Language::Java])
    }

    pub(crate) fn write(root: &Path, relative: &str, text: &str) -> PathBuf {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        path
    }

    /// `TED_SYMBOLS_BENCH=<folder> cargo test --release -p ted-symbols -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn timing() {
        let Some(root) = std::env::var_os("TED_SYMBOLS_BENCH") else {
            return;
        };
        let root = PathBuf::from(root);
        let started = Instant::now();
        let index = SymbolIndex::build(&ExplorerFilter::new(&root, &[]), &root, java());
        let built = started.elapsed();
        let started = Instant::now();
        let hits = (0..1000).filter(|_| index.has_name("getBean")).count();
        println!(
            "{} files, {} names in {built:.0?}; 1000 lookups in {:.0?} ({hits})",
            index.file_count(),
            index.by_name.len(),
            started.elapsed()
        );
        // The arrows of the gutter (#218), for an interface with many implementations.
        let path = root
            .join("spring-beans/src/main/java/org/springframework/beans/factory/BeanFactory.java");
        if let Ok(text) = std::fs::read_to_string(&path) {
            let started = Instant::now();
            let arrows = index.inheritance(&path, &text).len();
            println!(
                "{arrows} arrows of BeanFactory in {:.0?}",
                started.elapsed()
            );
        }
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        for line in status.lines().filter(|line| line.starts_with("VmHWM")) {
            println!("{line}");
        }
    }

    #[test]
    fn outlines_a_file_and_lists_the_names_of_the_folder() {
        let text = "package a;\nclass Order {\n  int total;\n  void place() {}\n}\n";
        let names: Vec<String> = outline(Language::Java, text)
            .into_iter()
            .map(|symbol| symbol.name)
            .collect();
        assert_eq!(names, ["Order", "total", "place"]);
        assert!(outline(Language::PlainText, "anything").is_empty());

        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "a/Order.java", text);
        write(
            root,
            "b/Other.java",
            "package b;\nclass Other { void place() {} }\n",
        );
        let index = SymbolIndex::build(&ExplorerFilter::new(root, &[]), root, java());
        let mut names = index.names();
        names.sort_unstable();
        assert_eq!(names, ["Order", "Other", "place", "total"]);
        let mut places: Vec<String> = index
            .definitions_named("place")
            .into_iter()
            .map(|target| target.container.unwrap_or_default())
            .collect();
        places.sort();
        assert_eq!(places, ["Order", "Other"]);
    }

    #[test]
    fn follows_the_disk_folder_by_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let filter = ExplorerFilter::new(&root, &[]);
        let order = write(&root, "a/Order.java", "package a;\nclass Order {}\n");
        let gone = write(&root, "a/Gone.java", "package a;\nclass Gone {}\n");
        write(&root, "b/c/Deep.java", "package c;\nclass Deep {}\n");
        let mut index = SymbolIndex::build(&filter, &root, java());
        let folders = index.take_folders();
        assert_eq!(
            folders,
            [
                root.clone(),
                root.join("a"),
                root.join("b"),
                root.join("b/c")
            ]
        );
        let names = |index: &SymbolIndex| {
            let mut names: Vec<String> = index.names().into_iter().map(String::from).collect();
            names.sort();
            names
        };
        assert_eq!(names(&index), ["Deep", "Gone", "Order"]);

        // Nothing changed: nothing to apply.
        assert!(index.scan(&filter, &folders).is_empty());

        // An edit (with another modification time), a new file, a deleted one, a new folder and
        // a deleted folder.
        std::fs::write(&order, "package a;\nclass Renamed {}\n").unwrap();
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&order)
            .unwrap()
            .set_modified(later)
            .unwrap();
        write(&root, "a/Added.java", "package a;\nclass Added {}\n");
        std::fs::remove_file(&gone).unwrap();
        write(&root, "d/e/Fresh.java", "package e;\nclass Fresh {}\n");
        std::fs::remove_dir_all(root.join("b")).unwrap();
        let changes = index.scan(&filter, &[root.clone(), root.join("a")]);
        let new_folders = index.apply(changes);
        assert_eq!(new_folders, [root.join("d"), root.join("d/e")]);
        assert_eq!(names(&index), ["Added", "Fresh", "Renamed"]);
    }

    #[test]
    fn builds_updates_and_removes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            root,
            "src/a/Order.java",
            "package a;\npublic class Order {}\n",
        );
        let service = write(
            root,
            "src/a/OrderService.java",
            "package a;\nclass OrderService { void place() {} }\n",
        );
        write(root, "README.md", "# not indexed\n");
        write(root, "target/Gen.java", "class Gen {}\n");
        write(root, ".gitignore", "target\n");
        let filter = ExplorerFilter::new(root, &[]);
        let mut index = SymbolIndex::build(&filter, root, java());
        assert_eq!(index.file_count(), 2);
        assert!(index.has_name("Order"));
        assert!(index.has_name("place"));
        assert!(!index.has_name("Gen"));

        index.update(
            &service,
            Some("package a;\nclass OrderService { void cancel() {} }\n"),
        );
        assert!(!index.has_name("place"));
        assert!(index.has_name("cancel"));
        assert_eq!(index.file_count(), 2);

        index.update(&service, None);
        assert!(!index.has_name("cancel"));
        assert!(!index.has_name("OrderService"));
        assert_eq!(index.file_count(), 1);
    }

    #[test]
    fn a_language_by_name_is_indexed_and_resolved_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let app = write(
            root,
            "app/main.py",
            "from orders import load\n\ndef load(x):\n    pass\n\nload(1)\n",
        );
        write(root, "orders/__init__.py", "def load(path):\n    pass\n");
        write(root, "web/cart.ts", "export function load(id: string) {}\n");
        write(
            root,
            "src/a/Order.java",
            "package a;\npublic class Order {}\n",
        );
        let languages = HashSet::from([Language::Python, Language::TypeScript]);
        let index = SymbolIndex::build(&ExplorerFilter::new(root, &[]), root, languages);
        assert_eq!(index.file_count(), 3);
        assert!(!index.has_name("Order"));
        let found: Vec<String> = index
            .resolve_by_name(&app, "load")
            .into_iter()
            .map(|target| {
                let relative = target
                    .path
                    .strip_prefix(root)
                    .unwrap()
                    .display()
                    .to_string();
                format!("{relative}:{}", target.line)
            })
            .collect();
        assert_eq!(
            found,
            ["app/main.py:2", "orders/__init__.py:0", "web/cart.ts:0"]
        );
    }
}
