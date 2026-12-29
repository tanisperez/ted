//! The output of a program as lines with colors. It reads the escape codes of a terminal for the
//! colors, and leaves out the ones that move the cursor: the output is a log, not a screen.

use std::collections::VecDeque;
use std::ops::Range;

/// The lines kept. The oldest go first.
const MAX_LINES: usize = 10_000;
/// A longer line goes on in the next one, so one without end cannot take all the memory.
const MAX_LINE_BYTES: usize = 2_000;

/// One of the 16 colors of a terminal. ted paints them with its theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    Black,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    White,
    Gray,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Style {
    /// `None` for the color of the text.
    pub color: Option<Color>,
    pub bold: bool,
    pub dim: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub range: Range<usize>,
    pub style: Style,
}

/// A line, with a span for each piece that is not plain text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Line {
    pub text: String,
    pub spans: Vec<Span>,
}

impl Line {
    fn push(&mut self, text: &str, style: Style) {
        let start = self.text.len();
        self.text.push_str(text);
        if style == Style::default() || text.is_empty() {
            return;
        }
        match self.spans.last_mut() {
            Some(last) if last.range.end == start && last.style == style => {
                last.range.end = self.text.len();
            }
            _ => self.spans.push(Span {
                range: start..self.text.len(),
                style,
            }),
        }
    }
}

/// The output of a program, up to [`MAX_LINES`].
#[derive(Debug, Default)]
pub struct Console {
    lines: VecDeque<Line>,
    /// One for the output and one for the errors: each may leave a code or a character halfway.
    readers: [Reader; 2],
    /// Which one is writing the last line, while it has no end.
    open: Option<usize>,
}

/// Where a program writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stream {
    Out,
    Err,
}

impl Console {
    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn line(&self, index: usize) -> Option<&Line> {
        self.lines.get(index)
    }

    /// The index of the longest line, to know how far to scroll. 0 when there is none.
    pub fn widest(&self) -> usize {
        let widest = (self.lines.iter().enumerate()).max_by_key(|(_, line)| line.text.len());
        widest.map_or(0, |(index, _)| index)
    }

    /// Everything, as plain text.
    pub fn text(&self) -> String {
        let mut text = String::new();
        for line in &self.lines {
            text.push_str(&line.text);
            text.push('\n');
        }
        text
    }

    /// Adds what the program wrote to `stream`, cut anywhere.
    pub(crate) fn write(&mut self, stream: Stream, bytes: &[u8]) {
        let index = stream as usize;
        let mut reader = std::mem::take(&mut self.readers[index]);
        reader.read(bytes, |piece| match piece {
            Piece::Text(text, style) => self.text_piece(index, text, style),
            Piece::NewLine => {
                if self.open != Some(index) {
                    self.new_line();
                }
                self.open = None;
            }
            // What comes next is over the line, as in a progress bar.
            Piece::Restart => {
                if self.open == Some(index)
                    && let Some(line) = self.lines.back_mut()
                {
                    *line = Line::default();
                }
            }
        });
        self.readers[index] = reader;
    }

    fn text_piece(&mut self, index: usize, mut text: &str, style: Style) {
        while !text.is_empty() {
            let room = match self.lines.back() {
                Some(line) if self.open == Some(index) => {
                    MAX_LINE_BYTES.saturating_sub(line.text.len())
                }
                _ => 0,
            };
            let cut = text.floor_char_boundary(room);
            if cut == 0 {
                self.new_line();
                self.open = Some(index);
                continue;
            }
            if let Some(line) = self.lines.back_mut() {
                line.push(&text[..cut], style);
            }
            text = &text[cut..];
        }
    }

    fn new_line(&mut self) {
        if self.lines.len() == MAX_LINES {
            self.lines.pop_front();
        }
        self.lines.push_back(Line::default());
    }
}

enum Piece<'a> {
    Text(&'a str, Style),
    NewLine,
    Restart,
}

/// Reads one stream: UTF-8, line ends and escape codes.
#[derive(Debug, Default)]
struct Reader {
    style: Style,
    state: State,
    /// The parameters of the code being read.
    code: Vec<u8>,
    /// A character without its last bytes.
    partial: Vec<u8>,
    /// A `\r` was the last thing: a line end if a `\n` follows.
    returned: bool,
}

#[derive(Debug, Default, PartialEq, Eq)]
enum State {
    #[default]
    Text,
    /// After ESC.
    Escape,
    /// `ESC [`, until its letter.
    Control,
    /// `ESC ]`, until BEL or `ESC \`.
    Command,
}

/// No useful code is longer.
const MAX_CODE_BYTES: usize = 64;

