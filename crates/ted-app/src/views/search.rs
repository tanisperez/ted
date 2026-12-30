//! The global search (`Ctrl+K`, and the title bar's search box): a palette at the
//! top of the window that finds the folder's files (the recent ones without a folder) and the app's
//! actions as the user types.
//!
//! Built on telaio-ui's `CommandPalette`, as Postino's, with no matching of its own: the rows it
//! gets are already ranked by `state::palette`. The palette
//! always has two groups, files and actions; the one with the best match goes first, so a row's
//! `IndexPath.section` says what it is once that order is known.
//!
//! The files come from a [`FileIndex`] walked on the background executor each time the search
//! opens; the previous one shows meanwhile. Ranking them runs in the background too, one task per
//! query, and a result whose query is no longer the current one is dropped (a generation
//! counter). Only the best [`MAX_FILE_RESULTS`] are rendered.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::command::{Command, CommandGroup, CommandItem};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_plugins::PluginClient;
use ted_workspace::{ExplorerFilter, FileIndex, index_files};
use telaio_ui::components::command_palette::{PALETTE_WIDTH, highlighted_with};
use telaio_ui::components::{
    CommandPalette, PaletteHandles, PaletteHints, highlighted, icon_leading, palette_list,
    palette_row,
};

use crate::actions;
use crate::state::keymap;
use crate::state::launch::{Target, shorten_path};
use crate::state::palette::{self, ActionId, MAX_FILE_RESULTS, Match, Mode, SymbolHit};
use crate::theme::{Palette, PaletteExt};

use super::plugin_panel::{PanelIcon, plugin_icon};
use super::root::AppView;
use super::search_symbols::{Preview, SharedPreview, SymbolSource, render_symbols};
use ted_ui::{file_icon, file_kind};
use telaio_editor::views::editor::KEY_CONTEXT as EDITOR_CONTEXT;

/// The most files listed for a folder. Past it the search says only the first ones are searched.
const MAX_INDEXED_FILES: usize = 200_000;

/// The files of the search and their ranking for the current query. One per open palette.
pub(crate) struct SearchResults {
    query: String,
    /// Bumped by every query, so a ranking that finishes late is dropped.
    generation: u64,
    /// The folder's files: `None` until the first listing of this folder ends.
    index: Option<Arc<FileIndex>>,
    /// A listing of the folder runs.
    indexing: bool,
    /// The best files for `query`, indices into `index`.
    files: Vec<Match>,
    /// The ranking in flight; replacing it drops (cancels) the previous one.
    _ranking: Option<Task<()>>,
    /// What `@` and `#` search (#174).
    pub(crate) symbols: SymbolSource,
    /// The best symbols of the folder for the `#` query, `None` while the index is built.
    folder_hits: Option<Vec<SymbolHit>>,
}

impl SearchResults {
    fn new(index: Option<Arc<FileIndex>>, indexing: bool, symbols: SymbolSource) -> Self {
        Self {
            query: String::new(),
            generation: 0,
            index,
            indexing,
            files: Vec::new(),
            _ranking: None,
            symbols,
            folder_hits: Some(Vec::new()),
        }
    }

    /// The symbols of the folder found by `#`, `None` while the index is built.
    pub(crate) fn folder_hits(&self) -> Option<&[SymbolHit]> {
        self.folder_hits.as_deref()
    }

    fn set_query(&mut self, query: String, cx: &mut Context<Self>) {
        if self.query == query {
            return;
        }
        self.query = query;
        self.rank(cx);
    }

    /// A new listing of the folder: the ranking runs again over it.
    pub(crate) fn set_index(&mut self, index: Arc<FileIndex>, cx: &mut Context<Self>) {
        self.index = Some(index);
        self.indexing = false;
        self.rank(cx);
    }

