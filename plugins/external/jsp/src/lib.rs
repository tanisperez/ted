//! JSP pages: the scriptlets, directives and EL expressions over the HTML of the page, and go to
//! definition on the files it includes and the classes it names.

use std::ops::Range;

use ted_plugin_api::{Analysis, Color, Document, Link, Plugin, Ted};

ted_plugin_api::export!(Jsp);

#[derive(Default)]
pub struct Jsp;

impl Plugin for Jsp {
    fn analyze(&mut self, document: &Document, _: &Ted) -> Analysis {
        let mut analysis = Analysis::default();
        let mut page = Page {
            text: document.text,
            analysis: &mut analysis,
            painted: 0,
        };
        page.elements();
        page.links();
        analysis
    }
}

/// The words of Java painted as keywords in a scriptlet.
const JAVA_KEYWORDS: [&str; 40] = [
    "abstract",
    "boolean",
    "break",
    "byte",
    "case",
    "catch",
    "char",
    "class",
    "continue",
    "default",
    "do",
    "double",
    "else",
    "enum",
    "extends",
    "final",
    "finally",
    "float",
    "for",
    "if",
    "implements",
    "import",
    "instanceof",
    "int",
    "interface",
    "long",
    "new",
    "private",
    "protected",
    "public",
    "return",
    "short",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "try",
    "void",
    "while",
];

/// The words of EL painted as keywords.
const EL_KEYWORDS: [&str; 13] = [
    "and",
    "or",
    "not",
    "eq",
    "ne",
    "lt",
    "gt",
    "le",
    "ge",
    "empty",
    "div",
    "mod",
    "instanceof",
];

/// The attributes that name a file: `<%@ include file="..." %>` and `<jsp:include page="..."/>`.
const FILE_ATTRIBUTES: [&str; 2] = ["file", "page"];

struct Page<'a> {
    text: &'a str,
    analysis: &'a mut Analysis,
    /// Up to where the text is colored.
    painted: usize,
}

