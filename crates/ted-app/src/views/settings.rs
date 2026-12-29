//! The Settings modal: opened from the title bar gear and `Ctrl ,` / `Cmd ,`, closed with the
//! cross, Escape or a click outside, as Postino's (`views/settings.rs`), with its categories in
//! the same order (#208): Appearance (language, theme, mode, interface font, window), Editor (font,
//! display, cursor, occurrences, indentation), Keyboard (`views/keymap.rs`), Files, Languages, Git, Features and About.
//!
//! Every control writes `AppView::settings` and calls [`AppView::apply_settings`], which applies
//! the change at once and saves `settings.toml`: there is no Save button.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_ui::ColorTheme;
use telaio_ui::components::{
    GhostButton, LabeledRow, NumberStepper, SecondaryButton, SectionHeading, SegmentedControl,
    SegmentedItem, SettingsCategory as NavCategory, SettingsLayout, Slider, SliderEvent,
    SliderState, ThemeCard, ThemePicker, settings_dialog, switch_halo, text_field,
};
use telaio_ui::translucency::{OPACITY_RANGE, OPACITY_STEP, Translucency, round_opacity};

use crate::state::keymap;
use crate::state::launch::shorten_path;
use crate::state::locale::{self, LANGUAGES, LanguageChoice};
use crate::state::markdown_view::MarkdownView;
use crate::state::settings::{
    self, CursorShapeChoice, LineHeightChoice, MONO_FONT_SIZE_RANGE, MONO_FONT_SIZE_STEP,
    OccurrencesColor, RULERS, Settings, SettingsCategory, Startup, TAB_SIZES, ThemeChoice,
    UI_FONT_SIZE_RANGE, UI_FONT_SIZE_STEP, parse_excludes,
};
use crate::theme::{self, Palette, PaletteExt};
use telaio_editor::state::editor::set_indentation;

use super::document_icons;
use super::features::features_sections;
use super::logo::logo;
use super::root::AppView;
use super::settings_fonts::{FontSelects, font_preview, line_height};
use crate::state::features::Feature;
use telaio_editor::views::editor::EditorDisplay;
use telaio_editor::{CursorShape, OccurrenceColor};

/// Side of the app icon in the About header.
const ABOUT_ICON_SIZE: f32 = 48.0;
/// Width of the exclude patterns field.
const EXCLUDE_FIELD_WIDTH: f32 = 260.0;
/// Width of an opacity slider, and of its value beside it, wide enough for "100 %".
const OPACITY_SLIDER_WIDTH: f32 = 160.0;
const OPACITY_VALUE_WIDTH: f32 = 42.0;
/// Side of an occurrences color swatch, and width of the field of a color of the user's.
const OCCURRENCE_SWATCH_SIZE: f32 = 22.0;
const OCCURRENCE_FIELD_WIDTH: f32 = 96.0;