    /// Ranks the files, or the symbols of the folder after `#`, for the current query in the
    /// background. The symbols of the file (`@`) are few: the palette ranks them as it renders.
    fn rank(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        let generation = self.generation;
        match palette::mode(&self.query) {
            (Mode::Everything, _) => {}
            (Mode::FileSymbols, _) => {
                self._ranking = None;
                cx.notify();
                return;
            }
            (Mode::FolderSymbols, query) => {
                let query = query.to_string();
                self.rank_symbols(query, generation, cx);
                return;
            }
        }
        let Some(index) = self.index.clone() else {
            cx.notify();
            return;
        };
        if palette::normalize_query(&self.query).is_empty() {
            self.files.clear();
            self._ranking = None;
            cx.notify();
            return;
        }
        let query = self.query.clone();
        self._ranking = Some(cx.spawn(async move |this, cx| {
            let files = cx
                .background_spawn(async move {
                    let started = std::time::Instant::now();
                    let files = palette::rank_paths(&query, index.iter(), MAX_FILE_RESULTS);
                    log::debug!("ranked {} files in {:?}", index.len(), started.elapsed());
                    files
                })
                .await;
            let _ = this.update(cx, |results, cx| {
                if results.generation == generation {
                    results.files = files;
                    cx.notify();
                }
            });
        }));
    }
}

impl SearchResults {
    /// Ranks the folder's symbols for `query` (`#` taken off) in the background.
    fn rank_symbols(&mut self, query: String, generation: u64, cx: &mut Context<Self>) {
        if !self.symbols.folder_on || palette::normalize_query(&query).is_empty() {
            self.folder_hits = Some(Vec::new());
            self._ranking = None;
            cx.notify();
            return;
        }
        let index = Arc::clone(&self.symbols.index);
        let open = self.symbols.open.clone();
        let recents = self.symbols.recents.clone();
        self._ranking = Some(cx.spawn(async move |this, cx| {
            let hits = cx
                .background_spawn(async move {
                    let index = index.read().ok()?;
                    let index = index.as_ref()?;
                    Some(palette::rank_symbols(
                        &query,
                        index,
                        open.as_deref(),
                        &recents,
                        palette::MAX_SYMBOL_RESULTS,
                    ))
                })
                .await;
            let _ = this.update(cx, |results, cx| {
                if results.generation == generation {
                    results.folder_hits = hits;
                    cx.notify();
                }
            });
        }));
    }
}

/// What a file row opens.
#[derive(Clone)]
struct FileRow {
    path: PathBuf,
    /// The path shown, relative to the folder (or shortened, for a recent file outside it).
    shown: String,
    /// The matched char indices of `shown`.
    positions: Vec<usize>,
}

/// What an action row runs.
#[derive(Clone)]
enum RowAction {
    Ted(ActionId),
    /// A panel or a command of a plugin (#244), by its name in the keymap.
    PluginPanel(SharedString, PanelIcon),
    PluginCommand(SharedString, PanelIcon),
}

impl RowAction {
    fn icon(&self) -> PanelIcon {
        match self {
            RowAction::Ted(action) => action_icon(*action).into(),
            RowAction::PluginPanel(_, icon) | RowAction::PluginCommand(_, icon) => *icon,
        }
    }
}

/// One action row, with its shortcut worked out when the palette opened.
#[derive(Clone)]
struct ActionRow {
    action: RowAction,
    label: String,
    /// The plugin it is of.
    plugin: Option<SharedString>,
    shortcut: Option<SharedString>,
}

