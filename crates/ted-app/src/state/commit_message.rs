//! A commit's message as the history shows it (#197): its subject apart from its body, and the
//! `#123` in it that link to their issue when the remote is on GitHub or GitLab.

use std::ops::Range;

/// The first line of `message` and the rest, without the blank lines between them.
pub fn split(message: &str) -> (&str, &str) {
    match message.split_once('\n') {
        Some((subject, body)) => (subject.trim_end(), body.trim_start_matches(['\n', '\r'])),
        None => (message.trim_end(), ""),
    }
}

/// The `#123` of `text`: the byte range of each, `#` included, and its number. A `#` counts
/// only at the start of a word (`a#1` and `&#38;` do not) and when the digits end the word.
pub fn issue_refs(text: &str) -> Vec<(Range<usize>, u64)> {
    let bytes = text.as_bytes();
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'&';
    let mut refs = Vec::new();
    let mut at = 0;
    while let Some(found) = text[at..].find('#') {
        let start = at + found;
        let digits = bytes[start + 1..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        let end = start + 1 + digits;
        let before = start.checked_sub(1).map(|index| bytes[index]);
        let after = bytes.get(end).copied();
        if digits > 0
            && !before.is_some_and(word)
            && !after.is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
            && let Ok(number) = text[start + 1..end].parse()
        {
            refs.push((start..end, number));
        }
        at = end.max(start + 1);
    }
    refs
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn the_subject_is_the_first_line() {
        assert_eq!(split("Fix it (#12)"), ("Fix it (#12)", ""));
        assert_eq!(
            split("Fix it\n\nThe body.\n\nMore."),
            ("Fix it", "The body.\n\nMore.")
        );
        assert_eq!(split("Fix it\r\n\r\nBody"), ("Fix it", "Body"));
    }

    #[test]
    fn issue_numbers_are_found_at_word_starts() {
        let text = "Closes #14, see #7. Not a#3, &#38; nor #x or #12b.";
        let found: Vec<u64> = issue_refs(text).into_iter().map(|(_, n)| n).collect();
        assert_eq!(found, vec![14, 7]);
        let (range, _) = &issue_refs("(#184)")[0];
        assert_eq!(&"(#184)"[range.clone()], "#184");
        assert!(issue_refs("# heading").is_empty());
    }
}