impl AppView {
    /// Opens the Settings modal, unless one is already open.
    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        self.settings_scroll.set_offset(Point::default());
        let excludes = self.settings.explorer_exclude.join(", ");
        let input = cx.new(|cx| InputState::new(window, cx).default_value(excludes));
        // Applied when the field is left or Enter is pressed, not on every keystroke: a pattern
        // half typed would hide and show folders while typing.
        cx.subscribe_in(
            &input,
            window,
            |view, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let excludes = parse_excludes(&input.read(cx).value());
                    view.set_excludes(excludes, window, cx);
                }
            },
        )
        .detach();
        self.exclude_input = Some(input);
        // The custom occurrences color: applied on Enter or when the field is left, when it is
        // a valid #rrggbb.
        let custom = match self.settings.occurrences_color {
            OccurrencesColor::Custom(_) => self.settings.occurrences_color.name(),
            _ => String::new(),
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("#rrggbb")
                .default_value(custom)
        });
        cx.subscribe_in(
            &input,
            window,
            |view, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur)
                    && let Some(color) = OccurrencesColor::parse(&input.read(cx).value())
                    && color != view.settings.occurrences_color
                {
                    view.change(window, cx, |settings| settings.occurrences_color = color);
                }
            },
        )
        .detach();
        self.occurrences_input = Some(input);
        self.font_selects = Some(FontSelects::new(&self.settings, window, cx));
        self.opacity_sliders = Some(OpacitySliders::new(&self.settings, window, cx));
        self.create_keymap_page(window, cx);
        self.create_git_settings(window, cx);
        if self.feature_on(Feature::Format) {
            self.create_format_inputs(window, cx);
        }
        let weak = cx.weak_entity();
        window.open_dialog(cx, move |dialog, window, _cx| {
            let weak = weak.clone();
            settings_dialog(dialog, window, move |_window, cx| {
                render_settings(weak.clone(), cx)
            })
        });
    }

    /// Applies `self.settings` everywhere it is read and saves it. Every control ends here.
    /// `Ctrl+=`, `Ctrl+-` (`delta` of one point up or down) and `Ctrl+0` (`None`): the editor
    /// font size, saved as when it is changed in Settings.
    pub(crate) fn zoom_editor(
        &mut self,
        delta: Option<f32>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let size = match delta {
            Some(delta) => (self.settings.mono_font_size + delta)
                .clamp(*MONO_FONT_SIZE_RANGE.start(), *MONO_FONT_SIZE_RANGE.end()),
            None => Settings::default().mono_font_size,
        };
        if size != self.settings.mono_font_size {
            self.settings.mono_font_size = size;
            self.apply_settings(window, cx);
        }
    }

    pub(crate) fn apply_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = &self.settings;
        theme::apply_settings(cx, settings);
        telaio_ui::ThemeChoice::from(settings.theme).apply(Some(window), cx);
        window.set_background_appearance(Translucency::window_background(settings.translucency()));
        apply_editor_settings(settings, cx);
        self.apply_languages_to_editors(cx);
        let settings = &self.settings;
        log::info!("settings changed: {settings:?}");
        settings::save_settings(settings);
        self.follow_document_icons(cx);
        self.apply_markdown_settings(cx);
        self.follow_show_whats_new(cx);
        let check_updates = self.settings.check_updates;
        self.updater.update(cx, |updater, cx| {
            updater.set_check_setting(check_updates, cx)
        });
        // Confirmations and the automatic fetch take effect at once; a new executable is
        // detected by its own setter.
        let config = super::git::git_config(&self.settings);
        self.git.update(cx, |git, _| git.set_config(config));
        cx.refresh_windows();
        cx.notify();
    }

    /// Changes one setting with `change`, then applies and saves them all.
    pub(crate) fn change(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Settings),
    ) {
        change(&mut self.settings);
        self.apply_settings(window, cx);
    }

    fn set_language(
        &mut self,
        choice: LanguageChoice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settings.language = choice;
        apply_language(choice);
        self.reload_plugin_panels(cx);
        // The one placeholder kept in an input's state: set it again in the new language.
        let commit_input = self.git.read(cx).commit_input.clone();
        commit_input.update(cx, |input, cx| {
            input.set_placeholder(t!("git.commit.placeholder"), window, cx)
        });
        if let Some(fonts) = &self.font_selects {
            fonts.refresh(&self.settings, true, window, cx);
        }
        self.apply_settings(window, cx);
    }

    /// Sets the explorer's exclude patterns and lists the explorer again, when they changed.
    fn set_excludes(&mut self, excludes: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        if excludes == self.settings.explorer_exclude {
            return;
        }
        if let Some((explorer, _)) = &self.explorer {
            explorer.update(cx, |explorer, cx| explorer.set_excludes(&excludes, cx));
        }
        self.change(window, cx, |settings| settings.explorer_exclude = excludes);
        self.reload_plugin_panels(cx);
    }

    /// Restores every default ("Reset values").
    fn reset_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let defaults = Settings::default();
        if let Some(input) = &self.exclude_input {
            let text = defaults.explorer_exclude.join(", ");
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        if let Some(input) = &self.occurrences_input {
            input.update(cx, |input, cx| input.set_value("", window, cx));
        }
        if defaults.explorer_exclude != self.settings.explorer_exclude
            && let Some((explorer, _)) = &self.explorer
        {
            explorer.update(cx, |explorer, cx| {
                explorer.set_excludes(&defaults.explorer_exclude, cx)
            });
        }
        // Not shown in the modal: kept as the file has them.
        let kept = (self.settings.log_level, self.settings.highlight_max_size_mb);
        let git_executable = self.settings.git_executable.take();
        let features = self.settings.features.clone();
        self.settings = Settings {
            log_level: kept.0,
            highlight_max_size_mb: kept.1,
            ..defaults
        };
        apply_language(self.settings.language);
        self.reload_plugin_panels(cx);
        if let Some(fonts) = &self.font_selects {
            fonts.refresh(&self.settings, true, window, cx);
        }
        self.opacity_sliders = Some(OpacitySliders::new(&self.settings, window, cx));
        self.apply_settings(window, cx);
        self.reset_keymap_page(cx);
        self.apply_keymap_change(cx);
        if let Some(page) = &self.git_settings {
            page.update(cx, |page, cx| page.refresh(window, cx));
        }
        // Back to the system's git: detect it again.
        if git_executable.is_some() {
            self.detect_git(cx);
        }
        self.apply_feature_changes(&features, window, cx);
    }

    fn set_category(&mut self, category: SettingsCategory, cx: &mut Context<Self>) {
        self.settings_category = category;
        self.reset_keymap_page(cx);
        self.settings_scroll.set_offset(Point::default());
        cx.notify();
    }
}

/// Applies the settings the editors read: tab size, spaces, line numbers and current line. Also
/// called once at startup.
pub fn apply_editor_settings(settings: &Settings, cx: &mut App) {
    set_indentation(settings.tab_size, settings.insert_spaces);
    super::languages::set_language_defaults(settings, cx);
    cx.set_global(super::usages::CodeMenu {
        definitions: settings.features.enabled(Feature::GoToDefinition),
        format: settings.features.enabled(Feature::Format),
    });
    cx.set_global(EditorDisplay {
        line_numbers: settings.line_numbers,
        current_line: settings.highlight_current_line,
        occurrences: settings.highlight_occurrences.then(|| {
            let (light, dark) = settings.occurrences_color.rgb(settings.color_theme);
            OccurrenceColor { light, dark }
        }),
        minimap: settings.features.enabled(Feature::Minimap),
        word_wrap: settings.word_wrap,
        indent_guides: settings.indent_guides,
        ruler: settings.ruler,
        vim: settings.features.enabled(Feature::Vim),
        cursor_shape: match settings.cursor_shape {
            CursorShapeChoice::Bar => CursorShape::Bar,
            CursorShapeChoice::Block => CursorShape::Block,
            CursorShapeChoice::Underline => CursorShape::Underline,
        },
        cursor_blink: settings.cursor_blink,
        line_height: line_height(settings.line_height),
        ..EditorDisplay::default()
    });
}

/// Switches the UI language process wide.
fn apply_language(choice: LanguageChoice) {
    let language = locale::resolve(choice);
    locale::apply(language);
    log::info!("language changed to {}", language.code());
}

