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
//!
//! Since 1.6.0 (#184) Alt+F7 first shows the uses in a floating window under the cursor, one row
//! each, those of the open file first, and highlights them in that file (writes and reads in two
//! colors, F3 and Shift+F3 to step through them). Its pin, or Alt+F7 again, moves the list to the
//! tab.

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
use telaio_editor::Highlight;
use telaio_editor::SyntaxColors;
use telaio_editor::views::editor::EditorView;
use telaio_syntax::Language;

use super::definition::SharedIndex;
use super::find_files::match_text;
use super::implementations::implementations_of;
use super::root::{AppView, DocumentView};
use crate::actions::FindUsages;
use crate::state::features::Resolution;
use crate::state::keymap;
use crate::state::locale::plural;
use crate::state::palette::kind_letter;
use crate::state::usage_kind::is_write;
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
    /// The header of the definitions listed (`false`) or of the uses under them (`true`, #217).
    Section(bool),
    /// One of the definitions listed over the uses.
    Target(usize),
}

/// What the definitions listed over the uses, or alone, are to the one looked for (#217).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ListKind {
    /// What implements it.
    Implementations,
    /// What it implements.
    Supers,
}

/// The definitions listed over the uses, or alone.
struct TargetList {
    kind: ListKind,
    targets: Vec<Target>,
    /// Without a search of uses.
    only: bool,
    root: Option<PathBuf>,
}

/// What the tab asks of the app.
pub(crate) enum UsagesEvent {
    Open {
        path: PathBuf,
        offset: Range<usize>,
    },
    Close,
    /// The floating window's pin: the list goes to a tab.
    Pin,
}

