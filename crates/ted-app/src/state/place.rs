//! A line and a column, as the compilers and the plugins say them, in a text.

use telaio_text::{Buffer, Position};

/// The position of a line and a column, both from 0 and the column in characters. Past the end of
/// the text or of the line, it is the end.
pub fn place_in(buffer: &Buffer, line: usize, column: usize) -> Position {
    let line = line.min(buffer.line_count().saturating_sub(1));
    let bytes: usize = buffer
        .line(line)
        .chars()
        .take(column)
        .map(char::len_utf8)
        .sum();
    Position::new(line, bytes.min(buffer.line_len(line)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_column_is_in_characters_and_stays_in_its_line() {
        let buffer = Buffer::from_text("uno\nañb = y;\n");
        let place = |line, column| place_in(&buffer, line, column);
        assert_eq!(place(1, 0), Position::new(1, 0));
        assert_eq!(place(1, 2), Position::new(1, 3));
        assert_eq!(place(1, 90), Position::new(1, 9));
        assert_eq!(place(0, 90), Position::new(0, 3));
        assert_eq!(place(90, 5), Position::new(2, 0));
    }
}
