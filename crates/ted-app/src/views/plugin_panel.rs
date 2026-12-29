//! A side panel of a plugin (#226). The plugin says which rows it has and what a click on each one
//! does, and ted paints them and does it. What it shows comes from its session
//! (`plugin_session.rs`).

use std::collections::hash_map::Entry;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollbarAxis;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_plugins::{Action, Empty, Icon as PluginIcon, PanelContent, PluginPanel, Row};
use telaio_ui::components::{EmptyState, IconButton, SecondaryButton, SectionLabel};

use super::explorer::{HEADER_BUTTON_SIZE, HEADER_ICON_SIZE};
use super::plugin_session::PluginSession;
use super::root::{AppView, SidePanel};
use super::scrollbars::scrollbar_overlay;
use super::tasks::{TaskKey, Tasks};
use crate::theme::metrics::EXPLORER_HEADER_HEIGHT;
use crate::theme::{Palette, PaletteExt};

const HEADING_HEIGHT: f32 = 28.0;
/// Over each heading but the first.
const HEADING_GAP: f32 = 6.0;
const ITEM_HEIGHT: f32 = 26.0;
/// A panel of an installed plugin, and its view once it has been shown in the open folder.
pub(crate) struct PanelSlot {
    pub source: PluginPanel,
    pub view: Option<Entity<PluginPanelView>>,
}

/// The icon of ted for one of the plugins'.
pub(crate) fn plugin_icon(icon: PluginIcon) -> IconName {
    match icon {
        PluginIcon::Book => IconName::Book,
        PluginIcon::Bug => IconName::Bug,
        PluginIcon::Code => IconName::Code,
        PluginIcon::Database => IconName::Database,
        PluginIcon::File => IconName::File,
        PluginIcon::Folder => IconName::Folder,
        PluginIcon::Globe => IconName::Globe,
        PluginIcon::List => IconName::List,
        PluginIcon::Package => IconName::Package,
        PluginIcon::Server => IconName::Server,
        PluginIcon::Terminal => IconName::Terminal,
        PluginIcon::Warning => IconName::CircleAlert,
    }
}

pub(crate) struct PluginPanelView {
    source: PluginPanel,
    session: Entity<PluginSession>,
    tasks: Entity<Tasks>,
    /// Who runs the programs and opens the files.
    app: WeakEntity<AppView>,
    /// What it shows, with the heights of its rows.
    content: Option<Rc<PanelContent>>,
    sizes: Rc<Vec<gpui_kit::Size<Pixels>>>,
    scroll: VirtualListScrollHandle,
}

