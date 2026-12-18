//! Plain data behind the Git integration (milestone 0.3.0, ported from Postino): whether git is
//! available, the repository of the open folder with its last status, and the rows of the Git
//! panel. Running git is IO, so `views/git` calls `telaio-git` on the background executor and
//! stores the results here; render only reads them.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use ted_workspace::natural_cmp;
use telaio_git::{Change, DetectError, Entry, Git, Head, Repo, Status};

use crate::state::git_selection::Selection;

/// Whether the git executable could be used, as last detected.
#[derive(Debug, Clone, Default)]
pub enum GitAvailability {
    /// Detection has not finished yet.
    #[default]
    Detecting,
    /// No usable git: not found, too old or failed to run.
    Missing(Arc<DetectError>),
    /// A git that ted can use.
    Ready(Git),
}

impl GitAvailability {
    /// The usable git, if any.
    pub fn git(&self) -> Option<&Git> {
        match self {
            GitAvailability::Ready(git) => Some(git),
            _ => None,
        }
    }
}

/// The WSL distribution `folder` is in, from its Windows path
/// (`\\wsl.localhost\Ubuntu-24.04\...`).
pub fn wsl_distro_of(folder: Option<&Path>) -> Option<String> {
    folder
        .and_then(telaio_git::wsl_location)
        .map(|location| location.distro)
}

/// Whether git must be detected again before discovering the repository of `folder`: with the
/// automatic executable, the git of a folder inside WSL is the git of its distribution
/// (`telaio_git::detect_for`), so opening a folder in another distribution, or moving between WSL
/// and Windows, changes it. Never while a detection is running, it discovers when it ends.
pub fn needs_detection(
    auto: bool,
    detecting: bool,
    detected_for: Option<&str>,
    folder: Option<&Path>,
) -> bool {
    auto && !detecting && wsl_distro_of(folder).as_deref() != detected_for
}

/// The repository of the open folder.
#[derive(Debug, Clone, Default)]
pub enum RepoState {
    /// No folder, no git, or discovery has not finished yet.
    #[default]
    Unknown,
    /// The folder is not inside a git work tree.
    NotARepo,
    /// The folder is inside this repository. `status` is `None` until the first
    /// `git status` finishes.
    Repo {
        /// The repository, with the folder's prefix.
        repo: Repo,
        /// The last status read, shared so a clone is O(1).
        status: Option<Arc<Status>>,
    },
    /// Discovery or status failed. The message is git's own, shown verbatim.
    Error(String),
    /// Git refused the repository because another user owns it (a repository of WSL opened with
    /// Git for Windows). The value is what to add to `safe.directory` to trust it, once the user
    /// agrees.
    Untrusted(String),
}

impl RepoState {
    /// The state for a failed discovery or status: [`RepoState::Untrusted`] when git refused an
    /// unsafe repository, [`RepoState::Error`] otherwise.
    pub fn failed(error: &telaio_git::GitError) -> Self {
        match error.unsafe_directory() {
            Some(directory) => RepoState::Untrusted(directory),
            None => RepoState::Error(error.to_string()),
        }
    }
}

/// The Git state of the window: availability, repository, and what the panel folds.
#[derive(Debug, Clone)]
pub struct GitState {
    /// Whether git can be used.
    pub availability: GitAvailability,
    /// The WSL distribution of the folder the last detection was made for, `None` for a folder
    /// outside WSL or none open. See [`needs_detection`].
    pub detected_for: Option<String>,
    /// The open folder's repository.
    pub repo: RepoState,
    /// The panel's collapsed groups and folders, by [`ChangeRow::key`].
    pub collapsed: HashSet<String>,
    /// Whether the panel lists files without their folders (its "Group by folder" button off),
    /// the default since #156.
    pub flat: bool,
    /// The panel's rows, rebuilt when the status, the tree or a folding changes, never in render.
    pub rows: Arc<Vec<ChangeRow>>,
    /// Each changed file's place in the panel's order, folded folders included, by its path in
    /// the repository: the diff's "File 2 of 4" (#194). Rebuilt with the rows.
    pub file_order: Arc<HashMap<String, usize>>,
    /// The explorer's status letters, by path relative to the open folder ([`explorer_marks`]).
    pub marks: Arc<HashMap<String, char>>,
    /// The folders git ignores whole, as absolute paths: the explorer shows them and everything
    /// in them in orange (#148).
    pub ignored_dirs: Arc<std::collections::HashSet<std::path::PathBuf>>,
    /// What the next commit takes (#151).
    pub selection: crate::state::git_selection::Selection,
    /// The commit box: Amend and what the next commit includes.
    pub commit: crate::state::git_sync::CommitBox,
    /// The command running against the history or the remote, and the last failure.
    pub sync: crate::state::git_sync::SyncState,
    /// The branches and recent checkouts, read when the repository opens and after every
    /// status change, for the branch menu.
    pub branches: Option<Arc<BranchList>>,
}

