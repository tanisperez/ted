//! Plain data behind the global search (`Ctrl+K`, the title bar's search box): the actions it
//! lists, and the fuzzy matching (telaio-ui's `command_palette::fuzzy`) that filters and ranks the
//! folder's files and the actions as the user types. `views/search.rs` renders it; this module only holds the data and the
//! matching, so both are unit tested without a window.
//!
//! Ranking the files of a big folder is the expensive part: [`rank_paths`] makes no allocation
//! per path (two reused buffers) and keeps only the best [`MAX_FILE_RESULTS`], and the view runs
//! it on the background executor.

use std::path::{Path, PathBuf};

use rust_i18n::t;
use ted_symbols::{SymbolIndex, Target};
use telaio_syntax::SymbolKind;

/// How many files the search shows at most: the best ones. Rendering more is wasted work, no one
/// scrolls through thousands of results.
pub const MAX_FILE_RESULTS: usize = 50;

/// An app action reachable from the search.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionId {
    NewFile,
    NewWindow,
    OpenFile,
    OpenFolder,
    Save,
    CloseTab,
    OpenSettings,
    OpenShortcuts,
    ShowWhatsNew,
    CheckForUpdates,
    ToggleExplorer,
    ToggleGit,
    Find,
    Replace,
    GoToLine,
    ToggleWrap,
    FoldBlock,
    UnfoldBlock,
    ChangeLanguage,
    CycleMarkdownView,
    OpenMarkdownPreview,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    CopyPath,
    Reveal,
    /// Show in explorer (`Alt+F1`, #181).
    RevealInExplorer,
    OpenSwitcher,
    /// `@` in the search: the symbols of the open file (#174).
    FileSymbols,
    /// `#` in the search: the symbols of the open folder (#174).
    FolderSymbols,
    /// Go to implementations (#217).
    Implementations,
    /// Format the file (#120).
    FormatFile,
    // Git (#211).
    GitPull,
    GitPush,
    GitFetch,
    GitCommit,
    GitSwitchBranch,
    NewBranch,
    GitHistory,
}

/// What is open, which decides the actions listed: one that would do nothing is left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Context {
    /// A folder is open (folder mode): the panel toggles.
    pub folder: bool,
    /// A document is shown: Save and Close.
    pub document: bool,
    /// The document shown is in an editor: Find, Go to line, Wrap and its language.
    pub editor: bool,
    /// The document shown is Markdown: its views and the preview tab.
    pub markdown: bool,
    /// This copy has the in-app updater: Check for updates (#99).
    pub updates: bool,
    /// Git is on (#170): the Git panel toggle.
    pub git: bool,
    /// The folder is in a Git repository: its commands (#211).
    pub repository: bool,
    /// Format the file is on (#120).
    pub format: bool,
    /// Go to definition is on: Go to implementations (#217).
    pub definitions: bool,
}

impl ActionId {
    /// The actions available in `context`, in the order the search lists them.
    pub fn available(context: Context) -> Vec<ActionId> {
        use ActionId::*;
        let mut actions = vec![NewFile, NewWindow, OpenFile, OpenFolder, OpenSwitcher];
        if context.document {
            actions.extend([Save, CloseTab]);
        }
        if context.editor {
            actions.extend([
                Find,
                Replace,
                GoToLine,
                ToggleWrap,
                FoldBlock,
                UnfoldBlock,
                ChangeLanguage,
                FileSymbols,
            ]);
            if context.definitions {
                actions.push(Implementations);
            }
            if context.format {
                actions.push(FormatFile);
            }
        }
        if context.markdown {
            actions.extend([CycleMarkdownView, OpenMarkdownPreview]);
        }
        if context.folder {
            actions.extend([FolderSymbols, ToggleExplorer]);
            if context.document {
                actions.push(RevealInExplorer);
            }
            if context.git {
                actions.push(ToggleGit);
            }
            if context.repository {
                actions.extend([
                    GitPull,
                    GitPush,
                    GitFetch,
                    GitCommit,
                    GitSwitchBranch,
                    NewBranch,
                    GitHistory,
                ]);
            }
        }
        if context.folder || context.document {
            actions.extend([CopyPath, Reveal]);
        }
        actions.extend([
            ZoomIn,
            ZoomOut,
            ZoomReset,
            OpenSettings,
            OpenShortcuts,
            ShowWhatsNew,
        ]);
        if context.updates {
            actions.push(CheckForUpdates);
        }
        actions
    }

