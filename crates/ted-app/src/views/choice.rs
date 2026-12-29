//! A small modal question with several answers ("Save the changes?": Save, Don't save, Cancel),
//! in telaio's shared modal frame, so it looks like the rest of the app instead of the platform's
//! plain prompt. The answer comes back through a channel, for code that awaits it.
//!
//! One button has the keyboard focus, drawn with a ring: the suggested one when there is one.
//! Left and Right move it (without wrapping around), Tab and Shift+Tab too, and Enter presses it
//! (#147). With no suggested answer nothing has it until an arrow is pressed, so Enter alone does
//! not delete anything.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::*;
use telaio_ui::components::{
    DangerButton, InlineMessage, InlineMessageKind, ModalPlacement, PrimaryButton, SecondaryButton,
    framed_dialog, modal_body, modal_footer, modal_header, modal_header_with_icon,
};

use crate::theme::metrics::MODAL_WIDTH_DEFAULT;
use crate::theme::{Palette, PaletteExt};
use telaio_ui::metrics::RADIUS_MD;

/// How an answer's button looks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ChoiceStyle {
    /// The suggested answer, also chosen with Enter. One per question.
    Primary,
    Secondary,
    /// An answer that loses something (Don't save).
    Danger,
}

/// One answer: its label and its look.
#[derive(Clone)]
pub struct Choice {
    pub label: SharedString,
    pub style: ChoiceStyle,
}

impl Choice {
    pub fn new(label: impl Into<SharedString>, style: ChoiceStyle) -> Self {
        Self {
            label: label.into(),
            style,
        }
    }
}

/// A line of a question about something it lets happen.
#[derive(Clone)]
pub struct Detail {
    pub icon: IconName,
    pub title: SharedString,
    pub text: SharedString,
}

/// A question with more than its texts. What is empty does not show.
#[derive(Default)]
pub struct Question {
    pub title: SharedString,
    /// Before the title, in the warning color.
    pub icon: Option<IconName>,
    pub text: SharedString,
    /// The part of the text that stands out.
    pub strong: SharedString,
    pub details: Vec<Detail>,
    /// Under the rest, in a box.
    pub warning: SharedString,
}

/// Opens the question. The receiver gets the index of the answer picked, in `choices`' order;
/// closing the dialog any other way (Escape, the close button) closes the channel, which callers
/// treat as Cancel.
pub fn ask(
    window: &mut Window,
    cx: &mut App,
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
    choices: Vec<Choice>,
) -> async_channel::Receiver<usize> {
    let question = Question {
        title: title.into(),
        text: text.into(),
        ..Question::default()
    };
    ask_question(window, cx, question, choices)
}

