//! The controls of a plugin's panel (#240): fields, lists, checks and buttons over its rows. ted
//! keeps what the user writes, and each change is an event for the plugin.

use std::collections::BTreeMap;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::*;
use gpui_kit::prelude::*;
use gpui_kit::*;
use ted_plugins::Control;
use telaio_ui::components::{
    CheckState, HoverInput, PrimaryButton, SecondaryButton, TextArea, TriCheckbox, edit_menu_area,
    input_line_height, menu_choice_item, no_input_menu, rich_menu_width, select_trigger,
};

use super::plugin_panel::{PluginPanelView, plugin_icon};
use crate::theme::Palette;

/// How long the user has to stop writing for the plugin to know.
const TYPING_PAUSE: Duration = Duration::from_millis(200);
const HEIGHT: f32 = 26.0;
const LINE_HEIGHT: f32 = 18.0;
const TEXT_SIZE: f32 = 12.5;
const LABEL_SIZE: f32 = 12.0;
/// The most lines a field shows.
const MAX_LINES: usize = 12;

/// A control on screen.
pub(crate) struct Field {
    input: Editing,
    /// What it has.
    value: String,
    /// What the plugin knows it has.
    told: String,
    /// The last value the plugin gave it.
    given: String,
}

enum Editing {
    Line(Entity<InputState>, #[allow(dead_code)] Subscription),
    Lines(Entity<TextareaState>, #[allow(dead_code)] Subscription),
    /// It is not written.
    None,
}

/// What a control has at first, if it has something.
fn given_value(control: &Control) -> Option<(&str, String)> {
    match control {
        Control::Text { id, value, .. } | Control::Choice { id, value, .. } => {
            Some((id, value.clone()))
        }
        Control::Check { id, value, .. } => Some((id, value.to_string())),
        Control::Button { .. } => None,
    }
}

impl PluginPanelView {
    /// Makes the fields follow the last content. What the user writes stays, unless the plugin
    /// gives a control another value once it knows all the user did.
    pub(super) fn sync_controls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(content) = self.content.clone() else {
            return;
        };
        let known = self.session.read(cx).answered_events() >= self.last_event;
        let controls = || content.controls.iter().flatten();
        self.fields.retain(|id, _| {
            controls().any(|control| given_value(control).is_some_and(|c| c.0 == id))
        });
        for control in controls() {
            let Some((id, given)) = given_value(control) else {
                continue;
            };
            let (is_text, lines) = match control {
                Control::Text { lines, .. } => (true, *lines),
                _ => (false, 0),
            };
            let same_kind = |field: &Field| match field.input {
                Editing::Line(..) => is_text && lines <= 1,
                Editing::Lines(..) => is_text && lines > 1,
                Editing::None => !is_text,
            };
            match self.fields.get_mut(id).filter(|field| same_kind(field)) {
                Some(field) => {
                    if !known || field.given == given || field.value != field.told {
                        continue;
                    }
                    field.given.clone_from(&given);
                    if field.value == given {
                        continue;
                    }
                    // Before the change is seen, for it not to be told as the user's.
                    field.value.clone_from(&given);
                    field.told.clone_from(&given);
                    match &field.input {
                        Editing::Line(input, _) => {
                            let input = input.clone();
                            input.update(cx, |input, cx| input.set_value(given, window, cx));
                        }
                        Editing::Lines(input, _) => {
                            let input = input.clone();
                            input.update(cx, |input, cx| input.set_value(given, window, cx));
                        }
                        Editing::None => {}
                    }
                }
                None => {
                    let input = match control {
                        Control::Text { placeholder, .. } => {
                            self.new_input(id, &given, placeholder, lines, window, cx)
                        }
                        _ => Editing::None,
                    };
                    let field = Field {
                        input,
                        value: given.clone(),
                        told: given.clone(),
                        given,
                    };
                    self.fields.insert(id.to_string(), field);
                }
            }
        }
    }

    /// Gives the focus to the first field, or to the rows, when a command asked for it.
    pub(super) fn take_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(content) = self.content.clone().filter(|_| self.wants_focus) else {
            return;
        };
        self.wants_focus = false;
        let mut fields = (content.controls.iter().flatten())
            .filter_map(|control| self.fields.get(given_value(control)?.0));
        let focus = fields.find_map(|field| match &field.input {
            Editing::Line(input, _) => Some(input.focus_handle(cx)),
            Editing::Lines(input, _) => Some(input.focus_handle(cx)),
            Editing::None => None,
        });
        focus
            .unwrap_or_else(|| self.focus_handle.clone())
            .focus(window, cx);
    }

