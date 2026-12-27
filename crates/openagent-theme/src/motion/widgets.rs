//! Motion primitives and live agent microinteractions built on GPUI animations.
//!
//! Uses `gpui_kit::component::shimmer::ShimmerText`, `Spinner`, and `Animation`
//! so every animated indicator automatically respects system reduced-motion preferences.

use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex};
use gpui_kit::{
    Animation, AnimationExt as _, AnyElement, App, ElementId, FontWeight, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, SpringAnimation, SpringConfig,
    Styled as _, div, ease_in_out, pulsating_between, px,
};
use openagent_protocol::AgentExecutionState;
use std::time::Duration;

use super::{
    EasingPreset, MotionDuration, motion_duration, motion_is_off, motion_is_reduced,
    motion_loops_enabled, motion_stagger,
};
use crate::icons::agent_state_color;

/// Critically damped, quick-settling spring for controls and selection pills.
pub const fn spring_snappy() -> SpringConfig {
    SpringConfig::new(460.0, 36.0, 1.0)
}

/// Slightly softer spring for panels and cards.
pub const fn spring_gentle() -> SpringConfig {
    SpringConfig::new(260.0, 28.0, 1.0)
}

/// Precision spring with minimal overshoot for the 3D stage and indicators.
pub const fn spring_precise() -> SpringConfig {
    SpringConfig::new(620.0, 48.0, 1.0)
}

/// Standard snappy reveal duration for expandable cards and panels.
pub const REVEAL_DURATION: Duration = Duration::from_millis(220);

/// Default subtle vertical entrance distance for [`fade_reveal`] in logical pixels.
const DEFAULT_REVEAL_OFFSET_Y: f32 = 8.0;

/// Ambient pulse cycle duration for live status indicators.
pub const PULSE_DURATION: Duration = Duration::from_millis(1400);

/// Declarative motion wrapper mirroring Framer Motion's `<motion.div>` API.
///
/// Animates opacity and zero-layout-shift relative `x`/`y` translation on mount
/// (or whenever its [`ElementId`] changes), automatically adapting to the active
/// [`openagent_protocol::MotionPreference`]:
/// - **Full**: opacity, `x`/`y` slide, easing or spring physics, and stagger delay.
/// - **Reduced**: short opacity-only fade capped at micro duration, no slide or delay.
/// - **Off**: renders the child statically with zero animation overhead.
pub struct MotionDiv {
    id: ElementId,
    from_opacity: f32,
    from_x: f32,
    from_y: f32,
    duration: Duration,
    delay: Duration,
    easing: EasingPreset,
    spring: Option<SpringConfig>,
    full_width: bool,
}

