//! Public setters, getters, and callback registration methods for [`ChatWorkspaceView`].

use super::ChatWorkspaceView;
use crate::approval_card::{ApprovalCardState, ApprovalRequest};
use crate::composer::AttachedFile;
use gpui_kit::{App, Context, SharedString, Window};
use openagent_protocol::{
    AgentExecutionState, ChatMessage, ContextMetrics, EffortLevel, HarnessMode, ModelConfig,
    PermissionDecision, PermissionMode, PermissionRequest, PlanStep,
};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

impl ChatWorkspaceView {
    /// Updates displayed messages and active task plan.
    pub fn set_messages(
        &mut self,
        messages: Vec<ChatMessage>,
        plan: Vec<PlanStep>,
        streaming: bool,
        cx: &mut Context<Self>,
    ) {
        let messages_changed = self.messages != messages;
        self.messages = messages;
        self.active_plan = plan;
        self.streaming = streaming;
        if self.messages.is_empty() {
            self.follow_edge.cancel();
            self.follow_edge_pending = false;
            self.last_max_offset_y = 0.0;
        } else if messages_changed {
            let current_y = self.transcript_scroll.offset().y.as_f32();
            let max_y = self.transcript_scroll.max_offset().y.as_f32();
            let near_bottom = !self.follow_edge.user_scrolled_away(current_y, max_y);
            if self.auto_scroll && near_bottom {
                let action = openagent_theme::motion::active_action(
                    openagent_theme::motion::MotionKind::Layout,
                );
                if action == openagent_theme::motion::ReducedAction::Immediate {
                    self.follow_edge.cancel();
                    self.follow_edge_pending = false;
                    self.transcript_scroll.scroll_to_bottom();
                } else {
                    self.follow_edge_pending = true;
                }
            } else {
                self.follow_edge.cancel();
                self.follow_edge_pending = false;
            }
        }
        cx.notify();
    }

    /// Updates whether plain Enter submits the composer or inserts a newline.
    pub fn set_send_on_enter(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.send_on_enter = enabled;
        self.composer_input.update(cx, |input, cx| {
            input.set_submit_on_enter(enabled, cx);
        });
        cx.notify();
    }

    /// Updates whether new transcript content scrolls the transcript to the bottom.
    pub fn set_auto_scroll(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.auto_scroll = enabled;
        if !enabled {
            self.follow_edge.cancel();
            self.follow_edge_pending = false;
        }
        cx.notify();
    }

    /// Updates the active harness mode used to gate mode-specific controls.
    pub fn set_harness_mode(&mut self, mode: HarnessMode, cx: &mut Context<Self>) {
        self.harness_mode = mode;
        cx.notify();
    }

    /// Updates provider configuration status for the onboarding banner.
    pub fn set_provider_configured(&mut self, configured: bool, cx: &mut Context<Self>) {
        self.provider_configured = configured;
        cx.notify();
    }