    fn new_input(
        &self,
        id: &str,
        value: &str,
        placeholder: &str,
        lines: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Editing {
        let id = id.to_string();
        let (value, placeholder) = (value.to_string(), placeholder.to_string());
        if lines <= 1 {
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(placeholder)
                    .default_value(value)
            });
            let follow =
                cx.subscribe_in(
                    &input,
                    window,
                    move |view, input, event, _, cx| match event {
                        InputEvent::Change => {
                            let value = input.read(cx).value().to_string();
                            view.typed(&id, value, cx);
                        }
                        InputEvent::PressEnter { .. } => view.press_primary(cx),
                        _ => {}
                    },
                );
            return Editing::Line(input, follow);
        }
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(placeholder)
                .default_value(value)
        });
        let follow = cx.subscribe_in(&input, window, move |view, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let value = input.read(cx).value().to_string();
                view.typed(&id, value, cx);
            }
        });
        Editing::Lines(input, follow)
    }

    /// The user wrote in the field `id`. The plugin knows after a pause.
    fn typed(&mut self, id: &str, value: String, cx: &mut Context<Self>) {
        let Some(field) = self.fields.get_mut(id) else {
            return;
        };
        if field.value == value {
            return;
        }
        field.value = value;
        if (self.typing.as_ref()).is_some_and(|(typing, _)| typing != id) {
            self.tell_typed(cx);
        }
        let pause = cx.spawn(async move |view, cx| {
            cx.background_executor().timer(TYPING_PAUSE).await;
            let _ = view.update(cx, |view, cx| view.tell_typed(cx));
        });
        self.typing = Some((id.to_string(), pause));
    }

    /// Tells the plugin what is written and it does not know yet.
    fn tell_typed(&mut self, cx: &mut Context<Self>) {
        let Some((id, pause)) = self.typing.take() else {
            return;
        };
        // This may be its own task.
        pause.detach();
        if let Some(field) = self.fields.get(&id)
            && field.value != field.told
        {
            self.send_event(id, field.value.clone(), cx);
        }
    }

    /// Tells the plugin what the user did, with what every control has.
    pub(super) fn tell(&mut self, id: String, value: String, cx: &mut Context<Self>) {
        self.tell_typed(cx);
        self.send_event(id, value, cx);
    }

    fn send_event(&mut self, id: String, value: String, cx: &mut Context<Self>) {
        let mut values = BTreeMap::new();
        for (id, field) in &mut self.fields {
            field.told.clone_from(&field.value);
            values.insert(id.clone(), field.value.clone());
        }
        let panel = &self.source.manifest.id;
        self.last_event = self.session.update(cx, |session, cx| {
            session.event(panel, id, value, values, cx)
        });
    }

    /// A list or a check has another value.
    fn change(&mut self, id: &str, value: String, cx: &mut Context<Self>) {
        let Some(field) = self.fields.get_mut(id) else {
            return;
        };
        field.value.clone_from(&value);
        self.tell(id.to_string(), value, cx);
        cx.notify();
    }

    /// Enter in a field: the main button.
    fn press_primary(&mut self, cx: &mut Context<Self>) {
        let content = self.content.clone();
        let mut controls = content
            .iter()
            .flat_map(|content| content.controls.iter().flatten());
        let primary = controls.find_map(|control| match control {
            Control::Button {
                id,
                primary: true,
                disabled: false,
                ..
            } => Some(id.clone()),
            _ => None,
        });
        match primary {
            Some(id) => self.tell(id, String::new(), cx),
            None => self.tell_typed(cx),
        }
    }

    pub(super) fn render_controls(
        &self,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let content = self.content.clone()?;
        if content.controls.is_empty() {
            return None;
        }
        let line = |controls: &Vec<Control>, window: &mut Window, cx: &mut Context<Self>| {
            // The buttons alone in a line go to the right, as in a dialog.
            let buttons =
                (controls.iter()).all(|control| matches!(control, Control::Button { .. }));
            h_flex()
                .w_full()
                .flex_none()
                .gap(px(8.0))
                .items_end()
                .when(buttons, |line| line.justify_end().flex_wrap())
                .children(
                    (controls.iter())
                        .map(|control| self.render_control(control, palette, window, cx)),
                )
        };
        Some(
            v_flex()
                .id("plugin-controls")
                .w_full()
                .px(px(12.0))
                .py(px(10.0))
                .gap(px(9.0))
                .overflow_y_scroll()
                .children((content.controls.iter()).map(|controls| line(controls, window, cx))),
        )
    }

    fn render_control(
        &self,
        control: &Control,
        palette: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let element = |id: &str| SharedString::from(format!("plugin-control-{id}"));
        let value = |id: &str| self.fields.get(id).map_or("", |field| field.value.as_str());
        match control {
            Control::Text {
                id,
                label,
                lines,
                error,
                prefix,
                ..
            } => {
                let invalid = !error.is_empty();
                let input = match self.fields.get(id).map(|field| &field.input) {
                    Some(Editing::Line(state, _)) => {
                        let height = input_line_height(LINE_HEIGHT, window.scale_factor());
                        let mono = cx.theme().mono_font_family.clone();
                        let input = Input::new(state)
                            .context_menu(no_input_menu())
                            .px(px(9.0))
                            .py_0()
                            .map(Styled::h_full)
                            .text_size(px(TEXT_SIZE))
                            .line_height(px(height))
                            .when(!prefix.is_empty(), |input| {
                                let prefix = div()
                                    .flex_none()
                                    .text_color(palette.fg_muted)
                                    .child(prefix.clone());
                                input
                                    .font_family(mono)
                                    .text_size(px(LABEL_SIZE))
                                    .prefix(prefix)
                            });
                        edit_menu_area(state)
                            .w_full()
                            .h(px(HEIGHT))
                            .child(
                                HoverInput::new(element(id), state, input)
                                    .invalid(invalid)
                                    .h_full(),
                            )
                            .into_any_element()
                    }
                    Some(Editing::Lines(state, _)) => {
                        let lines = (*lines).min(MAX_LINES) as f32;
                        TextArea::new(state)
                            .h(px(lines * 20.0 + 14.0))
                            .into_any_element()
                    }
                    _ => div().into_any_element(),
                };
                labelled(label, palette)
                    .child(input)
                    .when(invalid, |column| {
                        column.child(
                            div()
                                .text_size(px(11.5))
                                .line_height(px(15.0))
                                .text_color(palette.danger)
                                .child(error.clone()),
                        )
                    })
                    .into_any_element()
            }
            Control::Choice {
                id, label, options, ..
            } => {
                let value = value(id).to_string();
                let (view, id) = (cx.weak_entity(), id.clone());
                let trigger = select_trigger(element(&id), palette, cx)
                    .h(px(HEIGHT))
                    .w_full()
                    .px(px(9.0))
                    .text_size(px(TEXT_SIZE));
                let on_change = move |option, _: &mut Window, cx: &mut App| {
                    let _ = view.update(cx, |view: &mut Self, cx| view.change(&id, option, cx));
                };
                let list = choice_list(trigger, value, options.clone(), on_change, palette);
                labelled(label, palette).child(list).into_any_element()
            }
            Control::Check { id, label, .. } => {
                let on = value(id) == "true";
                let state = match on {
                    true => CheckState::Checked,
                    false => CheckState::Unchecked,
                };
                let name = id.clone();
                div()
                    .flex_none()
                    .text_size(px(TEXT_SIZE))
                    .child(
                        TriCheckbox::new(element(id), state)
                            .label(label.clone())
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.change(&name, (!on).to_string(), cx)
                            })),
                    )
                    .into_any_element()
            }
            Control::Button {
                id,
                text,
                icon,
                primary,
                disabled,
            } => {
                let name = id.clone();
                let press = cx.listener(move |view: &mut Self, _: &ClickEvent, _, cx| {
                    view.tell(name.clone(), String::new(), cx)
                });
                let icon = icon.map(|icon| Icon::new(plugin_icon(icon)));
                let button = match primary {
                    true => PrimaryButton::new(element(id), text.clone())
                        .height(HEIGHT)
                        .disabled(*disabled)
                        .when_some(icon, |button, icon| button.icon(icon))
                        .on_click(press)
                        .into_any_element(),
                    false => SecondaryButton::new(element(id), text.clone())
                        .height(HEIGHT)
                        .disabled(*disabled)
                        .when_some(icon, |button, icon| button.icon(icon))
                        .on_click(press)
                        .into_any_element(),
                };
                div().flex_none().child(button).into_any_element()
            }
        }
    }
}