/// The whole content of the modal, rebuilt on every frame from the view's current settings.
fn render_settings(weak: WeakEntity<AppView>, cx: &mut App) -> AnyElement {
    let Some(view) = weak.upgrade() else {
        return div().into_any_element();
    };
    let view = view.read(cx);
    let settings = view.settings.clone();
    let category = view.settings_category;
    let exclude_input = view.exclude_input.clone();
    let opacity_sliders = view.opacity_sliders.clone();
    let occurrences_input = view.occurrences_input.clone();
    let (ui_picker, mono_picker) = match &view.font_selects {
        Some(fonts) => (
            Some(fonts.ui_picker()),
            Some(fonts.mono_picker(settings.mono_font.clone().into())),
        ),
        None => (None, None),
    };
    let palette = cx.palette();
    let mono_font = cx.theme().mono_font_family.clone();

    let path_label = settings::settings_path()
        .map(|path| shorten_path(&path, std::env::home_dir().as_deref()))
        .unwrap_or_default();
    // Git leaves the list while it is off (#170).
    let shown: Vec<SettingsCategory> = SettingsCategory::ALL
        .into_iter()
        .filter(|category| {
            *category != SettingsCategory::Git || settings.features.enabled(Feature::Git)
        })
        .collect();
    let category = if shown.contains(&category) {
        category
    } else {
        SettingsCategory::Features
    };
    let categories = shown.iter().map(|category| {
        let icon = match category {
            SettingsCategory::Appearance => IconName::Palette,
            SettingsCategory::Editor => IconName::SquarePen,
            SettingsCategory::Keyboard => IconName::Keyboard,
            SettingsCategory::Languages => IconName::Languages,
            SettingsCategory::Files => IconName::Files,
            SettingsCategory::Features => IconName::Blocks,
            SettingsCategory::Git => IconName::GitBranch,
            SettingsCategory::About => IconName::Info,
        };
        NavCategory::new(icon, category.label())
    });
    let selected = shown
        .iter()
        .position(|candidate| *candidate == category)
        .unwrap_or(0);
    let select = weak.clone();
    let shown_select = shown.clone();
    let sections = match category {
        SettingsCategory::Appearance => vec![
            language_section(weak.clone(), settings.language),
            color_theme_section(weak.clone(), settings.color_theme),
            theme_section(weak.clone(), settings.theme),
            interface_section(weak.clone(), &settings, ui_picker),
            window_section(weak.clone(), &palette, &settings, opacity_sliders.as_ref()),
        ],
        SettingsCategory::Editor => vec![
            font_section(weak.clone(), &palette, &settings, mono_picker),
            display_section(weak.clone(), &palette, &settings),
            cursor_section(weak.clone(), &palette, &settings),
            occurrences_section(
                weak.clone(),
                &palette,
                &settings,
                occurrences_input.as_ref(),
                cx,
            ),
            indentation_section(weak.clone(), &palette, &settings),
        ],
        SettingsCategory::Keyboard => super::keymap::keymap_sections(
            weak.clone(),
            &palette,
            &settings.keymap,
            view.keymap_page.as_ref(),
            cx,
        ),
        SettingsCategory::Languages => {
            super::languages::languages_sections(weak.clone(), &palette, &settings)
        }
        SettingsCategory::Features => {
            let on_save = LabeledRow::new(
                t!("features.format.on_save"),
                toggle(
                    "settings-format-on-save",
                    weak.clone(),
                    &palette,
                    settings.features.format_on_save,
                    |settings, on| settings.features.format_on_save = on,
                ),
            )
            .description(t!("features.format.on_save_description"))
            .into_any_element();
            let format = super::features::format_rows(
                weak.clone(),
                &palette,
                &settings,
                on_save,
                &view.formatting.inputs,
                &|row| view.formatter_installed(row),
                cx,
            );
            features_sections(
                weak.clone(),
                &palette,
                &settings,
                markdown_rows(weak.clone(), &palette, &settings),
                Some(format),
            )
        }
        SettingsCategory::Files => {
            let mut sections = vec![
                startup_section(weak.clone(), &settings),
                folder_section(weak.clone(), &palette, &settings),
                saving_section(weak.clone(), &palette, &settings),
                explorer_section(exclude_input.as_ref(), cx),
            ];
            if document_icons::SUPPORTED {
                sections.push(default_app_section(weak.clone(), &palette, &settings));
            }
            sections
        }
        SettingsCategory::Git => view
            .git_settings
            .as_ref()
            .map(|page| telaio_git_ui::GitSettings::sections(page, cx))
            .unwrap_or_default(),
        SettingsCategory::About => {
            vec![
                about_header(weak.clone(), &palette, &mono_font),
                about_updates(weak.clone(), &settings, view.updater_enabled(cx), &palette),
            ]
        }
    };

    let layout = SettingsLayout::new("settings")
        .scroll_handle(view.settings_scroll.clone())
        .title(t!("settings.title"))
        .categories(categories)
        .selected(selected)
        .on_select(move |index, _, cx| {
            if let Some(&category) = shown_select.get(index) {
                let _ = select.update(cx, |view, cx| view.set_category(category, cx));
            }
        })
        .nav_footer(
            v_flex()
                .child(t!("settings.saved_to"))
                .child(div().font_family(mono_font).child(path_label)),
        )
        .heading(category.label())
        .sections(sections);
    if category == SettingsCategory::About {
        layout
            .footer(
                if view.updater_enabled(cx) {
                    t!("settings.about.footer_updater")
                } else {
                    t!("settings.about.footer")
                },
                div(),
            )
            .into_any_element()
    } else {
        layout
            .footer(
                t!("settings.footer.applied"),
                GhostButton::new("settings-reset", t!("settings.footer.reset")).on_click(
                    move |_, window, cx| {
                        let _ = weak.update(cx, |view, cx| view.reset_settings(window, cx));
                    },
                ),
            )
            .into_any_element()
    }
}