impl AppView {
    /// Opens the global search. A no-op while another dialog shows, so `Ctrl+K` never stacks a
    /// second one.
    pub(crate) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_search_with("", window, cx);
    }

    /// Opens the global search with `query` typed: `@` for the symbols of the file (`Ctrl+F12`),
    /// `#` for those of the folder (`Ctrl+T`, #174).
    pub(crate) fn open_search_with(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if window.has_active_dialog(cx) {
            return;
        }
        let root = match &self.target {
            Some(Target::Folder(root)) => Some(root.clone()),
            _ => None,
        };
        // A listing of another folder is useless here.
        if self.file_index.as_ref().map(|index| index.root()) != root.as_deref() {
            self.file_index = None;
        }
        if let Some(root) = &root {
            self.refresh_file_index(root.clone(), cx);
        }
        let indexing = root.is_some() && self.indexing == root;
        let editor = self.editor().cloned();
        let symbols = self.symbol_source(root.is_some(), editor.as_ref(), cx);
        let results = cx.new(|_| SearchResults::new(self.file_index.clone(), indexing, symbols));
        self.search = Some(results.downgrade());
        self.outline_in_background(editor.as_ref(), &results, cx);
        let preview = Preview::new(editor.clone(), self.cursor_location(cx), cx);

        let recent = recent_rows(&self.recents.files, root.as_deref());
        let context = palette::Context {
            folder: root.is_some(),
            document: self.documents.active().is_some(),
            editor: editor.is_some(),
            markdown: self.active_markdown(cx).is_some(),
            updates: self.updater_enabled(cx),
            git: self.feature_on(crate::state::features::Feature::Git),
            repository: self.git.read(cx).state.repo().is_some(),
            format: self.feature_on(crate::state::features::Feature::Format),
            definitions: self.definitions_on(),
        };
        let actions: Vec<ActionRow> = ActionId::available(context)
            .into_iter()
            .map(|action| ActionRow {
                action: RowAction::Ted(action),
                label: action.label(),
                plugin: None,
                shortcut: shortcut_of(action, window),
            })
            .chain(self.plugin_rows(root.is_some(), editor.is_some(), window))
            .collect();

        let weak = cx.weak_entity();
        let typed = results.clone();
        let closed_preview = preview.clone();
        let hinted = results.clone();
        // One bar of hints in every mode (#207): `@` and `#` have their own keys and a note.
        CommandPalette::new(t!("search.hint"))
            .query(query)
            .hints_with(move |_, cx| palette_hints(hinted.read(cx)))
            .on_query(move |query, _, cx| {
                typed.update(cx, |results, cx| results.set_query(query.to_string(), cx));
            })
            .on_close(move |_, cx| Preview::closed(&closed_preview, cx))
            .open(window, cx, move |handles, _window, cx| {
                render_palette(
                    &weak,
                    handles,
                    &results,
                    &recent,
                    &actions,
                    editor.as_ref(),
                    &preview,
                    cx,
                )
            });
    }

    /// The panels and the commands of the plugins, those that do something now.
    fn plugin_rows(&self, folder: bool, editor: bool, window: &Window) -> Vec<ActionRow> {
        let panels = (self.plugin_panels.iter()).filter(|_| folder).map(|slot| {
            let icon = plugin_icon(slot.source.manifest.icon);
            let key = SharedString::from(slot.source.key());
            (&slot.source.plugin, RowAction::PluginPanel(key, icon))
        });
        let commands = (self.plugin_commands.iter())
            .filter(|command| editor || !command.manifest.menu)
            .map(|command| {
                let icon = (command.manifest.icon).map_or(Lucide::Puzzle.into(), plugin_icon);
                let key = SharedString::from(command.key());
                (&command.plugin, RowAction::PluginCommand(key, icon))
            });
        let row = |(plugin, action): (&PluginClient, RowAction)| {
            let (RowAction::PluginPanel(key, _) | RowAction::PluginCommand(key, _)) = &action
            else {
                return None;
            };
            Some(ActionRow {
                label: keymap::find(key)?.label(),
                plugin: Some(plugin.name.clone().into()),
                shortcut: shortcut_in(&*row_action(&action)?, KeyContext::default(), window),
                action,
            })
        };
        commands.chain(panels).filter_map(row).collect()
    }

    /// Lists the folder's files again in the background, unless a listing of it already runs.
    /// The result replaces the previous one and goes to the open search.
    fn refresh_file_index(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self.indexing.as_ref() == Some(&root) {
            return;
        }
        self.indexing = Some(root.clone());
        let excludes = self.settings.explorer_exclude.clone();
        cx.spawn(async move |this, cx| {
            let walked_root = root.clone();
            let index = cx
                .background_spawn(async move {
                    let filter = ExplorerFilter::new(&walked_root, &excludes);
                    index_files(&filter, &walked_root, MAX_INDEXED_FILES)
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if view.indexing.as_ref() == Some(&root) {
                    view.indexing = None;
                }
                // The folder was closed or replaced meanwhile.
                if !matches!(&view.target, Some(Target::Folder(open)) if *open == root) {
                    return;
                }
                let index = Arc::new(index);
                view.file_index = Some(Arc::clone(&index));
                if let Some(results) = view.search.as_ref().and_then(WeakEntity::upgrade) {
                    results.update(cx, |results, cx| results.set_index(index, cx));
                }
            });
        })
        .detach();
    }
}

