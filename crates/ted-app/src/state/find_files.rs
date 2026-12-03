//! Find and replace in files (`Ctrl+Shift+F`, `Ctrl+Shift+R`), outside the gpui views: the
//! query and its options, where to search, the results found so far, the selected row and the
//! summary of the header. The view searches in the background, file by file, and hands each batch
//! of files with matches to [`FindFiles::add`]; a new search bumps the generation so the batches
//! of an older one are dropped.
//!
//! At most [`MAX_MATCHES`] matches are kept; past them the search stops and the summary says so.
//!
//! The list groups the matches by file: a row for each file, which folds its matches away, then a
//! row for each match. Only match rows can be selected. The size and the place of the window are
//! worked out here too ([`window_width`], [`list_height`], [`place`]), so they can be tested.
//!
//! Each match carries the syntax colors of its lines, worked out in the background with the
//! search from the lines around it ([`context_syntax`]), and [`pieces`] splits a line as drawn
//! into the parts to style: syntax, the match, and the old and new text of a replace.

use std::collections::HashSet;
use std::ops::Range;
use std::path::PathBuf;

use rust_i18n::t;
use ted_workspace::{FileMask, LineMatch};
use telaio_syntax::{Highlight, Language, SyntaxTree, highlight_log_line};
use telaio_text::{Buffer, QueryError, SearchOptions, SearchQuery};

use crate::state::locale::plural;

/// The most matches a search keeps.
pub const MAX_MATCHES: usize = 10_000;

/// Where the search looks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Scope {
    /// Every file of the open folder.
    #[default]
    Folder,
    /// Every file under a directory the user picked.
    Directory(PathBuf),
    /// The documents open in tabs.
    OpenFiles,
}

/// One row of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    /// The header of a file: an index into [`FindFiles::files`].
    File(u32),
    /// A match: the file and the match within it.
    Match(u32, u32),
}

/// The syntax spans of one line: byte ranges of its text and their class.
pub type LineSpans = Vec<(Range<usize>, Highlight)>;

/// The most bytes of context parsed for the colors of one match.
const MAX_CONTEXT_BYTES: usize = 64 * 1024;

/// The matches of one file.
#[derive(Debug, Clone)]
pub struct FileResult {
    pub path: PathBuf,
    /// The path shown, relative to the folder (`/` separated), or the full one outside it.
    pub relative: String,
    pub matches: Vec<LineMatch>,
    /// For each match, the syntax spans of each of its context lines (as
    /// [`LineMatch::context`]). Empty for a match without colors.
    pub syntax: Vec<Vec<LineSpans>>,
}

impl FileResult {
    /// The file name, the last part of [`Self::relative`].
    pub fn name(&self) -> &str {
        self.relative.rsplit('/').next().unwrap_or(&self.relative)
    }

    /// The folder of the file, relative (`crates/ted-app/src`), empty at the top.
    pub fn dir(&self) -> &str {
        self.relative.rsplit_once('/').map_or("", |(dir, _)| dir)
    }

    /// The syntax spans of context line `line` of match `index`, empty when it has none.
    pub fn context_spans(&self, index: usize, line: usize) -> &[(Range<usize>, Highlight)] {
        self.syntax
            .get(index)
            .and_then(|lines| lines.get(line))
            .map_or(&[], Vec::as_slice)
    }

    /// The syntax spans of the line of match `index`, as [`LineMatch::text`]. Empty when that
    /// text was cut from a long line, so the spans of the whole line do not fit it.
    pub fn line_spans(&self, index: usize) -> &[(Range<usize>, Highlight)] {
        let Some(matched) = self.matches.get(index) else {
            return &[];
        };
        match matched
            .context
            .iter()
            .position(|(number, text)| *number == matched.line && *text == matched.text)
        {
            Some(line) => self.context_spans(index, line),
            None => &[],
        }
    }
}

/// A rectangle of the window: its top left corner and its size, in pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// The edges a resize moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Edges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