impl MotionDiv {
    /// Creates a new motion wrapper keyed by `id` with crisp fade-and-rise defaults.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            from_opacity: 0.0,
            from_x: 0.0,
            from_y: DEFAULT_REVEAL_OFFSET_Y,
            duration: REVEAL_DURATION,
            delay: Duration::ZERO,
            easing: EasingPreset::Emphasized,
            spring: None,
            full_width: false,
        }
    }

    /// Sets the starting opacity (`0.0..=1.0`).
    #[must_use]
    pub fn initial_opacity(mut self, opacity: f32) -> Self {
        self.from_opacity = opacity.clamp(0.0, 1.0);
        self
    }

    /// Sets the starting horizontal offset in logical pixels.
    #[must_use]
    pub fn initial_x(mut self, offset_px: f32) -> Self {
        self.from_x = offset_px;
        self
    }

    /// Sets the starting vertical offset in logical pixels.
    #[must_use]
    pub fn initial_y(mut self, offset_px: f32) -> Self {
        self.from_y = offset_px;
        self
    }

    /// Sets the base transition duration.
    #[must_use]
    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    /// Sets the base transition duration from a named [`MotionDuration`] tier.
    #[must_use]
    pub fn tier(mut self, tier: MotionDuration) -> Self {
        self.duration = tier.base();
        self
    }

    /// Sets an explicit entrance delay before the transition begins.
    #[must_use]
    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    /// Sets the entrance delay from a sibling stagger index.
    #[must_use]
    pub fn stagger(mut self, index: usize) -> Self {
        self.delay = motion_stagger(index);
        self
    }

    /// Selects the cubic-bezier easing curve for timed transitions.
    #[must_use]
    pub fn ease(mut self, preset: EasingPreset) -> Self {
        self.easing = preset;
        self.spring = None;
        self
    }

    /// Drives the entrance with a physical [`SpringConfig`] instead of a fixed curve.
    #[must_use]
    pub fn spring(mut self, config: SpringConfig) -> Self {
        self.spring = Some(config);
        self
    }

    /// Expands the wrapper to fill its parent's width (`w_full`).
    #[must_use]
    pub fn w_full(mut self) -> Self {
        self.full_width = true;
        self
    }

    /// Wraps `content` and returns the animated element.
    pub fn child(self, content: impl IntoElement) -> AnyElement {
        let mut base = div();
        if self.full_width {
            base = base.w_full();
        }
        if motion_is_off() {
            return base.child(content).into_any_element();
        }

        let reduced = motion_is_reduced();
        let from_opacity = self.from_opacity;
        let from_x = if reduced { 0.0 } else { self.from_x };
        let from_y = if reduced { 0.0 } else { self.from_y };

        if let Some(spring_cfg) = self.spring.filter(|_| !reduced) {
            return base
                .relative()
                .with_spring(
                    self.id,
                    SpringAnimation::new(spring_cfg)
                        .to(1.0_f32)
                        .from(0.0_f32)
                        .with_epsilon(0.002),
                    move |el, progress| {
                        let opacity =
                            (from_opacity + (1.0 - from_opacity) * progress).clamp(0.0, 1.0);
                        let mut el = el.opacity(opacity);
                        if from_y.abs() > f32::EPSILON {
                            el = el.top(px(from_y * (1.0 - progress)));
                        }
                        if from_x.abs() > f32::EPSILON {
                            el = el.left(px(from_x * (1.0 - progress)));
                        }
                        el
                    },
                )
                .child(content)
                .into_any_element();
        }

        let duration = motion_duration(self.duration);
        let delay = if reduced || motion_stagger(1) == Duration::ZERO {
            Duration::ZERO
        } else {
            self.delay
        };
        let total = duration.saturating_add(delay);
        let total_secs = total.as_secs_f32().max(0.001);
        let delay_frac = delay.as_secs_f32() / total_secs;
        let easing = self.easing;

        base.relative()
            .with_animation(
                self.id,
                Animation::new(total).with_easing(move |delta| {
                    if delta <= delay_frac {
                        0.0
                    } else {
                        let local = (delta - delay_frac) / (1.0 - delay_frac).max(0.001);
                        easing.ease(local)
                    }
                }),
                move |el, progress| {
                    let opacity = (from_opacity + (1.0 - from_opacity) * progress).clamp(0.0, 1.0);
                    let mut el = el.opacity(opacity);
                    if from_y.abs() > f32::EPSILON {
                        el = el.top(px(from_y * (1.0 - progress)));
                    }
                    if from_x.abs() > f32::EPSILON {
                        el = el.left(px(from_x * (1.0 - progress)));
                    }
                    el
                },
            )
            .child(content)
            .into_any_element()
    }
}

/// Entry point mirroring React's `<motion.div>` builder for native GPUI surfaces.
pub fn motion_div(id: impl Into<ElementId>) -> MotionDiv {
    MotionDiv::new(id)
}

/// Smooth Framer-Motion-style fade-and-rise entrance with optional stagger index.
pub fn motion_fade_up(
    id: impl Into<ElementId>,
    index: usize,
    content: impl IntoElement,
) -> AnyElement {
    MotionDiv::new(id)
        .initial_opacity(0.0)
        .initial_y(12.0)
        .tier(MotionDuration::Panel)
        .stagger(index)
        .ease(EasingPreset::Emphasized)
        .child(content)
}

