//! A side panel of a plugin (#226). The plugin says which rows it has and ted paints them. It is
//! asked, in the background, when the panel opens and when the files it reads change. A panel
//! that is not shown watches nothing.
//!
//! A panel may ask its servers for something (#242). ted makes each request and gives the plugin
//! the response, which makes the panel again. The requests go on while the panel is hidden, and
//! end with the folder.

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::scroll::ScrollbarAxis;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_plugins::{
    Empty, Folder, Icon as PluginIcon, PanelAnswer, PanelContent, PanelError, PluginPanel, Request,
    Requests, Row,
};
use ted_tasks::{find_program, forget_search_path, search_path};
use ted_workspace::{FolderWatcher, NamedFiles};
use telaio_ui::components::{EmptyState, IconButton, SecondaryButton, SectionLabel};

use super::explorer::{HEADER_BUTTON_SIZE, HEADER_ICON_SIZE};
use super::root::{AppView, SidePanel};
use super::scrollbars::scrollbar_overlay;
use super::tasks::{TaskKey, Tasks};
use crate::state::launch::display_name;
use crate::theme::metrics::EXPLORER_HEADER_HEIGHT;
use crate::theme::{Palette, PaletteExt};

const HEADING_HEIGHT: f32 = 28.0;
/// Over each heading but the first.
const HEADING_GAP: f32 = 6.0;
const ITEM_HEIGHT: f32 = 26.0;
/// How long the files have to stay still before they are read again.
const CHANGES_PAUSE: Duration = Duration::from_millis(200);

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

/// What the panel shows, and what it was made from.
struct Loaded {
    files: NamedFiles,
    folder: Folder,
    content: Rc<Result<PanelContent, PanelError>>,
}

pub(crate) struct PluginPanelView {
    source: PluginPanel,
    root: PathBuf,
    excludes: Vec<String>,
    tasks: Entity<Tasks>,
    /// Who runs the programs.
    app: WeakEntity<AppView>,
    loaded: Option<Loaded>,
    /// The turn of what it shows ([`PanelAnswer::turn`]).
    turn: u64,
    /// What came from the servers is old, until the plugin is told.
    old: bool,
    requests: Requests,
    /// The ones being made, by their id.
    fetching: HashMap<String, Task<()>>,
    /// The heights of the rows.
    sizes: Rc<Vec<gpui_kit::Size<Pixels>>>,
    /// Asking the plugin. A new one drops the one before.
    loading: Option<Task<()>>,
    /// The watcher of the folders with files of the plugin, while the panel is shown.
    watching: Option<(FolderWatcher, Task<()>)>,
    scroll: VirtualListScrollHandle,
}

