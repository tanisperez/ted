//! A side panel of a plugin (#226). The plugin says what it has, and ted paints it and does what a
//! click says. What it shows comes from its session (`plugin_session.rs`), its controls are in
//! `plugin_controls.rs` and its rows in `plugin_rows.rs`.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_plugins::{Action, Empty, Icon as PluginIcon, PanelContent, PluginClient, PluginPanel};
use telaio_ui::components::{EmptyState, IconButton, SecondaryButton, SectionLabel};

use super::explorer::{HEADER_BUTTON_SIZE, HEADER_ICON_SIZE};
use super::plugin_controls::Field;
use super::plugin_session::{PluginSession, SessionEvent};
use super::root::{AppView, SidePanel};
use super::tasks::{TaskKey, Tasks};
use crate::actions::RunPluginCommand;
use crate::theme::PaletteExt;
use crate::theme::metrics::EXPLORER_HEADER_HEIGHT;

/// A panel of an installed plugin, and its view once it has been shown in the open folder.
pub(crate) struct PanelSlot {
    pub source: PluginPanel,
    pub view: Option<Entity<PluginPanelView>>,
}

/// An icon of the plugins as ted paints it: one of Lucide or ted's own drawing.
#[derive(Clone, Copy)]
pub(crate) enum PanelIcon {
    Lucide(IconName),
    Maven,
}

impl From<PanelIcon> for Icon {
    fn from(icon: PanelIcon) -> Self {
        match icon {
            PanelIcon::Lucide(name) => Icon::new(name),
            PanelIcon::Maven => Icon::default().data(include_bytes!("../../assets/maven.svg")),
        }
    }
}

impl From<IconName> for PanelIcon {
    fn from(name: IconName) -> Self {
        PanelIcon::Lucide(name)
    }
}

/// The icon of ted for one of the plugins'.
pub(crate) fn plugin_icon(icon: PluginIcon) -> PanelIcon {
    PanelIcon::Lucide(match icon {
        PluginIcon::Maven => return PanelIcon::Maven,
        PluginIcon::Book => IconName::Book,
        PluginIcon::Bug => IconName::Bug,
        PluginIcon::Calendar => IconName::Calendar,
        PluginIcon::Check => IconName::Check,
        PluginIcon::ChevronsDownUp => IconName::ChevronsDownUp,
        PluginIcon::Clock => IconName::Clock,
        PluginIcon::Cloud => IconName::Cloud,
        PluginIcon::CloudOff => IconName::CloudOff,
        PluginIcon::Code => IconName::Code,
        PluginIcon::Cog => IconName::Cog,
        PluginIcon::Copy => IconName::Copy,
        PluginIcon::Database => IconName::Database,
        PluginIcon::Download => IconName::Download,
        PluginIcon::Edit => IconName::Pencil,
        PluginIcon::External => IconName::ExternalLink,
        PluginIcon::File => IconName::File,
        PluginIcon::FlaskConicalOff => IconName::FlaskConicalOff,
        PluginIcon::Folder => IconName::Folder,
        PluginIcon::FolderCog => IconName::FolderCog,
        PluginIcon::Globe => IconName::Globe,
        PluginIcon::Info => IconName::Info,
        PluginIcon::Key => IconName::KeyRound,
        PluginIcon::Library => IconName::Library,
        PluginIcon::List => IconName::List,
        PluginIcon::Lock => IconName::Lock,
        PluginIcon::Mail => IconName::Mail,
        PluginIcon::Minus => IconName::Minus,
        PluginIcon::Package => IconName::Package,
        PluginIcon::Play => IconName::Play,
        PluginIcon::Plug => IconName::Plug,
        PluginIcon::Plus => IconName::Plus,
        PluginIcon::Refresh => IconName::RefreshCw,
        PluginIcon::Search => IconName::Search,
        PluginIcon::Send => IconName::Send,
        PluginIcon::Server => IconName::Server,
        PluginIcon::Settings => IconName::Settings,
        PluginIcon::SquareTerminal => IconName::SquareTerminal,
        PluginIcon::Star => IconName::Star,
        PluginIcon::Stop => IconName::Square,
        PluginIcon::Tag => IconName::Tag,
        PluginIcon::Terminal => IconName::Terminal,
        PluginIcon::Trash => IconName::Trash,
        PluginIcon::Upload => IconName::Upload,
        PluginIcon::User => IconName::User,
        PluginIcon::Warning => IconName::CircleAlert,
    })
}

