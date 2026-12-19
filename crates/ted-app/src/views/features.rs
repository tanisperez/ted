//! The built-in features that can be turned off (#170): the hooks of each feature and the
//! Features page of Settings, on telaio-app's `features` (the hooks trait, the registry that
//! calls them and the cards).
//!
//! A feature is a type implementing [`FeatureHooks`]. Its switch in Settings calls
//! [`AppView::set_feature`], which saves the setting and then runs `enable` or `disable`: off, a
//! feature drops everything it built (an index, previews, the repository state), so it costs
//! nothing. While it is on, the window calls `folder_opened` and `file_saved`. Everything else
//! asks [`AppView::feature_on`] before it shows a button, lists an action or builds a provider.
//!
//! The example of go to definition, step by step:
//!
//! 1. A folder opens: `folder_opened` builds the index of the languages of its table.
//! 2. A Java file is saved: `file_saved` parses it again.
//! 3. A language is added to its table: `reconfigure` builds the index again.
//! 4. Its switch goes off: `disable` drops the index, and the editors stop underlining.

use std::path::Path;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_ui::components::{CheckState, TriCheckbox, menu_choice_item, rich_menu_width};

use super::root::AppView;
use gpui_kit::component::input::InputState;
use telaio_app::features::{self, FeatureHooks, FeatureRegistry};

use crate::state::features::{DefinitionLanguage, Feature, Features, Resolution};
use crate::state::format::FormatLanguage;
use crate::state::settings::Settings;
use crate::theme::Palette;

/// The Markdown preview: the split view, the preview tab and their toolbar.
struct MarkdownPreviewFeature;

impl FeatureHooks<AppView> for MarkdownPreviewFeature {
    fn enable(&self, view: &mut AppView, _: &mut Window, cx: &mut Context<AppView>) {
        view.ensure_markdown_preview(cx);
    }

    fn disable(&self, view: &mut AppView, _: &mut Window, cx: &mut Context<AppView>) {
        view.drop_markdown_previews(cx);
    }
}

/// The minimap: the editors read it from `EditorDisplay`, which applying the settings sets.
struct MinimapFeature;

impl FeatureHooks<AppView> for MinimapFeature {}

/// Vim key bindings: the editors read them from `EditorDisplay` too.
struct VimFeature;

impl FeatureHooks<AppView> for VimFeature {}

/// Git: the panel, the history, the diff, the branch, the gutter marks and the fetch. Off, ted
/// never runs `git`.
struct GitFeature;

impl FeatureHooks<AppView> for GitFeature {
    fn enable(&self, view: &mut AppView, _: &mut Window, cx: &mut Context<AppView>) {
        view.detect_git(cx);
    }

    fn disable(&self, view: &mut AppView, window: &mut Window, cx: &mut Context<AppView>) {
        view.drop_git(window, cx);
    }
}

/// Go to definition (#168): the index of the open folder.
struct GoToDefinitionFeature;

impl FeatureHooks<AppView> for GoToDefinitionFeature {
    fn enable(&self, view: &mut AppView, _: &mut Window, cx: &mut Context<AppView>) {
        let root = view.open_folder().cloned();
        view.index_symbols(root, cx);
    }

    fn disable(&self, view: &mut AppView, _: &mut Window, cx: &mut Context<AppView>) {
        view.index_symbols(None, cx);
    }

    fn folder_opened(&self, view: &mut AppView, root: Option<&Path>, cx: &mut Context<AppView>) {
        view.index_symbols(root.map(Path::to_path_buf), cx);
    }

    fn file_saved(&self, view: &mut AppView, path: &Path, cx: &mut Context<AppView>) {
        view.symbols_saved(path, cx);
    }
}

/// Format the file (#120): nothing to build; on, the table of Settings checks its programs.
struct FormatFeature;

impl FeatureHooks<AppView> for FormatFeature {
    fn enable(&self, view: &mut AppView, window: &mut Window, cx: &mut Context<AppView>) {
        view.create_format_inputs(window, cx);
    }

    fn disable(&self, view: &mut AppView, _: &mut Window, cx: &mut Context<AppView>) {
        view.drop_formatting();
        cx.notify();
    }
}

/// JSP (#180): off, a `.jsp` opens as plain text, as before; on and off, the open pages are
/// detected again.
struct JspFeature;

impl FeatureHooks<AppView> for JspFeature {
    fn enable(&self, view: &mut AppView, _: &mut Window, cx: &mut Context<AppView>) {
        view.detect_languages_again(cx);
    }

