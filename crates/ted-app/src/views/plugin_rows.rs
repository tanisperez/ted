//! What is under the controls of a plugin's panel (#240): rows, some of them under others, a table
//! or a long list. Only the ones seen are painted, and of a long list only those are asked for.

use std::ops::Range;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::scroll::ScrollbarAxis;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_plugins::{Action, Badge, Icon as PluginIcon, Item, Order, Row, Table, Tone, visible_rows};
use telaio_ui::components::{
    CheckState, DataCell, DataColumn, IconButton, SortOrder, TriCheckbox, VirtualDataTable,
    menu_choice_item, rich_menu_width,
};

use super::plugin_panel::{PluginPanelView, plugin_icon};
use super::plugin_session::ROW_BLOCK;
use super::scrollbars::scrollbar_overlay;
use super::tasks::TaskKey;
use crate::theme::{Palette, PaletteExt};

const HEADING_HEIGHT: f32 = 28.0;
/// Over each heading but the first.
const HEADING_GAP: f32 = 6.0;
const ITEM_HEIGHT: f32 = 26.0;
/// The chevron of a row that opens, and the space after it: what each level moves its rows.
const CHEVRON: f32 = 12.0;
const GAP: f32 = 7.0;
/// The buttons of a row, and their icons.
const BUTTON_SIZE: f32 = 22.0;
const BUTTON_ICON: f32 = 13.0;
/// The row under the pointer or with the cursor, as an opacity of the text: `hover` is hardly seen
/// over a side panel (#250).
const ROW_ACTIVE: f32 = 0.09;
/// How many of the buttons of a row are in it. The others are in its menu.
const ROW_BUTTONS: usize = 3;

/// The colors of a badge.
fn tone_colors(tone: Tone, palette: &Palette) -> (Hsla, Hsla) {
    palette.tone_colors(match tone {
        Tone::Neutral => telaio_ui::Tone::Neutral,
        Tone::Info => telaio_ui::Tone::Info,
        Tone::Success => telaio_ui::Tone::Success,
        Tone::Warning => telaio_ui::Tone::Warning,
        Tone::Danger => telaio_ui::Tone::Danger,
    })
}

fn icon_color(icon: PluginIcon, palette: &Palette) -> Hsla {
    match icon {
        PluginIcon::Warning => palette.warning,
        PluginIcon::Maven => palette.accent_text,
        _ => palette.fg_subtle,
    }
}

impl PluginPanelView {
    /// Makes `change` of the content or of what is open, and works out which rows show. The cursor
    /// stays in its row, or goes to the one over it that still shows.
    pub(super) fn change_rows(&mut self, change: impl FnOnce(&mut Self)) {
        let before = self
            .cursor
            .and_then(|place| Some((place, self.key_at(place)?.to_string())));
        change(self);
        self.layout_rows();
        // Without a key it is a row of a table or of a long list, by its place.
        let Some((place, mut key)) = before else {
            return;
        };
        self.cursor = loop {
            let same = (0..self.visible.len()).filter(|at| self.key_at(*at) == Some(&key));
            // Two rows of different headings may have the same key.
            if let Some(found) = same.min_by_key(|at| at.abs_diff(place)) {
                break Some(found);
            }
            match key.rfind('\n') {
                Some(end) => key.truncate(end),
                None => break None,
            }
        };
    }

    /// The key of the row in the place `place`, if it is an item sent whole.
    fn key_at(&self, place: usize) -> Option<&str> {
        match self.content.as_ref()?.rows.get(*self.visible.get(place)?)? {
            Row::Item(item) => Some(&item.key),
            Row::Heading { .. } => None,
        }
    }

    /// Whether a click selects a row, and what it runs needs another.
    fn selects(&self) -> bool {
        self.content.as_ref().is_some_and(|content| content.select)
    }