impl Reader {
    fn read(&mut self, bytes: &[u8], mut emit: impl FnMut(Piece)) {
        let mut text_from = None;
        for (at, &byte) in bytes.iter().enumerate() {
            let is_text = self.state == State::Text && (byte >= 0x20 || byte == b'\t');
            if is_text {
                if std::mem::take(&mut self.returned) {
                    emit(Piece::Restart);
                }
                text_from.get_or_insert(at);
                continue;
            }
            if let Some(from) = text_from.take() {
                self.emit_text(&bytes[from..at], true, &mut emit);
            }
            self.control(byte, &mut emit);
        }
        if let Some(from) = text_from {
            self.emit_text(&bytes[from..], false, &mut emit);
        }
    }

    /// `whole` when nothing can complete its last character.
    fn emit_text(&mut self, bytes: &[u8], whole: bool, emit: &mut impl FnMut(Piece)) {
        self.partial.extend_from_slice(bytes);
        let bytes = std::mem::take(&mut self.partial);
        let mut rest = &bytes[..];
        while !rest.is_empty() {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    emit(Piece::Text(text, self.style));
                    return;
                }
                Err(error) => {
                    let (valid, invalid) = rest.split_at(error.valid_up_to());
                    emit(Piece::Text(
                        std::str::from_utf8(valid).unwrap_or_default(),
                        self.style,
                    ));
                    match error.error_len() {
                        None if !whole => {
                            self.partial = invalid.to_vec();
                            return;
                        }
                        len => {
                            emit(Piece::Text("\u{fffd}", self.style));
                            rest = &invalid[len.unwrap_or(invalid.len())..];
                        }
                    }
                }
            }
        }
    }

    fn control(&mut self, byte: u8, emit: &mut impl FnMut(Piece)) {
        match self.state {
            State::Text => match byte {
                b'\n' => {
                    self.returned = false;
                    emit(Piece::NewLine);
                }
                b'\r' => self.returned = true,
                0x1b => self.state = State::Escape,
                _ => {}
            },
            State::Escape => {
                self.code.clear();
                self.state = match byte {
                    b'[' => State::Control,
                    b']' => State::Command,
                    // An ESC again, as in the end of a command.
                    0x1b => State::Escape,
                    _ => State::Text,
                };
            }
            State::Control => match byte {
                0x40..=0x7e => {
                    self.state = State::Text;
                    match (byte, self.code.as_slice()) {
                        (b'm', _) => self.set_style(),
                        // Erases the line.
                        (b'K', b"2") => emit(Piece::Restart),
                        _ => {}
                    }
                }
                _ if self.code.len() < MAX_CODE_BYTES => self.code.push(byte),
                _ => self.state = State::Text,
            },
            State::Command => match byte {
                0x07 => self.state = State::Text,
                0x1b => self.state = State::Escape,
                _ => {}
            },
        }
    }

    /// `ESC [ 1 ; 31 m`.
    fn set_style(&mut self) {
        let code = String::from_utf8_lossy(&self.code).replace(':', ";");
        let mut numbers = code.split(';').map(|number| match number {
            "" => 0,
            number => number.parse().unwrap_or(u32::MAX),
        });
        while let Some(number) = numbers.next() {
            match number {
                0 => self.style = Style::default(),
                1 => self.style.bold = true,
                2 => self.style.dim = true,
                22 => (self.style.bold, self.style.dim) = (false, false),
                30..=37 => self.style.color = Some(base_color(number - 30)),
                39 => self.style.color = None,
                90 => self.style.color = Some(Color::Gray),
                91..=97 => self.style.color = Some(base_color(number - 90)),
                // 38 the text, 48 the background and 58 the underline, with a color of more bits.
                38 | 48 | 58 => {
                    let color = match numbers.next() {
                        Some(5) => numbers.next().and_then(indexed_color),
                        Some(2) => {
                            let mut part = || numbers.next().unwrap_or_default();
                            Some(nearest([part(), part(), part()]))
                        }
                        _ => None,
                    };
                    if number == 38 {
                        self.style.color = color;
                    }
                }
                _ => {}
            }
        }
    }
}

fn base_color(index: u32) -> Color {
    match index {
        0 => Color::Black,
        1 => Color::Red,
        2 => Color::Green,
        3 => Color::Yellow,
        4 => Color::Blue,
        5 => Color::Magenta,
        6 => Color::Cyan,
        _ => Color::White,
    }
}

