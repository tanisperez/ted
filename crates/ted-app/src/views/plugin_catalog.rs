//! The catalog in the Plugins page of Settings (#232): what can be installed, with a search, and the
//! newer versions of what is installed. It is only read when the user looks at the page.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::dialog::Confirm;
use gpui_kit::component::input::InputState;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_plugins::{CatalogPlugin, DownloadError, PluginId, Release, Version, catalog};
use telaio_ui::components::{EmptyState, PrimaryButton, SecondaryButton, text_field};

use super::choice::{Choice, ChoiceStyle, Question, ask_question};
use super::plugin_install::{
    install, install_problem, manifest_problem, package_problem, permission_details, ted_version,
};
use super::plugins_page::{card, card_texts, icon_of, not_compatible_pill, permission_pills};
use super::root::AppView;
use crate::theme::Palette;

/// How long what was read of the catalog is good for.
const FRESH: Duration = Duration::from_secs(10 * 60);

/// The catalog of this window.
#[derive(Default)]
pub(crate) struct Catalog {
    /// Whether the page shows it, in place of what is installed.
    pub showing: bool,
    plugins: Vec<CatalogPlugin>,
    /// When `plugins` was read, if it has been.
    read_at: Option<Instant>,
    reading: bool,
    /// The last time it could not be read.
    failed: bool,
    search: Option<Entity<InputState>>,
    work: HashMap<PluginId, Work>,
    /// What to install when the catalog has been read, and from which window.
    wanted: Option<(PluginId, AnyWindowHandle)>,
}

/// What happens with a plugin of the catalog.
enum Work {
    Installing,
    /// Why it was not installed, for the user.
    Failed(String),
}

impl Catalog {
    fn release(&self, id: &PluginId) -> Option<&Release> {
        let plugin = self.plugins.iter().find(|plugin| plugin.id == *id)?;
        plugin.offer.as_ref().ok()
    }

    /// The version of the catalog newer than `installed`.
    fn update(&self, id: &PluginId, installed: &Version) -> Option<&Version> {
        Some(&self.release(id)?.manifest.version).filter(|version| *version > installed)
    }

    /// Why the last try with the plugin `id` failed.
    pub fn problem(&self, id: &PluginId) -> Option<&str> {
        match self.work.get(id)? {
            Work::Installing => None,
            Work::Failed(problem) => Some(problem),
        }
    }

    pub fn is_installing(&self, id: &PluginId) -> bool {
        matches!(self.work.get(id), Some(Work::Installing))
            || (self.wanted.as_ref()).is_some_and(|(wanted, _)| wanted == id)
    }

    pub fn forget(&mut self, id: &PluginId) {
        self.work.remove(id);
    }

    /// Back to what is installed, without the problems of before.
    pub fn close(&mut self) {
        self.showing = false;
        (self.work).retain(|_, work| matches!(work, Work::Installing));
    }
}

impl AppView {
    /// Shows the catalog, or what is installed.
    pub(super) fn show_catalog(&mut self, show: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.plugins.catalog.showing = show;
        self.settings_scroll.set_offset(Point::default());
        if show {
            self.read_catalog(false, cx);
            let search = self.plugins.catalog.search.get_or_insert_with(|| {
                let search = cx.new(|cx| {
                    InputState::new(window, cx).placeholder(t!("plugins.catalog.search"))
                });
                cx.observe(&search, |_, _, cx| cx.notify()).detach();
                search
            });
            search
                .clone()
                .update(cx, |search, cx| search.focus(window, cx));
        }
        cx.notify();
    }

    /// Looks for newer versions of what is installed, unless the user does not want ted to look for
    /// updates.
    pub(super) fn look_for_plugin_updates(&mut self, cx: &mut Context<Self>) {
        if self.settings.check_updates && !self.plugins.installed.is_empty() {
            self.read_catalog(false, cx);
        }
    }

    /// Reads the catalog, if it was not read a moment ago or `again`.
    fn read_catalog(&mut self, again: bool, cx: &mut Context<Self>) {
        let catalog_state = &mut self.plugins.catalog;
        let fresh = (catalog_state.read_at).is_some_and(|read_at| read_at.elapsed() < FRESH);
        if catalog_state.reading || (fresh && !again) {
            return;
        }
        let Some(ted) = ted_version() else { return };
        catalog_state.reading = true;
        let answer = catalog(ted);
        cx.spawn(async move |this, cx| {
            let answer = answer.recv().await;
            let wanted = this.update(cx, |view, cx| {
                let catalog = &mut view.plugins.catalog;
                catalog.reading = false;
                match answer {
                    Ok(Ok(plugins)) => {
                        log::info!("the catalog has {} plugins", plugins.len());
                        catalog.plugins = plugins;
                        catalog.read_at = Some(Instant::now());
                        catalog.failed = false;
                    }
                    Ok(Err(error)) => {
                        log::warn!("the catalog of plugins: {error}");
                        catalog.failed = true;
                    }
                    Err(_) => catalog.failed = true,
                }
                cx.notify();
                catalog.wanted.take()
            });
            if let Ok(Some((id, window))) = wanted {
                let _ = window.update(cx, |_, window, cx| {
                    this.update(cx, |view, cx| view.install_wanted(&id, window, cx))
                });
            }
        })
        .detach();
        cx.notify();
    }

