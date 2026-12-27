//! Feedback: empty states, progress and the spinner surface.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::spinner::Spinner as KitSpinner;
use gpui_kit::{App, Div, IntoElement, ParentElement as _, SharedString, Styled as _, div, px};

use crate::typography::{TypeRole, TypographyExt};

/// An empty state: a title and one line of guidance.
pub fn EmptyState(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    cx: &App,
) -> Div {
    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .p(crate::tokens::SPACE_XL)
        .child(
            div()
                .typography(TypeRole::Title)
                .text_color(cx.theme().foreground)
                .child(title.into()),
        )
        .child(
            div()
                .typography(TypeRole::BodyLarge)
                .text_color(cx.theme().muted_foreground)
                .child(description.into()),
        )
}

fn clamp_progress(fraction: f32) -> f32 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// A determinate progress bar. `fraction` is clamped to `0..=1`.
pub fn Progress(fraction: f32, cx: &App) -> Div {
    let clamped = clamp_progress(fraction);
    let width = (clamped * 100.0).round();
    div()
        .w_full()
        .h(px(4.))
        .rounded(crate::tokens::FULL)
        .bg(cx.theme().accent)
        .child(
            div()
                .h(px(4.))
                .w(gpui_kit::relative(width / 100.0))
                .rounded(crate::tokens::FULL)
                .bg(cx.theme().info),
        )
}

/// The shared spinner. Wraps the existing GPUI Kit spinner so there is one
/// implementation.
pub fn Spinner(_size: gpui_kit::Pixels) -> impl IntoElement {
    KitSpinner::new()
}

#[cfg(test)]
mod tests {
    use super::clamp_progress;

    #[test]
    fn progress_clamps_out_of_range_and_invalid_input() {
        assert_eq!(clamp_progress(-1.0).to_bits(), 0.0_f32.to_bits());
        assert_eq!(clamp_progress(0.42).to_bits(), 0.42_f32.to_bits());
        assert_eq!(clamp_progress(2.0).to_bits(), 1.0_f32.to_bits());
        assert_eq!(clamp_progress(f32::NAN).to_bits(), 0.0_f32.to_bits());
        assert_eq!(clamp_progress(f32::INFINITY).to_bits(), 0.0_f32.to_bits());
        assert_eq!(
            clamp_progress(f32::NEG_INFINITY).to_bits(),
            0.0_f32.to_bits()
        );
    }
}