/// The recent files, shown while the query is empty: in folder mode the ones inside the folder,
/// relative to it; otherwise all of them, shortened.
fn recent_rows(files: &[PathBuf], root: Option<&Path>) -> Vec<FileRow> {
    let home = std::env::home_dir();
    files
        .iter()
        .filter_map(|path| {
            let shown = match root {
                Some(root) => relative_shown(path.strip_prefix(root).ok()?),
                None => shorten_path(path, home.as_deref()),
            };
            Some(FileRow {
                path: path.clone(),
                shown,
                positions: Vec::new(),
            })
        })
        .collect()
}

/// A relative path as the index spells it, `/` separated.
fn relative_shown(relative: &Path) -> String {
    relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// The keys of `action` as this platform types them (`Ctrl+N`, `⌘N`), read from the key bindings
/// so they never drift from them. Editor actions are looked up in the editor's key context.
fn shortcut_of(action: ActionId, window: &Window) -> Option<SharedString> {
    let boxed = boxed_action(action)?;
    let context = match is_editor_action(action) {
        true => KeyContext::parse(EDITOR_CONTEXT).ok()?,
        false => KeyContext::default(),
    };
    shortcut_in(&*boxed, context, window)
}

fn shortcut_in(action: &dyn Action, context: KeyContext, window: &Window) -> Option<SharedString> {
    let binding = window.highest_precedence_binding_for_action_in_context(action, context)?;
    // A binding may be a sequence (VS Code's Ctrl+K Ctrl+O).
    let strokes = binding.keystrokes().iter();
    let strokes: Vec<String> = strokes
        .map(|stroke| Kbd::format(stroke.as_keystroke()))
        .collect();
    Some(strokes.join(" ").into())
}

fn is_editor_action(action: ActionId) -> bool {
    matches!(
        action,
        ActionId::Find
            | ActionId::Replace
            | ActionId::GoToLine
            | ActionId::ToggleWrap
            | ActionId::FoldBlock
            | ActionId::UnfoldBlock
    )
}

fn row_action(action: &RowAction) -> Option<Box<dyn Action>> {
    match action {
        RowAction::Ted(action) => boxed_action(*action),
        RowAction::PluginPanel(panel, _) => Some(Box::new(actions::ShowPluginPanel {
            panel: panel.clone(),
        })),
        RowAction::PluginCommand(command, _) => {
            Some(Box::new(actions::RunPluginCommand::new(command.clone())))
        }
    }
}

/// The gpui action an [`ActionId`] dispatches.
fn boxed_action(action: ActionId) -> Option<Box<dyn Action>> {
    use ActionId::*;
    Some(match action {
        NewFile => Box::new(actions::NewFile),
        NewWindow => Box::new(actions::NewWindow),
        OpenFile => Box::new(actions::OpenFile),
        OpenFolder => Box::new(actions::OpenFolder),
        Save => Box::new(actions::Save),
        CloseTab => Box::new(actions::CloseTab),
        OpenSettings => Box::new(actions::OpenSettings),
        OpenShortcuts => Box::new(actions::OpenShortcuts),
        ShowWhatsNew => Box::new(actions::ShowWhatsNew),
        CheckForUpdates => Box::new(actions::CheckForUpdates),
        ToggleExplorer => Box::new(actions::ToggleExplorer),
        ToggleGit => Box::new(actions::ToggleGit),
        ZoomIn => Box::new(actions::ZoomIn),
        ZoomOut => Box::new(actions::ZoomOut),
        ZoomReset => Box::new(actions::ZoomReset),
        CopyPath => Box::new(actions::CopyPath),
        Reveal => Box::new(actions::RevealInFileManager),
        RevealInExplorer => Box::new(actions::RevealInExplorer),
        OpenSwitcher => Box::new(actions::OpenSwitcher),
        FileSymbols => Box::new(actions::GoToFileSymbol),
        Implementations => Box::new(actions::GoToImplementations),
        FormatFile => Box::new(actions::FormatFile),
        GitPull => Box::new(actions::GitPull),
        GitPush => Box::new(actions::GitPush),
        GitFetch => Box::new(actions::GitFetch),
        GitCommit => Box::new(actions::GitCommit),
        GitSwitchBranch => Box::new(actions::GitSwitchBranch),
        NewBranch => Box::new(actions::NewBranch),
        GitHistory => Box::new(actions::GitHistory),
        FolderSymbols => Box::new(actions::GoToFolderSymbol),
        Find => Box::new(telaio_editor::views::find::OpenFind),
        Replace => Box::new(telaio_editor::views::find::OpenReplace),
        GoToLine => Box::new(telaio_editor::views::goto::OpenGoto),
        ToggleWrap => Box::new(telaio_editor::views::editor::ToggleWrap),
        FoldBlock => Box::new(telaio_editor::views::editor::FoldBlock),
        UnfoldBlock => Box::new(telaio_editor::views::editor::UnfoldBlock),
        ChangeLanguage => Box::new(actions::ChangeLanguage),
        CycleMarkdownView => Box::new(actions::CycleMarkdownView),
        OpenMarkdownPreview => Box::new(actions::OpenMarkdownPreview),
    })
}

/// The palette's content: the search row and the two groups, rebuilt on every repaint from the
/// current query and ranking.
/// The hints bar of the palette (#207): the mode's keys, and a note while the folder is listed
/// or when only part of it is searched.
fn palette_hints(state: &SearchResults) -> PaletteHints {
    let (mode, _) = palette::mode(&state.query);
    if mode != Mode::Everything {
        return super::search_symbols::symbol_hints(mode, state);
    }
    let query_empty = palette::normalize_query(&state.query).is_empty();
    let hints = PaletteHints::standard();
    match (&state.index, state.indexing) {
        (None, true) if !query_empty => hints.note(t!("search.indexing")),
        (Some(index), _) if index.truncated() => hints.note(t!(
            "search.truncated",
            count = telaio_app::number::format_integer(index.len() as u64)
        )),
        _ => hints,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_palette(
    weak: &WeakEntity<AppView>,
    handles: &PaletteHandles,
    results: &Entity<SearchResults>,
    recent: &[FileRow],
    actions: &[ActionRow],
    editor: Option<&Entity<telaio_editor::views::editor::EditorView>>,
    preview: &SharedPreview,
    cx: &mut App,
) -> AnyElement {
    let query = results.read(cx).query.clone();
    match palette::mode(&query) {
        (Mode::Everything, _) => {}
        (mode, query) => {
            return render_symbols(mode, query, weak, handles, results, preview, cx);
        }
    }
    let palette = cx.palette();
    let state = results.read(cx);
    let query_empty = palette::normalize_query(&state.query).is_empty();

    let files: Vec<FileRow> = match (&state.index, query_empty) {
        (_, true) => recent.to_vec(),
        (Some(index), false) => state
            .files
            .iter()
            .filter(|found| found.index < index.len())
            .map(|found| FileRow {
                path: index.absolute(found.index),
                shown: index.get(found.index).to_string(),
                positions: found.positions.clone(),
            })
            .collect(),
        // Without a folder (file mode), the recent files are the ones searched.
        (None, false) if !state.indexing => palette::rank_paths(
            &state.query,
            recent.iter().map(|row| row.shown.as_str()),
            MAX_FILE_RESULTS,
        )
        .into_iter()
        .map(|found| FileRow {
            positions: found.positions,
            ..recent[found.index].clone()
        })
        .collect(),
        (None, false) => Vec::new(),
    };
    let labels: Vec<String> = actions.iter().map(|row| row.label.clone()).collect();
    let ranked_actions: Vec<(ActionRow, Vec<usize>, i32)> =
        palette::rank_labels(&state.query, &labels)
            .into_iter()
            .map(|found| (actions[found.index].clone(), found.positions, found.score))
            .collect();

    let file_heading = match query_empty {
        true => t!("search.recent"),
        false => t!("search.files"),
    };
    let mut file_group = CommandGroup::new().label(file_heading.into_owned());
    for row in &files {
        let row = row.clone();
        let row_palette = palette.clone();
        file_group = file_group
            .item(CommandItem::new().child(move |_, _| render_file_row(&row, &row_palette)));
    }
    let mut action_group = CommandGroup::new().label(t!("search.actions").into_owned());
    for (row, positions, _) in &ranked_actions {
        let row = row.clone();
        let positions = positions.clone();
        action_group = action_group
            .item(CommandItem::new().child(move |_, cx| render_action_row(&row, &positions, cx)));
    }

    // The actions first when one matches better than every file: `go line` runs Go to line
    // before it opens `command-line.html`.
    let best_action = ranked_actions.first().map(|(_, _, score)| *score);
    let best_file = (!query_empty)
        .then(|| state.files.first().map(|found| found.score))
        .flatten();
    let actions_first = match (best_action, best_file) {
        (Some(action), Some(file)) => action > file,
        (Some(_), None) => !query_empty,
        _ => false,
    };
    let file_paths: Vec<PathBuf> = files.into_iter().map(|row| row.path).collect();
    let row_actions: Vec<RowAction> = ranked_actions
        .iter()
        .map(|(row, _, _)| row.action.clone())
        .collect();
    let (files_section, groups) = match actions_first {
        true => (1, [action_group, file_group]),
        false => (0, [file_group, action_group]),
    };
    let weak = weak.clone();
    let editor = editor.cloned();
    let command = palette_list(handles, cx);
    groups
        .into_iter()
        .fold(command, Command::group)
        .on_confirm(move |index_path, window, cx| {
            let confirmed = match index_path.section == files_section {
                true => file_paths.get(index_path.row).cloned().map(Confirmed::File),
                false => row_actions
                    .get(index_path.row)
                    .cloned()
                    .map(Confirmed::Action),
            };
            let Some(confirmed) = confirmed else {
                return;
            };
            window.close_dialog(cx);
            run(confirmed, weak.clone(), editor.clone(), window, cx);
        })
        .into_any_element()
}

enum Confirmed {
    File(PathBuf),
    Action(RowAction),
}

/// Opens a file, or runs an action as its key would, from where the focus was before.
fn run(
    confirmed: Confirmed,
    weak: WeakEntity<AppView>,
    editor: Option<Entity<telaio_editor::views::editor::EditorView>>,
    window: &mut Window,
    cx: &mut App,
) {
    match confirmed {
        Confirmed::File(path) => {
            let _ = weak.update(cx, |view, cx| view.open_path(&path, window, cx));
        }
        Confirmed::Action(action) => {
            // The editor actions only reach a focused editor.
            if matches!(action, RowAction::Ted(action) if is_editor_action(action))
                && let Some(editor) = &editor
            {
                let focus = editor.read(cx).focus_handle().clone();
                focus.focus(window, cx);
            }
            if let Some(boxed) = row_action(&action) {
                // On the next turn, once the dialog is gone from the dispatch tree.
                window.defer(cx, move |window, cx| window.dispatch_action(boxed, cx));
            }
        }
    }
}

/// The side of a file's icon, as in the tabs.
const FILE_ICON_SIZE: f32 = 15.0;

/// A file row: the file icon, its name and, after it, its folder, the matched characters of both
/// in `accent_text`.
fn render_file_row(row: &FileRow, palette: &Palette) -> AnyElement {
    let name_start = row.shown.rfind('/').map_or(0, |slash| slash + 1);
    let name_start_char = row.shown[..name_start].chars().count();
    let name = &row.shown[name_start..];
    let folder = row.shown[..name_start].trim_end_matches('/');
    let name_positions: Vec<usize> = row
        .positions
        .iter()
        .filter(|&&position| position >= name_start_char)
        .map(|position| position - name_start_char)
        .collect();
    h_flex()
        .w_full()
        .items_center()
        .gap(px(8.0))
        // The icon and color of the explorer and the tabs (#188), at the tabs' 15 px.
        .child({
            let (icon, color) = file_icon(file_kind(name), palette);
            Icon::new(icon)
                .flex_none()
                .size(px(FILE_ICON_SIZE))
                .text_color(color)
        })
        .child(
            div()
                .flex_none()
                .max_w(px(PALETTE_WIDTH * 0.5))
                .truncate()
                .child(highlighted_with(name, &name_positions, palette.accent_text)),
        )
        .when(!folder.is_empty(), |row_element| {
            row_element.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(12.0))
                    .text_color(palette.fg_subtle)
                    .child(highlighted_with(
                        folder,
                        &row.positions,
                        palette.accent_text,
                    )),
            )
        })
        .into_any_element()
}

/// An action row: its icon, the label with the matched characters in `accent_text` and the
/// shortcut at the right.
fn render_action_row(row: &ActionRow, positions: &[usize], cx: &App) -> AnyElement {
    palette_row(
        icon_leading(row.action.icon(), cx),
        h_flex()
            .gap(px(8.0))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .child(highlighted(&row.label, positions, cx)),
            )
            .children(row.plugin.clone().map(|plugin| {
                div()
                    .flex_none()
                    .text_size(px(12.0))
                    .text_color(cx.palette().fg_subtle)
                    .child(plugin)
            })),
        row.shortcut.clone(),
        cx,
    )
}