    /// The translated label.
    pub fn label(self) -> String {
        use ActionId::*;
        let key = match self {
            NewFile => "search.action.new_file",
            NewWindow => "search.action.new_window",
            OpenFile => "search.action.open_file",
            OpenFolder => "search.action.open_folder",
            Save => "search.action.save",
            CloseTab => "search.action.close_tab",
            OpenSettings => "search.action.settings",
            OpenShortcuts => "search.action.shortcuts",
            ShowWhatsNew => "whats_new.show",
            CheckForUpdates => "update.check_for_updates",
            ToggleExplorer => "search.action.toggle_explorer",
            ToggleGit => "search.action.toggle_git",
            Find => "search.action.find",
            Replace => "search.action.replace",
            GoToLine => "search.action.goto",
            ToggleWrap => "search.action.toggle_wrap",
            FoldBlock => "search.action.fold",
            UnfoldBlock => "search.action.unfold",
            ChangeLanguage => "search.action.change_language",
            CycleMarkdownView => "search.action.markdown_view",
            OpenMarkdownPreview => "search.action.markdown_preview_tab",
            ZoomIn => "search.action.zoom_in",
            ZoomOut => "search.action.zoom_out",
            ZoomReset => "search.action.zoom_reset",
            CopyPath => "search.action.copy_path",
            Reveal => "search.action.reveal",
            RevealInExplorer => "search.action.reveal_in_explorer",
            OpenSwitcher => "search.action.switcher",
            FileSymbols => "search.action.file_symbols",
            FolderSymbols => "search.action.folder_symbols",
            Implementations => "implementations.menu",
            FormatFile => "search.action.format_file",
            GitPull => "search.action.git_pull",
            GitPush => "search.action.git_push",
            GitFetch => "search.action.git_fetch",
            GitCommit => "search.action.git_commit",
            GitSwitchBranch => "search.action.git_switch_branch",
            NewBranch => "search.action.git_new_branch",
            GitHistory => "search.action.git_history",
        };
        t!(key).into_owned()
    }
}

pub use telaio_ui::components::command_palette::fuzzy::{
    Match, normalize_query, rank_labels, rank_paths,
};

/// What the search looks for, from the first character of the query (#174).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Files and actions.
    Everything,
    /// `@`: the symbols of the open file.
    FileSymbols,
    /// `#`: the symbols of the open folder, from the index of go to definition.
    FolderSymbols,
}

/// The mode of `query` and the query without its `@` or `#`.
pub fn mode(query: &str) -> (Mode, &str) {
    if let Some(rest) = query.strip_prefix('@') {
        (Mode::FileSymbols, rest)
    } else if let Some(rest) = query.strip_prefix('#') {
        (Mode::FolderSymbols, rest)
    } else {
        (Mode::Everything, query)
    }
}

/// The letter of a symbol's kind in the search: `C` a type, `M` a method or a function, `F` a
/// field or a constant (design `ted 1.5.0`).
pub fn kind_letter(kind: SymbolKind) -> char {
    match kind {
        SymbolKind::Method | SymbolKind::Constructor | SymbolKind::Function | SymbolKind::Macro => {
            'M'
        }
        SymbolKind::Field | SymbolKind::Constant => 'F',
        // Maven and GitLab CI (#177, #178).
        SymbolKind::Dependency => 'D',
        SymbolKind::Plugin => 'P',
        SymbolKind::Variable => 'V',
        SymbolKind::Stage => 'S',
        SymbolKind::Job => 'J',
        SymbolKind::Template => '&',
        _ => 'C',
    }
}

/// How many symbols of the folder the search shows at most.
pub const MAX_SYMBOL_RESULTS: usize = 50;

/// A symbol of the folder found by `#`: its definition, the match's score and the matched char
/// indices of its name.
#[derive(Debug, Clone)]
pub struct SymbolHit {
    pub target: Target,
    pub score: i32,
    pub positions: Vec<usize>,
}

