//! Find usages (#175): Alt+F7 (IntelliJ) or Shift+F12 (VS Code) on a name, or Find usages in the
//! editor's menu, lists the uses of its definition in a tab, `Usages: save`, as they are found
//! (design `ted 1.5.0`). It uses go to definition's index and rules
//! (`ted_symbols::SymbolIndex::usages_in`): with the full resolution a use is listed when it
//! resolves to the same declaration, and those that resolve to nothing go to a folded section at
//! the end, "the same name, not resolved". By name, every occurrence is a use.
//!
//! The search reads the indexed files on the background executor, a batch at a time, the open
//! ones from their editors (unsaved changes included), and only parses those that contain the
//! name. A click opens a use; Up and Down move, Enter and F4 open the selected one, Escape closes
//! the tab.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_symbols::{Target, Usage, UsageRules};
use telaio_editor::SyntaxColors;
use telaio_syntax::Language;

use super::definition::SharedIndex;
use super::find_files::match_text;
use super::root::{AppView, DocumentView};
use crate::actions::FindUsages;
use crate::state::features::Resolution;
use crate::state::locale::plural;
use crate::state::palette::kind_letter;
use crate::theme::PaletteExt;
use crate::theme::metrics::FIND_FILES_ROW_HEIGHT;
use telaio_ui::components::EmptyState;

/// Files read per batch: results show after each one.
const BATCH: usize = 64;
/// Files over this size are not searched, as the index.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// The uses found in one file.
struct FileUses {
    path: PathBuf,
    /// Relative to the folder, `/` separated.
    relative: String,
    uses: Vec<Usage>,
}

impl FileUses {
    fn name(&self) -> &str {
        self.relative.rsplit('/').next().unwrap_or(&self.relative)
    }

    fn dir(&self) -> &str {
        self.relative.rsplit_once('/').map_or("", |(dir, _)| dir)
    }
}

/// A row of the list.
#[derive(Clone, Copy, PartialEq)]
enum Row {
    /// A file: of the sure uses (`false`) or of the doubtful ones (`true`).
    File(bool, usize),
    Use(bool, usize, usize),
    /// The header of the doubtful uses, which folds them.
    Doubtful,
}

/// What the tab asks of the app.
pub(crate) enum UsagesEvent {
    Open { path: PathBuf, offset: Range<usize> },
    Close,
}

impl EventEmitter<UsagesEvent> for UsagesView {}

/// The tab.
pub(crate) struct UsagesView {
    name: String,
    /// The definition looked for: its kind, signature, type and place.
    target: Target,
    target_place: String,
    /// `resolved` or `by name`.
    resolved: bool,
    sure: Vec<FileUses>,
    doubtful: Vec<FileUses>,
    doubtful_open: bool,
    rows: Vec<Row>,
    selected: Option<usize>,
    searching: bool,
    scroll: UniformListScrollHandle,
    focus_handle: FocusHandle,
    _search: Option<Task<()>>,
}

impl UsagesView {
    fn new(
        name: String,
        target: Target,
        root: Option<&Path>,
        resolved: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let relative = relative(&target.path, root);
        Self {
            name,
            target_place: format!("{relative}:{}", target.line + 1),
            target,
            resolved,
            sure: Vec::new(),
            doubtful: Vec::new(),
            doubtful_open: false,
            rows: Vec::new(),
            selected: None,
            searching: true,
            scroll: UniformListScrollHandle::new(),
            focus_handle: cx.focus_handle(),
            _search: None,
        }
    }

    /// The tab's title: `Usages: save`.
    pub(crate) fn title(&self) -> String {
        t!("usages.tab_title", name = self.name.as_str()).into_owned()
    }

    /// A batch of files searched: their uses join the list, files in path order.
    fn add(&mut self, found: Vec<(PathBuf, String, Vec<Usage>)>, cx: &mut Context<Self>) {
        for (path, relative, uses) in found {
            let (sure, doubtful): (Vec<Usage>, Vec<Usage>) =
                uses.into_iter().partition(|usage| usage.sure);
            for (list, uses) in [(&mut self.sure, sure), (&mut self.doubtful, doubtful)] {
                if uses.is_empty() {
                    continue;
                }
                let at = list.partition_point(|file| file.relative < relative);
                list.insert(
                    at,
                    FileUses {
                        path: path.clone(),
                        relative: relative.clone(),
                        uses,
                    },
                );
            }
        }
        self.rebuild_rows();
        cx.notify();
    }

