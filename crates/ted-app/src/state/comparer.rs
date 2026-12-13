//! The side by side comparer of the diff tab (#144): the blocks of lines that differ between the
//! index (left, what the next commit takes) and the text being edited (right), the changed words
//! of a modified block, how a scroll position on one side maps to the other, the text after
//! reverting a block, and the patch that stages one.
//! Plain Rust, no gpui, so it is tested here.
//!
//! The diff is computed in memory with `similar` (the version gpui-component already builds), not
//! with git, because the right side changes with every keystroke before it is saved.

use std::ops::Range;

use similar::{ChangeTag, DiffOp, TextDiff};

/// Above this many bytes on a side, the changed words are not marked: the lines still are.
const WORDS_MAX_BYTES: usize = 64 * 1024;

/// What a block of the comparer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockKind {
    /// Only lines on the right.
    Added,
    /// Only lines on the left.
    Removed,
    /// Lines on both sides.
    Modified,
}

/// A block of lines that differ: its lines on the left and on the right (0 based, end excluded).
/// A side with no lines has an empty range at the line where the other side's lines would go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub left: Range<usize>,
    pub right: Range<usize>,
}

impl Block {
    pub fn kind(&self) -> BlockKind {
        match (self.left.is_empty(), self.right.is_empty()) {
            (true, _) => BlockKind::Added,
            (_, true) => BlockKind::Removed,
            _ => BlockKind::Modified,
        }
    }
}

/// The blocks of lines that differ between `left` and `right`, top to bottom. A removal next to
/// an insertion is one modified block.
pub fn blocks(left: &str, right: &str) -> Vec<Block> {
    let diff = TextDiff::from_lines(left, right);
    let mut blocks: Vec<Block> = Vec::new();
    for op in diff.ops() {
        let (old, new) = match *op {
            DiffOp::Equal { .. } => continue,
            DiffOp::Delete {
                old_index,
                old_len,
                new_index,
            } => (old_index..old_index + old_len, new_index..new_index),
            DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => (old_index..old_index, new_index..new_index + new_len),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => (
                old_index..old_index + old_len,
                new_index..new_index + new_len,
            ),
        };
        match blocks.last_mut() {
            // Touching the previous block: one block.
            Some(last) if last.left.end == old.start && last.right.end == new.start => {
                last.left.end = old.end;
                last.right.end = new.end;
            }
            _ => blocks.push(Block {
                left: old,
                right: new,
            }),
        }
    }
    blocks
}

/// The byte offset where each line of `text` starts, and one past the end.
pub fn line_starts(text: &str) -> Vec<usize> {
    let mut starts = vec![0];
    starts.extend(
        text.bytes()
            .enumerate()
            .filter(|(_, byte)| *byte == b'\n')
            .map(|(index, _)| index + 1),
    );
    if starts.last() != Some(&text.len()) {
        starts.push(text.len());
    }
    starts
}

/// The byte range of `lines` in a text whose lines start at `starts`.
fn byte_range(starts: &[usize], lines: &Range<usize>) -> Range<usize> {
    let at = |line: usize| starts[line.min(starts.len() - 1)];
    at(lines.start)..at(lines.end)
}

/// The changed words of each modified block, as byte ranges of `left` and of `right`. Words are
/// split at spaces, and spaces alone are not marked.
pub fn changed_words(
    left: &str,
    right: &str,
    blocks: &[Block],
) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let (left_starts, right_starts) = (line_starts(left), line_starts(right));
    let mut marks = (Vec::new(), Vec::new());
    for block in blocks
        .iter()
        .filter(|block| block.kind() == BlockKind::Modified)
    {
        let old = byte_range(&left_starts, &block.left);
        let new = byte_range(&right_starts, &block.right);
        if old.len() > WORDS_MAX_BYTES || new.len() > WORDS_MAX_BYTES {
            continue;
        }
        let diff = TextDiff::from_words(&left[old.clone()], &right[new.clone()]);
        let (mut at_old, mut at_new) = (old.start, new.start);
        for change in diff.iter_all_changes() {
            let len = change.value().len();
            let blank = change.value().trim().is_empty();
            match change.tag() {
                ChangeTag::Equal => {
                    at_old += len;
                    at_new += len;
                }
                ChangeTag::Delete => {
                    if !blank {
                        push_merged(&mut marks.0, at_old..at_old + len);
                    }
                    at_old += len;
                }
                ChangeTag::Insert => {
                    if !blank {
                        push_merged(&mut marks.1, at_new..at_new + len);
                    }
                    at_new += len;
                }
            }
        }
    }
    marks
}

