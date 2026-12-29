//! Go to definition, an internal plugin of ted (#168): Ctrl+click (Cmd+click on macOS) or F12 on an
//! identifier opens its definition, Alt+Left and Alt+Right (Ctrl+- and Ctrl+Shift+- on macOS) go
//! back and forward. With it, go to implementations (`implementations.rs`) and Find usages
//! (`usages.rs`).
//!
//! The index of the open folder (`ted_symbols::SymbolIndex`) is built on the background executor
//! when the folder opens and kept fresh with ted's own saves and a watcher of its folders (#192).
//! Every editor is given to [`Definitions::connect`], which underlines the identifier under the
//! pointer while Ctrl is held; a click calls [`Definitions::go_to_definition`]. Resolving parses
//! the editor's text in the background ([`telaio_syntax::reference_at`]) and asks the index; one
//! definition opens at once, several open a picker under the word.
//!
//! ted gives it the folder and the settings, and follows its [`DefinitionEvent`]s: opening files,
//! menus and tabs is ted's.

mod implementations;
mod navigation;
mod picker;
mod resolve;
mod settings;
mod settings_view;
mod usage_kind;
mod usages;

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_symbols::{SymbolIndex, Target};
use ted_workspace::{ExplorerFilter, FolderWatcher};
use telaio_editor::views::editor::EditorView;
use telaio_syntax::Language;
use telaio_ui::{Palette, PaletteExt};

use navigation::NavHistory;
use picker::{PICKER_TEXT_WIDTH, PickerRow, render_row, target_name};
use resolve::{Found, SharedResolutions, find_definition, link_provider};

pub use navigation::Location;
pub use resolve::SharedIndex;
pub use settings::{DefinitionLanguage, DefinitionSettings, Resolution};
pub use settings_view::settings_rows;
pub use usages::{UsagesEvent, UsagesView};

rust_i18n::i18n!("locales", fallback = "en");

/// The status bar says the index is being built only past this, so a small folder never flashes
/// it.
const SHOW_BUILDING_AFTER: Duration = Duration::from_millis(500);
/// How long a notice ("no definition") stays in the status bar.
const NOTICE_TIME: Duration = Duration::from_secs(3);

/// What it asks of ted.
pub enum DefinitionEvent {
    /// Show `range` of the file at `path`, selected.
    Reveal { path: PathBuf, range: Range<usize> },
    /// Open the menu of [`picker_menu`] at `position`.
    Pick {
        position: Point<Pixels>,
        targets: Vec<Target>,
        from: Option<Location>,
    },
    /// Show a list of uses in a tab, focused.
    OpenUsages(Entity<UsagesView>),
    /// Its settings changed in Settings: save them.
    SettingsChanged(DefinitionSettings),
}

/// Go to definition in a window.
pub struct Definitions {
    /// Whether it is on, and its settings.
    on: bool,
    settings: DefinitionSettings,
    /// The keys of Find usages, empty when it has none.
    usages_keys: fn() -> String,
    folder_open: bool,
    index: SharedIndex,
    resolutions: SharedResolutions,
    /// The open editors, by [`Definitions::connect`].
    editors: Vec<WeakEntity<EditorView>>,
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
    arrows: HashMap<EntityId, implementations::Arrows>,
    /// Alt+F7's floating window (#184).
    usages_popup: Option<usages::UsagesPopup>,
    notice: Option<SharedString>,
    notice_task: Option<Task<()>>,
}

impl EventEmitter<DefinitionEvent> for Definitions {}

/// The names of its actions, for the menus: go to definition, go to implementations and Find
/// usages.
pub fn action_names() -> [String; 3] {
    [
        t!("definition.menu").into_owned(),
        t!("implementations.menu").into_owned(),
        t!("usages.menu").into_owned(),
    ]
}

/// The cursor of `editor`, as a place to come back to.
pub fn cursor_location(editor: &Entity<EditorView>, cx: &App) -> Option<Location> {
    let state = &editor.read(cx).state;
    Some(Location {
        path: state.path.clone()?,
        offset: state.buffer.position_to_offset(state.cursor),
    })
}

/// The menu of several definitions, for `PopupMenu::build`. The one chosen is revealed, and Back
/// (Alt+Left) returns to `from`.
pub fn picker_menu(
    definitions: &Entity<Definitions>,
    targets: Vec<Target>,
    from: Option<Location>,
    cx: &App,
) -> impl FnOnce(PopupMenu) -> PopupMenu + 'static {
    let root = definitions.read(cx).root();
    let palette = cx.palette();
    let definitions = definitions.clone();
    let name = targets.first().map(target_name).unwrap_or_default();
    let count = targets.len();
    move |menu| {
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
            let definitions = definitions.clone();
            let from = from.clone();
            menu = menu.item(
                PopupMenuItem::element(move |_, _| render_row(&row, &row_palette)).on_click(
                    move |_, _, cx| {
                        definitions.update(cx, |this, cx| {
                            this.reveal(from.clone(), &target, cx);
                        });
                    },
                ),
            );
        }
        menu
    }
}

