//! The folder explorer of folder mode: the opened folder's tree, listed one folder at a time in the
//! background, rendered as a virtualized list (only the visible rows are built), and kept live by a
//! watcher on the expanded folders. The tree logic is `state::explorer`; this view lists, watches,
//! renders and takes the keyboard. Opening a file is an [`ExplorerEvent`] for the root view. A
//! right click on a row, or below the rows for the root, creates, renames or deletes entries
//! (#153), copies its path or shows it in the file manager. A new or renamed entry gets its name
//! in a field on its own row.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollbarAxis;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_workspace::{
    EntryError, ExplorerFilter, FolderWatcher, create_entry, list_dir, pointless_move, rename_entry,
};
use telaio_ui::components::{menu_shortcut_item, no_input_menu};
use telaio_ui::metrics::{
    TREE_ROW_COMPACT_HEIGHT, TREE_ROW_COMPACT_INDENT, TREE_ROW_ICON_WIDTH, TREE_ROW_LEADING_GAP,
    TREE_ROW_PADDING_LEFT,
};

use super::folder_icon::folder_icon;
use telaio_ui::components::{IconButton, TreeRow};

use crate::state::explorer::{ExplorerTree, Listing};
use crate::state::file_icon::{FileKind, file_kind};
use crate::state::launch::display_name;
use crate::theme::Palette;
use crate::theme::PaletteExt;
use crate::theme::metrics::{EXPLORER_HEADER_HEIGHT, EXPLORER_LIST_PADDING};
use crate::views::git::letter_color;
use crate::views::location;
use crate::views::scrollbars::{SCROLLBAR_GUTTER, scrollbar_overlay};

actions!(
    explorer,
    [
        /// Selects the row above.
        SelectPrevious,
        /// Selects the row below.
        SelectNext,
        /// Collapses the selected folder, or selects its parent.
        CollapseOrParent,
        /// Expands the selected folder, or selects its first child.
        ExpandOrChild,
        /// Opens the selected file, or toggles the selected folder.
        OpenSelected,
        /// Creates a file next to the selected file, or inside the selected folder (#153).
        NewEntry,
        /// Renames the selected entry in place.
        RenameSelected,
        /// Moves the selected entry to the trash, after a confirmation.
        DeleteSelected,
    ]
);

/// The shortcut labels of the explorer's menu.
mod hints {
    pub const NEW_FILE: &str = "Alt+Insert";
    pub const RENAME: &str = "F2";
    #[cfg(target_os = "macos")]
    pub const DELETE: &str = "\u{2318}\u{232b}";
    #[cfg(not(target_os = "macos"))]
    pub const DELETE: &str = "Delete";
}

/// The key context of the explorer, for its bindings.
const KEY_CONTEXT: &str = "Explorer";

/// Registers the explorer's key bindings.
pub fn bind_keys(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("up", SelectPrevious, context),
        KeyBinding::new("down", SelectNext, context),
        KeyBinding::new("left", CollapseOrParent, context),
        KeyBinding::new("right", ExpandOrChild, context),
        KeyBinding::new("enter", OpenSelected, context),
        KeyBinding::new("alt-insert", NewEntry, context),
        KeyBinding::new("f2", RenameSelected, context),
        KeyBinding::new("delete", DeleteSelected, context),
        KeyBinding::new("cmd-backspace", DeleteSelected, context),
    ]);
}

/// What the explorer tells the root view.
pub enum ExplorerEvent {
    /// A file was picked.
    Open(PathBuf),
    /// A file or a folder was dragged onto a folder: move `from` into `to_dir` (#98).
    Move { from: PathBuf, to_dir: PathBuf },
    /// The Follow the opened file toggle was pressed (#181).
    ToggleFollow,
    /// An entry was renamed on disk: the tabs inside it follow (#153).
    Renamed { from: PathBuf, to: PathBuf },
    /// Delete on an entry: confirm, then move it to the trash (#153).
    Delete { path: PathBuf, folder: bool },
}

/// What the name field of the explorer is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
    NewFile,
    NewFolder,
    Rename,
}

/// The name being typed on a row of its own (#153).
struct EntryEdit {
    kind: EditKind,
    /// The folder the new entry goes in, or the entry renamed.
    path: PathBuf,
    input: Entity<InputState>,
    _subscription: Subscription,
}

