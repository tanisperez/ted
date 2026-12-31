//! The main window's view: the title bar, the content area and the status bar.
//!
//! What it shows depends on what was opened (`state::launch`): nothing (the empty state with the
//! recents, `views/welcome.rs`), one file alone (file mode, the editor fills the window) or a
//! folder (folder mode, with the explorer and one tab per open file). Files load in the
//! background into their document; a load whose document was closed meanwhile is dropped.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::InputState;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_definition::Definitions;
use ted_format::Formatter;
use ted_workspace::{FileContent, LoadedFile, load_file, load_head};
use telaio_app::window::WindowCorners as _;
use telaio_syntax::Language;
use telaio_text::{Buffer, Indent, LineEnding};
use telaio_ui::components::{
    CloseScope, EmptyState, MenuItem, Splitter, SplitterDrag, UnsavedChoice,
    WorkspaceSwitcherState, close_targets, open_shortcuts_dialog, open_unsaved_dialog,
};

use crate::actions::{
    ChangeLanguage, CloseTab, CycleMarkdownView, GitCommit, GitFetch, GitHistory, GitPull, GitPush,
    GitSwitchBranch, GoToFileSymbol, GoToFolderSymbol, NewBranch, NewFile, NewWindow, NextTab,
    OpenFile, OpenFolder, OpenMarkdownPreview, OpenSearch, OpenSettings, OpenShortcuts,
    OpenSwitcher, PreviousTab, RunPluginCommand, Save, ShowPluginPanel, ShowWhatsNew,
    ToggleExplorer, ToggleGit, ZoomIn, ZoomOut, ZoomReset,
};
use crate::state::launch::{self, LaunchError, Target};
use crate::state::recents::{self, Recents};
use crate::state::settings::{Settings, SettingsCategory, Startup};
use crate::state::tabs::Tabs;
use crate::theme::PaletteExt;
use crate::theme::metrics::{EXPLORER_WIDTH, EXPLORER_WIDTH_MAX, EXPLORER_WIDTH_MIN};
use telaio_editor::state::editor::{EditorState, estimate_lines};
use telaio_editor::state::syntax::Syntax;

use super::choice::{Choice, ChoiceStyle, ask};
use super::document_icons::DocumentIcons;
use super::explorer::{ExplorerEvent, ExplorerView};
use super::find_files::{OpenFindInFiles, OpenReplaceInFiles};
use super::git::GitModel;
use telaio_editor::VimCommand;
use telaio_editor::views::editor::{EditorEvent, EditorView};

/// Files at least this big show their first [`HEAD_BYTES`] while the rest loads.
const HEAD_THRESHOLD: u64 = 8 * 1024 * 1024;
/// How much of a big file is read first: many screens, and still under a millisecond.
const HEAD_BYTES: usize = 256 * 1024;
/// The longest first line read for a shebang (`#!/usr/bin/env python3`).
const SHEBANG_MAX: usize = 256;

/// What the content area shows.
enum Content {
    /// Nothing opened: the empty state with the recents.
    Welcome,
    /// Something could not be opened: a title and a detail.
    Message(SharedString, Option<SharedString>),
    /// The open documents: the one file of file mode, or the tabs of folder mode (with none yet,
    /// a placeholder).
    Documents,
}

/// What the panel at the left of folder mode shows, switched from the status bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SidePanel {
    /// The explorer.
    #[default]
    Files,
    /// The Git panel.
    Git,
    /// One of the plugins' ([`AppView::plugin_panels`]).
    Plugin(usize),
}

/// What an open document shows.
pub(crate) enum DocumentView {
    /// Its file is being read.
    Loading,
    /// It could not be shown: a title and a detail.
    Message(SharedString, Option<SharedString>),
    Editor(Entity<EditorView>),
    /// The diff of a changed file (`views/git/diff_view.rs`). There is one, reused.
    Diff(Entity<super::git::DiffView>),
    /// The commit log of the repository (`views/git/history_view.rs`). There is one.
    History(Entity<super::git::HistoryView>),
    /// Results of Find in files left in a tab (`views/find_results.rs`).
    FindResults(Entity<super::find_results::FindResultsView>),
    /// The uses of a definition (ted-definition, #175).
    Usages(Entity<ted_definition::UsagesView>),
    /// The Markdown preview of an editor in a tab of its own (ted-markdown).
    Preview(Entity<ted_markdown::MarkdownPreview>),
    /// The release notes of this version (`views/whats_new.rs`). There is one.
    WhatsNew(Entity<telaio_app::whats_new::WhatsNewView>),
}

/// One open file: a tab in folder mode, the whole window in file mode.
pub(crate) struct Document {
    /// Tells the loads apart: a load whose document was closed meanwhile is dropped.
    pub(crate) id: u64,
    /// `None` for a new document, kept in memory until it is saved.
    pub(crate) path: Option<PathBuf>,
    /// The number in the name of a new document ("Untitled 2"), from 1. Unused with a path.
    pub(crate) untitled: usize,
    pub(crate) view: DocumentView,
    /// The name shown instead of the file's: the diff tab's.
    pub(crate) title: Option<String>,
    /// Keeps the window title in step with the editor (its dirty state).
    pub(crate) _subscription: Option<Subscription>,
    /// The preview of a Markdown document and its view, made when it first shows
    /// (`views/markdown.rs`).
    pub(crate) markdown: Option<Entity<ted_markdown::MarkdownPreview>>,
}

impl Document {
    /// The name of its tab and of the window title: the file name, or "Untitled".
    pub(crate) fn name(&self) -> String {
        if let Some(title) = &self.title {
            return title.clone();
        }
        match (&self.path, self.untitled) {
            (Some(path), _) => launch::display_name(path),
            (None, 1) => t!("open.untitled").into_owned(),
            (None, number) => t!("open.untitled_numbered", number = number).into_owned(),
        }
    }

    pub(crate) fn editor(&self) -> Option<&Entity<EditorView>> {
        match &self.view {
            DocumentView::Editor(editor) => Some(editor),
            _ => None,
        }
    }

    /// The editor whose text the tab saves, with `Ctrl+S`, and asks about before closing: the
    /// file's editor, or the right side of the diff's comparer (#144).
    pub(crate) fn saved_editor(&self, cx: &App) -> Option<Entity<EditorView>> {
        match &self.view {
            DocumentView::Editor(editor) => Some(editor.clone()),
            DocumentView::Diff(diff) => diff
                .read(cx)
                .comparer
                .as_ref()
                .map(|comparer| comparer.read(cx).right().clone()),
            _ => None,
        }
    }
}

/// Pixels of touchpad travel, with Ctrl held, for one step of the editor's font size.
const ZOOM_SCROLL_STEP: f32 = 40.0;

