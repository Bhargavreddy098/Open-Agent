//! Streaming presentation helpers: layout-stable live status lane, quiet
//! assistant action bar, interrupted vs failed response styling, calm notice
//! callouts, and row-reveal animation gating.
//!
//! Adapts pinned `OpenCode` patterns (`turn_errors.rs`, `working.rs`,
//! `run_state.rs`, `compaction.rs`, `cli-rs/.../messages/errors.rs`).

use super::SendCallback;
use gpui_kit::assets::IconName;
use gpui_kit::component::clipboard::Clipboard;
use gpui_kit::component::text::TextView;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, Hsla, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
};
use openagent_protocol::{AgentExecutionState, ChatMessage, MessageRole};
use openagent_theme::tokens::{HAIRLINE, ICON_SM, ICON_XS, MD, SM, SPACE_MD, SPACE_SM, SPACE_XS};
use openagent_theme::{ElapsedTimer, TypeRole, TypographyExt, VerbCycler, VerbPack};
use std::time::Duration;

/// Reserved vertical height (logical px) for the live streaming status lane,
/// matching `OpenCode` `working::H` (`24.0`).
pub(super) const STATUS_LANE_HEIGHT: f32 = 24.0;

/// Reserved vertical height (logical px) for the completed assistant action bar.
///
/// Kept equal to [`STATUS_LANE_HEIGHT`] so transitioning from streaming
/// placeholder → first token → completed prose causes zero vertical jump.
pub(super) const ACTION_BAR_HEIGHT: f32 = STATUS_LANE_HEIGHT;

/// Compact vertical height (logical px) for hairline notice dividers.
pub(super) const NOTICE_DIVIDER_HEIGHT: f32 = 20.0;

/// Width (logical px) of the slim left accent rail on error and notice callouts,
/// matching `OpenCode` `compaction::error_card` (`2.0`).
pub(super) const ERROR_ACCENT_WIDTH: f32 = 2.0;

/// Default quiet opacity for the completed assistant action bar when idle.
pub(super) const ACTION_BAR_QUIET_OPACITY: f32 = 0.65;

/// Classification of an assistant response error for calm, accurate styling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ResponseFailureKind {
    /// User stopped, cancelled, or interrupted the response.
    Interrupted,
    /// Hard provider, network, or runtime failure.
    Failed,
}

/// Classification of inline system and harness notices in the transcript.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NoticeKind {
    /// Standard context compaction boundary.
    Compacted,
    /// Non-error harness status note.
    Harness,
    /// High-priority emergency compaction warning.
    Emergency,
}

/// Display mode for the reserved lane beneath an assistant message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AssistantFooterMode {
    /// No footer lane (e.g. notices, or empty failed message where the error row follows).
    Hidden,
    /// Active streaming status (`VerbCycler` + `ElapsedTimer`) inside the reserved lane.
    StreamingStatus,
    /// Completed response with copy/model actions visible in the same reserved lane.
    ActionsVisible,
    /// Empty non-error slot reserving [`ACTION_BAR_HEIGHT`] to prevent edge jitter.
    ActionsReserved,
}

/// Computed layout-stability state for an assistant message footer lane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct AssistantFooterState {
    /// Active rendering mode for the footer lane.
    pub mode: AssistantFooterMode,
    /// Whether the lane reserves [`ACTION_BAR_HEIGHT`] logical pixels vertically.
    pub reserve_slot: bool,
    /// Whether interactive actions (`Copy response`) are rendered.
    pub show_actions: bool,
    /// Whether the compact model tag is rendered alongside actions.
    pub show_model_tag: bool,
    /// Baseline opacity of the action bar before hover brightening.
    pub actions_opacity: f32,
}