/// Pushes `range`, joined to the last one when they touch or only a space is between them.
fn push_merged(ranges: &mut Vec<Range<usize>>, range: Range<usize>) {
    match ranges.last_mut() {
        Some(last) if range.start <= last.end + 1 => last.end = range.end,
        _ => ranges.push(range),
    }
}

/// The line on the other side that sits level with `line` (fractional: a scroll position in
/// lines) on this side, `from_right` saying which side `line` is on. Between blocks the sides
/// move together; inside a block of different sizes the position is spread over the other side's
/// lines, so the two reach the end of the block at once.
pub fn map_line(blocks: &[Block], line: f64, from_right: bool) -> f64 {
    let sides = |block: &Block| match from_right {
        true => (block.right.clone(), block.left.clone()),
        false => (block.left.clone(), block.right.clone()),
    };
    // The offset after the last block that starts before `line`.
    let mut shift = 0.0;
    for block in blocks {
        let (this, other) = sides(block);
        let (start, end) = (this.start as f64, this.end as f64);
        if line < start {
            break;
        }
        if line < end {
            let into = (line - start) / (end - start);
            return other.start as f64 + into * other.len() as f64;
        }
        shift = other.end as f64 - end;
    }
    line + shift
}

/// The edit that puts the lines of `block` back in `right` as they are in `left`: the byte range
/// of `right` to replace and its new text.
pub fn revert_edit(left: &str, right: &str, block: &Block) -> (Range<usize>, String) {
    let (left_starts, right_starts) = (line_starts(left), line_starts(right));
    let old = byte_range(&left_starts, &block.left);
    let new = byte_range(&right_starts, &block.right);
    let mut lines = left[old].to_string();
    // The last line of a file without a final newline, put in the middle of the other side.
    if new.end < right.len() && !lines.is_empty() && !lines.ends_with('\n') {
        lines.push('\n');
    }
    (new, lines)
}

/// `left` with the lines of `block` taken from `right`: the index after staging the block.
pub fn staged_text(left: &str, right: &str, block: &Block) -> String {
    let (range, lines) = revert_edit(right, left, &mirror(block));
    format!("{}{lines}{}", &left[..range.start], &left[range.end..])
}

/// The block with its sides swapped.
fn mirror(block: &Block) -> Block {
    Block {
        left: block.right.clone(),
        right: block.left.clone(),
    }
}

/// The patch that turns `old` into `new` for the file at `path` (relative to the repository),
/// for `git apply --cached`: a git header and unified hunks with three lines of context.
pub fn index_patch(path: &str, old: &str, new: &str) -> String {
    let diff = TextDiff::from_lines(old, new);
    let hunks = diff
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{path}"), &format!("b/{path}"))
        .to_string();
    format!("diff --git a/{path} b/{path}\n{hunks}")
}