impl PluginPanelView {
    fn new(
        source: PluginPanel,
        session: Entity<PluginSession>,
        tasks: Entity<Tasks>,
        app: WeakEntity<AppView>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&tasks, |_, _, cx| cx.notify()).detach();
        cx.observe(&session, |view, _, cx| view.session_changed(cx))
            .detach();
        Self {
            source,
            session,
            tasks,
            app,
            content: None,
            sizes: Rc::default(),
            scroll: VirtualListScrollHandle::new(),
        }
    }

    fn session_changed(&mut self, cx: &mut Context<Self>) {
        let content = match self.session.read(cx).content(&self.source.manifest.id) {
            Some(Ok(content)) => Some(content.clone()),
            _ => None,
        };
        let same = match (&content, &self.content) {
            (Some(new), Some(old)) => Rc::ptr_eq(new, old),
            _ => false,
        };
        if !same {
            let rows = content.as_ref().map_or(&[][..], |content| &content.rows);
            let height = |(index, row): (usize, &Row)| match row {
                Row::Heading { .. } if index == 0 => HEADING_HEIGHT,
                Row::Heading { .. } => HEADING_HEIGHT + HEADING_GAP,
                Row::Item { .. } => ITEM_HEIGHT,
            };
            let sizes = (rows.iter().enumerate()).map(|row| size(px(0.0), px(height(row))));
            self.sizes = Rc::new(sizes.collect());
            self.content = content;
        }
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.session.update(cx, |session, cx| session.refresh(cx));
    }

    /// Does what a click on a row says.
    fn act(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            Action::Run(run) => {
                let key = TaskKey {
                    panel: self.source.key(),
                    run,
                };
                let _ = self
                    .app
                    .update(cx, |app, cx| app.toggle_task(key, window, cx));
            }
            Action::Open { path, line } => {
                let path = self.session.read(cx).root().join(path);
                // A folder would open in place of this one.
                if path.is_dir() {
                    return;
                }
                let line = line.map(|line| line.saturating_sub(1));
                let _ = self
                    .app
                    .update(cx, |app, cx| app.open_at_line(path, line, window, cx));
            }
            Action::Link { url } => cx.open_url(&url),
            Action::Copy { text } => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Action::Event { id, value } => {
                let panel = &self.source.manifest.id;
                self.session
                    .update(cx, |session, cx| session.event(panel, id, value, cx));
            }
        }
    }

    fn render_rows(
        &self,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let palette = cx.palette();
        let Some(content) = self.content.clone() else {
            return Vec::new();
        };
        range
            .filter_map(|index| Some((index, content.rows.get(index)?)))
            .map(|(index, row)| self.render_row(index, row, &palette, cx))
            .collect()
    }

    fn render_row(
        &self,
        index: usize,
        row: &Row,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (text, detail, action) = match row {
            Row::Heading { icon, text, detail } => {
                return h_flex()
                    .w_full()
                    .h(px(HEADING_HEIGHT))
                    .when(index > 0, |row| row.mt(px(HEADING_GAP)))
                    .px(px(12.0))
                    .gap(px(7.0))
                    .items_center()
                    .children(icon.map(|icon| {
                        let color = match icon {
                            PluginIcon::Warning => palette.warning,
                            _ => palette.fg_subtle,
                        };
                        Icon::new(plugin_icon(icon))
                            .flex_none()
                            .size(px(14.0))
                            .text_color(color)
                    }))
                    .child(
                        div()
                            .flex_none()
                            .max_w(relative(0.6))
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette.fg)
                            .child(text.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.0))
                            .text_color(palette.fg_subtle)
                            .child(detail.clone()),
                    )
                    .into_any_element();
            }
            Row::Item {
                text,
                detail,
                action,
            } => (text, detail, action),
        };
        let task = match action {
            Some(Action::Run(run)) => Some(TaskKey {
                panel: self.source.key(),
                run: run.clone(),
            }),
            _ => None,
        };
        let running =
            (task.as_ref()).is_some_and(|key| self.tasks.read(cx).find_running(key).is_some());
        let hover = palette.hover;
        let icon = match running {
            true => Icon::new(IconName::Square).text_color(palette.danger),
            false => Icon::new(IconName::Play).text_color(palette.fg_subtle),
        };
        div()
            .w_full()
            .h(px(ITEM_HEIGHT))
            .px(px(6.0))
            .child(
                h_flex()
                    .id(("plugin-row", index))
                    .size_full()
                    .pl(px(24.0))
                    .pr(px(8.0))
                    .gap(px(8.0))
                    .items_center()
                    .rounded(px(6.0))
                    .when(running, |row| row.bg(palette.accent_subtle))
                    .child(
                        div()
                            .flex_none()
                            .max_w(relative(0.6))
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(palette.fg)
                            .child(text.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_size(px(11.0))
                            .text_color(palette.fg_subtle)
                            .child(detail.clone()),
                    )
                    .when(task.is_some(), |row| {
                        row.child(icon.flex_none().size(px(13.0)))
                    })
                    .when_some(action.clone(), |row, action| {
                        row.cursor_pointer()
                            .when(!running, |row| row.hover(move |row| row.bg(hover)))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.act(action.clone(), window, cx)
                            }))
                    }),
            )
            .into_any_element()
    }

    /// What there is instead of rows.
    fn render_empty(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.session.read(cx);
        let empty = match session.content(&self.source.manifest.id)? {
            Ok(content) if !content.rows.is_empty() => return None,
            Ok(content) => content.empty.clone()?,
            Err(error) => Empty {
                icon: Some(PluginIcon::Warning),
                title: t!("plugins.panel.stopped", name = self.source.plugin.name).into(),
                text: error.to_string(),
                retry: true,
            },
        };
        let palette = cx.palette();
        let color = match empty.icon {
            Some(PluginIcon::Warning) => palette.warning,
            _ => palette.fg_subtle,
        };
        let state = EmptyState::new(empty.title)
            .description(empty.text)
            .map(|state| match empty.icon {
                Some(icon) => state.icon(Icon::new(plugin_icon(icon)).text_color(color)),
                None => state,
            })
            .when(empty.retry, |state| {
                state.action(
                    SecondaryButton::new("plugin-retry", t!("plugins.panel.retry"))
                        .on_click(cx.listener(|view, _, _, cx| view.refresh(cx))),
                )
            });
        Some(
            div()
                .size_full()
                .px(px(16.0))
                .child(state)
                .into_any_element(),
        )
    }
}

