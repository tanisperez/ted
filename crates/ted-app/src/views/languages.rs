//! Settings › Languages (#84): the table of what each language changes of Editor, and applying
//! it to the editors. Each editor gets the indentation of its language for a text with none to
//! detect, and whether it wraps until Alt+Z says otherwise (`EditorState::default_indent` and
//! `wrap_default`). The width of a tab character stays the one of Editor.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_editor::state::editor::EditorState;
use telaio_ui::components::{CheckState, TriCheckbox, menu_choice_item, rich_menu_width};

use super::root::AppView;
use crate::state::languages::{LanguageOverrides, Languages};
use crate::state::settings::{Settings, TAB_SIZES};
use crate::state::status::language_label;
use crate::theme::Palette;

/// The language table and the Editor values it falls back on, for the editors to read.
#[derive(Clone, Default)]
pub(crate) struct LanguageDefaults {
    languages: Languages,
    tab_size: usize,
    insert_spaces: bool,
    word_wrap: bool,
}

impl Global for LanguageDefaults {}

/// Sets the language table the editors read. With the other editor settings.
pub(crate) fn set_language_defaults(settings: &Settings, cx: &mut App) {
    cx.set_global(LanguageDefaults {
        languages: settings.languages.clone(),
        tab_size: settings.tab_size,
        insert_spaces: settings.insert_spaces,
        word_wrap: settings.word_wrap,
    });
}

/// Gives `state` the indentation and the wrap of its language.
pub(crate) fn apply_language_defaults(state: &mut EditorState, cx: &App) {
    let Some(defaults) = cx.try_global::<LanguageDefaults>() else {
        return;
    };
    let language = state.syntax.language;
    state.default_indent = Some(defaults.languages.indent(
        language,
        defaults.tab_size,
        defaults.insert_spaces,
    ));
    state.wrap_default = Some(defaults.languages.wraps(language, defaults.word_wrap));
}

/// Gives `state` what the `.editorconfig` files say of its file (#185): its indentation, over
/// the detected one, its ruler, and for a file with no line break yet its line ending and byte
/// order mark.
pub(crate) fn apply_editorconfig(state: &mut EditorState, config: &ted_workspace::EditorConfig) {
    use crate::state::editorconfig;
    let tab_size = telaio_editor::state::editor::tab_size();
    if let Some(indent) = editorconfig::indent(config, state.indent_style(), tab_size) {
        state.set_indent_style(indent);
    }
    state.ruler_override = config.max_line_length;
    if state.buffer.line_count() <= 1 {
        if let Some(ending) = editorconfig::line_ending(config) {
            state.buffer.set_line_ending(ending);
        }
        if state.buffer.is_empty()
            && let Some(bom) = editorconfig::bom(config)
        {
            state.bom = bom;
        }
    }
}

impl AppView {
    /// After a change of the settings or of a document's language: every editor again.
    pub(crate) fn apply_languages_to_editors(&mut self, cx: &mut Context<Self>) {
        for editor in self.editors(cx) {
            editor.update(cx, |editor, cx| {
                apply_language_defaults(&mut editor.state, cx);
                cx.notify();
            });
        }
    }

    /// JSP went on or off (#180): the open documents take the language of their name again.
    pub(crate) fn detect_languages_again(&mut self, cx: &mut Context<Self>) {
        let jsp = self.feature_on(crate::state::features::Feature::Jsp);
        for editor in self.editors(cx) {
            editor.update(cx, |editor, cx| {
                let state = &mut editor.state;
                let Some(path) = state.path.clone() else {
                    return;
                };
                let language = super::root::detect_language(&path, &state.buffer, jsp);
                if language != state.syntax.language {
                    state.syntax.set_language(language);
                    apply_language_defaults(state, cx);
                    cx.notify();
                }
            });
        }
    }

    fn change_languages(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Languages),
    ) {
        self.change(window, cx, |settings| change(&mut settings.languages));
    }
}

/// Widths of the columns of the table.
const EXTENSIONS_COLUMN: f32 = 120.0;
const VALUE_COLUMN: f32 = 96.0;
const REMOVE_COLUMN: f32 = 30.0;