/// Inputs required to render the layout-stable assistant footer slot.
pub(super) struct FooterRenderParams<'a> {
    /// Stable message identifier used for element IDs.
    pub msg_id: &'a str,
    /// Message markdown content copied by the clipboard control.
    pub content: &'a str,
    /// Optional model identifier displayed as a quiet monospace tag.
    pub model: Option<&'a str>,
    /// Computed footer mode and visibility flags.
    pub footer: AssistantFooterState,
    /// Current runtime execution state shown while streaming.
    pub execution_state: AgentExecutionState,
    /// Active elapsed duration shown while streaming.
    pub elapsed: Duration,
    /// Deterministic run seed passed to [`VerbCycler`].
    pub run_seed: u64,
}

/// Returns whether a transcript row should play its mount fade-and-rise reveal.
///
/// Only the newest *completed* row animates. Actively streaming rows never wrap
/// in entrance motion (avoiding per-token animation wrapper overhead and double
/// vertical motion while tokens expand), and historical rows render immediately
/// when switching or remounting sessions.
#[must_use]
pub(super) const fn should_animate_row_reveal(
    is_streaming: bool,
    message_index: usize,
    total: usize,
) -> bool {
    !is_streaming && total > 0 && message_index + 1 == total
}

/// Heuristically distinguishes interrupted/stopped turns from hard failures
/// using existing error text without changing backend or protocol types.
#[must_use]
pub(super) fn classify_response_failure(error: &str) -> ResponseFailureKind {
    const INTERRUPTED_MARKERS: [&str; 6] = [
        "stopped",
        "interrupt",
        "cancel",
        "abort",
        "user halted",
        "step interrupted",
    ];
    if INTERRUPTED_MARKERS
        .iter()
        .any(|marker| contains_ignore_ascii_case(error, marker))
    {
        ResponseFailureKind::Interrupted
    } else {
        ResponseFailureKind::Failed
    }
}

/// Concise heading matching [`ResponseFailureKind`].
#[must_use]
pub(super) const fn failure_heading(kind: ResponseFailureKind) -> &'static str {
    match kind {
        ResponseFailureKind::Interrupted => "Response stopped",
        ResponseFailureKind::Failed => "Response failed",
    }
}

/// Unwraps provider JSON error envelopes into `type: message` (adapted from
/// `OpenCode` `turn_errors::unwrap_error`), falling back to the raw trimmed text.
#[must_use]
pub(super) fn format_failure_summary(raw: &str) -> String {
    let stripped = raw.strip_prefix("Error:").unwrap_or(raw).trim();
    let parse_json = |input: &str| -> Option<serde_json::Value> {
        let first: serde_json::Value = serde_json::from_str(input).ok()?;
        match first.as_str() {
            Some(inner) => serde_json::from_str(inner.trim()).ok(),
            None => Some(first),
        }
    };
    let candidate = parse_json(stripped).or_else(|| {
        let start = stripped.find('{')?;
        let end = stripped.rfind('}')?;
        (end > start)
            .then(|| parse_json(&stripped[start..=end]))
            .flatten()
    });
    let Some(envelope) = candidate.filter(serde_json::Value::is_object) else {
        return stripped.to_owned();
    };
    let err = &envelope["error"];
    let field = |key: &str| err[key].as_str().filter(|v| !v.is_empty());
    match (field("type"), field("message")) {
        (Some(kind), Some(msg)) => format!("{kind}: {msg}"),
        (None, Some(msg)) => msg.to_owned(),
        (Some(kind), None) => kind.to_owned(),
        (None, None) => field("code")
            .or_else(|| envelope["message"].as_str().filter(|v| !v.is_empty()))
            .or_else(|| err.as_str().filter(|v| !v.is_empty()))
            .map_or_else(|| stripped.to_owned(), str::to_owned),
    }
}

