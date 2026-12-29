//! The messages of ted and their answers, for [`export!`](crate::export).

use serde::Deserialize;

use crate::Plugin;

/// The plugin with its message and its answer, which stay in memory until the next message.
#[derive(Default)]
pub struct Guest<P> {
    plugin: P,
    message: Vec<u8>,
    answer: Vec<u8>,
}

/// The first line of a message. What follows it depends on its type.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Header {
    Analyze { language: String },
}

impl<P: Plugin> Guest<P> {
    /// Where ted writes its next message, of `len` bytes.
    pub fn message(&mut self, len: usize) -> &mut [u8] {
        self.message.clear();
        self.message.resize(len, 0);
        &mut self.message
    }

    /// Handles the message. A message of a later ted that this API does not know gets `{}`.
    pub fn handle(&mut self) -> &[u8] {
        self.answer.clear();
        let text = std::str::from_utf8(&self.message).unwrap_or_default();
        let (header, body) = text.split_once('\n').unwrap_or((text, ""));
        match serde_json::from_str(header) {
            Ok(Header::Analyze { language }) => {
                (self.plugin.analyze(&language, body)).write(&mut self.answer);
            }
            Err(_) => self.answer.extend_from_slice(b"{}"),
        }
        &self.answer
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{Analysis, Color, Link};

    /// Colors the whole text and links it to a file named as the language.
    #[derive(Default)]
    struct Whole;

    impl Plugin for Whole {
        fn analyze(&mut self, language: &str, text: &str) -> Analysis {
            let mut analysis = Analysis::default();
            analysis.color(0..text.len(), Color::Type);
            analysis.link(1..2, Link::File(language.into()));
            analysis
        }
    }

    fn answer(guest: &mut Guest<Whole>, message: &str) -> Vec<u8> {
        (guest.message(message.len())).copy_from_slice(message.as_bytes());
        guest.handle().to_vec()
    }

    #[test]
    fn an_analysis() {
        let mut guest = Guest::default();
        let message = "{\"type\":\"analyze\",\"language\":\"a\\\"b\"}\nab\ncd";
        let mut expected = b"{\"links\":[[1,2,\"file\",\"a\\\"b\"]]}\n".to_vec();
        for number in [0u32, 5, 9] {
            expected.extend(number.to_le_bytes());
        }
        assert_eq!(answer(&mut guest, message), expected);
        // The next one starts again.
        assert_eq!(answer(&mut guest, message), expected);
    }

    #[test]
    fn a_message_of_another_ted() {
        let mut guest = Guest::default();
        assert_eq!(answer(&mut guest, "{\"type\":\"dance\"}\n"), b"{}");
        assert_eq!(answer(&mut guest, ""), b"{}");
    }
}
