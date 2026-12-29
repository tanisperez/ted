//! What Ctrl underlines, and what the name under the cursor refers to, with the index
//! (`ted_symbols::SymbolIndex`) and the rules of each language.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use gpui_kit::App;
use ted_symbols::{FileContext, SymbolIndex, Target, outline};
use telaio_editor::EditorState;
use telaio_syntax::{ConfigTarget, Language, file_symbols, reference_at};

use crate::navigation::{is_link, word_at};
use crate::settings::Resolution;

/// The index of the open folder, shared with the link providers of the editors. `None` while it
/// is built and in file mode.
pub type SharedIndex = Arc<RwLock<Option<SymbolIndex>>>;

/// How each language finds its definitions, from the settings (#170), shared with the link
/// providers. Empty while go to definition is off.
pub(crate) type SharedResolutions = Arc<RwLock<HashMap<Language, Resolution>>>;

/// Up to this size a POM or a pipeline underlines its references under Ctrl.
const CONFIG_LINK_MAX_BYTES: usize = 512 * 1024;

/// What a Ctrl+click found.
pub(crate) enum Found {
    /// A parameter or a local variable of the same file: its name.
    Local(Range<usize>),
    Targets(Vec<Target>),
    /// The name is a declaration itself: its uses and what implements it are shown (#216).
    Declaration,
    /// The declaration of a parameter or a local variable: nowhere to go.
    Nowhere,
    /// Nothing named so: the name, for the notice.
    Nothing(String),
}

/// The link provider of every editor: the identifier under the pointer, when go to definition
/// works in its language and it may have a definition ([`is_link`]). A language resolved by
/// name only links the names the index knows.
pub(crate) fn link_provider(
    shared: &SharedIndex,
    resolutions: &SharedResolutions,
) -> impl Fn(&EditorState, usize, &App) -> Option<Range<usize>> + 'static {
    let shared = Arc::clone(shared);
    let resolutions = Arc::clone(resolutions);
    move |state, offset, _| {
        let resolution = resolutions
            .read()
            .ok()?
            .get(&state.syntax.language)
            .copied()?;
        let buffer = &state.buffer;
        // A POM or a pipeline: what its references point at, read on the whole text,
        // which is small; past a bound, nothing.
        let language = state.syntax.language;
        // What the plugin of the language found, and the index knows.
        if let Language::Custom(_) = language {
            let (range, target) = state.syntax.link_at(offset)?;
            let link = match target {
                ConfigTarget::File(_) => true,
                ConfigTarget::Type(name) | ConfigTarget::Name(name) => shared
                    .read()
                    .ok()
                    .and_then(|index| index.as_ref().map(|index| index.has_name(&name)))
                    .unwrap_or(false),
            };
            return link.then_some(range);
        }
        if ted_symbols::is_config(language) {
            if buffer.len() > CONFIG_LINK_MAX_BYTES {
                return None;
            }
            let text = buffer.rope().to_string();
            let (range, target) = telaio_syntax::config_reference_at(language, &text, offset)?;
            let link = match target {
                ConfigTarget::File(_) => true,
                ConfigTarget::Type(name) | ConfigTarget::Name(name) => {
                    telaio_syntax::config_symbols(language, &text)
                        .iter()
                        .any(|symbol| symbol.name == name && symbol.name_range != range)
                        || shared
                            .read()
                            .ok()
                            .and_then(|index| index.as_ref().map(|index| index.has_name(&name)))
                            .unwrap_or(false)
                }
            };
            return link.then_some(range);
        }
        let position = buffer.offset_to_position(offset);
        let line_start = buffer.line_to_byte(position.line);
        let line = buffer.line(position.line).to_string();
        let range = word_at(&line, offset - line_start)?;
        let word = &line[range.clone()];
        let known = shared
            .read()
            .ok()
            .and_then(|index| index.as_ref().map(|index| index.has_name(word)))
            .unwrap_or(false);
        let link = if resolution.full {
            is_link(state.syntax.language, word, known)
        } else {
            known
        };
        link.then(|| line_start + range.start..line_start + range.end)
    }
}