/// What `git for-each-ref` and the reflog said about the branches.
#[derive(Debug, Clone, Default)]
pub struct BranchList {
    /// Every local and remote branch and tag.
    pub branches: Vec<telaio_git::BranchInfo>,
    /// The local branches checked out last, most recent first.
    pub recent: Vec<String>,
}

impl Default for GitState {
    fn default() -> Self {
        Self {
            availability: GitAvailability::default(),
            detected_for: None,
            repo: RepoState::default(),
            collapsed: HashSet::new(),
            flat: true,
            rows: Arc::default(),
            file_order: Arc::default(),
            marks: Arc::default(),
            ignored_dirs: Arc::default(),
            selection: Default::default(),
            commit: Default::default(),
            sync: Default::default(),
            branches: None,
        }
    }
}

impl GitState {
    /// The repository and its last status, when both are known.
    pub fn status(&self) -> Option<(&Repo, &Arc<Status>)> {
        match &self.repo {
            RepoState::Repo {
                repo,
                status: Some(status),
            } => Some((repo, status)),
            _ => None,
        }
    }

    /// The repository, whether or not its status has been read yet.
    pub fn repo(&self) -> Option<&Repo> {
        match &self.repo {
            RepoState::Repo { repo, .. } => Some(repo),
            _ => None,
        }
    }

    /// The branch for the status bar: its name, the short hash of a detached `HEAD`, or the
    /// name of a branch with no commit yet. `None` before the first status.
    pub fn branch_label(&self) -> Option<String> {
        self.status().map(|(_, status)| match &status.head {
            Head::Branch(name) | Head::Unborn(name) | Head::Detached(name) => name.clone(),
        })
    }

    /// How many files inside the folder have changes: the Git toggle's badge.
    pub fn change_count(&self) -> usize {
        self.status().map_or(0, |(repo, status)| {
            status.split_by_prefix(repo.prefix()).0.len()
        })
    }
}

/// The checkbox of a panel row: what the next commit takes, as in IntelliJ (#151). It is not
/// the git index (see `state::git_selection`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// Every change goes in.
    On,
    /// None does.
    Off,
    /// Some changes go in and some do not.
    Partial,
}

impl Check {
    /// The check of a group of rows: `On` or `Off` when they all agree, `Partial` otherwise.
    fn combine(checks: impl IntoIterator<Item = Check>) -> Check {
        let mut result = None;
        for check in checks {
            result = match (result, check) {
                (None, check) => Some(check),
                (Some(a), b) if a == b => Some(a),
                _ => return Check::Partial,
            };
        }
        result.unwrap_or(Check::Off)
    }
}

/// The two top level groups of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeGroup {
    /// Tracked files with changes, conflicts included.
    Changes,
    /// Files git does not track yet.
    Unversioned,
}

/// What a panel row stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeRowKind {
    /// A group header with its file count.
    Group(ChangeGroup),
    /// A folder, with how many changed files it holds.
    Folder,
    /// A changed file.
    File {
        /// The status letter: `M`, `A`, `D`, `R`, `T`, `U` (untracked) or `!` (conflict).
        letter: char,
        /// Whether the file is deleted in the work tree (drawn struck through).
        deleted: bool,
    },
}

/// One row of the Source Control panel, in display order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangeRow {
    /// A stable key: the group name, or the group and the folder relative path.
    pub key: String,
    /// What the row is.
    pub kind: ChangeRowKind,
    /// Nesting depth, 0 for a group header.
    pub depth: usize,
    /// The text shown: the file or folder name.
    pub label: String,
    /// The folder relative path of a file or folder (`/` separated), empty for a group.
    pub path: String,
    /// How many files the group or folder holds, 0 for a file.
    pub count: usize,
    /// The checkbox.
    pub check: Check,
    /// For a file checked in part: how many of its blocks go in, of how many.
    pub partial: Option<(usize, usize)>,
    /// Whether a group or folder is expanded.
    pub expanded: bool,
    /// The repository relative paths of every file under the row, what staging or discarding it
    /// touches. Never empty.
    pub repo_paths: Vec<String>,
}

