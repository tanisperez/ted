//! The languages table of go to definition in the Features page.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use telaio_ui::Palette;
use telaio_ui::components::{CheckState, TriCheckbox, menu_choice_item, rich_menu_width};

use crate::Definitions;
use crate::settings::{DefinitionLanguage, Resolution};

/// Width of a check column of the languages table.
const CHECK_COLUMN: f32 = 110.0;

/// The languages table of go to definition: a row per language with its Full and By name checks
/// and a cross to remove it, and Add language.
pub fn settings_rows(
    definitions: &Entity<Definitions>,
    palette: &Palette,
    cx: &App,
) -> Vec<AnyElement> {
    let settings = &definitions.read(cx).settings;
    let missing: Vec<DefinitionLanguage> = DefinitionLanguage::ALL
        .into_iter()
        .filter(|row| {
            row.supported().any() && !settings.languages.iter().any(|(item, _)| item == row)
        })
        .collect();
    let add_to = definitions.clone();
    let add = Button::new("feature-definition-add")
        .outline()
        .small()
        .icon(IconName::Plus)
        .label(t!("definition.settings.add"))
        .disabled(missing.is_empty())
        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
            let mut menu = rich_menu_width(menu, 240.0);
            for row in missing.clone() {
                let definitions = add_to.clone();
                let detail = if row.supported().full {
                    t!("definition.settings.full")
                } else {
                    t!("definition.settings.by_name")
                };
                menu = menu.item(menu_choice_item(
                    row.label(),
                    Some(detail.to_lowercase().into()),
                    false,
                    move |_, cx| {
                        definitions
                            .update(cx, |this, cx| this.change(cx, |settings| settings.add(row)));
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
                        .child(t!("definition.settings.language").into_owned()),
                )
                .child(header_cell(t!("definition.settings.full").into_owned()))
                .child(header_cell(t!("definition.settings.by_name").into_owned()))
                .child(div().w(px(34.0))),
        );
    for (index, (row, resolution)) in settings.languages.iter().copied().enumerate() {
        let supported = row.supported();
        let check = |kind: &'static str, checked: bool, available: bool| -> AnyElement {
            if !available {
                return div()
                    .w(px(CHECK_COLUMN))
                    .flex()
                    .justify_center()
                    .text_size(px(11.5))
                    .text_color(palette.fg_subtle)
                    .child(t!("definition.settings.not_available").into_owned())
                    .into_any_element();
            }
            let definitions = definitions.clone();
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
                    .on_click(move |_, _, cx| {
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
                        definitions.update(cx, |this, cx| {
                            this.change(cx, |settings| settings.set(row, next))
                        });
                    }),
                )
                .into_any_element()
        };
        let remove = definitions.clone();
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
                        .on_click(move |_, _, cx| {
                            remove.update(cx, |this, cx| {
                                this.change(cx, |settings| settings.remove(row))
                            });
                        }),
                    ),
                ),
        );
    }
    vec![
        v_flex()
            .gap(px(10.0))
            .child(
                h_flex()
                    .justify_between()
                    .gap(px(16.0))
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(t!("definition.settings.languages").into_owned())
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(palette.fg_muted)
                                    .child(
                                        t!("definition.settings.languages_description")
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
                    .child(t!("definition.settings.explain").into_owned()),
            )
            .into_any_element(),
    ]
}