/// Classifies a [`ChatMessage`] as a notice callout, or `None` for normal turns.
#[must_use]
pub(super) fn classify_notice(msg: &ChatMessage) -> Option<NoticeKind> {
    let is_system = msg.role == MessageRole::System;
    let is_harness = msg.role == MessageRole::Assistant
        && msg.tool_calls.is_empty()
        && (msg.content.trim_start().starts_with("[harness]")
            || msg
                .error
                .as_deref()
                .is_some_and(|err| err.starts_with("Harness ")));
    if !is_system && !is_harness {
        return None;
    }
    let has_emergency_marker = |s: &str| {
        contains_ignore_ascii_case(s, "emergency compaction")
            || contains_ignore_ascii_case(s, "emergency context")
    };
    let is_emergency = has_emergency_marker(&msg.content)
        || msg.error.as_deref().is_some_and(has_emergency_marker);
    if is_emergency {
        Some(NoticeKind::Emergency)
    } else if is_harness {
        Some(NoticeKind::Harness)
    } else {
        Some(NoticeKind::Compacted)
    }
}

/// Display label for a [`NoticeKind`].
#[must_use]
pub(super) const fn notice_label(kind: NoticeKind) -> &'static str {
    match kind {
        NoticeKind::Emergency => "Emergency compaction",
        NoticeKind::Harness => "Harness notice",
        NoticeKind::Compacted => "Context compacted",
    }
}

/// Icon associated with a [`NoticeKind`].
#[must_use]
pub(super) const fn notice_icon(kind: NoticeKind) -> IconName {
    match kind {
        NoticeKind::Emergency => IconName::ShieldAlert,
        NoticeKind::Harness => IconName::Info,
        NoticeKind::Compacted => IconName::Layers,
    }
}

/// Inputs for computing the layout-stable assistant footer state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AssistantFooterInputs {
    /// Whether this row renders as a system or harness notice.
    pub is_notice: bool,
    /// Whether tokens are still streaming.
    pub is_streaming: bool,
    /// Whether the message contains non-whitespace body content.
    pub has_content: bool,
    /// Whether a non-empty model identifier is available.
    pub has_model: bool,
    /// Whether an inline error or interruption message is present.
    pub has_error: bool,
}

impl AssistantFooterState {
    const fn hidden() -> Self {
        Self {
            mode: AssistantFooterMode::Hidden,
            reserve_slot: false,
            show_actions: false,
            show_model_tag: false,
            actions_opacity: 0.0,
        }
    }

    const fn reserved(mode: AssistantFooterMode) -> Self {
        Self {
            mode,
            reserve_slot: true,
            show_actions: false,
            show_model_tag: false,
            actions_opacity: 0.0,
        }
    }
}

/// Computes the layout-stable footer lane state for an assistant message.
#[must_use]
pub(super) const fn compute_assistant_footer_state(
    inputs: AssistantFooterInputs,
) -> AssistantFooterState {
    if inputs.is_notice {
        return AssistantFooterState::hidden();
    }
    if inputs.is_streaming {
        return AssistantFooterState::reserved(AssistantFooterMode::StreamingStatus);
    }
    if inputs.has_content {
        return AssistantFooterState {
            mode: AssistantFooterMode::ActionsVisible,
            reserve_slot: true,
            show_actions: true,
            show_model_tag: inputs.has_model,
            actions_opacity: ACTION_BAR_QUIET_OPACITY,
        };
    }
    if inputs.has_error {
        return AssistantFooterState::hidden();
    }
    AssistantFooterState::reserved(AssistantFooterMode::ActionsReserved)
}

/// Shortens provider-prefixed and tier-suffixed model IDs for the quiet footer tag.
#[must_use]
pub(super) fn format_model_display(model_id: &str) -> String {
    let trimmed = model_id.trim();
    let without_provider = trimmed.rsplit('/').next().unwrap_or(trimmed);
    let without_tier = without_provider
        .split(':')
        .next()
        .unwrap_or(without_provider);
    if without_tier.is_empty() {
        trimmed.to_owned()
    } else {
        without_tier.to_owned()
    }
}

