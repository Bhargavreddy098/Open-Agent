//! Welcome screen, editorial composer, onboarding banner, and Markdown transcript
//! matching Electron's `WelcomeView.tsx`, `Composer.tsx`, `OnboardingBanner.tsx`, and `ChatView.tsx`.

use crate::approval_card::{ApprovalCard, ApprovalCardState, ApprovalRequest};
use crate::composer::{AttachedFile, format_bytes};
use crate::model_picker::{ModelPicker, ModelPickerState, ModelSelection};
use crate::reasoning_block::{ReasoningBlock, ReasoningStatus};
use crate::streaming_markdown::StreamingMarkdown;
use crate::tool_cards::{render_plan_timeline, render_tool_card};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::text::TextView;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, AppContext as _, Context, CursorStyle, ElementId, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, px,
};
use openagent_protocol::{
    AgentExecutionState, ChatMessage, ContextMetrics, EffortLevel, HarnessMode, MessageRole,
    ModelConfig, PermissionDecision, PermissionMode, PermissionRequest, PlanStep,
};
use openagent_theme::{
    ElapsedClock, ElapsedTimer, MotionDuration, Skeleton, SkeletonShape, VerbCycler, VerbPack,
    card_shadow, connect_app_badges, format_tokens, motion_div, motion_fade_up, motion_spring_in,
    openagent_mark, subtle_shadow,
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let n = needle.as_bytes();
    haystack.len() >= n.len()
        && haystack
            .as_bytes()
            .windows(n.len())
            .any(|w| w.eq_ignore_ascii_case(n))
}

const QUICK_ACTION_ROW_1: &[(IconName, &str, &str)] = &[
    (
        IconName::BookOpen,
        "Company knowledge",
        "Search and summarize key knowledge, architecture, and documentation in this workspace.",
    ),
    (
        IconName::FileText,
        "Create document",
        "Draft a well-structured document outlining the goals, design, and next steps.",
    ),
    (
        IconName::Presentation,
        "Create presentation",
        "Create a clear slide-by-slide presentation outline with key talking points.",
    ),
    (
        IconName::Table,
        "Create table",
        "Organize the key details and comparisons into a clean structured table.",
    ),
];

const QUICK_ACTION_ROW_2: &[(IconName, &str, &str)] = &[
    (
        IconName::Image,
        "Generate image",
        "Help me design a concept and detailed prompt for a visual asset or diagram.",
    ),
    (
        IconName::Telescope,
        "Deep research",
        "Perform a thorough investigation and synthesize findings with clear references.",
    ),
    (
        IconName::ChartColumn,
        "Visualize data",
        "Analyze the available data and propose clear charts or visual summaries.",
    ),
];

type SendCallback = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type ActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type PermissionCallback = Rc<dyn Fn(PermissionDecision, &mut Window, &mut App)>;
type PermissionModeCallback = Rc<dyn Fn(PermissionMode, &mut Window, &mut App)>;
type EffortCallback = Rc<dyn Fn(EffortLevel, &mut Window, &mut App)>;
type ModelTargetCallback = Rc<dyn Fn(&str, &str, &mut Window, &mut App)>;
type FileSizeCallback = Rc<dyn Fn(&Path) -> u64>;
type CiteCallback = Arc<dyn Fn(u32, &mut Window, &mut App) + Send + Sync>;

/// Retained chat surface supporting both the welcome prompt screen and active transcripts.
pub struct ChatWorkspaceView {
    composer_input: Entity<TextareaState>,
    model_search_input: Entity<InputState>,
    transcript_scroll: ScrollHandle,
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
    _subscriptions: Vec<Subscription>,
}