/// Rows of the floating window before it scrolls.
const POPUP_ROWS: usize = 12;
/// Height of a row of the floating window.
const POPUP_ROW_HEIGHT: f32 = 26.0;
/// Width of the floating window.
const POPUP_WIDTH: f32 = 640.0;
/// Width of the file and line column of the floating window.
const POPUP_FILE_WIDTH: f32 = 190.0;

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
    /// Shown in the floating window (#184): a row per use, those of `current` first.
    popup: bool,
    /// The file it was asked from.
    current: Option<PathBuf>,
    /// The definitions over the uses (#217).
    list: Option<TargetList>,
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
            popup: false,
            current: None,
            list: None,
        }
    }

    /// Moves the list from the floating window to a tab: files, uses and the doubtful section.
    pub(crate) fn move_to_tab(&mut self, cx: &mut Context<Self>) {
        self.popup = false;
        self.selected = None;
        self.rebuild_rows();
        cx.notify();
    }

    /// The tab's title: `Usages: save`.
    pub(crate) fn title(&self) -> String {
        match self.only() {
            Some(ListKind::Implementations) => {
                t!("implementations.tab_title", name = self.name.as_str()).into_owned()
            }
            Some(ListKind::Supers) => self.name.clone(),
            None => t!("usages.tab_title", name = self.name.as_str()).into_owned(),
        }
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

    /// What it lists when it has no uses, only definitions.
    fn only(&self) -> Option<ListKind> {
        self.list
            .as_ref()
            .filter(|list| list.only)
            .map(|list| list.kind)
    }

    /// The rows of the definitions, with their header, and the header of the uses when there are
    /// both.
    fn target_rows(&self) -> Vec<Row> {
        let count = self.list.as_ref().map_or(0, |list| list.targets.len());
        if count == 0 {
            return Vec::new();
        }
        let mut rows = vec![Row::Section(false)];
        rows.extend((0..count).map(Row::Target));
        if !self.sure.is_empty() || (!self.popup && !self.doubtful.is_empty()) {
            rows.push(Row::Section(true));
        }
        rows
    }

    /// Whether `row` can be selected and opened.
    fn opens(&self, row: usize) -> bool {
        matches!(self.rows.get(row), Some(Row::Use(..) | Row::Target(_)))
    }

    fn rebuild_rows(&mut self) {
        if self.popup {
            // One row per sure use, the file it was asked from first.
            let current = self.current.as_ref();
            let mut files: Vec<usize> = (0..self.sure.len()).collect();
            files.sort_by_key(|&file| Some(&self.sure[file].path) != current);
            let mut rows = self.target_rows();
            rows.extend(files.into_iter().flat_map(|file| {
                (0..self.sure[file].uses.len()).map(move |at| Row::Use(false, file, at))
            }));
            self.rows = rows;
            if self.selected.is_none_or(|row| !self.opens(row)) {
                self.selected = (0..self.rows.len()).find(|&row| self.opens(row));
            }
            return;
        }
        let mut rows = self.target_rows();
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
            self.selected = (0..self.rows.len()).find(|&row| self.opens(row));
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

    fn target_at(&self, row: usize) -> Option<&Target> {
        match self.rows.get(row)? {
            Row::Target(at) => self.list.as_ref()?.targets.get(*at),
            _ => None,
        }
    }

    /// `4 usages in 2 files`, or `2 implementations`.
    fn summary(&self) -> String {
        if let Some(list) = self.list.as_ref().filter(|list| list.only) {
            return match list.kind {
                ListKind::Implementations => plural("implementations.count", list.targets.len()),
                ListKind::Supers => String::new(),
            };
        }
        let (uses, files) = self.count();
        format!(
            "{} {}",
            plural("usages.uses", uses),
            plural("usages.in_files", files)
        )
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
        let event = if let Some(target) = self.target_at(row) {
            UsagesEvent::Open {
                path: target.path.clone(),
                offset: target.name_range.clone(),
            }
        } else if let Some((file, usage)) = self.use_at(row) {
            UsagesEvent::Open {
                path: file.path.clone(),
                offset: usage.offset.clone(),
            }
        } else {
            return;
        };
        self.selected = Some(row);
        cx.emit(event);
        cx.notify();
    }

    /// Up and Down: the previous or next use.
    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        let start = self.selected.unwrap_or(0);
        let next = if forward {
            (start + 1..self.rows.len()).find(|&row| self.opens(row))
        } else {
            (0..start).rev().find(|&row| self.opens(row))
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
            "pageup" | "pagedown" if self.popup => {
                let forward = event.keystroke.key == "pagedown";
                for _ in 0..POPUP_ROWS - 1 {
                    self.step(forward, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn render_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette();
        let summary = self.summary();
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
            Row::Section(_) | Row::Target(_) => {
                self.render_target_row(index, FIND_FILES_ROW_HEIGHT, cx)
            }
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

impl UsagesView {
    /// A row of the floating window: the file and line, then the line of code.
    fn render_popup_row(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette();
        let Some((file, usage)) = self.use_at(index) else {
            return self.render_target_row(index, POPUP_ROW_HEIGHT, cx);
        };
        let selected = self.selected == Some(index);
        let hover = palette.hover;
        let (icon, color) =
            super::explorer::file_icon(crate::state::file_icon::file_kind(file.name()), &palette);
        h_flex()
            .id(("usage-popup-row", index))
            .w_full()
            .h(px(POPUP_ROW_HEIGHT))
            .px(px(12.0))
            .gap(px(8.0))
            .items_center()
            .cursor_pointer()
            .when(selected, |row| row.bg(palette.accent_subtle))
            .when(!selected, |row| row.hover(move |style| style.bg(hover)))
            .on_click(cx.listener(move |view, _, _, cx| view.open_row(index, cx)))
            .child(
                h_flex()
                    .flex_none()
                    .w(px(POPUP_FILE_WIDTH))
                    .gap(px(6.0))
                    .items_center()
                    .overflow_hidden()
                    .text_size(px(12.5))
                    .child(Icon::new(icon).size(px(14.0)).text_color(color))
                    .child(div().min_w_0().truncate().child(file.name().to_string()))
                    .child(
                        div()
                            .flex_none()
                            .text_color(palette.fg_subtle)
                            .child(format!(":{}", usage.line + 1)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(px(11.5))
                    .text_color(palette.fg_muted)
                    .child(match_text(
                        usage.text.trim_end(),
                        &usage.range,
                        true,
                        &[],
                        None,
                        false,
                        &SyntaxColors::new(&cx.theme().highlight_theme, &palette),
                        &palette,
                    )),
            )
            .into_any_element()
    }

    /// A definition of the list over the uses, or the header of a section (#217).
    fn render_target_row(&self, index: usize, height: f32, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette();
        let base = h_flex()
            .id(("usage-target-row", index))
            .w_full()
            .h(px(height))
            .px(px(if self.popup { 12.0 } else { 16.0 }))
            .gap(px(8.0))
            .items_center()
            .text_size(px(12.5));
        let Some(list) = &self.list else {
            return base.into_any_element();
        };
        if let Some(Row::Section(uses)) = self.rows.get(index) {
            let (title, count) = match (uses, list.kind) {
                (true, _) => (t!("implementations.uses"), self.count().0),
                (false, ListKind::Implementations) => {
                    (t!("implementations.title"), list.targets.len())
                }
                (false, ListKind::Supers) => (t!("implementations.supers"), list.targets.len()),
            };
            return base
                .text_size(px(11.5))
                .text_color(palette.fg_muted)
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title.into_owned()),
                )
                .child(div().text_color(palette.fg_subtle).child(count.to_string()))
                .into_any_element();
        }
        let Some(target) = self.target_at(index) else {
            return base.into_any_element();
        };
        let selected = self.selected == Some(index);
        let hover = palette.hover;
        // A method is told by its type; a type by its own name.
        let name = match &target.container {
            Some(container) if !target.kind.is_type() => container.clone(),
            _ => target.signature.clone(),
        };
        let shown = relative(&target.path, list.root.as_deref());
        let folder = shown.rsplit_once('/').map_or("", |(folder, _)| folder);
        let line = t!("implementations.line", line = target.line + 1);
        let place = match folder.is_empty() {
            true => line.into_owned(),
            false => format!("{folder} \u{00b7} {line}"),
        };
        base.cursor_pointer()
            .when(selected, |row| row.bg(palette.accent_subtle))
            .when(!selected, |row| row.hover(move |style| style.bg(hover)))
            .on_click(cx.listener(move |view, _, _, cx| view.open_row(index, cx)))
            .child(
                div()
                    .flex_none()
                    .size(px(16.0))
                    .rounded(px(4.0))
                    .bg(match selected {
                        true => palette.accent,
                        false => palette.accent_subtle,
                    })
                    .text_color(match selected {
                        true => palette.accent_fg,
                        false => palette.accent_text,
                    })
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child("C"),
            )
            .child(div().flex_none().max_w(px(360.0)).truncate().child(name))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(self.popup, |place| place.text_right())
                    .text_size(px(12.0))
                    .text_color(palette.fg_subtle)
                    .child(place),
            )
            .into_any_element()
    }

    /// The floating window (#184): the definition and the count, the uses, and the keys.
    fn render_popup(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let palette = cx.palette();
        let summary = self.summary();
        let header =
            h_flex()
                .flex_none()
                .h(px(34.0))
                .pl(px(12.0))
                .pr(px(6.0))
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
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(self.target.signature.clone()),
                )
                .child(div().flex_none().text_color(palette.fg_subtle).child(
                    match self.searching {
                        true => t!("usages.searching").into_owned(),
                        false => summary,
                    },
                ))
                .child(div().flex_1())
                .child(
                    telaio_ui::components::IconButton::new("usages-pin", IconName::Pin)
                        .box_size(24.0)
                        .icon_size(14.0)
                        .tooltip(keymap::with_keys(t!("usages.pin"), "find_usages"))
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(UsagesEvent::Pin))),
                );
        let shown = self.rows.len().clamp(1, POPUP_ROWS) as f32;
        let body = if self.rows.is_empty() {
            div()
                .h(px(POPUP_ROW_HEIGHT * shown))
                .px(px(12.0))
                .flex()
                .items_center()
                .text_size(px(12.5))
                .text_color(palette.fg_subtle)
                .child(match self.searching {
                    true => t!("usages.searching").into_owned(),
                    false => t!("usages.none", name = self.name.as_str()).into_owned(),
                })
                .into_any_element()
        } else {
            uniform_list(
                "usage-popup-rows",
                self.rows.len(),
                cx.processor(|view, range: Range<usize>, _window, cx| {
                    range.map(|row| view.render_popup_row(row, cx)).collect()
                }),
            )
            .track_scroll(&self.scroll)
            .h(px(POPUP_ROW_HEIGHT * shown))
            .into_any_element()
        };
        let key = |key: &str, label: String| {
            h_flex()
                .gap(px(4.0))
                .items_center()
                .child(
                    div()
                        .px(px(4.0))
                        .rounded(px(3.0))
                        .bg(palette.hover)
                        .text_color(palette.fg_muted)
                        .child(key.to_string()),
                )
                .child(label)
        };
        let again = keymap::hint("find_usages");
        let hints = h_flex()
            .flex_none()
            .h(px(28.0))
            .px(px(12.0))
            .gap(px(12.0))
            .items_center()
            .border_t_1()
            .border_color(palette.border)
            .text_size(px(11.5))
            .text_color(palette.fg_subtle)
            .child(key("\u{2191}\u{2193}", t!("usages.hint_move").into_owned()))
            .child(key("Enter", t!("usages.hint_open").into_owned()))
            .child(key("Esc", t!("usages.hint_close").into_owned()))
            .child(div().flex_1())
            .when(!again.is_empty(), |hints| {
                hints.child(key(&again, t!("usages.hint_tab").into_owned()))
            });
        v_flex()
            .id("usages-popup")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| view.on_key(event, cx)))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(UsagesEvent::Close)))
            .occlude()
            .w(px(POPUP_WIDTH))
            .rounded(px(8.0))
            .border_1()
            .border_color(palette.border_strong)
            .bg(palette.raised)
            .shadow(palette.shadow.clone())
            .overflow_hidden()
            .child(header)
            .child(body)
            .child(hints)
            .into_any_element()
    }
}

