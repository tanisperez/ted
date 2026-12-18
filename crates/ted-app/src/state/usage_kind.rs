//! Whether a use of a name writes it or reads it (#184), for the two colors of the highlight in
//! the open file. A guess from the characters around the name, the same for every language: an
//! assignment operator after it (`=`, `+=`, `<<=`, ...), or `++` and `--` next to it. Anything
//! else, a call, a comparison or an argument, is a read.

/// Whether the name at `range` of `text` is written there.
pub fn is_write(text: &str, range: std::ops::Range<usize>) -> bool {
    let (Some(before), Some(after)) = (text.get(..range.start), text.get(range.end..)) else {
        return false;
    };
    let after = after.trim_start_matches([' ', '\t']);
    let before = before.trim_end_matches([' ', '\t']);
    if after.starts_with("++") || after.starts_with("--") {
        return true;
    }
    if before.ends_with("++") || before.ends_with("--") {
        return true;
    }
    const COMPOUND: [&str; 12] = [
        "+=", "-=", "*=", "/=", "%=", "|=", "&=", "^=", "<<=", ">>=", "??=", "**=",
    ];
    if COMPOUND.iter().any(|operator| after.starts_with(operator)) {
        return true;
    }
    // A plain `=`, not `==`, `===` or `=>`.
    after.starts_with('=') && !after.starts_with("==") && !after.starts_with("=>")
}

#[cfg(test)]
#[allow(clippy::expect_used)]
mod tests {
    use super::*;

    fn write(text: &str, name: &str) -> bool {
        let start = text.find(name).expect("name in text");
        is_write(text, start..start + name.len())
    }

    #[test]
    fn assignments_and_increments_write() {
        assert!(write("total = 0;", "total"));
        assert!(write("total += price;", "total"));
        assert!(write("mask <<= 2;", "mask"));
        assert!(write("count++;", "count"));
        assert!(write("--count;", "count"));
        assert!(write("this.order = order;", "order"));
    }

    #[test]
    fn calls_comparisons_and_arrows_read() {
        assert!(!write("repository.save(order);", "save"));
        assert!(!write("if total == 0 {", "total"));
        assert!(!write("total === 0", "total"));
        assert!(!write("map(total => total)", "total"));
        assert!(!write("return total;", "total"));
        assert!(!write("a - total", "total"));
    }
}