/// Renders the calm live streaming status row pairing [`VerbCycler`] and [`ElapsedTimer`]
/// inside a fixed [`STATUS_LANE_HEIGHT`] lane so state changes avoid vertical jump.
pub(super) fn render_streaming_status_row(
    state: AgentExecutionState,
    elapsed: Duration,
    seed: u64,
) -> impl IntoElement {
    h_flex()
        .w_full()
        .min_h(px(STATUS_LANE_HEIGHT))
        .gap(SPACE_SM)
        .items_center()
        .child(
            VerbCycler::new(state, elapsed)
                .pack(VerbPack::Coder)
                .seed(seed)
                .size(14.0),
        )
        .child(ElapsedTimer::new(state, elapsed).size(11.5))
}

/// Renders the layout-stable assistant footer slot (live status, quiet actions,
/// reserved spacer, or hidden empty element).
pub(super) fn render_assistant_footer_slot(
    params: &FooterRenderParams<'_>,
    cx: &App,
) -> AnyElement {
    match params.footer.mode {
        AssistantFooterMode::Hidden => div().into_any_element(),
        AssistantFooterMode::StreamingStatus => {
            render_streaming_status_row(params.execution_state, params.elapsed, params.run_seed)
                .into_any_element()
        }
        AssistantFooterMode::ActionsReserved => {
            div().w_full().h(px(ACTION_BAR_HEIGHT)).into_any_element()
        }
        AssistantFooterMode::ActionsVisible => {
            let muted_fg = cx.theme().muted_foreground;
            let mono = cx.theme().mono_font_family.clone();
            let copy_id = ElementId::from(format!("copy-assistant-{}", params.msg_id));
            let model_tag_id = ElementId::from(format!("model-tag-{}", params.msg_id));
            let copy_value = params.content.to_owned();
            let model_opt = params
                .footer
                .show_model_tag
                .then_some(params.model)
                .flatten()
                .filter(|m| !m.trim().is_empty())
                .map(str::to_owned);

            h_flex()
                .w_full()
                .min_h(px(ACTION_BAR_HEIGHT))
                .gap(SPACE_SM)
                .items_center()
                .opacity(params.footer.actions_opacity)
                .hover(|s| s.opacity(1.0))
                .child(
                    Clipboard::new(copy_id)
                        .value(copy_value)
                        .tooltip("Copy response"),
                )
                .when_some(model_opt, |row, model| {
                    let short = format_model_display(&model);
                    let full_model: SharedString = model.into();
                    row.child(
                        div()
                            .id(model_tag_id)
                            .font_family(mono)
                            .typography(TypeRole::ToolOutput)
                            .text_color(muted_fg)
                            .tooltip(move |window, cx| {
                                Tooltip::new(full_model.clone()).build(window, cx)
                            })
                            .child(short),
                    )
                })
                .into_any_element()
        }
    }
}