/// The root view of the main window.
pub struct AppView {
    /// The settings in effect, read once at startup.
    pub settings: Settings,
    /// The recently opened folders and files.
    pub(crate) recents: Recents,
    /// The workspace switcher of the title bar, opened by its button or by `Ctrl+P` (#139).
    pub(crate) switcher: Entity<WorkspaceSwitcherState>,
    /// What is open: `None` in the empty state.
    pub(crate) target: Option<Target>,
    content: Content,
    /// The open files, in tab order.
    pub(crate) documents: Tabs<Document>,
    /// The id of the next document opened.
    next_document: u64,
    pub(crate) focus_handle: FocusHandle,
    /// The explorer of folder mode, with the subscription to its events.
    pub(crate) explorer: Option<(Entity<ExplorerView>, Subscription)>,
    /// Whether the side panel (the explorer or the Git panel) is shown.
    pub(crate) explorer_visible: bool,
    /// Which panel the side panel shows.
    pub(crate) side_panel: SidePanel,
    /// The scroll of the Git panel's rows.
    /// The Git panel, shown in place of the explorer.
    pub(crate) git_panel: Entity<super::git::GitPanel>,
    /// ted's answers to the Git views (`TedGitHost`).
    pub(crate) git_host: std::rc::Rc<dyn super::git::GitHost>,
    /// The explorer panel's width, changed by dragging its edge.
    explorer_width: f32,
    /// Where Find in files was left in an earlier session (#186), given to it when it is first
    /// opened.
    pub(crate) find_files_geometry: Option<crate::state::window::FindFilesGeometry>,
    /// How the history tab's panes and columns were left (#197).
    pub(crate) history_layout: crate::state::window::HistoryLayout,
    /// While the explorer's edge is dragged.
    resizing_explorer: bool,
    /// Touchpad travel with Ctrl held not yet turned into a zoom step (#111).
    zoom_scroll: f32,
    /// How the Markdown split view is shared (#102).
    pub(crate) markdown_split: Entity<ted_markdown::MarkdownSplit>,
    /// The window title last set, so it is only set again when it changes.
    last_title: String,
    /// The user chose to close the window without saving: it may close now.
    pub(crate) closing: bool,
    /// The category the Settings modal shows.
    pub(crate) settings_category: SettingsCategory,
    /// The scroll of the Settings page, so a link can open it at a card (#120).
    pub(crate) settings_scroll: ScrollHandle,
    /// The exclude patterns field of the Settings modal, made when it opens.
    /// The Keyboard page of Settings (#219), while it is open.
    pub(crate) keymap_page: Option<super::keymap::KeymapPage>,
    pub(crate) exclude_input: Option<Entity<InputState>>,
    /// The opacity sliders of Settings (#212), made each time it opens.
    pub(crate) opacity_sliders: Option<super::settings::OpacitySliders>,
    /// The custom occurrences color field of Settings, while it is open (#133).
    pub(crate) occurrences_input: Option<Entity<InputState>>,
    /// The font pickers of Settings, made when it opens (#208).
    pub(crate) font_selects: Option<super::settings_fonts::FontSelects>,
    /// The Git page of the Settings modal, made when it opens.
    pub(crate) git_settings: Option<Entity<telaio_git_ui::GitSettings>>,
    /// The scroll of the empty state, for its scrollbar.
    pub(crate) welcome_scroll: ScrollHandle,
    /// Git: availability, the folder's repository and its status, the commit box and the
    /// commands in flight.
    pub(crate) git: Entity<GitModel>,
    /// The comparer's split (the left side's share of the width), remembered while ted runs
    /// The branch menu of the status bar.
    pub(crate) branch_menu: Entity<telaio_git_ui::BranchMenu>,
    /// Gives the focus back when the branch menu opened from the global search closes.
    pub(crate) branch_menu_closed: Option<Subscription>,
    /// The Find in files window, made the first time it opens, and whether it shows.
    pub(crate) find_files: Option<(Entity<super::find_files::FindFilesView>, Subscription)>,
    pub(crate) find_files_open: bool,
    /// A match to select in a file once it has loaded (Find in files).
    pub(crate) pending_reveal: Option<(PathBuf, std::ops::Range<usize>)>,
    /// A line and a column to put the cursor on in a file once it has loaded (F4 in the diff tab,
    /// the links of the console).
    pub(crate) pending_place: Option<(PathBuf, (usize, usize))>,
    /// The bounds of the active tab in the last frame, where `Shift+F10` opens its menu.
    pub(crate) tab_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// Files or folders dragged from outside over the window: how many files, and whether a
    /// folder is among them, for the drop overlay (#98).
    pub(crate) external_drag: Option<(usize, bool)>,
    /// The in-app updater (#99), telaio-app's.
    pub(crate) updater: Entity<telaio_app::update::Updater>,
    /// The context menu `Shift+F10` opened, while it is open.
    pub(crate) keyboard_menu: Option<super::keyboard_menu::KeyboardMenu>,
    /// The language menu of the status bar.
    pub(crate) language_menu: Entity<super::language_menu::LanguageMenu>,
    /// ted's icon on the files it opens by default (Linux).
    pub(crate) document_icons: DocumentIcons,
    /// The files of the open folder, for the global search: the last listing.
    pub(crate) file_index: Option<Arc<ted_workspace::FileIndex>>,
    /// The folder whose files are being listed.
    pub(crate) indexing: Option<PathBuf>,
    /// The results of the open global search.
    pub(crate) search: Option<WeakEntity<super::search::SearchResults>>,
    /// Go to definition: the index of the open folder and the Back and Forward history (#168).
    pub(crate) definitions: Entity<Definitions>,
    /// Format the file (#120).
    pub(crate) formatter: Entity<Formatter>,
    /// The tabs of the open folder, by branch (#214).
    pub(crate) session: super::session::Session,
    /// The panels of the installed plugins (#226).
    pub(crate) plugins: super::plugins::Plugins,
    pub(crate) plugin_panels: Vec<super::plugin_panel::PanelSlot>,
    pub(crate) plugin_commands: Vec<ted_plugins::PluginCommand>,
    /// What a plugin says in the status bar (#247), and what takes it away.
    pub(crate) plugin_notice: Option<(ted_plugins::Notice, Option<Task<()>>)>,
    /// Whether the user is in this window.
    pub(crate) window_active: bool,
    /// The talk with each of their plugins in the open folder.
    pub(crate) plugin_sessions:
        HashMap<ted_plugins::PluginId, Entity<super::plugin_session::PluginSession>>,
    /// For what the plugins ask for, which comes with no window.
    pub(super) window: AnyWindowHandle,
    /// What their buttons in the gutter of each editor run (#252).
    pub(super) gutter_runs: HashMap<EntityId, super::plugin_gutter::GutterRuns>,
    /// What runs for them, and its output (#227).
    pub(crate) tasks: Entity<super::tasks::Tasks>,
    pub(super) console: Entity<super::console::ConsoleView>,
    pub(super) console_size: super::console::ConsoleSize,
    /// Checks the open file on disk when the window gets the focus back.
    _activation: Subscription,
    _focus_lost: Subscription,
}