    fn disable(&self, view: &mut AppView, _: &mut Window, cx: &mut Context<AppView>) {
        view.detect_languages_again(cx);
    }
}

/// The hooks of each feature.
impl FeatureRegistry<AppView> for Feature {
    fn hooks(self) -> &'static dyn FeatureHooks<AppView> {
        match self {
            Feature::MarkdownPreview => &MarkdownPreviewFeature,
            Feature::Minimap => &MinimapFeature,
            Feature::Git => &GitFeature,
            Feature::GoToDefinition => &GoToDefinitionFeature,
            Feature::Format => &FormatFeature,
            Feature::Jsp => &JspFeature,
            Feature::Vim => &VimFeature,
        }
    }
}

impl AppView {
    /// Whether `feature` is on.
    pub(crate) fn feature_on(&self, feature: Feature) -> bool {
        self.settings.features.enabled(feature)
    }

    /// Turns `feature` on or off, saves it and runs its hook.
    pub(crate) fn set_feature(
        &mut self,
        feature: Feature,
        on: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.feature_on(feature) == on {
            return;
        }
        self.change(window, cx, |settings| settings.features.set(feature, on));
        features::toggle(feature, on, self, window, cx);
        cx.notify();
    }

    /// Changes the own settings of `feature` (the languages of go to definition), saves them and
    /// lets it apply them.
    pub(crate) fn change_feature(
        &mut self,
        feature: Feature,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Features),
    ) {
        self.change(window, cx, |settings| change(&mut settings.features));
        if self.feature_on(feature) {
            feature.hooks().reconfigure(self, window, cx);
        }
        cx.notify();
    }

    /// Runs the hooks of every feature that `before` had otherwise than now: `enable` or
    /// `disable` for a switch, `reconfigure` for the languages of go to definition. After a
    /// reset of the settings.
    pub(crate) fn apply_feature_changes(
        &mut self,
        before: &Features,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for feature in Feature::ALL {
            let on = self.feature_on(feature);
            if before.enabled(feature) != on {
                features::toggle(feature, on, self, window, cx);
            } else if on
                && ((feature == Feature::GoToDefinition
                    && before.definition_languages != self.settings.features.definition_languages)
                    || (feature == Feature::Format
                        && before.format_commands != self.settings.features.format_commands))
            {
                feature.hooks().reconfigure(self, window, cx);
            }
        }
    }

    /// A folder opened, or the window went to file mode: tells the features that are on.
    pub(crate) fn features_folder_opened(&mut self, root: Option<&Path>, cx: &mut Context<Self>) {
        let switches = self.settings.features.switches.clone();
        features::folder_opened(&switches, root, self, cx);
    }

    /// ted saved `path`: tells the features that are on.
    pub(crate) fn features_file_saved(&mut self, path: &Path, cx: &mut Context<Self>) {
        let switches = self.settings.features.switches.clone();
        features::file_saved(&switches, path, self, cx);
    }
}

/// The Features page of Settings: one card per feature, with its own settings under it while it
/// is on.
pub(super) fn features_sections(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    settings: &Settings,
    markdown_rows: Vec<AnyElement>,
    mut format_rows: Option<Vec<AnyElement>>,
) -> Vec<AnyElement> {
    let mut markdown_rows = Some(markdown_rows);
    let features = &settings.features;
    let rows_view = weak.clone();
    features::features_page(
        &features.switches,
        t!("features.intro").into_owned(),
        |feature| match feature {
            Feature::MarkdownPreview => markdown_rows.take().unwrap_or_default(),
            Feature::GoToDefinition => {
                vec![definition_languages(rows_view.clone(), palette, features)]
            }
            Feature::Format => format_rows.take().unwrap_or_default(),
            _ => Vec::new(),
        },
        move |feature, on, window, cx| {
            let _ = weak.update(cx, |view, cx| view.set_feature(feature, on, window, cx));
        },
        palette,
    )
}

/// Width of a check column of the languages table.
const CHECK_COLUMN: f32 = 110.0;