/// Renders a calm slim-accented response failure or interrupted turn row.
///
/// Interrupted turns use restrained warning/muted styling rather than error red,
/// while preserving the exact `on_retry` callback contract for both variants.
pub(super) fn render_response_error(
    msg_id: &str,
    raw_error: &str,
    on_retry: Option<SendCallback>,
    cx: &App,
) -> impl IntoElement {
    let kind = classify_response_failure(raw_error);
    let summary = format_failure_summary(raw_error);
    let danger = cx.theme().colors.danger;
    let warning = cx.theme().colors.warning;
    let muted = cx.theme().muted;
    let muted_fg = cx.theme().muted_foreground;
    let fg = cx.theme().foreground;
    let border = cx.theme().border;
    let surface = cx.theme().background;

    let (accent, tint, icon, heading, hover_border) = match kind {
        ResponseFailureKind::Interrupted => (
            warning.opacity(0.85),
            muted.opacity(0.45),
            IconName::CircleStop,
            failure_heading(kind),
            warning.opacity(0.45),
        ),
        ResponseFailureKind::Failed => (
            danger,
            danger.opacity(0.05),
            IconName::OctagonAlert,
            failure_heading(kind),
            danger.opacity(0.45),
        ),
    };
    let retry_id = msg_id.to_owned();

    slim_accent_row(
        accent,
        tint,
        v_flex()
            .flex_1()
            .min_w_0()
            .gap(SPACE_XS)
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .gap(SPACE_SM)
                    .child(
                        h_flex()
                            .gap(SPACE_XS)
                            .items_center()
                            .typography(TypeRole::Label)
                            .text_color(if kind == ResponseFailureKind::Interrupted {
                                fg
                            } else {
                                accent
                            })
                            .child(Icon::new(icon).size(ICON_SM).text_color(accent))
                            .child(heading),
                    )
                    .when_some(on_retry, |row, cb| {
                        row.child(
                            h_flex()
                                .id(ElementId::from(format!("msg-retry-{retry_id}")))
                                .px(SPACE_SM)
                                .py(SPACE_XS)
                                .gap(SPACE_XS)
                                .items_center()
                                .rounded(SM)
                                .border_1()
                                .border_color(border)
                                .bg(surface)
                                .typography(TypeRole::Button)
                                .text_color(fg)
                                .hover(move |s| s.border_color(hover_border))
                                .child(Icon::new(IconName::RefreshCw).size(ICON_XS))
                                .child("Ask to retry")
                                .on_click(move |_, window, cx| cb(&retry_id, window, cx)),
                        )
                    }),
            )
            .when(!summary.is_empty(), |col| {
                col.child(
                    div()
                        .typography(TypeRole::Compact)
                        .text_color(muted_fg)
                        .child(summary),
                )
            }),
    )
}

/// Renders an OpenCode-style compact notice divider (`Compacted`) or slim
/// left-accent callout (`Harness`, `Emergency`) without heavy bordered cards.
pub(super) fn render_notice_callout(
    msg_id: &str,
    content: &str,
    kind: NoticeKind,
    cx: &App,
) -> AnyElement {
    let border = cx.theme().border;
    let muted_fg = cx.theme().muted_foreground;
    let fg = cx.theme().foreground;
    let warning = cx.theme().colors.warning;
    let info = cx.theme().colors.info;
    let label = notice_label(kind);
    let icon = notice_icon(kind);
    let trimmed = content.trim();

    if kind == NoticeKind::Compacted {
        let show_body = !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case(label);
        return v_flex()
            .w_full()
            .gap(SPACE_SM)
            .child(
                h_flex()
                    .w_full()
                    .min_h(px(NOTICE_DIVIDER_HEIGHT))
                    .gap(SPACE_MD)
                    .items_center()
                    .child(div().flex_1().h(HAIRLINE).bg(border.opacity(0.8)))
                    .child(
                        h_flex()
                            .gap(SPACE_XS)
                            .items_center()
                            .flex_shrink_0()
                            .typography(TypeRole::Metadata)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted_fg)
                            .child(Icon::new(icon).size(ICON_XS).text_color(muted_fg))
                            .child(label),
                    )
                    .child(div().flex_1().h(HAIRLINE).bg(border.opacity(0.8))),
            )
            .when(show_body, |col| {
                col.child(
                    div()
                        .typography(TypeRole::Compact)
                        .text_color(muted_fg)
                        .child(TextView::markdown(
                            ElementId::from(format!("md-{msg_id}")),
                            content.to_owned(),
                        )),
                )
            })
            .into_any_element();
    }

    let (accent, tint) = match kind {
        NoticeKind::Emergency => (warning, warning.opacity(0.06)),
        NoticeKind::Harness => (info, info.opacity(0.04)),
        NoticeKind::Compacted => (muted_fg, border.opacity(0.2)),
    };
    slim_accent_row(
        accent,
        tint,
        v_flex()
            .flex_1()
            .min_w_0()
            .gap(SPACE_XS)
            .child(
                h_flex()
                    .gap(SPACE_XS)
                    .items_center()
                    .typography(TypeRole::Label)
                    .text_color(accent)
                    .child(Icon::new(icon).size(ICON_XS).text_color(accent))
                    .child(label),
            )
            .when(!trimmed.is_empty(), |col| {
                col.child(div().typography(TypeRole::Compact).text_color(fg).child(
                    TextView::markdown(ElementId::from(format!("md-{msg_id}")), content.to_owned()),
                ))
            }),
    )
    .into_any_element()
}