/// The rows of the panel for the entries of `status` inside `prefix` (the folder's place in
/// the repository, see [`Repo::prefix`]). Groups and folders in `collapsed` are listed without
/// their children. `flat` lists the files of each group without their folders.
pub fn change_rows(
    status: &Status,
    prefix: &str,
    collapsed: &HashSet<String>,
    flat: bool,
    selection: &Selection,
) -> Vec<ChangeRow> {
    let (entries, _) = status.split_by_prefix(prefix);
    let mut rows = Vec::new();
    for group in [ChangeGroup::Changes, ChangeGroup::Unversioned] {
        let files: Vec<FileInfo> = entries
            .iter()
            .filter(|entry| entry.untracked == (group == ChangeGroup::Unversioned))
            .map(|entry| FileInfo::new(entry, prefix, selection))
            .collect();
        if files.is_empty() {
            continue;
        }
        let key = group_key(group).to_string();
        let expanded = !collapsed.contains(&key);
        rows.push(ChangeRow {
            key: key.clone(),
            kind: ChangeRowKind::Group(group),
            depth: 0,
            label: String::new(),
            path: String::new(),
            count: files.len(),
            check: Check::combine(files.iter().map(|file| file.check)),
            partial: None,
            expanded,
            repo_paths: files.iter().map(|file| file.repo_path.clone()).collect(),
        });
        if expanded {
            let mut tree = FolderNode::default();
            for file in files {
                if flat {
                    tree.files.push(file);
                } else {
                    tree.insert(file);
                }
            }
            tree.push_rows(&key, "", 1, collapsed, &mut rows);
        }
    }
    rows
}

/// What the next commit takes inside `prefix`: the tracked files checked whole or in part, and
/// the unversioned files checked.
pub fn commit_counts(status: &Status, prefix: &str, selection: &Selection) -> CommitCounts {
    let (entries, _) = status.split_by_prefix(prefix);
    let mut counts = CommitCounts::default();
    for entry in entries {
        match (
            entry.untracked,
            selection.check(&entry.path, entry.untracked),
        ) {
            (_, Check::Off) => {}
            (true, _) => counts.new += 1,
            (false, _) => counts.modified += 1,
        }
    }
    counts
}

/// How many files the next commit takes, for the panel's counter ("1 modified, 1 new").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CommitCounts {
    /// Tracked files, whole or in part.
    pub modified: usize,
    /// Unversioned files.
    pub new: usize,
}

impl CommitCounts {
    pub fn total(&self) -> usize {
        self.modified + self.new
    }
}

/// The status letter of every changed file inside `prefix`, and of every folder above one, by
/// path relative to `prefix` (`/` separated), for the explorer. A folder takes the most important
/// letter of the files under it: a conflict, then a deletion, a change, a rename, an addition and
/// an untracked file.
pub fn explorer_marks(status: &Status, prefix: &str) -> HashMap<String, char> {
    let (entries, _) = status.split_by_prefix(prefix);
    let mut marks = HashMap::new();
    for entry in entries {
        // Only the letter is used: the checks do not matter here.
        let file = FileInfo::new(entry, prefix, &Selection::default());
        let letter = file.letter;
        let mut path = file.path.as_str();
        marks.insert(path.to_string(), letter);
        while let Some((parent, _)) = path.rsplit_once('/') {
            let mark = marks.entry(parent.to_string()).or_insert(letter);
            if rank(letter) > rank(*mark) {
                *mark = letter;
            }
            path = parent;
        }
    }
    marks
}

/// How much a folder's mark matters: the higher, the more it wins over its siblings.
fn rank(letter: char) -> u8 {
    match letter {
        '!' => 5,
        'D' => 4,
        'M' | 'T' => 3,
        'R' => 2,
        'A' => 1,
        _ => 0,
    }
}

fn group_key(group: ChangeGroup) -> &'static str {
    match group {
        ChangeGroup::Changes => "changes",
        ChangeGroup::Unversioned => "unversioned",
    }
}

/// A changed file, ready to be placed in the tree.
struct FileInfo {
    /// Workspace relative path.
    path: String,
    repo_path: String,
    check: Check,
    partial: Option<(usize, usize)>,
    letter: char,
    deleted: bool,
}