    /// Installs the plugin `id` from out of Settings, reading the catalog first if it has to.
    pub(super) fn install_by_id(
        &mut self,
        id: &PluginId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.plugins.catalog.work.remove(id);
        self.read_catalog(false, cx);
        match self.plugins.catalog.reading {
            true => {
                self.plugins.catalog.wanted = Some((id.clone(), window.window_handle()));
                cx.notify();
            }
            false => self.install_wanted(id, window, cx),
        }
    }

    fn install_wanted(&mut self, id: &PluginId, window: &mut Window, cx: &mut Context<Self>) {
        let catalog = &mut self.plugins.catalog;
        if catalog.release(id).is_some() {
            return self.install_from_catalog(id, window, cx);
        }
        let problem = match catalog.failed {
            true => t!("plugins.catalog.no_download"),
            false => t!("plugins.catalog.missing"),
        };
        let failed = Work::Failed(problem.into_owned());
        catalog.work.insert(id.clone(), failed);
        cx.notify();
    }

    /// Installs the plugin `id` of the catalog, or its newer version. It asks first, unless the
    /// newer one may do nothing the user has not accepted already.
    fn install_from_catalog(&mut self, id: &PluginId, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.plugins.catalog.work.get(id), Some(Work::Installing)) {
            return;
        }
        let Some(release) = self.plugins.catalog.release(id).cloned() else {
            return;
        };
        let manifest = release.manifest.translated(&rust_i18n::locale());
        let installed = (self.plugins.find(id)).and_then(|plugin| plugin.manifest.as_ref().ok());
        let details = permission_details(&manifest, installed);
        let (title, keep, accept) = match installed {
            None => (
                t!("plugins.install.title", name = manifest.name),
                t!("common.cancel"),
                t!("plugins.install.accept"),
            ),
            Some(_) if details.is_empty() => return self.download_plugin(release, cx),
            Some(before) => {
                let (name, version) = (&manifest.name, &manifest.version);
                (
                    match details.len() {
                        1 => t!("plugins.update.asks_one", name = name, version = version),
                        _ => t!("plugins.update.asks_more", name = name, version = version),
                    },
                    t!("plugins.install.keep", version = before.version),
                    t!("plugins.update.accept"),
                )
            }
        };
        let question = Question {
            title: title.into(),
            details,
            ..Question::default()
        };
        let choices = vec![
            Choice::new(keep, ChoiceStyle::Secondary),
            Choice::new(accept, ChoiceStyle::Primary),
        ];
        let answer = ask_question(window, cx, question, choices);
        cx.spawn(async move |this, cx| {
            if answer.recv().await == Ok(1) {
                let _ = this.update(cx, |view, cx| view.download_plugin(release, cx));
            }
        })
        .detach();
    }

    fn download_plugin(&mut self, release: Release, cx: &mut Context<Self>) {
        let (Some(ted), Some(host)) = (ted_version(), self.plugins.host()) else {
            return;
        };
        let id = release.manifest.id.clone();
        let work = &mut self.plugins.catalog.work;
        work.insert(id.clone(), Work::Installing);
        let package = release.download(ted);
        cx.spawn(async move |this, cx| {
            let done = match package.recv().await {
                Ok(Ok(package)) => {
                    let installed = cx.update(|cx| install(package, host, cx)).await;
                    installed.map_err(|error| install_problem(&error))
                }
                Ok(Err(error)) => {
                    log::warn!("the plugin {id} was not downloaded: {error}");
                    Err(match error {
                        DownloadError::Connection(_) => {
                            t!("plugins.catalog.no_download").into_owned()
                        }
                        DownloadError::Different => t!("plugins.catalog.different").into_owned(),
                        DownloadError::Package(error) => package_problem(&error),
                    })
                }
                Err(_) => Err(t!("plugins.catalog.no_download").into_owned()),
            };
            let _ = this.update(cx, |view, cx| {
                match done {
                    Ok(installed) => {
                        view.plugins.catalog.work.remove(&id);
                        view.plugin_installed(installed, cx);
                    }
                    Err(problem) => {
                        let work = &mut view.plugins.catalog.work;
                        work.insert(id, Work::Failed(problem));
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

/// The button that installs the plugin `id` of the catalog, or its newer version. `None` when what
/// is installed is the newest.
pub(super) fn catalog_button(
    weak: &WeakEntity<AppView>,
    view: &AppView,
    id: &PluginId,
) -> Option<AnyElement> {
    let catalog = &view.plugins.catalog;
    let button = SharedString::from(format!("plugin-get-{id}"));
    let weak = weak.clone();
    let get = {
        let id = id.clone();
        move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |view, cx| view.install_from_catalog(&id, window, cx));
        }
    };
    match catalog.work.get(id) {
        Some(Work::Installing) => {
            let button = SecondaryButton::new(button, t!("plugins.catalog.installing"));
            return Some(button.disabled(true).into_any_element());
        }
        Some(Work::Failed(_)) => {
            let button = SecondaryButton::new(button, t!("plugins.catalog.retry"));
            return Some(button.on_click(get).into_any_element());
        }
        None => {}
    }
    let installed = (view.plugins.find(id)).and_then(|plugin| plugin.manifest.as_ref().ok());
    let Some(installed) = installed else {
        catalog.release(id)?;
        let button = PrimaryButton::new(button, t!("plugins.install.accept"));
        return Some(button.on_click(get).into_any_element());
    };
    let version = catalog.update(id, &installed.version)?;
    let label = t!("plugins.update.to", version = version);
    let button = SecondaryButton::new(button, label).icon(IconName::Download);
    Some(button.on_click(get).into_any_element())
}

/// The catalog, in place of the list of the page.
pub(super) fn catalog_list(
    weak: &WeakEntity<AppView>,
    palette: &Palette,
    view: &AppView,
    cx: &App,
) -> Div {
    let catalog = &view.plugins.catalog;
    // Also while the catalog is read, or the focus it has would be lost.
    let search = catalog.search.as_ref();
    let list = v_flex().gap(px(8.0)).children(search.map(|search| {
        // Enter is for the field: it does not close Settings.
        div()
            .on_action(|_: &Confirm, _, _| {})
            .child(text_field(search, cx))
    }));
    let empty = |icon, title: &str, text: &str| {
        EmptyState::new(t!(title).into_owned())
            .icon(icon)
            .description(t!(text).into_owned())
            .compact(true)
    };
    if catalog.read_at.is_none() {
        if !catalog.failed || catalog.reading {
            let reading = div()
                .px(px(2.0))
                .text_color(palette.fg_muted)
                .child(t!("plugins.catalog.reading"));
            return list.child(reading);
        }
        let weak = weak.clone();
        let retry = SecondaryButton::new("catalog-retry", t!("plugins.catalog.retry")).on_click(
            move |_, _, cx| {
                let _ = weak.update(cx, |view, cx| view.read_catalog(true, cx));
            },
        );
        return list.child(
            empty(
                IconName::Cloud,
                "plugins.catalog.failed",
                "plugins.catalog.failed_text",
            )
            .action(retry),
        );
    }
    let query = search
        .map(|search| search.read(cx).value().to_string())
        .unwrap_or_default();
    let locale = rust_i18n::locale();
    let found: Vec<_> = (catalog.plugins.iter())
        .filter(|plugin| plugin.matches(&query, &locale))
        .map(|plugin| catalog_card(weak, palette, view, plugin, cx))
        .collect();
    let none = found.is_empty().then(|| {
        empty(
            IconName::Search,
            "plugins.catalog.none",
            "plugins.catalog.none_text",
        )
    });
    list.children(found).children(none)
}

fn catalog_card(
    weak: &WeakEntity<AppView>,
    palette: &Palette,
    view: &AppView,
    plugin: &CatalogPlugin,
    cx: &App,
) -> AnyElement {
    let font = cx.theme().mono_font_family.clone();
    let release = match &plugin.offer {
        Ok(release) => release,
        Err(not_offered) => {
            let texts = card_texts(
                palette,
                not_offered.name.clone(),
                Some((not_offered.version.clone(), font)),
                manifest_problem(&not_offered.error),
                palette.fg_muted,
            );
            return card(palette, IconName::Puzzle, texts)
                .child(not_compatible_pill(palette))
                .into_any_element();
        }
    };
    let manifest = release.manifest.translated(&rust_i18n::locale());
    let (text, color) = match view.plugins.catalog.problem(&plugin.id) {
        Some(problem) => (problem.to_string(), palette.danger),
        None => (manifest.description.clone(), palette.fg_muted),
    };
    let version = Some((manifest.version.to_string(), font));
    let texts = card_texts(palette, manifest.name.clone(), version, text, color)
        .child(permission_pills(&manifest.permissions, palette));
    let button = catalog_button(weak, view, &plugin.id).unwrap_or_else(|| {
        let id = SharedString::from(format!("plugin-has-{}", plugin.id));
        SecondaryButton::new(id, t!("plugins.catalog.installed"))
            .disabled(true)
            .into_any_element()
    });
    card(palette, icon_of(&manifest), texts)
        .child(button)
        .into_any_element()
}
