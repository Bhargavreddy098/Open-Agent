//! Welcome screen, editorial composer, onboarding banner, and Markdown transcript
//! matching Electron's `WelcomeView.tsx`, `Composer.tsx`, `OnboardingBanner.tsx`, and `ChatView.tsx`.

mod api;
mod banners;
mod composer_bar;
mod follow_edge;
mod message_parts;
mod overlays;
mod streaming_presentation;
#[cfg(test)]
mod tests;
mod transcript;
mod user_message;
mod welcome;

use crate::approval_card::ApprovalCardState;
use crate::composer::AttachedFile;
use crate::model_picker::ModelPickerState;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, ScrollHandle,
    SharedString, Styled as _, Subscription, Window, canvas, div, px,
};
use openagent_protocol::{
    AgentExecutionState, ChatMessage, ContextMetrics, EffortLevel, HarnessMode, ModelConfig,
    PermissionDecision, PermissionMode, PermissionRequest, PlanStep,
};
use openagent_theme::{ElapsedClock, motion_spring_in};
use std::collections::BTreeSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

pub(super) type SendCallback = Rc<dyn Fn(&str, &mut Window, &mut App)>;
pub(super) type ActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;
pub(super) type PermissionCallback = Rc<dyn Fn(PermissionDecision, &mut Window, &mut App)>;
pub(super) type PermissionModeCallback = Rc<dyn Fn(PermissionMode, &mut Window, &mut App)>;
pub(super) type EffortCallback = Rc<dyn Fn(EffortLevel, &mut Window, &mut App)>;
pub(super) type ModelTargetCallback = Rc<dyn Fn(&str, &str, &mut Window, &mut App)>;
pub(super) type FileSizeCallback = Rc<dyn Fn(&Path) -> u64>;
pub(super) type CiteCallback = Arc<dyn Fn(u32, &mut Window, &mut App) + Send + Sync>;

/// Minimum horizontal delta (in logical pixels) before a newly measured chat
/// pane width updates layout state or schedules a deferred relayout pass.
const PANE_WIDTH_EPSILON: f32 = 0.5;

/// Resolves the reading column width for `mode` inside a pane of `pane_width` pixels.
pub(super) fn resolve_column_width(mode: openagent_theme::SessionWidth, pane_width: f32) -> f32 {
    openagent_theme::session_column(mode, f64::from(pane_width))
}

/// Retained chat surface supporting both the welcome prompt screen and active transcripts.
pub struct ChatWorkspaceView {
    composer_input: Entity<TextareaState>,
    composer_focused: bool,
    model_search_input: Entity<InputState>,
    transcript_scroll: ScrollHandle,
    follow_edge: follow_edge::FollowEdgeController,
    motion_epoch: std::time::Instant,
    follow_edge_pending: bool,
    last_max_offset_y: f32,
    session_width: openagent_theme::SessionWidth,
    pane_width: Option<f32>,
    current_column: f32,
    send_on_enter: bool,
    auto_scroll: bool,
    harness_mode: HarnessMode,
    draft_text: String,
    attached_files: Vec<AttachedFile>,
    messages: Vec<ChatMessage>,
    active_plan: Vec<PlanStep>,
    pending_permission: Option<PermissionRequest>,
    approval_card: Option<ApprovalCardState>,
    available_models: Vec<ModelConfig>,
    model_picker: ModelPickerState,
    provider_configured: bool,
    workspace_label: SharedString,
    model_label: SharedString,
    permission_mode: PermissionMode,
    effort: EffortLevel,
    reasoning_supported: bool,
    streaming: bool,
    execution_state: AgentExecutionState,
    run_clock: ElapsedClock,
    run_seed: u64,
    context_metrics: ContextMetrics,
    expanded_tools: BTreeSet<String>,
    expanded_reasoning: BTreeSet<String>,
    plan_collapsed: bool,
    active_skill_names: Vec<String>,
    subagents: Vec<(SharedString, SharedString, bool)>,
    on_send: Option<SendCallback>,
    on_stop: Option<ActionCallback>,
    on_compact: Option<ActionCallback>,
    on_retry_tool: Option<SendCallback>,
    on_attach_files: Option<ActionCallback>,
    on_file_size: Option<FileSizeCallback>,
    on_open_providers: Option<ActionCallback>,
    on_open_integrations: Option<ActionCallback>,
    on_open_folder: Option<ActionCallback>,
    on_trust_workspace: Option<ActionCallback>,
    on_permission_mode_change: Option<PermissionModeCallback>,
    on_effort_change: Option<EffortCallback>,
    on_resolve_permission: Option<PermissionCallback>,
    on_select_model: Option<SendCallback>,
    on_select_model_target: Option<ModelTargetCallback>,
    on_cite: Option<CiteCallback>,
    workspace_untrusted: bool,
    write_lease_owner: Option<SharedString>,
    frame_stats: Option<TranscriptFrameStats>,
    _subscriptions: Vec<Subscription>,
}