    fn rebuild_rows(&mut self) {
        let mut rows = Vec::new();
        for (doubtful, list) in [(false, &self.sure), (true, &self.doubtful)] {
            if doubtful {
                if list.is_empty() {
                    break;
                }
                rows.push(Row::Doubtful);
                if !self.doubtful_open {
                    break;
                }
            }
            for (file, uses) in list.iter().enumerate() {
                rows.push(Row::File(doubtful, file));
                rows.extend((0..uses.uses.len()).map(|at| Row::Use(doubtful, file, at)));
            }
        }
        self.rows = rows;
        if self.selected.is_none() {
            self.selected = self.rows.iter().position(|row| matches!(row, Row::Use(..)));
        }
    }

    fn use_at(&self, row: usize) -> Option<(&FileUses, &Usage)> {
        match self.rows.get(row)? {
            Row::Use(doubtful, file, at) => {
                let list = if *doubtful {
                    &self.doubtful
                } else {
                    &self.sure
                };
                let file = list.get(*file)?;
                Some((file, file.uses.get(*at)?))
            }
            _ => None,
        }
    }

    fn count(&self) -> (usize, usize) {
        let uses = self.sure.iter().map(|file| file.uses.len()).sum();
        (uses, self.sure.len())
    }

    fn open_row(&mut self, row: usize, cx: &mut Context<Self>) {
        if self.rows.get(row) == Some(&Row::Doubtful) {
            self.doubtful_open = !self.doubtful_open;
            self.rebuild_rows();
            cx.notify();
            return;
        }
        let Some((file, usage)) = self.use_at(row) else {
            return;
        };
        let event = UsagesEvent::Open {
            path: file.path.clone(),
            offset: usage.offset.clone(),
        };
        self.selected = Some(row);
        cx.emit(event);
        cx.notify();
    }

    /// Up and Down: the previous or next use.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let start = self.selected.unwrap_or(0);
        let next = if forward {
            (start + 1..self.rows.len()).find(|&row| self.use_at(row).is_some())
        } else {
            (0..start).rev().find(|&row| self.use_at(row).is_some())
        };
        if let Some(row) = next {
            self.selected = Some(row);
            self.scroll.scroll_to_item(row, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let modifiers = &event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        match event.keystroke.key.as_str() {
            "down" => self.step(true, cx),
            "up" => self.step(false, cx),
            "enter" | "f4" => {
                if let Some(row) = self.selected {
                    self.open_row(row, cx);
                }
            }
            "escape" => cx.emit(UsagesEvent::Close),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette();
        let (uses, files) = self.count();
        let summary = format!(
            "{} {}",
            plural("usages.uses", uses),
            plural("usages.in_files", files)
        );
        let (pill, pill_fg, pill_bg) = match self.resolved {
            true => (
                t!("usages.resolved"),
                palette.success,
                palette.success_subtle,
            ),
            false => (t!("usages.by_name"), palette.fg_muted, palette.hover),
        };
        h_flex()
            .flex_none()
            .w_full()
            .h(px(40.0))
            .px(px(16.0))
            .gap(px(8.0))
            .items_center()
            .border_b_1()
            .border_color(palette.border)
            .text_size(px(12.5))
            .child(
                div()
                    .flex_none()
                    .size(px(18.0))
                    .rounded(px(4.0))
                    .bg(palette.accent_subtle)
                    .text_color(palette.accent_text)
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(kind_letter(self.target.kind).to_string()),
            )
            .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(
                match &self.target.container {
                    Some(container) => format!("{container}.{}", self.target.signature),
                    None => self.target.signature.clone(),
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(palette.fg_subtle)
                    .child(self.target_place.clone()),
            )
            .when(self.searching, |header| {
                header.child(
                    div()
                        .flex_none()
                        .text_color(palette.fg_subtle)
                        .child(t!("usages.searching").into_owned()),
                )
            })
            .child(
                div()
                    .flex_none()
                    .text_color(palette.fg_muted)
                    .child(summary),
            )
            .child(
                div()
                    .flex_none()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(9.0))
                    .bg(pill_bg)
                    .text_color(pill_fg)
                    .text_size(px(11.0))
                    .child(pill.into_owned()),
            )
            .into_any_element()
    }

    fn render_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette();
        let hover = palette.hover;
        let selected = self.selected == Some(index);
        let row = match self.rows.get(index).copied() {
            Some(row) => row,
            None => return div().into_any_element(),
        };
        let base = h_flex()
            .id(("usage-row", index))
            .w_full()
            .h(px(FIND_FILES_ROW_HEIGHT))
            .items_center()
            .text_size(px(12.5))
            .on_click(cx.listener(move |view, _, _, cx| view.open_row(index, cx)));
        match row {
            Row::Doubtful => {
                let count: usize = self.doubtful.iter().map(|file| file.uses.len()).sum();
                let icon = match self.doubtful_open {
                    true => IconName::ChevronDown,
                    false => IconName::ChevronRight,
                };
                base.mt(px(6.0))
                    .px(px(16.0))
                    .gap(px(8.0))
                    .cursor_pointer()
                    .border_t_1()
                    .border_color(palette.border)
                    .text_color(palette.fg_muted)
                    .child(Icon::new(icon).size(px(13.0)))
                    .child(t!("usages.doubtful").into_owned())
                    .child(
                        div()
                            .text_color(palette.fg_subtle)
                            .child(t!("usages.doubtful_hint").into_owned()),
                    )
                    .child(div().text_color(palette.fg_subtle).child(count.to_string()))
                    .into_any_element()
            }
            Row::File(doubtful, file) => {
                let list = if doubtful { &self.doubtful } else { &self.sure };
                let file = &list[file];
                base.px(px(16.0))
                    .gap(px(8.0))
                    .child(
                        Icon::new(IconName::File)
                            .size(px(13.0))
                            .text_color(palette.fg_subtle),
                    )
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .child(file.name().to_string()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_color(palette.fg_subtle)
                            .child(file.dir().to_string()),
                    )
                    .child(
                        div()
                            .text_color(palette.fg_subtle)
                            .child(file.uses.len().to_string()),
                    )
                    .into_any_element()
            }
            Row::Use(..) => {
                let Some((_, usage)) = self.use_at(index) else {
                    return div().into_any_element();
                };
                base.gap(px(12.0))
                    .pl(px(38.0))
                    .pr(px(16.0))
                    .cursor_pointer()
                    .when(selected, |row| row.bg(palette.list_active))
                    .hover(move |style| style.bg(hover))
                    .font_family(cx.theme().mono_font_family.clone())
                    .child(
                        div()
                            .flex_none()
                            .w(px(48.0))
                            .text_right()
                            .text_color(palette.fg_subtle)
                            .child((usage.line + 1).to_string()),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(match_text(
                        &usage.text,
                        &usage.range,
                        true,
                        &[],
                        None,
                        false,
                        &SyntaxColors::new(&cx.theme().highlight_theme, &palette),
                        &palette,
                    )))
                    .into_any_element()
            }
        }
    }
}

impl Focusable for UsagesView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for UsagesView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let body = if self.rows.is_empty() && !self.searching {
            div()
                .flex_1()
                .child(
                    EmptyState::new(t!("usages.none", name = self.name.as_str()))
                        .icon(Icon::new(IconName::Search)),
                )
                .into_any_element()
        } else {
            uniform_list(
                "usage-rows",
                self.rows.len(),
                cx.processor(|view, range: Range<usize>, _window, cx| {
                    range.map(|row| view.render_row(row, cx)).collect()
                }),
            )
            .track_scroll(&self.scroll)
            .flex_1()
            .py(px(6.0))
            .into_any_element()
        };
        v_flex()
            .id("usages")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| view.on_key(event, cx)))
            .size_full()
            .bg(palette.bg)
            .child(self.render_header(cx))
            .child(body)
    }
}