fn action_icon(action: ActionId) -> Lucide {
    use ActionId::*;
    match action {
        NewFile => Lucide::FilePlus,
        NewWindow => Lucide::AppWindow,
        OpenFile => Lucide::FileInput,
        OpenFolder => Lucide::FolderOpen,
        Save => Lucide::Save,
        CloseTab => Lucide::X,
        OpenSettings => Lucide::Settings,
        OpenShortcuts => Lucide::Keyboard,
        ShowWhatsNew => Lucide::Sparkles,
        CheckForUpdates => Lucide::RefreshCw,
        ToggleExplorer => Lucide::Files,
        ToggleGit => Lucide::GitBranch,
        Find | Replace => Lucide::Search,
        GoToLine => Lucide::ArrowDownToLine,
        ToggleWrap => Lucide::TextWrap,
        FoldBlock => Lucide::ChevronRight,
        UnfoldBlock => Lucide::ChevronDown,
        ChangeLanguage => Lucide::Code,
        CycleMarkdownView => Lucide::Columns2,
        OpenMarkdownPreview => Lucide::Eye,
        ZoomIn => Lucide::ZoomIn,
        ZoomOut => Lucide::ZoomOut,
        ZoomReset => Lucide::RotateCcw,
        CopyPath => Lucide::Copy,
        Reveal => Lucide::FolderSearch,
        RevealInExplorer => Lucide::LocateFixed,
        OpenSwitcher => Lucide::FolderClock,
        FileSymbols => Lucide::AtSign,
        FolderSymbols => Lucide::Hash,
        Implementations => Lucide::CircleArrowDown,
        FormatFile => Lucide::WandSparkles,
        GitPull => Lucide::ArrowDown,
        GitPush => Lucide::ArrowUp,
        GitFetch => Lucide::RefreshCw,
        GitCommit => Lucide::GitCommitHorizontal,
        GitSwitchBranch => Lucide::GitBranch,
        NewBranch => Lucide::GitBranchPlus,
        GitHistory => Lucide::GitGraph,
    }
}