impl AppView {
    pub fn new(
        settings: Settings,
        paths: Vec<PathBuf>,
        show_whats_new: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);
        let activation = cx.observe_window_activation(window, |this, window, cx| {
            this.window_active = window.is_window_active();
            for session in this.plugin_sessions.values() {
                let active = this.window_active;
                session.update(cx, |session, cx| session.set_active(active, cx));
            }
            if window.is_window_active() {
                this.check_disk(window, cx);
                this.git
                    .update(cx, |git, cx| git.window_activated(window, cx));
            }
        });
        // What had it no longer shows, as the field of a side panel that is hidden: the shortcuts
        // need something that does.
        let focus_lost = cx.on_focus_lost(window, |this, window, cx| {
            if window.has_active_dialog(cx) {
                return;
            }
            match this.editor().cloned() {
                Some(editor) => editor.read(cx).focus_handle().clone().focus(window, cx),
                None => this.focus_handle.focus(window, cx),
            }
        });
        let (git, git_panel, git_host) =
            Self::new_git_model(super::git::git_config(&settings), window, cx);
        let switcher = cx.new(|cx| WorkspaceSwitcherState::new(window, cx));
        cx.subscribe_in(&switcher, window, |view, _, event, window, cx| {
            view.switcher_event(event, window, cx)
        })
        .detach();
        let branch_menu = {
            let (git, host) = (git.clone(), git_host.clone());
            let shortcuts = super::keymap::branch_menu_shortcuts();
            cx.new(|cx| telaio_git_ui::BranchMenu::new(git, host, shortcuts, window, cx))
        };
        let language_menu = super::language_menu::new_language_menu(window, cx);
        let check_updates = settings.check_updates;
        let tasks = cx.new(|_| super::tasks::Tasks::default());
        // The console, and the dot of the status bar.
        cx.observe(&tasks, |view, _, cx| {
            view.update_gutter_states(cx);
            cx.notify();
        })
        .detach();
        let console = cx.new(|cx| super::console::ConsoleView::new(tasks.clone(), cx));
        cx.subscribe_in(&console, window, |view, _, event, window, cx| {
            view.console_event(event, window, cx)
        })
        .detach();
        let markdown_split = cx.new(|_| ted_markdown::MarkdownSplit::default());
        cx.observe(&markdown_split, |_, _, cx| cx.notify()).detach();
        let definitions = {
            let on = settings
                .features
                .enabled(crate::state::features::Feature::GoToDefinition);
            let definition = settings.features.definition.clone();
            cx.new(|_| {
                Definitions::new(on, definition, || crate::state::keymap::hint("find_usages"))
            })
        };
        cx.observe(&definitions, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&definitions, window, |view, _, event, window, cx| {
            view.definition_event(event, window, cx)
        })
        .detach();
        let formatter = cx.new(|_| Formatter::new(settings.features.format.clone()));
        cx.observe(&formatter, |_, _, cx| cx.notify()).detach();
        cx.subscribe_in(&formatter, window, |view, _, event, window, cx| {
            view.format_event(event, window, cx)
        })
        .detach();
        let mut view = Self {
            settings,
            recents: recents::load(),
            switcher,
            target: None,
            content: Content::Welcome,
            documents: Tabs::default(),
            next_document: 0,
            focus_handle,
            explorer: None,
            explorer_visible: true,
            side_panel: SidePanel::default(),
            git_panel,
            git_host,
            explorer_width: EXPLORER_WIDTH,
            find_files_geometry: None,
            history_layout: Default::default(),
            resizing_explorer: false,
            zoom_scroll: 0.0,
            markdown_split,
            last_title: String::new(),
            closing: false,
            settings_category: SettingsCategory::default(),
            settings_scroll: ScrollHandle::default(),
            keymap_page: None,
            exclude_input: None,
            opacity_sliders: None,
            occurrences_input: None,
            font_selects: None,
            git_settings: None,
            welcome_scroll: ScrollHandle::new(),
            git,
            branch_menu,
            branch_menu_closed: None,
            language_menu,
            find_files: None,
            find_files_open: false,
            pending_reveal: None,
            pending_place: None,
            tab_bounds: Rc::default(),
            keyboard_menu: None,
            external_drag: None,
            updater: Self::new_updater(check_updates, cx),
            document_icons: DocumentIcons::default(),
            file_index: None,
            indexing: None,
            search: None,
            definitions,
            formatter,
            session: Default::default(),
            plugins: super::plugins::Plugins::default(),
            plugin_panels: Vec::new(),
            plugin_commands: Vec::new(),
            plugin_notice: None,
            window_active: true,
            plugin_sessions: HashMap::new(),
            window: window.window_handle(),
            gutter_runs: HashMap::new(),
            tasks,
            console,
            console_size: Default::default(),
            _activation: activation,
            _focus_lost: focus_lost,
        };
        // Quitting does not always close the window first (the updater's restart).
        cx.on_app_quit(|view, cx| {
            view.save_on_exit();
            view.tasks.update(cx, |tasks, _| tasks.kill_all());
            async {}
        })
        .detach();
        view.detect_git(cx);
        view.load_plugins(cx);
        view.follow_document_icons(cx);
        view.update_title(window, cx);
        view.open_paths(&paths, window, cx);
        if paths.is_empty() && view.settings.startup == Startup::NewFile {
            view.open_untitled(window, cx);
        }
        if show_whats_new {
            view.open_whats_new(window, cx);
        }
        view.apply_debug_open(window, cx);
        view
    }

    /// `TED_OPEN=settings` or `settings-about` opens the Settings modal at startup, to check or
    /// screenshot it. Not a feature: unknown values are ignored.
    fn apply_debug_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let category = match std::env::var("TED_OPEN").as_deref() {
            Ok("settings") => SettingsCategory::Appearance,
            Ok("settings-about") => SettingsCategory::About,
            _ => return,
        };
        self.settings_category = category;
        // A dialog needs the window's `Root`, which does not exist yet while this view is being
        // built: wait one tick, as Postino does.
        let weak = cx.weak_entity();
        window.defer(cx, move |window, cx| {
            let _ = weak.update(cx, |view, cx| view.open_settings(window, cx));
        });
    }

    /// Opens the keyboard shortcuts cheat sheet (telaio's), listing `state::shortcuts`. A no-op
    /// while another dialog shows.
    pub(crate) fn open_shortcuts(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        open_shortcuts_dialog(crate::state::shortcuts::groups(), window, cx);
    }

    /// Shows `panel` at the left, or hides the side panel when it already shows it. Only in
    /// folder mode.
    pub(crate) fn toggle_side_panel(&mut self, panel: SidePanel, cx: &mut Context<Self>) {
        if self.explorer.is_none()
            || (panel == SidePanel::Git && !self.feature_on(crate::state::features::Feature::Git))
        {
            return;
        }
        if self.explorer_visible && self.side_panel == panel {
            self.explorer_visible = false;
        } else {
            self.explorer_visible = true;
            self.side_panel = panel;
            if panel == SidePanel::Git {
                self.git.update(cx, |git, cx| git.refresh_status(cx));
            }
        }
        self.update_plugin_panels(cx);
        cx.notify();
    }

    /// The editor shown, if any.
    pub(crate) fn editor(&self) -> Option<&Entity<EditorView>> {
        match self.content {
            Content::Documents => self.documents.active().and_then(Document::editor),
            _ => None,
        }
    }

    /// The editor the active tab saves when it is not a file's: the diff's right side (#144).
    pub(crate) fn active_saved_editor(&self, cx: &App) -> Option<Entity<EditorView>> {
        match self.content {
            Content::Documents => self
                .documents
                .active()
                .and_then(|document| document.saved_editor(cx)),
            _ => None,
        }
    }

    /// The editors of every open document, for the questions about unsaved changes.
    pub(crate) fn editors(&self, cx: &App) -> Vec<Entity<EditorView>> {
        self.documents
            .items()
            .iter()
            .filter_map(|document| document.saved_editor(cx))
            .collect()
    }

    /// Whether the tab bar shows: always in folder mode with a file open, and in file mode once
    /// more than one file is open (`ted a.txt b.txt`).
    pub(crate) fn shows_tabs(&self) -> bool {
        match self.explorer {
            Some(_) => !self.documents.is_empty(),
            None => self.documents.items().len() > 1,
        }
    }

    /// Opens what the command line (or Finder) names, in order: the first folder with the
    /// explorer, then every file in its own tab. Without a folder the files open alone, in tabs.
    /// More folders than one are not opened.
    pub(crate) fn open_paths(
        &mut self,
        paths: &[PathBuf],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = paths.iter().position(|path| path.is_dir());
        if let Some(index) = folder {
            self.open_path(&paths[index], window, cx);
        }
        for (index, path) in paths.iter().enumerate() {
            if Some(index) == folder {
                continue;
            }
            if path.is_dir() {
                log::warn!("only the first folder given is opened");
                continue;
            }
            match (&self.target, launch::resolve(path)) {
                // A file after the first one joins the open ones as a tab.
                (Some(_), Ok(Target::File(file))) => {
                    self.recents.add(&Target::File(file.clone()));
                    recents::save(&self.recents);
                    self.open_document(file, window, cx);
                }
                _ => self.open_path(path, window, cx),
            }
        }
    }

    /// Opens a file or a folder, from the command line, a dialog, the explorer or the recents. A
    /// file gets a tab in folder mode and next to the files already open in file mode; anything
    /// else replaces what is open, asking first when that has unsaved changes.
    pub(crate) fn open_path(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let adds_tab = self.explorer.is_some() || !self.documents.is_empty();
        match launch::resolve(path) {
            Ok(Target::File(file)) if adds_tab => {
                log::info!("opening a file");
                self.recents.add(&Target::File(file.clone()));
                recents::save(&self.recents);
                self.open_document(file, window, cx);
            }
            // Another folder with a workspace open: ask where (#147).
            Ok(Target::Folder(folder))
                if self.open_folder().is_some_and(|open| *open != folder) =>
            {
                self.ask_where_to_open(folder, window, cx);
            }
            Ok(target) => self.replace_with(target, window, cx),
            Err(error) => {
                let (title, path) = match &error {
                    LaunchError::NotFound(path) => (t!("open.not_found"), path),
                    LaunchError::Unreadable(path, _) => (t!("open.unreadable"), path),
                };
                log::warn!("cannot open a path: {error:?}");
                self.recents.remove(path);
                recents::save(&self.recents);
                let detail = path.display().to_string();
                if self.documents.is_empty() {
                    self.content = Content::Message(title.into_owned().into(), Some(detail.into()));
                } else {
                    // Keep the open documents: say it in a notification instead.
                    window.push_notification(
                        Notification::warning(detail).title(title.into_owned()),
                        cx,
                    );
                }
                self.update_title(window, cx);
                cx.notify();
            }
        }
    }

    /// Replaces what is open with `target`, asking first when it has unsaved changes.
    fn replace_with(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let editors = self.editors(cx);
        self.confirm_discard(editors, window, cx, move |this, window, cx| {
            this.confirm_stop_tasks(false, window, cx, move |this, window, cx| {
                this.open_target(target, window, cx)
            })
        });
    }

    /// The folder of the open workspace, if one is open.
    pub(crate) fn open_folder(&self) -> Option<&PathBuf> {
        match (&self.explorer, &self.target) {
            (Some(_), Some(Target::Folder(root))) => Some(root),
            _ => None,
        }
    }

    /// Asks whether `folder` opens in this window, in a new one, or not at all (#147). This window
    /// is the suggested answer, taken with Enter (#155).
    fn ask_where_to_open(&mut self, folder: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let name = launch::display_name(&folder);
        let current = self
            .open_folder()
            .map(|root| launch::display_name(root))
            .unwrap_or_default();
        let answer = ask(
            window,
            cx,
            t!("open.where.title", name = name),
            t!(
                "open.where.detail",
                current = current,
                path = folder.display().to_string()
            ),
            vec![
                Choice::new(t!("common.cancel"), ChoiceStyle::Secondary),
                Choice::new(t!("open.where.new_window"), ChoiceStyle::Secondary),
                Choice::new(t!("open.where.this_window"), ChoiceStyle::Primary),
            ],
        );
        cx.spawn_in(window, async move |this, cx| {
            let choice = answer.recv().await;
            let _ = this.update_in(cx, |this, window, cx| {
                // The dialog gives the focus back to the switcher, gone by now: take it here, so
                // the shortcuts keep working whatever the answer.
                window.focus(&this.focus_handle, cx);
                match choice {
                    Ok(2) => this.replace_with(Target::Folder(folder), window, cx),
                    Ok(1) => {
                        this.recents.add(&Target::Folder(folder.clone()));
                        recents::save(&this.recents);
                        spawn_window(Some(&folder));
                    }
                    // Cancel, Esc or the close button.
                    _ => {}
                }
            });
        })
        .detach();
    }

    /// Opens a file alone (file mode) or a folder, replacing what was open.
    fn open_target(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        self.recents.add(&target);
        recents::save(&self.recents);
        self.save_session();
        self.session = Default::default();
        self.drop_plugin_panels();
        self.clear_tasks(cx);
        self.documents.clear();
        self.content = Content::Documents;
        match target {
            Target::File(file) => {
                log::info!("opening a file");
                self.explorer = None;
                self.features_folder_opened(None, cx);
                self.target = Some(Target::File(file.clone()));
                self.discover_git_repo(cx);
                self.open_document(file, window, cx);
            }
            Target::Folder(root) => {
                log::info!("opening a folder");
                self.features_folder_opened(Some(&root), cx);
                let excludes = self.settings.explorer_exclude.clone();
                let follow = self.settings.explorer_follow_active;
                let explorer = cx.new(|cx| {
                    let mut explorer = ExplorerView::new(root.clone(), &excludes, cx);
                    explorer.set_follow_active(follow, cx);
                    explorer
                });
                let subscription = cx.subscribe_in(
                    &explorer,
                    window,
                    |this, _, event: &ExplorerEvent, window, cx| match event {
                        ExplorerEvent::Open(path) => this.open_path(path, window, cx),
                        ExplorerEvent::Move { from, to_dir } => {
                            this.move_entry(from.clone(), to_dir.clone(), window, cx)
                        }
                        ExplorerEvent::ToggleFollow => this.toggle_follow_active(window, cx),
                        ExplorerEvent::Renamed { from, to } => {
                            this.retarget_documents(from, to, window, cx)
                        }
                        ExplorerEvent::Delete { path, folder } => {
                            this.delete_entry(path.clone(), *folder, window, cx)
                        }
                    },
                );
                self.explorer = Some((explorer, subscription));
                self.explorer_visible = true;
                self.side_panel = SidePanel::Files;
                self.target = Some(Target::Folder(root.clone()));
                self.start_session(root, window, cx);
                self.discover_git_repo(cx);
                self.update_title(window, cx);
                cx.notify();
            }
        }
    }

    /// Shows `path`: its tab when it is already open, otherwise a new one that loads it.
    fn open_document(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.content = Content::Documents;
        if let Some(index) = self
            .documents
            .position(|document| document.path.as_deref() == Some(path.as_path()))
        {
            self.activate_document(index, window, cx);
            return;
        }
        let document = self.unread_document(path.clone());
        let id = document.id;
        self.documents.open(document);
        self.load(id, path, window, cx);
        self.document_shown(window, cx);
    }

    /// A document for `path`, whose file is not read yet.
    pub(crate) fn unread_document(&mut self, path: PathBuf) -> Document {
        let id = self.next_document;
        self.next_document += 1;
        Document {
            id,
            path: Some(path),
            untitled: 0,
            view: DocumentView::Loading,
            title: None,
            _subscription: None,
            markdown: None,
        }
    }

    /// Creates a new untitled document (`Ctrl+N`) in a new tab, next to what is open. In file
    /// mode the tab bar shows from the second document on.
    /// The explorer's crosshair (#181): follows the active tab from now on, or stops. Turning it
    /// on selects the file shown at once.
    fn toggle_follow_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let follow = !self.settings.explorer_follow_active;
        self.change(window, cx, |settings| {
            settings.explorer_follow_active = follow
        });
        if let Some((explorer, _)) = &self.explorer {
            explorer.update(cx, |explorer, cx| explorer.set_follow_active(follow, cx));
        }
        if follow {
            self.reveal_active(window, cx);
        }
    }

    /// `Alt+F1`, Show in explorer (#181): selects the file shown in the explorer once.
    fn reveal_in_explorer(
        &mut self,
        _: &crate::actions::RevealInExplorer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.explorer.is_none() {
            return;
        }
        // The explorer shows, also when the Git panel had its place.
        self.explorer_visible = true;
        self.side_panel = SidePanel::Files;
        self.update_plugin_panels(cx);
        self.reveal_active(window, cx);
    }

    /// Shows the file of the active tab selected in the explorer, with the focus there (#121).
    fn reveal_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some((explorer, _)), Some(path)) = (
            &self.explorer,
            self.documents.active().and_then(|doc| doc.path.clone()),
        ) else {
            return;
        };
        explorer.update(cx, |explorer, cx| explorer.reveal(&path, cx));
        let focus = explorer.read(cx).focus_handle(cx);
        focus.focus(window, cx);
    }

    /// Opens the `.editorconfig` that applies to the active file, the nearest one up to the open
    /// folder. With none, creates one at the folder's root (or next to the file in file mode)
    /// with the file's indentation and line separator, and opens it (#119).
    pub(crate) fn open_editorconfig(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.documents.active().and_then(|doc| doc.path.clone()) else {
            return;
        };
        let Some(dir) = path.parent().map(Path::to_path_buf) else {
            return;
        };
        let root = match &self.target {
            Some(Target::Folder(root)) => Some(root.clone()),
            _ => None,
        };
        let (indent, ending) = self.editor().map_or((None, LineEnding::Lf), |editor| {
            let buffer = &editor.read(cx).state.buffer;
            (buffer.indent(), buffer.line_ending())
        });
        let template = editorconfig_template(indent, ending, &self.settings);
        cx.spawn_in(window, async move |this, cx| {
            let found = cx
                .background_spawn(async move {
                    match ted_workspace::find_editorconfig(&dir, root.as_deref()) {
                        Some(found) => Ok(found),
                        None => ted_workspace::create_editorconfig(
                            root.as_deref().unwrap_or(&dir),
                            &template,
                        ),
                    }
                })
                .await;
            match found {
                Ok(found) => {
                    let _ = this.update_in(cx, |app, window, cx| app.open_path(&found, window, cx));
                }
                Err(error) => log::warn!("cannot create .editorconfig: {error}"),
            }
        })
        .detach();
    }

    /// The width of the left panel, saved with the window (#110).
    pub fn explorer_width(&self) -> f32 {
        self.explorer_width
    }

    /// Restores the saved width of the left panel.
    pub fn set_explorer_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if width.is_finite() {
            self.explorer_width = width.clamp(EXPLORER_WIDTH_MIN, EXPLORER_WIDTH_MAX);
            cx.notify();
        }
    }

    pub(crate) fn new_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_untitled(window, cx);
    }

    /// Opens an empty document with no file, named with the lowest number no other one uses.
    fn open_untitled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        log::info!("creating a new document");
        let mut untitled = 1;
        while self
            .documents
            .position(|document| document.path.is_none() && document.untitled == untitled)
            .is_some()
        {
            untitled += 1;
        }
        let mut state = EditorState::new(Buffer::default());
        state.syntax = Syntax::new(Language::PlainText, self.settings.highlight_max_bytes());
        let editor = cx.new(|cx| new_editor(state, cx));
        self.definitions
            .update(cx, |definitions, cx| definitions.connect(&editor, cx));
        let observe = cx.observe_in(&editor, window, |this, _, window, cx| {
            this.update_title(window, cx)
        });
        let subscription = Subscription::join(observe, Self::subscribe_editor(&editor, window, cx));
        let id = self.next_document;
        self.next_document += 1;
        self.content = Content::Documents;
        self.documents.open(Document {
            id,
            path: None,
            untitled,
            view: DocumentView::Editor(editor),
            title: None,
            _subscription: Some(subscription),
            markdown: None,
        });
        self.document_shown(window, cx);
    }

    /// Opens a document that is not a file (the diff tab) in a new tab, named `title`.
    pub(crate) fn open_document_view(
        &mut self,
        view: DocumentView,
        title: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.next_document;
        self.next_document += 1;
        self.content = Content::Documents;
        self.documents.open(Document {
            id,
            path: None,
            untitled: 0,
            view,
            title,
            _subscription: None,
            markdown: None,
        });
        self.document_shown(window, cx);
    }

    /// After a new document was saved as `path`: it becomes a normal file, with its name, its
    /// language and its place in the recents.
    pub(crate) fn saved_as(
        &mut self,
        editor: &Entity<EditorView>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let max_bytes = self.settings.highlight_max_bytes();
        editor.update(cx, |editor, cx| {
            let state = &mut editor.state;
            state.syntax = Syntax::new(detect_language(&path, &state.buffer), max_bytes);
            state.path = Some(path.clone());
            super::languages::apply_language_defaults(state, cx);
            cx.notify();
        });
        if let Some(index) = self
            .documents
            .position(|document| document.editor() == Some(editor))
            && let Some(document) = self.documents.get_mut(index)
        {
            document.path = Some(path.clone());
        }
        self.recents.add(&Target::File(path));
        recents::save(&self.recents);
        self.document_shown(window, cx);
    }

    /// Makes the tab at `index` the one shown.
    pub(crate) fn activate_document(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.documents.activate(index) {
            self.document_shown(window, cx);
            self.check_disk(window, cx);
        }
    }

    /// After another document became the active one: focus its editor, reveal it in the
    /// explorer and retitle the window.
    pub(crate) fn document_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.read_active(window, cx);
        self.tabs_changed(cx);
        // Without a folder, the title bar's switcher names the file shown.
        if self.explorer.is_none()
            && let Some(document) = self.documents.active()
        {
            self.target = document.path.clone().map(Target::File);
        }
        match self.documents.active() {
            Some(document) => {
                if let Some(editor) = document.editor() {
                    let focus = editor.read(cx).focus_handle().clone();
                    focus.focus(window, cx);
                } else if let DocumentView::Diff(diff) = &document.view {
                    // So F7, Shift+F7 and F4 work after a tab switch.
                    let focus = diff.read(cx).focus_handle().clone();
                    focus.focus(window, cx);
                } else if let DocumentView::Preview(preview) = &document.view {
                    preview.read(cx).focus_handle(cx).focus(window, cx);
                } else if let DocumentView::Usages(usages) = &document.view {
                    // Its arrows and Enter.
                    usages.read(cx).focus_handle(cx).focus(window, cx);
                } else {
                    // The editor that had it no longer shows, and the shortcuts need one that does.
                    self.focus_handle.focus(window, cx);
                }
                // Only while the explorer follows the active tab (#181), off by default.
                if self.settings.explorer_follow_active
                    && let (Some((explorer, _)), Some(path)) = (&self.explorer, &document.path)
                {
                    let path = path.clone();
                    explorer.update(cx, |explorer, cx| explorer.reveal(&path, cx));
                }
            }
            None => self.focus_handle.focus(window, cx),
        }
        self.update_title(window, cx);
        cx.notify();
    }

    /// Closes the document with `id`, asking first when it has unsaved changes.
    /// What a document's editor reports: Show diff of its change panel and the Vim command line
    /// (#163).
    fn subscribe_editor(
        editor: &Entity<EditorView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe_in(
            editor,
            window,
            |this, editor, event: &EditorEvent, window, cx| match event {
                EditorEvent::ShowDiff { line } => this.show_change_diff(editor, *line, window, cx),
                EditorEvent::VimCommand(command) => {
                    this.vim_command(editor, command.clone(), window, cx)
                }
                EditorEvent::VimChanged => cx.notify(),
                EditorEvent::Changed => {
                    this.formatter
                        .update(cx, |formatter, cx| formatter.edited(editor, cx));
                    this.definitions
                        .update(cx, |definitions, cx| definitions.edited(editor, cx));
                }
                EditorEvent::GutterIcon { id, kind, position } => {
                    this.gutter_icon_clicked(editor, *id, *kind, *position, window, cx)
                }
                EditorEvent::FollowLink { offset } => {
                    this.definitions.update(cx, |definitions, cx| {
                        definitions.go_to_definition(editor, *offset, window, cx)
                    })
                }
            },
        )
    }

    /// `:w`, `:q`, `:q!`, `:wq` and `:e <file>` in the document of `editor`, which has the focus.
    fn vim_command(
        &mut self,
        editor: &Entity<EditorView>,
        command: VimCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, path)) = self
            .documents
            .items()
            .iter()
            .find(|document| document.editor() == Some(editor))
            .map(|document| (document.id, document.path.clone()))
        else {
            return;
        };
        match command {
            // Relative to the document's folder, then to the open folder.
            VimCommand::Edit(file) => {
                let file = PathBuf::from(file);
                let base = path
                    .as_deref()
                    .and_then(Path::parent)
                    .map(Path::to_path_buf)
                    .or_else(|| self.open_folder().cloned());
                let target = match base {
                    Some(base) if file.is_relative() => base.join(file),
                    _ => file,
                };
                self.open_path(&target, window, cx);
            }
            VimCommand::Write => self.save(window, cx).detach(),
            VimCommand::Quit => self.close_document(id, window, cx),
            VimCommand::ForceQuit => self.close_unchecked(id, window, cx),
            VimCommand::WriteQuit => {
                let saved = self.save(window, cx);
                cx.spawn_in(window, async move |this, cx| {
                    if saved.await {
                        let _ = this
                            .update_in(cx, |this, window, cx| this.close_unchecked(id, window, cx));
                    }
                })
                .detach();
            }
        }
    }

    pub(crate) fn close_document(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.documents.position(|document| document.id == id) else {
            return;
        };
        let editors = self.documents.items()[index].saved_editor(cx);
        self.confirm_discard(
            editors.into_iter().collect(),
            window,
            cx,
            move |this, window, cx| this.close_unchecked(id, window, cx),
        );
    }

    /// Close others: closes every document but `keep`, each asking first when it has unsaved
    /// changes.
    /// Closes the document with `id` without asking.
    pub(crate) fn close_unchecked(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.documents.position(|document| document.id == id) else {
            return;
        };
        let active = self.documents.active().map(|document| document.id);
        let closed = self.documents.close(index);
        // Its preview tabs go with it.
        if let Some(editor) = closed.as_ref().and_then(Document::editor) {
            self.close_previews_of(editor, cx);
        }
        // File mode with nothing left to show: back to the welcome screen.
        if self.explorer.is_none() && self.documents.is_empty() {
            self.target = None;
            self.content = Content::Welcome;
        }
        // The one closed was active, or its preview was.
        if self.documents.active().map(|document| document.id) != active {
            self.document_shown(window, cx);
        } else {
            self.tabs_changed(cx);
            cx.notify();
        }
    }

    /// Closes the tabs `scope` names around the one with `id` (the tab menu's Close items). Tabs
    /// with unsaved changes ask once, all together: Save all, Don't save or Cancel. A file that
    /// cannot be saved stays open.
    pub(crate) fn close_scope(
        &mut self,
        id: u64,
        scope: CloseScope,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.documents.position(|document| document.id == id) else {
            return;
        };
        let dirty = self.dirty_flags(cx);
        let ids: Vec<u64> = close_targets(&dirty, index, scope)
            .into_iter()
            .filter_map(|at| self.documents.items().get(at).map(|document| document.id))
            .collect();
        self.close_documents(ids, window, cx);
    }

    /// Whether each open tab has unsaved changes, in the order of the bar.
    pub(crate) fn dirty_flags(&self, cx: &App) -> Vec<bool> {
        self.documents
            .items()
            .iter()
            .map(|document| {
                document
                    .saved_editor(cx)
                    .is_some_and(|editor| editor.read(cx).state.has_unsaved())
            })
            .collect()
    }

    /// Closes the documents `ids`, asking once for those with unsaved changes.
    fn close_documents(&mut self, ids: Vec<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let unsaved: Vec<(u64, Entity<EditorView>)> = ids
            .iter()
            .filter_map(|id| {
                let index = self.documents.position(|document| document.id == *id)?;
                let editor = self.documents.items().get(index)?.saved_editor(cx)?;
                editor.read(cx).state.has_unsaved().then_some((*id, editor))
            })
            .collect();
        if unsaved.is_empty() {
            for id in ids {
                self.close_unchecked(id, window, cx);
            }
            return;
        }
        let names: Vec<SharedString> = unsaved
            .iter()
            .map(|(_, editor)| self.document_name(editor, cx).into())
            .collect();
        let weak = cx.weak_entity();
        open_unsaved_dialog(window, cx, names, move |choice, window, cx| {
            let (ids, unsaved) = (ids.clone(), unsaved.clone());
            let _ = weak.update(cx, |this, cx| match choice {
                UnsavedChoice::Discard => {
                    for id in ids {
                        this.close_unchecked(id, window, cx);
                    }
                }
                UnsavedChoice::SaveAll => {
                    let saves: Vec<(u64, Task<bool>)> = unsaved
                        .into_iter()
                        .map(|(id, editor)| (id, this.save_editor(editor, window, cx)))
                        .collect();
                    cx.spawn_in(window, async move |this, cx| {
                        let mut failed = Vec::new();
                        for (id, save) in saves {
                            if !save.await {
                                failed.push(id);
                            }
                        }
                        let _ = this.update_in(cx, |this, window, cx| {
                            for id in ids.into_iter().filter(|id| !failed.contains(id)) {
                                this.close_unchecked(id, window, cx);
                            }
                        });
                    })
                    .detach();
                }
            });
        });
    }

    /// Asks for a file or a folder with the native dialog and opens it.
    pub(crate) fn prompt_open(
        &mut self,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: !folder,
            directories: folder,
            multiple: false,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.pop() else { return };
            let _ = this.update_in(cx, |view, window, cx| view.open_path(&path, window, cx));
        })
        .detach();
    }

    /// The window title: the file, the folder, or the app name alone.
    pub(crate) fn update_title(&mut self, window: &mut Window, cx: &App) {
        let dirty = self
            .editor()
            .is_some_and(|editor| editor.read(cx).state.has_unsaved());
        let name = self.documents.active().map(Document::name).or(self
            .target
            .as_ref()
            .map(|target| launch::display_name(target.path())));
        let title = match name {
            Some(name) if dirty => format!("\u{25cf} {name} \u{b7} ted"),
            Some(name) => format!("{name} \u{b7} ted"),
            None => "ted".to_string(),
        };
        if title != self.last_title {
            window.set_window_title(&title);
            self.last_title = title;
        }
    }

    /// Loads `path` in the background into the document `id`. A big file shows its start first,
    /// then the whole text replaces it, keeping the cursor and the scroll.
    pub(crate) fn load(
        &mut self,
        id: u64,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let size = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
            let config_path = path.clone();
            let config = cx
                .background_spawn(async move { ted_workspace::editorconfig_for(&config_path) })
                .await;
            if !config.is_empty() {
                log::debug!(
                    "{} applies to {}",
                    ted_workspace::EDITORCONFIG,
                    path.display()
                );
            }
            if size >= HEAD_THRESHOLD {
                let head_path = path.clone();
                let head = cx
                    .background_spawn(async move { load_head(&head_path, HEAD_BYTES) })
                    .await;
                let config = config.clone();
                let _ = this.update_in(cx, |view, window, cx| {
                    view.show(id, head, &config, window, cx)
                });
            }
            let loaded = cx.background_spawn(async move { load_file(&path) }).await;
            let _ = this.update_in(cx, |view, window, cx| {
                view.show(id, loaded, &config, window, cx)
            });
        })
        .detach();
    }

    /// Shows a loaded file in its document: a new editor, or the full text in the editor of its
    /// head. Dropped when the document was closed meanwhile.
    fn show(
        &mut self,
        id: u64,
        loaded: Result<LoadedFile, ted_workspace::LoadError>,
        config: &ted_workspace::EditorConfig,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(index) = self.documents.position(|document| document.id == id) else {
            return;
        };
        let active = self.documents.active_index() == Some(index);
        let Some(document) = self.documents.get_mut(index) else {
            return;
        };
        let loaded = match loaded {
            Ok(loaded) => loaded,
            Err(error) => {
                log::warn!("cannot open a file: {error}");
                document.view = DocumentView::Message(
                    t!("open.unreadable").into_owned().into(),
                    Some(error.to_string().into()),
                );
                cx.notify();
                return;
            }
        };
        let file_size = loaded.size;
        let (path, modified) = (loaded.path.clone(), loaded.modified);
        let (buffer, bom, lossy) = match loaded.content {
            FileContent::Text { buffer, bom, lossy } => (buffer, bom, lossy),
            FileContent::Binary => {
                document.view =
                    DocumentView::Message(t!("editor.binary").into_owned().into(), None);
                cx.notify();
                return;
            }
        };
        match &document.view {
            DocumentView::Editor(editor) => {
                let editor = editor.clone();
                editor.update(cx, |editor, cx| {
                    editor.state.buffer = buffer;
                    editor.state.folds = Default::default();
                    editor.state.expected_lines = None;
                    editor.state.read_only = lossy;
                    editor.state.disk_modified = modified;
                    super::languages::apply_editorconfig(&mut editor.state, config);
                    cx.notify();
                });
                self.update_gutter(&editor, cx);
                self.update_plugin_gutters(cx);
                self.definitions
                    .update(cx, |definitions, cx| definitions.refresh(&editor, cx));
            }
            _ => {
                // Only the start of the file: make room in the gutter for all its lines.
                let expected_lines = (file_size > buffer.len() as u64)
                    .then(|| estimate_lines(file_size, buffer.len(), buffer.line_count()));
                let mut state = EditorState::new(buffer);
                state.expected_lines = expected_lines;
                state.bom = bom;
                // Only the start of a big file: no editing until the whole text replaces it.
                state.read_only = lossy || expected_lines.is_some();
                // A file over the limit is never parsed, not even the start shown first.
                let max_bytes = self.settings.highlight_max_bytes();
                let max_bytes = if file_size > max_bytes as u64 {
                    0
                } else {
                    max_bytes
                };
                state.syntax = Syntax::new(detect_language(&path, &state.buffer), max_bytes);
                state.path = Some(path);
                state.disk_modified = modified;
                super::languages::apply_editorconfig(&mut state, config);
                let editor = cx.new(|cx| new_editor(state, cx));
                self.definitions
                    .update(cx, |definitions, cx| definitions.connect(&editor, cx));
                let observe = cx.observe_in(&editor, window, |this, _, window, cx| {
                    this.update_title(window, cx)
                });
                let events = Self::subscribe_editor(&editor, window, cx);
                document._subscription = Some(Subscription::join(observe, events));
                if active {
                    let focus = editor.read(cx).focus_handle().clone();
                    focus.focus(window, cx);
                }
                document.view = DocumentView::Editor(editor.clone());
                self.update_gutter(&editor, cx);
                self.update_plugin_gutters(cx);
                self.definitions
                    .update(cx, |definitions, cx| definitions.refresh(&editor, cx));
                if let Some(path) = editor.read(cx).state.path.clone() {
                    self.reveal_pending(&path, &editor, window, cx);
                }
            }
        }
        cx.notify();
    }
}