/// A column for a control that takes the room there is, under its label.
fn labelled(label: &str, palette: &Palette) -> Div {
    v_flex()
        .flex_1()
        .min_w_0()
        .gap(px(5.0))
        .when(!label.is_empty(), |column| {
            column.child(
                div()
                    .text_size(px(LABEL_SIZE))
                    .line_height(px(16.0))
                    .text_color(palette.fg_muted)
                    .child(label.to_string()),
            )
        })
}

/// A list that opens under `trigger` to choose one of `options`, a value and its text each.
pub(super) fn choice_list(
    trigger: Button,
    value: String,
    options: Vec<(String, String)>,
    on_change: impl Fn(String, &mut Window, &mut App) + Clone + 'static,
    palette: &Palette,
) -> impl IntoElement {
    let text = (options.iter().find(|(option, _)| *option == value))
        .map(|(_, text)| text.clone())
        .unwrap_or_default();
    let row = h_flex()
        .w_full()
        .items_center()
        .gap(px(6.0))
        .child(div().flex_1().min_w_0().truncate().child(text))
        .child(
            Icon::new(IconName::ChevronDown)
                .flex_none()
                .size(px(12.0))
                .text_color(palette.fg_subtle),
        );
    trigger
        .child(row)
        .dropdown_menu_with_anchor(Anchor::TopLeft, move |menu, _, _| {
            let mut menu = rich_menu_width(menu, 220.0).scrollable(true);
            for (option, text) in &options {
                let (on_change, chosen) = (on_change.clone(), option.clone());
                menu = menu.item(menu_choice_item(
                    text.clone(),
                    None,
                    *option == value,
                    move |window, cx| on_change(chosen.clone(), window, cx),
                ));
            }
            menu
        })
}
