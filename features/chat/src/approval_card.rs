//! Rich tool and action approval card with risk tiers, structured details,
//! and an expiration countdown that pauses while the user hovers over the card.

use gpui_kit::assets::IconName;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, CursorStyle, FontWeight, Hsla, InteractiveElement as _, IntoElement, ParentElement as _,
    RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _, Window, div, px,
    relative,
};
use openagent_protocol::{PermissionDecision, PermissionRequest};
use openagent_theme::subtle_shadow;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Severity classification displayed on an [`ApprovalCard`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Risk {
    /// Read-only or low-impact operation.
    Low,
    /// State-changing or external operation warranting review.
    #[default]
    Medium,
    /// Destructive, privileged, or irreversible operation.
    High,
    /// Critical security-sensitive action.
    Critical,
}

impl Risk {
    /// Returns the concise badge label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "Low risk",
            Self::Medium => "Medium risk",
            Self::High => "High risk",
            Self::Critical => "Critical risk",
        }
    }

    /// Resolves the semantic accent color from the active theme.
    pub fn color(self, cx: &App) -> Hsla {
        match self {
            Self::Low => cx.theme().colors.info,
            Self::Medium => cx.theme().colors.warning,
            Self::High | Self::Critical => cx.theme().colors.danger,
        }
    }
}

/// Decision returned by an [`ApprovalCard`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Decision {
    /// Approve this single invocation only.
    AllowOnce,
    /// Approve matching calls for the current session.
    AllowSession,
    /// Persist a permanent allow rule.
    AllowAlways,
    /// Reject the invocation.
    Deny,
}

impl From<PermissionDecision> for Decision {
    fn from(value: PermissionDecision) -> Self {
        match value {
            PermissionDecision::AllowOnce => Self::AllowOnce,
            PermissionDecision::AllowSession => Self::AllowSession,
            PermissionDecision::AllowAlways => Self::AllowAlways,
            PermissionDecision::Deny | _ => Self::Deny,
        }
    }
}

impl From<Decision> for PermissionDecision {
    fn from(value: Decision) -> Self {
        match value {
            Decision::AllowOnce => Self::AllowOnce,
            Decision::AllowSession => Self::AllowSession,
            Decision::AllowAlways => Self::AllowAlways,
            Decision::Deny => Self::Deny,
        }
    }
}

/// Structured approval prompt displayed inside an [`ApprovalCard`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalRequest {
    /// Stable request identifier.
    pub id: SharedString,
    /// Human-readable title describing the pending action.
    pub title: SharedString,
    /// Optional explanatory reason or command summary.
    pub reason: Option<SharedString>,
    /// Risk tier controlling accent color and badge wording.
    pub risk: Risk,
    /// Timestamp when the prompt became visible.
    pub opened_at: Instant,
    /// Ordered key-value details rendered in the inspection well.
    pub details: Vec<(SharedString, SharedString)>,
    /// Optional countdown duration before expiring (pauses while hovered).
    pub expires_in: Option<Duration>,
}

impl ApprovalRequest {
    /// Creates a new approval request opened at `opened_at`.
    pub fn new(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        risk: Risk,
        opened_at: Instant,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            reason: None,
            risk,
            opened_at,
            details: Vec::new(),
            expires_in: None,
        }
    }

    /// Converts a backend [`PermissionRequest`] into a displayable [`ApprovalRequest`].
    pub fn from_permission(
        req: &PermissionRequest,
        opened_at: Instant,
        expires_in: Option<Duration>,
    ) -> Self {
        let lower = req.tool_name.to_ascii_lowercase();
        let risk = if lower.contains("delete") || lower.contains("rm") || lower.contains("push") {
            Risk::High
        } else if lower.contains("bash") || lower.contains("shell") || lower.contains("write") {
            Risk::Medium
        } else {
            Risk::Low
        };
        let mut details = Vec::new();
        if let Some(origin) = req.origin.as_ref() {
            details.push((
                SharedString::from("Origin"),
                SharedString::from(format!("{origin:?}")),
            ));
        }
        if let Some(cwd) = req.cwd.as_deref().filter(|v| !v.is_empty()) {
            details.push((
                SharedString::from("Folder"),
                SharedString::from(cwd.to_owned()),
            ));
        }
        if let Some(generation) = req.policy_generation {
            details.push((
                SharedString::from("Policy gen"),
                SharedString::from(generation.to_string()),
            ));
        }
        if let Some(sandbox) = req.effective_sandbox.as_deref().filter(|v| !v.is_empty()) {
            details.push((
                SharedString::from("Sandbox"),
                SharedString::from(sandbox.to_owned()),
            ));
        }
        if let Some(run_id) = req.run_id.as_deref().filter(|v| !v.is_empty()) {
            details.push((
                SharedString::from("Run"),
                SharedString::from(run_id.to_owned()),
            ));
        }
        if !req.subagent_chain.is_empty() {
            details.push((
                SharedString::from("Subagents"),
                SharedString::from(req.subagent_chain.join(" -> ")),
            ));
        }
        Self {
            id: SharedString::from(req.id.as_str().to_owned()),
            title: SharedString::from(format!("Approval required: {}", req.tool_name)),
            reason: (!req.reason.trim().is_empty()).then(|| SharedString::from(req.reason.clone())),
            risk,
            opened_at,
            details,
            expires_in,
        }
    }
}

