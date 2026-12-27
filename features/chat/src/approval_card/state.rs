//! Risk classification, decision enum, request metadata, and hover-paused
//! expiration state for [`super::ApprovalCard`].

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{App, Hsla, SharedString};
use openagent_protocol::{PermissionDecision, PermissionRequest};
use std::time::{Duration, Instant};

/// Severity classification displayed on an [`super::ApprovalCard`].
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

/// Decision returned by an [`super::ApprovalCard`].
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

/// Structured approval prompt displayed inside an [`super::ApprovalCard`].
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

/// Interactive state for an [`super::ApprovalCard`] tracking hover-paused expiration.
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