/// A file or a folder of the explorer while it is dragged, drawn as a chip under the pointer.
#[derive(Clone)]
pub struct DraggedPath {
    pub path: PathBuf,
    folder: bool,
    name: SharedString,
}

impl Render for DraggedPath {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let icon = if self.folder {
            IconName::Folder
        } else {
            IconName::File
        };
        h_flex()
            .h(px(26.0))
            .px(px(10.0))
            .gap(px(6.0))
            .items_center()
            .rounded(px(6.0))
            .bg(palette.overlay)
            .border_1()
            .border_color(palette.border_strong)
            .shadow_md()
            .text_size(px(12.5))
            .text_color(palette.fg)
            .child(Icon::new(icon).small().text_color(palette.fg_subtle))
            .child(self.name.clone())
    }
}

/// The explorer of one opened folder.
pub struct ExplorerView {
    tree: ExplorerTree,
    filter: Arc<ExplorerFilter>,
    /// `None` when the OS refused a watcher: the tree still works, without live updates.
    watcher: Option<FolderWatcher>,
    watched: HashSet<PathBuf>,
    /// The file to show selected once its folders are listed.
    pending_reveal: Option<PathBuf>,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    /// The git status letters, by path relative to the root (`telaio_git_ui::state::explorer_marks`).
    git_marks: Arc<HashMap<String, char>>,
    /// The folders git ignores whole (#148), absolute.
    ignored_dirs: Arc<HashSet<PathBuf>>,
    /// The name field of a new or renamed entry, while it is open.
    edit: Option<EntryEdit>,
    /// Whether the header's crosshair is on: the explorer follows the active tab (#181).
    follow_active: bool,
}

impl EventEmitter<ExplorerEvent> for ExplorerView {}

impl ExplorerView {
    /// The explorer of `root`, hiding `excludes` (the `explorer_exclude` setting).
    pub fn new(root: PathBuf, excludes: &[String], cx: &mut Context<Self>) -> Self {
        let filter = Arc::new(ExplorerFilter::new(&root, excludes));
        let watcher = match FolderWatcher::new() {
            Ok((watcher, changes)) => {
                // Sleeps on the channel: an idle explorer does no work.
                cx.spawn(async move |this, cx| {
                    while let Ok(dirs) = changes.recv().await {
                        let result = this.update(cx, |view, cx| {
                            for dir in dirs {
                                if view.tree.is_expanded(&dir) {
                                    view.list(dir, cx);
                                }
                            }
                        });
                        if result.is_err() {
                            break;
                        }
                    }
                })
                .detach();
                Some(watcher)
            }
            Err(error) => {
                log::warn!("the explorer will not follow changes on disk: {error}");
                None
            }
        };
        let mut view = Self {
            tree: ExplorerTree::new(root.clone()),
            filter,
            watcher,
            watched: HashSet::new(),
            pending_reveal: None,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            git_marks: Arc::default(),
            ignored_dirs: Arc::default(),
            edit: None,
            follow_active: false,
        };
        view.list(root, cx);
        view
    }

    /// Shows the Follow the opened file toggle on or off (#181).
    pub fn set_follow_active(&mut self, follow: bool, cx: &mut Context<Self>) {
        self.follow_active = follow;
        cx.notify();
    }

    /// Shows the git status letters `marks` from now on.
    pub fn set_git_marks(&mut self, marks: Arc<HashMap<String, char>>, cx: &mut Context<Self>) {
        self.git_marks = marks;
        cx.notify();
    }

    /// Shows the folders git ignores whole, `dirs`, in orange from now on.
    pub fn set_ignored_dirs(&mut self, dirs: Arc<HashSet<PathBuf>>, cx: &mut Context<Self>) {
        self.ignored_dirs = dirs;
        cx.notify();
    }

    /// Hides `excludes` from now on: lists the root and the expanded folders again.
    pub fn set_excludes(&mut self, excludes: &[String], cx: &mut Context<Self>) {
        let root = self.tree.root().to_path_buf();
        self.filter = Arc::new(ExplorerFilter::new(&root, excludes));
        self.reload(cx);
    }