fn slim_accent_row(accent: Hsla, tint: Hsla, body: impl IntoElement) -> impl IntoElement {
    h_flex()
        .w_full()
        .gap(SPACE_MD)
        .px(SPACE_SM)
        .py(SPACE_SM)
        .rounded(MD)
        .bg(tint)
        .items_stretch()
        .child(
            div()
                .w(px(ERROR_ACCENT_WIDTH))
                .flex_shrink_0()
                .rounded_full()
                .bg(accent),
        )
        .child(body)
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let n = needle.as_bytes();
    haystack.len() >= n.len()
        && haystack
            .as_bytes()
            .windows(n.len())
            .any(|window| window.eq_ignore_ascii_case(n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use openagent_protocol::{MessageId, SessionId};

    fn sample_message(role: MessageRole, content: &str, error: Option<&str>) -> ChatMessage {
        ChatMessage {
            id: MessageId::new("msg-1"),
            session_id: SessionId::new("sess-1"),
            role,
            content: content.to_owned(),
            reasoning: None,
            tool_calls: Vec::new(),
            plan: Vec::new(),
            created_at: 0,
            model: None,
            error: error.map(str::to_owned),
            is_streaming: false,
        }
    }

    #[test]
    fn classifies_interrupted_vs_failed_responses() {
        for msg in [
            "Stopped by user",
            "Step interrupted",
            "Request cancelled before completion",
            "Generation aborted",
            "USER HALTED turn",
        ] {
            assert_eq!(
                classify_response_failure(msg),
                ResponseFailureKind::Interrupted
            );
            assert_eq!(
                failure_heading(classify_response_failure(msg)),
                "Response stopped"
            );
        }
        for msg in [
            "500 Internal Server Error",
            "Invalid API key",
            "Connection reset by peer",
            "Rate limit exceeded (429)",
        ] {
            assert_eq!(classify_response_failure(msg), ResponseFailureKind::Failed);
            assert_eq!(
                failure_heading(classify_response_failure(msg)),
                "Response failed"
            );
        }
    }

    #[test]
    fn unwraps_json_error_envelopes() {
        assert_eq!(
            format_failure_summary(
                r#"Error: {"error":{"type":"rate_limit","message":"Slow down"}}"#
            ),
            "rate_limit: Slow down"
        );
        assert_eq!(
            format_failure_summary(r#"{"error":{"message":"Quota exhausted"}}"#),
            "Quota exhausted"
        );
        assert_eq!(
            format_failure_summary("Connection reset by peer"),
            "Connection reset by peer"
        );
    }

    #[test]
    fn classifies_notice_kinds_accurately() {
        let user = sample_message(MessageRole::User, "[harness] hello", None);
        assert_eq!(classify_notice(&user), None);

        let compacted = sample_message(MessageRole::System, "Summary of earlier turns", None);
        assert_eq!(classify_notice(&compacted), Some(NoticeKind::Compacted));

        let harness = sample_message(MessageRole::Assistant, "[harness] switched mode", None);
        assert_eq!(classify_notice(&harness), Some(NoticeKind::Harness));

        let emergency_sys = sample_message(
            MessageRole::System,
            "Emergency compaction triggered at 96%",
            None,
        );
        assert_eq!(classify_notice(&emergency_sys), Some(NoticeKind::Emergency));

        let emergency_harness = sample_message(
            MessageRole::Assistant,
            "trimmed context",
            Some("Harness emergency context recovery"),
        );
        assert_eq!(
            classify_notice(&emergency_harness),
            Some(NoticeKind::Emergency)
        );

        let normal = sample_message(MessageRole::Assistant, "Here is the fix.", None);
        assert_eq!(classify_notice(&normal), None);
    }

    #[test]
    fn gates_row_reveal_animation_to_newest_completed_message() {
        assert!(!should_animate_row_reveal(true, 0, 1));
        assert!(!should_animate_row_reveal(true, 4, 5));
        assert!(!should_animate_row_reveal(false, 0, 0));
        assert!(!should_animate_row_reveal(false, 5, 5));
        assert!(!should_animate_row_reveal(false, 0, 5));
        assert!(!should_animate_row_reveal(false, 3, 5));
        assert!(should_animate_row_reveal(false, 4, 5));
        assert!(should_animate_row_reveal(false, 0, 1));
    }

    #[test]
    fn footer_state_reserves_consistent_lane_across_stream_lifecycle() {
        const BASE: AssistantFooterInputs = AssistantFooterInputs {
            is_notice: false,
            is_streaming: false,
            has_content: false,
            has_model: false,
            has_error: false,
        };

        let notice = compute_assistant_footer_state(AssistantFooterInputs {
            is_notice: true,
            has_content: true,
            has_model: true,
            ..BASE
        });
        assert_eq!(notice.mode, AssistantFooterMode::Hidden);
        assert!(!notice.reserve_slot && !notice.show_actions);

        let streaming = compute_assistant_footer_state(AssistantFooterInputs {
            is_streaming: true,
            has_content: true,
            has_model: true,
            ..BASE
        });
        assert_eq!(streaming.mode, AssistantFooterMode::StreamingStatus);
        assert!(streaming.reserve_slot && !streaming.show_actions && !streaming.show_model_tag);

        let completed = compute_assistant_footer_state(AssistantFooterInputs {
            has_content: true,
            has_model: true,
            ..BASE
        });
        assert_eq!(completed.mode, AssistantFooterMode::ActionsVisible);
        assert!(completed.reserve_slot && completed.show_actions && completed.show_model_tag);
        assert!((completed.actions_opacity - ACTION_BAR_QUIET_OPACITY).abs() < f32::EPSILON);

        let completed_no_model = compute_assistant_footer_state(AssistantFooterInputs {
            has_content: true,
            ..BASE
        });
        assert!(!completed_no_model.show_model_tag);

        let empty_failed = compute_assistant_footer_state(AssistantFooterInputs {
            has_error: true,
            ..BASE
        });
        assert_eq!(empty_failed.mode, AssistantFooterMode::Hidden);
        assert!(!empty_failed.reserve_slot);

        let empty_idle = compute_assistant_footer_state(BASE);
        assert_eq!(empty_idle.mode, AssistantFooterMode::ActionsReserved);
        assert!(empty_idle.reserve_slot && !empty_idle.show_actions);
    }

    #[test]
    fn layout_stability_heights_match_between_streaming_and_completed_lanes() {
        assert!((STATUS_LANE_HEIGHT - ACTION_BAR_HEIGHT).abs() < f32::EPSILON);
        assert!((STATUS_LANE_HEIGHT - 24.0).abs() < f32::EPSILON);
        assert!((NOTICE_DIVIDER_HEIGHT - 20.0).abs() < f32::EPSILON);
        assert!((ERROR_ACCENT_WIDTH - 2.0).abs() < f32::EPSILON);
    }

    #[test]
    fn shortens_provider_prefixed_and_tiered_model_ids() {
        assert_eq!(
            format_model_display("nvidia/nemotron-3-nano-omni-30b-a3b-reasoning:free"),
            "nemotron-3-nano-omni-30b-a3b-reasoning"
        );
        assert_eq!(
            format_model_display("claude-sonnet-4-5"),
            "claude-sonnet-4-5"
        );
        assert_eq!(format_model_display("openai/gpt-5"), "gpt-5");
    }
}
