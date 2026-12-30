//! The Plugins page of Settings (#246): the external plugins and the ones that come with ted, each
//! with its switch, and the options of one of them in place of the list, with the way back at the
//! top.

use std::collections::{HashMap, HashSet};

use gpui_kit::assets::IconName;
use gpui_kit::component::dialog::Confirm;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_plugins::{
    EditorAccess, Installed, Manifest, ManifestError, OptionKind, OptionManifest, Permissions,
    PluginId,
};
use telaio_ui::components::{
    IconButton, LabeledRow, NumberStepper, SecondaryButton, SectionLabel, SegmentedControl,
    SegmentedItem, select_trigger, text_field,
};

use super::choice::{Choice, ChoiceStyle, ask};
use super::plugin_catalog::{catalog_button, catalog_list};
use super::plugin_controls::choice_list;
use super::plugin_install::{manifest_problem, server_names};
use super::plugin_panel::{PanelIcon, plugin_icon};
use super::root::AppView;
use super::settings::switch;
use crate::state::features::{Feature, FeatureInfo as _};
use crate::theme::Palette;

/// Side of the box of an icon, and of the icon.
const ICON_BOX_SIZE: f32 = 34.0;
const ICON_SIZE: f32 = 17.0;
/// Width of the field of an option.
const FIELD_WIDTH: f32 = 240.0;
/// Width of the box of a secret already kept.
const KEPT_WIDTH: f32 = 148.0;
const SMALL_TEXT: f32 = 12.0;

/// Whose options show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OptionsOf {
    Feature(Feature),
    Plugin(PluginId),
}

/// The options of a plugin, in place of the list.
pub(crate) struct OptionsPage {
    of: OptionsOf,
    /// The fields of the texts and the secrets, by the id of the option.
    fields: HashMap<String, (Entity<InputState>, Subscription)>,
    /// The secrets kept already that the user is changing.
    changing: HashSet<String>,
}

/// A feature of ted with settings of its own.
fn has_options(feature: Feature) -> bool {
    matches!(
        feature,
        Feature::MarkdownPreview | Feature::GoToDefinition | Feature::Format
    )
}

impl AppView {
    /// Shows the options of `of` in the Plugins page.
    pub(super) fn open_plugin_options(
        &mut self,
        of: OptionsOf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut fields = HashMap::new();
        if let OptionsOf::Plugin(id) = &of {
            self.read_secrets(id, cx);
            let values = self.settings.plugins.values(id, self.plugins.options(id));
            for option in self.plugins.options(id).to_vec() {
                let is_secret = option.is_secret();
                if !is_secret && !matches!(option.kind, OptionKind::Text { .. }) {
                    continue;
                }
                let value = values.get(&option.id).cloned().unwrap_or_default();
                let input = cx.new(|cx| {
                    let input = InputState::new(window, cx).default_value(value);
                    match is_secret {
                        true => input
                            .masked(true)
                            .placeholder(t!("plugins.option.secret_placeholder")),
                        false => input,
                    }
                });
                let (id, name) = (id.clone(), option.id.clone());
                let changed = cx.subscribe_in(
                    &input,
                    window,
                    move |view, input, event: &InputEvent, window, cx| {
                        let entered = matches!(event, InputEvent::PressEnter { .. });
                        if !entered && !matches!(event, InputEvent::Blur) {
                            return;
                        }
                        let value = input.read(cx).value().to_string();
                        if !is_secret {
                            return view.set_plugin_option(&id, &option, &value, window, cx);
                        }
                        // The field goes away. After this key, or Enter would reach the window of
                        // Settings and close it.
                        let (id, option) = (id.clone(), option.id.clone());
                        cx.spawn_in(window, async move |this, cx| {
                            let _ = this.update_in(cx, |view, window, cx| {
                                view.secret_written(&id, &option, value, entered, window, cx)
                            });
                        })
                        .detach();
                    },
                );
                fields.insert(name, (input, changed));
            }
        }
        self.plugins.options = Some(OptionsPage {
            of,
            fields,
            changing: HashSet::new(),
        });
        self.settings_scroll.set_offset(Point::default());
        cx.notify();
    }

