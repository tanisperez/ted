//! The colors and the links of a text.

use std::ops::Range;

/// What a piece of text is. ted paints it with the colors of its theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Color {
    /// Without color. It hides the one of the grammar.
    Plain = 0,
    Comment = 1,
    Keyword = 2,
    /// A keyword that changes the flow of the program, as `if` or `return`.
    Control = 3,
    Function = 4,
    Property = 5,
    Attribute = 6,
    String = 7,
    Number = 8,
    Type = 9,
    Boolean = 10,
    Constant = 11,
    Tag = 12,
    Variable = 13,
    /// `this`, `self`.
    BuiltinVariable = 14,
}

/// Where go to definition goes from a piece of text. ted looks for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// A path from the folder of the file or, with `/` at the start, from the nearest folder
    /// above that has it.
    File(String),
    /// The name of a class or another type of the open folder.
    Type(String),
    /// The name of anything declared in the open folder.
    Name(String),
}

/// The colors and the links of a text. The ranges are in bytes, and have to be added in order and
/// without overlaps: ted leaves out the others.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Analysis {
    pub colors: Vec<(Range<usize>, Color)>,
    pub links: Vec<(Range<usize>, Link)>,
}

impl Analysis {
    /// Colors a piece of text, over the colors of the grammar. An empty one is ignored.
    pub fn color(&mut self, range: Range<usize>, color: Color) {
        if !range.is_empty() {
            self.colors.push((range, color));
        }
    }

    pub fn link(&mut self, range: Range<usize>, link: Link) {
        self.links.push((range, link));
    }

    /// The answer to ted: a line of JSON with the links, and the colors in binary.
    pub(crate) fn write(&self, answer: &mut Vec<u8>) {
        let links: Vec<_> = self
            .links
            .iter()
            .map(|(range, link)| {
                let (kind, target) = match link {
                    Link::File(target) => ("file", target),
                    Link::Type(target) => ("type", target),
                    Link::Name(target) => ("name", target),
                };
                (range.start, range.end, kind, target)
            })
            .collect();
        let head = serde_json::json!({ "links": links });
        answer.extend_from_slice(head.to_string().as_bytes());
        answer.push(b'\n');
        answer.reserve(self.colors.len() * 12);
        for (range, color) in &self.colors {
            for number in [range.start as u32, range.end as u32, *color as u32] {
                answer.extend_from_slice(&number.to_le_bytes());
            }
        }
    }
}
