//! Interactive motion showcase, appended to the typography showcase module.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{
    Context, Div, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use openagent_protocol::MotionPreference;

use crate::motion::{
    Animator, Curve, MotionId, MotionProperty, OwnerId, Preset, set_motion_preference,
};
use crate::showcase::free_section as section;
use crate::tokens::{MD, SM, SPACE_LG, SPACE_MD, SPACE_SM, SPACE_XS};
use crate::typography::{TypeRole, TypographyExt};

/// Interactive motion showcase: preset previews, retargeting, expand and
/// collapse, all driven by the real animator and GPUI's frame loop.
pub struct MotionShowcase {
    animator: Animator,
    started: std::time::Instant,
    target: f32,
    collapsed: bool,
    preferences: [MotionPreference; 3],
    preference_index: usize,
    frame_requests: u32,
    stats_enabled: bool,
    stats_written: bool,
    last_frame_at: Option<std::time::Instant>,
    frame_deltas_ms: Vec<f64>,
}

impl Default for MotionShowcase {
    fn default() -> Self {
        let mut animator = Animator::new();
        for preset in Preset::ALL {
            animator.animate_from(
                Self::preset_id(preset),
                0.0,
                1.0,
                Curve::Spring(preset.enter()),
            );
        }
        animator.animate_from(
            Self::retarget_id(),
            0.25,
            0.25,
            Curve::Spring(Preset::Settle.enter()),
        );
        MotionShowcase {
            animator,
            started: std::time::Instant::now(),
            target: 1.0,
            collapsed: false,
            preferences: [
                MotionPreference::Full,
                MotionPreference::Reduced,
                MotionPreference::Off,
            ],
            preference_index: 0,
            frame_requests: 0,
            stats_enabled: std::env::var("OPENAGENT_FRAME_STATS").as_deref() == Ok("1"),
            stats_written: false,
            last_frame_at: None,
            frame_deltas_ms: Vec::new(),
        }
    }
}

impl MotionShowcase {
    fn preset_id(preset: Preset) -> MotionId {
        let index = Preset::ALL
            .iter()
            .position(|candidate| *candidate == preset)
            .unwrap_or(0) as u64;
        MotionId::new(OwnerId::WINDOW, 100 + index, MotionProperty::Opacity)
    }

    fn retarget_id() -> MotionId {
        MotionId::new(OwnerId::WINDOW, 200, MotionProperty::OffsetX)
    }

    fn collapse_id() -> MotionId {
        MotionId::new(OwnerId::WINDOW, 201, MotionProperty::Height)
    }

    fn advance(&mut self) -> bool {
        let instant = std::time::Instant::now();
        if self.stats_enabled {
            if let Some(prev) = self.last_frame_at {
                self.frame_deltas_ms
                    .push(instant.duration_since(prev).as_secs_f64() * 1000.0);
            }
            self.last_frame_at = Some(instant);
        }
        let now = self.started.elapsed().as_secs_f64();
        let active = self.animator.tick(now);
        if active {
            self.frame_requests += 1;
        } else if self.stats_enabled && !self.stats_written && !self.frame_deltas_ms.is_empty() {
            self.write_frame_stats();
        }
        active
    }

    fn write_frame_stats(&mut self) {
        self.stats_written = true;
        let mut sorted = self.frame_deltas_ms.clone();
        sorted.sort_by(f64::total_cmp);
        let n = sorted.len();
        let p50 = sorted[n / 2];
        let p95 = sorted[((n * 95) / 100).min(n - 1)];
        let max = sorted[n - 1];
        let json = format!(
            "{{\"source\":\"MotionShowcase\",\"sample_count\":{n},\"p50_ms\":{p50:.3},\"p95_ms\":{p95:.3},\"max_ms\":{max:.3},\"frame_requests\":{}}}\n",
            self.frame_requests
        );
        if let Ok(path) = std::env::var("OPENAGENT_FRAME_STATS_OUT") {
            let _ = std::fs::write(path, &json);
        }
        eprint!("OPENAGENT_FRAME_STATS {json}");
    }
}

fn chip(cx: &Context<MotionShowcase>) -> Div {
    div()
        .self_start()
        .px(SPACE_SM)
        .py(SPACE_XS)
        .rounded(SM)
        .bg(cx.theme().accent)
        .typography(TypeRole::Button)
        .cursor(gpui_kit::CursorStyle::PointingHand)
}