impl FileInfo {
    fn new(entry: &Entry, prefix: &str, selection: &Selection) -> Self {
        let path = if prefix.is_empty() {
            entry.path.clone()
        } else {
            entry.path[prefix.len()..]
                .trim_start_matches('/')
                .to_string()
        };
        let check = selection.check(&entry.path, entry.untracked);
        let partial = selection.partial_counts(&entry.path);
        let change = if entry.worktree != Change::Unmodified {
            entry.worktree
        } else {
            entry.index
        };
        let letter = if entry.conflicted {
            '!'
        } else if entry.untracked {
            'U'
        } else {
            match change {
                Change::Added | Change::Copied => 'A',
                Change::Deleted => 'D',
                Change::Renamed => 'R',
                Change::TypeChanged => 'T',
                Change::Modified | Change::Unmodified => 'M',
            }
        };
        FileInfo {
            path,
            repo_path: entry.path.clone(),
            check,
            partial,
            letter,
            deleted: change == Change::Deleted,
        }
    }
}

/// A folder of the panel tree while it is being built.
#[derive(Default)]
struct FolderNode {
    folders: BTreeMap<String, FolderNode>,
    files: Vec<FileInfo>,
}

impl FolderNode {
    fn insert(&mut self, file: FileInfo) {
        let parts: Vec<String> = file.path.split('/').map(str::to_string).collect();
        let mut node = self;
        for part in &parts[..parts.len().saturating_sub(1)] {
            node = node.folders.entry(part.clone()).or_default();
        }
        node.files.push(file);
    }

    fn files_recursive(&self) -> Vec<&FileInfo> {
        let mut out: Vec<&FileInfo> = self.files.iter().collect();
        for folder in self.folders.values() {
            out.extend(folder.files_recursive());
        }
        out
    }

    fn push_rows(
        &self,
        group_key: &str,
        parent: &str,
        depth: usize,
        collapsed: &HashSet<String>,
        rows: &mut Vec<ChangeRow>,
    ) {
        let mut folders: Vec<(&String, &FolderNode)> = self.folders.iter().collect();
        folders.sort_by(|a, b| name_order(a.0, b.0));
        for (name, folder) in folders {
            let path = join(parent, name);
            let key = format!("{group_key}:{path}");
            let expanded = !collapsed.contains(&key);
            let files = folder.files_recursive();
            rows.push(ChangeRow {
                key: key.clone(),
                kind: ChangeRowKind::Folder,
                depth,
                label: name.clone(),
                path: path.clone(),
                count: files.len(),
                check: Check::combine(files.iter().map(|file| file.check)),
                partial: None,
                expanded,
                repo_paths: files.iter().map(|file| file.repo_path.clone()).collect(),
            });
            if expanded {
                folder.push_rows(group_key, &path, depth + 1, collapsed, rows);
            }
        }
        // By name, then by folder: a flat list is alphabetical by what it shows (#156).
        let mut files: Vec<&FileInfo> = self.files.iter().collect();
        files.sort_by(|a, b| {
            let (a_name, b_name) = (file_name(&a.path), file_name(&b.path));
            natural_cmp(&a_name.to_lowercase(), &b_name.to_lowercase())
                .then_with(|| name_order(&a.path, &b.path))
        });
        for file in files {
            let label = file_name(&file.path).to_string();
            rows.push(ChangeRow {
                key: format!("{group_key}:{}", file.path),
                kind: ChangeRowKind::File {
                    letter: file.letter,
                    deleted: file.deleted,
                },
                depth,
                label,
                path: file.path.clone(),
                count: 0,
                check: file.check,
                partial: file.partial,
                expanded: false,
                repo_paths: vec![file.repo_path.clone()],
            });
        }
    }
}

/// The last component of a `/` separated path.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_string()
    } else {
        format!("{parent}/{name}")
    }
}