/// The Updates section of About (#99): the automatic check and a check now, only in a copy that
/// has the in-app updater, and What's new after an update, in every copy (#208).
fn about_updates(
    weak: WeakEntity<AppView>,
    settings: &Settings,
    updater: bool,
    palette: &Palette,
) -> AnyElement {
    let whats_new = toggle(
        "settings-show-whats-new",
        weak.clone(),
        palette,
        settings.show_whats_new,
        |settings, on| settings.show_whats_new = on,
    );
    let whats_new = LabeledRow::new(t!("settings.about.show_whats_new"), whats_new)
        .description(t!("settings.about.show_whats_new_description"));
    let section = v_flex()
        .gap(px(14.0))
        .child(SectionHeading::new(t!("update.setting.title")));
    if !updater {
        return section.child(whats_new).into_any_element();
    }
    let check = switch("settings-check-updates", settings.check_updates, palette, {
        let weak = weak.clone();
        move |on, window, cx| {
            let _ = weak.update(cx, |view, cx| {
                view.settings.check_updates = on;
                view.apply_settings(window, cx);
            });
        }
    });
    let now = SecondaryButton::new("settings-check-updates-now", t!("update.setting.check_now"))
        .icon(Icon::new(IconName::RefreshCw))
        .on_click(move |_, window, cx| {
            let _ = weak.update(cx, |view, cx| view.check_for_updates_manually(window, cx));
        });
    section
        .child(
            LabeledRow::new(t!("update.setting.check"), check)
                .description(t!("update.setting.check_description")),
        )
        .child(whats_new)
        .child(LabeledRow::new(t!("update.check_for_updates"), now))
        .into_any_element()
}

/// The About header: telaio's (`telaio_app::about::header`), with ted's icon in place of the
/// initial in a square, as the design draws it. Release notes opens the What's new tab (#208).
fn about_header(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    mono_font: &SharedString,
) -> AnyElement {
    let identity = ted_cli::display_identity();
    let repository = identity.repository;
    h_flex()
        .items_center()
        .gap(px(14.0))
        .child(logo(ABOUT_ICON_SIZE))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(3.0))
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(identity.name),
                )
                .child(
                    // Wraps instead of running under the buttons when the platform does not fit.
                    h_flex()
                        .flex_wrap()
                        .gap(px(4.0))
                        .text_color(palette.fg_muted)
                        .child(t!("settings.about.version"))
                        .child(
                            div()
                                .font_family(mono_font.clone())
                                .text_color(palette.fg)
                                .child(identity.version),
                        )
                        .child(format!("\u{b7} {}", platform_label())),
                )
                .child(
                    h_flex()
                        .gap(px(4.0))
                        .text_size(px(12.0))
                        .text_color(palette.fg_muted)
                        .child(t!("settings.about.design_system"))
                        .child(
                            div()
                                .id("about-telaio")
                                .cursor_pointer()
                                .text_color(palette.accent_text)
                                .hover(|style| style.underline())
                                .child("telaio")
                                .on_click(|_, _, cx| cx.open_url(telaio_ui::REPOSITORY)),
                        )
                        .child(
                            div()
                                .font_family(mono_font.clone())
                                .child(telaio_ui::VERSION),
                        ),
                ),
        )
        .child(
            h_flex()
                .flex_none()
                .gap(px(6.0))
                .child(
                    SecondaryButton::new("about-release-notes", t!("settings.about.release_notes"))
                        .icon(Icon::new(IconName::FileText))
                        .on_click(move |_, window, cx| {
                            window.close_dialog(cx);
                            let _ = weak.update(cx, |view, cx| view.open_whats_new(window, cx));
                        }),
                )
                .child(
                    SecondaryButton::new("about-github", "GitHub")
                        .icon(Icon::new(IconName::Github))
                        .on_click(move |_, _, cx| cx.open_url(repository)),
                ),
        )
        .into_any_element()
}

/// The OS and architecture as the About header shows them, for example "Linux x86_64".
fn platform_label() -> String {
    let os = match std::env::consts::OS {
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        other => other,
    };
    format!("{os} {}", std::env::consts::ARCH)
}

/// "Language": Automatic (with the language it resolves to) and each language in itself.
fn language_section(weak: WeakEntity<AppView>, current: LanguageChoice) -> AnyElement {
    let auto = t!(
        "settings.language.auto",
        language = locale::resolve(LanguageChoice::Auto).native_name()
    )
    .into_owned();
    let choices = [
        (LanguageChoice::Auto, auto),
        (LanguageChoice::En, LANGUAGES[0].native_name().to_string()),
        (LanguageChoice::Es, LANGUAGES[1].native_name().to_string()),
    ];
    let mut control = SegmentedControl::new("settings-language");
    for (choice, label) in choices {
        let weak = weak.clone();
        control = control.item(
            SegmentedItem::new(label)
                .selected(choice == current)
                .on_click(move |window, cx| {
                    let _ = weak.update(cx, |view, cx| view.set_language(choice, window, cx));
                }),
        );
    }
    v_flex()
        .gap(px(14.0))
        .child(SectionHeading::new(t!("settings.language.title")))
        .child(LabeledRow::new(t!("settings.language.label"), control))
        .into_any_element()
}

