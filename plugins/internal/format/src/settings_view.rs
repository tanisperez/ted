//! The settings of Format the file in the Features page: Format on save and the formatters table, a
//! row per language with its command (a field, applied on Enter or when it is left), whether its
//! program is on the `PATH` and a cross to remove it, and Add language.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_ui::Palette;
use telaio_ui::components::{LabeledRow, menu_choice_item, rich_menu_width, switch_halo};

use crate::formatter::{find_program, program_name};
use crate::settings::{FormatLanguage, FormatSettings};
use crate::{FormatEvent, Formatter};

/// Width of the Status column of the formatters table.
const STATUS_COLUMN: f32 = 70.0;
/// Width of the Language column of the formatters table.
const LANGUAGE_COLUMN: f32 = 150.0;

impl Formatter {
    /// The settings in effect, given by ted at startup and each time they change.
    pub fn set_settings(
        &mut self,
        settings: FormatSettings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings == settings {
            return;
        }
        self.settings = settings;
        // The fields of an open Settings, unless they are where the change was typed.
        if !self.inputs.is_empty() && !self.inputs_match(cx) {
            self.open_settings(window, cx);
        }
        cx.notify();
    }

    fn inputs_match(&self, cx: &App) -> bool {
        self.inputs.len() == self.settings.commands.len()
            && (self.inputs.iter()).zip(&self.settings.commands).all(
                |((row, input), (other, command))| {
                    row == other && input.read(cx).value().trim() == command
                },
            )
    }

    /// Settings opened: makes the command fields, and looks for the programs on the `PATH`.
    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut inputs = Vec::new();
        for (row, command) in self.settings.commands.clone() {
            let input = cx.new(|cx| InputState::new(window, cx).default_value(command));
            cx.subscribe_in(
                &input,
                window,
                move |this, input, event: &InputEvent, window, cx| {
                    if !matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                        return;
                    }
                    let command = input.read(cx).value().trim().to_string();
                    let current = this.settings.row_command(row);
                    if current.is_some_and(|current| current != command) {
                        this.change(window, cx, |settings| settings.set(row, command));
                    }
                },
            )
            .detach();
            inputs.push((row, input));
        }
        self.inputs = inputs;
        self.check_programs();
        cx.notify();
    }

    /// Changes the settings here, and has ted save them.
    fn change(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut FormatSettings),
    ) {
        change(&mut self.settings);
        if self.inputs_match(cx) {
            self.check_programs();
        } else {
            self.open_settings(window, cx);
        }
        cx.emit(FormatEvent::SettingsChanged(self.settings.clone()));
        cx.notify();
    }

    /// Looks for the program of every formatter on the `PATH`.
    fn check_programs(&mut self) {
        self.installed = (self.settings.commands.iter())
            .map(|(_, command)| {
                let program = program_name(command);
                let found = find_program(&program).is_some();
                (program, found)
            })
            .collect();
    }

    /// Whether the program of `row`'s command is on the `PATH`, as last checked.
    fn is_installed(&self, row: FormatLanguage) -> Option<bool> {
        let command = self.settings.row_command(row)?;
        self.installed.get(&program_name(command)).copied()
    }
}

/// Its rows in the Features page.
pub fn settings_rows(
    formatter: &Entity<Formatter>,
    palette: &Palette,
    cx: &App,
) -> Vec<AnyElement> {
    let this = formatter.read(cx);
    let on_save = {
        let formatter = formatter.clone();
        let id = "settings-format-on-save";
        let switch =
            Switch::new(id)
                .checked(this.settings.on_save)
                .on_click(move |on, window, cx| {
                    let on = *on;
                    formatter.update(cx, |this, cx| {
                        this.change(window, cx, |settings| settings.on_save = on)
                    });
                });
        LabeledRow::new(
            t!("format.settings.on_save"),
            switch_halo(SharedString::from(format!("{id}-halo")), switch, palette)
                .into_any_element(),
        )
        .description(t!("format.settings.on_save_description"))
        .into_any_element()
    };
    let missing: Vec<FormatLanguage> = FormatLanguage::ALL
        .into_iter()
        .filter(|row| this.settings.row_command(*row).is_none())
        .collect();
    let add_to = formatter.clone();
    let add = Button::new("feature-format-add")
        .outline()
        .small()
        .icon(IconName::Plus)
        .label(t!("format.settings.add"))
        .disabled(missing.is_empty())
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let mut menu = rich_menu_width(menu, 260.0);
            for row in missing.clone() {
                let formatter = add_to.clone();
                menu = menu.item(menu_choice_item(
                    row.label(),
                    Some(row.default_command().into()),
                    false,
                    move |window, cx| {
                        formatter.update(cx, |this, cx| {
                            this.change(window, cx, |settings| settings.add(row))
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
                        .child(t!("format.settings.language").into_owned()),
                )
                .child(
                    div()
                        .flex_1()
                        .child(t!("format.settings.command").into_owned()),
                )
                .child(
                    div()
                        .w(px(STATUS_COLUMN))
                        .child(t!("format.settings.status").into_owned()),
                )
                .child(div().w(px(30.0))),
        );
    for (index, (row, command)) in this.settings.commands.iter().enumerate() {
        let row = *row;
        let field = match this.inputs.iter().find(|(item, _)| *item == row) {
            Some((_, input)) => telaio_ui::components::text_field(input, cx).into_any_element(),
            None => div().child(command.clone()).into_any_element(),
        };
        let status = match this.is_installed(row) {
            Some(true) => div()
                .text_color(palette.success)
                .child(t!("format.settings.installed").into_owned()),
            Some(false) => div()
                .text_color(palette.fg_subtle)
                .child(t!("format.settings.missing").into_owned()),
            None => div(),
        };
        let remove = formatter.clone();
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
                                remove.update(cx, |this, cx| {
                                    this.change(window, cx, |settings| settings.remove(row))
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
                .child(t!("format.settings.formatters").into_owned())
                .child(add),
        )
        .child(table)
        .child(
            div()
                .text_size(px(12.0))
                .text_color(palette.fg_muted)
                .child(t!("format.settings.explain").into_owned()),
        );
    vec![on_save, formatters.into_any_element()]
}
