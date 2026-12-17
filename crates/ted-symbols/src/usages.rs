//! Find usages (#175): the uses of a definition in the files of the folder, with the same rules
//! as go to definition. Every whole word occurrence of the name is a candidate; with the full
//! resolution it is a use when it resolves to one of the definitions, and a doubtful one when it
//! resolves to nothing. By name, every occurrence that is not a declaration is a use. Blocking:
//! the app runs it in the background, a batch of files at a time.

use std::ops::Range;
use std::path::{Path, PathBuf};

use telaio_syntax::{Language, file_symbols, reference_at};

use crate::{FileContext, SymbolIndex, Target};

/// The longest line text kept for a use: a minified file shows a piece around the name.
const MAX_LINE_BYTES: usize = 300;

/// One use of a definition in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Usage {
    /// The name in the whole text, in bytes.
    pub offset: Range<usize>,
    /// Its line, from 0.
    pub line: usize,
    /// The line, cut around the name when it is long.
    pub text: String,
    /// The name in [`Self::text`].
    pub range: Range<usize>,
    /// It resolves to the definition. `false`: the same name, which the full resolution could not
    /// tie to any definition.
    pub sure: bool,
}

/// How the uses are told apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UsageRules {
    /// Resolve each occurrence by its imports and types.
    pub full: bool,
    /// Without `full`, or when it finds nothing: count every occurrence.
    pub by_name: bool,
}

impl SymbolIndex {
    /// Every file the index holds, the files to look for uses in.
    pub fn indexed_paths(&self) -> Vec<PathBuf> {
        self.by_path.keys().cloned().collect()
    }

    /// The uses of `targets`, definitions named `name`, in `text`, the file at `path`. Their own
    /// declarations and any other declaration of the name are left out.
    pub fn usages_in(
        &self,
        path: &Path,
        text: &str,
        name: &str,
        targets: &[Target],
        rules: UsageRules,
    ) -> Vec<Usage> {
        let occurrences = whole_words(text, name);
        if occurrences.is_empty() {
            return Vec::new();
        }
        let language = Language::detect(path);
        let declared: Vec<Range<usize>> = self
            .by_path
            .get(path)
            .and_then(|&id| self.files.get(id)?.as_ref())
            .map(|file| {
                file.symbols
                    .iter()
                    .map(|symbol| symbol.name_range.clone())
                    .collect()
            })
            .unwrap_or_default();
        let context = rules.full.then(|| {
            let symbols = file_symbols(language, text).unwrap_or_default();
            FileContext {
                path: path.to_path_buf(),
                package: symbols.package,
                imports: symbols.imports,
            }
        });
        let mut usages = Vec::new();
        for offset in occurrences {
            if declared.contains(&offset) {
                continue;
            }
            let sure = match &context {
                Some(context) => match reference_at(language, text, offset.start) {
                    // A comment, a string, or a word the grammar does not see as a reference.
                    None => {
                        if rules.by_name {
                            Some(false)
                        } else {
                            None
                        }
                    }
                    // A parameter, a local variable or a declaration of the same name.
                    Some(reference) if reference.local.is_some() => None,
                    Some(reference) => {
                        // Sure when it resolves to the definitions alone; a guess among
                        // several of the name (an unknown receiver) is doubtful.
                        let resolved = self.resolve(context, &reference);
                        let ours = resolved
                            .iter()
                            .filter(|found| is_one_of(found, targets))
                            .count();
                        match (ours, resolved.len()) {
                            (_, 0) => Some(false),
                            (0, _) => None,
                            (ours, all) => Some(ours == all),
                        }
                    }
                },
                None => Some(true),
            };
            if let Some(sure) = sure {
                usages.push(usage(text, offset, sure));
            }
        }
        usages
    }
}

fn is_one_of(found: &Target, targets: &[Target]) -> bool {
    targets
        .iter()
        .any(|target| target.path == found.path && target.name_range == found.name_range)
}