    /// Lists the root and the expanded folders again, keeping what is expanded and selected
    /// (#123). The `.gitignore` files are read again too.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let root = self.tree.root().to_path_buf();
        let dirs: Vec<PathBuf> = std::iter::once(root)
            .chain(self.tree.expanded().cloned())
            .collect();
        for dir in dirs {
            self.list(dir, cx);
        }
    }

    /// Shows `path` (the file in the editor) selected, expanding its folders.
    pub fn reveal(&mut self, path: &Path, cx: &mut Context<Self>) {
        self.pending_reveal = Some(path.to_path_buf());
        for dir in self.tree.reveal(path) {
            self.list(dir, cx);
        }
        self.scroll_to_selected();
        self.sync_watcher();
        cx.notify();
    }

    /// Lists `dir` in the background and stores the result.
    fn list(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let filter = self.filter.clone();
        cx.spawn(async move |this, cx| {
            let started = std::time::Instant::now();
            let listed_dir = dir.clone();
            let result = cx
                .background_spawn(async move { list_dir(&filter, &listed_dir) })
                .await;
            let _ = this.update(cx, |view, cx| {
                let listing = match result {
                    Ok(entries) => {
                        log::debug!(
                            "listed {} entries in {:?}",
                            entries.len(),
                            started.elapsed()
                        );
                        Listing::Loaded(Arc::new(entries))
                    }
                    Err(error) => {
                        log::warn!("cannot list a folder: {error}");
                        Listing::Failed
                    }
                };
                view.tree.set_children(&dir, listing);
                if let Some(path) = view.pending_reveal.clone()
                    && path.starts_with(&dir)
                {
                    for dir in view.tree.reveal(&path) {
                        view.list(dir, cx);
                    }
                    view.scroll_to_selected();
                }
                view.sync_watcher();
                cx.notify();
            });
        })
        .detach();
    }

    /// Watches exactly the expanded folders.
    fn sync_watcher(&mut self) {
        let Some(watcher) = self.watcher.as_mut() else {
            return;
        };
        let expanded: HashSet<PathBuf> = self.tree.expanded().cloned().collect();
        for dir in self.watched.difference(&expanded) {
            watcher.unwatch(dir);
        }
        // Every expanded folder, not only the new ones: `watch` skips the folders already watched
        // and adds again those deleted and created anew since (#124).
        for dir in &expanded {
            watcher.watch(dir);
        }
        self.watched = expanded;
    }

    fn scroll_to_selected(&self) {
        if let Some(index) = self.tree.selected_index() {
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
        }
    }

    /// A click or Enter on a row: a folder toggles, a file opens.
    fn activate(&mut self, path: PathBuf, folder: bool, cx: &mut Context<Self>) {
        self.tree.select(Some(path.clone()));
        if folder {
            if let Some(dir) = self.tree.toggle(&path) {
                self.list(dir, cx);
            }
            self.sync_watcher();
        } else {
            cx.emit(ExplorerEvent::Open(path));
        }
        cx.notify();
    }

    pub fn collapse_all(&mut self, cx: &mut Context<Self>) {
        self.tree.collapse_all();
        self.sync_watcher();
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.tree.move_selection(delta);
        self.scroll_to_selected();
        cx.notify();
    }

    fn open_selected(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.tree.selected_index() else {
            return;
        };
        let row = &self.tree.rows()[index];
        let (path, folder) = (row.path.clone(), row.folder.is_some());
        self.activate(path, folder, cx);
    }

    /// Where a new entry for `target` goes: inside it when it is a folder, next to it otherwise.
    fn folder_of(&self, target: &Path, folder: bool) -> PathBuf {
        match (folder, target.parent()) {
            (false, Some(parent)) => parent.to_path_buf(),
            _ => target.to_path_buf(),
        }
    }

    /// The selected entry and whether it is a folder, or the root when nothing is selected.
    fn selected_entry(&self) -> (PathBuf, bool) {
        self.tree
            .selected_index()
            .and_then(|index| self.tree.rows().get(index))
            .map(|row| (row.path.clone(), row.folder.is_some()))
            .unwrap_or_else(|| (self.tree.root().to_path_buf(), true))
    }

    /// Opens the name field: for a new file or folder in `target` (or next to it, for a file), or
    /// to rename `target`.
    fn start_edit(
        &mut self,
        kind: EditKind,
        target: PathBuf,
        folder: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let path = match kind {
            EditKind::Rename => {
                if target == self.tree.root() {
                    return;
                }
                target
            }
            EditKind::NewFile | EditKind::NewFolder => {
                let dir = self.folder_of(&target, folder);
                if dir != self.tree.root() && !self.tree.is_expanded(&dir) {
                    if let Some(listed) = self.tree.expand(&dir) {
                        self.list(listed, cx);
                    }
                    self.sync_watcher();
                }
                dir
            }
        };
        let name = match kind {
            EditKind::Rename => display_name(&path),
            _ => String::new(),
        };
        // The name without its extension is selected, as the file manager does.
        let stem = match (kind, folder) {
            (EditKind::Rename, false) => name.rfind('.').filter(|dot| *dot > 0),
            _ => None,
        }
        .unwrap_or(name.len());
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(name, window, cx);
            input.set_selected_range(0..stem, cx);
            input
        });
        let subscription =
            cx.subscribe_in(&input, window, |view, _, event, window, cx| match event {
                InputEvent::PressEnter { .. } => view.commit_edit(window, cx),
                InputEvent::Blur => view.cancel_edit(window, cx),
                _ => {}
            });
        // After the menu that started it has closed and given the focus back.
        let focus = input.clone();
        window.defer(cx, move |window, cx| {
            focus.update(cx, |input, cx| input.focus(window, cx));
        });
        self.edit = Some(EntryEdit {
            kind,
            path,
            input,
            _subscription: subscription,
        });
        cx.notify();
    }

    /// Closes the name field without doing anything and gives the focus back to the tree.
    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.take().is_some() {
            window.focus(&self.focus_handle, cx);
            cx.notify();
        }
    }

    /// Enter in the name field: creates or renames on the background executor. A clash or a bad
    /// name keeps the field open and says why.
    fn commit_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.as_ref() else {
            return;
        };
        let name = edit.input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.cancel_edit(window, cx);
            return;
        }
        let (kind, path) = (edit.kind, edit.path.clone());
        if kind == EditKind::Rename && name == display_name(&path) {
            self.cancel_edit(window, cx);
            return;
        }
        let task = cx.background_spawn({
            let (path, name) = (path.clone(), name.clone());
            async move {
                match kind {
                    EditKind::NewFile => create_entry(&path, &name, false),
                    EditKind::NewFolder => create_entry(&path, &name, true),
                    EditKind::Rename => rename_entry(&path, &name),
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            let _ = this.update_in(cx, |view, window, cx| match result {
                Ok(created) => {
                    log::debug!("{kind:?} {}", created.display());
                    view.edit = None;
                    window.focus(&view.focus_handle, cx);
                    if let Some(parent) = created.parent() {
                        view.list(parent.to_path_buf(), cx);
                    }
                    view.reveal(&created, cx);
                    match kind {
                        EditKind::NewFile => cx.emit(ExplorerEvent::Open(created)),
                        EditKind::Rename => cx.emit(ExplorerEvent::Renamed {
                            from: path,
                            to: created,
                        }),
                        EditKind::NewFolder => {}
                    }
                }
                Err(error) => {
                    let message = match &error {
                        EntryError::Exists(path) => {
                            t!("explorer.entry.exists", name = display_name(path))
                        }
                        EntryError::InvalidName => t!("explorer.entry.invalid"),
                        other => t!("explorer.entry.failed", error = other.to_string()),
                    };
                    log::warn!("{kind:?} failed: {error}");
                    window.push_notification(Notification::error(message.into_owned()), cx);
                    if let Some(edit) = view.edit.as_ref() {
                        edit.input.update(cx, |input, cx| input.focus(window, cx));
                    }
                }
            });
        })
        .detach();
    }

    /// Where the name field of a new entry goes among the rows, and its depth.
    fn new_row_slot(&self) -> Option<(usize, usize)> {
        let edit = self
            .edit
            .as_ref()
            .filter(|edit| edit.kind != EditKind::Rename)?;
        if edit.path == self.tree.root() {
            return Some((0, 0));
        }
        let index = self
            .tree
            .rows()
            .iter()
            .position(|row| row.path == edit.path)?;
        Some((index + 1, self.tree.rows()[index].depth + 1))
    }

    /// The row with the name field: the chevron slot, `icon` and the field, at `depth`.
    fn render_edit_row(
        &self,
        depth: usize,
        icon: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(edit) = self.edit.as_ref() else {
            return div().into_any_element();
        };
        h_flex()
            .id("explorer-edit-row")
            .w_full()
            .h(px(TREE_ROW_COMPACT_HEIGHT))
            .items_center()
            .gap_1()
            .pl(px(
                TREE_ROW_PADDING_LEFT + depth as f32 * TREE_ROW_COMPACT_INDENT
            ))
            .pr(px(4.0))
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    cx.stop_propagation();
                    view.cancel_edit(window, cx);
                }
            }))
            .child(div().flex_none().w(px(TREE_ROW_ICON_WIDTH)))
            .child(div().flex_none().mr(px(TREE_ROW_LEADING_GAP)).child(icon))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&edit.input)
                        .xsmall()
                        .w_full()
                        .context_menu(no_input_menu()),
                ),
            )
            .into_any_element()
    }
}