/// Smooth horizontal slide-and-fade entrance (ideal for sidebars, panels, and tabs).
pub fn motion_slide_x(
    id: impl Into<ElementId>,
    from_x: f32,
    index: usize,
    content: impl IntoElement,
) -> AnyElement {
    MotionDiv::new(id)
        .initial_opacity(0.0)
        .initial_x(from_x)
        .initial_y(0.0)
        .tier(MotionDuration::Component)
        .stagger(index)
        .ease(EasingPreset::Emphasized)
        .child(content)
}

/// Snappy physics-driven spring entrance (ideal for modals, palettes, and banners).
pub fn motion_spring_in(
    id: impl Into<ElementId>,
    from_y: f32,
    content: impl IntoElement,
) -> AnyElement {
    MotionDiv::new(id)
        .initial_opacity(0.0)
        .initial_y(from_y)
        .spring(spring_snappy())
        .child(content)
}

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
    if !motion_loops_enabled() {
        return base.opacity(0.82).into_any_element();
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
    if !motion_loops_enabled() {
        return halo.opacity(0.78).into_any_element();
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

/// Renders a quiet agent state pill with a clean spinner while running.
pub fn agent_state_pill(
    id: impl Into<ElementId>,
    state: AgentExecutionState,
    cx: &App,
) -> impl IntoElement {
    let elem_id = id.into();
    let active = state.is_active();
    let is_attention = matches!(
        state,
        AgentExecutionState::ToolPendingApproval
            | AgentExecutionState::Recovering
            | AgentExecutionState::Error
    );
    let color = if is_attention {
        agent_state_color(state, cx)
    } else if active {
        cx.theme().foreground
    } else {
        cx.theme().muted_foreground
    };
    let animated = active
        && !matches!(state, AgentExecutionState::ToolPendingApproval)
        && motion_loops_enabled();
    let label = state.label();
    let border = cx.theme().border;
    let bg = if is_attention {
        color.opacity(0.08)
    } else {
        cx.theme().muted.opacity(0.6)
    };

    let leading = if animated {
        Spinner::new()
            .icon(Icon::new(gpui_kit::assets::IconName::LoaderCircle).size(px(11.)))
            .color(cx.theme().muted_foreground)
            .into_any_element()
    } else {
        pulse_dot(
            format!("{elem_id}-dot"),
            if is_attention {
                color
            } else {
                agent_state_color(state, cx)
            },
            5.5,
            false,
        )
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
        .border_color(if is_attention {
            color.opacity(0.28)
        } else {
            border
        })
        .bg(bg)
        .flex_shrink_0()
        .child(leading)
        .child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(label),
        )
}

/// Wraps an element in a smooth subtle fade-and-rise transition on mount/expand.
pub fn fade_reveal(id: impl Into<ElementId>, content: impl IntoElement) -> impl IntoElement {
    fade_reveal_delayed(id, Duration::ZERO, REVEAL_DURATION, content)
}

/// Wraps an element in an enter transition with an explicit delay (used for
/// stagger orchestration and dialog/popover choreography).
pub fn fade_reveal_delayed(
    id: impl Into<ElementId>,
    delay: Duration,
    base: Duration,
    content: impl IntoElement,
) -> AnyElement {
    MotionDiv::new(id)
        .initial_opacity(0.0)
        .initial_y(DEFAULT_REVEAL_OFFSET_Y)
        .duration(base)
        .delay(delay)
        .ease(EasingPreset::Enter)
        .child(content)
}

/// Staggered sibling enter transition: delay grows with `index` in Full mode
/// and collapses to an instant/static state for Reduced and Off preferences.
pub fn fade_reveal_staggered(
    id: impl Into<ElementId>,
    index: usize,
    content: impl IntoElement,
) -> AnyElement {
    fade_reveal_delayed(id, motion_stagger(index), REVEAL_DURATION, content)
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
