//! Go to definition (#168): Ctrl+click (Cmd+click on macOS) or F12 on an identifier opens its
//! definition, Alt+Left and Alt+Right (Ctrl+- and Ctrl+Shift+- on macOS) go back and forward.
//!
//! The index of the open folder (`ted_symbols::SymbolIndex`) is built on the background executor
//! when the folder opens and kept fresh with ted's own saves and a watcher of its folders (#192). Every editor gets a link provider
//! ([`AppView::link_provider`]) that underlines the identifier under the pointer while Ctrl is
//! held; a click sends `EditorEvent::FollowLink`. Resolving parses the editor's text in the
//! background ([`telaio_syntax::reference_at`]) and asks the index; one definition opens at once,
//! several open a picker under the word.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_symbols::{FileContext, SymbolIndex, Target, outline};
use ted_workspace::{ExplorerFilter, FolderWatcher};
use telaio_editor::EditorState;
use telaio_editor::views::editor::EditorView;
use telaio_syntax::{ConfigTarget, Language, file_symbols, reference_at};

use super::root::AppView;
use crate::actions::{GoToDefinition, NavigateBack, NavigateForward};
use crate::state::definitions::{Location, NavHistory, is_link, word_at};
use crate::state::features::Resolution;
use crate::theme::{Palette, PaletteExt};

/// The index of the open folder, shared with the link providers of the editors. `None` while it
/// is built and in file mode.
pub(crate) type SharedIndex = Arc<RwLock<Option<SymbolIndex>>>;

/// How each language finds its definitions, from the settings (#170), shared with the link
/// providers. Empty while go to definition is off.
pub(crate) type SharedResolutions = Arc<RwLock<HashMap<Language, Resolution>>>;

/// The status bar says the index is being built only past this, so a small folder never flashes
/// it.
const SHOW_BUILDING_AFTER: Duration = Duration::from_millis(500);
/// Width of the text of a row of the picker: long paths are cut with an ellipsis.
const PICKER_TEXT_WIDTH: f32 = 480.0;
/// How long a notice ("no definition") stays in the status bar.
const NOTICE_TIME: Duration = Duration::from_secs(3);

/// The state of go to definition in a window.
#[derive(Default)]
pub(crate) struct Definitions {
    pub(crate) index: SharedIndex,
    pub(crate) resolutions: SharedResolutions,
    /// The folder being indexed, since when.
    building: Option<(PathBuf, Instant)>,
    build_task: Option<Task<()>>,
    /// Watches the folders of the index and brings it up to date as they change (#192). Dropping
    /// it ends the task.
    watcher: Option<(FolderWatcher, Task<()>)>,
    /// Repaints once past [`SHOW_BUILDING_AFTER`], so the status bar shows the index being built.
    building_repaint: Option<Task<()>>,
    history: NavHistory,
    /// The gutter's arrows of each editor (#218).
    pub(crate) arrows: HashMap<EntityId, super::implementations::Arrows>,
    notice: Option<SharedString>,
    notice_task: Option<Task<()>>,
}

/// What a Ctrl+click found.
enum Found {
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

impl AppView {
    /// How go to definition works in each language, for the link providers.
    pub(crate) fn update_resolutions(&mut self) {
        let features = &self.settings.features;
        let resolutions: HashMap<Language, Resolution> = Language::all()
            .into_iter()
            .filter_map(|language| Some((language, features.definition_resolution(language)?)))
            .collect();
        if let Ok(mut shared) = self.definitions.resolutions.write() {
            *shared = resolutions;
        }
    }