/// Opens another window by running ted again, on `path` when given: each window is its own
/// process, with nothing shared but the files in the config directory. The thread only waits for
/// it, so that a window closed first does not stay as a zombie process.
fn spawn_window(path: Option<&Path>) {
    let program = launch::new_window_program(
        std::env::var_os("APPIMAGE").map(PathBuf::from),
        std::env::current_exe().ok(),
    );
    let Some(program) = program else {
        log::warn!("cannot open a new window: the path of the executable is unknown");
        return;
    };
    log::info!("opening a new window");
    let mut command = std::process::Command::new(&program);
    command.args(path);
    std::thread::spawn(move || match command.spawn() {
        Ok(mut child) => {
            let _ = child.wait();
        }
        Err(error) => log::warn!("cannot open a new window: {error}"),
    });
}

/// The language of a file: from its name, or for a script without an extension, from the
/// shebang in its first line.
pub(crate) fn detect_language(path: &Path, buffer: &Buffer) -> Language {
    match Language::detect(path) {
        Language::PlainText if buffer.line_len(0) <= SHEBANG_MAX => {
            let first_line = buffer.line(0).to_string();
            Language::from_shebang(&first_line).unwrap_or(Language::PlainText)
        }
        language => language,
    }
}

impl AppView {
    /// Something that cannot be shown: its title and detail, and the Open buttons.
    fn render_message(
        &self,
        title: &SharedString,
        detail: Option<&SharedString>,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut state = EmptyState::new(title.clone())
            .icon(Icon::new(IconName::TriangleAlert))
            .action(self.render_open_buttons(cx));
        if let Some(detail) = detail {
            state = state.description(detail.clone());
        }
        div().flex_1().child(state)
    }