/// The Languages page: what Editor gives, Add language and the table.
pub(super) fn languages_sections(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    settings: &Settings,
) -> Vec<AnyElement> {
    let missing = settings.languages.missing();
    let add_weak = weak.clone();
    let add = Button::new("settings-language-add")
        .outline()
        .small()
        .icon(IconName::Plus)
        .label(t!("settings.languages.add"))
        .disabled(missing.is_empty())
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let mut menu = rich_menu_width(menu, 240.0);
            for language in missing.clone() {
                let weak = add_weak.clone();
                menu = menu.item(menu_choice_item(
                    language_label(language),
                    Some(language.extensions().join(" ").into()),
                    false,
                    move |window, cx| {
                        let _ = weak.update(cx, |view, cx| {
                            view.change_languages(window, cx, |languages| languages.add(language))
                        });
                    },
                ));
            }
            menu
        });
    let editor_values = t!(
        "settings.languages.description",
        size = settings.tab_size,
        spaces = match settings.insert_spaces {
            true => t!("settings.languages.spaces_lower"),
            false => t!("settings.languages.tabs_lower"),
        },
        wrap = match settings.word_wrap {
            true => t!("settings.languages.wrap_lower"),
            false => t!("settings.languages.no_wrap_lower"),
        }
    )
    .into_owned();

    let centered = |width: f32| div().w(px(width)).flex_none().flex().justify_center();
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
                        .child(t!("settings.languages.language").into_owned()),
                )
                .child(
                    div()
                        .w(px(EXTENSIONS_COLUMN))
                        .child(t!("settings.languages.extensions").into_owned()),
                )
                .child(centered(VALUE_COLUMN).child(t!("settings.languages.tab_size").into_owned()))
                .child(centered(VALUE_COLUMN).child(t!("settings.languages.spaces").into_owned()))
                .child(centered(VALUE_COLUMN).child(t!("settings.languages.wrap").into_owned()))
                .child(div().w(px(REMOVE_COLUMN))),
        );
    for (index, (language, overrides)) in settings.languages.rows.iter().copied().enumerate() {
        let set = {
            let weak = weak.clone();
            move |next: LanguageOverrides, window: &mut Window, cx: &mut App| {
                let _ = weak.update(cx, |view, cx| {
                    view.change_languages(window, cx, |languages| languages.set(language, next))
                });
            }
        };
        let size = overrides.tab_size.unwrap_or(settings.tab_size);
        let size_set = set.clone();
        let size_cell = Button::new(SharedString::from(format!(
            "settings-language-size-{index}"
        )))
        .ghost()
        .xsmall()
        .label(size.to_string())
        .dropdown_menu_with_anchor(Anchor::TopCenter, move |menu, _, _| {
            let mut menu = rich_menu_width(menu, 160.0);
            for choice in TAB_SIZES {
                let set = size_set.clone();
                menu = menu.item(menu_choice_item(
                    choice.to_string(),
                    None,
                    overrides.tab_size == Some(choice),
                    move |window, cx| {
                        set(
                            LanguageOverrides {
                                tab_size: Some(choice),
                                ..overrides
                            },
                            window,
                            cx,
                        )
                    },
                ));
            }
            let set = size_set.clone();
            menu.item(menu_choice_item(
                t!("settings.languages.inherit").into_owned(),
                None,
                overrides.tab_size.is_none(),
                move |window, cx| {
                    set(
                        LanguageOverrides {
                            tab_size: None,
                            ..overrides
                        },
                        window,
                        cx,
                    )
                },
            ))
        });
        // An inherited value is dimmed, the tab size with a dashed border (design).
        let size_cell = div()
            .min_w(px(36.0))
            .flex()
            .justify_center()
            .rounded(px(5.0))
            .border_1()
            .border_color(palette.border)
            .when(overrides.tab_size.is_none(), |cell| {
                cell.border_dashed().opacity(0.6)
            })
            .child(size_cell);
        let spaces = overrides.insert_spaces.unwrap_or(settings.insert_spaces);
        let spaces_set = set.clone();
        let spaces_cell = div()
            .when(overrides.insert_spaces.is_none(), |cell| cell.opacity(0.55))
            .child(
                TriCheckbox::new(
                    SharedString::from(format!("settings-language-spaces-{index}")),
                    match spaces {
                        true => CheckState::Checked,
                        false => CheckState::Unchecked,
                    },
                )
                .on_click(move |_, window, cx| {
                    spaces_set(
                        LanguageOverrides {
                            insert_spaces: Some(!spaces),
                            ..overrides
                        },
                        window,
                        cx,
                    )
                }),
            );
        let wrap = overrides.word_wrap.unwrap_or(settings.word_wrap);
        let wrap_set = set.clone();
        let wrap_cell = div()
            .when(overrides.word_wrap.is_none(), |cell| cell.opacity(0.55))
            .child(
                Switch::new(SharedString::from(format!(
                    "settings-language-wrap-{index}"
                )))
                .small()
                .checked(wrap)
                .on_click(move |checked, window, cx| {
                    wrap_set(
                        LanguageOverrides {
                            word_wrap: Some(*checked),
                            ..overrides
                        },
                        window,
                        cx,
                    )
                }),
            );
        let remove = weak.clone();
        table = table.child(
            h_flex()
                .h(px(34.0))
                .pl(px(12.0))
                .pr(px(4.0))
                .border_t_1()
                .border_color(palette.border)
                .child(div().flex_1().child(language_label(language)))
                .child(
                    div()
                        .w(px(EXTENSIONS_COLUMN))
                        .text_size(px(11.5))
                        .text_color(palette.fg_muted)
                        .child(language.extensions().join(" ")),
                )
                .child(centered(VALUE_COLUMN).child(size_cell))
                .child(centered(VALUE_COLUMN).child(spaces_cell))
                .child(centered(VALUE_COLUMN).child(wrap_cell))
                .child(
                    centered(REMOVE_COLUMN).child(
                        Button::new(SharedString::from(format!(
                            "settings-language-remove-{index}"
                        )))
                        .ghost()
                        .xsmall()
                        .icon(IconName::Close)
                        .on_click(move |_, window, cx| {
                            let _ = remove.update(cx, |view, cx| {
                                view.change_languages(window, cx, |languages| {
                                    languages.remove(language)
                                })
                            });
                        }),
                    ),
                ),
        );
    }
    let page = v_flex()
        .gap(px(12.0))
        .child(
            h_flex()
                .justify_between()
                .gap(px(16.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(12.0))
                        .text_color(palette.fg_muted)
                        .child(editor_values),
                )
                .child(div().flex_none().child(add)),
        )
        .child(table)
        .child(
            div()
                .text_size(px(12.0))
                .text_color(palette.fg_muted)
                .child(
                    t!(
                        "settings.languages.explain",
                        keys = crate::state::keymap::mention("toggle_wrap")
                    )
                    .into_owned(),
                ),
        );
    vec![page.into_any_element()]
}