    /// Builds the index of `root` in the background for the languages of the settings, replacing
    /// the previous one. `None` drops it (file mode, or go to definition off).
    pub(crate) fn index_symbols(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        if let Ok(mut index) = self.definitions.index.write() {
            *index = None;
        }
        self.update_resolutions();
        let languages = self.settings.features.indexed_languages();
        self.definitions.build_task = None;
        self.definitions.watcher = None;
        self.definitions.building = None;
        self.definitions.building_repaint = None;
        self.update_all_arrows(cx);
        let Some(root) = root.filter(|_| !languages.is_empty()) else {
            return;
        };
        self.definitions.building = Some((root.clone(), Instant::now()));
        let excludes = self.settings.explorer_exclude.clone();
        let shared = Arc::clone(&self.definitions.index);
        let build_root = root.clone();
        let build = cx.background_spawn(async move {
            let filter = ExplorerFilter::new(&build_root, &excludes);
            let index = SymbolIndex::build(&filter, &build_root, languages);
            (index, Arc::new(filter))
        });
        self.definitions.building_repaint = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SHOW_BUILDING_AFTER).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }));
        self.definitions.build_task = Some(cx.spawn(async move |this, cx| {
            let (mut built, filter) = build.await;
            let folders = built.take_folders();
            if let Ok(mut index) = shared.write() {
                *index = Some(built);
            }
            let _ = this.update(cx, |view, cx| {
                view.watch_symbol_folders(folders, filter, cx);
                if view
                    .definitions
                    .building
                    .as_ref()
                    .is_some_and(|(building, _)| *building == root)
                {
                    view.definitions.building = None;
                    view.definitions.building_repaint = None;
                }
                view.update_all_arrows(cx);
                cx.notify();
            });
        }));
    }

    /// Watches `folders`, the folders of the index, and brings it up to date with what changes in
    /// them (#192): edits made outside ted, new, renamed and deleted files and folders. The disk
    /// is read and parsed with the index shared for reading, so Ctrl+click never waits on it.
    fn watch_symbol_folders(
        &mut self,
        folders: Vec<PathBuf>,
        filter: Arc<ExplorerFilter>,
        cx: &mut Context<Self>,
    ) {
        let (mut watcher, changes) = match FolderWatcher::new() {
            Ok(started) => started,
            Err(error) => {
                log::warn!("symbols: {error}");
                return;
            }
        };
        for folder in &folders {
            watcher.watch(folder);
        }
        let shared = Arc::clone(&self.definitions.index);
        let task = cx.spawn(async move |this, cx| {
            while let Ok(dirs) = changes.recv().await {
                let shared = Arc::clone(&shared);
                let filter = Arc::clone(&filter);
                let added = cx
                    .background_spawn(async move {
                        let scanned = shared
                            .read()
                            .ok()
                            .and_then(|index| Some(index.as_ref()?.scan(&filter, &dirs)))?;
                        if scanned.is_empty() {
                            return None;
                        }
                        let mut index = shared.write().ok()?;
                        Some(index.as_mut()?.apply(scanned))
                    })
                    .await;
                let Some(added) = added else {
                    continue;
                };
                let watching = this.update(cx, |view, cx| {
                    view.update_all_arrows(cx);
                    if let Some((watcher, _)) = view.definitions.watcher.as_mut() {
                        for folder in &added {
                            watcher.watch(folder);
                        }
                    }
                });
                if watching.is_err() {
                    break;
                }
            }
        });
        self.definitions.watcher = Some((watcher, task));
    }

    /// Parses a saved file again, so the index follows ted's own edits.
    pub(crate) fn symbols_saved(&mut self, path: &Path, cx: &mut Context<Self>) {
        let shared = Arc::clone(&self.definitions.index);
        let path = path.to_path_buf();
        let reload = cx.background_spawn(async move {
            if let Ok(mut index) = shared.write()
                && let Some(index) = index.as_mut()
                && path.starts_with(index.root())
            {
                index.reload(&path);
            }
        });
        cx.spawn(async move |this, cx| {
            reload.await;
            let _ = this.update(cx, |view, cx| view.update_all_arrows(cx));
        })
        .detach();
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
            // A POM, a pipeline or a JSP: what its references point at, read on the whole text,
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

    /// F12: the definition of the identifier at the cursor of the active editor.
    pub(crate) fn on_go_to_definition(
        &mut self,
        _: &GoToDefinition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor().cloned() else {
            return;
        };
        let offset = {
            let state = &editor.read(cx).state;
            state.buffer.position_to_offset(state.cursor)
        };
        self.go_to_definition(&editor, offset, window, cx);
    }

    /// Ctrl+click on a link, or F12: finds the definitions of the identifier at `offset` of
    /// `editor` in the background and goes there.
    pub(crate) fn go_to_definition(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (text, language, path, link) = {
            let editor = editor.read(cx);
            let syntax = &editor.state.syntax;
            (
                editor.text(),
                syntax.language,
                editor.state.path.clone(),
                syntax.link_at(offset).map(|(_, target)| target),
            )
        };
        let Some(resolution) = self.settings.features.definition_resolution(language) else {
            return;
        };
        let shared = Arc::clone(&self.definitions.index);
        let from_path = path.clone().unwrap_or_default();
        let find = cx.background_spawn(async move {
            find_definition(
                &shared, resolution, language, &text, offset, link, from_path,
            )
        });
        let editor = editor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let found = find.await;
            let _ = this.update_in(cx, |view, window, cx| {
                let from = path.map(|path| Location { path, offset });
                match found {
                    Found::Local(range) => {
                        if let Some(from) = from {
                            view.definitions.history.jumped(from);
                        }
                        select_in(&editor, range, window, cx);
                    }
                    Found::Targets(targets) if targets.len() == 1 => {
                        if let Some(from) = from {
                            view.definitions.history.jumped(from);
                        }
                        if let Some(target) = targets.into_iter().next() {
                            view.reveal(target.path, target.name_range, window, cx);
                        }
                    }
                    Found::Targets(targets) => {
                        view.open_definition_picker(&editor, targets, from, window, cx)
                    }
                    Found::Declaration => view.find_usages_at(&editor, offset, window, cx),
                    Found::Nowhere => {}
                    Found::Nothing(name) => view.show_definition_notice(
                        t!("definition.none", name = name).into_owned().into(),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    /// The picker of several definitions, under the cursor of `editor`.
    fn open_definition_picker(
        &mut self,
        editor: &Entity<EditorView>,
        targets: Vec<Target>,
        from: Option<Location>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = editor
            .read(cx)
            .cursor_anchor()
            .unwrap_or_else(|| window.mouse_position());
        let root = self.definitions_root();
        let palette = cx.palette();
        let weak = cx.weak_entity();
        let name = targets.first().map(target_name).unwrap_or_default();
        let count = targets.len();
        self.open_keyboard_menu(
            position,
            move |menu: PopupMenu, _, _| {
                let mut menu = menu
                    .min_w(px(PICKER_TEXT_WIDTH + 24.0))
                    .max_w(px(PICKER_TEXT_WIDTH + 24.0))
                    .max_h(px(420.0))
                    .scrollable(true)
                    .item(PopupMenuItem::label(t!(
                        "definition.picker_title",
                        count = count,
                        name = name
                    )));
                for target in targets {
                    let row = PickerRow::new(&target, root.as_deref());
                    let row_palette = palette.clone();
                    let weak = weak.clone();
                    let from = from.clone();
                    menu = menu.item(
                        PopupMenuItem::element(move |_, _| render_row(&row, &row_palette))
                            .on_click(move |_, window, cx| {
                                let target = target.clone();
                                let from = from.clone();
                                let _ = weak.update(cx, |view, cx| {
                                    if let Some(from) = from {
                                        view.definitions.history.jumped(from);
                                    }
                                    view.reveal(target.path, target.name_range, window, cx);
                                });
                            }),
                    );
                }
                menu
            },
            window,
            cx,
        );
    }

    /// Goes to a symbol chosen in the search (#174): in `editor` for `@` (`path` is `None`), in its
    /// file for `#`. Back (Alt+Left) returns to `from`.
    pub(crate) fn go_to_symbol(
        &mut self,
        from: Option<Location>,
        path: Option<PathBuf>,
        editor: Option<Entity<EditorView>>,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(from) = from {
            self.definitions.history.jumped(from);
        }
        match (path, editor) {
            (Some(path), _) => self.reveal(path, range, window, cx),
            (None, Some(editor)) => select_in(&editor, range, window, cx),
            (None, None) => {}
        }
    }

    /// Whether go to definition is on and a folder is open: its index is there, or being built.
    pub(crate) fn definitions_on(&self) -> bool {
        self.feature_on(crate::state::features::Feature::GoToDefinition)
            && matches!(self.target, Some(crate::state::launch::Target::Folder(_)))
    }

    /// The open folder, for the paths of the picker.
    pub(crate) fn definitions_root(&self) -> Option<PathBuf> {
        self.definitions
            .index
            .read()
            .ok()
            .and_then(|index| index.as_ref().map(|index| index.root().to_path_buf()))
    }

    /// Shows `text` in the status bar for a few seconds.
    pub(crate) fn show_definition_notice(&mut self, text: SharedString, cx: &mut Context<Self>) {
        self.definitions.notice = Some(text);
        self.definitions.notice_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_TIME).await;
            let _ = this.update(cx, |view, cx| {
                view.definitions.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The cursor of the active editor, as a place to come back to.
    pub(crate) fn cursor_location(&self, cx: &App) -> Option<Location> {
        let editor = self.editor()?;
        let state = &editor.read(cx).state;
        Some(Location {
            path: state.path.clone()?,
            offset: state.buffer.position_to_offset(state.cursor),
        })
    }

    pub(crate) fn on_navigate_back(
        &mut self,
        _: &NavigateBack,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.cursor_location(cx);
        if let Some(target) = self.definitions.history.back(current) {
            self.reveal(target.path, target.offset..target.offset, window, cx);
        }
    }

    pub(crate) fn on_navigate_forward(
        &mut self,
        _: &NavigateForward,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.cursor_location(cx);
        if let Some(target) = self.definitions.history.forward(current) {
            self.reveal(target.path, target.offset..target.offset, window, cx);
        }
    }

    /// The status bar item: the index being built, or the last notice.
    pub(crate) fn render_definition_status(&self, palette: &Palette) -> Option<AnyElement> {
        if let Some(notice) = &self.definitions.notice {
            return Some(
                div()
                    .text_color(palette.warning)
                    .child(notice.clone())
                    .into_any_element(),
            );
        }
        let (_, since) = self.definitions.building.as_ref()?;
        (since.elapsed() >= SHOW_BUILDING_AFTER).then(|| {
            h_flex()
                .items_center()
                .gap(px(6.0))
                .child(Icon::new(IconName::LoaderCircle).with_size(px(13.0)))
                .child(t!("definition.indexing").into_owned())
                .into_any_element()
        })
    }
}

/// Finds what the identifier at `offset` of `text` refers to: with the full resolution first
/// when `resolution` has it, then by name when it has that and nothing was found. `link` is the
/// one of the syntax tree at `offset`, for the languages of the plugins. Blocking.
fn find_definition(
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
    // A POM, a pipeline or a JSP: its own references, to a name or to a file (#177, #178, #180).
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

/// Up to this size a POM, a pipeline or a JSP underlines its references under Ctrl.
const CONFIG_LINK_MAX_BYTES: usize = 512 * 1024;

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

/// Selects `range` of `editor` and shows it.
fn select_in(editor: &Entity<EditorView>, range: Range<usize>, window: &mut Window, cx: &mut App) {
    editor.update(cx, |editor, cx| {
        let len = editor.state.buffer.len();
        editor.state.set_selection(telaio_text::Selection {
            anchor: range.start.min(len),
            head: range.end.min(len),
        });
        editor.state.center_cursor();
        cx.notify();
    });
    let focus = editor.read(cx).focus_handle().clone();
    focus.focus(window, cx);
}

/// The name a target was looked up by: its signature up to the parameters.
fn target_name(target: &Target) -> String {
    target
        .signature
        .split('(')
        .next()
        .unwrap_or(&target.signature)
        .to_string()
}

/// What a row of the picker shows.
struct PickerRow {
    signature: SharedString,
    container: Option<SharedString>,
    /// `File.java:42`.
    location: SharedString,
    /// The folder of the file, relative to the open folder.
    folder: SharedString,
}

impl PickerRow {
    fn new(target: &Target, root: Option<&Path>) -> Self {
        let path = root
            .and_then(|root| target.path.strip_prefix(root).ok())
            .unwrap_or(&target.path);
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let folder = path
            .parent()
            .map(|folder| folder.display().to_string())
            .unwrap_or_default();
        Self {
            signature: target.signature.clone().into(),
            container: target.container.clone().map(SharedString::from),
            location: format!("{name}:{}", target.line + 1).into(),
            folder: folder.into(),
        }
    }
}

fn render_row(row: &PickerRow, palette: &Palette) -> Div {
    v_flex()
        .w(px(PICKER_TEXT_WIDTH))
        .py(px(3.0))
        .gap(px(1.0))
        .child(
            h_flex()
                .gap(px(6.0))
                .min_w_0()
                .child(
                    div()
                        .flex_shrink_0()
                        .max_w(px(PICKER_TEXT_WIDTH * 0.7))
                        .truncate()
                        .child(row.signature.clone()),
                )
                .children(row.container.clone().map(|container| {
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(palette.fg_subtle)
                        .child(container)
                })),
        )
        .child(
            h_flex()
                .gap(px(6.0))
                .min_w_0()
                .text_size(px(11.5))
                .text_color(palette.fg_subtle)
                .child(div().flex_shrink_0().child(row.location.clone()))
                .child(div().min_w_0().truncate().child(row.folder.clone())),
        )
}