/// Interactive state for an [`ApprovalCard`] tracking hover-paused expiration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalCardState {
    request: ApprovalRequest,
    remaining: Option<Duration>,
    last_tick: Instant,
    hovered: bool,
    resolved: Option<Decision>,
}

impl ApprovalCardState {
    /// Creates a new card state initialized from `request`.
    pub fn new(request: ApprovalRequest) -> Self {
        let remaining = request.expires_in;
        let last_tick = request.opened_at;
        Self {
            request,
            remaining,
            last_tick,
            hovered: false,
            resolved: None,
        }
    }

    /// Returns the underlying approval request.
    pub const fn request(&self) -> &ApprovalRequest {
        &self.request
    }

    /// Returns `true` while the pointer hovers over the card (pausing expiration).
    pub const fn is_hovered(&self) -> bool {
        self.hovered
    }

    /// Returns the recorded decision, if resolved.
    pub const fn resolved(&self) -> Option<Decision> {
        self.resolved
    }

    /// Updates the countdown to `now` unless hovered or already resolved.
    pub fn advance(&mut self, now: Instant) {
        let dt = now.saturating_duration_since(self.last_tick);
        self.last_tick = now;
        if self.hovered || self.resolved.is_some() {
            return;
        }
        if let Some(rem) = self.remaining.as_mut() {
            *rem = rem.saturating_sub(dt);
        }
    }

    /// Updates hover state at `now`, freezing countdown immediately on enter.
    pub fn set_hovered(&mut self, hovered: bool, now: Instant) {
        self.advance(now);
        self.hovered = hovered;
    }

    /// Records the user's decision.
    pub fn resolve(&mut self, decision: Decision, now: Instant) {
        self.advance(now);
        self.resolved = Some(decision);
    }

    /// Returns the remaining duration before expiry, if configured.
    pub fn remaining(&self) -> Option<Duration> {
        self.remaining
    }

    /// Returns the fraction of countdown remaining in `0.0..=1.0`.
    pub fn remaining_fraction(&self) -> f32 {
        match (self.remaining, self.request.expires_in) {
            (Some(rem), Some(total)) if !total.is_zero() => {
                (rem.as_secs_f32() / total.as_secs_f32()).clamp(0.0, 1.0)
            }
            _ => 1.0,
        }
    }

    /// Returns `true` when an expiration window was configured and has hit zero.
    pub fn is_expired(&self) -> bool {
        self.resolved.is_none() && matches!(self.remaining, Some(rem) if rem.is_zero())
    }
}

type DecideCallback = Rc<dyn Fn(Decision, &mut Window, &mut App)>;
type HoverCallback = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Approval prompt card with risk accent, key-value details, and hover-paused countdown.
#[derive(IntoElement)]
pub struct ApprovalCard {
    card: ApprovalCardState,
    now: Instant,
    on_decide: Option<DecideCallback>,
    on_hover: Option<HoverCallback>,
}

impl ApprovalCard {
    /// Creates an approval card view from retained [`ApprovalCardState`].
    pub fn new(card: ApprovalCardState, now: Instant) -> Self {
        Self {
            card,
            now,
            on_decide: None,
            on_hover: None,
        }
    }