    /// While files are dragged over the window from outside: a dashed box over the documents that
    /// says what dropping them does (design `ted 0.7.0`).
    fn render_drop_overlay(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !cx.has_active_drag() {
            self.external_drag = None;
        }
        let (files, folder) = self.external_drag?;
        let palette = cx.palette();
        let title = if folder {
            t!("open.drop_folder")
        } else if files == 1 {
            t!("open.drop_file")
        } else {
            t!("open.drop_files", count = files)
        };
        let detail =
            (!folder && files > 1 && self.explorer.is_some()).then(|| t!("open.drop_tabs"));
        Some(
            div()
                .absolute()
                .top(TITLE_BAR_HEIGHT + px(8.0))
                .left(px(12.0))
                .right(px(12.0))
                .bottom(px(12.0))
                .rounded(px(10.0))
                .border_2()
                .border_dashed()
                .border_color(palette.accent)
                .bg(palette.accent.opacity(0.12))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .child(
                    Icon::new(if folder {
                        IconName::FolderOpen
                    } else {
                        IconName::FileInput
                    })
                    .size(px(28.0))
                    .text_color(palette.accent_text),
                )
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(title.into_owned()),
                )
                .children(detail.map(|detail| {
                    div()
                        .text_size(px(12.5))
                        .text_color(palette.fg_muted)
                        .child(detail.into_owned())
                }))
                .into_any_element(),
        )
    }

    /// The invisible strip on the explorer's right edge that resizes it.
    fn render_resize_handle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // Over the panel's right border, with the divider of Postino (#161).
        Splitter::new("explorer-resize", Axis::Horizontal)
            .at(px(self.explorer_width - 1.0))
            .dragging(self.resizing_explorer)
            .on_press(cx.listener(|this, _, _, cx| {
                this.resizing_explorer = true;
                cx.notify();
            }))
            .on_drag(cx.listener(|this, drag: &SplitterDrag, _, cx| {
                let width = f32::from(drag.offset);
                this.explorer_width = width.clamp(EXPLORER_WIDTH_MIN, EXPLORER_WIDTH_MAX);
                cx.notify();
            }))
            .on_release(cx.listener(|this, _, _, cx| {
                this.resizing_explorer = false;
                let width = this.explorer_width.round();
                cx.background_spawn(
                    async move { crate::state::window::save_explorer_width(width) },
                )
                .detach();
                cx.notify();
            }))
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        log::trace!("render AppView");
        let palette = cx.palette();
        let content = match &self.content {
            Content::Welcome => div()
                .flex_1()
                .min_h_0()
                .when(palette.is_translucent(), |view| view.bg(palette.ground))
                .child(self.render_welcome(cx)),
            Content::Message(title, detail) => self
                .render_message(title, detail.as_ref(), cx)
                .when(palette.is_translucent(), |view| view.bg(palette.ground)),
            Content::Documents => {
                self.ensure_markdown_preview(cx);
                let document = match self.documents.active().map(|document| &document.view) {
                    Some(DocumentView::Editor(editor)) => {
                        // A formatter that failed says so above the editor (#120).
                        let error = ted_format::error_strip(&self.formatter, editor, cx);
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .children(error)
                            .children(self.render_jsp_offer(cx))
                            .child(self.render_editor_document(editor, cx))
                    }
                    Some(DocumentView::Preview(preview)) => {
                        div().flex_1().min_h_0().child(preview.clone())
                    }
                    Some(DocumentView::WhatsNew(notes)) => {
                        div().flex_1().min_h_0().child(notes.clone())
                    }
                    Some(DocumentView::Loading) => div().flex_1(),
                    Some(DocumentView::Diff(diff)) => div().flex_1().min_h_0().child(diff.clone()),
                    Some(DocumentView::History(history)) => {
                        div().flex_1().min_h_0().child(history.clone())
                    }
                    Some(DocumentView::FindResults(results)) => {
                        div().flex_1().min_h_0().child(results.clone())
                    }
                    Some(DocumentView::Usages(usages)) => {
                        div().flex_1().min_h_0().child(usages.clone())
                    }
                    Some(DocumentView::Message(title, detail)) => {
                        self.render_message(title, detail.as_ref(), cx)
                    }
                    None => div().flex_1().child(
                        EmptyState::new(t!("open.folder_placeholder"))
                            .icon(Icon::new(IconName::FolderOpen))
                            .map(|empty| match crate::state::keymap::hint("open_file") {
                                keys if keys.is_empty() => empty,
                                keys => empty.hint(keys),
                            }),
                    ),
                };
                // Under every document, once: the documents are clear in a translucent window.
                let document =
                    document.when(palette.is_translucent(), |view| view.bg(palette.ground));
                match self.shows_tabs() {
                    true => v_flex()
                        .flex_1()
                        .min_h_0()
                        .child(self.render_tabs(cx))
                        .child(document),
                    false => document,
                }
            }
        };
        let explorer = self.explorer.as_ref().map(|(explorer, _)| explorer.clone());
        let content = match explorer {
            Some(explorer) => h_flex()
                .flex_1()
                .min_h_0()
                .when(self.explorer_visible, |row| {
                    let panel = match self.side_panel {
                        SidePanel::Files => explorer.into_any_element(),
                        SidePanel::Git => self.git_panel.clone().into_any_element(),
                        SidePanel::Plugin(index) => match self.plugin_panel(index) {
                            Some(panel) => panel.clone().into_any_element(),
                            None => div().into_any_element(),
                        },
                    };
                    row.child(
                        div()
                            .flex_none()
                            .h_full()
                            .w(px(self.explorer_width))
                            .border_r_1()
                            .border_color(palette.border)
                            .child(panel),
                    )
                })
                .child(self.render_with_console(content, cx))
                // Last, so the handle is above both sides of the line it straddles.
                .when(self.explorer_visible, |row| {
                    row.relative().child(self.render_resize_handle(cx))
                }),
            None => content,
        };
        v_flex()
            .id("app")
            .key_context("App")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &NewFile, window, cx| this.new_document(window, cx)))
            .on_action(|_: &NewWindow, _, _| spawn_window(None))
            .on_action(
                cx.listener(|this, _: &OpenFile, window, cx| this.prompt_open(false, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &OpenFolder, window, cx| this.prompt_open(true, window, cx)),
            )
            .on_action(cx.listener(|this, _: &Save, window, cx| {
                this.save(window, cx).detach();
            }))
            .on_action(
                cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ShowWhatsNew, window, cx| this.open_whats_new(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &crate::actions::CheckForUpdates, window, cx| {
                    this.check_for_updates_manually(window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &OpenShortcuts, window, cx| this.open_shortcuts(window, cx)),
            )
            .on_action(cx.listener(|this, _: &OpenSearch, window, cx| this.open_search(window, cx)))
            .on_action(cx.listener(|this, _: &GoToFileSymbol, window, cx| {
                this.open_search_with("@", window, cx)
            }))
            .on_action(cx.listener(|this, _: &GoToFolderSymbol, window, cx| {
                this.open_search_with("#", window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenSwitcher, window, cx| {
                this.switcher
                    .update(cx, |switcher, cx| switcher.open(window, cx))
            }))
            .on_action(cx.listener(|this, _: &ChangeLanguage, window, cx| {
                this.open_language_menu(window, cx)
            }))
            .on_action(cx.listener(|this, _: &CycleMarkdownView, window, cx| {
                this.cycle_markdown_view(window, cx)
            }))
            // The branch menu's actions (#159), with no effect outside a repository.
            .on_action(cx.listener(|this, _: &GitPull, window, cx| {
                this.git.update(cx, |git, cx| git.pull(false, window, cx))
            }))
            .on_action(cx.listener(|this, _: &GitPush, window, cx| {
                this.git.update(cx, |git, cx| {
                    let confirm = git.config().confirm_push;
                    git.start_push(confirm, window, cx)
                })
            }))
            // The other Git actions of the global search (#211).
            .on_action(cx.listener(|this, _: &GitFetch, window, cx| {
                this.git.update(cx, |git, cx| git.fetch(false, window, cx))
            }))
            .on_action(cx.listener(|this, _: &GitCommit, window, cx| this.show_commit(window, cx)))
            .on_action(cx.listener(|this, _: &GitSwitchBranch, window, cx| {
                this.open_branch_menu(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &GitHistory, window, cx| this.open_git_history(window, cx)),
            )
            .on_action(cx.listener(|this, _: &NewBranch, window, cx| {
                this.git.update(cx, |git, cx| {
                    if git.state.repo().is_some() {
                        git.new_branch_dialog(None, String::new(), window, cx);
                    }
                });
            }))
            .on_action(cx.listener(|this, _: &OpenMarkdownPreview, window, cx| {
                this.open_markdown_preview_tab(window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenFindInFiles, window, cx| {
                this.open_find_in_files(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenReplaceInFiles, window, cx| {
                this.open_find_in_files(true, window, cx)
            }))
            // Also without the tab bar: closing the last file of file mode goes back to the
            // welcome screen.
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| {
                if let Some(document) = this.documents.active() {
                    this.close_document(document.id, window, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &ZoomIn, window, cx| this.zoom_editor(Some(1.0), window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ZoomOut, window, cx| {
                    this.zoom_editor(Some(-1.0), window, cx)
                }),
            )
            .on_action(
                cx.listener(|this, _: &ZoomReset, window, cx| this.zoom_editor(None, window, cx)),
            )
            // Ctrl (Cmd on macOS) and the wheel over the editor, which lets it through (#111).
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                if !event.modifiers.secondary(cx) {
                    return;
                }
                let steps = match event.delta {
                    ScrollDelta::Lines(lines) => lines.y.signum(),
                    // A touchpad: one step every few lines of travel.
                    ScrollDelta::Pixels(pixels) => {
                        this.zoom_scroll += f32::from(pixels.y);
                        let steps = (this.zoom_scroll / ZOOM_SCROLL_STEP).trunc();
                        this.zoom_scroll -= steps * ZOOM_SCROLL_STEP;
                        steps
                    }
                };
                if steps != 0.0 {
                    this.zoom_editor(Some(steps), window, cx);
                }
                cx.stop_propagation();
            }))
            // Files and folders dropped from the file manager open, as `ted a b` would (#98).
            .on_drag_move::<ExternalPaths>(cx.listener(
                |this, event: &DragMoveEvent<ExternalPaths>, _, cx| {
                    let paths = event.drag(cx).paths();
                    let folder = paths.iter().any(|path| path.is_dir());
                    let files = paths.iter().filter(|path| !path.is_dir()).count();
                    if this.external_drag != Some((files, folder)) {
                        this.external_drag = Some((files, folder));
                        cx.notify();
                    }
                },
            ))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.external_drag = None;
                let paths = paths.paths().to_vec();
                this.open_paths(&paths, window, cx);
            }))
            .on_action(cx.listener(Self::on_open_context_menu))
            .on_action(cx.listener(Self::copy_current_path))
            .on_action(cx.listener(Self::reveal_current))
            .on_action(cx.listener(Self::reveal_in_explorer))
            .on_action(cx.listener(Self::on_go_to_definition))
            .on_action(cx.listener(Self::on_go_to_implementations))
            .on_action(cx.listener(Self::on_find_usages))
            .on_action(cx.listener(Self::on_format_file))
            .on_action(cx.listener(Self::on_navigate_back))
            .on_action(cx.listener(Self::on_navigate_forward))
            .on_action(cx.listener(|this, _: &NextTab, window, cx| {
                if this.documents.cycle(true) {
                    this.document_shown(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &PreviousTab, window, cx| {
                if this.documents.cycle(false) {
                    this.document_shown(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleExplorer, _, cx| {
                this.toggle_side_panel(SidePanel::Files, cx)
            }))
            .on_action(
                cx.listener(|this, _: &ToggleGit, _, cx| {
                    this.toggle_side_panel(SidePanel::Git, cx)
                }),
            )
            .on_action(cx.listener(|this, action: &ShowPluginPanel, _, cx| {
                this.toggle_plugin_panel(&action.panel, cx)
            }))
            .on_action(cx.listener(|this, action: &RunPluginCommand, _, cx| {
                this.run_plugin_command(action, cx)
            }))
            .size_full()
            .relative()
            // Translucent, each panel paints its own part and nothing goes under them all.
            .bg(palette.sheet)
            .window_corners(window, cx)
            .text_color(palette.fg)
            .child(self.render_title_bar(window, cx))
            .child(content)
            .child(self.render_status_bar(window, cx))
            .children(self.render_keyboard_menu())
            .children(self.definitions.read(cx).render_usages_popup())
            .children(self.render_drop_overlay(cx))
            .when_some(
                self.find_files
                    .as_ref()
                    .filter(|_| self.find_files_open)
                    .map(|(view, _)| view.clone()),
                |root, view| root.child(view),
            )
    }
}

/// An editor for `state`, with ted's right-click menu: the standard entries, then Duplicate line
/// and Delete line.
/// A new `.editorconfig` for every file, with this file's indentation and line separator.
fn editorconfig_template(
    indent: Option<Indent>,
    ending: LineEnding,
    settings: &Settings,
) -> String {
    let (style, size) = match indent {
        Some(Indent::Tabs) => ("tab", settings.tab_size),
        Some(Indent::Spaces(count)) => ("space", usize::from(count)),
        None if settings.insert_spaces => ("space", settings.tab_size),
        None => ("tab", settings.tab_size),
    };
    let ending = match ending {
        LineEnding::Lf => "lf",
        LineEnding::CrLf => "crlf",
    };
    format!(
        "root = true\n\n[*]\nindent_style = {style}\nindent_size = {size}\nend_of_line = {ending}\ncharset = utf-8\ntrim_trailing_whitespace = {}\ninsert_final_newline = {}\n",
        settings.trim_trailing_whitespace, settings.insert_final_newline
    )
}

pub(crate) fn new_editor(mut state: EditorState, cx: &mut Context<EditorView>) -> EditorView {
    super::languages::apply_language_defaults(&mut state, cx);
    let mut editor = EditorView::new(state, cx);
    editor.set_context_menu(|entries, edit, _, cx| {
        // Go to definition and Find usages first, while go to definition is on (#175), then
        // Format the file while it is on (#120).
        let (code, format) = cx
            .try_global::<CodeMenu>()
            .map_or((false, false), |menu| (menu.definitions, menu.format));
        let mut top = telaio_ui::components::MenuEntries::new();
        if code {
            let [definition, implementations, usages] = ted_definition::action_names();
            top = top
                .action(definition, Box::new(crate::actions::GoToDefinition))
                .action(
                    implementations,
                    Box::new(crate::actions::GoToImplementations),
                )
                .action(usages, Box::new(crate::actions::FindUsages));
        }
        if format {
            top = top.action(
                ted_format::action_name(),
                Box::new(crate::actions::FormatFile),
            );
        }
        let mut plugins = telaio_ui::components::MenuEntries::new();
        for entry in cx
            .try_global::<super::plugins::PluginMenu>()
            .iter()
            .flat_map(|menu| &menu.0)
        {
            let action = Box::new(RunPluginCommand::new(entry.command.clone()));
            let item = MenuItem::action(entry.title.clone(), action);
            plugins = plugins.item(match &entry.icon {
                Some(icon) => item.icon(*icon),
                None => item,
            });
        }
        top.section(entries)
            .section(telaio_editor::line_entries(edit))
            .section(telaio_editor::fold_entries())
            .section(plugins)
    });
    editor
}

/// Whether the editor's menu has Go to definition and Find usages: go to definition is on. Set
/// with the editor settings.
pub(crate) struct CodeMenu {
    pub(crate) definitions: bool,
    /// Format the file is on (#120).
    pub(crate) format: bool,
}

impl Global for CodeMenu {}