impl PluginPanelView {
    fn new(
        source: PluginPanel,
        root: PathBuf,
        excludes: Vec<String>,
        tasks: Entity<Tasks>,
        app: WeakEntity<AppView>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&tasks, |_, _, cx| cx.notify()).detach();
        Self {
            source,
            root,
            excludes,
            tasks,
            app,
            loaded: None,
            turn: 0,
            old: true,
            requests: Requests::default(),
            fetching: HashMap::new(),
            sizes: Rc::default(),
            loading: None,
            watching: None,
            scroll: VirtualListScrollHandle::new(),
        }
    }

    /// The panel shows now: looks for its files in the whole folder. What it had stays meanwhile.
    fn shown(&mut self, cx: &mut Context<Self>) {
        self.load(None, cx);
    }

    /// The panel does not show any more.
    fn hidden(&mut self) {
        self.loading = None;
        self.watching = None;
    }

    /// The refresh button: also looks for the programs again, and starts a plugin that stopped.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        forget_search_path();
        if let Some(loaded) = &self.loaded
            && loaded.content.is_err()
        {
            self.source.restart();
            self.loaded = None;
            // Of the one that stopped.
            self.requests = Requests::default();
            self.fetching.clear();
        }
        self.old = true;
        self.load(None, cx);
    }

    /// Reads the files, `known` or found again, and asks the plugin if anything has changed.
    fn load(&mut self, known: Option<NamedFiles>, cx: &mut Context<Self>) {
        self.requests.restart();
        let old = self.old;
        let source = self.source.clone();
        let (root, excludes) = (self.root.clone(), self.excludes.clone());
        let last = (self.loaded.as_ref())
            .filter(|loaded| loaded.content.is_ok())
            .map(|loaded| loaded.folder.clone());
        let wait = known.is_some();
        let language = rust_i18n::locale().to_string();
        self.loading = Some(cx.spawn(async move |this, cx| {
            if wait {
                cx.background_executor().timer(CHANGES_PAUSE).await;
            }
            let load = cx.background_spawn(async move {
                let permissions = &source.permissions;
                let files =
                    known.unwrap_or_else(|| NamedFiles::find(&root, &excludes, &permissions.read));
                let programs = match permissions.run.is_empty() {
                    true => Vec::new(),
                    false => {
                        let path = search_path();
                        (permissions.run.iter())
                            .filter(|program| find_program(program, &path).is_some())
                            .cloned()
                            .collect()
                    }
                };
                let folder = Folder {
                    name: display_name(&root),
                    language,
                    programs,
                    files: files.read(),
                };
                let answer =
                    (old || last.as_ref() != Some(&folder)).then(|| source.describe(&folder, old));
                (files, folder, answer)
            });
            let (files, folder, answer) = load.await;
            let _ = this.update(cx, |view, cx| {
                view.watch(&files, cx);
                if let Some(answer) = answer {
                    view.old = false;
                    let content = match &view.loaded {
                        Some(loaded) => loaded.content.clone(),
                        None => Rc::new(Ok(PanelContent::default())),
                    };
                    view.loaded = Some(Loaded {
                        files,
                        folder,
                        content,
                    });
                    view.show_answer(answer, cx);
                }
            });
        }));
    }

    /// Shows what the plugin answered, unless it already shows something later, and makes the
    /// requests it has.
    fn show_answer(&mut self, answer: PanelAnswer, cx: &mut Context<Self>) {
        let PanelAnswer { turn, mut content } = answer;
        let Some(loaded) = self.loaded.as_mut().filter(|_| turn > self.turn) else {
            return;
        };
        self.turn = turn;
        if let Ok(shown) = &mut content
            && !self.requests.add(std::mem::take(&mut shown.requests))
        {
            content = Err(PanelError::Answer("it never stops making requests".into()));
        }
        let rows = content.as_ref().map_or(&[][..], |content| &content.rows);
        let height = |(index, row): (usize, &Row)| match row {
            Row::Heading { .. } if index == 0 => HEADING_HEIGHT,
            Row::Heading { .. } => HEADING_HEIGHT + HEADING_GAP,
            Row::Item { .. } => ITEM_HEIGHT,
        };
        let sizes = (rows.iter().enumerate()).map(|row| size(px(0.0), px(height(row))));
        self.sizes = Rc::new(sizes.collect());
        loaded.content = Rc::new(content);
        self.fetch(cx);
        cx.notify();
    }

    /// Makes the requests that can start now.
    fn fetch(&mut self, cx: &mut Context<Self>) {
        while let Some(request) = self.requests.start_next() {
            let Request { id, .. } = request.clone();
            let source = self.source.clone();
            let response = source.send(request);
            let name = id.clone();
            let task = cx.spawn(async move |this, cx| {
                let Ok(response) = response.recv().await else {
                    return;
                };
                let answer = cx.background_spawn({
                    let id = id.clone();
                    async move { source.respond(&id, &response) }
                });
                let answer = answer.await;
                let _ = this.update(cx, |view, cx| {
                    // This task: it ends here by itself.
                    if let Some(task) = view.fetching.remove(&id) {
                        task.detach();
                    }
                    view.requests.finished(&id);
                    view.show_answer(answer, cx);
                    view.fetch(cx);
                });
            });
            self.fetching.insert(name, task);
        }
    }

    /// Watches the folders of `files`, instead of the ones before.
    fn watch(&mut self, files: &NamedFiles, cx: &mut Context<Self>) {
        let same = (self.loaded.as_ref()).is_some_and(|loaded| loaded.files == *files);
        if same && self.watching.is_some() {
            return;
        }
        let (mut watcher, changes) = match FolderWatcher::new() {
            Ok(watcher) => watcher,
            Err(error) => {
                log::warn!("the panel is not live: {error}");
                return;
            }
        };
        for dir in files.dirs() {
            watcher.watch(&dir);
        }
        let files = files.clone();
        let follow = cx.spawn(async move |this, cx| {
            while changes.recv().await.is_ok() {
                let files = files.clone();
                if this
                    .update(cx, |view, cx| view.load(Some(files), cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        self.watching = Some((watcher, follow));
    }

    fn render_rows(
        &self,
        range: std::ops::Range<usize>,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let palette = cx.palette();
        let Some(content) = self.loaded.as_ref().map(|loaded| loaded.content.clone()) else {
            return Vec::new();
        };
        let Ok(content) = content.as_ref() else {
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
        let (text, detail, run) = match row {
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
            Row::Item { text, detail, run } => (text, detail, run),
        };
        let key = run.clone().map(|run| TaskKey {
            panel: self.source.key(),
            run,
        });
        let running =
            (key.as_ref()).is_some_and(|key| self.tasks.read(cx).find_running(key).is_some());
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
                    .when_some(key, |row, key| {
                        let app = self.app.clone();
                        row.cursor_pointer()
                            .when(!running, |row| row.hover(move |row| row.bg(hover)))
                            .child(icon.flex_none().size(px(13.0)))
                            .on_click(move |_, window, cx| {
                                let _ = app
                                    .update(cx, |app, cx| app.toggle_task(key.clone(), window, cx));
                            })
                    }),
            )
            .into_any_element()
    }

    /// What there is instead of rows.
    fn render_empty(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let empty = match self.loaded.as_ref()?.content.as_ref() {
            Ok(content) if !content.rows.is_empty() => return None,
            Ok(content) => content.empty.clone()?,
            Err(error) => Empty {
                icon: Some(PluginIcon::Warning),
                title: t!("plugins.panel.stopped", name = self.source.name).into(),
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
                if let Some(view) = &slot.view {
                    view.update(cx, |view, _| view.hidden());
                }
                continue;
            }
            let Some(root) = root.clone() else { continue };
            let view = slot.view.get_or_insert_with(|| {
                let source = slot.source.clone();
                let (tasks, app) = (tasks.clone(), app.clone());
                let excludes = excludes.clone();
                cx.new(|cx| PluginPanelView::new(source, root, excludes, tasks, app, cx))
            });
            view.update(cx, |view, cx| view.shown(cx));
        }
    }

    /// Forgets the views of the folder before.
    pub(crate) fn drop_plugin_panels(&mut self) {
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