impl Definitions {
    /// `usages_keys` gives the keys of Find usages, for its window.
    pub fn new(on: bool, settings: DefinitionSettings, usages_keys: fn() -> String) -> Self {
        let mut definitions = Definitions {
            on,
            settings,
            usages_keys,
            folder_open: false,
            index: SharedIndex::default(),
            resolutions: SharedResolutions::default(),
            editors: Vec::new(),
            building: None,
            build_task: None,
            watcher: None,
            building_repaint: None,
            history: NavHistory::default(),
            arrows: HashMap::new(),
            usages_popup: None,
            notice: None,
            notice_task: None,
        };
        definitions.update_resolutions();
        definitions
    }

    /// The settings in effect. [`Definitions::open_folder`] comes after, to index with them.
    pub fn configure(&mut self, on: bool, settings: DefinitionSettings) {
        self.on = on;
        self.settings = settings;
        self.update_resolutions();
    }

    /// Changes the settings: ted saves them and gives them back.
    fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut DefinitionSettings)) {
        let mut settings = self.settings.clone();
        change(&mut settings);
        cx.emit(DefinitionEvent::SettingsChanged(settings));
    }

    /// How it works in a file of `language`: `None` while it is off or it has nothing for it.
    fn resolution(&self, language: Language) -> Option<Resolution> {
        self.settings.resolution(language).filter(|_| self.on)
    }

    /// How it works in each language, for the link providers. Again when the plugins add languages.
    pub fn update_resolutions(&mut self) {
        let resolutions: HashMap<Language, Resolution> = Language::all()
            .into_iter()
            .filter_map(|language| Some((language, self.resolution(language)?)))
            .collect();
        if let Ok(mut shared) = self.resolutions.write() {
            *shared = resolutions;
        }
    }

    /// The index of the open folder, for the search of symbols.
    pub fn index(&self) -> SharedIndex {
        Arc::clone(&self.index)
    }

    /// The indexed folder, for the paths shown.
    fn root(&self) -> Option<PathBuf> {
        let index = self.index.read().ok()?;
        index.as_ref().map(|index| index.root().to_path_buf())
    }

    /// An editor of a document: links its identifiers, and gives it arrows from now on.
    pub fn connect(&mut self, editor: &Entity<EditorView>, cx: &mut Context<Self>) {
        let links = link_provider(&self.index, &self.resolutions);
        editor.update(cx, |editor, _| editor.set_links(links));
        self.editors.retain(|editor| editor.upgrade().is_some());
        self.editors.push(editor.downgrade());
    }

    /// The editors still open.
    fn open_editors(&self) -> Vec<Entity<EditorView>> {
        self.editors
            .iter()
            .filter_map(WeakEntity::upgrade)
            .collect()
    }

    /// Builds the index of `root` in the background for the languages of the settings, replacing
    /// the previous one. `None` drops it (file mode, or go to definition off). `excludes` are the
    /// explorer's patterns.
    pub fn open_folder(
        &mut self,
        root: Option<PathBuf>,
        excludes: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        if let Ok(mut index) = self.index.write() {
            *index = None;
        }
        self.folder_open = root.is_some();
        self.update_resolutions();
        let languages = match self.on {
            true => self.settings.indexed(),
            false => Default::default(),
        };
        self.build_task = None;
        self.watcher = None;
        self.building = None;
        self.building_repaint = None;
        self.update_all_arrows(cx);
        let Some(root) = root.filter(|_| !languages.is_empty()) else {
            return;
        };
        self.building = Some((root.clone(), Instant::now()));
        let shared = Arc::clone(&self.index);
        let build_root = root.clone();
        let build = cx.background_spawn(async move {
            let filter = ExplorerFilter::new(&build_root, &excludes);
            let index = SymbolIndex::build(&filter, &build_root, languages);
            (index, Arc::new(filter))
        });
        self.building_repaint = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SHOW_BUILDING_AFTER).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }));
        self.build_task = Some(cx.spawn(async move |this, cx| {
            let (mut built, filter) = build.await;
            let folders = built.take_folders();
            if let Ok(mut index) = shared.write() {
                *index = Some(built);
            }
            let _ = this.update(cx, |view, cx| {
                view.watch_folders(folders, filter, cx);
                if view
                    .building
                    .as_ref()
                    .is_some_and(|(building, _)| *building == root)
                {
                    view.building = None;
                    view.building_repaint = None;
                }
                view.update_all_arrows(cx);
                cx.notify();
            });
        }));
    }

    /// Watches `folders`, the folders of the index, and brings it up to date with what changes in
    /// them (#192): edits made outside ted, new, renamed and deleted files and folders. The disk
    /// is read and parsed with the index shared for reading, so Ctrl+click never waits on it.
    fn watch_folders(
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
        let shared = Arc::clone(&self.index);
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
                    if let Some((watcher, _)) = view.watcher.as_mut() {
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
        self.watcher = Some((watcher, task));
    }

    /// Parses a saved file again, so the index follows ted's own edits.
    pub fn file_saved(&mut self, path: &Path, cx: &mut Context<Self>) {
        let shared = Arc::clone(&self.index);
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

    /// F12: the definition of the identifier at the cursor of `editor`.
    pub fn go_to_cursor_definition(
        &mut self,
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = {
            let state = &editor.read(cx).state;
            state.buffer.position_to_offset(state.cursor)
        };
        self.go_to_definition(editor, offset, window, cx);
    }

    /// Ctrl+click on a link, or F12: finds the definitions of the identifier at `offset` of
    /// `editor` in the background and goes there.
    pub fn go_to_definition(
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
        let Some(resolution) = self.resolution(language) else {
            return;
        };
        let shared = Arc::clone(&self.index);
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
                            view.history.jumped(from);
                        }
                        select_in(&editor, range, window, cx);
                    }
                    Found::Targets(targets) if targets.len() == 1 => {
                        if let Some(target) = targets.first() {
                            view.reveal(from, target, cx);
                        }
                    }
                    Found::Targets(targets) => {
                        let position = editor
                            .read(cx)
                            .cursor_anchor()
                            .unwrap_or_else(|| window.mouse_position());
                        cx.emit(DefinitionEvent::Pick {
                            position,
                            targets,
                            from,
                        });
                    }
                    Found::Declaration => view.find_usages_at(&editor, offset, window, cx),
                    Found::Nowhere => {}
                    Found::Nothing(name) => {
                        view.show_notice(t!("definition.none", name = name).into_owned().into(), cx)
                    }
                }
            });
        })
        .detach();
    }

    /// Shows `target` in its file. Back (Alt+Left) returns to `from`.
    fn reveal(&mut self, from: Option<Location>, target: &Target, cx: &mut Context<Self>) {
        self.jump(from, target.path.clone(), target.name_range.clone(), cx);
    }

    /// Shows `range` of the file at `path`. Back (Alt+Left) returns to `from`.
    pub fn jump(
        &mut self,
        from: Option<Location>,
        path: PathBuf,
        range: Range<usize>,
        cx: &mut Context<Self>,
    ) {
        if let Some(from) = from {
            self.history.jumped(from);
        }
        cx.emit(DefinitionEvent::Reveal { path, range });
    }

    /// Selects `range` of `editor`. Back (Alt+Left) returns to `from`.
    pub fn jump_in(
        &mut self,
        from: Option<Location>,
        editor: &Entity<EditorView>,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(from) = from {
            self.history.jumped(from);
        }
        select_in(editor, range, window, cx);
    }

    /// Back (`forward` is false) or Forward, from the cursor of `editor`, the one shown.
    pub fn navigate(
        &mut self,
        forward: bool,
        editor: Option<&Entity<EditorView>>,
        cx: &mut Context<Self>,
    ) {
        let current = editor.and_then(|editor| cursor_location(editor, cx));
        let target = match forward {
            true => self.history.forward(current),
            false => self.history.back(current),
        };
        if let Some(Location { path, offset }) = target {
            cx.emit(DefinitionEvent::Reveal {
                path,
                range: offset..offset,
            });
        }
    }

    /// Shows `text` in the status bar for a few seconds.
    fn show_notice(&mut self, text: SharedString, cx: &mut Context<Self>) {
        self.notice = Some(text);
        self.notice_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_TIME).await;
            let _ = this.update(cx, |this, cx| {
                this.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// The status bar item: the index being built, or the last notice.
    pub fn render_status(&self, palette: &Palette) -> Option<AnyElement> {
        if let Some(notice) = &self.notice {
            return Some(
                div()
                    .text_color(palette.warning)
                    .child(notice.clone())
                    .into_any_element(),
            );
        }
        let (_, since) = self.building.as_ref()?;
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

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn the_translations_are_complete() {
        let messages = |locale: &str| {
            crate::_rust_i18n_backend()
                .messages_for_locale(locale)
                .unwrap_or_default()
                .into_iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect()
        };
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        ted_locales::check(&messages("en"), &messages("es"), &src);
    }
}
