//! Motion primitives and live agent microinteractions built on GPUI animations.
//!
//! Uses `gpui_kit::component::shimmer::ShimmerText`, `Spinner`, and `Animation`
//! so every animated indicator automatically respects system reduced-motion preferences.

use gpui_kit::component::shimmer::ShimmerText;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::{
    Animation, AnimationExt as _, App, ElementId, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, Styled as _, div, ease_in_out, ease_out_quint,
    pulsating_between, px,
};
use openagent_protocol::AgentExecutionState;
use std::time::Duration;

use crate::icons::{agent_state_color, agent_state_icon};

/// Standard snappy reveal duration for expandable cards and panels.
pub const REVEAL_DURATION: Duration = Duration::from_millis(180);

/// Ambient pulse cycle duration for live status indicators.
pub const PULSE_DURATION: Duration = Duration::from_millis(1400);

/// Renders a subtle animated pulsing dot indicating live execution, MCP connection,
/// or active background subagent work.
pub fn pulse_dot(
    id: impl Into<ElementId>,
    color: Hsla,
    size_px: f32,
    active: bool,
) -> impl IntoElement {
    let base = div()
        .size(px(size_px))
        .rounded_full()
        .flex_shrink_0()
        .bg(color);

    if !active {
        return base.into_any_element();
    }

    base.with_animation(
        id.into(),
        Animation::new(PULSE_DURATION)
            .repeat_synced()
            .with_easing(pulsating_between(0.32, 1.0)),
        gpui_kit::Styled::opacity,
    )
    .into_any_element()
}

/// Renders a compact pulsing ring halo around a dot for prominent live states
/// (active turn, MCP handshake, approval waiting).
pub fn live_beacon(id: impl Into<ElementId>, color: Hsla, active: bool) -> impl IntoElement {
    let halo_id = id.into();
    let halo = div()
        .size(px(12.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .bg(color.opacity(if active { 0.18 } else { 0.08 }))
        .child(div().size(px(6.)).rounded_full().bg(color));

    if !active {
        return halo.into_any_element();
    }

    halo.with_animation(
        halo_id,
        Animation::new(Duration::from_millis(1600))
            .repeat_synced()
            .with_easing(ease_in_out),
        |el, delta| {
            let glow = if delta < 0.5 {
                0.55 + delta * 0.9
            } else {
                1.0 - (delta - 0.5) * 0.9
            };
            el.opacity(glow)
        },
    )
    .into_any_element()
}

/// Renders a morphing agent state pill with live shimmer/spinner while running.
pub fn agent_state_pill(
    id: impl Into<ElementId>,
    state: AgentExecutionState,
    cx: &App,
) -> impl IntoElement {
    let elem_id = id.into();
    let color = agent_state_color(state, cx);
    let active = state.is_active();
    let label = state.label();
    let border = cx.theme().border;
    let bg = if active {
        color.opacity(0.08)
    } else {
        cx.theme().muted
    };

    let leading = if active {
        Spinner::new()
            .icon(Icon::new(agent_state_icon(state)))
            .color(color)
            .into_any_element()
    } else {
        pulse_dot(format!("{elem_id}-dot"), color, 6., false).into_any_element()
    };

    let text_el = if active {
        ShimmerText::new(label)
            .id(format!("{elem_id}-shimmer"))
            .duration(Duration::from_millis(1800))
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .into_any_element()
    } else {
        div()
            .text_size(px(11.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(cx.theme().muted_foreground)
            .child(label)
            .into_any_element()
    };

    h_flex()
        .id(elem_id)
        .h(px(22.))
        .px_2()
        .gap_1p5()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(if active { color.opacity(0.28) } else { border })
        .bg(bg)
        .flex_shrink_0()
        .child(leading)
        .child(text_el)
}

/// Wraps an element in a smooth subtle fade-in transition on mount/expand.
pub fn fade_reveal(id: impl Into<ElementId>, content: impl IntoElement) -> impl IntoElement {
    div()
        .with_animation(
            id.into(),
            Animation::new(REVEAL_DURATION).with_easing(ease_out_quint()),
            |el, delta| el.opacity(0.2 + 0.8 * delta),
        )
        .child(content)
}

/// Formats a duration in milliseconds as a concise developer metric (`42ms`, `1.8s`, `2m 04s`).
// Display-only formatting to one decimal place; u64 -> f64 precision loss is
// irrelevant for realistic millisecond durations.
#[allow(clippy::cast_precision_loss)]
pub fn format_duration_ms(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        let secs = ms / 1000;
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}

/// Formats a token count concisely (`840`, `12.4k`, `128k`).
// Display-only formatting to at most one decimal place; u64 -> f64 precision
// loss is irrelevant for realistic token counts.
#[allow(clippy::cast_precision_loss)]
pub fn format_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        format!("{:.1}M", tokens as f64 / 1_000_000.0)
    } else if tokens >= 10_000 {
        format!("{:.0}k", tokens as f64 / 1000.0)
    } else if tokens >= 1000 {
        format!("{:.1}k", tokens as f64 / 1000.0)
    } else {
        tokens.to_string()
    }
}
