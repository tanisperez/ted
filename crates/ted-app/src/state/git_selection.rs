//! What the next commit takes, as in IntelliJ (#151): a check per changed file and, in the
//! comparer, per block of changes. The checks are not the git index: committing builds an index
//! of its own from `HEAD` with what is checked (`telaio_git::Repo::commit_selection`), and the
//! rest stays as local changes.
//!
//! A file is checked whole, not at all, or in part. A file checked in part keeps the keys of its
//! chosen blocks (`telaio_diff::state::block_key`), so a block keeps its check while other lines
//! change; a block that appears later starts checked only in a file checked whole. A file nobody
//! touched follows the default: tracked files checked, unversioned ones not.

use std::collections::{HashMap, HashSet};

use super::git::Check;

/// How much of one file the next commit takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileChoice {
    /// Every change.
    All,
    /// None of them.
    Nothing,
    /// The blocks with these keys, `chosen` of `total` when the comparer last counted them.
    Some {
        keys: HashSet<u64>,
        chosen: usize,
        total: usize,
    },
}

/// The checks of the changed files, by repository relative path. Kept per workspace while ted
/// runs.
#[derive(Debug, Clone, Default)]
pub struct Selection {
    files: HashMap<String, FileChoice>,
}

impl Selection {
    /// What the next commit takes of `path`.
    pub fn choice(&self, path: &str, untracked: bool) -> FileChoice {
        match self.files.get(path) {
            Some(choice) => choice.clone(),
            None if untracked => FileChoice::Nothing,
            None => FileChoice::All,
        }
    }

    /// The panel's check of `path`.
    pub fn check(&self, path: &str, untracked: bool) -> Check {
        match self.choice(path, untracked) {
            FileChoice::All => Check::On,
            FileChoice::Nothing => Check::Off,
            FileChoice::Some { .. } => Check::Partial,
        }
    }

    /// "2 of 3" for a file checked in part.
    pub fn partial_counts(&self, path: &str) -> Option<(usize, usize)> {
        match self.files.get(path) {
            Some(FileChoice::Some { chosen, total, .. }) => Some((*chosen, *total)),
            _ => None,
        }
    }

    /// Checks `paths` whole, or unchecks them.
    pub fn set_whole<'a>(&mut self, paths: impl IntoIterator<Item = &'a String>, on: bool) {
        for path in paths {
            let choice = if on {
                FileChoice::All
            } else {
                FileChoice::Nothing
            };
            self.files.insert(path.clone(), choice);
        }
    }

    /// The check of each block of `path`, whose blocks have `keys` now. Also counts them for the
    /// panel and forgets the keys of blocks that are gone.
    pub fn block_checks(&mut self, path: &str, untracked: bool, keys: &[u64]) -> Vec<bool> {
        match self.files.get_mut(path) {
            Some(FileChoice::Some {
                keys: chosen_keys,
                chosen,
                total,
            }) => {
                let present: HashSet<u64> = keys.iter().copied().collect();
                chosen_keys.retain(|key| present.contains(key));
                let checks: Vec<bool> = keys.iter().map(|key| chosen_keys.contains(key)).collect();
                *chosen = checks.iter().filter(|on| **on).count();
                *total = keys.len();
                checks
            }
            Some(FileChoice::All) => vec![true; keys.len()],
            Some(FileChoice::Nothing) => vec![false; keys.len()],
            None => vec![!untracked; keys.len()],
        }
    }

    /// Checks or unchecks block `block` of `path`, whose blocks have `keys`. A file with every
    /// block checked becomes checked whole, and with none, unchecked.
    pub fn set_block(&mut self, path: &str, untracked: bool, keys: &[u64], block: usize, on: bool) {
        let Some(&key) = keys.get(block) else {
            return;
        };
        let mut chosen: HashSet<u64> = match self.choice(path, untracked) {
            FileChoice::All => keys.iter().copied().collect(),
            FileChoice::Nothing => HashSet::new(),
            FileChoice::Some { keys, .. } => keys,
        };
        if on {
            chosen.insert(key);
        } else {
            chosen.remove(&key);
        }
        let count = keys.iter().filter(|key| chosen.contains(key)).count();
        let choice = if count == keys.len() {
            FileChoice::All
        } else if count == 0 {
            FileChoice::Nothing
        } else {
            FileChoice::Some {
                keys: chosen,
                chosen: count,
                total: keys.len(),
            }
        };
        self.files.insert(path.to_string(), choice);
    }

    /// Forgets the files that are no longer changed, so a new change to them starts with the
    /// default.
    pub fn retain_changed(&mut self, changed: &HashSet<&str>) {
        self.files.retain(|path, _| changed.contains(path.as_str()));
    }

    /// After a commit: what did not go in stays unchecked. A file checked in part keeps only its
    /// unchecked blocks, so it becomes unchecked.
    pub fn after_commit(&mut self) {
        for choice in self.files.values_mut() {
            if matches!(choice, FileChoice::Some { .. }) {
                *choice = FileChoice::Nothing;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn tracked_files_start_checked_and_unversioned_ones_do_not() {
        let selection = Selection::default();
        assert_eq!(selection.check("a.rs", false), Check::On);
        assert_eq!(selection.check("new.rs", true), Check::Off);
    }

    #[test]
    fn unchecking_a_block_makes_the_file_partial_and_new_blocks_start_unchecked() {
        let mut selection = Selection::default();
        let keys = [1, 2, 3];
        assert_eq!(selection.block_checks("a", false, &keys), vec![true; 3]);
        selection.set_block("a", false, &keys, 1, false);
        assert_eq!(selection.check("a", false), Check::Partial);
        assert_eq!(selection.partial_counts("a"), Some((2, 3)));
        // A new block (4) and block 3 gone: the new one is unchecked.
        assert_eq!(
            selection.block_checks("a", false, &[1, 2, 4]),
            vec![true, false, false]
        );
        assert_eq!(selection.partial_counts("a"), Some((1, 3)));
        // Checking every block makes the file whole again.
        selection.set_block("a", false, &[1, 2, 4], 1, true);
        selection.set_block("a", false, &[1, 2, 4], 2, true);
        assert_eq!(selection.choice("a", false), FileChoice::All);
        // And unchecking every block, nothing.
        for block in 0..3 {
            selection.set_block("a", false, &[1, 2, 4], block, false);
        }
        assert_eq!(selection.choice("a", false), FileChoice::Nothing);
    }

    #[test]
    fn a_whole_file_takes_new_blocks_and_an_unchecked_one_does_not() {
        let mut selection = Selection::default();
        selection.set_whole(&["a".to_string()], true);
        selection.set_whole(&["b".to_string()], false);
        assert_eq!(
            selection.block_checks("a", false, &[7, 8]),
            vec![true, true]
        );
        assert_eq!(selection.block_checks("b", false, &[7]), vec![false]);
    }

    #[test]
    fn after_a_commit_what_stayed_out_stays_unchecked() {
        let mut selection = Selection::default();
        selection.set_block("a", false, &[1, 2], 0, false);
        selection.set_whole(&["b".to_string()], false);
        selection.after_commit();
        assert_eq!(selection.check("a", false), Check::Off);
        assert_eq!(selection.check("b", false), Check::Off);
        // A file that is no longer changed goes back to the default.
        selection.retain_changed(&HashSet::from(["b"]));
        assert_eq!(selection.check("a", false), Check::On);
        assert_eq!(selection.check("b", false), Check::Off);
    }
}