/// The languages table of go to definition: a row per language with its Full and By name checks
/// and a cross to remove it, and Add language.
fn definition_languages(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    features: &Features,
) -> AnyElement {
    let missing: Vec<DefinitionLanguage> = DefinitionLanguage::ALL
        .into_iter()
        .filter(|row| {
            row.supported().any()
                && !features
                    .definition_languages
                    .iter()
                    .any(|(item, _)| item == row)
        })
        .collect();
    let add_weak = weak.clone();
    let add = Button::new("feature-definition-add")
        .outline()
        .small()
        .icon(IconName::Plus)
        .label(t!("features.go_to_definition.add"))
        .disabled(missing.is_empty())
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let mut menu = rich_menu_width(menu, 240.0);
            for row in missing.clone() {
                let weak = add_weak.clone();
                let detail = if row.supported().full {
                    t!("features.go_to_definition.full")
                } else {
                    t!("features.go_to_definition.by_name")
                };
                menu = menu.item(menu_choice_item(
                    row.label(),
                    Some(detail.to_lowercase().into()),
                    false,
                    move |window, cx| {
                        let _ = weak.update(cx, |view, cx| {
                            view.change_feature(Feature::GoToDefinition, window, cx, |features| {
                                features.add_definition_language(row)
                            })
                        });
                    },
                ));
            }
            menu
        });

    let header_cell = |text: String| {
        div()
            .w(px(CHECK_COLUMN))
            .flex()
            .justify_center()
            .child(text)
    };
    let mut table = v_flex()
        .rounded(px(8.0))
        .border_1()
        .border_color(palette.border)
        .overflow_hidden()
        .text_size(px(12.5))
        .child(
            h_flex()
                .h(px(28.0))
                .pl(px(12.0))
                .pr(px(4.0))
                .bg(palette.surface)
                .text_size(px(11.5))
                .text_color(palette.fg_muted)
                .child(
                    div()
                        .flex_1()
                        .child(t!("features.go_to_definition.language").into_owned()),
                )
                .child(header_cell(
                    t!("features.go_to_definition.full").into_owned(),
                ))
                .child(header_cell(
                    t!("features.go_to_definition.by_name").into_owned(),
                ))
                .child(div().w(px(34.0))),
        );
    for (index, (row, resolution)) in features.definition_languages.iter().copied().enumerate() {
        let supported = row.supported();
        let check = |kind: &'static str, checked: bool, available: bool| -> AnyElement {
            if !available {
                return div()
                    .w(px(CHECK_COLUMN))
                    .flex()
                    .justify_center()
                    .text_size(px(11.5))
                    .text_color(palette.fg_subtle)
                    .child(t!("features.go_to_definition.not_available").into_owned())
                    .into_any_element();
            }
            let weak = weak.clone();
            div()
                .w(px(CHECK_COLUMN))
                .flex()
                .justify_center()
                .child(
                    TriCheckbox::new(
                        SharedString::from(format!("feature-definition-{kind}-{index}")),
                        if checked {
                            CheckState::Checked
                        } else {
                            CheckState::Unchecked
                        },
                    )
                    .on_click(move |_, window, cx| {
                        let next = match kind {
                            "full" => Resolution {
                                full: !resolution.full,
                                ..resolution
                            },
                            _ => Resolution {
                                by_name: !resolution.by_name,
                                ..resolution
                            },
                        };
                        let _ = weak.update(cx, |view, cx| {
                            view.change_feature(Feature::GoToDefinition, window, cx, |features| {
                                features.set_definition_resolution(row, next)
                            })
                        });
                    }),
                )
                .into_any_element()
        };
        let remove = weak.clone();
        table = table.child(
            h_flex()
                .h(px(30.0))
                .pl(px(12.0))
                .pr(px(4.0))
                .border_t_1()
                .border_color(palette.border)
                .child(div().flex_1().child(row.label()))
                .child(check("full", resolution.full, supported.full))
                .child(check("name", resolution.by_name, supported.by_name))
                .child(
                    div().w(px(34.0)).flex().justify_center().child(
                        Button::new(SharedString::from(format!(
                            "feature-definition-remove-{index}"
                        )))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .on_click(move |_, window, cx| {
                            let _ = remove.update(cx, |view, cx| {
                                view.change_feature(
                                    Feature::GoToDefinition,
                                    window,
                                    cx,
                                    |features| features.remove_definition_language(row),
                                )
                            });
                        }),
                    ),
                ),
        );
    }
    v_flex()
        .gap(px(10.0))
        .child(
            h_flex()
                .justify_between()
                .gap(px(16.0))
                .child(
                    v_flex()
                        .gap(px(2.0))
                        .child(t!("features.go_to_definition.languages").into_owned())
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(palette.fg_muted)
                                .child(
                                    t!("features.go_to_definition.languages_description")
                                        .into_owned(),
                                ),
                        ),
                )
                .child(add),
        )
        .child(table)
        .child(
            div()
                .text_size(px(12.0))
                .text_color(palette.fg_muted)
                .child(t!("features.go_to_definition.explain").into_owned()),
        )
        .into_any_element()
}