/// "Mode": the three theme mode cards.
fn theme_section(weak: WeakEntity<AppView>, current: ThemeChoice) -> AnyElement {
    let cards = [
        (ThemeChoice::System, "system"),
        (ThemeChoice::Light, "light"),
        (ThemeChoice::Dark, "dark"),
    ]
    .map(|(choice, id)| {
        let weak = weak.clone();
        ThemeCard::new(
            SharedString::from(format!("settings-theme-{id}")),
            choice.into(),
        )
        .selected(choice == current)
        .on_click(move |_, window, cx| {
            let _ = weak.update(cx, |view, cx| {
                view.change(window, cx, |settings| settings.theme = choice)
            });
        })
    });
    v_flex()
        .gap(px(10.0))
        .child(
            SectionHeading::new(t!("settings.theme.title"))
                .description(t!("settings.theme.description")),
        )
        .child(h_flex().gap(px(12.0)).children(cards))
        .into_any_element()
}

/// "Theme": telaio's theme picker, a card per color theme (#200).
fn color_theme_section(weak: WeakEntity<AppView>, current: ColorTheme) -> AnyElement {
    v_flex()
        .gap(px(10.0))
        .child(
            SectionHeading::new(t!("settings.color_theme.title"))
                .description(t!("settings.color_theme.description")),
        )
        .child(ThemePicker::new("settings-color-theme", current).on_select(
            move |theme, window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    view.change(window, cx, |settings| settings.color_theme = theme)
                });
            },
        ))
        .into_any_element()
}

/// "Interface": the UI font and its size.
fn interface_section(
    weak: WeakEntity<AppView>,
    settings: &Settings,
    picker: Option<AnyElement>,
) -> AnyElement {
    let stepper = size_stepper(
        "settings-ui-size",
        settings.ui_font_size,
        UI_FONT_SIZE_STEP,
        UI_FONT_SIZE_RANGE.clone().into_inner(),
        move |size, window, cx| {
            let _ = weak.update(cx, |view, cx| {
                view.change(window, cx, |settings| settings.ui_font_size = size)
            });
        },
    );
    v_flex()
        .gap(px(14.0))
        .child(SectionHeading::new(t!("settings.interface.title")))
        .when_some(picker, |section, picker| {
            section.child(
                LabeledRow::new(t!("settings.font"), picker)
                    .description(t!("settings.interface.font_description")),
            )
        })
        .child(LabeledRow::new(t!("settings.font_size"), stepper))
        .into_any_element()
}

/// "Window": the corners on Linux (#209) and the transparency (#212), whose rows show only while it
/// is on.
fn window_section(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    settings: &Settings,
    sliders: Option<&OpacitySliders>,
) -> AnyElement {
    let opacity = |label: SharedString, state: &Entity<SliderState>, value: f32| {
        LabeledRow::new(
            label.clone(),
            h_flex()
                .gap(px(10.0))
                .child(
                    div()
                        .w(px(OPACITY_SLIDER_WIDTH))
                        .child(Slider::new(state).accessibility_label(label)),
                )
                .child(
                    div()
                        .w(px(OPACITY_VALUE_WIDTH))
                        .text_right()
                        .child(format!("{:.0} %", value * 100.0)),
                ),
        )
    };
    v_flex()
        .gap(px(14.0))
        .child(SectionHeading::new(t!("settings.window.title")))
        .when(cfg!(target_os = "linux"), |section| {
            section.child(
                LabeledRow::new(
                    t!("settings.window.corners"),
                    toggle(
                        "settings-rounded-corners",
                        weak.clone(),
                        palette,
                        settings.rounded_corners,
                        |settings, on| settings.rounded_corners = on,
                    ),
                )
                .description(t!("settings.window.corners_description")),
            )
        })
        .child(
            LabeledRow::new(
                t!("settings.window.transparency"),
                toggle(
                    "settings-transparency",
                    weak.clone(),
                    palette,
                    settings.transparency,
                    |settings, on| settings.transparency = on,
                ),
            )
            .description(t!("settings.window.transparency_description")),
        )
        .when_some(
            sliders.filter(|_| settings.transparency),
            |section, sliders| {
                section
                    .child(opacity(
                        t!("settings.window.frame_opacity").into(),
                        &sliders.frame,
                        settings.frame_opacity,
                    ))
                    .child(opacity(
                        t!("settings.window.editor_opacity").into(),
                        &sliders.editor,
                        settings.editor_opacity,
                    ))
                    .child(
                        LabeledRow::new(
                            t!("settings.window.blur"),
                            toggle(
                                "settings-background-blur",
                                weak,
                                palette,
                                settings.background_blur,
                                |settings, on| settings.background_blur = on,
                            ),
                        )
                        .description(t!("settings.window.blur_description")),
                    )
            },
        )
        .into_any_element()
}

/// The two opacity sliders of Settings, made each time it opens.
#[derive(Clone)]
pub(crate) struct OpacitySliders {
    frame: Entity<SliderState>,
    editor: Entity<SliderState>,
    _subscriptions: Rc<[Subscription; 2]>,
}

impl OpacitySliders {
    fn new(settings: &Settings, window: &mut Window, cx: &mut Context<AppView>) -> Self {
        let (frame, frame_changes) =
            opacity_slider(settings.frame_opacity, window, cx, |settings, value| {
                settings.frame_opacity = value
            });
        let (editor, editor_changes) =
            opacity_slider(settings.editor_opacity, window, cx, |settings, value| {
                settings.editor_opacity = value
            });
        Self {
            frame,
            editor,
            _subscriptions: Rc::new([frame_changes, editor_changes]),
        }
    }
}