    /// Registers the decision callback invoked when the user approves or denies.
    #[must_use]
    pub fn on_decide(
        mut self,
        handler: impl Fn(Decision, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_decide = Some(Rc::new(handler));
        self
    }

    /// Registers the hover callback used to pause and resume expiration.
    #[must_use]
    pub fn on_hover_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_hover = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for ApprovalCard {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut snapshot = self.card;
        snapshot.advance(self.now);

        let req = snapshot.request();
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let hover_bg = cx.theme().list_hover;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let danger = cx.theme().colors.danger;
        let risk_color = req.risk.color(cx);
        let remaining = snapshot.remaining();
        let fraction = snapshot.remaining_fraction();
        let paused = snapshot.is_hovered() && remaining.is_some();

        let on_once = self.on_decide.clone();
        let on_session = self.on_decide.clone();
        let on_always = self.on_decide.clone();
        let on_deny = self.on_decide;
        let on_hover = self.on_hover;

        v_flex()
            .id(gpui_kit::ElementId::from(format!(
                "approval-card-{}",
                req.id
            )))
            .w_full()
            .rounded(px(12.))
            .border_1()
            .border_color(risk_color.opacity(0.55))
            .bg(bg)
            .shadow(subtle_shadow())
            .overflow_hidden()
            .on_hover(move |entered, window, cx| {
                if let Some(cb) = &on_hover {
                    cb(*entered, window, cx);
                }
            })
            .when_some(remaining, |card, _| {
                card.child(div().w_full().h(px(3.)).bg(muted).child(
                    div().h_full().w(relative(fraction)).bg(if paused {
                        muted_fg
                    } else {
                        risk_color
                    }),
                ))
            })
            .child(
                v_flex()
                    .w_full()
                    .p_3p5()
                    .gap_2p5()
                    .child(
                        h_flex()
                            .w_full()
                            .justify_between()
                            .items_center()
                            .gap_2()
                            .child(
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        Icon::new(match req.risk {
                                            Risk::Low => IconName::ShieldCheck,
                                            Risk::Medium => IconName::Shield,
                                            Risk::High | Risk::Critical => IconName::ShieldAlert,
                                        })
                                        .size(px(15.))
                                        .text_color(risk_color),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(fg)
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .child(req.title.clone()),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_full()
                                            .bg(risk_color.opacity(0.14))
                                            .text_size(px(10.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(risk_color)
                                            .child(req.risk.label()),
                                    ),
                            )
                            .when_some(remaining, |row, rem| {
                                let secs = rem.as_secs();
                                let label = if paused {
                                    format!("{secs}s · paused")
                                } else {
                                    format!("{secs}s")
                                };
                                row.child(
                                    h_flex()
                                        .flex_shrink_0()
                                        .gap_1()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(muted)
                                        .items_center()
                                        .text_size(px(10.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if paused { muted_fg } else { fg })
                                        .child(Icon::new(IconName::Clock).size(px(11.)))
                                        .child(label),
                                )
                            }),
                    )
                    .when_some(req.reason.clone(), |col, reason| {
                        col.child(div().text_size(px(12.)).text_color(muted_fg).child(reason))
                    })
                    .when(!req.details.is_empty(), |col| {
                        col.child(
                            v_flex()
                                .w_full()
                                .p_2p5()
                                .gap_1()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(border)
                                .bg(muted.opacity(0.45))
                                .children(req.details.iter().map(|(label, value)| {
                                    h_flex()
                                        .gap_2()
                                        .items_start()
                                        .text_size(px(11.5))
                                        .child(
                                            div()
                                                .w(px(86.))
                                                .flex_shrink_0()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(muted_fg)
                                                .child(label.clone()),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_color(fg)
                                                .child(value.clone()),
                                        )
                                })),
                        )
                    })
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_2()
                            .items_center()
                            .child(
                                div()
                                    .id("perm-allow-once")
                                    .px_3p5()
                                    .py_1p5()
                                    .rounded_full()
                                    .bg(primary)
                                    .text_color(primary_fg)
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor(CursorStyle::PointingHand)
                                    .child("Allow once")
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_once {
                                            cb(Decision::AllowOnce, window, cx);
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .id("perm-allow-session")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(border)
                                    .text_size(px(12.))
                                    .text_color(fg)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(move |s| s.bg(hover_bg))
                                    .child("Allow session")
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_session {
                                            cb(Decision::AllowSession, window, cx);
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .id("perm-allow-always")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(border)
                                    .text_size(px(12.))
                                    .text_color(fg)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(move |s| s.bg(hover_bg))
                                    .child("Always allow")
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_always {
                                            cb(Decision::AllowAlways, window, cx);
                                        }
                                    }),
                            )
                            .child(
                                div()
                                    .id("perm-deny")
                                    .px_3()
                                    .py_1p5()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(border)
                                    .text_size(px(12.))
                                    .text_color(muted_fg)
                                    .cursor(CursorStyle::PointingHand)
                                    .hover(move |s| {
                                        s.bg(danger.opacity(0.1))
                                            .border_color(danger.opacity(0.4))
                                            .text_color(danger)
                                    })
                                    .child("Deny")
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_deny {
                                            cb(Decision::Deny, window, cx);
                                        }
                                    }),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiration_pauses_while_hovered_and_resumes_on_exit() {
        let t0 = Instant::now();
        let mut req = ApprovalRequest::new("e", "Send campaign email", Risk::Medium, t0);
        req.details = vec![("To".into(), "Customers – EU (42)".into())];
        req.expires_in = Some(Duration::from_secs(60));

        let mut card = ApprovalCardState::new(req);
        let t1 = t0 + Duration::from_secs(10);
        card.advance(t1);
        assert_eq!(card.remaining(), Some(Duration::from_secs(50)));

        card.set_hovered(true, t1);
        let t2 = t1 + Duration::from_secs(25);
        card.advance(t2);
        assert_eq!(card.remaining(), Some(Duration::from_secs(50)));

        card.set_hovered(false, t2);
        let t3 = t2 + Duration::from_secs(50);
        card.advance(t3);
        assert_eq!(card.remaining(), Some(Duration::ZERO));
        assert!(card.is_expired());
    }
}