    fn layout_rows(&mut self) {
        let rows = (self.content.as_ref()).map_or(&[][..], |content| &content.rows);
        self.visible = visible_rows(rows, |key| self.folds.get(key).copied());
        let height = |(place, index): (usize, &usize)| match rows[*index] {
            Row::Heading { .. } if place == 0 => HEADING_HEIGHT,
            Row::Heading { .. } => HEADING_HEIGHT + HEADING_GAP,
            Row::Item(_) => ITEM_HEIGHT,
        };
        let sizes = (self.visible.iter().enumerate()).map(|row| size(px(0.0), px(height(row))));
        self.sizes = Rc::new(sizes.collect());
        self.is_tree = (rows.iter()).any(|row| matches!(row, Row::Item(item) if item.branch));
        self.has_headings = (rows.iter()).any(|row| matches!(row, Row::Heading { .. }));
    }

    /// How many rows can be seen going down.
    pub(super) fn row_count(&self) -> usize {
        let Some(content) = &self.content else {
            return 0;
        };
        match (&content.table, content.total) {
            (Some(table), _) => table.rows.len(),
            (None, Some(total)) => total,
            (None, None) => self.visible.len(),
        }
    }

    /// The row in the place `place` of the panel, if it is one with a text and an action.
    pub(super) fn item(&self, place: usize, cx: &App) -> Option<Item> {
        let content = self.content.as_ref()?;
        if content.table.is_some() {
            return None;
        }
        if content.total.is_some() {
            let panel = &self.source.manifest.id;
            let block = self.session.read(cx).block(panel, place / ROW_BLOCK)?;
            return block.get(place % ROW_BLOCK).cloned();
        }
        match content.rows.get(*self.visible.get(place)?)? {
            Row::Item(item) => Some(item.clone()),
            Row::Heading { .. } => None,
        }
    }

    /// Opens or closes a row.
    fn fold(&mut self, item: &Item, open: bool, cx: &mut Context<Self>) {
        self.change_rows(|view| {
            view.folds.insert(item.key.clone(), open);
        });
        if let Some(event) = item.on_open.clone().filter(|_| open) {
            self.tell(event, item.own_id().to_string(), cx);
        }
        cx.notify();
    }

    fn is_open(&self, item: &Item) -> bool {
        self.folds.get(&item.key).copied().unwrap_or(item.open)
    }

    /// Enter on a row, or a click: `clicks` says which one of the ones that go together.
    fn press(
        &mut self,
        place: usize,
        clicks: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cursor = Some(place);
        cx.notify();
        let table = (self.content.as_ref()).and_then(|content| content.table.as_ref());
        if let Some(table) = table {
            let action = table.rows.get(place).and_then(|row| row.action.clone());
            if let Some(action) = action {
                self.act(action, window, cx);
            }
            return;
        }
        let Some(item) = self.item(place, cx) else {
            return;
        };
        match item.action.clone() {
            // The first click has selected it.
            Some(Action::Run(_)) if self.selects() && clicks.is_some_and(|clicks| clicks != 2) => {}
            Some(action) => self.act(action, window, cx),
            None if item.branch => self.fold(&item, !self.is_open(&item), cx),
            None => {}
        }
    }