/// A slider at `value` that gives `set` each new one, applied while it moves.
fn opacity_slider(
    value: f32,
    window: &mut Window,
    cx: &mut Context<AppView>,
    set: fn(&mut Settings, f32),
) -> (Entity<SliderState>, Subscription) {
    let state = cx.new(|_| {
        SliderState::new()
            .min(*OPACITY_RANGE.start())
            .max(*OPACITY_RANGE.end())
            .step(OPACITY_STEP)
            .default_value(value)
    });
    let changes = cx.subscribe_in(
        &state,
        window,
        move |view, _, event: &SliderEvent, window, cx| {
            if let SliderEvent::Change(value) = event {
                let value = round_opacity(value.start());
                view.change(window, cx, |settings| set(settings, value));
            }
        },
    );
    (state, changes)
}

/// "Font": the editor font, its size, the line height and a preview of the three.
fn font_section(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    settings: &Settings,
    picker: Option<AnyElement>,
) -> AnyElement {
    let size = weak.clone();
    let stepper = size_stepper(
        "settings-mono-size",
        settings.mono_font_size,
        MONO_FONT_SIZE_STEP,
        MONO_FONT_SIZE_RANGE.clone().into_inner(),
        move |value, window, cx| {
            let _ = size.update(cx, |view, cx| {
                view.change(window, cx, |settings| settings.mono_font_size = value)
            });
        },
    );
    let mut heights = SegmentedControl::new("settings-line-height");
    for choice in LineHeightChoice::ALL {
        let weak = weak.clone();
        heights = heights.item(
            SegmentedItem::new(choice.label())
                .selected(choice == settings.line_height)
                .on_click(move |window, cx| {
                    let _ = weak.update(cx, |app, cx| {
                        app.change(window, cx, |settings| settings.line_height = choice)
                    });
                }),
        );
    }
    v_flex()
        .gap(px(14.0))
        .child(SectionHeading::new(t!("settings.font.title")))
        .when_some(picker, |section, picker| {
            section.child(
                LabeledRow::new(t!("settings.font.mono"), picker)
                    .description(t!("settings.font.mono_description")),
            )
        })
        .child(LabeledRow::new(t!("settings.font_size"), stepper))
        .child(
            LabeledRow::new(t!("settings.font.line_height"), heights)
                .description(t!("settings.font.line_height_description")),
        )
        .child(font_preview(settings, palette))
        .into_any_element()
}

/// "Display": line numbers, the current line, indent guides, the ruler and word wrap.
fn display_section(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    settings: &Settings,
) -> AnyElement {
    v_flex()
        .gap(px(14.0))
        .child(SectionHeading::new(t!("settings.text.title")))
        .child(LabeledRow::new(
            t!("settings.text.line_numbers"),
            toggle(
                "settings-line-numbers",
                weak.clone(),
                palette,
                settings.line_numbers,
                |settings, on| settings.line_numbers = on,
            ),
        ))
        .child(LabeledRow::new(
            t!("settings.text.current_line"),
            toggle(
                "settings-current-line",
                weak.clone(),
                palette,
                settings.highlight_current_line,
                |settings, on| settings.highlight_current_line = on,
            ),
        ))
        .child(LabeledRow::new(
            t!("settings.text.indent_guides"),
            toggle(
                "settings-indent-guides",
                weak.clone(),
                palette,
                settings.indent_guides,
                |settings, on| settings.indent_guides = on,
            ),
        ))
        .child(
            LabeledRow::new(t!("settings.text.ruler"), {
                let mut rulers = SegmentedControl::new("settings-ruler");
                for column in RULERS {
                    let weak = weak.clone();
                    let label = match column {
                        0 => t!("settings.text.ruler_off").into_owned(),
                        column => column.to_string(),
                    };
                    rulers = rulers.item(
                        SegmentedItem::new(label)
                            .selected(column == settings.ruler)
                            .on_click(move |window, cx| {
                                let _ = weak.update(cx, |app, cx| {
                                    app.change(window, cx, |settings| settings.ruler = column)
                                });
                            }),
                    );
                }
                rulers
            })
            .description(t!("settings.text.ruler_description")),
        )
        .child(
            LabeledRow::new(
                t!("settings.text.word_wrap"),
                toggle(
                    "settings-word-wrap",
                    weak,
                    palette,
                    settings.word_wrap,
                    |settings, on| settings.word_wrap = on,
                ),
            )
            .description(t!(
                "settings.text.word_wrap_description",
                keys = keymap::mention("toggle_wrap")
            )),
        )
        .into_any_element()
}

/// "Cursor": its shape and whether it blinks (#195).
fn cursor_section(weak: WeakEntity<AppView>, palette: &Palette, settings: &Settings) -> AnyElement {
    v_flex()
        .gap(px(14.0))
        .child(SectionHeading::new(t!("settings.cursor.title")))
        .child(
            LabeledRow::new(
                t!("settings.text.cursor_shape"),
                cursor_shapes(weak.clone(), settings.cursor_shape),
            )
            .description(t!("settings.text.cursor_shape_description")),
        )
        .child(
            LabeledRow::new(
                t!("settings.text.cursor_blink"),
                toggle(
                    "settings-cursor-blink",
                    weak,
                    palette,
                    settings.cursor_blink,
                    |settings, on| settings.cursor_blink = on,
                ),
            )
            .description(t!("settings.text.cursor_blink_description")),
        )
        .into_any_element()
}