impl Focusable for ExplorerView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ExplorerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let root_name = display_name(self.tree.root());
        let root_path = self.tree.root().to_path_buf();
        // A new entry's name field is one more row.
        let new_slot = self.new_row_slot();
        let row_count = self.tree.rows().len() + usize::from(new_slot.is_some());
        let this = cx.entity().downgrade();
        let list = uniform_list(
            "explorer-rows",
            row_count,
            cx.processor(|view, range: std::ops::Range<usize>, window, cx| {
                let palette = cx.palette();
                let focused = view.focus_handle.is_focused(window);
                let selected = view.tree.selected().map(Path::to_path_buf);
                let root = view.tree.root().to_path_buf();
                let marks = view.git_marks.clone();
                let ignored_dirs = view.ignored_dirs.clone();
                let ignored_color = crate::theme::ignored_color(cx);
                // The folder that holds the selection, and its level: its guide stands out.
                let holder = view.tree.selected().and_then(|selected| {
                    let depth = view
                        .tree
                        .rows()
                        .iter()
                        .find(|row| row.path == selected)?
                        .depth
                        .checked_sub(1)?;
                    Some((selected.parent()?.to_path_buf(), depth))
                });
                let this = cx.entity().downgrade();
                let new_slot = view.new_row_slot();
                let renaming = view
                    .edit
                    .as_ref()
                    .filter(|edit| edit.kind == EditKind::Rename)
                    .map(|edit| edit.path.clone());
                let mut rows: Vec<AnyElement> = Vec::new();
                for index in range {
                    if let Some((slot, depth)) = new_slot
                        && index == slot
                    {
                        let folder =
                            view.edit.as_ref().map(|edit| edit.kind) == Some(EditKind::NewFolder);
                        let icon = if folder {
                            folder_icon(false, palette.accent_text, ICON_SIZE).into_any_element()
                        } else {
                            Icon::new(IconName::File)
                                .size(px(ICON_SIZE))
                                .text_color(palette.fg_subtle)
                                .into_any_element()
                        };
                        rows.push(view.render_edit_row(depth, icon, cx));
                        continue;
                    }
                    let at = match new_slot {
                        Some((slot, _)) if index > slot => index - 1,
                        _ => index,
                    };
                    let Some(row) = view.tree.rows().get(at) else {
                        continue;
                    };
                    let index = at;
                    let this = this.clone();
                    let element = {
                        // An entry Git ignores: its name and icon in orange (#135, #148).
                        // A folder git ignores whole (`.cargo/` with only an ignored file in it)
                        // matches no pattern itself, so git's list completes the patterns.
                        let ignored =
                            row.ignored || under_ignored_dir(&ignored_dirs, &root, &row.path);
                        let tint = ignored.then_some(ignored_color);
                        let icon = match row.folder {
                            Some(open) => {
                                folder_icon(open, tint.unwrap_or(palette.accent_text), ICON_SIZE)
                                    .into_any_element()
                            }
                            None => {
                                let (icon, color) = file_icon(file_kind(&row.name), &palette);
                                let color = tint.unwrap_or(color);
                                Icon::new(icon)
                                    .size(px(ICON_SIZE))
                                    .text_color(color)
                                    .into_any_element()
                            }
                        };
                        if renaming.as_deref() == Some(row.path.as_path()) {
                            rows.push(view.render_edit_row(row.depth, icon, cx));
                            continue;
                        }
                        let active = holder
                            .as_ref()
                            .filter(|(folder, _)| {
                                row.path != *folder && row.path.starts_with(folder)
                            })
                            .map(|(_, depth)| *depth);
                        let path = row.path.clone();
                        let folder = row.folder.is_some();
                        let mut item = TreeRow::new(("row", index), row.name.clone())
                            .compact()
                            .depth(row.depth)
                            .selected(selected.as_deref() == Some(row.path.as_path()))
                            .neutral_selection(focused)
                            .indent_guides(active)
                            .leading(icon)
                            .when_some(tint, |item, color| item.label_color(color))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                window.focus(&view.focus_handle, cx);
                                view.activate(path.clone(), folder, cx);
                            }));
                        if let Some(expanded) = row.folder {
                            item = item.folder(expanded);
                        }
                        if row.loading {
                            item = item.detail("…");
                        }
                        let menu_path = row.path.clone();
                        let menu_root = root.clone();
                        if let Some(letter) =
                            git_mark(&marks, &root, &row.path).filter(|_| !ignored)
                        {
                            // A folder shows a dot in the color of the change under it.
                            let text = if folder { '\u{25cf}' } else { letter };
                            item = item.suffix(
                                div()
                                    .w(px(12.0))
                                    .font_family(cx.theme().mono_font_family.clone())
                                    .text_size(px(if folder { 8.0 } else { 11.5 }))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(letter_color(letter, &palette))
                                    .child(text.to_string()),
                            );
                        }
                        // Dropped on a folder, into it; on a file, into the file's folder.
                        let drop_dir = if folder {
                            Some(row.path.clone())
                        } else {
                            row.path.parent().map(Path::to_path_buf)
                        };
                        let dragged = DraggedPath {
                            path: row.path.clone(),
                            folder,
                            name: row.name.clone().into(),
                        };
                        let target_dir = drop_dir.clone();
                        let (accent, accent_subtle) = (palette.accent, palette.accent_subtle);
                        // Its own right-click menu, which wins over the list's.
                        div()
                            .id(("row-menu", index))
                            .rounded(px(5.0))
                            .on_drag(dragged, |dragged, _, _, cx| cx.new(|_| dragged.clone()))
                            .when_some(drop_dir, |row, dir| {
                                row.drag_over::<DraggedPath>(move |style, dragged, _, _| {
                                    if folder && !pointless_move(&dragged.path, &dir) {
                                        style.bg(accent_subtle).border_1().border_color(accent)
                                    } else {
                                        style
                                    }
                                })
                            })
                            .on_drop(cx.listener(move |_, dragged: &DraggedPath, _, cx| {
                                if let Some(dir) = target_dir.clone() {
                                    cx.emit(ExplorerEvent::Move {
                                        from: dragged.path.clone(),
                                        to_dir: dir,
                                    });
                                }
                                cx.stop_propagation();
                            }))
                            .child(item)
                            .context_menu(move |menu, _, _| {
                                let menu = entry_items(menu, &this, &menu_path, folder, false);
                                location::path_items(menu, &menu_path, folder, Some(&menu_root))
                            })
                            .into_any_element()
                    };
                    rows.push(element);
                }
                rows
            }),
        )
        .track_scroll(&self.scroll)
        .size_full()
        .pl(px(EXPLORER_LIST_PADDING))
        .pr(px(SCROLLBAR_GUTTER))
        .pb_2();

        v_flex()
            .id("explorer")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(palette.surface)
            .on_action(cx.listener(|view, _: &SelectPrevious, _, cx| view.move_selection(-1, cx)))
            .on_action(cx.listener(|view, _: &SelectNext, _, cx| view.move_selection(1, cx)))
            .on_action(cx.listener(|view, _: &CollapseOrParent, _, cx| {
                view.tree.left();
                view.sync_watcher();
                view.scroll_to_selected();
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &ExpandOrChild, _, cx| {
                if let Some(dir) = view.tree.right() {
                    view.list(dir, cx);
                }
                view.sync_watcher();
                view.scroll_to_selected();
                cx.notify();
            }))
            .on_action(cx.listener(|view, _: &OpenSelected, _, cx| view.open_selected(cx)))
            .on_action(cx.listener(|view, _: &NewEntry, window, cx| {
                let (path, folder) = view.selected_entry();
                view.start_edit(EditKind::NewFile, path, folder, window, cx);
            }))
            .on_action(cx.listener(|view, _: &RenameSelected, window, cx| {
                let (path, folder) = view.selected_entry();
                view.start_edit(EditKind::Rename, path, folder, window, cx);
            }))
            .on_action(cx.listener(|view, _: &DeleteSelected, _, cx| {
                let (path, folder) = view.selected_entry();
                if path != view.tree.root() {
                    cx.emit(ExplorerEvent::Delete { path, folder });
                }
            }))
            .child(
                h_flex()
                    .h(px(EXPLORER_HEADER_HEIGHT))
                    .flex_none()
                    .px_3()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(HEADER_NAME_SIZE))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.fg_muted)
                            .child(root_name),
                    )
                    .child(
                        h_flex()
                            .gap(px(2.0))
                            .child(
                                // A toggle since 1.6.0 (#181): on, the explorer follows the
                                // active tab, and turning it on selects the file at once.
                                IconButton::new("follow-active", IconName::LocateFixed)
                                    .icon_size(HEADER_ICON_SIZE)
                                    .box_size(HEADER_BUTTON_SIZE)
                                    .selected(self.follow_active)
                                    .tooltip(t!("explorer.follow_active"))
                                    .on_click(cx.listener(|_, _, _, cx| {
                                        cx.emit(ExplorerEvent::ToggleFollow)
                                    })),
                            )
                            .child(
                                IconButton::new("reload", IconName::RefreshCw)
                                    .icon_size(HEADER_ICON_SIZE)
                                    .box_size(HEADER_BUTTON_SIZE)
                                    .tooltip(t!("explorer.reload"))
                                    .on_click(cx.listener(|view, _, _, cx| view.reload(cx))),
                            )
                            .child(
                                IconButton::new("collapse-all", IconName::ListChevronsDownUp)
                                    .icon_size(HEADER_ICON_SIZE)
                                    .box_size(HEADER_BUTTON_SIZE)
                                    .tooltip(t!("explorer.collapse_all"))
                                    .on_click(cx.listener(|view, _, _, cx| view.collapse_all(cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(list)
                    .child(scrollbar_overlay(
                        &self.scroll,
                        ScrollbarAxis::Vertical,
                        "explorer-scrollbar",
                        &palette,
                    )),
            )
            // Dropped below the rows: into the root folder.
            .on_drop(cx.listener({
                let root = root_path.clone();
                move |_, dragged: &DraggedPath, _, cx| {
                    cx.emit(ExplorerEvent::Move {
                        from: dragged.path.clone(),
                        to_dir: root.clone(),
                    });
                }
            }))
            // The empty area below the rows: the root folder's menu.
            .context_menu(move |menu, _, _| {
                let menu = entry_items(menu, &this, &root_path, true, true);
                location::path_items(menu, &root_path, true, None)
            })
    }
}

/// New file, New folder and, unless `root`, Rename and Delete, for `path` (a folder when
/// `folder`), then a separator (#153).
fn entry_items(
    menu: PopupMenu,
    explorer: &WeakEntity<ExplorerView>,
    path: &Path,
    folder: bool,
    root: bool,
) -> PopupMenu {
    let item = |icon: IconName, label: SharedString, hint: &'static str, kind: EditKind| {
        let (explorer, path) = (explorer.clone(), path.to_path_buf());
        menu_shortcut_item(icon, label, hint, move |window, cx| {
            let path = path.clone();
            let _ = explorer.update(cx, |view, cx| {
                view.start_edit(kind, path, folder, window, cx)
            });
        })
    };
    let mut menu = menu
        .item(item(
            IconName::FilePlus,
            t!("explorer.new_file").into(),
            hints::NEW_FILE,
            EditKind::NewFile,
        ))
        .item(item(
            IconName::FolderPlus,
            t!("explorer.new_folder").into(),
            "",
            EditKind::NewFolder,
        ));
    if !root {
        let (explorer, delete_path) = (explorer.clone(), path.to_path_buf());
        menu = menu
            .separator()
            .item(item(
                IconName::Pencil,
                t!("explorer.rename").into(),
                hints::RENAME,
                EditKind::Rename,
            ))
            .item(menu_shortcut_item(
                IconName::Trash,
                t!("explorer.delete"),
                hints::DELETE,
                move |_, cx| {
                    let path = delete_path.clone();
                    let _ = explorer
                        .update(cx, |_, cx| cx.emit(ExplorerEvent::Delete { path, folder }));
                },
            ));
    }
    menu.separator()
}

/// The icon of a file of `kind` and its color, as in the design (#108): code in `warning`, text
/// in `info`, data and configuration in `accent_text`, scripts in `success`, images in `danger`,
/// the rest in `fg_subtle`.
pub(crate) fn file_icon(kind: FileKind, palette: &Palette) -> (IconName, Hsla) {
    match kind {
        FileKind::Code => (IconName::FileCode, palette.warning),
        FileKind::Web => (IconName::FileCode, palette.warning),
        // As the 1.6.0 design: Lucide's coffee cup for Java and braces for Avro, no brand logos.
        FileKind::Java => (IconName::Coffee, palette.warning),
        FileKind::Avro => (IconName::FileBraces, palette.accent_text),
        // As the design: Lucide's package and workflow, no brand logos.
        FileKind::Maven => (IconName::Package, palette.danger),
        FileKind::GitLabCi => (IconName::Workflow, palette.success),
        FileKind::Text => (IconName::FileText, palette.info),
        FileKind::Data => (IconName::FileCog, palette.accent_text),
        FileKind::Script => (IconName::FileTerminal, palette.success),
        FileKind::Image => (IconName::FileImage, palette.danger),
        FileKind::Archive => (IconName::FileArchive, palette.fg_muted),
        FileKind::Lock => (IconName::FileLock, palette.fg_subtle),
        FileKind::Other => (IconName::File, palette.fg_subtle),
    }
}

/// The size of the icons of the explorer's rows (1.0.0 design: 18 px, 16 before). The Git
/// panel's rows use it too (#142).
pub(crate) const ICON_SIZE: f32 = 18.0;
/// The icons of the header's buttons and the square around them (1.0.0 design, #134; the icons
/// 1 px smaller in 1.1.0, #141). The Git panel's header uses them too (#143).
pub(crate) const HEADER_ICON_SIZE: f32 = 15.0;
pub(crate) const HEADER_BUTTON_SIZE: f32 = 26.0;
/// The size of the folder's name in the header (1.0.0 design: 13 px, 11 before).
const HEADER_NAME_SIZE: f32 = 13.0;

/// The git status letter of `path` (a row of the explorer of `root`), if it has one.
/// Whether `path`, or a folder above it inside `root`, is one of `dirs`.
fn under_ignored_dir(dirs: &HashSet<PathBuf>, root: &Path, path: &Path) -> bool {
    !dirs.is_empty()
        && path
            .ancestors()
            .take_while(|dir| dir.starts_with(root) && *dir != root)
            .any(|dir| dirs.contains(dir))
}

fn git_mark(marks: &HashMap<String, char>, root: &Path, path: &Path) -> Option<char> {
    if marks.is_empty() {
        return None;
    }
    let relative = path.strip_prefix(root).ok()?;
    let key: Vec<String> = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    marks.get(&key.join("/")).copied()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};

    use super::under_ignored_dir;

    #[test]
    fn rows_under_a_folder_git_ignores_whole_are_ignored() {
        let root = Path::new("/ws");
        let dirs: HashSet<PathBuf> = [PathBuf::from("/ws/.cargo")].into();
        assert!(under_ignored_dir(&dirs, root, Path::new("/ws/.cargo")));
        assert!(under_ignored_dir(
            &dirs,
            root,
            Path::new("/ws/.cargo/config.toml")
        ));
        assert!(!under_ignored_dir(&dirs, root, Path::new("/ws/src")));
        assert!(!under_ignored_dir(&dirs, root, Path::new("/ws")));
    }
}