/// Optional env-gated (`OPENAGENT_FRAME_STATS=1`) frame-delta recorder for
/// native production transcript streaming measurements.
struct TranscriptFrameStats {
    was_streaming: bool,
    last_render_at: Option<std::time::Instant>,
    deltas_ms: Vec<f64>,
    sample_count_total: usize,
    flushed: bool,
}

impl TranscriptFrameStats {
    fn from_env() -> Option<Self> {
        (std::env::var("OPENAGENT_FRAME_STATS").as_deref() == Ok("1")).then(|| Self {
            was_streaming: false,
            last_render_at: None,
            deltas_ms: Vec::new(),
            sample_count_total: 0,
            flushed: false,
        })
    }

    fn record_render(&mut self, streaming: bool) {
        let now = std::time::Instant::now();
        if streaming {
            if !self.was_streaming {
                self.deltas_ms.clear();
                self.sample_count_total = 0;
                self.last_render_at = Some(now);
                self.flushed = false;
            } else if let Some(prev) = self.last_render_at {
                self.deltas_ms
                    .push(now.duration_since(prev).as_secs_f64() * 1000.0);
                self.sample_count_total += 1;
                self.last_render_at = Some(now);
            }
        } else if self.was_streaming && !self.flushed && !self.deltas_ms.is_empty() {
            self.flush();
        }
        self.was_streaming = streaming;
    }

    fn flush(&mut self) {
        self.flushed = true;
        let mut sorted = self.deltas_ms.clone();
        sorted.sort_by(f64::total_cmp);
        let n = sorted.len();
        let p50 = sorted[n / 2];
        let p95 = sorted[((n * 95) / 100).min(n - 1)];
        let max = sorted[n - 1];
        let json = format!(
            "{{\"source\":\"ChatWorkspaceView\",\"sample_count\":{n},\"p50_ms\":{p50:.3},\"p95_ms\":{p95:.3},\"max_ms\":{max:.3},\"frame_requests\":{}}}\n",
            self.sample_count_total
        );
        eprint!("OPENAGENT_FRAME_STATS {json}");
    }
}