/// A color of the table of 256: the 16 ones, a cube of 6 by 6 by 6, and grays.
fn indexed_color(index: u32) -> Option<Color> {
    Some(match index {
        0..=7 => base_color(index),
        8 => Color::Gray,
        9..=15 => base_color(index - 8),
        16..=231 => {
            let index = index - 16;
            nearest([index / 36, index / 6 % 6, index % 6].map(|level| level * 51))
        }
        232..=255 => nearest([(index - 232) * 10 + 8; 3]),
        _ => return None,
    })
}

/// The color closest in tone, so it follows the theme as the others do.
fn nearest(rgb: [u32; 3]) -> Color {
    let max = rgb.into_iter().max().unwrap_or_default();
    let min = rgb.into_iter().min().unwrap_or_default();
    if max.saturating_sub(min) < 40 {
        return match max {
            0..=50 => Color::Black,
            51..=190 => Color::Gray,
            _ => Color::White,
        };
    }
    let high = rgb.map(|part| part * 2 > max + min);
    match high {
        [true, false, false] => Color::Red,
        [false, true, false] => Color::Green,
        [true, true, false] => Color::Yellow,
        [false, false, true] => Color::Blue,
        [true, false, true] => Color::Magenta,
        [false, true, true] => Color::Cyan,
        _ => Color::White,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn console(bytes: &[u8]) -> Console {
        let mut console = Console::default();
        console.write(Stream::Out, bytes);
        console
    }

    fn texts(console: &Console) -> Vec<&str> {
        console.lines.iter().map(|line| &*line.text).collect()
    }

    #[test]
    fn lines_and_colors() {
        let console = console(b"plain \x1b[1;31mred\x1b[0m\r\n\n\x1b[32mok\x1b[39m!\n");
        assert_eq!(texts(&console), ["plain red", "", "ok!"]);
        let red = Style {
            color: Some(Color::Red),
            bold: true,
            dim: false,
        };
        assert_eq!(
            console.lines[0].spans,
            [Span {
                range: 6..9,
                style: red
            }]
        );
        assert_eq!(console.lines[2].spans[0].range, 0..2);
        assert_eq!(console.text(), "plain red\n\nok!\n");
    }

    #[test]
    fn cut_anywhere_it_reads_the_same() {
        let bytes = "añb \x1b[38;5;196mrojo\x1b[m\r\n\x1b]8;;http://x\x07link\x1b]8;;\x1b\\ fin\r\nuno\rdos\n"
            .as_bytes();
        let whole = console(bytes);
        assert_eq!(texts(&whole), ["añb rojo", "link fin", "dos"]);
        for cut in 0..bytes.len() {
            let mut parts = console(&bytes[..cut]);
            parts.write(Stream::Out, &bytes[cut..]);
            assert_eq!(parts.lines, whole.lines, "cut at {cut}");
        }
    }

    #[test]
    fn a_progress_bar_is_one_line() {
        let mut progress = console(b"10%\r20%");
        progress.write(Stream::Out, b"\r30%\x1b[2K40%\nend");
        assert_eq!(texts(&progress), ["40%", "end"]);
    }

    #[test]
    fn the_errors_do_not_cut_a_line_of_the_output() {
        let mut both = console(b"half");
        both.write(Stream::Err, b"\x1b[31merror\n");
        both.write(Stream::Out, b" more\n");
        assert_eq!(texts(&both), ["half", "error", " more"]);
        assert_eq!(both.lines[2].spans, []);
    }

    #[test]
    fn bytes_that_are_not_text() {
        assert_eq!(
            texts(&console(b"a\xff\xfeb\x00c\n")),
            ["a\u{fffd}\u{fffd}bc"]
        );
    }

    #[test]
    fn it_does_not_grow_without_end() {
        let mut many = Console::default();
        for index in 0..MAX_LINES + 5 {
            many.write(Stream::Out, format!("{index}\n").as_bytes());
        }
        assert_eq!(many.len(), MAX_LINES);
        assert_eq!(many.line(0).map(|line| &*line.text), Some("5"));
        let long = console("ñ".repeat(MAX_LINE_BYTES).as_bytes());
        assert_eq!(long.len(), 2);
    }

    #[test]
    fn colors_of_more_bits() {
        let color = |code: &str| {
            let line = console(format!("\x1b[{code}mx").as_bytes());
            line.lines[0]
                .spans
                .first()
                .and_then(|span| span.style.color)
        };
        assert_eq!(color("38;2;250;80;70"), Some(Color::Red));
        assert_eq!(color("38;5;33"), Some(Color::Blue));
        assert_eq!(color("38;5;244"), Some(Color::Gray));
        assert_eq!(color("38:5:2"), Some(Color::Green));
        assert_eq!(color("48;5;2"), None);
        assert_eq!(color("48;2;1;2;3;36"), Some(Color::Cyan));
    }
}