    pub(super) fn key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The fields and the buttons of the panel have keys of their own, and ted its shortcuts.
        if !self.focus_handle.is_focused(window) || event.keystroke.modifiers.modified() {
            return;
        }
        if let Some(input) = self.drawing_input() {
            self.tell(input, format!("key {}", event.keystroke.key), cx);
            return cx.stop_propagation();
        }
        let count = self.row_count();
        if count == 0 {
            return;
        }
        let place = self.cursor.filter(|place| *place < count);
        let item = place.and_then(|place| self.item(place, cx));
        let next = match event.keystroke.key.as_str() {
            "down" => place.map_or(0, |place| (place + 1).min(count - 1)),
            "up" => place.map_or(0, |place| place.saturating_sub(1)),
            "home" => 0,
            "end" => count - 1,
            "right" => match item {
                Some(item) if item.branch && !self.is_open(&item) => {
                    self.fold(&item, true, cx);
                    return cx.stop_propagation();
                }
                _ => return,
            },
            "left" => match (item, place) {
                (Some(item), _) if item.branch && self.is_open(&item) => {
                    self.fold(&item, false, cx);
                    return cx.stop_propagation();
                }
                (Some(item), Some(place)) if item.depth > 0 => (0..place)
                    .rev()
                    .find(|above| {
                        self.item(*above, cx)
                            .is_some_and(|above| above.depth < item.depth)
                    })
                    .unwrap_or(place),
                _ => return,
            },
            "enter" | "space" => {
                if let Some(place) = place {
                    self.press(place, None, window, cx);
                }
                return cx.stop_propagation();
            }
            _ => return,
        };
        self.cursor = Some(next);
        self.scroll.scroll_to_item(next, ScrollStrategy::Nearest);
        self.long_scroll
            .scroll_to_item(next, ScrollStrategy::Nearest);
        cx.stop_propagation();
        cx.notify();
    }

    /// The rows, the table or the long list, with its scrollbar.
    pub(super) fn render_body(&self, palette: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let Some(content) = self.content.clone() else {
            return div().into_any_element();
        };
        let body = div().relative().size_full();
        if let Some(drawing) = &content.canvas {
            return body
                .child(self.render_drawing(drawing, palette, cx))
                .into_any_element();
        }
        if let Some(table) = &content.table {
            return body
                .child(self.render_table(table, palette, cx))
                .into_any_element();
        }
        if let Some(total) = content.total {
            return body
                .child(
                    uniform_list(
                        "plugin-long",
                        total,
                        cx.processor(|view, range: Range<usize>, window, cx| {
                            view.render_long(range, window, cx)
                        }),
                    )
                    .size_full()
                    .py(px(6.0))
                    .track_scroll(&self.long_scroll),
                )
                .child(scrollbar_overlay(
                    &self.long_scroll,
                    ScrollbarAxis::Vertical,
                    "plugin-long-scrollbar",
                    palette,
                ))
                .into_any_element();
        }
        body.child(
            v_virtual_list(
                cx.entity(),
                "plugin-rows",
                self.sizes.clone(),
                |view, range, window, cx| view.render_rows(range, window, cx),
            )
            .size_full()
            .track_scroll(&self.scroll),
        )
        .child(scrollbar_overlay(
            &self.scroll,
            ScrollbarAxis::Vertical,
            "plugin-scrollbar",
            palette,
        ))
        .into_any_element()
    }

    fn render_table(
        &self,
        table: &Table,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> VirtualDataTable {
        let sorts: Vec<_> = table
            .columns
            .iter()
            .map(|column| column.sort.clone())
            .collect();
        let sort = table
            .columns
            .iter()
            .enumerate()
            .find_map(|(index, column)| {
                Some(match column.sorted? {
                    Order::Ascending => (index, SortOrder::Ascending),
                    Order::Descending => (index, SortOrder::Descending),
                })
            });
        let content = self.content.clone();
        let tones = palette.clone();
        let mut element =
            VirtualDataTable::new("plugin-table", table.rows.len(), move |range, _, _| {
                let table = (content.as_ref()).and_then(|content| content.table.as_ref());
                let rows = table.map_or(&[][..], |table| &table.rows[range]);
                let cell = |cell: &ted_plugins::Cell| {
                    let text = DataCell::text(cell.text.clone());
                    match cell.tone {
                        Tone::Neutral => text,
                        tone => text.color(tone_colors(tone, &tones).0),
                    }
                };
                (rows.iter())
                    .map(|row| row.cells.iter().map(cell).collect())
                    .collect()
            })
            .frameless(true)
            .sort(sort)
            .selected(self.cursor)
            .track_scroll(&self.long_scroll)
            .on_row_click({
                let view = cx.weak_entity();
                move |place, _, window, cx| {
                    let _ = view.update(cx, |view, cx| view.press(place, Some(1), window, cx));
                }
            });
        element = element.on_sort({
            let view = cx.weak_entity();
            move |column, _, cx| {
                if let Some(Some(event)) = sorts.get(column).cloned() {
                    let _ = view.update(cx, |view, cx| view.tell(event, String::new(), cx));
                }
            }
        });
        for column in &table.columns {
            let shown = match column.right {
                true => DataColumn::numeric(column.title.clone()),
                false => DataColumn::new(column.title.clone()),
            };
            let shown = match column.width {
                Some(width) => shown.width(width as f32),
                None => shown,
            };
            element = element.column(match column.sort {
                Some(_) => shown.sortable(),
                None => shown,
            });
        }
        element
    }

    fn render_long(
        &mut self,
        range: Range<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let palette = cx.palette();
        let focused = self.focus_handle.is_focused(window);
        let panel = self.source.manifest.id.clone();
        if !range.is_empty() {
            let blocks = range.start / ROW_BLOCK..(range.end - 1) / ROW_BLOCK + 1;
            let session = self.session.clone();
            // The list is being painted, so the asking waits.
            cx.defer(move |cx| {
                session.update(cx, |session, cx| session.want_rows(&panel, blocks, cx));
            });
        }
        range
            .map(|place| {
                let item = self.item(place, cx).unwrap_or(Item {
                    loading: true,
                    ..Item::default()
                });
                self.render_item(place, &item, focused, &palette, cx)
            })
            .collect()
    }

    fn render_rows(
        &self,
        range: Range<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let palette = cx.palette();
        let focused = self.focus_handle.is_focused(window);
        let Some(content) = self.content.clone() else {
            return Vec::new();
        };
        range
            .filter_map(|place| Some((place, content.rows.get(*self.visible.get(place)?)?)))
            .map(|(place, row)| match row {
                Row::Heading { icon, text, detail } => {
                    render_heading(place, *icon, text, detail, &palette)
                }
                Row::Item(item) => self.render_item(place, item, focused, &palette, cx),
            })
            .collect()
    }

    fn render_item(
        &self,
        place: usize,
        item: &Item,
        focused: bool,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if item.loading {
            return render_loading(place, palette);
        }
        let task = match &item.action {
            Some(Action::Run(run)) => Some(TaskKey {
                panel: self.source.key(),
                run: run.clone(),
            }),
            _ => None,
        };
        let running =
            (task.as_ref()).is_some_and(|key| self.tasks.read(cx).find_running(key).is_some());
        let selects = self.selects();
        let selected = (focused || selects) && self.cursor == Some(place);
        let active = self.hovered == Some(place) || self.pinned == Some(place) || selected;
        let acts = item.action.is_some() || item.branch;
        let left = match self.is_tree {
            true => 8.0 + item.depth as f32 * (CHEVRON + GAP),
            // Under the text of the heading.
            false if self.has_headings => 24.0,
            false => 8.0,
        };
        // The box of a check takes its place.
        let chevron = (self.is_tree && item.check.is_none()).then(|| {
            let icon = match self.is_open(item) {
                true => IconName::ChevronDown,
                false => IconName::ChevronRight,
            };
            let fold = item.clone();
            div()
                .id(("plugin-fold", place))
                .flex_none()
                .w(px(CHEVRON))
                .when(item.branch, |chevron| {
                    chevron
                        .child(
                            Icon::new(icon)
                                .size(px(CHEVRON))
                                .text_color(palette.fg_subtle),
                        )
                        .on_click(cx.listener(move |view, _, _, cx| {
                            cx.stop_propagation();
                            let open = !view.is_open(&fold);
                            view.cursor = Some(place);
                            view.fold(&fold, open, cx);
                        }))
                })
        });
        let check = item.check.map(|on| {
            let action = item.action.clone();
            let state = match on {
                true => CheckState::Checked,
                false => CheckState::Unchecked,
            };
            TriCheckbox::new(("plugin-check", place), state).on_click(cx.listener(
                move |view, _, window, cx| {
                    view.cursor = Some(place);
                    if let Some(action) = action.clone() {
                        view.act(action, window, cx);
                    }
                },
            ))
        });
        let command = match &item.action {
            Some(Action::Run(run)) => Some(SharedString::from(run.title())),
            _ => None,
        };
        let detail = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_size(px(11.5))
            .text_color(palette.fg_subtle)
            // A command is code, and anything else is not.
            .when(task.is_some(), |detail| {
                detail
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_size(px(11.0))
            })
            .child(item.detail.clone());
        let buttons = active && !item.buttons.is_empty();
        let shows_run = task.is_some() && (!selects || active || running);
        let run_button = shows_run.then(|| {
            let (icon, color, text) = match running {
                true => (IconName::Square, palette.danger, t!("tasks.stop")),
                false => (IconName::Play, palette.success, t!("tasks.run")),
            };
            let action = item.action.clone();
            IconButton::new(("plugin-run", place), icon)
                .icon_size(BUTTON_ICON)
                .box_size(BUTTON_SIZE)
                .tint(color)
                .tooltip(text)
                .on_click(cx.listener(move |view, _, window, cx| {
                    cx.stop_propagation();
                    view.cursor = Some(place);
                    if let Some(action) = action.clone() {
                        view.act(action, window, cx);
                    }
                }))
        });
        div()
            .w_full()
            .h(px(ITEM_HEIGHT))
            .px(px(6.0))
            .child(
                h_flex()
                    .id(("plugin-row", place))
                    .size_full()
                    .pl(px(left))
                    .pr(px(if buttons || task.is_some() { 4.0 } else { 8.0 }))
                    .gap(px(GAP))
                    .items_center()
                    .rounded(px(6.0))
                    .when(active, |row| row.bg(palette.fg.opacity(ROW_ACTIVE)))
                    .when(running, |row| row.bg(palette.accent_subtle))
                    .children(chevron)
                    .children(check)
                    .child(
                        h_flex()
                            .id(("plugin-text", place))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .gap(px(GAP))
                            .items_center()
                            .children(item.icon.map(|icon| {
                                Icon::new(plugin_icon(icon))
                                    .flex_none()
                                    .size(px(if selects { 14.0 } else { 13.0 }))
                                    .text_color(icon_color(icon, palette))
                            }))
                            .child(
                                div()
                                    .flex_none()
                                    .max_w(relative(if item.detail.is_empty() { 1.0 } else { 0.6 }))
                                    .truncate()
                                    .text_size(px(12.5))
                                    .text_color(palette.fg)
                                    .when(item.crossed, |text| {
                                        text.line_through().text_color(palette.fg_muted)
                                    })
                                    .child(item.text.clone()),
                            )
                            .child(detail)
                            // Not over the buttons, which have their own.
                            .when_some(command, |text, command| {
                                text.tooltip(move |window, cx| {
                                    Tooltip::new(command.clone()).build(window, cx)
                                })
                            }),
                    )
                    .when(buttons, |row| {
                        row.child(self.render_buttons(place, item, palette, cx))
                    })
                    .when(!buttons, |row| {
                        row.children(
                            item.badge
                                .as_ref()
                                .map(|badge| render_badge(badge, palette)),
                        )
                    })
                    .children(run_button)
                    .on_hover(cx.listener(move |view, over: &bool, _, cx| {
                        if *over {
                            view.pinned = view.pinned.filter(|pinned| *pinned == place);
                            view.hovered = Some(place);
                        } else if view.hovered == Some(place) {
                            view.hovered = None;
                        }
                        cx.notify();
                    }))
                    .when(acts, |row| row.cursor_pointer())
                    .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                        view.press(place, Some(event.click_count()), window, cx)
                    })),
            )
            .into_any_element()
    }

    /// The first buttons of a row, and a menu with the others.
    fn render_buttons(
        &self,
        place: usize,
        item: &Item,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let (shown, more) = item.buttons.split_at(item.buttons.len().min(ROW_BUTTONS));
        let button = |(index, button): (usize, &ted_plugins::RowButton)| {
            let action = button.action.clone();
            IconButton::new(
                SharedString::from(format!("plugin-row-{place}-{index}")),
                plugin_icon(button.icon),
            )
            .icon_size(BUTTON_ICON)
            .box_size(BUTTON_SIZE)
            .tooltip(button.text.clone())
            .on_click(cx.listener(move |view, _, window, cx| {
                cx.stop_propagation();
                view.act(action.clone(), window, cx)
            }))
        };
        let buttons: Vec<_> = shown.iter().enumerate().map(button).collect();
        h_flex()
            .flex_none()
            .items_center()
            .children(buttons)
            .when(!more.is_empty(), |row| {
                let (more, view) = (more.to_vec(), cx.weak_entity());
                let menu = Button::new(("plugin-row-more", place))
                    .ghost()
                    .xsmall()
                    .icon(Icon::new(IconName::Ellipsis).text_color(palette.fg_muted))
                    .tooltip(t!("plugins.panel.more"))
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                        let mut menu = rich_menu_width(menu, 220.0);
                        for button in &more {
                            let (view, action) = (view.clone(), button.action.clone());
                            menu = menu.item(menu_choice_item(
                                button.text.clone(),
                                None,
                                false,
                                move |window, cx| {
                                    let action = action.clone();
                                    let _ = view.update(cx, |view, cx| {
                                        view.pinned = None;
                                        view.act(action, window, cx)
                                    });
                                },
                            ));
                        }
                        menu
                    });
                row.child(
                    div()
                        .id(("plugin-row-menu", place))
                        // The pointer leaves the row for the menu, and the row keeps its buttons.
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |view, _, _, cx| {
                                cx.stop_propagation();
                                view.pinned = Some(place);
                            }),
                        )
                        .child(menu),
                )
            })
    }
}