/// [`ask`], with an icon or a part of the text in bold.
pub fn ask_question(
    window: &mut Window,
    cx: &mut App,
    question: Question,
    choices: Vec<Choice>,
) -> async_channel::Receiver<usize> {
    let (sender, receiver) = async_channel::bounded(1);
    let Question {
        title,
        icon,
        text,
        strong,
        details,
        warning,
    } = question;
    let strong = (!strong.is_empty())
        .then(|| text.find(strong.as_ref()))
        .flatten()
        .map(|start| start..start + strong.len());
    let primary = choices
        .iter()
        .position(|choice| choice.style == ChoiceStyle::Primary);
    let focused = Rc::new(Cell::new(primary));
    let count = choices.len();
    let keys = cx.focus_handle();
    let content_keys = keys.clone();
    window.open_dialog(cx, move |dialog, window, _cx| {
        let on_ok = sender.clone();
        let ok_focused = focused.clone();
        let dialog = dialog.overlay_closable(false).on_ok(move |_, _, _| {
            if let Some(index) = ok_focused.get() {
                let _ = on_ok.try_send(index);
                return true;
            }
            // Nothing has the focus: Enter does nothing and the question stays.
            false
        });
        let focused = focused.clone();
        let content_keys = content_keys.clone();
        let (title, icon, text, choices, sender) = (
            title.clone(),
            icon,
            text.clone(),
            choices.clone(),
            sender.clone(),
        );
        let (strong, details, warning) = (strong.clone(), details.clone(), warning.clone());
        framed_dialog(
            dialog,
            MODAL_WIDTH_DEFAULT,
            None,
            ModalPlacement::DEFAULT,
            window,
            move |_window, cx| {
                let palette = cx.palette();
                let current = focused.get();
                let buttons = choices.iter().enumerate().map(|(index, choice)| {
                    let sender = sender.clone();
                    let on_click = move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                        let _ = sender.try_send(index);
                        window.close_dialog(cx);
                    };
                    let id = ("choice", index);
                    let button = match choice.style {
                        ChoiceStyle::Primary => PrimaryButton::new(id, choice.label.clone())
                            .on_click(on_click)
                            .into_any_element(),
                        ChoiceStyle::Secondary => SecondaryButton::new(id, choice.label.clone())
                            .on_click(on_click)
                            .into_any_element(),
                        ChoiceStyle::Danger => DangerButton::new(id, choice.label.clone())
                            .on_click(on_click)
                            .into_any_element(),
                    };
                    // The focus ring, with its room kept on every button so none moves.
                    div()
                        .p(px(2.0))
                        .rounded(px(RADIUS_MD))
                        .border_2()
                        .border_color(if current == Some(index) {
                            palette.accent_text
                        } else {
                            transparent_black()
                        })
                        .child(button)
                });
                let moves = focused.clone();
                v_flex()
                    .track_focus(&content_keys)
                    .on_key_down(move |event: &KeyDownEvent, window, cx| {
                        let step = match event.keystroke.key.as_str() {
                            "left" => -1,
                            "right" => 1,
                            "tab" if event.keystroke.modifiers.shift => -1,
                            "tab" => 1,
                            _ => return,
                        };
                        moves.set(Some(next_focus(moves.get(), step, count)));
                        cx.stop_propagation();
                        window.refresh();
                    })
                    .child(match icon {
                        Some(icon) => {
                            modal_header_with_icon(icon, palette.warning, title.clone(), cx)
                        }
                        None => modal_header(title.clone(), cx),
                    })
                    .child(
                        modal_body()
                            .when(!text.is_empty(), |body| {
                                let strong = strong.clone().map(|range| {
                                    let style = HighlightStyle {
                                        color: Some(palette.fg),
                                        font_weight: Some(FontWeight::SEMIBOLD),
                                        ..HighlightStyle::default()
                                    };
                                    (range, style)
                                });
                                let text = StyledText::new(text.clone()).with_highlights(strong);
                                body.child(div().text_color(palette.fg_muted).child(text))
                            })
                            .children(details.iter().map(|detail| detail_row(detail, &palette)))
                            .when(!warning.is_empty(), |body| {
                                body.child(InlineMessage::new(
                                    InlineMessageKind::Warning,
                                    warning.clone(),
                                ))
                            }),
                    )
                    .child(modal_footer(cx).children(buttons))
                    .into_any_element()
            },
        )
    });
    // After the dialog has taken the focus, so the arrows reach its content.
    window.defer(cx, move |window, cx| keys.focus(window, cx));
    receiver
}

fn detail_row(detail: &Detail, palette: &Palette) -> Div {
    h_flex()
        .items_start()
        .gap(px(10.0))
        .child(
            div()
                .flex_none()
                .size(px(26.0))
                .rounded(px(7.0))
                .flex()
                .items_center()
                .justify_center()
                .bg(palette.raised)
                .border_1()
                .border_color(palette.border)
                .text_color(palette.fg_muted)
                .child(Icon::new(detail.icon).with_size(px(14.0))),
        )
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(1.0))
                .child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .child(detail.title.clone()),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(palette.fg_muted)
                        .child(detail.text.clone()),
                ),
        )
}

/// The button that gets the focus after pressing an arrow `step` (-1 or 1) from `current`, among
/// `count` buttons. From none, Left takes the last and Right the first; it stops at the ends.
fn next_focus(current: Option<usize>, step: isize, count: usize) -> usize {
    let last = count.saturating_sub(1);
    match current {
        None if step < 0 => last,
        None => 0,
        Some(index) => index.saturating_add_signed(step).min(last),
    }
}

#[cfg(test)]
mod tests {
    use super::next_focus;

    #[test]
    fn the_arrows_move_the_focus_and_stop_at_the_ends() {
        assert_eq!(next_focus(Some(2), -1, 3), 1);
        assert_eq!(next_focus(Some(0), -1, 3), 0);
        assert_eq!(next_focus(Some(2), 1, 3), 2);
        assert_eq!(next_focus(None, 1, 3), 0);
        assert_eq!(next_focus(None, -1, 3), 2);
    }
}