impl Page<'_> {
    /// Colors `range`. Between the start of an element and its end, what gets no color is plain
    /// text and not what the grammar of HTML sees there.
    fn color(&mut self, range: Range<usize>, color: Color) {
        self.analysis.color(self.painted..range.start, Color::Plain);
        self.painted = range.end;
        self.analysis.color(range, color);
    }

    /// Where `end` is after `from`, itself included, and whether it is there: an element without
    /// it runs to the end of the page.
    fn end_of(&self, from: usize, end: &str) -> (usize, bool) {
        match self.text.get(from..).and_then(|rest| rest.find(end)) {
            Some(found) => (from + found + end.len(), true),
            None => (self.text.len(), false),
        }
    }

    /// The scriptlets (`<% %>`, `<%= %>`, `<%! %>`), directives (`<%@ page %>`), comments
    /// (`<%-- --%>`) and EL expressions (`${ }`, `#{ }`).
    fn elements(&mut self) {
        let mut at = 0;
        while let Some(found) = self.text[at..].find(['<', '$', '#']) {
            let start = at + found;
            let rest = &self.text[start..];
            self.painted = start;
            at = if rest.starts_with("<%--") {
                let (end, _) = self.end_of(start + 4, "--%>");
                self.color(start..end, Color::Comment);
                end
            } else if rest.starts_with("<%") {
                let open = match rest.as_bytes().get(2) {
                    Some(b'@' | b'=' | b'!') => start + 3,
                    _ => start + 2,
                };
                let (end, closed) = self.end_of(open, "%>");
                let inside = open..if closed { end - 2 } else { end };
                self.color(start..open, Color::Keyword);
                match rest.starts_with("<%@") {
                    true => self.directive(inside.clone()),
                    false => self.code(inside.clone(), &JAVA_KEYWORDS),
                }
                self.color(inside.end..end, Color::Keyword);
                end
            } else if rest.starts_with("${") || rest.starts_with("#{") {
                let (end, closed) = self.end_of(start + 2, "}");
                let inside = start + 2..if closed { end - 1 } else { end };
                self.color(start..start + 2, Color::Keyword);
                self.code(inside.clone(), &EL_KEYWORDS);
                self.color(inside.end..end, Color::Keyword);
                end
            } else {
                start + 1
            };
        }
    }

    /// `page import="a.b.C"`: the directive as a keyword, attribute names as attributes, values
    /// as strings.
    fn directive(&mut self, range: Range<usize>) {
        let bytes = self.text.as_bytes();
        let mut i = range.start;
        let mut first = true;
        while i < range.end {
            let c = bytes[i];
            let start = i;
            if c == b'"' || c == b'\'' {
                i = self.text[i + 1..range.end]
                    .find(c as char)
                    .map_or(range.end, |found| start + 1 + found + 1);
                self.color(start..i, Color::String);
            } else if is_word(c) {
                while i < range.end && (is_word(bytes[i]) || matches!(bytes[i], b'-' | b':')) {
                    i += 1;
                }
                let color = match first {
                    true => Color::Keyword,
                    false => Color::Attribute,
                };
                first = false;
                self.color(start..i, color);
            } else {
                i += 1;
            }
        }
    }

    /// Java in a scriptlet, or an EL expression: keywords, strings, numbers, calls as functions,
    /// capitalized names as types and the rest as variables.
    fn code(&mut self, range: Range<usize>, keywords: &[&str]) {
        let bytes = &self.text.as_bytes()[..range.end];
        let mut i = range.start;
        while i < range.end {
            let c = bytes[i];
            let start = i;
            if bytes[i..].starts_with(b"//") {
                i = self.text[i..range.end]
                    .find('\n')
                    .map_or(range.end, |found| start + found);
                self.color(start..i, Color::Comment);
            } else if bytes[i..].starts_with(b"/*") {
                i = self.text[i + 2..range.end]
                    .find("*/")
                    .map_or(range.end, |found| start + 2 + found + 2);
                self.color(start..i, Color::Comment);
            } else if c == b'"' || c == b'\'' {
                i += 1;
                while i < range.end && bytes[i] != c {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i = (i + 1).min(range.end);
                while !self.text.is_char_boundary(i) {
                    i += 1;
                }
                self.color(start..i, Color::String);
            } else if c.is_ascii_digit() {
                while i < range.end && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'.') {
                    i += 1;
                }
                self.color(start..i, Color::Number);
            } else if is_word(c) {
                while i < range.end && is_word(bytes[i]) {
                    i += 1;
                }
                let word = &self.text[start..i];
                let color = match word {
                    _ if keywords.contains(&word) => Color::Keyword,
                    "true" | "false" => Color::Boolean,
                    "null" => Color::Constant,
                    _ if self.text[i..range.end].trim_start().starts_with('(') => Color::Function,
                    _ if c.is_ascii_uppercase() => Color::Type,
                    _ => Color::Variable,
                };
                self.color(start..i, color);
            } else {
                i += 1;
            }
        }
    }

    /// The files of the includes, and every capitalized name as a type: ted only follows the ones
    /// the open folder has.
    fn links(&mut self) {
        let mut at = 0;
        while let Some(found) = self.text[at..].find(|c: char| c == '"' || is_name(c)) {
            let start = at + found;
            if self.text[start..].starts_with('"') {
                at = start + 1;
                if let Some(path) = self.included(at) {
                    let range = at..at + path.len();
                    at = range.end + 1;
                    self.analysis.link(range, Link::File(path.to_string()));
                }
                continue;
            }
            let rest = &self.text[start..];
            let name = &rest[..rest.find(|c| !is_name(c)).unwrap_or(rest.len())];
            at = start + name.len();
            if name.starts_with(char::is_uppercase) {
                (self.analysis).link(start..at, Link::Type(name.to_string()));
            }
        }
    }

    /// The path of an include whose text starts at `start`, after its quote.
    fn included(&self, start: usize) -> Option<&str> {
        let name = self.text[..start - 1].trim_end().strip_suffix('=')?;
        let name = name.trim_end();
        if !FILE_ATTRIBUTES.iter().any(|file| name.ends_with(file)) {
            return None;
        }
        let path = &self.text[start..];
        let path = &path[..path.find(['"', '\n'])?];
        let fixed = !path.is_empty() && !path.contains("${") && !path.contains("<%");
        fixed.then_some(path)
    }
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn analyze(text: &str) -> Analysis {
        Jsp.analyze(&Document::new("jsp", text), &Ted::default())
    }

    fn colors(text: &str) -> Vec<(&str, Color)> {
        (analyze(text).colors.into_iter())
            .map(|(range, color)| (&text[range], color))
            .collect()
    }

    #[test]
    fn scriptlets_and_expressions() {
        use Color::*;
        assert_eq!(
            colors("<%-- c --%><b><%= user.getName() %></b>${cart.total}"),
            [
                ("<%-- c --%>", Comment),
                ("<%=", Keyword),
                (" ", Plain),
                ("user", Variable),
                (".", Plain),
                ("getName", Function),
                ("() ", Plain),
                ("%>", Keyword),
                ("${", Keyword),
                ("cart", Variable),
                (".", Plain),
                ("total", Variable),
                ("}", Keyword),
            ]
        );
    }

    #[test]
    fn a_directive() {
        use Color::*;
        let found: Vec<_> = colors("<%@ page import=\"a.B\" %>\n")
            .into_iter()
            .filter(|(_, color)| *color != Plain)
            .collect();
        assert_eq!(
            found,
            [
                ("<%@", Keyword),
                ("page", Keyword),
                ("import", Attribute),
                ("\"a.B\"", String),
                ("%>", Keyword),
            ]
        );
    }

    #[test]
    fn includes_and_classes() {
        let page = "<%@ page import=\"codes.tanis.Order\" %>\n<%@ include file=\"header.jspf\" %>\n\
                    <% Order order = new Order(); %>\n<jsp:include page=\"/WEB-INF/footer.jsp\"/>\n\
                    <jsp:include page=\"${other}\"/>\n";
        let links: Vec<_> = (analyze(page).links.into_iter())
            .map(|(range, link)| (&page[range], link))
            .collect();
        let order = ("Order", Link::Type("Order".into()));
        assert_eq!(
            links,
            [
                order.clone(),
                ("header.jspf", Link::File("header.jspf".into())),
                order.clone(),
                order,
                (
                    "/WEB-INF/footer.jsp",
                    Link::File("/WEB-INF/footer.jsp".into())
                ),
            ]
        );
    }

    /// A page being written, cut anywhere, and with characters of several bytes.
    #[test]
    fn cut_anywhere() {
        let page = "<%@ include file=\"ñ.jspf\" %><%-- ñ --%><% s = \"\\ñ\" + 'é' /* ñ */ + 12.5f; // ñ\n\
                    %>#{ñ eq \"ñ\"} <p title=\"${x}\">";
        for start in 0..page.len() {
            for end in start..=page.len() {
                let Some(text) = page.get(start..end) else {
                    continue;
                };
                let analysis = analyze(text);
                let ranges = analysis.colors.iter().map(|(range, _)| range);
                let mut last = 0;
                for range in ranges {
                    assert!(range.start >= last && text.get(range.clone()).is_some());
                    last = range.end;
                }
            }
        }
    }
}