/// "Occurrences": whether selecting a word marks the others, and in which color (#133).
fn occurrences_section(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    settings: &Settings,
    occurrences_input: Option<&Entity<InputState>>,
    cx: &App,
) -> AnyElement {
    v_flex()
        .gap(px(14.0))
        .child(SectionHeading::new(t!("settings.occurrences.title")))
        .child(
            LabeledRow::new(
                t!("settings.text.occurrences"),
                toggle(
                    "settings-occurrences",
                    weak.clone(),
                    palette,
                    settings.highlight_occurrences,
                    |settings, on| settings.highlight_occurrences = on,
                ),
            )
            .description(t!("settings.text.occurrences_description")),
        )
        .child(
            LabeledRow::new(
                t!("settings.text.occurrences_color"),
                occurrences_colors(weak, palette, settings, occurrences_input, cx),
            )
            .description(t!("settings.text.occurrences_color_description")),
        )
        .into_any_element()
}

/// The shapes of the cursor, as a segmented control (#195).
fn cursor_shapes(weak: WeakEntity<AppView>, current: CursorShapeChoice) -> SegmentedControl {
    let mut control = SegmentedControl::new("settings-cursor-shape");
    for shape in CursorShapeChoice::ALL {
        let weak = weak.clone();
        control = control.item(
            SegmentedItem::new(shape.label())
                .selected(shape == current)
                .on_click(move |window, cx| {
                    let _ = weak.update(cx, |app, cx| {
                        app.change(window, cx, |settings| settings.cursor_shape = shape)
                    });
                }),
        );
    }
    control
}

/// The settings of the Markdown preview, under its card in Features (#170): the view a Markdown
/// file opens with and whether the preview follows the editor.
fn markdown_rows(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    settings: &Settings,
) -> Vec<AnyElement> {
    let mut views = SegmentedControl::new("settings-markdown-view");
    for view in MarkdownView::ALL {
        let weak = weak.clone();
        views = views.item(
            SegmentedItem::new(view.label())
                .selected(view == settings.markdown_view)
                .on_click(move |window, cx| {
                    let _ = weak.update(cx, |app, cx| {
                        app.change(window, cx, |settings| settings.markdown_view = view)
                    });
                }),
        );
    }
    vec![
        LabeledRow::new(t!("settings.markdown.view"), views).into_any_element(),
        LabeledRow::new(
            t!("settings.markdown.sync_scroll"),
            toggle(
                "settings-markdown-sync",
                weak,
                palette,
                settings.markdown_sync_scroll,
                |settings, on| settings.markdown_sync_scroll = on,
            ),
        )
        .description(t!("settings.markdown.sync_scroll_description"))
        .into_any_element(),
    ]
}

/// "Indentation": the tab size and whether Tab inserts spaces.
fn indentation_section(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    settings: &Settings,
) -> AnyElement {
    let mut sizes = SegmentedControl::new("settings-tab-size");
    for size in TAB_SIZES {
        let weak = weak.clone();
        sizes = sizes.item(
            SegmentedItem::new(size.to_string())
                .selected(size == settings.tab_size)
                .on_click(move |window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        view.change(window, cx, |settings| settings.tab_size = size)
                    });
                }),
        );
    }
    v_flex()
        .gap(px(14.0))
        .child(SectionHeading::new(t!("settings.indent.title")))
        .child(LabeledRow::new(t!("settings.indent.tab_size"), sizes))
        .child(
            LabeledRow::new(
                t!("settings.indent.insert_spaces"),
                toggle(
                    "settings-insert-spaces",
                    weak,
                    palette,
                    settings.insert_spaces,
                    |settings, on| settings.insert_spaces = on,
                ),
            )
            .description(t!("settings.indent.insert_spaces_description")),
        )
        .into_any_element()
}

/// "Saving": the whitespace cleanup done on save.
fn saving_section(weak: WeakEntity<AppView>, palette: &Palette, settings: &Settings) -> AnyElement {
    v_flex()
        .gap(px(14.0))
        .child(SectionHeading::new(t!("settings.saving.title")))
        .child(LabeledRow::new(
            t!("settings.saving.trim"),
            toggle(
                "settings-trim",
                weak.clone(),
                palette,
                settings.trim_trailing_whitespace,
                |settings, on| settings.trim_trailing_whitespace = on,
            ),
        ))
        .child(LabeledRow::new(
            t!("settings.saving.final_newline"),
            toggle(
                "settings-final-newline",
                weak,
                palette,
                settings.insert_final_newline,
                |settings, on| settings.insert_final_newline = on,
            ),
        ))
        .into_any_element()
}

/// "Startup": what ted shows when it starts without a path.
fn startup_section(weak: WeakEntity<AppView>, settings: &Settings) -> AnyElement {
    let startup = settings.startup;
    let mut control = SegmentedControl::new("settings-startup");
    for choice in Startup::ALL {
        let weak = weak.clone();
        control = control.item(
            SegmentedItem::new(choice.label())
                .selected(choice == startup)
                .on_click(move |window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        view.settings.startup = choice;
                        view.apply_settings(window, cx);
                    });
                }),
        );
    }
    v_flex()
        .gap(px(14.0))
        .child(SectionHeading::new(t!("settings.startup.title")))
        .child(
            LabeledRow::new(t!("settings.startup.label"), control)
                .description(t!("settings.startup.description")),
        )
        .into_any_element()
}

/// "Opening a folder": whether its tabs come back (#214).
fn folder_section(weak: WeakEntity<AppView>, palette: &Palette, settings: &Settings) -> AnyElement {
    v_flex()
        .gap(px(14.0))
        .child(SectionHeading::new(t!("settings.folder.title")))
        .child(
            LabeledRow::new(
                t!("settings.folder.restore_tabs"),
                toggle(
                    "settings-restore-tabs",
                    weak,
                    palette,
                    settings.restore_tabs,
                    |settings, on| settings.restore_tabs = on,
                ),
            )
            .description(t!("settings.folder.restore_tabs_description")),
        )
        .into_any_element()
}

