//! The bar of icon buttons under the title of a plugin's panel (#256). The plugin says what is in it.
//! Looking again, running the selected row and closing every row are ted's.

use gpui_kit::assets::IconName;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use rust_i18n::t;
use ted_plugins::{Action, BarItem, Row};
use telaio_ui::components::{IconButton, vertical_divider};

use super::plugin_panel::{PluginPanelView, plugin_icon};
use super::tasks::TaskKey;
use crate::theme::Palette;

const BAR_HEIGHT: f32 = 34.0;
const BUTTON_SIZE: f32 = 26.0;
const ICON_SIZE: f32 = 15.0;
const DIVIDER_HEIGHT: f32 = 16.0;

/// What the plugin calls a button of ted, or what ted does.
fn named(text: &str, own: impl Into<SharedString>) -> SharedString {
    match text.is_empty() {
        true => own.into(),
        false => text.to_string().into(),
    }
}

impl PluginPanelView {
    /// Whether the bar has the button to look again, which the title has without one.
    pub(super) fn bar_refreshes(&self) -> bool {
        (self.content.as_ref()).is_some_and(|content| {
            (content.bar.iter()).any(|item| matches!(item, BarItem::Refresh { .. }))
        })
    }

    pub(super) fn render_bar(&self, palette: &Palette, cx: &mut Context<Self>) -> Option<Div> {
        let content = self.content.clone()?;
        if content.bar.is_empty() {
            return None;
        }
        let items: Vec<_> = (content.bar.iter().enumerate())
            .map(|(index, item)| self.render_bar_item(index, item, palette, cx))
            .collect();
        Some(
            h_flex()
                .w_full()
                .h(px(BAR_HEIGHT))
                .flex_none()
                .px(px(8.0))
                .gap(px(2.0))
                .items_center()
                .border_b_1()
                .border_color(palette.border)
                .children(items),
        )
    }

    fn render_bar_item(
        &self,
        index: usize,
        item: &BarItem,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = |icon: Icon, text: SharedString| {
            IconButton::new(("plugin-bar", index), icon)
                .icon_size(ICON_SIZE)
                .box_size(BUTTON_SIZE)
                .tooltip(text)
        };
        match item {
            BarItem::Separator => div()
                .flex_none()
                .mx(px(4.0))
                .child(vertical_divider(DIVIDER_HEIGHT, palette))
                .into_any_element(),
            BarItem::Space => div().flex_1().into_any_element(),
            BarItem::Button {
                icon,
                text,
                action,
                pressed,
                disabled,
            } => {
                let action = action.clone();
                button(plugin_icon(*icon).into(), text.clone().into())
                    .selected(*pressed)
                    .disabled(*disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.act(action.clone(), window, cx);
                    }))
                    .into_any_element()
            }
            BarItem::Refresh { text } => {
                let text = named(text, t!("plugins.panel.refresh"));
                button(IconName::RefreshCw.into(), text)
                    .on_click(cx.listener(|view, _, _, cx| view.refresh(cx)))
                    .into_any_element()
            }
            BarItem::Fold { text } => {
                let text = named(text, t!("plugins.panel.fold"));
                button(IconName::ChevronsDownUp.into(), text)
                    .on_click(cx.listener(|view, _, _, cx| view.fold_all(cx)))
                    .into_any_element()
            }
            BarItem::Run { text } => {
                let run = match self.selected_action(cx) {
                    Some(Action::Run(run)) => Some(run),
                    _ => None,
                };
                let text = named(text, t!("plugins.panel.run_selected"));
                let Some(run) = run else {
                    return button(IconName::Play.into(), text)
                        .disabled(true)
                        .into_any_element();
                };
                let key = TaskKey {
                    panel: self.source.key(),
                    run: run.clone(),
                };
                let running = self.tasks.read(cx).find_running(&key).is_some();
                match running {
                    true => button(IconName::Square.into(), t!("tasks.stop").into())
                        .tint(palette.danger),
                    false => button(IconName::Play.into(), text).tint(palette.success),
                }
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.act(Action::Run(run.clone()), window, cx);
                }))
                .into_any_element()
            }
        }
    }

    /// What the row with the cursor does.
    fn selected_action(&self, cx: &App) -> Option<Action> {
        self.item(self.cursor?, cx)?.action
    }

    /// Closes every row.
    fn fold_all(&mut self, cx: &mut Context<Self>) {
        let Some(content) = self.content.clone() else {
            return;
        };
        self.change_rows(|view| {
            for row in &content.rows {
                if let Row::Item(item) = row
                    && item.branch
                {
                    view.folds.insert(item.key.clone(), false);
                }
            }
        });
        cx.notify();
    }
}