/// Width of the Status column of the formatters table.
const STATUS_COLUMN: f32 = 70.0;
/// Width of the Language column of the formatters table.
const LANGUAGE_COLUMN: f32 = 150.0;

/// The settings of Format the file: Format on save and the formatters table, a row per language
/// with its command (a field, applied on Enter or when it is left), whether its program is on the
/// `PATH` and a cross to remove it, and Add language.
pub(super) fn format_rows(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    settings: &Settings,
    on_save: AnyElement,
    inputs: &[(FormatLanguage, Entity<InputState>)],
    installed: &dyn Fn(FormatLanguage) -> Option<bool>,
    cx: &App,
) -> Vec<AnyElement> {
    let features = &settings.features;
    let missing: Vec<FormatLanguage> = FormatLanguage::ALL
        .into_iter()
        .filter(|row| !features.format_commands.iter().any(|(item, _)| item == row))
        .collect();
    let add_weak = weak.clone();
    let add = Button::new("feature-format-add")
        .outline()
        .small()
        .icon(IconName::Plus)
        .label(t!("features.format.add"))
        .disabled(missing.is_empty())
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let mut menu = rich_menu_width(menu, 260.0);
            for row in missing.clone() {
                let weak = add_weak.clone();
                menu = menu.item(menu_choice_item(
                    row.label(),
                    Some(row.default_command().into()),
                    false,
                    move |window, cx| {
                        let _ = weak.update(cx, |view, cx| {
                            view.change_feature(Feature::Format, window, cx, |features| {
                                features.add_formatter(row)
                            });
                            view.create_format_inputs(window, cx);
                        });
                    },
                ));
            }
            menu
        });
    let mut table = v_flex()
        .rounded(px(8.0))
        .border_1()
        .border_color(palette.border)
        .overflow_hidden()
        .text_size(px(12.5))
        .child(
            h_flex()
                .h(px(28.0))
                .pl(px(12.0))
                .pr(px(4.0))
                .gap(px(10.0))
                .bg(palette.surface)
                .text_size(px(11.5))
                .text_color(palette.fg_muted)
                .child(
                    div()
                        .w(px(LANGUAGE_COLUMN))
                        .flex_none()
                        .child(t!("features.go_to_definition.language").into_owned()),
                )
                .child(
                    div()
                        .flex_1()
                        .child(t!("features.format.command").into_owned()),
                )
                .child(
                    div()
                        .w(px(STATUS_COLUMN))
                        .child(t!("features.format.status").into_owned()),
                )
                .child(div().w(px(30.0))),
        );
    for (index, (row, command)) in features.format_commands.iter().enumerate() {
        let row = *row;
        let field = match inputs.iter().find(|(item, _)| *item == row) {
            Some((_, input)) => telaio_ui::components::text_field(input, cx).into_any_element(),
            None => div().child(command.clone()).into_any_element(),
        };
        let status = match installed(row) {
            Some(true) => div()
                .text_color(palette.success)
                .child(t!("features.format.installed").into_owned()),
            Some(false) => div()
                .text_color(palette.fg_subtle)
                .child(t!("features.format.missing").into_owned()),
            None => div(),
        };
        let remove = weak.clone();
        table = table.child(
            h_flex()
                .min_h(px(36.0))
                .pl(px(12.0))
                .pr(px(4.0))
                .gap(px(10.0))
                .border_t_1()
                .border_color(palette.border)
                .child(div().w(px(LANGUAGE_COLUMN)).flex_none().child(row.label()))
                .child(div().flex_1().min_w_0().py(px(3.0)).child(field))
                .child(div().w(px(STATUS_COLUMN)).text_size(px(11.5)).child(status))
                .child(
                    div().w(px(30.0)).flex().justify_center().child(
                        Button::new(SharedString::from(format!("feature-format-remove-{index}")))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .on_click(move |_, window, cx| {
                                let _ = remove.update(cx, |view, cx| {
                                    view.change_feature(Feature::Format, window, cx, |features| {
                                        features.remove_formatter(row)
                                    });
                                    view.create_format_inputs(window, cx);
                                });
                            }),
                    ),
                ),
        );
    }
    let formatters = v_flex()
        .gap(px(10.0))
        .child(
            h_flex()
                .justify_between()
                .gap(px(16.0))
                .child(t!("features.format.formatters").into_owned())
                .child(add),
        )
        .child(table)
        .child(
            div()
                .text_size(px(12.0))
                .text_color(palette.fg_muted)
                .child(t!("features.format.explain").into_owned()),
        );
    vec![on_save, formatters.into_any_element()]
}