    /// Updates workspace folder label shown in the footer and selector chip.
    pub fn set_workspace_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.workspace_label = label.into();
        cx.notify();
    }

    /// Updates active model label shown inside the composer bar.
    pub fn set_model_label(&mut self, label: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.model_label = label.into();
        cx.notify();
    }

    /// Updates available models for the composer model picker popover.
    pub fn set_available_models(&mut self, models: Vec<ModelConfig>, cx: &mut Context<Self>) {
        self.available_models = models;
        cx.notify();
    }

    /// Shows or clears the pending tool permission approval card.
    pub fn set_pending_permission(
        &mut self,
        request: Option<PermissionRequest>,
        cx: &mut Context<Self>,
    ) {
        self.approval_card = request.as_ref().map(|req| {
            ApprovalCardState::new(ApprovalRequest::from_permission(req, Instant::now(), None))
        });
        self.pending_permission = request;
        cx.notify();
    }

    /// Updates the currently selected permission mode.
    pub fn set_permission_mode(&mut self, mode: PermissionMode, cx: &mut Context<Self>) {
        self.permission_mode = mode;
        cx.notify();
    }

    /// Returns the currently selected permission mode.
    pub const fn permission_mode(&self) -> PermissionMode {
        self.permission_mode
    }

    /// Returns the active reasoning effort level.
    pub const fn effort(&self) -> EffortLevel {
        self.effort
    }

    /// Updates the displayed reasoning effort level.
    pub fn set_effort(&mut self, effort: EffortLevel, cx: &mut Context<Self>) {
        if self.effort != effort {
            self.effort = effort;
            cx.notify();
        }
    }

    /// Updates whether the active model supports reasoning effort control.
    pub fn set_reasoning_supported(&mut self, supported: bool, cx: &mut Context<Self>) {
        if self.reasoning_supported != supported {
            self.reasoning_supported = supported;
            cx.notify();
        }
    }

    /// Registers reasoning effort change callback.
    pub fn set_on_effort_change(
        &mut self,
        handler: impl Fn(EffortLevel, &mut Window, &mut App) + 'static,
    ) {
        self.on_effort_change = Some(Rc::new(handler));
    }

    /// Registers `(provider_id, model_id)` model picker callback.
    pub fn set_on_select_model_target(
        &mut self,
        handler: impl Fn(&str, &str, &mut Window, &mut App) + 'static,
    ) {
        self.on_select_model_target = Some(Rc::new(handler));
    }

    /// Registers permission approval decision callback.
    pub fn set_on_resolve_permission(
        &mut self,
        handler: impl Fn(PermissionDecision, &mut Window, &mut App) + 'static,
    ) {
        self.on_resolve_permission = Some(Rc::new(handler));
    }

    /// Registers model picker selection callback.
    pub fn set_on_select_model(&mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.on_select_model = Some(Rc::new(handler));
    }

    /// Registers send message callback.
    pub fn set_on_send(&mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.on_send = Some(Rc::new(handler));
    }

    /// Registers citation click callback for inline `[n]` markers in assistant Markdown.
    pub fn set_on_cite(
        &mut self,
        handler: impl Fn(u32, &mut Window, &mut App) + Send + Sync + 'static,
    ) {
        self.on_cite = Some(Arc::new(handler));
    }

    /// Updates live agent execution state for morphing indicators and the elapsed clock.
    pub fn set_execution_state(&mut self, state: AgentExecutionState, cx: &mut Context<Self>) {
        let now = Instant::now();
        let was_active = self.execution_state.is_active();
        if !was_active && state.is_active() {
            self.run_seed = self.run_seed.wrapping_add(1).max(1);
            self.run_clock.start(state, now);
        } else {
            self.run_clock.transition(state, now);
        }
        self.execution_state = state;
        cx.notify();
    }

    /// Updates context window usage metrics displayed in the composer footer.
    pub fn set_context_metrics(&mut self, metrics: ContextMetrics, cx: &mut Context<Self>) {
        self.context_metrics = metrics;
        cx.notify();
    }

    /// Updates active skill badges shown near the composer.
    pub fn set_active_skills(&mut self, names: Vec<String>, cx: &mut Context<Self>) {
        self.active_skill_names = names;
        cx.notify();
    }

    /// Updates live subagent summaries displayed in the `Agents working` strip.
    pub fn set_subagents(
        &mut self,
        subagents: Vec<(SharedString, SharedString, bool)>,
        cx: &mut Context<Self>,
    ) {
        self.subagents = subagents;
        cx.notify();
    }

    /// Registers compact context callback.
    pub fn set_on_compact(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_compact = Some(Rc::new(handler));
    }

    /// Registers retry failed tool callback.
    pub fn set_on_retry_tool(&mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) {
        self.on_retry_tool = Some(Rc::new(handler));
    }

    /// Registers stop streaming callback.
    pub fn set_on_stop(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_stop = Some(Rc::new(handler));
    }

    /// Registers file attachment picker callback.
    pub fn set_on_attach_files(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_attach_files = Some(Rc::new(handler));
    }

    /// Registers the file-size probe callback used to measure composer attachments.
    pub fn set_on_file_size(&mut self, handler: impl Fn(&Path) -> u64 + 'static) {
        self.on_file_size = Some(Rc::new(handler));
    }

    /// Appends local file paths selected by the user to the composer attachment list.
    pub fn add_attached_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let on_file_size = self.on_file_size.clone();
        for path in paths {
            if !self.attached_files.iter().any(|f| f.path() == &path) {
                let size_bytes = on_file_size.as_ref().map_or(0, |probe| probe(&path));
                self.attached_files
                    .push(AttachedFile::from_path(path, size_bytes));
            }
        }
        cx.notify();
    }

    /// Returns a snapshot of currently attached files.
    pub fn attached_files(&self) -> &[AttachedFile] {
        &self.attached_files
    }

    /// Registers add provider navigation callback.
    pub fn set_on_open_providers(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_open_providers = Some(Rc::new(handler));
    }

    /// Registers integrations / MCP navigation callback for `Connect apps`.
    pub fn set_on_open_integrations(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_open_integrations = Some(Rc::new(handler));
    }

    /// Registers workspace folder picker callback.
    pub fn set_on_open_folder(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_open_folder = Some(Rc::new(handler));
    }

    /// Registers the trust-workspace confirmation callback.
    pub fn set_on_trust_workspace(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_trust_workspace = Some(Rc::new(handler));
    }

    /// Registers the permission-mode change callback fired after the composer
    /// mode pill cycles to a new mode.
    pub fn set_on_permission_mode_change(
        &mut self,
        handler: impl Fn(PermissionMode, &mut Window, &mut App) + 'static,
    ) {
        self.on_permission_mode_change = Some(Rc::new(handler));
    }

    /// Updates whether the active workspace is untrusted, showing the trust banner.
    pub fn set_workspace_untrusted(&mut self, untrusted: bool, cx: &mut Context<Self>) {
        if self.workspace_untrusted != untrusted {
            self.workspace_untrusted = untrusted;
            cx.notify();
        }
    }

    /// Updates the active workspace write-lease owner badge shown in the composer footer.
    pub fn set_write_lease_owner(&mut self, owner: Option<String>, cx: &mut Context<Self>) {
        let next = owner.map(SharedString::from);
        if self.write_lease_owner != next {
            self.write_lease_owner = next;
            cx.notify();
        }
    }
}