impl Focusable for UsagesView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for UsagesView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.popup {
            return self.render_popup(cx);
        }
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
            .bg(palette.sheet)
            .child(self.render_header(cx))
            .child(body)
            .into_any_element()
    }
}

/// `path` relative to `root`, `/` separated, or whole outside it.
fn relative(path: &Path, root: Option<&Path>) -> String {
    root.and_then(|root| path.strip_prefix(root).ok())
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// Alt+F7's floating window (#184).
pub(crate) struct UsagesPopup {
    view: Entity<UsagesView>,
    position: Point<Pixels>,
    editor: Entity<EditorView>,
    _subscription: Subscription,
}

impl AppView {
    /// `Alt+F7` and `Shift+F12`: the uses of the definition of the name at the cursor, in the
    /// floating window, highlighted in the file. Pressed again with the window open: the list
    /// goes to a tab.
    pub(crate) fn on_find_usages(
        &mut self,
        _: &FindUsages,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.usages_popup.is_some() {
            self.pin_usages(window, cx);
            return;
        }
        let Some(editor) = self.editor().cloned() else {
            return;
        };
        let offset = {
            let state = &editor.read(cx).state;
            state.buffer.position_to_offset(state.cursor)
        };
        self.find_usages_at(&editor, offset, window, cx);
    }

    /// The floating window for the name at `offset` of `editor`: what implements it (#217) and
    /// its uses. Also what Ctrl+click does on a declaration (#216).
    pub(crate) fn find_usages_at(
        &mut self,
        editor: &Entity<EditorView>,
        offset: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = editor.clone();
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
        let (Some(resolution), Some(path)) =
            (self.settings.features.definition_resolution(language), path)
        else {
            self.show_definition_notice(t!("usages.unavailable").into_owned().into(), cx);
            return;
        };
        let shared = Arc::clone(&self.definitions.index);
        let find =
            cx.background_spawn(async move {
                let (name, targets) = super::definition::usage_target(
                    &shared,
                    resolution,
                    language,
                    &text,
                    offset,
                    link,
                    path.clone(),
                )?;
                // The uses in this file, from the editor's text, and the declarations it holds:
                // the highlight, writes apart (#184).
                let rules = UsageRules {
                    full: resolution.full,
                    by_name: resolution.by_name,
                };
                let mut highlights: Vec<Highlight> = shared
                    .read()
                    .ok()
                    .and_then(|index| {
                        Some(
                            index
                                .as_ref()?
                                .usages_in(&path, &text, &name, &targets, rules),
                        )
                    })
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|usage| usage.sure)
                    .map(|usage| Highlight {
                        write: is_write(&text, usage.offset.clone()),
                        range: usage.offset,
                    })
                    .collect();
                highlights.extend(targets.iter().filter(|target| target.path == path).map(
                    |target| Highlight {
                        range: target.name_range.clone(),
                        write: true,
                    },
                ));
                highlights.sort_by_key(|highlight| highlight.range.start);
                highlights.dedup_by(|a, b| a.range.start < b.range.end);
                // Of one definition only: of a guess among several they would say nothing.
                let implementations = match targets.as_slice() {
                    [_] if resolution.full => shared
                        .read()
                        .ok()
                        .and_then(|index| Some(implementations_of(index.as_ref()?, &targets)))
                        .unwrap_or_default(),
                    _ => Vec::new(),
                };
                Ok::<_, String>((name, targets, implementations, highlights, path))
            });
        cx.spawn_in(window, async move |this, cx| {
            let found = find.await;
            let _ = this.update_in(cx, |view, window, cx| match found {
                Ok((name, targets, implementations, highlights, path)) => {
                    editor.update(cx, |editor, cx| editor.set_highlights(highlights, cx));
                    view.open_usages_popup(
                        name,
                        targets,
                        implementations,
                        resolution,
                        editor,
                        path,
                        window,
                        cx,
                    )
                }
                Err(name) => view.show_definition_notice(
                    t!("definition.none", name = name).into_owned().into(),
                    cx,
                ),
            });
        })
        .detach();
    }

    /// Shows the floating window of the uses of `targets` under the cursor of `editor`, and
    /// searches the folder for them.
    #[allow(clippy::too_many_arguments)]
    fn open_usages_popup(
        &mut self,
        name: String,
        targets: Vec<Target>,
        implementations: Vec<Target>,
        resolution: Resolution,
        editor: Entity<EditorView>,
        current: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(first) = targets.first().cloned() else {
            return;
        };
        let root = self.definitions_root();
        let view = cx.new(|cx| {
            let mut view =
                UsagesView::new(name.clone(), first, root.as_deref(), resolution.full, cx);
            view.popup = true;
            view.current = Some(current);
            view.list = (!implementations.is_empty()).then(|| TargetList {
                kind: ListKind::Implementations,
                targets: implementations,
                only: false,
                root: root.clone(),
            });
            view.rebuild_rows();
            view
        });
        let position = editor
            .read(cx)
            .cursor_anchor()
            .unwrap_or_else(|| window.mouse_position());
        self.show_usages_popup(&view, editor, position, window, cx);
        self.search_usages(&view, name, targets, root, cx);
        cx.notify();
    }

    /// Shows `found`, definitions with no search of uses, in the floating window at `position`:
    /// what implements `target`, or what it implements (#217, #218).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn open_targets_popup(
        &mut self,
        kind: ListKind,
        name: String,
        target: Target,
        found: Vec<Target>,
        editor: Entity<EditorView>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let root = self.definitions_root();
        let view = cx.new(|cx| {
            let mut view = UsagesView::new(name, target, root.as_deref(), true, cx);
            view.popup = true;
            view.searching = false;
            view.list = Some(TargetList {
                kind,
                targets: found,
                only: true,
                root,
            });
            view.rebuild_rows();
            view
        });
        self.show_usages_popup(&view, editor, position, window, cx);
        cx.notify();
    }

    /// Puts `view` in the floating window at `position`, over `editor`, with the focus.
    fn show_usages_popup(
        &mut self,
        view: &Entity<UsagesView>,
        editor: Entity<EditorView>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let subscription = cx.subscribe_in(
            view,
            window,
            |this, _, event: &UsagesEvent, window, cx| match event {
                UsagesEvent::Open { path, offset } => {
                    let (path, offset) = (path.clone(), offset.clone());
                    this.close_usages_popup(false, window, cx);
                    // Back (Alt+Left) returns to where it was asked from.
                    let from = this.cursor_location(cx);
                    this.go_to_symbol(from, Some(path), None, offset, window, cx);
                }
                UsagesEvent::Close => this.close_usages_popup(true, window, cx),
                UsagesEvent::Pin => this.pin_usages(window, cx),
            },
        );
        let focus = view.read(cx).focus_handle.clone();
        self.usages_popup = Some(UsagesPopup {
            view: view.clone(),
            position,
            editor,
            _subscription: subscription,
        });
        focus.focus(window, cx);
    }

    /// Closes the floating window; with `refocus`, the focus goes back to its editor, which keeps
    /// the highlight.
    fn close_usages_popup(&mut self, refocus: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = self.usages_popup.take() else {
            return;
        };
        if refocus {
            let focus = popup.editor.read(cx).focus_handle().clone();
            focus.focus(window, cx);
        }
        cx.notify();
    }

    /// The pin, or Alt+F7 again: the floating window's list goes to a usages tab, with its
    /// search going on.
    fn pin_usages(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = self.usages_popup.take() else {
            return;
        };
        let view = popup.view;
        view.update(cx, |view, cx| view.move_to_tab(cx));
        self.show_usages_tab(view, window, cx);
        cx.notify();
    }

    /// The floating window, under the cursor it was asked from, over everything.
    pub(crate) fn render_usages_popup(&self) -> Option<AnyElement> {
        let popup = self.usages_popup.as_ref()?;
        Some(
            deferred(
                anchored()
                    .position(popup.position)
                    .snap_to_window_with_margin(px(8.0))
                    .child(div().mt(px(4.0)).child(popup.view.clone())),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// Shows `view` in a usages tab, focused.
    fn show_usages_tab(
        &mut self,
        view: Entity<UsagesView>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
                UsagesEvent::Pin => {}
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
