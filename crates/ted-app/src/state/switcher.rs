//! The filter of the workspace switcher (#139): which recent folders and files match what the
//! user typed, and where, for the view to highlight it. No gpui, so it is tested here.
//!
//! A recent matches when the query, ignoring case, is in its name or in the path the row shows
//! (the folder that holds a file, with the home folder as `~`), or else in its full path. The
//! recents that match in the name go first, then those that match only in the path, each group in
//! the recents' own order (the last opened first).

use std::path::{Path, PathBuf};

use super::launch::{display_name, shorten_path};

/// One recent that matches: its index in its list and the char positions to highlight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitcherMatch {
    pub index: usize,
    /// The matched chars of the name.
    pub name: Vec<usize>,
    /// The matched chars of the shown path; empty when the name matched or only the full path did.
    pub path: Vec<usize>,
}

/// The path a recent's row shows under its name: the folder itself, or the folder of a file.
pub fn shown_path(path: &Path, folder: bool, home: Option<&Path>) -> String {
    let location = match folder {
        true => path,
        false => path.parent().unwrap_or(path),
    };
    shorten_path(location, home)
}

/// How many recent folders, and how many recent files, the switcher lists before anything is
/// typed. A filter searches all of them.
pub const SHOWN_UNFILTERED: usize = 5;

/// The recents of `paths` (folders when `folder`) that match `query`, best first. An empty query
/// (or only spaces) keeps the first [`SHOWN_UNFILTERED`], in order, with nothing to highlight.
pub fn filter(
    paths: &[PathBuf],
    folder: bool,
    query: &str,
    home: Option<&Path>,
) -> Vec<SwitcherMatch> {
    let query = query.trim();
    if query.is_empty() {
        return (0..paths.len().min(SHOWN_UNFILTERED))
            .map(|index| SwitcherMatch {
                index,
                name: Vec::new(),
                path: Vec::new(),
            })
            .collect();
    }
    let mut by_name = Vec::new();
    let mut by_path = Vec::new();
    for (index, path) in paths.iter().enumerate() {
        if let Some(name) = find(&display_name(path), query) {
            by_name.push(SwitcherMatch {
                index,
                name,
                path: Vec::new(),
            });
        } else if let Some(shown) = find(&shown_path(path, folder, home), query) {
            by_path.push(SwitcherMatch {
                index,
                name: Vec::new(),
                path: shown,
            });
        } else if find(&path.to_string_lossy(), query).is_some() {
            by_path.push(SwitcherMatch {
                index,
                name: Vec::new(),
                path: Vec::new(),
            });
        }
    }
    by_name.extend(by_path);
    by_name
}

/// The char positions of the first place `needle` is in `text`, ignoring case.
fn find(text: &str, needle: &str) -> Option<Vec<usize>> {
    let fold = |ch: char| ch.to_lowercase().next().unwrap_or(ch);
    let text: Vec<char> = text.chars().map(fold).collect();
    let needle: Vec<char> = needle.chars().map(fold).collect();
    if needle.is_empty() || needle.len() > text.len() {
        return None;
    }
    let start = text
        .windows(needle.len())
        .position(|window| window == needle.as_slice())?;
    Some((start..start + needle.len()).collect())
}

/// The row after `active` among `count` rows (`forward`), or before it, wrapping around. With no
/// active row, the first one going down and the last one going up.
pub fn step(active: Option<usize>, count: usize, forward: bool) -> Option<usize> {
    if count == 0 {
        return None;
    }
    Some(match (active, forward) {
        (None, true) => 0,
        (None, false) => count - 1,
        (Some(row), true) => (row + 1) % count,
        (Some(row), false) => (row + count - 1) % count,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn paths(list: &[&str]) -> Vec<PathBuf> {
        list.iter().map(PathBuf::from).collect()
    }

    fn indices(matches: &[SwitcherMatch]) -> Vec<usize> {
        matches.iter().map(|found| found.index).collect()
    }

    #[test]
    fn an_empty_query_keeps_the_first_recents_in_order() {
        let folders = paths(&["/home/u/dev/ted", "/home/u/dev/telaio"]);
        let all = filter(&folders, true, "  ", None);
        assert_eq!(indices(&all), vec![0, 1]);
        assert!(all.iter().all(|found| found.name.is_empty()));
        // Of ten, the first five; typing searches all ten.
        let many: Vec<PathBuf> = (0..10).map(|n| PathBuf::from(format!("/p/f{n}"))).collect();
        assert_eq!(indices(&filter(&many, true, "", None)), vec![0, 1, 2, 3, 4]);
        assert_eq!(indices(&filter(&many, true, "f9", None)), vec![9]);
    }

    #[test]
    fn name_matches_go_before_path_matches() {
        let home = Path::new("/home/u");
        let folders = paths(&[
            "/home/u/ted/docs",
            "/home/u/dev/postino",
            "/home/u/dev/telaio",
        ]);
        let found = filter(&folders, true, "te", Some(home));
        // telaio by its name, then docs by its path (~/ted/docs); postino not at all.
        assert_eq!(indices(&found), vec![2, 0]);
        assert_eq!(found[0].name, vec![0, 1]);
        assert_eq!(found[1].path, vec![2, 3]);
    }

    #[test]
    fn a_file_matches_by_the_folder_its_row_shows() {
        let home = Path::new("/home/u");
        let files = paths(&["/home/u/.config/ted/settings.toml", "/home/u/notes.md"]);
        let found = filter(&files, false, "TED", Some(home));
        assert_eq!(indices(&found), vec![0]);
        assert_eq!(found[0].path, vec![10, 11, 12]);
    }

    #[test]
    fn the_full_path_matches_without_highlight() {
        let home = Path::new("/home/u");
        let folders = paths(&["/home/u/dev/ted"]);
        let found = filter(&folders, true, "/home/u/dev", Some(home));
        assert_eq!(indices(&found), vec![0]);
        assert!(found[0].path.is_empty() && found[0].name.is_empty());
    }

    #[test]
    fn matching_ignores_case_and_counts_chars() {
        assert_eq!(find("Ñandú.md", "DÚ"), Some(vec![3, 4]));
        assert_eq!(find("abc", "abcd"), None);
        assert_eq!(find("abc", ""), None);
    }

    #[test]
    fn stepping_wraps_around() {
        assert_eq!(step(None, 3, true), Some(0));
        assert_eq!(step(None, 3, false), Some(2));
        assert_eq!(step(Some(2), 3, true), Some(0));
        assert_eq!(step(Some(0), 3, false), Some(2));
        assert_eq!(step(Some(0), 0, true), None);
    }
}