impl ChatWorkspaceView {
    /// Creates a new chat workspace view bound to the given window.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Help me think through…")
                .auto_grow(2, 8)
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
                InputEvent::Focus | InputEvent::Blur => {}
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
            model_search_input,
            transcript_scroll: ScrollHandle::new(),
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
            _subscriptions: vec![subscription, search_sub],
        }
    }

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
        if self.auto_scroll && messages_changed && !self.messages.is_empty() {
            self.transcript_scroll.scroll_to_bottom();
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

    fn submit_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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

    fn render_trust_banner(&self, cx: &Context<Self>) -> impl IntoElement {
        let on_trust = self.on_trust_workspace.clone();
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;

        h_flex()
            .w_full()
            .px_4()
            .py_2p5()
            .gap_3()
            .justify_between()
            .items_center()
            .rounded(px(6.))
            .bg(muted)
            .border_1()
            .border_color(border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .child(Icon::new(IconName::CirclePlus).size(px(16.)).text_color(fg))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .text_size(px(13.))
                            .text_color(fg)
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("This workspace is untrusted."),
                            )
                            .child(
                                "The agent cannot run commands or tools here until you trust it.",
                            ),
                    ),
            )
            .child(
                h_flex()
                    .id("trust-workspace")
                    .gap_1p5()
                    .items_center()
                    .flex_shrink_0()
                    .px_4()
                    .py_1p5()
                    .rounded_full()
                    .border_1()
                    .border_color(border)
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| s.bg(hover_bg))
                    .child("Trust workspace")
                    .child(Icon::new(IconName::ArrowRight).size(px(14.)))
                    .on_click(move |_, window, cx| {
                        if let Some(cb) = &on_trust {
                            cb(window, cx);
                        }
                    }),
            )
    }

    fn render_onboarding_banner(&self, cx: &Context<Self>) -> impl IntoElement {
        let on_providers = self.on_open_providers.clone();
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;

        h_flex()
            .w_full()
            .px_4()
            .py_2p5()
            .gap_3()
            .justify_between()
            .items_center()
            .rounded(px(6.))
            .bg(muted)
            .border_1()
            .border_color(border)
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .child(Icon::new(IconName::CirclePlus).size(px(16.)).text_color(fg))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .text_size(px(13.))
                            .text_color(fg)
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("No LLM provider added yet."),
                            )
                            .child("Add a provider with")
                            .child(div().font_weight(FontWeight::MEDIUM).child("Name,"))
                            .child(div().font_weight(FontWeight::MEDIUM).child("Base URL,"))
                            .child("and")
                            .child(div().font_weight(FontWeight::MEDIUM).child("API Key,"))
                            .child("then click")
                            .child(div().font_weight(FontWeight::MEDIUM).child("Fetch models.")),
                    ),
            )
            .child(
                h_flex()
                    .id("onboarding-add-provider")
                    .gap_1p5()
                    .items_center()
                    .flex_shrink_0()
                    .px_4()
                    .py_1p5()
                    .rounded_full()
                    .border_1()
                    .border_color(border)
                    .text_size(px(13.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| s.bg(hover_bg))
                    .child("Add provider")
                    .child(Icon::new(IconName::ArrowRight).size(px(14.)))
                    .on_click(move |_, window, cx| {
                        if let Some(cb) = &on_providers {
                            cb(window, cx);
                        }
                    }),
            )
    }

    fn render_composer(&self, show_footer: bool, cx: &Context<Self>) -> impl IntoElement {
        let on_stop = self.on_stop.clone();
        let on_attach = self.on_attach_files.clone();
        let on_folder = self.on_open_folder.clone();
        let on_integrations = self.on_open_integrations.clone();
        let can_send =
            !self.draft_text.trim().is_empty() || !self.attached_files.is_empty() || self.streaming;
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let tray_bg = cx.theme().sidebar;
        let info = cx.theme().colors.info;
        let hover_bg = cx.theme().list_hover;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let primary_hover = cx.theme().primary_hover;
        let send_bg = if can_send { primary } else { muted };
        let submit_icon_color = if can_send { primary_fg } else { muted_fg };
        let permission_label = if self.permission_mode == PermissionMode::Ask {
            "Request approval"
        } else {
            self.permission_mode.label()
        };
        let model_display = if self.model_label.as_ref() == "Select model"
            || self.model_label.as_ref().is_empty()
        {
            SharedString::from("Auto")
        } else {
            self.model_label.clone()
        };
        let folder_label = if self.workspace_label.as_ref() == "No folder selected" {
            SharedString::from("Work in a folder")
        } else {
            self.workspace_label.clone()
        };

        v_flex()
            .w_full()
            .gap_2()
            .when(show_footer, |col| {
                col.child(
                    h_flex()
                        .w_full()
                        .px_1()
                        .justify_between()
                        .items_center()
                        .gap_2()
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .min_w_0()
                                .child(
                                    Icon::new(IconName::Bot)
                                        .size(px(14.5))
                                        .text_color(muted_fg)
                                        .flex_shrink_0(),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child("Orchestrator"),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(muted_fg)
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .child(if self.active_skill_names.is_empty() {
                                            "Routes each request".to_owned()
                                        } else {
                                            format!(
                                                "{} skill(s) ready",
                                                self.active_skill_names.len()
                                            )
                                        }),
                                )
                                .when_some(self.write_lease_owner.clone(), |row, owner| {
                                    row.child(
                                        h_flex()
                                            .id("composer-write-lease")
                                            .gap_1()
                                            .items_center()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_full()
                                            .bg(muted)
                                            .border_1()
                                            .border_color(border)
                                            .text_size(px(10.))
                                            .text_color(muted_fg)
                                            .child(Icon::new(IconName::Lock).size(px(10.)))
                                            .child(format!("Write lock: {owner}")),
                                    )
                                })
                                .when(self.execution_state.is_active(), |row| {
                                    let elapsed = self.run_clock.elapsed(Instant::now());
                                    row.child(
                                        VerbCycler::new(self.execution_state, elapsed)
                                            .pack(VerbPack::Coder)
                                            .seed(self.run_seed)
                                            .size(15.0),
                                    )
                                    .child(ElapsedTimer::new(self.execution_state, elapsed).size(13.5))
                                }),
                        )
                        .child(self.render_context_footer(cx)),
                )
            })
            .child(
                v_flex()
                    .w_full()
                    .rounded(px(16.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .shadow(card_shadow())
                    .overflow_hidden()
                    // Upper prompt surface
                    .child(
                        v_flex()
                            .w_full()
                            .bg(bg)
                            .when(!show_footer, |el| el.border_b_1().border_color(border))
                            .when(!self.attached_files.is_empty(), |col| {
                                col.child(h_flex().flex_wrap().gap_1p5().px_3p5().pt_3().children(
                                    self.attached_files.iter().map(|att| {
                                        let remove_path = att.path().clone();
                                        let size_label = format_bytes(att.size_bytes());
                                        h_flex()
                                            .id(ElementId::from(format!(
                                                "att-chip-{}",
                                                att.path().display()
                                            )))
                                            .gap_1p5()
                                            .items_center()
                                            .px_2p5()
                                            .py_1()
                                            .rounded(px(8.))
                                            .border_1()
                                            .border_color(border)
                                            .bg(muted)
                                            .text_size(px(12.))
                                            .text_color(fg)
                                            .child(Icon::new(IconName::File).size(px(13.)))
                                            .child(
                                                div()
                                                    .max_w(px(160.))
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .child(att.name().clone()),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.))
                                                    .text_color(muted_fg)
                                                    .child(size_label),
                                            )
                                            .child(
                                                div()
                                                    .id(ElementId::from(format!(
                                                        "att-remove-{}",
                                                        att.path().display()
                                                    )))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .text_color(muted_fg)
                                                    .hover(move |s| s.text_color(fg))
                                                    .child(Icon::new(IconName::X).size(px(12.)))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.attached_files
                                                            .retain(|f| f.path() != &remove_path);
                                                        cx.notify();
                                                    })),
                                            )
                                    }),
                                ))
                            })
                            .child(
                                div().px_3p5().pt_3().pb_2().min_h(px(62.)).child(
                                    Textarea::new(&self.composer_input)
                                        .appearance(false)
                                        .w_full(),
                                ),
                            )
                            .child(
                                h_flex()
                                    .px_2p5()
                                    .pb_2p5()
                                    .pt_1()
                                    .justify_between()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .child(
                                                div()
                                                    .id("composer-attach")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(28.))
                                                    .rounded(px(7.))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .text_color(muted_fg)
                                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                                    .child(Icon::new(IconName::Plus).size(px(15.)))
                                                    .on_click(move |_, window, cx| {
                                                        if let Some(cb) = &on_attach {
                                                            cb(window, cx);
                                                        }
                                                    }),
                                            )
                                            .child(
                                                h_flex()
                                                    .id("composer-permission-mode")
                                                    .px_2()
                                                    .py_1()
                                                    .gap_1p5()
                                                    .items_center()
                                                    .rounded(px(7.))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .text_color(muted_fg)
                                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                                    .child(Icon::new(IconName::Hand).size(px(14.)))
                                                    .child(
                                                        div()
                                                            .text_size(px(12.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .child(permission_label),
                                                    )
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.permission_mode =
                                                            match this.permission_mode {
                                                                PermissionMode::Ask => {
                                                                    PermissionMode::AcceptEdits
                                                                }
                                                                PermissionMode::AcceptEdits => {
                                                                    PermissionMode::Plan
                                                                }
                                                                PermissionMode::Plan => {
                                                                    PermissionMode::Auto
                                                                }
                                                                PermissionMode::Auto => {
                                                                    PermissionMode::Bypass
                                                                }
                                                                PermissionMode::Bypass | _ => {
                                                                    PermissionMode::Ask
                                                                }
                                                            };
                                                        cx.notify();
                                                        if let Some(callback) =
                                                            this.on_permission_mode_change.clone()
                                                        {
                                                            callback(
                                                                this.permission_mode,
                                                                window,
                                                                cx,
                                                            );
                                                        }
                                                    })),
                                            ),
                                    )
                                    .child(
                                        h_flex()
                                            .gap_1()
                                            .items_center()
                                            .child(
                                                h_flex()
                                                    .id("composer-effort-pill")
                                                    .px_2()
                                                    .py_1()
                                                    .gap_1()
                                                    .items_center()
                                                    .rounded(px(7.))
                                                    .text_size(px(12.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if self.reasoning_supported {
                                                        muted_fg
                                                    } else {
                                                        muted_fg.opacity(0.5)
                                                    })
                                                    .when(self.reasoning_supported, |el| {
                                                        el.cursor(CursorStyle::PointingHand)
                                                            .hover(move |s| {
                                                                s.bg(hover_bg).text_color(fg)
                                                            })
                                                    })
                                                    .tooltip({
                                                        let supported = self.reasoning_supported;
                                                        move |window, cx| {
                                                            Tooltip::new(if supported {
                                                                "Cycle reasoning effort (Low / Medium / High)"
                                                            } else {
                                                                "Active model does not advertise reasoning effort"
                                                            })
                                                            .build(window, cx)
                                                        }
                                                    })
                                                    .child(self.effort.label())
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        if !this.reasoning_supported {
                                                            return;
                                                        }
                                                        this.effort = match this.effort {
                                                            EffortLevel::Low => EffortLevel::Medium,
                                                            EffortLevel::Medium => EffortLevel::High,
                                                            EffortLevel::High | _ => EffortLevel::Low,
                                                        };
                                                        cx.notify();
                                                        if let Some(cb) =
                                                            this.on_effort_change.clone()
                                                        {
                                                            cb(this.effort, window, cx);
                                                        }
                                                    })),
                                            )
                                            .child(
                                                h_flex()
                                                    .id("composer-model-picker")
                                                    .px_2()
                                                    .py_1()
                                                    .gap_1()
                                                    .items_center()
                                                    .rounded(px(7.))
                                                    .cursor(CursorStyle::PointingHand)
                                                    .text_color(fg)
                                                    .hover(move |s| s.bg(hover_bg))
                                                    .child(
                                                        div()
                                                            .text_size(px(12.5))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .max_w(px(140.))
                                                            .overflow_hidden()
                                                            .text_ellipsis()
                                                            .child(model_display),
                                                    )
                                                    .child(
                                                        Icon::new(IconName::ChevronDown)
                                                            .size(px(12.))
                                                            .text_color(muted_fg),
                                                    )
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.model_picker.toggle();
                                                        cx.notify();
                                                    })),
                                            )
                                            .child(
                                                div()
                                                    .id("composer-mic")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(28.))
                                                    .rounded(px(7.))
                                                    .text_color(muted_fg)
                                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                                    .tooltip(|window, cx| {
                                                        Tooltip::new("Voice input coming soon")
                                                            .build(window, cx)
                                                    })
                                                    .child(Icon::new(IconName::Mic).size(px(14.5))),
                                            )
                                            .child(
                                                div()
                                                    .id("composer-send")
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .size(px(32.))
                                                    .rounded_full()
                                                    .bg(send_bg)
                                                    .text_color(submit_icon_color)
                                                    .when(can_send, |el| {
                                                        el.cursor(CursorStyle::PointingHand)
                                                            .hover(move |s| s.bg(primary_hover))
                                                    })
                                                    .child(
                                                        Icon::new(if self.streaming {
                                                            IconName::SquareStop
                                                        } else {
                                                            IconName::ArrowUp
                                                        })
                                                        .size(px(15.)),
                                                    )
                                                    .on_click(cx.listener(
                                                        move |this, _, window, cx| {
                                                            if this.streaming {
                                                                if let Some(cb) = on_stop.clone() {
                                                                    window.defer(
                                                                        cx,
                                                                        move |window, cx| {
                                                                            cb(window, cx);
                                                                        },
                                                                    );
                                                                }
                                                            } else {
                                                                this.submit_draft(window, cx);
                                                            }
                                                        },
                                                    )),
                                            ),
                                    ),
                            ),
                    )
                    // Lower tinted tray shown on Home composer only (matches Stitch Screen 1)
                    .when(!show_footer, |card| {
                        card.child(
                            h_flex()
                                .bg(tray_bg)
                                .px_4()
                                .py_2()
                                .justify_between()
                                .items_center()
                                .child(
                                    h_flex()
                                        .id("composer-work-folder")
                                        .gap_1p5()
                                        .items_center()
                                        .px_1()
                                        .py_0p5()
                                        .rounded(px(6.))
                                        .cursor(CursorStyle::PointingHand)
                                        .text_color(muted_fg)
                                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                                        .child(
                                            Icon::new(IconName::Folder)
                                                .size(px(14.))
                                                .text_color(info),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .max_w(px(220.))
                                                .overflow_hidden()
                                                .text_ellipsis()
                                                .child(folder_label),
                                        )
                                        .on_click(move |_, window, cx| {
                                            if let Some(cb) = &on_folder {
                                                cb(window, cx);
                                            }
                                        }),
                                )
                                .child(
                                    h_flex()
                                        .id("composer-connect-apps")
                                        .gap_2()
                                        .items_center()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(6.))
                                        .cursor(CursorStyle::PointingHand)
                                        .text_color(muted_fg)
                                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                                        .child(div().text_size(px(12.)).child("Link apps"))
                                        .child(connect_app_badges())
                                        .on_click(move |_, window, cx| {
                                            if let Some(cb) = &on_integrations {
                                                cb(window, cx);
                                            }
                                        }),
                                ),
                        )
                    }),
            )
            .when(self.model_picker.is_open(), |col| {
                let on_select = self.on_select_model.clone();
                let on_select_target = self.on_select_model_target.clone();
                let on_providers = self.on_open_providers.clone();
                let weak_pick = cx.entity().downgrade();
                let weak_target = cx.entity().downgrade();
                let weak_fav = cx.entity().downgrade();
                let selected = if self.model_label.as_ref() == "Select model"
                    || self.model_label.as_ref() == "Auto"
                    || self.model_label.as_ref().is_empty()
                {
                    ModelSelection::Auto
                } else {
                    ModelSelection::Model(self.model_label.to_string())
                };
                let favorites = self.model_picker.favorites().clone();
                let mut picker_view = ModelPicker::new(
                    self.available_models.clone(),
                    selected,
                    self.model_picker.clone(),
                )
                .favorites(favorites)
                .now(Instant::now())
                .on_choose(move |sel, window, cx| {
                    if let Some(view) = weak_pick.upgrade() {
                        view.update(cx, |this, cx| {
                            this.model_picker.close();
                            this.model_label = sel.label();
                            this.model_search_input.update(cx, |inp, cx| {
                                inp.set_value("", window, cx);
                            });
                            cx.notify();
                        });
                    }
                    if let (Some(mid), Some(handler)) = (sel.model_id(), on_select.clone()) {
                        let mid = mid.to_owned();
                        window.defer(cx, move |window, cx| {
                            handler(&mid, window, cx);
                        });
                    }
                })
                .on_toggle_favorite(move |mid, _, cx| {
                    if let Some(view) = weak_fav.upgrade() {
                        view.update(cx, |this, cx| {
                            this.model_picker.toggle_favorite(mid);
                            cx.notify();
                        });
                    }
                });
                if let Some(handler) = on_select_target {
                    picker_view = picker_view.on_choose_target(move |pid, mid, window, cx| {
                        let (pid, mid) = (pid.to_owned(), mid.to_owned());
                        if let Some(view) = weak_target.upgrade() {
                            view.update(cx, |this, cx| {
                                this.model_picker.close();
                                this.model_label = mid.clone().into();
                                this.model_search_input.update(cx, |inp, cx| {
                                    inp.set_value("", window, cx);
                                });
                                cx.notify();
                            });
                        }
                        let cb = handler.clone();
                        window.defer(cx, move |window, cx| {
                            cb(&pid, &mid, window, cx);
                        });
                    });
                }
                if let Some(cb) = on_providers {
                    picker_view = picker_view.on_open_providers(move |w, cx| cb(w, cx));
                }

                col.child(
                    v_flex()
                        .w_full()
                        .gap_1p5()
                        .child(
                            h_flex()
                                .px_2p5()
                                .py_1p5()
                                .gap_1p5()
                                .items_center()
                                .rounded(px(10.))
                                .border_1()
                                .border_color(border)
                                .bg(bg)
                                .shadow(subtle_shadow())
                                .child(
                                    Icon::new(IconName::Search)
                                        .size(px(13.))
                                        .text_color(muted_fg),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .child(Input::new(&self.model_search_input).appearance(false)),
                                ),
                        )
                        .child(picker_view.render_popover(cx)),
                )
            })
            .when_some(self.approval_card.clone(), |col, card_state| {
                let on_resolve = self.on_resolve_permission.clone();
                let weak_card = cx.entity().downgrade();
                let weak_hover = cx.entity().downgrade();
                let card = ApprovalCard::new(card_state, Instant::now())
                    .on_hover_change(move |hovered, _, cx| {
                        if let Some(view) = weak_hover.upgrade() {
                            view.update(cx, |this, cx| {
                                if let Some(state) = this.approval_card.as_mut() {
                                    state.set_hovered(hovered, Instant::now());
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .on_decide(move |decision, window, cx| {
                        if let Some(view) = weak_card.upgrade() {
                            view.update(cx, |this, cx| {
                                if let Some(state) = this.approval_card.as_mut() {
                                    state.resolve(decision, Instant::now());
                                }
                                cx.notify();
                            });
                        }
                        if let Some(cb) = &on_resolve {
                            cb(PermissionDecision::from(decision), window, cx);
                        }
                    });
                col.child(card)
            })
    }

    fn render_context_footer(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;
        let danger = cx.theme().colors.danger;
        let warning = cx.theme().colors.warning;
        let info = cx.theme().colors.info;

        let used = self.context_metrics.total_tokens();
        let limit_known = self.context_metrics.limit_tokens > 0;
        let limit = self.context_metrics.limit_tokens.max(1);
        let util = if limit_known {
            self.context_metrics.utilization()
        } else {
            0.0
        };
        let pct = if limit_known {
            (used.saturating_mul(100).saturating_add(limit / 2) / limit).min(100)
        } else {
            0
        };
        let is_critical = limit_known && (util >= 0.95 || pct >= 95);
        let is_emergency = limit_known && (util >= 0.90 || pct >= 90);
        let is_warning = limit_known && !is_emergency && pct >= 65;

        let meter_color = if is_emergency {
            danger
        } else if is_warning {
            warning
        } else {
            info
        };
        let track_bg = if is_critical {
            danger.opacity(0.20)
        } else if is_emergency {
            danger.opacity(0.14)
        } else {
            muted
        };
        let text_color = if is_emergency {
            danger
        } else if is_warning {
            warning
        } else {
            muted_fg
        };
        let usage_label = if !limit_known {
            format!("{} tok", format_tokens(used))
        } else if is_critical {
            format!(
                "{} / {} ({pct}% · Critical)",
                format_tokens(used),
                format_tokens(limit)
            )
        } else if is_emergency {
            format!(
                "{} / {} ({pct}% · High)",
                format_tokens(used),
                format_tokens(limit)
            )
        } else {
            format!(
                "{} / {} ({pct}%)",
                format_tokens(used),
                format_tokens(limit)
            )
        };
        let breakdown_tooltip: SharedString = if limit_known {
            format!(
                "Context: {} / {} ({pct}%) — sys {}, mem {}, msg {}, tools {}{}",
                format_tokens(used),
                format_tokens(limit),
                format_tokens(self.context_metrics.system_tokens),
                format_tokens(self.context_metrics.memory_tokens),
                format_tokens(self.context_metrics.message_tokens),
                format_tokens(self.context_metrics.tool_tokens),
                if is_critical {
                    " · Emergency compaction threshold reached"
                } else if is_emergency {
                    " · Near context limit — consider compacting"
                } else {
                    ""
                },
            )
        } else {
            format!(
                "Context: {} tokens (limit unknown) — sys {}, mem {}, msg {}, tools {}",
                format_tokens(used),
                format_tokens(self.context_metrics.system_tokens),
                format_tokens(self.context_metrics.memory_tokens),
                format_tokens(self.context_metrics.message_tokens),
                format_tokens(self.context_metrics.tool_tokens),
            )
        }
        .into();
        let on_compact = self.on_compact.clone();

        h_flex()
            .gap_2()
            .items_center()
            .child(
                h_flex()
                    .id("composer-context-meter")
                    .gap_1p5()
                    .items_center()
                    .tooltip(move |window, cx| {
                        Tooltip::new(breakdown_tooltip.clone()).build(window, cx)
                    })
                    .child(
                        div()
                            .w(px(48.))
                            .h(px(4.))
                            .rounded_full()
                            .bg(track_bg)
                            .when(is_emergency, |el| {
                                el.border_1().border_color(danger.opacity(0.45))
                            })
                            .child(
                                div()
                                    .h_full()
                                    .rounded_full()
                                    .bg(meter_color)
                                    .w(gpui_kit::relative(util)),
                            ),
                    )
                    .when(is_emergency, |row| {
                        row.child(
                            Icon::new(IconName::ShieldAlert)
                                .size(px(11.))
                                .text_color(danger),
                        )
                    })
                    .child(
                        div()
                            .text_color(text_color)
                            .when(is_critical, |el| el.font_weight(FontWeight::SEMIBOLD))
                            .when(is_emergency && !is_critical, |el| {
                                el.font_weight(FontWeight::MEDIUM)
                            })
                            .child(usage_label),
                    ),
            )
            .when(!self.messages.is_empty(), |row| {
                row.child(
                    div()
                        .id("composer-compact-ctx")
                        .px_1p5()
                        .py_0p5()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(if is_emergency {
                            danger.opacity(0.55)
                        } else {
                            border
                        })
                        .when(is_emergency, |el| el.bg(danger.opacity(0.10)))
                        .text_size(px(10.))
                        .font_weight(if is_critical {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if is_emergency { danger } else { fg })
                        .cursor(CursorStyle::PointingHand)
                        .hover(move |s| {
                            if is_emergency {
                                s.bg(danger.opacity(0.18))
                            } else {
                                s.bg(hover_bg)
                            }
                        })
                        .tooltip(|window, cx| {
                            Tooltip::new("Compact context (checkpoint saved first)")
                                .build(window, cx)
                        })
                        .child("Compact")
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            if let Some(cb) = &on_compact {
                                cb(window, cx);
                            }
                        }),
                )
            })
    }

    fn render_quick_action_row(
        actions: &[(IconName, &'static str, &'static str)],
        on_send: Option<&SendCallback>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let hover_bg = cx.theme().list_hover;

        h_flex()
            .flex_wrap()
            .justify_center()
            .gap_4()
            .children(actions.iter().map(|(icon, label, prompt)| {
                let cb = on_send.cloned();
                let text = (*prompt).to_owned();
                h_flex()
                    .id(ElementId::from(format!("quick-prompt-{label}")))
                    .relative()
                    .px_2p5()
                    .py_1()
                    .gap_1p5()
                    .items_center()
                    .rounded_full()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(fg)
                    .cursor(CursorStyle::PointingHand)
                    .hover(move |s| s.bg(hover_bg).top(px(-1.)))
                    .active(|s| s.top(px(0.5)).opacity(0.82))
                    .child(Icon::new(*icon).size(px(14.)).text_color(muted_fg))
                    .child(*label)
                    .on_click(move |_, window, cx| {
                        if let Some(handler) = &cb {
                            handler(&text, window, cx);
                        }
                    })
            }))
    }

    fn render_agents_working_strip(&self, cx: &Context<Self>) -> Option<impl IntoElement> {
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let hover_bg = cx.theme().list_hover;
        let info = cx.theme().colors.info;

        let chips: Vec<(IconName, SharedString, bool)> = if self.subagents.is_empty() {
            let last_tools = self
                .messages
                .iter()
                .rev()
                .find(|m| !m.tool_calls.is_empty())
                .map(|m| &m.tool_calls[..])?;
            last_tools
                .iter()
                .take(5)
                .map(|tc| {
                    let icon = openagent_theme::tool_category_icon(tc.category);
                    let running = matches!(tc.status, openagent_protocol::ToolStatus::Running);
                    (icon, SharedString::from(tc.name.replace('_', " ")), running)
                })
                .collect()
        } else {
            self.subagents
                .iter()
                .map(|(role, _, running)| (IconName::Bot, role.clone(), *running))
                .collect()
        };

        if chips.is_empty() {
            return None;
        }

        let summary_line = if let Some((role, status, _)) = self.subagents.first() {
            format!("{role}: {status}")
        } else if let Some(last_tc) = self
            .messages
            .iter()
            .rev()
            .flat_map(|m| m.tool_calls.iter().rev())
            .next()
        {
            format!(
                "{}: {}",
                last_tc.name.replace('_', " "),
                match last_tc.status {
                    openagent_protocol::ToolStatus::Running => "running",
                    openagent_protocol::ToolStatus::PendingApproval => "needs approval",
                    openagent_protocol::ToolStatus::Error => "failed",
                    openagent_protocol::ToolStatus::Denied => "denied",
                    openagent_protocol::ToolStatus::Cancelled => "cancelled",
                    _ => "done",
                }
            )
        } else {
            String::new()
        };

        Some(
            v_flex()
                .pt_2()
                .gap_2()
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(muted_fg)
                        .child("Agents working"),
                )
                .child(h_flex().flex_wrap().gap_2().children(chips.into_iter().map(
                    |(icon, label, running)| {
                        h_flex()
                            .px_3()
                            .py_1()
                            .gap_1p5()
                            .items_center()
                            .rounded_full()
                            .border_1()
                            .border_color(border)
                            .bg(bg)
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .hover(move |s| s.bg(hover_bg))
                            .child(Icon::new(icon).size(px(13.)).text_color(if running {
                                info
                            } else {
                                muted_fg
                            }))
                            .child(label)
                    },
                )))
                .when(!summary_line.is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(px(12.))
                            .text_color(muted_fg)
                            .child(summary_line),
                    )
                }),
        )
    }

    fn render_welcome(&self, cx: &Context<Self>) -> impl IntoElement {
        let on_send = self.on_send.clone();
        let fg = cx.theme().foreground;

        v_flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap_5()
            .px_6()
            .pb_10()
            .child(motion_fade_up(
                "welcome-title",
                0,
                div()
                    .text_size(px(28.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .text_center()
                    .child("Welcome back. What are we working on?"),
            ))
            .child(
                div().w_full().max_w(px(672.)).child(
                    motion_div("welcome-composer")
                        .w_full()
                        .initial_opacity(0.0)
                        .initial_y(16.0)
                        .tier(MotionDuration::Panel)
                        .stagger(1)
                        .child(self.render_composer(false, cx)),
                ),
            )
            .child(
                v_flex()
                    .items_center()
                    .gap_2()
                    .max_w(px(672.))
                    .child(motion_fade_up(
                        "welcome-quick-row-1",
                        2,
                        Self::render_quick_action_row(QUICK_ACTION_ROW_1, on_send.as_ref(), cx),
                    ))
                    .child(motion_fade_up(
                        "welcome-quick-row-2",
                        3,
                        Self::render_quick_action_row(QUICK_ACTION_ROW_2, on_send.as_ref(), cx),
                    )),
            )
    }

    fn render_transcript(&self, cx: &Context<Self>) -> impl IntoElement {
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;

        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                v_flex()
                    .id("chat-transcript-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.transcript_scroll)
                    .px_8()
                    .py_6()
                    .gap_5()
                    .children(self.messages.iter().map(|msg| {
                        let is_user = msg.role == MessageRole::User;
                        if is_user {
                            motion_fade_up(
                                format!("msg-reveal-{}", msg.id.as_str()),
                                0,
                                div().flex().w_full().justify_end().child(
                                    div()
                                        .max_w(px(620.))
                                        .px_4()
                                        .py_2()
                                        .rounded(px(16.))
                                        .bg(muted)
                                        .text_size(px(13.5))
                                        .text_color(fg)
                                        .child(msg.content.clone()),
                                ),
                            )
                            .into_any_element()
                        } else {
                            let msg_id = msg.id.as_str().to_owned();
                            let reason_key = format!("reason-{msg_id}");
                            let reason_expanded = self.expanded_reasoning.contains(&reason_key);
                            let weak_reason = cx.entity().downgrade();
                            let weak_tool = cx.entity().downgrade();
                            let on_retry_tool = self.on_retry_tool.clone();
                            let is_system = msg.role == MessageRole::System;
                            let is_harness_notice = !is_system
                                && msg.tool_calls.is_empty()
                                && (msg.content.trim_start().starts_with("[harness]")
                                    || msg
                                        .error
                                        .as_deref()
                                        .is_some_and(|e| e.starts_with("Harness ")));
                            let is_emergency_notice = (is_system || is_harness_notice)
                                && (contains_ignore_ascii_case(
                                    &msg.content,
                                    "emergency compaction",
                                ) || contains_ignore_ascii_case(
                                    &msg.content,
                                    "emergency context",
                                ) || msg.error.as_deref().is_some_and(|e| {
                                    contains_ignore_ascii_case(e, "emergency compaction")
                                        || contains_ignore_ascii_case(e, "emergency context")
                                }));
                            let is_notice = is_system || is_harness_notice;
                            let danger = cx.theme().colors.danger;
                            let warning = cx.theme().colors.warning;
                            let info = cx.theme().colors.info;
                            let notice_accent = if is_emergency_notice {
                                warning
                            } else if is_harness_notice {
                                info
                            } else {
                                muted_fg
                            };
                            let notice_icon = if is_emergency_notice {
                                IconName::ShieldAlert
                            } else {
                                IconName::Layers
                            };
                            let notice_label = if is_emergency_notice {
                                "EMERGENCY COMPACTION"
                            } else if is_harness_notice {
                                "HARNESS NOTICE"
                            } else {
                                "COMPACTED CONTEXT"
                            };

                            motion_fade_up(
                                format!("msg-reveal-{msg_id}"),
                                0,
                                h_flex()
                                    .w_full()
                                    .items_start()
                                    .gap_3()
                                    .child(
                                        div()
                                            .w(px(18.))
                                            .flex()
                                            .flex_shrink_0()
                                            .justify_center()
                                            .mt_1()
                                            .child(if is_notice {
                                                Icon::new(notice_icon)
                                                    .size(px(15.))
                                                    .text_color(notice_accent)
                                                    .into_any_element()
                                            } else {
                                                openagent_mark(px(18.), fg).into_any_element()
                                            }),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap_2()
                                            .when(
                                                is_notice && !msg.content.trim().is_empty(),
                                                |col| {
                                                    let callout_border = if is_emergency_notice {
                                                        warning.opacity(0.45)
                                                    } else if is_harness_notice {
                                                        info.opacity(0.35)
                                                    } else {
                                                        border
                                                    };
                                                    let callout_bg = if is_emergency_notice {
                                                        warning.opacity(0.08)
                                                    } else if is_harness_notice {
                                                        info.opacity(0.07)
                                                    } else {
                                                        muted.opacity(0.6)
                                                    };
                                                    col.child(
                                                        v_flex()
                                                            .w_full()
                                                            .px_3p5()
                                                            .py_2p5()
                                                            .gap_1p5()
                                                            .rounded(px(8.))
                                                            .border_1()
                                                            .border_color(callout_border)
                                                            .bg(callout_bg)
                                                            .child(
                                                                h_flex()
                                                                    .gap_1p5()
                                                                    .items_center()
                                                                    .text_size(px(10.5))
                                                                    .font_weight(
                                                                        FontWeight::SEMIBOLD,
                                                                    )
                                                                    .text_color(notice_accent)
                                                                    .child(
                                                                        Icon::new(notice_icon)
                                                                            .size(px(11.)),
                                                                    )
                                                                    .child(notice_label),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(13.))
                                                                    .text_color(fg)
                                                                    .child(TextView::markdown(
                                                                        ElementId::from(format!(
                                                                            "md-{msg_id}"
                                                                        )),
                                                                        msg.content.clone(),
                                                                    )),
                                                            ),
                                                    )
                                                },
                                            )
                                            .when_some(msg.reasoning.clone(), |col, reasoning| {
                                                if reasoning.trim().is_empty() {
                                                    col
                                                } else {
                                                    let rk = reason_key.clone();
                                                    let is_thinking = msg.is_streaming
                                                        && self.execution_state
                                                            == AgentExecutionState::Thinking;
                                                    let secs = if is_thinking {
                                                        Some(
                                                            self.run_clock
                                                                .elapsed(Instant::now())
                                                                .as_secs(),
                                                        )
                                                    } else {
                                                        None
                                                    };
                                                    let on_stop_reason = self.on_stop.clone();
                                                    let mut block = ReasoningBlock::new(
                                                        ElementId::from(format!("reason-{msg_id}")),
                                                        reasoning,
                                                    )
                                                    .status(if is_thinking {
                                                        ReasoningStatus::Thinking
                                                    } else {
                                                        ReasoningStatus::Completed
                                                    })
                                                    .seconds(secs)
                                                    .expanded(reason_expanded)
                                                    .on_toggle(move |_, cx| {
                                                        if let Some(view) = weak_reason.upgrade() {
                                                            view.update(cx, |this, cx| {
                                                                if !this
                                                                    .expanded_reasoning
                                                                    .remove(&rk)
                                                                {
                                                                    this.expanded_reasoning
                                                                        .insert(rk.clone());
                                                                }
                                                                cx.notify();
                                                            });
                                                        }
                                                    });
                                                    if let Some(cb) = on_stop_reason {
                                                        block =
                                                            block.on_stop(move |w, cx| cb(w, cx));
                                                    }
                                                    col.child(block)
                                                }
                                            })
                                            .children(msg.tool_calls.iter().map(|tc| {
                                                let expanded =
                                                    self.expanded_tools.contains(tc.id.as_str());
                                                let wt = weak_tool.clone();
                                                let on_toggle = Rc::new(
                                                move |tid: &str, _: &mut Window, cx: &mut App| {
                                                    if let Some(view) = wt.upgrade() {
                                                        let key = tid.to_owned();
                                                        view.update(cx, |this, cx| {
                                                            if !this.expanded_tools.remove(&key) {
                                                                this.expanded_tools.insert(key);
                                                            }
                                                            cx.notify();
                                                        });
                                                    }
                                                },
                                            );
                                                render_tool_card(
                                                    tc,
                                                    expanded,
                                                    cx,
                                                    on_toggle,
                                                    on_retry_tool.clone(),
                                                )
                                            }))
                                            .when(
                                                !is_notice && !msg.content.trim().is_empty(),
                                                |col| {
                                                    let mut md = StreamingMarkdown::new(
                                                        ElementId::from(format!("md-{msg_id}")),
                                                        msg.content.clone(),
                                                    )
                                                    .streaming(msg.is_streaming);
                                                    if msg.is_streaming {
                                                        let ms = self
                                                            .run_clock
                                                            .elapsed(Instant::now())
                                                            .as_millis()
                                                            .min(u128::from(u64::MAX));
                                                        #[allow(clippy::cast_possible_truncation)]
                                                        let elapsed_ms = ms as u64;
                                                        md = md.elapsed_ms(elapsed_ms);
                                                    }
                                                    if let Some(cb) = self.on_cite.clone() {
                                                        md = md
                                                            .on_cite(move |n, w, cx| cb(n, w, cx));
                                                    }
                                                    col.child(md)
                                                },
                                            )
                                            .when(
                                                msg.is_streaming
                                                    && msg.content.trim().is_empty()
                                                    && msg.tool_calls.is_empty(),
                                                |col| {
                                                    let elapsed =
                                                        self.run_clock.elapsed(Instant::now());
                                                    col.child(
                                                        v_flex()
                                                            .gap_2()
                                                            .child(
                                                                h_flex()
                                                                    .gap_2()
                                                                    .items_center()
                                                                    .child(
                                                                        VerbCycler::new(
                                                                            self.execution_state,
                                                                            elapsed,
                                                                        )
                                                                        .pack(VerbPack::Coder)
                                                                        .seed(self.run_seed)
                                                                        .size(16.0),
                                                                    )
                                                                    .child(
                                                                        ElapsedTimer::new(
                                                                            self.execution_state,
                                                                            elapsed,
                                                                        )
                                                                        .size(14.0),
                                                                    ),
                                                            )
                                                            .when(
                                                                msg.reasoning
                                                                    .as_deref()
                                                                    .is_none_or(|r| {
                                                                        r.trim().is_empty()
                                                                    }),
                                                                |inner| {
                                                                    inner.child(
                                                                    Skeleton::new()
                                                                        .lines(3)
                                                                        .avatar(false)
                                                                        .shape(SkeletonShape::Lines)
                                                                        .loading(true),
                                                                )
                                                                },
                                                            ),
                                                    )
                                                },
                                            )
                                            .when_some(msg.error.clone(), |col, err| {
                                                col.child(
                                                    h_flex()
                                                        .p_2p5()
                                                        .gap_2()
                                                        .items_start()
                                                        .rounded(px(8.))
                                                        .border_1()
                                                        .border_color(danger.opacity(0.35))
                                                        .bg(danger.opacity(0.08))
                                                        .text_size(px(12.))
                                                        .child(
                                                            Icon::new(IconName::CircleAlert)
                                                                .size(px(14.))
                                                                .flex_shrink_0()
                                                                .mt_0p5()
                                                                .text_color(danger),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_1()
                                                                .min_w_0()
                                                                .text_color(fg)
                                                                .child(err),
                                                        ),
                                                )
                                            }),
                                    ),
                            )
                            .into_any_element()
                        }
                    }))
                    .when_some(self.render_agents_working_strip(cx), |col, strip| {
                        col.child(div().pl(px(30.)).child(strip))
                    }),
            )
            .when(!self.active_plan.is_empty(), |col| {
                let weak_plan = cx.entity().downgrade();
                col.child(render_plan_timeline(
                    &self.active_plan,
                    self.plan_collapsed,
                    cx,
                    move |_, cx| {
                        if let Some(view) = weak_plan.upgrade() {
                            view.update(cx, |this, cx| {
                                this.plan_collapsed = !this.plan_collapsed;
                                cx.notify();
                            });
                        }
                    },
                ))
            })
            .child(
                div()
                    .w_full()
                    .max_w(px(820.))
                    .self_center()
                    .px_4()
                    .pb_4()
                    .pt_2()
                    .child(self.render_composer(true, cx)),
            )
    }
}

impl Render for ChatWorkspaceView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .bg(cx.theme().background)
            .when(self.workspace_untrusted, |col| {
                col.child(motion_spring_in(
                    "trust-banner-enter",
                    -8.0,
                    div().px_4().pt_3().child(self.render_trust_banner(cx)),
                ))
            })
            .when(
                !self.provider_configured && !self.messages.is_empty(),
                |col| {
                    col.child(motion_spring_in(
                        "onboarding-banner-enter",
                        -8.0,
                        div().px_4().pt_3().child(self.render_onboarding_banner(cx)),
                    ))
                },
            )
            .child(if self.messages.is_empty() {
                self.render_welcome(cx).into_any_element()
            } else {
                self.render_transcript(cx).into_any_element()
            })
    }
}
