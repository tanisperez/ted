//! The handle of every splitter, with the divider Postino has: a hairline that answers the pointer
//! with a pill growing as it is hovered, pressed and dragged (#161). The handle is gpui-kit's, so
//! the look and the animation stay those of the design system; what a drag resizes stays with the
//! caller, which listens for the press on the handle and for the moves on its own view.

use gpui_kit::component::resizable::{ResizeHandle, resize_handle};
use gpui_kit::prelude::*;
use gpui_kit::{Axis, Div, ElementId, Empty, Length, div, px};

/// The handle of a splitter that resizes along `axis` (`Horizontal` for a vertical line between
/// two panels side by side). Its band straddles the line it is placed on: put it in
/// [`splitter_line`] or [`splitter_row`].
pub(crate) fn splitter(id: impl Into<ElementId>, axis: Axis) -> ResizeHandle<(), Empty> {
    resize_handle(id, axis)
}

/// Where a vertical [`splitter`] goes: a line `left` from the start of a `relative` row, added as
/// the row's last child so the handle is above the panels on both sides of the line.
pub(crate) fn splitter_line(left: impl Into<Length> + Clone) -> Div {
    div().absolute().top_0().bottom_0().left(left).w(px(0.0))
}

/// Where a horizontal [`splitter`] goes: a line `top` from the start of a `relative` column,
/// added as the column's last child.
pub(crate) fn splitter_row(top: impl Into<Length> + Clone) -> Div {
    div().absolute().left_0().right_0().top(top).h(px(0.0))
}