/// Finds what the identifier at `offset` of `text` refers to: with the full resolution first
/// when `resolution` has it, then by name when it has that and nothing was found. `link` is the
/// one of the syntax tree at `offset`, for the languages of the plugins. Blocking.
pub(crate) fn find_definition(
    shared: &SharedIndex,
    resolution: Resolution,
    language: Language,
    text: &str,
    offset: usize,
    link: Option<ConfigTarget>,
    path: PathBuf,
) -> Found {
    // The language of a plugin: `link`, what the plugin found at `offset`.
    if let Language::Custom(_) = language {
        let Some(link) = link else {
            return Found::Nothing(word_around(text, offset).unwrap_or_default());
        };
        let index = shared.read().ok();
        let index = index.as_ref().and_then(|index| index.as_ref());
        let root = index.map(SymbolIndex::root);
        return match ted_symbols::link_definition(index, root, &link, &path) {
            Ok(targets) => Found::Targets(targets),
            Err(name) => Found::Nothing(name),
        };
    }
    // A POM or a pipeline: its own references, to a name or to a file (#177, #178).
    if ted_symbols::is_config(language) {
        let found = shared.read().ok().and_then(|index| {
            let index = index.as_ref();
            ted_symbols::config_definition(
                index,
                index.map(SymbolIndex::root),
                language,
                text,
                offset,
                &path,
            )
        });
        return match found {
            Some(Ok(targets)) => Found::Targets(targets),
            Some(Err(name)) => Found::Nothing(name),
            None => Found::Nothing(word_around(text, offset).unwrap_or_default()),
        };
    }
    if declaration_at(shared, language, text, offset, &path).is_some() {
        return Found::Declaration;
    }
    let mut name = word_around(text, offset).unwrap_or_default();
    if resolution.full
        && let Some(reference) = reference_at(language, text, offset)
    {
        if let Some(local) = reference.local.clone() {
            return match local == reference.range {
                true => Found::Nowhere,
                false => Found::Local(local),
            };
        }
        let symbols = file_symbols(language, text).unwrap_or_default();
        let from = FileContext {
            path: path.clone(),
            package: symbols.package,
            imports: symbols.imports,
        };
        let targets = shared
            .read()
            .ok()
            .and_then(|index| index.as_ref().map(|index| index.resolve(&from, &reference)))
            .unwrap_or_default();
        if !targets.is_empty() {
            return Found::Targets(targets);
        }
        name = reference.name;
    }
    if resolution.by_name && !name.is_empty() {
        let targets = shared
            .read()
            .ok()
            .and_then(|index| {
                index
                    .as_ref()
                    .map(|index| index.resolve_by_name(&path, &name))
            })
            .unwrap_or_default();
        if !targets.is_empty() {
            return Found::Targets(targets);
        }
    }
    Found::Nothing(name)
}

/// What Find usages looks for (#175): the declaration under the cursor itself, or what the name
/// at the cursor resolves to. `Err` with the name when it is a local variable or resolves to
/// nothing. Blocking.
pub(crate) fn usage_target(
    shared: &SharedIndex,
    resolution: Resolution,
    language: Language,
    text: &str,
    offset: usize,
    link: Option<ConfigTarget>,
    path: PathBuf,
) -> Result<(String, Vec<Target>), String> {
    let name = word_around(text, offset).unwrap_or_default();
    if name.is_empty() {
        return Err(name);
    }
    // On a declaration: that one.
    if let Some(declared) = declaration_at(shared, language, text, offset, &path) {
        return Ok((name, vec![declared]));
    }
    match find_definition(shared, resolution, language, text, offset, link, path) {
        Found::Targets(targets) => Ok((name, targets)),
        _ => Err(name),
    }
}

/// The definition whose name is at `offset` of `text`, as the index has it: the text may have
/// changed since the file was saved, so its place there may be another one. A declaration not
/// saved yet, as the text has it. `None` when `offset` is not on a declaration. Blocking.
fn declaration_at(
    shared: &SharedIndex,
    language: Language,
    text: &str,
    offset: usize,
    path: &Path,
) -> Option<Target> {
    if ted_symbols::is_config(language) {
        return None;
    }
    let symbol = outline(language, text)
        .into_iter()
        .find(|symbol| symbol.name_range.start <= offset && offset <= symbol.name_range.end)?;
    let indexed = shared.read().ok().and_then(|index| {
        index
            .as_ref()?
            .definitions_named(&symbol.name)
            .into_iter()
            .filter(|target| {
                target.path == path
                    && target.container == symbol.container
                    && target.signature == symbol.signature
            })
            .min_by_key(|target| target.name_range.start.abs_diff(symbol.name_range.start))
    });
    Some(indexed.unwrap_or(Target {
        path: path.to_path_buf(),
        line: symbol.line,
        name_range: symbol.name_range,
        kind: symbol.kind,
        signature: symbol.signature,
        container: symbol.container,
    }))
}

/// The identifier around `offset` of `text`, for a language resolved by name.
fn word_around(text: &str, offset: usize) -> Option<String> {
    let offset = offset.min(text.len());
    let start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
    let end = text[offset..]
        .find('\n')
        .map_or(text.len(), |at| offset + at);
    let range = word_at(&text[start..end], offset - start)?;
    Some(text[start + range.start..start + range.end].to_string())
}