/// `right` with the lines of `block` put back as they are in `left`.
#[cfg(test)]
fn revert(left: &str, right: &str, block: &Block) -> String {
    let (range, lines) = revert_edit(left, right, block);
    format!("{}{lines}{}", &right[..range.start], &right[range.end..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn numbered(count: usize) -> String {
        (1..=count).map(|line| format!("line {line}\n")).collect()
    }

    #[test]
    fn modified_added_and_removed_blocks() {
        let left = "a\nb\nc\nd\ne\n";
        let right = "a\nB\nB2\nc\ne\nf\n";
        let found = blocks(left, right);
        assert_eq!(
            found,
            vec![
                Block {
                    left: 1..2,
                    right: 1..3
                },
                Block {
                    left: 3..4,
                    right: 4..4
                },
                Block {
                    left: 5..5,
                    right: 5..6
                },
            ]
        );
        let kinds: Vec<_> = found.iter().map(Block::kind).collect();
        assert_eq!(
            kinds,
            vec![BlockKind::Modified, BlockKind::Removed, BlockKind::Added]
        );
    }

    #[test]
    fn same_text_has_no_blocks() {
        assert!(blocks(&numbered(10), &numbered(10)).is_empty());
    }

    #[test]
    fn changed_words_are_byte_ranges_of_each_side() {
        let left = "keep\n    .gap_2()\nkeep\n";
        let right = "keep\n    .gap(px(6.0))\nkeep\n";
        let found = blocks(left, right);
        let (old, new) = changed_words(left, right, &found);
        assert_eq!(
            old.iter().map(|r| &left[r.clone()]).collect::<Vec<_>>(),
            vec![".gap_2()"]
        );
        assert_eq!(
            new.iter().map(|r| &right[r.clone()]).collect::<Vec<_>>(),
            vec![".gap(px(6.0))"]
        );
    }

    #[test]
    fn scroll_positions_map_across_blocks() {
        let found = vec![
            Block {
                left: 2..3,
                right: 2..6,
            },
            Block {
                left: 10..12,
                right: 13..13,
            },
        ];
        // Before the first block, level.
        assert_eq!(map_line(&found, 1.0, true), 1.0);
        // Halfway into the 4 lines on the right is halfway into the 1 on the left.
        assert_eq!(map_line(&found, 4.0, true), 2.5);
        // After the first block the right is 3 lines ahead.
        assert_eq!(map_line(&found, 8.0, true), 5.0);
        assert_eq!(map_line(&found, 5.0, false), 8.0);
        // After the removed block the left is ahead again by 2 - 3 = -1.
        assert_eq!(map_line(&found, 20.0, true), 19.0);
        assert_eq!(map_line(&found, 19.0, false), 20.0);
    }

    #[test]
    fn reverting_puts_the_left_lines_back() {
        let left = "a\nb\nc\nd\n";
        let right = "a\nB\nB2\nc\n";
        let found = blocks(left, right);
        let once = revert(left, right, &found[0]);
        assert_eq!(once, "a\nb\nc\n");
        let again = blocks(left, &once);
        assert_eq!(revert(left, &once, &again[0]), left);
    }

    #[test]
    fn staging_takes_the_right_lines_into_the_left() {
        let left = "a\nb\nc\nd\n";
        let right = "a\nB\nB2\nc\n";
        let found = blocks(left, right);
        // The first block (b into B, B2) staged, the removed d still to come.
        assert_eq!(staged_text(left, right, &found[0]), "a\nB\nB2\nc\nd\n");
        assert_eq!(staged_text(left, right, &found[1]), "a\nb\nc\n");
    }

    #[test]
    fn the_index_patch_has_a_git_header_and_hunks() {
        let patch = index_patch("src/a.txt", "a\nb\n", "a\nB\n");
        assert_eq!(
            patch,
            "diff --git a/src/a.txt b/src/a.txt\n--- a/src/a.txt\n+++ b/src/a.txt\n\
             @@ -1,2 +1,2 @@\n a\n-b\n+B\n"
        );
    }

    #[test]
    fn reverting_a_last_line_without_newline() {
        let left = "a\nb";
        let right = "a\nB\nc\n";
        let found = blocks(left, right);
        assert_eq!(found.len(), 1);
        // The whole tail goes back: the left side, without its missing final newline.
        assert_eq!(revert(left, right, &found[0]), "a\nb");
    }
}
