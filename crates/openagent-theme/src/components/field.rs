//! Text fields and labelled form rows.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Div, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};

use crate::typography::{TypeRole, TypographyExt};

/// A labelled form row: label above, hint below, control between.
pub fn Field(
    label: impl Into<SharedString>,
    hint: Option<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> Div {
    let mut row = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .child(
            div()
                .typography(TypeRole::Label)
                .text_color(cx.theme().foreground)
                .child(label.into()),
        )
        .child(control);
    if let Some(hint) = hint {
        row = row.child(
            div()
                .typography(TypeRole::Metadata)
                .text_color(cx.theme().muted_foreground)
                .child(hint),
        );
    }
    row
}

/// A bordered text field surface. The caller places the real GPUI input inside.
pub fn TextField(error: bool, cx: &App) -> Div {
    let border = if error {
        cx.theme().danger
    } else {
        cx.theme().border
    };
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(30.))
        .px(px(10.))
        .rounded(crate::tokens::MD)
        .bg(cx.theme().background)
        .border(crate::tokens::HAIRLINE)
        .border_color(border)
        .typography(TypeRole::Input)
        .text_color(cx.theme().foreground)
}