/// The byte ranges of `name` in `text` as a whole word: not inside a longer identifier.
fn whole_words(text: &str, name: &str) -> Vec<Range<usize>> {
    if name.is_empty() {
        return Vec::new();
    }
    let is_word =
        |character: char| character.is_alphanumeric() || character == '_' || character == '$';
    text.match_indices(name)
        .map(|(start, _)| start..start + name.len())
        .filter(|range| {
            let before = text[..range.start].chars().next_back();
            let after = text[range.end..].chars().next();
            !before.is_some_and(is_word) && !after.is_some_and(is_word)
        })
        .collect()
}

/// The use at `offset` of `text`: its line number and the line, cut around it when long.
fn usage(text: &str, offset: Range<usize>, sure: bool) -> Usage {
    let start = text[..offset.start].rfind('\n').map_or(0, |at| at + 1);
    let end = text[offset.end..]
        .find('\n')
        .map_or(text.len(), |at| offset.end + at);
    let line = text[..start].matches('\n').count();
    let (mut from, mut to) = (start, end);
    if to - from > MAX_LINE_BYTES {
        from = offset.start.saturating_sub(MAX_LINE_BYTES / 2).max(start);
        to = (from + MAX_LINE_BYTES).min(end).max(offset.end);
        while !text.is_char_boundary(from) {
            from += 1;
        }
        while !text.is_char_boundary(to) {
            to += 1;
        }
    }
    let shown = text[from..to].trim_end_matches('\r');
    Usage {
        range: offset.start - from..(offset.end - from).min(shown.len()),
        offset,
        line,
        text: shown.to_string(),
        sure,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::tests::{java, write};
    use pretty_assertions::assert_eq;
    use ted_workspace::ExplorerFilter;

    #[test]
    fn whole_words_skip_longer_names() {
        let text = "save(saveAll); unsave save_ $save save";
        let found: Vec<&str> = whole_words(text, "save")
            .into_iter()
            .map(|range| &text[range])
            .collect();
        assert_eq!(found.len(), 2);
        assert_eq!(whole_words(text, "save")[1], 34..38);
    }

    #[test]
    fn java_uses_resolve_to_the_right_save() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let repository = write(
            root,
            "orders/OrderRepository.java",
            "package orders;\npublic class OrderRepository {\n    public void save(Order order) {}\n}\n",
        );
        write(
            root,
            "pay/PaymentRepository.java",
            "package pay;\npublic class PaymentRepository {\n    public void save(Object payment) {}\n}\n",
        );
        let service_text = "package orders;\n\
            import pay.PaymentRepository;\n\
            class OrderService {\n\
            \x20   OrderRepository orders;\n\
            \x20   PaymentRepository payments;\n\
            \x20   void place(Order order) {\n\
            \x20       orders.save(order);\n\
            \x20       payments.save(order);\n\
            \x20       // save it twice\n\
            \x20       unknown.save(order);\n\
            \x20   }\n\
            }\n";
        let service = write(root, "orders/OrderService.java", service_text);
        let index = SymbolIndex::build(&ExplorerFilter::new(root, &[]), root, java());
        let targets: Vec<Target> = index
            .definitions_named("save")
            .into_iter()
            .filter(|target| target.path == repository)
            .collect();
        let rules = UsageRules {
            full: true,
            by_name: false,
        };
        let found: Vec<(usize, bool)> = index
            .usages_in(&service, service_text, "save", &targets, rules)
            .into_iter()
            .map(|usage| (usage.line, usage.sure))
            .collect();
        assert_eq!(found, [(6, true), (9, false)]);
        // Its own declaration is not a use.
        let text = std::fs::read_to_string(&repository).unwrap();
        assert!(
            index
                .usages_in(&repository, &text, "save", &targets, rules)
                .is_empty()
        );
        // By name, every occurrence but the declarations, comments included.
        let by_name = UsageRules {
            full: false,
            by_name: true,
        };
        assert_eq!(
            index
                .usages_in(&service, service_text, "save", &targets, by_name)
                .len(),
            4
        );
    }

    #[test]
    fn a_long_line_is_cut_around_the_name() {
        let text = format!("{}save{}\n", "a ".repeat(400), " b".repeat(400));
        let found = usage(&text, 800..804, true);
        assert_eq!(found.line, 0);
        assert!(found.text.len() <= MAX_LINE_BYTES + 4);
        assert_eq!(&found.text[found.range.clone()], "save");
    }
}