pub(crate) struct PluginPanelView {
    pub(super) source: PluginPanel,
    pub(super) session: Entity<PluginSession>,
    pub(super) tasks: Entity<Tasks>,
    /// Who runs the programs and opens the files.
    app: WeakEntity<AppView>,
    pub(super) focus_handle: FocusHandle,
    pub(super) content: Option<Rc<PanelContent>>,
    /// Its controls, by their id.
    pub(super) fields: HashMap<String, Field>,
    /// The field being written, until the plugin is told.
    pub(super) typing: Option<(String, Task<()>)>,
    /// A command has shown it: its first field takes the focus once it is there.
    pub(super) wants_focus: bool,
    /// The number of the last event of this panel.
    pub(super) last_event: u64,
    /// The rows the user has opened or closed, by their key.
    pub(super) folds: HashMap<String, bool>,
    /// The rows that are not under a closed one, by their index, and their sizes.
    pub(super) visible: Vec<usize>,
    pub(super) sizes: Rc<Vec<gpui_kit::Size<Pixels>>>,
    pub(super) is_tree: bool,
    pub(super) has_headings: bool,
    /// The row the keys act on, the one under the pointer and the one with its menu open, by
    /// their place in the panel.
    pub(super) cursor: Option<usize>,
    pub(super) hovered: Option<usize>,
    pub(super) pinned: Option<usize>,
    pub(super) scroll: VirtualListScrollHandle,
    /// The width a drawing has, once it has been painted, and whether the button is down on it.
    pub(super) drawing_width: Rc<Cell<f32>>,
    pub(super) drawing_pressed: bool,
    /// The one of a table and of a long list.
    pub(super) long_scroll: UniformListScrollHandle,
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
            focus_handle: cx.focus_handle(),
            content: None,
            fields: HashMap::new(),
            typing: None,
            wants_focus: false,
            last_event: 0,
            folds: HashMap::new(),
            visible: Vec::new(),
            sizes: Rc::default(),
            is_tree: false,
            has_headings: false,
            cursor: None,
            hovered: None,
            pinned: None,
            scroll: VirtualListScrollHandle::new(),
            drawing_width: Rc::default(),
            drawing_pressed: false,
            long_scroll: UniformListScrollHandle::new(),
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
            self.change_rows(|view| view.content = content);
            // A form has come, and what is after it are other rows.
            self.cursor = self.cursor.filter(|_| self.row_count() > 0);
        }
        cx.notify();
    }

    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        self.session.update(cx, |session, cx| session.refresh(cx));
    }

    /// Does what a click on a row says.
    pub(super) fn act(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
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
                let Some(path) = self.session.read(cx).root().map(|root| root.join(path)) else {
                    return;
                };
                // A folder would open in place of this one.
                if path.is_dir() {
                    return;
                }
                let place = line.map(|line| (line.saturating_sub(1), 0));
                let _ = self
                    .app
                    .update(cx, |app, cx| app.open_at(path, place, window, cx));
            }
            Action::Link { url } => cx.open_url(&url),
            Action::Copy { text } => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Action::Event { id, value } => self.tell(id, value, cx),
            Action::Command { id, value } => {
                let command = RunPluginCommand {
                    command: format!("{}/{id}", self.source.plugin.id()).into(),
                    value: value.into(),
                };
                let _ = self
                    .app
                    .update(cx, |app, cx| app.run_plugin_command(&command, cx));
            }
        }
    }

    /// What there is instead of rows.
    fn render_empty(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let session = self.session.read(cx);
        let empty = match session.content(&self.source.manifest.id)? {
            Ok(content) if content.has_rows() => return None,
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_controls(window, cx);
        self.take_focus(window, cx);
        let palette = cx.palette();
        let stopped = self.session.read(cx).content(&self.source.manifest.id);
        let stopped = matches!(stopped, Some(Err(_)));
        let empty = self.render_empty(cx);
        let controls = self
            .render_controls(&palette, window, cx)
            .filter(|_| !stopped);
        let has_rows = (self.content.as_ref()).is_some_and(|content| content.has_rows());
        // A form, with nothing under it.
        let only_controls = controls.is_some() && empty.is_none() && !has_rows;
        let controls = controls.map(|controls| match only_controls {
            true => controls.flex_1().min_h_0(),
            false => controls
                .flex_none()
                .max_h(relative(0.6))
                .border_b_1()
                .border_color(palette.border),
        });
        let header = h_flex()
            .h(px(EXPLORER_HEADER_HEIGHT))
            .flex_none()
            .px_3()
            .items_center()
            .justify_between()
            .child(SectionLabel::new(self.source.manifest.title.clone()))
            // A bar may have its own.
            .when(!self.bar_refreshes(), |header| {
                header.child(
                    IconButton::new("plugin-refresh", IconName::RefreshCw)
                        .icon_size(HEADER_ICON_SIZE)
                        .box_size(HEADER_BUTTON_SIZE)
                        .tooltip(t!("plugins.panel.refresh"))
                        .on_click(cx.listener(|view, _, _, cx| view.refresh(cx))),
                )
            });
        let bar = self.render_bar(&palette, cx).filter(|_| !stopped);
        let body = match empty {
            Some(empty) => empty,
            None => self.render_body(&palette, cx),
        };
        v_flex()
            .size_full()
            .bg(palette.chrome)
            .child(header)
            .children(bar)
            .children(controls)
            .when(!only_controls, |panel| {
                panel.child(
                    div()
                        .id("plugin-body")
                        .flex_1()
                        .min_h_0()
                        .track_focus(&self.focus_handle)
                        .on_key_down(cx.listener(Self::key_down))
                        .child(body),
                )
            })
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
        let app = cx.weak_entity();
        let tasks = self.tasks.clone();
        for index in 0..self.plugin_panels.len() {
            let source = self.plugin_panels[index].source.clone();
            if shown != Some(index) || self.open_folder().is_none() {
                if let Some(session) = self.plugin_sessions.get(source.plugin.id()) {
                    session.update(cx, |session, cx| session.hide(&source.manifest.id, cx));
                }
                continue;
            }
            let session = self.plugin_session(&source.plugin, cx);
            let panel = source.manifest.id.clone();
            self.plugin_panels[index].view.get_or_insert_with(|| {
                let (session, tasks, app) = (session.clone(), tasks.clone(), app.clone());
                cx.new(|cx| PluginPanelView::new(source, session, tasks, app, cx))
            });
            session.update(cx, |session, cx| session.show(&panel, cx));
        }
        self.update_plugin_gutters(cx);
    }

    /// The talk with `plugin` in the open folder, or with the file alone.
    pub(super) fn plugin_session(
        &mut self,
        plugin: &PluginClient,
        cx: &mut Context<Self>,
    ) -> Entity<PluginSession> {
        if let Some(session) = self.plugin_sessions.get(plugin.id()) {
            return session.clone();
        }
        let root = self.open_folder().cloned();
        let excludes = self.settings.explorer_exclude.clone();
        let (client, active) = (plugin.clone(), self.window_active);
        let waits = self.read_secrets(plugin.id(), cx);
        let session = cx.new(|_| PluginSession::new(client, root, excludes, active, waits));
        // Settings shows whether it has stopped.
        cx.observe(&session, |view, _, cx| {
            view.show_plugin_gutters(cx);
            cx.notify();
        })
        .detach();
        let id = plugin.id().clone();
        cx.subscribe(&session, move |view, _, event, cx| match event {
            SessionEvent::Notice(notice) => view.show_notice(notice.clone(), cx),
            SessionEvent::ShowPanel(panel) => view.show_plugin_panel(&format!("{id}/{panel}"), cx),
            SessionEvent::Run { from, run } => {
                let key = TaskKey {
                    panel: format!("{id}/{from}"),
                    run: run.clone(),
                };
                let (window, view) = (view.window, cx.weak_entity());
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        view.update(cx, |view, cx| view.run_or_show(key, window, cx))
                    });
                });
            }
        })
        .detach();
        self.plugin_sessions
            .insert(plugin.id().clone(), session.clone());
        session
    }

    /// Shows the panel named `key` for a command, and its first field takes the focus.
    pub(super) fn show_plugin_panel(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(index) = (self.plugin_panels.iter()).position(|slot| slot.source.key() == key)
        else {
            return;
        };
        if !self.explorer_visible || self.side_panel != SidePanel::Plugin(index) {
            self.toggle_side_panel(SidePanel::Plugin(index), cx);
        }
        if let Some(view) = self.plugin_panel(index).cloned() {
            view.update(cx, |view, cx| {
                view.wants_focus = true;
                cx.notify();
            });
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
