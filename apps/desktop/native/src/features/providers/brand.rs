//! Local provider brand badge and OpenAgent mark rendering.
//!
//! Icons resolve strictly from bundled SVG bytes keyed by `provider_id`.
//! Custom/unknown providers render two-letter initials without touching remote URLs.

use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, FontWeight, IntoElement, SharedString, div};

use crate::platform::assets::{openagent_mark_bytes, provider_initials, provider_svg_bytes};

/// Renders a local provider SVG logo or an accessible initials badge.
pub fn render_provider_badge(provider_id: &str, display_name: &str, cx: &App) -> impl IntoElement {
    let container = h_flex()
        .size_6()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .rounded(cx.theme().radius)
        .bg(cx.theme().background)
        .border_1()
        .border_color(cx.theme().border);

    if let Some(bytes) = provider_svg_bytes(provider_id) {
        container.child(
            Icon::default()
                .data(bytes)
                .size_4()
                .text_color(cx.theme().foreground),
        )
    } else {
        container.child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(cx.theme().muted_foreground)
                .child(SharedString::from(provider_initials(display_name))),
        )
    }
}

/// Renders the bundled OpenAgent mark icon.
pub fn render_openagent_mark(cx: &App) -> impl IntoElement {
    Icon::default()
        .data(openagent_mark_bytes())
        .size_5()
        .text_color(cx.theme().foreground)
}