impl Render for PluginPanelView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.palette();
        let empty = self.render_empty(cx);
        let header = h_flex()
            .h(px(EXPLORER_HEADER_HEIGHT))
            .flex_none()
            .px_3()
            .items_center()
            .justify_between()
            .child(SectionLabel::new(self.source.manifest.title.clone()))
            .child(
                IconButton::new("plugin-refresh", IconName::RefreshCw)
                    .icon_size(HEADER_ICON_SIZE)
                    .box_size(HEADER_BUTTON_SIZE)
                    .tooltip(t!("plugins.panel.refresh"))
                    .on_click(cx.listener(|view, _, _, cx| view.refresh(cx))),
            );
        let body = match empty {
            Some(empty) => div().flex_1().min_h_0().child(empty),
            None => div()
                .relative()
                .flex_1()
                .min_h_0()
                .child(
                    v_virtual_list(
                        cx.entity(),
                        "plugin-rows",
                        self.sizes.clone(),
                        |view, range, _, cx| view.render_rows(range, cx),
                    )
                    .size_full()
                    .track_scroll(&self.scroll),
                )
                .child(scrollbar_overlay(
                    &self.scroll,
                    ScrollbarAxis::Vertical,
                    "plugin-scrollbar",
                    &palette,
                )),
        };
        v_flex()
            .size_full()
            .bg(palette.chrome)
            .child(header)
            .child(body)
    }
}

impl AppView {
    /// The view of the panel `index` of the plugins, if it has been shown.
    pub(crate) fn plugin_panel(&self, index: usize) -> Option<&Entity<PluginPanelView>> {
        self.plugin_panels.get(index)?.view.as_ref()
    }

    /// Makes the shown panel load and watch, and the others rest. After any change of the side
    /// panel.
    pub(crate) fn update_plugin_panels(&mut self, cx: &mut Context<Self>) {
        let shown = match (self.explorer_visible, self.side_panel) {
            (true, SidePanel::Plugin(index)) => Some(index),
            _ => None,
        };
        let root = self.open_folder().cloned();
        let app = cx.weak_entity();
        let tasks = self.tasks.clone();
        let excludes = self.settings.explorer_exclude.clone();
        for (index, slot) in self.plugin_panels.iter_mut().enumerate() {
            if shown != Some(index) {
                if let Some(session) = self.plugin_sessions.get(slot.source.plugin.id()) {
                    session.update(cx, |session, _| session.hide(&slot.source.manifest.id));
                }
                continue;
            }
            let Some(root) = root.clone() else { continue };
            let source = slot.source.clone();
            let session = match self.plugin_sessions.entry(source.plugin.id().clone()) {
                Entry::Occupied(entry) => entry.get().clone(),
                Entry::Vacant(entry) => {
                    let (plugin, excludes) = (source.plugin.clone(), excludes.clone());
                    let session = cx.new(|_| PluginSession::new(plugin, root, excludes));
                    entry.insert(session).clone()
                }
            };
            let panel = source.manifest.id.clone();
            slot.view.get_or_insert_with(|| {
                let (session, tasks, app) = (session.clone(), tasks.clone(), app.clone());
                cx.new(|cx| PluginPanelView::new(source, session, tasks, app, cx))
            });
            session.update(cx, |session, cx| session.show(&panel, cx));
        }
    }

    /// Forgets the views and the talks of the folder before.
    pub(crate) fn drop_plugin_panels(&mut self) {
        self.plugin_sessions.clear();
        for slot in &mut self.plugin_panels {
            slot.view = None;
        }
    }

    /// Makes the panels again: the language of ted or the folders left out have changed.
    pub(crate) fn reload_plugin_panels(&mut self, cx: &mut Context<Self>) {
        self.drop_plugin_panels();
        self.update_plugin_panels(cx);
    }

    /// Shows or hides the panel named `key` ([`PluginPanel::key`]).
    pub(crate) fn toggle_plugin_panel(&mut self, key: &str, cx: &mut Context<Self>) {
        let index = (self.plugin_panels.iter()).position(|slot| slot.source.key() == key);
        if let Some(index) = index {
            self.toggle_side_panel(SidePanel::Plugin(index), cx);
        }
    }
}