impl ChatWorkspaceView {
    /// Creates a new chat workspace view bound to the given window.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Ask anything about this codebase, or describe a change…")
                .auto_grow(2, 10)
                .submit_on_enter(true)
        });
        let model_search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search models…"));
        let subscription = cx.subscribe_in(
            &composer_input,
            window,
            |this, state, event, window, cx| match event {
                InputEvent::Change => {
                    this.draft_text = state.read(cx).value().to_string();
                    cx.notify();
                }
                InputEvent::PressEnter { secondary, shift } => {
                    if *secondary || (this.send_on_enter && !*shift) {
                        this.submit_draft(window, cx);
                    }
                }
                InputEvent::Focus => {
                    if !this.composer_focused {
                        this.composer_focused = true;
                        cx.notify();
                    }
                }
                InputEvent::Blur => {
                    if this.composer_focused {
                        this.composer_focused = false;
                        cx.notify();
                    }
                }
            },
        );
        let search_sub =
            cx.subscribe_in(&model_search_input, window, |this, state, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = state.read(cx).value().to_string();
                    this.model_picker.set_query(query);
                    cx.notify();
                }
            });

        Self {
            composer_input,
            composer_focused: false,
            model_search_input,
            transcript_scroll: ScrollHandle::new(),
            follow_edge: follow_edge::FollowEdgeController::new(),
            motion_epoch: std::time::Instant::now(),
            follow_edge_pending: false,
            last_max_offset_y: 0.0,
            session_width: openagent_theme::SessionWidth::Default,
            pane_width: None,
            current_column: openagent_theme::SESSION_DEFAULT,
            send_on_enter: true,
            auto_scroll: true,
            harness_mode: HarnessMode::Standard,
            draft_text: String::new(),
            attached_files: Vec::new(),
            messages: Vec::new(),
            active_plan: Vec::new(),
            pending_permission: None,
            approval_card: None,
            available_models: Vec::new(),
            model_picker: ModelPickerState::new(),
            provider_configured: false,
            workspace_label: "No folder selected".into(),
            model_label: "Select model".into(),
            permission_mode: PermissionMode::Ask,
            effort: EffortLevel::Medium,
            reasoning_supported: false,
            streaming: false,
            execution_state: AgentExecutionState::Idle,
            run_clock: ElapsedClock::new(),
            run_seed: 1,
            context_metrics: ContextMetrics::default(),
            expanded_tools: BTreeSet::new(),
            expanded_reasoning: BTreeSet::new(),
            plan_collapsed: false,
            active_skill_names: Vec::new(),
            subagents: Vec::new(),
            on_send: None,
            on_stop: None,
            on_compact: None,
            on_retry_tool: None,
            on_attach_files: None,
            on_file_size: None,
            on_open_providers: None,
            on_open_integrations: None,
            on_open_folder: None,
            on_trust_workspace: None,
            on_permission_mode_change: None,
            on_effort_change: None,
            on_resolve_permission: None,
            on_select_model: None,
            on_select_model_target: None,
            on_cite: None,
            workspace_untrusted: false,
            write_lease_owner: None,
            frame_stats: TranscriptFrameStats::from_env(),
            _subscriptions: vec![subscription, search_sub],
        }
    }

    /// Returns the active session reading column mode.
    pub const fn session_width(&self) -> openagent_theme::SessionWidth {
        self.session_width
    }

    /// Returns the resolved reading column width in logical pixels.
    pub const fn current_column(&self) -> f32 {
        self.current_column
    }

    /// Returns the most recently measured chat pane width in logical pixels, if painted.
    pub const fn measured_pane_width(&self) -> Option<f32> {
        self.pane_width
    }

    /// Records a measured chat pane width and returns `true` when the resolved
    /// column width shifted enough to require a deferred relayout pass.
    pub(super) fn record_pane_width(&mut self, width: f32) -> bool {
        if !width.is_finite() || width <= 0.0 {
            return false;
        }
        let width_changed = self
            .pane_width
            .is_none_or(|prev| (width - prev).abs() > PANE_WIDTH_EPSILON);
        if !width_changed {
            return false;
        }
        let prev_column = self.current_column;
        let next_column = resolve_column_width(self.session_width, width);
        self.pane_width = Some(width);
        self.current_column = next_column;
        (next_column - prev_column).abs() > PANE_WIDTH_EPSILON
    }

    /// Reconciles follow-edge scroll state after prepaint updates `max_offset`.
    ///
    /// Returns `true` when a deferred notify is needed to drive the follow-edge
    /// spring against the newly measured transcript extent.
    pub(super) fn sync_follow_edge_after_prepaint(&mut self, max_offset_y: f32) -> bool {
        if self.messages.is_empty() || !self.auto_scroll {
            self.follow_edge_pending = false;
            self.last_max_offset_y = max_offset_y.max(0.0);
            return false;
        }
        let changed = (max_offset_y - self.last_max_offset_y).abs() > PANE_WIDTH_EPSILON;
        if self.follow_edge_pending {
            if max_offset_y > 0.0 && changed {
                return true;
            }
            // Prepaint finished with no new scrollable extent: clear the pending
            // flag so a later user scroll-up never snaps back on an unrelated render.
            self.follow_edge_pending = false;
            self.last_max_offset_y = max_offset_y.max(0.0);
            return false;
        }
        self.follow_edge.is_active() && changed
    }

    /// Advances or reconciles the retained follow-edge scroll animation for the
    /// current render pass.
    fn drive_follow_edge(&mut self, window: &Window) {
        if self.messages.is_empty() {
            self.follow_edge.cancel();
            self.follow_edge_pending = false;
            self.last_max_offset_y = 0.0;
            return;
        }
        let current_y = self.transcript_scroll.offset().y.as_f32();
        let max_y = self.transcript_scroll.max_offset().y.as_f32();
        let now_s = self.motion_epoch.elapsed().as_secs_f64();
        let max_changed = (max_y - self.last_max_offset_y).abs() > PANE_WIDTH_EPSILON;

        if self.follow_edge.is_active()
            && !self.follow_edge_pending
            && self.follow_edge.user_scrolled_away(current_y, max_y)
        {
            self.follow_edge.cancel();
            self.last_max_offset_y = max_y;
            return;
        }

        if self.follow_edge_pending {
            if !self.auto_scroll {
                self.follow_edge.cancel();
                self.follow_edge_pending = false;
                self.last_max_offset_y = max_y;
                return;
            }
            if max_y <= 0.0 {
                self.transcript_scroll.scroll_to_bottom();
                self.last_max_offset_y = max_y;
                return;
            }
            if max_changed || (current_y + max_y).abs() > PANE_WIDTH_EPSILON {
                self.follow_edge_pending = false;
                self.last_max_offset_y = max_y;
                let target_y = follow_edge::FollowEdgeController::target_for_max_offset(max_y);
                let _ = self.follow_edge.update_target(
                    current_y,
                    target_y,
                    follow_edge::FollowDisposition::Follow,
                    now_s,
                );
                let _ = self
                    .follow_edge
                    .drive_scroll(&self.transcript_scroll, window, now_s);
                return;
            }
            // Wait for sync_follow_edge_after_prepaint to inspect the updated max_offset_y.
            return;
        }

        if self.follow_edge.is_active() {
            if max_changed {
                self.last_max_offset_y = max_y;
                let target_y = follow_edge::FollowEdgeController::target_for_max_offset(max_y);
                let _ = self.follow_edge.update_target(
                    current_y,
                    target_y,
                    follow_edge::FollowDisposition::Follow,
                    now_s,
                );
            }
            let _ = self
                .follow_edge
                .drive_scroll(&self.transcript_scroll, window, now_s);
        } else {
            self.last_max_offset_y = max_y;
        }
    }

    pub(super) fn submit_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let trimmed = self.draft_text.trim().to_owned();
        if trimmed.is_empty() && self.attached_files.is_empty() {
            return;
        }
        let payload = if self.attached_files.is_empty() {
            trimmed
        } else {
            let names: Vec<String> = self
                .attached_files
                .iter()
                .map(|f| f.path().display().to_string())
                .collect();
            if trimmed.is_empty() {
                format!("[Attached: {}]", names.join(", "))
            } else {
                format!("{trimmed}\n\n[Attached: {}]", names.join(", "))
            }
        };
        self.draft_text.clear();
        self.attached_files.clear();
        self.composer_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        if let Some(cb) = self.on_send.clone() {
            window.defer(cx, move |window, cx| {
                cb(&payload, window, cx);
            });
        }
        cx.notify();
    }
}

