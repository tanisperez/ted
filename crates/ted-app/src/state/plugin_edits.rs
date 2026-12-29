//! The changes a plugin makes in the open file (#245), as one step to undo.

use ted_plugins::TextEdit;
use telaio_editor::state::editor::EditorState;
use telaio_text::{Edit, LineEnding, Selection};

/// Makes `edits`, which are in order and apart. `false` if they do not fit in the text or it is
/// read only: then nothing changes.
pub fn apply(state: &mut EditorState, edits: Vec<TextEdit>) -> bool {
    let rope = state.buffer.rope();
    let fits = |at: usize| at <= rope.len() && rope.is_char_boundary(at);
    if state.read_only || !edits.iter().all(|edit| fits(edit.start) && fits(edit.end)) {
        return false;
    }
    let ending = state.buffer.line_ending();
    let edits: Vec<Edit> = (edits.into_iter())
        .map(|edit| Edit {
            start: edit.start,
            old_text: state.buffer.text_in(edit.start..edit.end),
            new_text: with_ending(edit.text, ending),
        })
        .filter(|edit| edit.old_text != edit.new_text)
        .collect();
    let after: Vec<Selection> = (state.selections().iter())
        .map(|selection| after_edits(*selection, &edits))
        .collect();
    state.apply_cleanup(edits);
    state.set_selections(&after);
    state.scroll_to_cursor();
    true
}

/// A plugin writes `\n`, whatever the file has.
fn with_ending(text: String, ending: LineEnding) -> String {
    match ending {
        LineEnding::CrLf if text.contains('\n') => text.replace("\r\n", "\n").replace('\n', "\r\n"),
        _ => text,
    }
}

/// Where `selection` goes: after what was written at it or in its place, and with the text it had
/// otherwise.
fn after_edits(selection: Selection, edits: &[Edit]) -> Selection {
    let range = selection.range();
    // The end of a selection does not take in what is written after it.
    let moved = |offset: usize, is_end: bool| {
        let mut shift = 0isize;
        for edit in edits {
            let end = edit.start + edit.old_text.len();
            if edit.start > offset || (is_end && edit.start == offset) {
                break;
            }
            if end > offset {
                // Inside of what has gone.
                return (edit.start as isize + shift) as usize + edit.new_text.len();
            }
            shift += edit.new_text.len() as isize - edit.old_text.len() as isize;
        }
        (offset as isize + shift) as usize
    };
    let replaced = edits.iter().any(|edit| {
        let end = edit.start + edit.old_text.len();
        edit.start <= range.start && end >= range.end && end > edit.start
    });
    if replaced || range.is_empty() {
        return Selection::cursor(moved(range.end, false));
    }
    Selection {
        anchor: moved(selection.anchor, selection.anchor == range.end),
        head: moved(selection.head, selection.head == range.end),
    }
}

#[cfg(test)]
mod tests {
    use telaio_syntax::Language;

    use super::*;

    fn run(
        text: &str,
        selection: (usize, usize),
        edits: &[(usize, usize, &str)],
    ) -> (bool, String, (usize, usize), EditorState) {
        let mut state = EditorState::with_text(text, Language::PlainText);
        state.set_selection(Selection {
            anchor: selection.0,
            head: selection.1,
        });
        let edits = edits.iter().map(|(start, end, text)| TextEdit {
            start: *start,
            end: *end,
            text: (*text).into(),
        });
        let done = apply(&mut state, edits.collect());
        let now = state.selection();
        (done, state.buffer.to_text(), (now.anchor, now.head), state)
    }

    #[test]
    fn at_the_cursor_and_in_place_of_the_selection() {
        let (done, text, cursor, mut state) = run("ab", (1, 1), &[(1, 1, "xy")]);
        assert_eq!((done, text.as_str(), cursor), (true, "axyb", (3, 3)));
        state.undo();
        assert_eq!(state.buffer.to_text(), "ab");
        assert_eq!(state.selection().head, 1);
        let (_, text, cursor, _) = run("abcd", (1, 3), &[(1, 3, "x")]);
        assert_eq!((text.as_str(), cursor), ("axd", (2, 2)));
    }

    #[test]
    fn around_the_selection_and_far_from_it() {
        let (_, text, cursor, _) = run("a b", (0, 1), &[(0, 0, "("), (1, 1, ")")]);
        assert_eq!((text.as_str(), cursor), ("(a) b", (1, 2)));
        let (_, text, cursor, mut state) = run("a\nb\nc", (2, 3), &[(0, 1, "xyz"), (4, 5, "")]);
        assert_eq!((text.as_str(), cursor), ("xyz\nb\n", (4, 5)));
        state.undo();
        assert_eq!(state.buffer.to_text(), "a\nb\nc");
    }

    #[test]
    fn what_does_not_fit() {
        assert!(!run("ñ", (0, 0), &[(1, 2, "")]).0);
        assert!(!run("a", (0, 0), &[(0, 9, "")]).0);
    }

    #[test]
    fn the_line_ending_of_the_file() {
        let (_, text, _, _) = run("a\r\nb", (0, 0), &[(0, 0, "x\ny\r\n")]);
        assert_eq!(text, "x\r\ny\r\na\r\nb");
    }
}