    fn close_plugin_options(&mut self, cx: &mut Context<Self>) {
        self.plugins.options = None;
        self.settings_scroll.set_offset(Point::default());
        cx.notify();
    }

    /// The user left the field of a secret, or pressed Enter in it, which is how an empty one takes
    /// away the one there was.
    fn secret_written(
        &mut self,
        id: &PluginId,
        option: &str,
        value: String,
        entered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_open = |page: &&mut OptionsPage| page.of == OptionsOf::Plugin(id.clone());
        let Some(page) = self.plugins.options.as_mut().filter(is_open) else {
            return;
        };
        let was_changing = page.changing.remove(option);
        // The field does not keep it.
        if let Some((input, _)) = page.fields.get(option).filter(|_| !value.is_empty()) {
            input
                .clone()
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
        if !value.is_empty() || (entered && was_changing) {
            self.set_plugin_secret(id, option, value, cx);
        }
        cx.notify();
    }

    /// Changes a secret that is kept already.
    fn change_secret(&mut self, option: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = &mut self.plugins.options else {
            return;
        };
        page.changing.insert(option.to_string());
        if let Some((input, _)) = page.fields.get(option) {
            input
                .clone()
                .update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn ask_remove_plugin(&mut self, id: PluginId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(plugin) = self.plugins.find(&id) else {
            return;
        };
        let answer = ask(
            window,
            cx,
            t!("plugins.remove.title", name = name_of(plugin)),
            t!("plugins.remove.text"),
            vec![
                Choice::new(t!("common.cancel"), ChoiceStyle::Secondary),
                Choice::new(t!("plugins.remove.accept"), ChoiceStyle::Danger),
            ],
        );
        cx.spawn_in(window, async move |this, cx| {
            if answer.recv().await == Ok(1) {
                let _ = this.update_in(cx, |view, window, cx| view.remove_plugin(&id, window, cx));
            }
        })
        .detach();
    }
}

/// What the page shows. `feature_rows` gives the options of a feature of ted.
pub(super) fn plugins_sections(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    view: &AppView,
    feature_rows: impl FnOnce(Feature) -> Vec<AnyElement>,
    cx: &App,
) -> Vec<AnyElement> {
    let page = match &view.plugins.options {
        Some(page) => match &page.of {
            OptionsOf::Feature(feature) => Some(feature_options(
                &weak,
                palette,
                view,
                *feature,
                feature_rows,
            )),
            OptionsOf::Plugin(id) => (view.plugins.find(id))
                .and_then(|plugin| plugin_options(&weak, palette, view, page, plugin, cx)),
        },
        None => None,
    };
    let page = page.unwrap_or_else(|| list(&weak, palette, view, cx));
    vec![page.into_any_element()]
}

fn list(weak: &WeakEntity<AppView>, palette: &Palette, view: &AppView, cx: &App) -> Div {
    let installed = &view.plugins.installed;
    let section = |key: &str| {
        div()
            .px(px(2.0))
            .child(SectionLabel::new(t!(key).into_owned()))
    };
    let install = {
        let weak = weak.clone();
        SecondaryButton::new("plugin-install", t!("plugins.page.install"))
            .icon(IconName::FolderOpen)
            .disabled(view.plugins.installing)
            .on_click(move |_, window, cx| {
                let _ = weak.update(cx, |view, cx| view.prompt_install_plugin(window, cx));
            })
    };
    let tab = |label: &str, catalog: bool| {
        let weak = weak.clone();
        SegmentedItem::new(t!(label).into_owned())
            .selected(view.plugins.catalog.showing == catalog)
            .on_click(move |window, cx| {
                let _ = weak.update(cx, |view, cx| view.show_catalog(catalog, window, cx));
            })
    };
    let tabs = SegmentedControl::new("plugins-tabs")
        .item(tab("plugins.page.installed", false))
        .item(tab("plugins.page.catalog", true));
    let top = h_flex()
        .justify_between()
        .pb(px(2.0))
        .child(tabs)
        .child(install);
    if view.plugins.catalog.showing {
        return v_flex()
            .gap(px(8.0))
            .child(top)
            .child(catalog_list(weak, palette, view, cx));
    }
    v_flex()
        .gap(px(8.0))
        .child(top)
        .child(section("plugins.page.installed"))
        .when(installed.is_empty(), |list| {
            list.child(
                div()
                    .px(px(2.0))
                    .text_size(px(SMALL_TEXT))
                    .text_color(palette.fg_muted)
                    .child(t!("plugins.page.none")),
            )
        })
        .children((installed.iter()).map(|plugin| plugin_card(weak, palette, view, plugin, cx)))
        .child(section("plugins.page.included").pt(px(6.0)))
        .children(Feature::ALL.map(|feature| feature_card(weak, palette, view, feature)))
}

pub(super) fn card(palette: &Palette, icon: impl Into<Icon>, texts: Div) -> Div {
    h_flex()
        .flex_none()
        .items_center()
        .gap(px(12.0))
        .px(px(12.0))
        .py(px(10.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .child(
            div()
                .flex_none()
                .size(px(ICON_BOX_SIZE))
                .rounded(px(8.0))
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.raised)
                .border_1()
                .border_color(palette.border)
                .text_color(palette.fg_muted)
                .child(Icon::new(icon).with_size(px(ICON_SIZE))),
        )
        .child(texts.flex_1().min_w_0().gap(px(3.0)))
}

/// The name, with the version of an external plugin, and what is under it.
pub(super) fn card_texts(
    palette: &Palette,
    name: String,
    version: Option<(String, SharedString)>,
    text: String,
    color: Hsla,
) -> Div {
    let version = version.map(|(version, font)| {
        div()
            .font_family(font)
            .text_size(px(SMALL_TEXT))
            .text_color(palette.fg_muted)
            .child(version)
    });
    v_flex()
        .child(
            h_flex()
                .gap(px(8.0))
                .items_center()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
                .children(version),
        )
        .child(
            div()
                .text_size(px(SMALL_TEXT))
                .text_color(color)
                .child(text),
        )
}

fn feature_switch(
    weak: &WeakEntity<AppView>,
    palette: &Palette,
    view: &AppView,
    feature: Feature,
) -> AnyElement {
    let weak = weak.clone();
    switch(
        SharedString::from(format!("feature-{}", feature.key())),
        view.settings.features.enabled(feature),
        palette,
        move |on, window, cx| {
            let _ = weak.update(cx, |view, cx| view.set_feature(feature, on, window, cx));
        },
    )
}

fn plugin_switch(
    weak: &WeakEntity<AppView>,
    palette: &Palette,
    view: &AppView,
    id: &PluginId,
) -> AnyElement {
    let (weak, plugin) = (weak.clone(), id.clone());
    switch(
        SharedString::from(format!("plugin-{id}")),
        view.settings.plugins.enabled(id),
        palette,
        move |on, window, cx| {
            let _ = weak.update(cx, |view, cx| {
                view.set_plugin_enabled(&plugin, on, window, cx)
            });
        },
    )
}

/// The button that opens the options of `of`.
fn options_button(weak: &WeakEntity<AppView>, name: &str, of: OptionsOf) -> IconButton {
    let weak = weak.clone();
    let id = match &of {
        OptionsOf::Feature(feature) => format!("feature-options-{}", feature.key()),
        OptionsOf::Plugin(id) => format!("plugin-options-{id}"),
    };
    IconButton::new(SharedString::from(id), IconName::Settings2)
        .tooltip(t!("plugins.page.options", name = name))
        .on_click(move |_, window, cx| {
            let _ = weak.update(cx, |view, cx| {
                view.open_plugin_options(of.clone(), window, cx)
            });
        })
}

fn feature_card(
    weak: &WeakEntity<AppView>,
    palette: &Palette,
    view: &AppView,
    feature: Feature,
) -> AnyElement {
    let name = feature.label();
    let options =
        has_options(feature).then(|| options_button(weak, &name, OptionsOf::Feature(feature)));
    let texts = card_texts(palette, name, None, feature.description(), palette.fg_muted);
    card(palette, feature.icon(), texts)
        .children(options)
        .child(feature_switch(weak, palette, view, feature))
        .into_any_element()
}

/// The name of `plugin`, or its id when its manifest is not valid.
fn name_of(plugin: &Installed) -> String {
    match &plugin.manifest {
        Ok(manifest) => manifest.name.clone(),
        Err(_) => plugin.id.to_string(),
    }
}

/// The icon of its first panel or command, which is where the user sees the plugin.
pub(super) fn icon_of(manifest: &Manifest) -> PanelIcon {
    let icon = (manifest.panels.first().map(|panel| panel.icon))
        .or_else(|| manifest.commands.first()?.icon);
    match icon {
        Some(icon) => plugin_icon(icon),
        None if !manifest.languages.is_empty() => IconName::FileCode.into(),
        None => IconName::Puzzle.into(),
    }
}

fn plugin_card(
    weak: &WeakEntity<AppView>,
    palette: &Palette,
    view: &AppView,
    plugin: &Installed,
    cx: &App,
) -> AnyElement {
    let (name, id) = (name_of(plugin), &plugin.id);
    let remove = {
        let (weak, id) = (weak.clone(), id.clone());
        IconButton::new(
            SharedString::from(format!("plugin-remove-{id}")),
            IconName::Trash,
        )
        .tooltip(t!("plugins.page.remove", name = name))
        .on_click(move |_, window, cx| {
            let _ = weak.update(cx, |view, cx| {
                view.ask_remove_plugin(id.clone(), window, cx)
            });
        })
    };
    let manifest = match &plugin.manifest {
        Ok(manifest) => manifest,
        Err(error) => {
            let color = match error {
                ManifestError::Ted(_) | ManifestError::Api(_) => palette.fg_muted,
                _ => palette.danger,
            };
            let text = manifest_problem(error);
            let texts = card_texts(palette, name, None, text, color);
            return card(palette, IconName::Puzzle, texts)
                .child(not_compatible_pill(palette))
                .children(catalog_button(weak, view, id))
                .child(remove)
                .into_any_element();
        }
    };
    let stopped =
        (view.plugin_sessions.get(id)).is_some_and(|session| session.read(cx).has_stopped());
    let (text, color) = match (stopped, view.plugins.catalog.problem(id)) {
        (true, _) => (t!("plugins.page.stopped").into_owned(), palette.danger),
        (false, Some(problem)) => (problem.to_string(), palette.danger),
        (false, None) => (manifest.description.clone(), palette.fg_muted),
    };
    let version = Some((
        manifest.version.to_string(),
        cx.theme().mono_font_family.clone(),
    ));
    let texts = card_texts(palette, name.clone(), version, text, color);
    let card = card(
        palette,
        icon_of(manifest),
        match stopped {
            true => texts,
            false => texts.child(permission_pills(&manifest.permissions, palette)),
        },
    );
    if stopped {
        let (weak, plugin) = (weak.clone(), id.clone());
        let restart = SecondaryButton::new(
            SharedString::from(format!("plugin-restart-{id}")),
            t!("plugins.page.restart"),
        )
        .on_click(move |_, _, cx| {
            let _ = weak.update(cx, |view, cx| view.restart_plugin(&plugin, cx));
        });
        return card.child(restart).child(remove).into_any_element();
    }
    let options = (!manifest.settings.is_empty())
        .then(|| options_button(weak, &name, OptionsOf::Plugin(id.clone())));
    card.children(catalog_button(weak, view, id))
        .child(remove)
        .children(options)
        .child(plugin_switch(weak, palette, view, id))
        .into_any_element()
}

pub(super) fn not_compatible_pill(palette: &Palette) -> Div {
    div()
        .flex_none()
        .px(px(8.0))
        .py(px(2.0))
        .rounded_full()
        .bg(palette.raised)
        .text_size(px(11.0))
        .text_color(palette.fg_muted)
        .child(t!("plugins.page.not_compatible"))
}

/// What `permissions` let a plugin do, in a few words each.
fn permission_texts(permissions: &Permissions) -> Vec<(IconName, String)> {
    let mut texts = Vec::new();
    if !permissions.run.is_empty() {
        let programs = permissions.run.join(", ");
        texts.push((
            IconName::Terminal,
            t!("plugins.permission.run", names = programs).into_owned(),
        ));
    }
    if !permissions.run_in_folder.is_empty() {
        let programs = permissions.run_in_folder.join(", ");
        texts.push((
            IconName::Folder,
            t!("plugins.permission.run_in_folder", names = programs).into_owned(),
        ));
    }
    if !permissions.read.is_empty() {
        let files = permissions.read.join(", ");
        texts.push((
            IconName::File,
            t!("plugins.permission.read", names = files).into_owned(),
        ));
    }
    if !permissions.http.is_empty() {
        let servers = server_names(&permissions.http);
        texts.push((
            IconName::Cloud,
            t!("plugins.permission.http", names = servers).into_owned(),
        ));
    }
    match permissions.editor {
        Some(EditorAccess::Read) => texts.push((
            IconName::FileText,
            t!("plugins.permission.editor_read").into_owned(),
        )),
        Some(EditorAccess::Write) => texts.push((
            IconName::SquarePen,
            t!("plugins.permission.editor_write").into_owned(),
        )),
        None => {}
    }
    if texts.is_empty() {
        texts.push((
            IconName::ShieldCheck,
            t!("plugins.permission.none").into_owned(),
        ));
    }
    texts
}

pub(super) fn permission_pills(permissions: &Permissions, palette: &Palette) -> Div {
    let pill = |(icon, text): (IconName, String)| {
        h_flex()
            .h(px(18.0))
            .max_w_full()
            .items_center()
            .gap(px(4.0))
            .px(px(6.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(palette.border_strong)
            .text_size(px(11.0))
            .text_color(palette.fg_muted)
            .child(Icon::new(icon).with_size(px(11.0)).flex_none())
            .child(div().min_w_0().truncate().child(text))
    };
    h_flex()
        .flex_wrap()
        .gap(px(6.0))
        .mt(px(2.0))
        .children(permission_texts(permissions).into_iter().map(pill))
}

/// The way back to the list, whose options these are, and its switch.
fn options_header(weak: &WeakEntity<AppView>, name: String, switch: AnyElement) -> Div {
    let weak = weak.clone();
    h_flex()
        .items_center()
        .gap(px(8.0))
        .mb(px(4.0))
        .child(
            IconButton::new("plugin-options-back", IconName::ArrowLeft)
                .tooltip(t!("plugins.option.back"))
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |view, cx| view.close_plugin_options(cx));
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(name),
        )
        .child(switch)
}

fn feature_options(
    weak: &WeakEntity<AppView>,
    palette: &Palette,
    view: &AppView,
    feature: Feature,
    rows: impl FnOnce(Feature) -> Vec<AnyElement>,
) -> Div {
    let switch = feature_switch(weak, palette, view, feature);
    v_flex()
        .gap(px(12.0))
        .child(options_header(weak, feature.label(), switch))
        .children(rows(feature))
}

/// `None` when `plugin` has none, or is not valid any more.
fn plugin_options(
    weak: &WeakEntity<AppView>,
    palette: &Palette,
    view: &AppView,
    page: &OptionsPage,
    plugin: &Installed,
    cx: &App,
) -> Option<Div> {
    let manifest = plugin.manifest.as_ref().ok()?;
    let values = (view.settings.plugins).values(&plugin.id, &manifest.settings);
    let rows = manifest.settings.iter().map(|option| {
        let value = values.get(&option.id).cloned().unwrap_or_default();
        option_row(weak, palette, view, page, &plugin.id, option, value, cx)
    });
    let switch = plugin_switch(weak, palette, view, &plugin.id);
    Some(
        v_flex()
            .gap(px(14.0))
            .child(options_header(weak, manifest.name.clone(), switch))
            .children(rows),
    )
}

#[allow(clippy::too_many_arguments)]
fn option_row(
    weak: &WeakEntity<AppView>,
    palette: &Palette,
    view: &AppView,
    page: &OptionsPage,
    plugin: &PluginId,
    option: &OptionManifest,
    value: String,
    cx: &App,
) -> AnyElement {
    let id = SharedString::from(format!("plugin-option-{}", option.id));
    let change = {
        let (weak, plugin, option) = (weak.clone(), plugin.clone(), option.clone());
        move |value: String, window: &mut Window, cx: &mut App| {
            let _ = weak.update(cx, |view, cx| {
                view.set_plugin_option(&plugin, &option, &value, window, cx)
            });
        }
    };
    let field = || match page.fields.get(&option.id) {
        Some((input, _)) => div()
            .w(px(FIELD_WIDTH))
            // Enter is for the field: it does not close Settings.
            .on_action(|_: &Confirm, _, _| {})
            .child(text_field(input, cx))
            .into_any_element(),
        None => div().into_any_element(),
    };
    let control = match &option.kind {
        OptionKind::Text { .. } => field(),
        OptionKind::Number { min, max, step, .. } => {
            let format = |value: f32| (value as i64).to_string();
            NumberStepper::new(id, value.parse().unwrap_or_default())
                .step(*step as f32)
                .range(*min as f32, *max as f32)
                .format(format)
                .on_change(move |value, window, cx| change(format(value), window, cx))
                .into_any_element()
        }
        OptionKind::Switch { .. } => switch(id, value == "true", palette, move |on, window, cx| {
            change(on.to_string(), window, cx)
        }),
        OptionKind::Choice { options, .. } => {
            let trigger = select_trigger(id, palette, cx).w(px(FIELD_WIDTH));
            choice_list(trigger, value, options.clone(), change, palette).into_any_element()
        }
        OptionKind::Secret => {
            return secret_row(weak, palette, view, page, plugin, option, field);
        }
    };
    let row = LabeledRow::new(option.label.clone(), control);
    match option.detail.is_empty() {
        true => row.into_any_element(),
        false => row.description(option.detail.clone()).into_any_element(),
    }
}

fn secret_row(
    weak: &WeakEntity<AppView>,
    palette: &Palette,
    view: &AppView,
    page: &OptionsPage,
    plugin: &PluginId,
    option: &OptionManifest,
    field: impl FnOnce() -> AnyElement,
) -> AnyElement {
    let secrets = view.plugins.secrets(plugin);
    let is_kept = secrets.is_some_and(|secrets| secrets.values.contains_key(&option.id));
    let (place, color) = match secrets.is_none_or(|secrets| secrets.keyring) {
        true => (t!("plugins.option.keyring"), palette.fg_muted),
        false => (t!("plugins.option.no_keyring"), palette.warning),
    };
    let control = if secrets.is_none() {
        // The system may be asking the user.
        div()
            .text_size(px(SMALL_TEXT))
            .text_color(palette.fg_muted)
            .child(t!("plugins.option.reading"))
            .into_any_element()
    } else if is_kept && !page.changing.contains(&option.id) {
        let (weak, name) = (weak.clone(), option.id.clone());
        let kept = h_flex()
            .w(px(KEPT_WIDTH))
            .h(px(28.0))
            .items_center()
            .gap(px(8.0))
            .px(px(10.0))
            .rounded(px(6.0))
            .border_1()
            .border_color(palette.border_strong)
            .bg(palette.raised)
            .text_color(palette.fg_muted)
            .child(Icon::new(IconName::KeyRound).with_size(px(13.0)))
            .child(t!("plugins.option.kept"));
        let change = SecondaryButton::new(
            SharedString::from(format!("plugin-secret-{name}")),
            t!("plugins.option.change"),
        )
        .on_click(move |_, window, cx| {
            let _ = weak.update(cx, |view, cx| view.change_secret(&name, window, cx));
        });
        h_flex()
            .gap(px(8.0))
            .child(kept)
            .child(change)
            .into_any_element()
    } else {
        field()
    };
    let small = |text: SharedString, color: Hsla| {
        div()
            .text_size(px(SMALL_TEXT))
            .text_color(color)
            .child(text)
    };
    let detail =
        (!option.detail.is_empty()).then(|| small(option.detail.clone().into(), palette.fg_muted));
    h_flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(2.0))
                .child(option.label.clone())
                .children(detail)
                .child(small(place.into_owned().into(), color)),
        )
        .child(div().flex_none().child(control))
        .into_any_element()
}