/// `start` with its `edges` moved by `(dx, dy)`, never smaller than `min` (width, height) and
/// kept [`EDGE`] inside an area of `area` size. The opposite edges stay where they were.
pub fn resize(
    start: Rect,
    edges: Edges,
    (dx, dy): (f32, f32),
    min: (f32, f32),
    area: (f32, f32),
) -> Rect {
    let (mut left, mut top) = (start.x, start.y);
    let (mut right, mut bottom) = (start.x + start.width, start.y + start.height);
    if edges.left {
        left = (left + dx).min(right - min.0).max(EDGE);
    }
    if edges.right {
        right = (right + dx).max(left + min.0).min(area.0 - EDGE);
    }
    if edges.top {
        top = (top + dy).min(bottom - min.1).max(EDGE);
    }
    if edges.bottom {
        bottom = (bottom + dy).max(top + min.1).min(area.1 - EDGE);
    }
    Rect {
        x: left,
        y: top,
        width: right - left,
        height: bottom - top,
    }
}

/// The preview's height after the divider above it moved `dy` down from where the drag began,
/// with the preview `start` high and the list `list` high: what one gains the other loses, the
/// preview at least `min_preview` and the list at least `min_list`.
pub fn split(start: f32, list: f32, dy: f32, min_preview: f32, min_list: f32) -> f32 {
    let most = start + (list - min_list).max(0.0);
    (start - dy).min(most).max(min_preview)
}

/// The syntax spans of each of `lines` (the context of a match), in `language`. A language with
/// a grammar is parsed from the lines joined, so the lines color each other; logs and the line
/// based formats are colored line by line. Empty for plain text. Blocking: run it in the
/// background.
pub fn context_syntax(language: Language, lines: &[(usize, String)]) -> Vec<LineSpans> {
    if language == Language::Log {
        return lines
            .iter()
            .map(|(_, text)| spans_of(highlight_log_line(text)))
            .collect();
    }
    if let Some(highlight) = language.line_highlighter() {
        return lines
            .iter()
            .map(|(_, text)| spans_of(highlight(text)))
            .collect();
    }
    if !language.has_grammar() || lines.is_empty() {
        return Vec::new();
    }
    let mut text = String::new();
    let mut starts = Vec::with_capacity(lines.len());
    for (_, line) in lines {
        starts.push(text.len());
        text.push_str(line);
        text.push('\n');
    }
    let buffer = Buffer::from_text(&text);
    let Some(tree) = SyntaxTree::parse(language, &buffer, None, MAX_CONTEXT_BYTES) else {
        return Vec::new();
    };
    let mut spans = vec![Vec::new(); lines.len()];
    for span in tree.highlights(&buffer, 0..text.len()) {
        let first = starts.partition_point(|&start| start <= span.range.start) - 1;
        for (index, &start) in starts.iter().enumerate().skip(first) {
            if start >= span.range.end {
                break;
            }
            let from = span.range.start.max(start) - start;
            let to = (span.range.end - start).min(lines[index].1.len());
            if from < to {
                spans[index].push((from..to, span.highlight));
            }
        }
    }
    spans
}

fn spans_of(spans: Vec<telaio_syntax::HighlightSpan>) -> LineSpans {
    spans
        .into_iter()
        .map(|span| (span.range, span.highlight))
        .collect()
}

/// What a piece of a drawn line is, besides its syntax color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Plain,
    /// The match.
    Match,
    /// The match that a replace takes out, struck through.
    Old,
    /// The text a replace puts in.
    New,
}

/// A piece of a line as drawn: its byte range in the drawn text, its syntax class and its part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub range: Range<usize>,
    pub highlight: Option<Highlight>,
    pub part: Part,
}