/// The explorer's order: case insensitive and natural (`file2` before `file10`).
fn name_order(a: &str, b: &str) -> Ordering {
    natural_cmp(&a.to_lowercase(), &b.to_lowercase()).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn entry(path: &str, index: Change, worktree: Change) -> Entry {
        Entry {
            path: path.to_string(),
            orig_path: None,
            index,
            worktree,
            conflicted: false,
            untracked: false,
        }
    }

    fn untracked(path: &str) -> Entry {
        Entry {
            untracked: true,
            ..entry(path, Change::Unmodified, Change::Added)
        }
    }

    fn status(entries: Vec<Entry>) -> Status {
        Status {
            head: Head::Branch("main".to_string()),
            head_oid: Some("a41c9e2".to_string()),
            upstream: None,
            ahead: 0,
            behind: 0,
            entries,
        }
    }

    fn summary(rows: &[ChangeRow]) -> Vec<String> {
        rows.iter()
            .map(|row| {
                let check = match row.check {
                    Check::On => "x",
                    Check::Off => " ",
                    Check::Partial => "-",
                };
                let name = match &row.kind {
                    ChangeRowKind::Group(group) => format!("{}({})", group_key(*group), row.count),
                    ChangeRowKind::Folder => format!("{}/ ({})", row.label, row.count),
                    ChangeRowKind::File { letter, .. } => format!("{} {letter}", row.label),
                };
                format!("{}[{check}] {name}", "  ".repeat(row.depth))
            })
            .collect()
    }

    #[test]
    fn builds_the_tree_with_groups_folders_and_checks() {
        let status = status(vec![
            entry("auth/login.txt", Change::Modified, Change::Unmodified),
            entry("auth/refresh.txt", Change::Added, Change::Unmodified),
            entry("users/create.txt", Change::Modified, Change::Unmodified),
            entry("users/list.txt", Change::Unmodified, Change::Modified),
            entry("health.txt", Change::Unmodified, Change::Deleted),
            untracked("users/delete.txt"),
        ]);
        let rows = change_rows(&status, "", &HashSet::new(), false, &Selection::default());
        assert_eq!(
            summary(&rows),
            vec![
                "[x] changes(5)",
                "  [x] auth/ (2)",
                "    [x] login.txt M",
                "    [x] refresh.txt A",
                "  [x] users/ (2)",
                "    [x] create.txt M",
                "    [x] list.txt M",
                "  [x] health.txt D",
                "[ ] unversioned(1)",
                "  [ ] users/ (1)",
                "    [ ] delete.txt U",
            ]
        );
        assert_eq!(rows[0].repo_paths.len(), 5);
        assert!(matches!(
            rows[7].kind,
            ChangeRowKind::File { deleted: true, .. }
        ));
    }

    #[test]
    fn the_checks_are_the_selection_not_the_index() {
        let status = status(vec![
            entry("a.txt", Change::Modified, Change::Modified),
            entry("b.txt", Change::Modified, Change::Unmodified),
            untracked("c.txt"),
        ]);
        let mut selection = Selection::default();
        selection.set_block("a.txt", false, &[1, 2, 3], 0, false);
        selection.set_whole(&["b.txt".to_string()], false);
        let rows = change_rows(&status, "", &HashSet::new(), false, &selection);
        assert_eq!(rows[1].check, Check::Partial);
        assert_eq!(rows[1].partial, Some((2, 3)));
        assert_eq!(rows[2].check, Check::Off);
        assert_eq!(rows[0].check, Check::Partial);
        assert_eq!(
            commit_counts(&status, "", &selection),
            CommitCounts {
                modified: 1,
                new: 0
            }
        );
        selection.set_whole(&["c.txt".to_string()], true);
        assert_eq!(commit_counts(&status, "", &selection).total(), 2);
    }

    #[test]
    fn only_lists_the_folder() {
        let status = status(vec![
            entry("api/auth/login.txt", Change::Modified, Change::Unmodified),
            entry("src/main.rs", Change::Modified, Change::Unmodified),
            entry("README.md", Change::Unmodified, Change::Modified),
        ]);
        let rows = change_rows(
            &status,
            "api",
            &HashSet::new(),
            false,
            &Selection::default(),
        );
        assert_eq!(
            summary(&rows),
            vec!["[x] changes(1)", "  [x] auth/ (1)", "    [x] login.txt M"]
        );
        assert_eq!(rows[2].path, "auth/login.txt");
        assert_eq!(rows[2].repo_paths, vec!["api/auth/login.txt"]);
    }

    #[test]
    fn collapsed_groups_and_folders_hide_their_children() {
        let status = status(vec![
            entry("auth/login.txt", Change::Modified, Change::Unmodified),
            untracked("new.txt"),
        ]);
        let collapsed: HashSet<String> = ["changes:auth".to_string(), "unversioned".to_string()]
            .into_iter()
            .collect();
        let rows = change_rows(&status, "", &collapsed, false, &Selection::default());
        assert_eq!(
            summary(&rows),
            vec!["[x] changes(1)", "  [x] auth/ (1)", "[ ] unversioned(1)"]
        );
        assert!(!rows[1].expanded);
    }

    #[test]
    fn flat_lists_files_without_folders() {
        let status = status(vec![
            entry("b/x.txt", Change::Modified, Change::Unmodified),
            entry("a/y.txt", Change::Unmodified, Change::Modified),
        ]);
        let rows = change_rows(&status, "", &HashSet::new(), true, &Selection::default());
        assert_eq!(
            summary(&rows),
            vec!["[x] changes(2)", "  [x] x.txt M", "  [x] y.txt M"]
        );
    }

    #[test]
    fn flat_sorts_by_name_then_folder() {
        let status = status(vec![
            entry("b/Main.rs", Change::Unmodified, Change::Modified),
            entry("a/main.rs", Change::Unmodified, Change::Modified),
            entry("z/build.rs", Change::Unmodified, Change::Modified),
            entry("lib.rs", Change::Unmodified, Change::Modified),
        ]);
        let rows = change_rows(&status, "", &HashSet::new(), true, &Selection::default());
        let paths: Vec<&str> = rows[1..].iter().map(|row| row.path.as_str()).collect();
        assert_eq!(
            paths,
            vec!["z/build.rs", "lib.rs", "a/main.rs", "b/Main.rs"]
        );
    }

    #[test]
    fn the_panel_starts_flat() {
        assert!(GitState::default().flat);
    }

    #[test]
    fn conflicts_are_marked() {
        let status = status(vec![Entry {
            conflicted: true,
            ..entry("a.txt", Change::Modified, Change::Modified)
        }]);
        let rows = change_rows(&status, "", &HashSet::new(), false, &Selection::default());
        assert!(matches!(
            rows[1].kind,
            ChangeRowKind::File { letter: '!', .. }
        ));
    }

    #[test]
    fn explorer_marks_files_and_their_folders() {
        let status = status(vec![
            entry("api/src/a.txt", Change::Unmodified, Change::Modified),
            entry("api/src/b.txt", Change::Added, Change::Unmodified),
            untracked("api/new.txt"),
            entry("api/gone.txt", Change::Unmodified, Change::Deleted),
            entry("other/c.txt", Change::Unmodified, Change::Modified),
        ]);
        let marks = explorer_marks(&status, "api");
        assert_eq!(marks.get("src/a.txt"), Some(&'M'));
        assert_eq!(marks.get("src/b.txt"), Some(&'A'));
        assert_eq!(marks.get("new.txt"), Some(&'U'));
        assert_eq!(marks.get("gone.txt"), Some(&'D'));
        // The folder takes the modification over the addition.
        assert_eq!(marks.get("src"), Some(&'M'));
        assert_eq!(marks.len(), 5);
    }

    #[test]
    fn folders_sort_naturally() {
        let status = status(vec![
            entry("v10/a.txt", Change::Unmodified, Change::Modified),
            entry("v2/a.txt", Change::Unmodified, Change::Modified),
        ]);
        let rows = change_rows(&status, "", &HashSet::new(), false, &Selection::default());
        assert_eq!(rows[1].label, "v2");
        assert_eq!(rows[3].label, "v10");
    }

    #[test]
    fn a_folder_in_another_wsl_distribution_detects_git_again() {
        let ubuntu = Path::new(r"\\wsl.localhost\Ubuntu-24.04\home\me\api");
        let windows = Path::new(r"C:\work\api");
        assert_eq!(wsl_distro_of(Some(ubuntu)).as_deref(), Some("Ubuntu-24.04"));
        assert_eq!(wsl_distro_of(Some(windows)), None);
        assert_eq!(wsl_distro_of(None), None);

        // Detected without a folder (at startup), then a WSL one opens.
        assert!(needs_detection(true, false, None, Some(ubuntu)));
        // Already detected for it, or a folder outside WSL as before.
        assert!(!needs_detection(
            true,
            false,
            Some("Ubuntu-24.04"),
            Some(ubuntu)
        ));
        assert!(!needs_detection(true, false, None, Some(windows)));
        assert!(!needs_detection(true, false, None, None));
        // From WSL back to Windows, or to another distribution.
        assert!(needs_detection(
            true,
            false,
            Some("Ubuntu-24.04"),
            Some(windows)
        ));
        assert!(needs_detection(true, false, Some("Debian"), Some(ubuntu)));
        // A detection running discovers when it ends, and a chosen executable never changes.
        assert!(!needs_detection(true, true, None, Some(ubuntu)));
        assert!(!needs_detection(false, false, None, Some(ubuntu)));
    }
}
