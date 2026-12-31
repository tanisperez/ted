//! The targets of a Makefile, read from its text. Nothing is expanded: only make can do it, and it
//! may run programs for that. So the targets with a variable in their name are left out.

/// A target that `make` can be asked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    /// From 1.
    pub line: usize,
    /// What its line says after `##`, which many Makefiles use for their help.
    pub help: String,
    /// The first command of its recipe.
    pub command: String,
    /// What it needs before.
    pub needs: String,
}

impl Target {
    /// What tells the user the most about it.
    pub fn detail(&self) -> &str {
        [&self.help, &self.command, &self.needs]
            .into_iter()
            .find(|text| !text.is_empty())
            .map_or("", |text| text.as_str())
    }
}

/// The words that start a line that is not a rule, whatever follows.
const DIRECTIVES: [&str; 15] = [
    "-include", "define", "else", "endif", "export", "ifdef", "ifeq", "ifndef", "ifneq", "include",
    "override", "private", "sinclude", "undefine", "unexport",
];

/// The targets of `text`, in its order. One with several rules is in the line of the first that
/// has a recipe.
pub fn targets(text: &str) -> Vec<Target> {
    let mut targets: Vec<Target> = Vec::new();
    // The targets of the last rule, whose recipe comes next.
    let mut rule: Vec<Target> = Vec::new();
    let mut prefix = '\t';
    let mut defines = 0;
    for (line, text) in logical_lines(text) {
        let first = text.split_whitespace().next().unwrap_or_default();
        if defines > 0 {
            match first {
                "define" => defines += 1,
                "endef" => defines -= 1,
                _ => {}
            }
            continue;
        }
        if let Some(recipe) = text.strip_prefix(prefix) {
            let command = command(recipe);
            for target in rule.iter_mut().filter(|target| target.command.is_empty()) {
                target.command = command.clone();
            }
            continue;
        }
        let (code, comment) = split_comment(&text);
        // An empty line or a comment can go in the middle of a recipe, and so can a condition.
        if code.trim().is_empty()
            || matches!(first, "else" | "endif")
            || first.starts_with("if") && DIRECTIVES.contains(&first)
        {
            continue;
        }
        add(&mut targets, &mut rule);
        if DIRECTIVES.contains(&first) {
            // `override define` too.
            defines += usize::from(code.split_whitespace().take(3).any(|word| word == "define"));
            continue;
        }
        if let Some(value) = code.trim_start().strip_prefix(".RECIPEPREFIX") {
            let value = value.trim_start_matches([' ', ':', '?', '=']);
            prefix = value.chars().next().unwrap_or('\t');
            continue;
        }
        rule = read_rule(code, comment, line);
    }
    add(&mut targets, &mut rule);
    targets
}

/// Adds the targets of a rule that has ended.
fn add(targets: &mut Vec<Target>, rule: &mut Vec<Target>) {
    for target in rule.drain(..) {
        let known = targets.iter_mut().find(|known| known.name == target.name);
        match known {
            None => targets.push(target),
            Some(known) => {
                if known.command.is_empty() && !target.command.is_empty() {
                    known.line = target.line;
                    known.command = target.command;
                }
                if known.help.is_empty() {
                    known.help = target.help;
                }
            }
        }
    }
}

/// The lines of `text` with the ones that end in `\` joined, each with the number of its first one.
fn logical_lines(text: &str) -> impl Iterator<Item = (usize, String)> {
    let mut lines = text.lines().zip(1..);
    std::iter::from_fn(move || {
        let (mut last, number) = lines.next()?;
        let mut whole = String::new();
        loop {
            let slashes = last.len() - last.trim_end_matches('\\').len();
            if slashes % 2 == 0 {
                whole.push_str(last);
                break;
            }
            whole.push_str(last[..last.len() - 1].trim_end());
            whole.push(' ');
            match lines.next() {
                Some((next, _)) => last = next.trim_start(),
                None => break,
            }
        }
        Some((number, whole))
    })
}

/// A line without its comment, and what the comment says if it starts with `##`.
fn split_comment(line: &str) -> (&str, &str) {
    let mut escaped = false;
    for (at, c) in line.char_indices() {
        if c == '#' && !escaped {
            let help = line[at..].strip_prefix("##").unwrap_or_default();
            return (&line[..at], help.trim());
        }
        escaped = c == '\\' && !escaped;
    }
    (line, "")
}

/// A line of a recipe as the shell gets it. Empty for a comment.
fn command(recipe: &str) -> String {
    let text = recipe.trim().trim_start_matches(['@', '-', '+', ' ', '\t']);
    match text.starts_with('#') {
        true => String::new(),
        false => text.to_string(),
    }
}

/// The targets of a line, if it is a rule: not the ones that `make` cannot be asked for.
fn read_rule(code: &str, help: &str, line: usize) -> Vec<Target> {
    // Before the colon, an `=` makes it a variable. After it, one that is only for the target.
    let Some((colon, ':')) = find(code, &[':', '=']) else {
        return Vec::new();
    };
    let rest = code[colon..].trim_start_matches(':');
    if rest.starts_with('=') {
        return Vec::new();
    }
    let (needs, recipe) = match find(rest, &[';', '=']) {
        Some((_, '=')) => return Vec::new(),
        Some((at, _)) => (&rest[..at], &rest[at + 1..]),
        None => (rest, ""),
    };
    let needs = needs.split_whitespace().collect::<Vec<_>>().join(" ");
    // `a b &: c` makes both at once.
    let names = code[..colon].trim_end().trim_end_matches('&');
    names
        .split_whitespace()
        .filter(|name| can_be_asked(name, !needs.is_empty()))
        .map(|name| Target {
            name: name.to_string(),
            line,
            help: help.to_string(),
            command: command(recipe),
            needs: needs.clone(),
        })
        .collect()
}

/// The first of `wanted` in `text` out of the variables and the functions, as `$(SRC:.c=.o)`.
fn find(text: &str, wanted: &[char]) -> Option<(usize, char)> {
    let mut depth = 0;
    let mut last = ' ';
    for (at, c) in text.char_indices() {
        match c {
            '(' | '{' if depth > 0 || last == '$' => depth += 1,
            ')' | '}' if depth > 0 => depth -= 1,
            _ if depth == 0 && last != '\\' && wanted.contains(&c) => return Some((at, c)),
            _ => {}
        }
        last = c;
    }
    None
}

/// Whether `make name` runs a target with that very name.
fn can_be_asked(name: &str, needs: bool) -> bool {
    // make would take it for an option.
    if name.starts_with('-') || name.contains(['$', '%', '*', '?', '[', '(', ')', '\\']) {
        return false;
    }
    match name.strip_prefix('.') {
        // `.PHONY` and the others of make, and `.c.o`, which is for every file of a kind.
        Some(rest) if !name.contains('/') => {
            !rest.starts_with(|first: char| first.is_ascii_uppercase())
                && (needs || !rest.contains('.'))
        }
        _ => true,
    }
}