impl Render for ChatWorkspaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let available = self
            .pane_width
            .unwrap_or_else(|| window.viewport_size().width.as_f32());
        self.current_column = resolve_column_width(self.session_width, available);
        if let Some(stats) = self.frame_stats.as_mut() {
            stats.record_render(self.streaming);
        }
        self.drive_follow_edge(window);
        let weak_measure = cx.entity().downgrade();
        let gutter = openagent_theme::tokens::COMPOSER_GUTTER;
        v_flex()
            .relative()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .bg(cx.theme().background)
            .when(self.workspace_untrusted, |col| {
                col.child(motion_spring_in(
                    "trust-banner-enter",
                    -6.0,
                    v_flex().w_full().items_center().px(gutter).pt_3().child(
                        div()
                            .w_full()
                            .max_w(px(self.current_column))
                            .child(self.render_trust_banner(cx)),
                    ),
                ))
            })
            .when(
                !self.provider_configured && !self.messages.is_empty(),
                |col| {
                    col.child(motion_spring_in(
                        "onboarding-banner-enter",
                        -6.0,
                        v_flex().w_full().items_center().px(gutter).pt_3().child(
                            div()
                                .w_full()
                                .max_w(px(self.current_column))
                                .child(self.render_onboarding_banner(cx)),
                        ),
                    ))
                },
            )
            .child(if self.messages.is_empty() {
                self.render_welcome(cx).into_any_element()
            } else {
                self.render_transcript(cx).into_any_element()
            })
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let width = bounds.size.width.as_f32();
                        let needs_notify = weak_measure
                            .update(cx, |this, _| {
                                let resized = this.record_pane_width(width);
                                let max_y = this.transcript_scroll.max_offset().y.as_f32();
                                let edge = this.sync_follow_edge_after_prepaint(max_y);
                                resized || edge
                            })
                            .unwrap_or(false);
                        if needs_notify {
                            let weak = weak_measure;
                            // Defer notification until DrawPhase::None so GPUI schedules
                            // and wakes a single relayout frame.
                            window.defer(cx, move |_, cx| {
                                if let Some(view) = weak.upgrade() {
                                    view.update(cx, |_, cx| cx.notify());
                                }
                            });
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full(),
            )
    }
}