/// "Default app", Linux only: ted's icon on the files it opens by default.
fn default_app_section(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    settings: &Settings,
) -> AnyElement {
    v_flex()
        .gap(px(14.0))
        .child(SectionHeading::new(t!("settings.default_app.title")))
        .child(
            LabeledRow::new(
                t!("settings.default_app.icons"),
                toggle(
                    "settings-document-icons",
                    weak,
                    palette,
                    settings.document_icons,
                    |settings, on| settings.document_icons = on,
                ),
            )
            .description(t!("settings.default_app.icons_description")),
        )
        .into_any_element()
}

/// "Explorer": the exclude patterns, one text field.
fn explorer_section(input: Option<&Entity<InputState>>, cx: &App) -> AnyElement {
    let field = match input {
        Some(input) => div()
            .w(px(EXCLUDE_FIELD_WIDTH))
            .child(text_field(input, cx))
            .into_any_element(),
        None => div().into_any_element(),
    };
    v_flex()
        .gap(px(14.0))
        .child(SectionHeading::new(t!("settings.explorer.title")))
        .child(
            LabeledRow::new(t!("settings.explorer.exclude"), field)
                .description(t!("settings.explorer.exclude_description")),
        )
        .into_any_element()
}

/// The swatches of the occurrences color presets and the field of a color of the user's, dimmed
/// while the occurrences are off (#133).
fn occurrences_colors(
    weak: WeakEntity<AppView>,
    palette: &Palette,
    settings: &Settings,
    input: Option<&Entity<InputState>>,
    cx: &App,
) -> impl IntoElement {
    let dark = cx.theme().is_dark();
    let current = settings.occurrences_color;
    let ring = palette.accent_text;
    let surface = palette.overlay;
    let swatches = OccurrencesColor::PRESETS.map(|color| {
        let (light, dark_rgb) = color.rgb(settings.color_theme);
        let fill: Hsla = rgb(if dark { dark_rgb } else { light }).into();
        let selected = color == current;
        let weak = weak.clone();
        div()
            .id(SharedString::from(format!(
                "settings-occurrences-{}",
                color.name()
            )))
            .size(px(OCCURRENCE_SWATCH_SIZE))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(fill)
            .cursor_pointer()
            .when(selected, |swatch| {
                // A ring around it, with the dialog's color between them.
                swatch
                    .border_2()
                    .border_color(surface)
                    .shadow(vec![BoxShadow {
                        color: ring,
                        offset: point(px(0.0), px(0.0)),
                        blur_radius: px(0.0),
                        spread_radius: px(2.0),
                        inset: false,
                    }])
                    .child(
                        Icon::new(IconName::Check)
                            .with_size(px(13.0))
                            .text_color(gpui_kit::white()),
                    )
            })
            .tooltip(move |window, cx| {
                Tooltip::new(SharedString::from(occurrences_color_label(color))).build(window, cx)
            })
            .on_click(move |_, window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    view.change(window, cx, |settings| settings.occurrences_color = color)
                });
            })
    });
    let field = input.map(|input| {
        div()
            .w(px(OCCURRENCE_FIELD_WIDTH))
            .child(text_field(input, cx))
    });
    h_flex()
        .gap(px(14.0))
        .items_center()
        .when(!settings.highlight_occurrences, |row| row.opacity(0.45))
        .child(h_flex().gap(px(10.0)).children(swatches))
        .children(field)
}

/// The name of a preset in its tooltip.
fn occurrences_color_label(color: OccurrencesColor) -> String {
    match color {
        OccurrencesColor::Theme => t!("settings.text.color_theme").into_owned(),
        OccurrencesColor::Amber => t!("settings.text.color_amber").into_owned(),
        OccurrencesColor::Teal => t!("settings.text.color_teal").into_owned(),
        OccurrencesColor::Pink => t!("settings.text.color_pink").into_owned(),
        OccurrencesColor::Custom(_) => color.name(),
    }
}

/// A switch in its halo that sets one boolean setting.
fn toggle(
    id: &'static str,
    weak: WeakEntity<AppView>,
    palette: &Palette,
    checked: bool,
    set: fn(&mut Settings, bool),
) -> impl IntoElement {
    switch_halo(
        SharedString::from(format!("{id}-halo")),
        Switch::new(id)
            .checked(checked)
            .on_click(move |checked, window, cx| {
                let on = *checked;
                let _ = weak.update(cx, |view, cx| {
                    view.change(window, cx, |settings| set(settings, on))
                });
            }),
        palette,
    )
}

/// A font size stepper, `-`, the size in px and `+`, within `range`.
fn size_stepper(
    id: &'static str,
    value: f32,
    step: f32,
    range: (f32, f32),
    on_change: impl Fn(f32, &mut Window, &mut App) + 'static,
) -> NumberStepper {
    NumberStepper::new(id, value)
        .step(step)
        .range(range.0, range.1)
        .format(format_size)
        .on_change(on_change)
}

/// `12.5 px`, with a decimal comma in Spanish.
fn format_size(value: f32) -> String {
    let number = value.to_string();
    if rust_i18n::locale().starts_with("es") {
        format!("{} px", number.replace('.', ","))
    } else {
        format!("{number} px")
    }
}

/// A switch in its halo.
pub(crate) fn switch(
    id: &'static str,
    checked: bool,
    palette: &Palette,
    on_change: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> AnyElement {
    switch_halo(
        SharedString::from(format!("{id}-halo")),
        Switch::new(id)
            .checked(checked)
            .on_click(move |checked, window, cx| on_change(*checked, window, cx)),
        palette,
    )
    .into_any_element()
}