/// `path` relative to `root`, `/` separated, or whole outside it.
fn relative(path: &Path, root: Option<&Path>) -> String {
    root.and_then(|root| path.strip_prefix(root).ok())
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

impl AppView {
    /// `Alt+F7` and `Shift+F12`: the uses of the definition of the name at the cursor.
    pub(crate) fn on_find_usages(
        &mut self,
        _: &FindUsages,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor().cloned() else {
            return;
        };
        let (text, language, path, offset) = {
            let editor = editor.read(cx);
            let state = &editor.state;
            (
                editor.text(),
                state.syntax.language,
                state.path.clone(),
                state.buffer.position_to_offset(state.cursor),
            )
        };
        let (Some(resolution), Some(path)) =
            (self.settings.features.definition_resolution(language), path)
        else {
            self.show_definition_notice(t!("usages.unavailable").into_owned().into(), cx);
            return;
        };
        let shared = Arc::clone(&self.definitions.index);
        let find = cx.background_spawn(async move {
            super::definition::usage_target(&shared, resolution, language, &text, offset, path)
        });
        cx.spawn_in(window, async move |this, cx| {
            let found = find.await;
            let _ = this.update_in(cx, |view, window, cx| match found {
                Ok((name, targets)) => view.open_usages(name, targets, resolution, window, cx),
                Err(name) => view.show_definition_notice(
                    t!("definition.none", name = name).into_owned().into(),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Opens the usages tab of `targets`, named `name`, and searches the folder for their uses.
    fn open_usages(
        &mut self,
        name: String,
        targets: Vec<Target>,
        resolution: Resolution,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = targets.first().cloned() else {
            return;
        };
        let root = self.definitions_root();
        let view =
            cx.new(|cx| UsagesView::new(name.clone(), first, root.as_deref(), resolution.full, cx));
        let subscription = cx.subscribe_in(
            &view,
            window,
            |this, view, event: &UsagesEvent, window, cx| match event {
                UsagesEvent::Open { path, offset } => {
                    this.reveal(path.clone(), offset.clone(), window, cx)
                }
                UsagesEvent::Close => {
                    let id = this.documents.items().iter().find_map(|document| {
                        matches!(&document.view, DocumentView::Usages(open) if open == view)
                            .then_some(document.id)
                    });
                    if let Some(id) = id {
                        this.close_unchecked(id, window, cx);
                    }
                }
            },
        );
        let title = view.read(cx).title();
        self.open_document_view(DocumentView::Usages(view.clone()), Some(title), window, cx);
        if let Some(index) = self.documents.active_index()
            && let Some(document) = self.documents.get_mut(index)
        {
            document._subscription = Some(subscription);
        }
        let focus = view.read(cx).focus_handle.clone();
        focus.focus(window, cx);
        self.search_usages(&view, name, targets, root, cx);
    }

    /// Reads the indexed files of the languages go to definition resolves, a batch at a time in
    /// the background, and gives their uses to `view` as they are found.
    fn search_usages(
        &mut self,
        view: &Entity<UsagesView>,
        name: String,
        targets: Vec<Target>,
        root: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let shared: SharedIndex = Arc::clone(&self.definitions.index);
        let paths = shared
            .read()
            .ok()
            .and_then(|index| index.as_ref().map(|index| index.indexed_paths()))
            .unwrap_or_default();
        let rules: HashMap<Language, UsageRules> = paths
            .iter()
            .map(|path| Language::detect(path))
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .filter_map(|language| {
                let resolution = self.settings.features.definition_resolution(language)?;
                Some((
                    language,
                    UsageRules {
                        full: resolution.full,
                        by_name: resolution.by_name,
                    },
                ))
            })
            .collect();
        let mut paths: Vec<PathBuf> = paths
            .into_iter()
            .filter(|path| rules.contains_key(&Language::detect(path)))
            .collect();
        paths.sort();
        // The open files from their editors, unsaved changes included.
        let open: HashMap<PathBuf, String> = self
            .documents
            .items()
            .iter()
            .filter_map(|document| {
                let editor = document.editor()?;
                let editor = editor.read(cx);
                Some((editor.state.path.clone()?, editor.text().to_string()))
            })
            .collect();
        let (rules, open, targets, name) = (
            Arc::new(rules),
            Arc::new(open),
            Arc::new(targets),
            Arc::new(name),
        );
        let task = cx.spawn({
            let view = view.downgrade();
            async move |_, cx| {
                for batch in paths.chunks(BATCH) {
                    let batch = batch.to_vec();
                    let (shared, rules, open, targets, name, root) = (
                        Arc::clone(&shared),
                        Arc::clone(&rules),
                        Arc::clone(&open),
                        Arc::clone(&targets),
                        Arc::clone(&name),
                        root.clone(),
                    );
                    let found = cx
                        .background_spawn(async move {
                            let index = shared.read().ok()?;
                            let index = index.as_ref()?;
                            let mut found = Vec::new();
                            for path in batch {
                                let Some(text) = read_text(&path, &open) else {
                                    continue;
                                };
                                if !text.contains(name.as_str()) {
                                    continue;
                                }
                                let Some(rules) = rules.get(&Language::detect(&path)) else {
                                    continue;
                                };
                                let uses = index.usages_in(&path, &text, &name, &targets, *rules);
                                if !uses.is_empty() {
                                    let shown = relative(&path, root.as_deref());
                                    found.push((path, shown, uses));
                                }
                            }
                            Some(found)
                        })
                        .await;
                    let Some(found) = found else {
                        break;
                    };
                    if view.update(cx, |view, cx| view.add(found, cx)).is_err() {
                        return;
                    }
                }
                let _ = view.update(cx, |view, cx| {
                    view.searching = false;
                    cx.notify();
                });
            }
        });
        view.update(cx, |view, _| view._search = Some(task));
    }
}

/// The text of `path`: from its editor when it is open, else from disk. `None` for a file that
/// is too big or is not text.
fn read_text<'a>(
    path: &Path,
    open: &'a HashMap<PathBuf, String>,
) -> Option<std::borrow::Cow<'a, str>> {
    if let Some(text) = open.get(path) {
        return Some(std::borrow::Cow::Borrowed(text));
    }
    let size = std::fs::metadata(path).ok()?.len();
    if size > MAX_FILE_BYTES {
        return None;
    }
    std::fs::read_to_string(path)
        .ok()
        .map(std::borrow::Cow::Owned)
}

/// Whether the editor's menu has Go to definition and Find usages: go to definition is on. Set
/// with the editor settings.
pub(crate) struct CodeMenu {
    pub(crate) definitions: bool,
    /// Format the file is on (#120).
    pub(crate) format: bool,
}

impl Global for CodeMenu {}