/// Ranks the names of the folder's definitions against `query` and lists their definitions,
/// best first, at most `limit`. Among equal scores the shorter name goes first, and for one
/// name the definition in the open file, then those in the recent files, newest first (design
/// `ted 1.5.0`). Blocking: the view runs it in the background.
pub fn rank_symbols(
    query: &str,
    index: &SymbolIndex,
    open: Option<&Path>,
    recents: &[PathBuf],
    limit: usize,
) -> Vec<SymbolHit> {
    let names = index.names();
    // Each hit with the length of its name: the shorter wins a tie, as with the files.
    let mut hits: Vec<(SymbolHit, usize)> = Vec::new();
    for found in rank_paths(query, names.iter().copied(), limit) {
        let name = names[found.index];
        for target in index.definitions_named(name) {
            let hit = SymbolHit {
                target,
                score: found.score,
                positions: found.positions.clone(),
            };
            hits.push((hit, name.len()));
        }
    }
    let preference = |path: &Path| -> usize {
        if open == Some(path) {
            return 0;
        }
        recents
            .iter()
            .position(|recent| recent == path)
            .map_or(usize::MAX, |at| at + 1)
    };
    hits.sort_by(|(a, a_len), (b, b_len)| {
        b.score
            .cmp(&a.score)
            .then(a_len.cmp(b_len))
            .then_with(|| preference(&a.target.path).cmp(&preference(&b.target.path)))
            .then_with(|| a.target.path.cmp(&b.target.path))
            .then_with(|| a.target.line.cmp(&b.target.line))
    });
    hits.truncate(limit);
    hits.into_iter().map(|(hit, _)| hit).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn actions_follow_what_is_open() {
        let empty = ActionId::available(Context::default());
        assert!(empty.contains(&ActionId::OpenFolder));
        assert!(!empty.contains(&ActionId::Save));
        assert!(!empty.contains(&ActionId::ToggleGit));
        assert!(!empty.contains(&ActionId::CopyPath));
        let all = ActionId::available(Context {
            folder: true,
            document: true,
            editor: true,
            markdown: true,
            updates: true,
            git: true,
            repository: true,
            format: true,
            definitions: true,
        });
        assert_eq!(all.len(), 39);
    }

    #[test]
    fn every_action_has_a_label_in_both_languages() {
        let all = ActionId::available(Context {
            folder: true,
            document: true,
            editor: true,
            markdown: true,
            updates: true,
            git: true,
            repository: true,
            format: true,
            definitions: true,
        });
        for action in all {
            let label = action.label();
            assert!(!label.starts_with("search."), "{label}");
        }
        assert_eq!(t!("search.action.new_file", locale = "es"), "Nuevo archivo");
    }

    #[test]
    fn the_git_commands_are_found_by_name_in_a_repository() {
        let context = Context {
            folder: true,
            git: true,
            ..Context::default()
        };
        assert!(!ActionId::available(context).contains(&ActionId::GitPull));
        let actions = ActionId::available(Context {
            repository: true,
            ..context
        });
        let labels: Vec<String> = actions.iter().map(|action| action.label()).collect();
        let best = |query: &str| actions[rank_labels(query, &labels)[0].index];
        assert_eq!(best("git pull"), ActionId::GitPull);
        assert_eq!(best("pull"), ActionId::GitPull);
        assert_eq!(best("git push"), ActionId::GitPush);
        assert_eq!(best("commit"), ActionId::GitCommit);
    }

    #[test]
    fn the_first_character_picks_the_mode() {
        assert_eq!(mode("@pla"), (Mode::FileSymbols, "pla"));
        assert_eq!(mode("#save"), (Mode::FolderSymbols, "save"));
        assert_eq!(mode("main"), (Mode::Everything, "main"));
        assert_eq!(mode(" @x"), (Mode::Everything, " @x"));
        assert_eq!(kind_letter(SymbolKind::Interface), 'C');
        assert_eq!(kind_letter(SymbolKind::Function), 'M');
        assert_eq!(kind_letter(SymbolKind::Constant), 'F');
    }

    #[test]
    #[allow(clippy::unwrap_used)]
    fn folder_symbols_prefer_the_open_file_then_the_recent_ones() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |name: &str, text: &str| {
            let path = root.join(name);
            std::fs::write(&path, text).unwrap();
            path
        };
        let a = write("A.java", "class A { void save() {} }\n");
        let b = write("B.java", "class B { void save() {} void saveAll() {} }\n");
        let c = write("C.java", "class C { void save() {} }\n");
        let filter = ted_workspace::ExplorerFilter::new(root, &[]);
        let languages = std::collections::HashSet::from([telaio_syntax::Language::Java]);
        let index = SymbolIndex::build(&filter, root, languages);
        let hits = rank_symbols("save", &index, Some(&c), &[b.clone(), a.clone()], 10);
        let found: Vec<(String, PathBuf)> = hits
            .into_iter()
            .map(|hit| (hit.target.signature, hit.target.path))
            .collect();
        assert_eq!(
            found,
            [
                ("save()".to_string(), c),
                ("save()".to_string(), b.clone()),
                ("save()".to_string(), a),
                ("saveAll()".to_string(), b),
            ]
        );
    }
}