impl Render for MotionShowcase {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.advance();
        if active {
            window.request_animation_frame();
        }

        let bars =
            Preset::ALL
                .iter()
                .fold(div().flex().flex_col().gap(SPACE_XS), |rows, preset| {
                    let value = self.animator.value(Self::preset_id(*preset)).unwrap_or(0.0);
                    let width = 48.0 + value.clamp(0.0, 1.2) * 160.0;
                    rows.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(SPACE_MD)
                            .child(
                                div()
                                    .w(px(220.))
                                    .flex_none()
                                    .typography(TypeRole::Metadata)
                                    .text_color(cx.theme().muted_foreground)
                                    .child(SharedString::from(format!(
                                        "{}  {} ms  bounce {:.2}",
                                        preset.name(),
                                        preset.enter().duration * 1000.0,
                                        preset.enter().bounce
                                    ))),
                            )
                            .child(
                                div()
                                    .w(px(width))
                                    .h(px(10.))
                                    .rounded(SM)
                                    .bg(cx.theme().info),
                            )
                            .child(
                                div()
                                    .typography(TypeRole::Metadata)
                                    .text_color(cx.theme().muted_foreground)
                                    .child(SharedString::from(preset.usage())),
                            ),
                    )
                });

        let retarget_value = self.animator.value(Self::retarget_id()).unwrap_or(0.0);
        let collapse_value = self.animator.value(Self::collapse_id()).unwrap_or(0.0);

        div()
            .size_full()
            .overflow_hidden()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .p(SPACE_LG)
            .flex()
            .flex_col()
            .gap(SPACE_LG)
            .child(div().typography(TypeRole::Heading).child("Motion showcase"))
            .child(
                div()
                    .typography(TypeRole::Metadata)
                    .text_color(cx.theme().muted_foreground)
                    .child(SharedString::from(format!(
                        "preference {:?}  active tracks {}  frame requests {}",
                        self.preferences[self.preference_index],
                        self.animator.len(),
                        self.frame_requests
                    ))),
            )
            .child(section("Preset previews", bars))
            .child(section(
                "Retargeting",
                div()
                    .flex()
                    .flex_col()
                    .gap(SPACE_SM)
                    .child(
                        div()
                            .w(px(60.0 + retarget_value * 200.0))
                            .h(px(24.))
                            .rounded(SM)
                            .bg(cx.theme().primary),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(SPACE_SM)
                            .child(chip(cx).id("motion-retarget").child("Retarget").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.target = if this.target > 0.5 { 0.25 } else { 1.0 };
                                    this.animator.animate(
                                        Self::retarget_id(),
                                        this.target,
                                        Curve::Spring(Preset::Settle.enter()),
                                    );
                                    cx.notify();
                                }),
                            ))
                            .child(
                                chip(cx)
                                    .id("motion-retarget-cancel")
                                    .child("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.animator.cancel(Self::retarget_id());
                                        cx.notify();
                                    })),
                            ),
                    ),
            ))
            .child(section(
                "Expand and collapse",
                div()
                    .flex()
                    .flex_col()
                    .gap(SPACE_SM)
                    .child(
                        div()
                            .w_full()
                            .h(px(collapse_value.max(0.0)))
                            .overflow_hidden()
                            .rounded(MD)
                            .bg(cx.theme().accent)
                            .child(
                                div()
                                    .p(SPACE_SM)
                                    .typography(TypeRole::Metadata)
                                    .child("A collapsible panel animated by height"),
                            ),
                    )
                    .child(
                        chip(cx)
                            .id("motion-collapse")
                            .child("Toggle")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.collapsed = !this.collapsed;
                                let target = if this.collapsed { 0.0 } else { 64.0 };
                                this.animator.animate_from(
                                    Self::collapse_id(),
                                    0.0,
                                    target,
                                    Curve::Spring(Preset::Reflow.enter()),
                                );
                                cx.notify();
                            })),
                    ),
            ))
            .child(
                chip(cx)
                    .id("motion-preference")
                    .child("Cycle motion preference")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.preference_index =
                            (this.preference_index + 1) % this.preferences.len();
                        set_motion_preference(this.preferences[this.preference_index]);
                        cx.notify();
                    })),
            )
    }
}