/// The line `text` as drawn, with the match at `range`: the indentation left out with `trim`,
/// and `replacement` put after the match when a replace shows. Returns the drawn text and its
/// pieces, in order and without gaps, where the syntax class or the part changes. `syntax`
/// holds sorted, non-overlapping byte ranges of `text`.
pub fn pieces(
    text: &str,
    range: &Range<usize>,
    trim: bool,
    syntax: &[(Range<usize>, Highlight)],
    replacement: Option<&str>,
) -> (String, Vec<Piece>) {
    let len = text.len();
    let indent = match trim {
        true => len - text.trim_start().len(),
        false => 0,
    };
    let start = range.start.min(len).max(indent);
    let end = range.end.clamp(start, len);
    let mut shown = String::with_capacity(len - indent + replacement.map_or(0, str::len));
    let mut pieces = Vec::new();
    // Adds `text[from..to]` cut where the syntax changes, as `part`.
    let add = |pieces: &mut Vec<Piece>, shown: &mut String, from: usize, to: usize, part: Part| {
        let mut at = from;
        for (span, highlight) in syntax {
            if span.end <= at || at >= to {
                continue;
            }
            if span.start >= to {
                break;
            }
            if span.start > at {
                push(pieces, shown, &text[at..span.start], None, part);
                at = span.start;
            }
            let until = span.end.min(to);
            push(pieces, shown, &text[at..until], Some(*highlight), part);
            at = until;
        }
        if at < to {
            push(pieces, shown, &text[at..to], None, part);
        }
    };
    add(&mut pieces, &mut shown, indent, start, Part::Plain);
    match replacement {
        Some(new) => {
            add(&mut pieces, &mut shown, start, end, Part::Old);
            push(&mut pieces, &mut shown, new, None, Part::New);
        }
        None => add(&mut pieces, &mut shown, start, end, Part::Match),
    }
    add(&mut pieces, &mut shown, end, len, Part::Plain);
    (shown, pieces)
}

/// Appends `text` to `shown` as one piece, joined to the last one when it is styled the same.
fn push(
    pieces: &mut Vec<Piece>,
    shown: &mut String,
    text: &str,
    highlight: Option<Highlight>,
    part: Part,
) {
    if text.is_empty() {
        return;
    }
    let from = shown.len();
    shown.push_str(text);
    match pieces.last_mut() {
        Some(last)
            if last.highlight == highlight && last.part == part && last.range.end == from =>
        {
            last.range.end = shown.len();
        }
        _ => pieces.push(Piece {
            range: from..shown.len(),
            highlight,
            part,
        }),
    }
}

/// The state of the Find in files window.
#[derive(Debug, Clone, Default)]
pub struct FindFiles {
    pub text: String,
    pub options: SearchOptions,
    pub preserve_case: bool,
    /// The file mask as typed (`*.rs, !*.lock`).
    pub mask: String,
    pub scope: Scope,
    /// The replace field shows (`Ctrl+Shift+R`).
    pub replace: bool,
    /// Pinned: the window stays open after a result is opened and when the focus leaves it.
    pub pinned: bool,
    /// Each "Open in a tab" opens a new results tab instead of reusing the last one.
    pub new_tab: bool,
    /// The compiled query of the last search.
    pub query: Option<SearchQuery>,
    /// Why the text or the mask is not valid.
    pub invalid: Option<String>,
    results: Vec<FileResult>,
    /// The rows of the list, files and their matches.
    rows: Vec<Row>,
    /// The files whose matches are folded away.
    collapsed: HashSet<u32>,
    /// Every match kept, folded ones included.
    matches: usize,
    /// The selected row, always a [`Row::Match`].
    pub selected: Option<usize>,
    /// Bumped by every new search, so the batches of an older one are dropped.
    pub generation: u64,
    pub searching: bool,
    /// The search stopped at [`MAX_MATCHES`].
    pub truncated: bool,
}

impl FindFiles {
    /// Starts a new search: clears the results and compiles the query and the mask. Returns
    /// the new generation and what to search with, or `None` when there is nothing to search.
    pub fn restart(&mut self) -> (u64, Option<(SearchQuery, FileMask)>) {
        self.generation += 1;
        self.results.clear();
        self.rows.clear();
        self.collapsed.clear();
        self.matches = 0;
        self.selected = None;
        self.truncated = false;
        self.invalid = None;
        self.query = None;
        let query = match SearchQuery::with_options(&self.text, self.options) {
            Ok(query) => query,
            Err(QueryError::Empty) => {
                self.searching = false;
                return (self.generation, None);
            }
            Err(QueryError::Invalid(error)) => {
                self.invalid = Some(error);
                self.searching = false;
                return (self.generation, None);
            }
        };
        let mask = match FileMask::new(&self.mask) {
            Ok(mask) => mask,
            Err(error) => {
                self.invalid = Some(error);
                self.searching = false;
                return (self.generation, None);
            }
        };
        self.query = Some(query.clone());
        self.searching = true;
        (self.generation, Some((query, mask)))
    }