fn render_heading(
    place: usize,
    icon: Option<PluginIcon>,
    text: &str,
    detail: &str,
    palette: &Palette,
) -> AnyElement {
    h_flex()
        .w_full()
        .h(px(HEADING_HEIGHT))
        .when(place > 0, |row| row.mt(px(HEADING_GAP)))
        .px(px(12.0))
        .gap(px(GAP))
        .items_center()
        .children(icon.map(|icon| {
            Icon::new(plugin_icon(icon))
                .flex_none()
                .size(px(14.0))
                .text_color(icon_color(icon, palette))
        }))
        .child(
            div()
                .flex_none()
                .max_w(relative(0.6))
                .truncate()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(palette.fg)
                .child(text.to_string()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(11.0))
                .text_color(palette.fg_subtle)
                .child(detail.to_string()),
        )
        .into_any_element()
}

fn render_badge(badge: &Badge, palette: &Palette) -> Div {
    let (text, background) = tone_colors(badge.tone, palette);
    div()
        .flex_none()
        .max_w(px(120.0))
        .truncate()
        .px(px(6.0))
        .rounded(px(9.0))
        .bg(background)
        .text_size(px(11.0))
        .line_height(px(18.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(text)
        .child(badge.text.clone())
}

/// A row that has not come yet. Its bars have a few lengths, for the list not to look like a grid.
fn render_loading(place: usize, palette: &Palette) -> AnyElement {
    let bar = |width: f32| {
        div()
            .flex_none()
            .h(px(8.0))
            .w(px(width))
            .rounded(px(4.0))
            .bg(palette.border)
    };
    h_flex()
        .w_full()
        .h(px(ITEM_HEIGHT))
        .px(px(16.0))
        .gap(px(10.0))
        .items_center()
        .child(bar(34.0))
        .child(bar(110.0 + (place * 37 % 60) as f32))
        .into_any_element()
}