    /// The files with matches of one batch of `generation`. Returns how many more matches may
    /// still be kept.
    pub fn add(&mut self, generation: u64, files: Vec<FileResult>) -> usize {
        if generation != self.generation {
            return 0;
        }
        for file in files {
            let room = MAX_MATCHES - self.match_count();
            if room == 0 {
                self.truncated = true;
                break;
            }
            let mut file = file;
            if file.matches.len() > room {
                file.matches.truncate(room);
                self.truncated = true;
            }
            let index = self.results.len() as u32;
            self.rows.push(Row::File(index));
            self.rows
                .extend((0..file.matches.len() as u32).map(|line| Row::Match(index, line)));
            self.matches += file.matches.len();
            self.results.push(file);
        }
        if self.selected.is_none() {
            self.selected = self
                .rows
                .iter()
                .position(|row| matches!(row, Row::Match(..)));
        }
        MAX_MATCHES - self.match_count()
    }

    /// The search of `generation` went through every file, or stopped at the limit.
    pub fn finish(&mut self, generation: u64) {
        if generation == self.generation {
            self.searching = false;
        }
    }

    pub fn match_count(&self) -> usize {
        self.matches
    }

    pub fn files(&self) -> &[FileResult] {
        &self.results
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn row(&self, row: usize) -> Option<Row> {
        self.rows.get(row).copied()
    }

    /// The file and the match of row `row`, when it is a match.
    pub fn match_at(&self, row: usize) -> Option<(&FileResult, &LineMatch)> {
        let Row::Match(file, line) = *self.rows.get(row)? else {
            return None;
        };
        let file = self.results.get(file as usize)?;
        Some((file, file.matches.get(line as usize)?))
    }

    /// The selected row's file and match.
    pub fn current(&self) -> Option<(&FileResult, &LineMatch)> {
        self.match_at(self.selected?)
    }

    /// Whether the matches of file `file` are folded away.
    pub fn is_collapsed(&self, file: u32) -> bool {
        self.collapsed.contains(&file)
    }

    /// Moves the selection `delta` matches, over the file rows, stopping at the ends.
    pub fn select_by(&mut self, delta: isize) {
        let step = delta.signum();
        let mut left = delta.unsigned_abs();
        let mut row = self.selected.map_or(-1, |row| row as isize);
        let mut found = self.selected;
        if found.is_none() {
            // Nothing selected: the first match counts as the first step.
            left = left.max(1);
        }
        while left > 0 {
            row += if step == 0 { 1 } else { step };
            let Some(next) = usize::try_from(row).ok().and_then(|row| self.rows.get(row)) else {
                break;
            };
            if matches!(next, Row::Match(..)) {
                found = Some(row as usize);
                left -= 1;
            }
        }
        self.selected = found;
    }

    /// Folds or unfolds the matches of file `file`. The selection stays on its match, or moves to
    /// the nearest match left when its file folds.
    pub fn toggle_file(&mut self, file: u32) {
        if !self.collapsed.remove(&file) {
            self.collapsed.insert(file);
        }
        let selected = self.selected.and_then(|row| self.row(row));
        self.rows.clear();
        for (index, result) in self.results.iter().enumerate() {
            let index = index as u32;
            self.rows.push(Row::File(index));
            if !self.collapsed.contains(&index) {
                self.rows
                    .extend((0..result.matches.len() as u32).map(|line| Row::Match(index, line)));
            }
        }
        self.selected = match selected {
            Some(row) => match self.rows.iter().position(|other| *other == row) {
                Some(position) => Some(position),
                None => {
                    // Its file folded: the next match after the file's row, else the one before.
                    let header = self.rows.iter().position(|other| *other == Row::File(file));
                    let after = header.and_then(|header| {
                        (header..self.rows.len())
                            .find(|&row| matches!(self.rows[row], Row::Match(..)))
                    });
                    after.or_else(|| {
                        (0..header.unwrap_or(0))
                            .rev()
                            .find(|&row| matches!(self.rows[row], Row::Match(..)))
                    })
                }
            },
            None => None,
        };
    }

    /// The header's summary: `9 matches in 5 files`, `10,000+ matches in 40 files`, `Searching…`,
    /// `No results`, the error of an invalid pattern, or nothing before a search.
    pub fn summary(&self) -> String {
        if self.invalid.is_some() {
            return t!("find.invalid").into_owned();
        }
        if self.query.is_none() {
            return String::new();
        }
        let matches = self.match_count();
        if matches == 0 {
            return match self.searching {
                true => t!("find_files.searching").into_owned(),
                false => t!("find.no_results").into_owned(),
            };
        }
        let count = telaio_app::number::format_integer(matches as u64);
        let matches_label = match self.truncated {
            true => t!("find_files.matches_more", count = count).into_owned(),
            false => plural("find_files.matches", matches),
        };
        let files = plural("find_files.files", self.results.len());
        let summary = t!("find_files.summary", matches = matches_label, files = files).into_owned();
        match self.searching {
            true => format!("{summary}\u{2026}"),
            false => summary,
        }
    }
}

/// Space kept between the Find in files window and the edges of the app's window.
pub const EDGE: f32 = 8.0;
/// Space kept at each side of the window when it is narrower than its width.
pub const SIDE_MARGIN: f32 = 24.0;
/// Space kept below the window when the list fills the height.
pub const BOTTOM_MARGIN: f32 = 24.0;

/// The width of the window in an area `area_width` wide: `width`, or less to keep
/// [`SIDE_MARGIN`] at each side.
pub fn window_width(width: f32, area_width: f32) -> f32 {
    width.min(area_width - 2.0 * SIDE_MARGIN).max(0.0)
}

/// The height of the list: its `rows` of `row_height`, plus `padding`, up to what is left of
/// `area_height` below `top` once the rest of the window (`fixed`) and [`BOTTOM_MARGIN`] are
/// taken. Never less than three rows.
pub fn list_height(
    rows: usize,
    row_height: f32,
    padding: f32,
    area_height: f32,
    top: f32,
    fixed: f32,
) -> f32 {
    let wanted = rows as f32 * row_height + padding;
    let room = area_height - top - fixed - BOTTOM_MARGIN;
    wanted.min(room.max(3.0 * row_height + padding))
}

/// The top left corner of a window of `size` in an area of `area` size: where it was dragged
/// (`origin`), or centered at `top` when `None`. Always kept [`EDGE`] inside the area; when it
/// does not fit, the top left corner wins, so the header stays in reach.
pub fn place(
    origin: Option<(f32, f32)>,
    size: (f32, f32),
    area: (f32, f32),
    top: f32,
) -> (f32, f32) {
    let (x, y) = origin.unwrap_or(((area.0 - size.0) / 2.0, top));
    let x = x.min(area.0 - size.0 - EDGE).max(EDGE);
    let y = y.min(area.1 - size.1 - EDGE).max(EDGE);
    (x, y)
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn line(line: usize) -> LineMatch {
        LineMatch {
            offset: line * 10..line * 10 + 4,
            line,
            text: "    find it".to_string(),
            range: 4..8,
            context: Vec::new(),
        }
    }

    fn file(name: &str, lines: usize) -> FileResult {
        FileResult {
            path: PathBuf::from(format!("/root/{name}")),
            relative: name.to_string(),
            matches: (0..lines).map(line).collect(),
            syntax: Vec::new(),
        }
    }

    fn searching(text: &str) -> (FindFiles, u64) {
        let mut find = FindFiles {
            text: text.to_string(),
            ..FindFiles::default()
        };
        let (generation, query) = find.restart();
        assert!(query.is_some());
        (find, generation)
    }

    #[test]
    fn rows_follow_the_files_and_the_summary_counts_them() {
        let (mut find, generation) = searching("find");
        assert_eq!(find.summary(), "Searching\u{2026}");
        find.add(generation, vec![file("src/a.rs", 2), file("b.rs", 1)]);
        assert_eq!(find.summary(), "3 matches in 2 files\u{2026}");
        find.finish(generation);
        assert_eq!(find.summary(), "3 matches in 2 files");
        assert_eq!(find.row_count(), 5);
        assert_eq!(find.row(0), Some(Row::File(0)));
        assert_eq!(find.selected, Some(1));
        let (first, matched) = find.current().expect("the first match is selected");
        assert_eq!(
            (first.name(), first.dir(), matched.line),
            ("a.rs", "src", 0)
        );
        find.select_by(1);
        assert_eq!(find.selected, Some(2));
        // The arrows step over the file row of b.rs.
        find.select_by(1);
        assert_eq!(find.selected, Some(4));
        assert_eq!(find.current().map(|(file, _)| file.name()), Some("b.rs"));
        find.select_by(5);
        assert_eq!(find.selected, Some(4));
        find.select_by(-1);
        assert_eq!(find.current().map(|(_, matched)| matched.line), Some(1));
        find.select_by(-10);
        assert_eq!(find.selected, Some(1));
    }

    #[test]
    fn folding_a_file_hides_its_matches_and_moves_the_selection() {
        let (mut find, generation) = searching("find");
        find.add(generation, vec![file("a.rs", 2), file("b.rs", 1)]);
        find.select_by(1);
        assert_eq!(find.selected, Some(2));
        find.toggle_file(0);
        assert!(find.is_collapsed(0));
        assert_eq!(find.row_count(), 3);
        assert_eq!(find.match_count(), 3);
        // a.rs folded with its match selected: the selection goes to b.rs.
        assert_eq!(find.current().map(|(file, _)| file.name()), Some("b.rs"));
        find.toggle_file(1);
        assert_eq!(find.selected, None);
        find.toggle_file(0);
        assert_eq!(find.row_count(), 4);
        find.select_by(1);
        assert_eq!(find.selected, Some(1));
    }

    #[test]
    fn the_window_keeps_inside_the_area() {
        assert_eq!(window_width(860.0, 1400.0), 860.0);
        assert_eq!(window_width(860.0, 700.0), 652.0);
        // Centered at the top by default.
        assert_eq!(
            place(None, (860.0, 400.0), (1400.0, 900.0), 64.0),
            (270.0, 64.0)
        );
        // Dragged past the bottom right corner: pushed back in.
        assert_eq!(
            place(Some((1200.0, 800.0)), (860.0, 400.0), (1400.0, 900.0), 64.0),
            (532.0, 492.0)
        );
        // Dragged past the top left corner.
        assert_eq!(
            place(Some((-300.0, -50.0)), (860.0, 400.0), (1400.0, 900.0), 64.0),
            (8.0, 8.0)
        );
        // Taller than the area: the top stays in reach.
        assert_eq!(
            place(None, (400.0, 1000.0), (800.0, 600.0), 64.0),
            (200.0, 8.0)
        );
    }

    #[test]
    fn a_resize_keeps_the_minimum_and_the_area() {
        let start = Rect {
            x: 100.0,
            y: 100.0,
            width: 600.0,
            height: 400.0,
        };
        let corner = Edges {
            right: true,
            bottom: true,
            ..Edges::default()
        };
        let grown = resize(start, corner, (50.0, 30.0), (520.0, 300.0), (1400.0, 900.0));
        assert_eq!((grown.x, grown.width, grown.height), (100.0, 650.0, 430.0));
        // Past the area: stops at its edge.
        let big = resize(
            start,
            corner,
            (2000.0, 2000.0),
            (520.0, 300.0),
            (1400.0, 900.0),
        );
        assert_eq!((big.width, big.height), (1292.0, 792.0));
        // The left edge moves the corner and keeps the right edge in place.
        let left = Edges {
            left: true,
            ..Edges::default()
        };
        let narrow = resize(start, left, (200.0, 0.0), (520.0, 300.0), (1400.0, 900.0));
        assert_eq!((narrow.x, narrow.width), (180.0, 520.0));
        let top = Edges {
            top: true,
            ..Edges::default()
        };
        let up = resize(start, top, (0.0, -500.0), (520.0, 300.0), (1400.0, 900.0));
        assert_eq!((up.y, up.height), (8.0, 492.0));
    }

    #[test]
    fn the_divider_trades_height_between_the_list_and_the_preview() {
        // Up 40: the preview grows by 40.
        assert_eq!(split(117.0, 300.0, -40.0, 54.0, 86.0), 157.0);
        // Down past the minimum of the preview.
        assert_eq!(split(117.0, 300.0, 200.0, 54.0, 86.0), 54.0);
        // Up past what the list can give.
        assert_eq!(split(117.0, 300.0, -500.0, 54.0, 86.0), 331.0);
    }

    #[test]
    fn the_list_grows_with_the_rows_up_to_the_room_left() {
        assert_eq!(list_height(2, 26.0, 8.0, 900.0, 64.0, 300.0), 60.0);
        assert_eq!(list_height(100, 26.0, 8.0, 900.0, 64.0, 300.0), 512.0);
        // A tiny window still shows three rows.
        assert_eq!(list_height(100, 26.0, 8.0, 300.0, 64.0, 300.0), 86.0);
    }

    #[test]
    fn a_stale_batch_is_dropped() {
        let (mut find, old) = searching("find");
        let (new, _) = find.restart();
        find.add(old, vec![file("a.rs", 2)]);
        assert_eq!(find.row_count(), 0);
        find.add(new, vec![file("a.rs", 1)]);
        find.finish(new);
        assert_eq!(find.summary(), "1 match in 1 file");
    }

    #[test]
    fn the_limit_stops_the_search() {
        let (mut find, generation) = searching("find");
        let room = find.add(generation, vec![file("a.rs", MAX_MATCHES - 1)]);
        assert_eq!(room, 1);
        let room = find.add(generation, vec![file("b.rs", 3), file("c.rs", 1)]);
        find.finish(generation);
        assert_eq!(room, 0);
        assert!(find.truncated);
        assert_eq!(find.files().len(), 2);
        assert_eq!(find.summary(), "10,000+ matches in 2 files");
    }

    #[test]
    fn nothing_to_search_and_invalid_input() {
        let mut find = FindFiles::default();
        assert!(find.restart().1.is_none());
        assert_eq!(find.summary(), "");
        find.text = "(".to_string();
        find.options.regex = true;
        assert!(find.restart().1.is_none());
        assert_eq!(find.summary(), "Invalid pattern");
        find.options.regex = false;
        find.mask = "[a".to_string();
        assert!(find.restart().1.is_none());
        assert_eq!(find.summary(), "Invalid pattern");
    }

    fn piece(range: Range<usize>, highlight: Option<Highlight>, part: Part) -> Piece {
        Piece {
            range,
            highlight,
            part,
        }
    }

    #[test]
    fn pieces_leave_the_indentation_out_and_keep_the_colors() {
        let syntax = [(4..6, Highlight::Keyword), (7..11, Highlight::Function)];
        let (shown, got) = pieces("    fn find()", &(7..11), true, &syntax, None);
        assert_eq!(shown, "fn find()");
        assert_eq!(
            got,
            vec![
                piece(0..2, Some(Highlight::Keyword), Part::Plain),
                piece(2..3, None, Part::Plain),
                piece(3..7, Some(Highlight::Function), Part::Match),
                piece(7..9, None, Part::Plain),
            ]
        );
    }

    #[test]
    fn pieces_of_a_replace_put_the_new_text_after_the_old() {
        let syntax = [(0..3, Highlight::Keyword), (4..12, Highlight::String)];
        let (shown, got) = pieces("let \"status\";", &(5..11), false, &syntax, Some("estado"));
        assert_eq!(shown, "let \"statusestado\";");
        assert_eq!(
            got,
            vec![
                piece(0..3, Some(Highlight::Keyword), Part::Plain),
                piece(3..4, None, Part::Plain),
                piece(4..5, Some(Highlight::String), Part::Plain),
                piece(5..11, Some(Highlight::String), Part::Old),
                piece(11..17, None, Part::New),
                piece(17..18, Some(Highlight::String), Part::Plain),
                piece(18..19, None, Part::Plain),
            ]
        );
    }

    #[test]
    fn the_context_is_colored_as_one_text() {
        let lines = [
            (0, "/* a".to_string()),
            (1, "   comment */".to_string()),
            (2, "fn main() {}".to_string()),
        ];
        let spans = context_syntax(Language::Rust, &lines);
        assert_eq!(spans.len(), 3);
        // The second line is inside the comment opened on the first.
        assert_eq!(spans[1], vec![(0..13, Highlight::Comment)]);
        assert!(spans[2].contains(&(0..2, Highlight::Keyword)));
        assert!(context_syntax(Language::PlainText, &lines).is_empty());
    }

    #[test]
    fn a_cut_line_has_no_colors() {
        let mut result = file("a.rs", 1);
        result.matches[0].context = vec![(0, "    find it".to_string())];
        result.syntax = vec![vec![vec![(4..8, Highlight::Function)]]];
        assert_eq!(result.line_spans(0), &[(4..8, Highlight::Function)]);
        result.matches[0].text = "find it".to_string();
        assert!(result.line_spans(0).is_empty());
    }
}
