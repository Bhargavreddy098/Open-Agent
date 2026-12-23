//! Welcome screen, editorial composer, onboarding banner, and Markdown transcript
//! matching Electron's `WelcomeView.tsx`, `Composer.tsx`, `OnboardingBanner.tsx`, and `ChatView.tsx`.

use crate::tool_cards::{render_plan_timeline, render_tool_card};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::shimmer::ShimmerText;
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
    AgentExecutionState, ChatMessage, ContextMetrics, EffortLevel, ExecutionEnv, HarnessMode,
    MessageRole, ModelConfig, PermissionDecision, PermissionMode, PermissionRequest, PlanStep,
};
use openagent_theme::{agent_state_pill, format_tokens, openagent_mark, subtle_shadow};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

/// Metadata for a file attached to the current composer draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachedFile {
    path: PathBuf,
    name: SharedString,
    size_bytes: u64,
}

impl AttachedFile {
    /// Creates an attachment entry from a local filesystem path.
    pub fn from_path(path: PathBuf) -> Self {
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let size_bytes = std::fs::metadata(&path).map_or(0, |m| m.len());
        Self {
            path,
            name: name.into(),
            size_bytes,
        }
    }

    /// Returns the attached file path.
    pub fn path(&self) -> &PathBuf {
        &self.path
    }

    /// Returns the display filename.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    /// Returns the file size in bytes.
    pub const fn size_bytes(&self) -> u64 {
        self.size_bytes
    }
}

// Display-only formatting to one decimal place; u64 -> f64 precision loss is
// irrelevant for realistic file sizes.
#[allow(clippy::cast_precision_loss)]
fn format_bytes(bytes: u64) -> String {
    if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    let n = needle.as_bytes();
    haystack.len() >= n.len()
        && haystack
            .as_bytes()
            .windows(n.len())
            .any(|w| w.eq_ignore_ascii_case(n))
}

const QUICK_PROMPTS: &[(&str, &str)] = &[
    (
        "Explain repository",
        "Map out this repository's architecture, key entry points, and how the main components fit together.",
    ),
    (
        "Find and fix bugs",
        "Inspect the codebase for potential bugs, failing tests, or edge-case issues, then propose and apply fixes.",
    ),
    (
        "Plan a feature",
        "Switch to planning carefully: list the concrete steps to implement a clean, well-tested new feature in this project.",
    ),
    (
        "Review git changes",
        "Use bash to run `git status` and `git diff` to review all current uncommitted changes and summarize risks and improvements.",
    ),
];

type SendCallback = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type ActionCallback = Rc<dyn Fn(&mut Window, &mut App)>;
type PermissionCallback = Rc<dyn Fn(PermissionDecision, &mut Window, &mut App)>;

/// Retained chat surface supporting both the welcome prompt screen and active transcripts.
pub struct ChatWorkspaceView {
    composer_input: Entity<TextareaState>,
    transcript_scroll: ScrollHandle,
    send_on_enter: bool,
    auto_scroll: bool,
    harness_mode: HarnessMode,
    draft_text: String,
    attached_files: Vec<AttachedFile>,
    messages: Vec<ChatMessage>,
    active_plan: Vec<PlanStep>,
    pending_permission: Option<PermissionRequest>,
    available_models: Vec<ModelConfig>,
    model_picker_open: bool,
    provider_configured: bool,
    workspace_label: SharedString,
    model_label: SharedString,
    permission_mode: PermissionMode,
    effort: EffortLevel,
    env: ExecutionEnv,
    streaming: bool,
    execution_state: AgentExecutionState,
    context_metrics: ContextMetrics,
    expanded_tools: BTreeSet<String>,
    expanded_reasoning: BTreeSet<String>,
    plan_collapsed: bool,
    active_skill_names: Vec<String>,
    on_send: Option<SendCallback>,
    on_stop: Option<ActionCallback>,
    on_compact: Option<ActionCallback>,
    on_retry_tool: Option<SendCallback>,
    on_attach_files: Option<ActionCallback>,
    on_open_providers: Option<ActionCallback>,
    on_open_folder: Option<ActionCallback>,
    on_trust_workspace: Option<ActionCallback>,
    on_resolve_permission: Option<PermissionCallback>,
    on_select_model: Option<SendCallback>,
    workspace_untrusted: bool,
    _subscriptions: Vec<Subscription>,
}

impl ChatWorkspaceView {
    /// Creates a new chat workspace view bound to the given window.
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let composer_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Plan, inspect, or edit code in this repository...")
                .auto_grow(1, 8)
                .submit_on_enter(true)
        });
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

        Self {
            composer_input,
            transcript_scroll: ScrollHandle::new(),
            send_on_enter: true,
            auto_scroll: true,
            harness_mode: HarnessMode::Standard,
            draft_text: String::new(),
            attached_files: Vec::new(),
            messages: Vec::new(),
            active_plan: Vec::new(),
            pending_permission: None,
            available_models: Vec::new(),
            model_picker_open: false,
            provider_configured: false,
            workspace_label: "No folder selected".into(),
            model_label: "Select model".into(),
            permission_mode: PermissionMode::Ask,
            effort: EffortLevel::Medium,
            env: ExecutionEnv::Local,
            streaming: false,
            execution_state: AgentExecutionState::Idle,
            context_metrics: ContextMetrics::default(),
            expanded_tools: BTreeSet::new(),
            expanded_reasoning: BTreeSet::new(),
            plan_collapsed: false,
            active_skill_names: Vec::new(),
            on_send: None,
            on_stop: None,
            on_compact: None,
            on_retry_tool: None,
            on_attach_files: None,
            on_open_providers: None,
            on_open_folder: None,
            on_trust_workspace: None,
            on_resolve_permission: None,
            on_select_model: None,
            workspace_untrusted: false,
            _subscriptions: vec![subscription],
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

    /// Returns the reasoning effort level recorded when creating new sessions.
    ///
    /// The composer effort pill is inert until a persistence callback lands the
    /// selection into `AppSettings.default_effort`, so this stays at the default
    /// level for now.
    pub const fn effort(&self) -> EffortLevel {
        self.effort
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

    /// Updates live agent execution state for morphing indicators.
    pub fn set_execution_state(&mut self, state: AgentExecutionState, cx: &mut Context<Self>) {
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

    /// Appends local file paths selected by the user to the composer attachment list.
    pub fn add_attached_files(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        for path in paths {
            if !self.attached_files.iter().any(|f| f.path == path) {
                self.attached_files.push(AttachedFile::from_path(path));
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

    /// Registers workspace folder picker callback.
    pub fn set_on_open_folder(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_open_folder = Some(Rc::new(handler));
    }

    /// Registers the trust-workspace confirmation callback.
    pub fn set_on_trust_workspace(&mut self, handler: impl Fn(&mut Window, &mut App) + 'static) {
        self.on_trust_workspace = Some(Rc::new(handler));
    }

    /// Updates whether the active workspace is untrusted, showing the trust banner.
    pub fn set_workspace_untrusted(&mut self, untrusted: bool, cx: &mut Context<Self>) {
        if self.workspace_untrusted != untrusted {
            self.workspace_untrusted = untrusted;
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
                .map(|f| f.path.display().to_string())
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

    fn render_composer(&self, cx: &Context<Self>) -> impl IntoElement {
        let on_stop = self.on_stop.clone();
        let on_attach = self.on_attach_files.clone();
        let is_freehand = self.harness_mode == HarnessMode::Freehand;
        let effort_tooltip = "Reasoning effort is not wired yet — the default level is used.";
        let can_send =
            !self.draft_text.trim().is_empty() || !self.attached_files.is_empty() || self.streaming;
        let fg = cx.theme().foreground;
        let muted = cx.theme().muted;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let bg = cx.theme().background;
        let hover_bg = cx.theme().list_hover;
        let primary = cx.theme().primary;
        let primary_fg = cx.theme().primary_foreground;
        let primary_hover = cx.theme().primary_hover;
        let send_bg = if can_send { primary } else { border };

        v_flex()
            .w_full()
            .gap_1p5()
            .child(
                v_flex()
                    .w_full()
                    .rounded(px(24.))
                    .border_1()
                    .border_color(border)
                    .bg(bg)
                    .shadow(subtle_shadow())
                    .when(!self.attached_files.is_empty(), |col| {
                        col.child(h_flex().flex_wrap().gap_1p5().px_4().pt_3().children(
                            self.attached_files.iter().map(|att| {
                                let remove_path = att.path.clone();
                                let size_label = format_bytes(att.size_bytes);
                                h_flex()
                                    .id(ElementId::from(format!("att-chip-{}", att.path.display())))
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
                                            .child(att.name.clone()),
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
                                                att.path.display()
                                            )))
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.text_color(fg))
                                            .child(Icon::new(IconName::X).size(px(12.)))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.attached_files
                                                    .retain(|f| f.path != remove_path);
                                                cx.notify();
                                            })),
                                    )
                            }),
                        ))
                    })
                    .child(
                        div().px_5().pt_3p5().pb_2().child(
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
                                            .size(px(30.))
                                            .rounded_full()
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                                            .child(Icon::new(IconName::Paperclip).size(px(15.)))
                                            .on_click(move |_, window, cx| {
                                                if let Some(cb) = &on_attach {
                                                    cb(window, cx);
                                                }
                                            }),
                                    )
                                    .child(
                                        h_flex()
                                            .id("composer-permission-mode")
                                            .px_2p5()
                                            .py_1p5()
                                            .gap_1p5()
                                            .items_center()
                                            .rounded_full()
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                                            .child(Icon::new(IconName::Shield).size(px(14.)))
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child(self.permission_mode.label()),
                                            )
                                            .child(Icon::new(IconName::ChevronDown).size(px(12.)))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.permission_mode = match this.permission_mode {
                                                    PermissionMode::Ask => {
                                                        PermissionMode::AcceptEdits
                                                    }
                                                    PermissionMode::AcceptEdits => {
                                                        PermissionMode::Plan
                                                    }
                                                    PermissionMode::Plan => PermissionMode::Auto,
                                                    PermissionMode::Auto => PermissionMode::Bypass,
                                                    PermissionMode::Bypass | _ => {
                                                        PermissionMode::Ask
                                                    }
                                                };
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        // Deliberately inert: no callback persists a selection into
                                        // `AppSettings.default_effort` yet, so the pill must not
                                        // promise a change the runtime never observes. Re-enable
                                        // the click cycle once a persistence callback is wired.
                                        h_flex()
                                            .id("composer-effort")
                                            .px_2p5()
                                            .py_1p5()
                                            .gap_1p5()
                                            .items_center()
                                            .rounded_full()
                                            .text_color(muted_fg)
                                            .tooltip(move |window, cx| {
                                                Tooltip::new(effort_tooltip).build(window, cx)
                                            })
                                            .child(Icon::new(IconName::Sparkles).size(px(14.)))
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child(self.effort.label()),
                                            )
                                            .when(is_freehand, gpui_kit::Styled::hidden),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap_1p5()
                                    .items_center()
                                    .child(
                                        h_flex()
                                            .id("composer-model-picker")
                                            .px_2p5()
                                            .py_1p5()
                                            .gap_1p5()
                                            .items_center()
                                            .rounded_full()
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(muted_fg)
                                            .hover(move |s| s.bg(hover_bg).text_color(fg))
                                            .child(
                                                Icon::new(IconName::Cpu)
                                                    .size(px(14.))
                                                    .text_color(fg),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(13.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .max_w(px(160.))
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .child(self.model_label.clone()),
                                            )
                                            .child(Icon::new(IconName::ChevronDown).size(px(12.)))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.model_picker_open = !this.model_picker_open;
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        div()
                                            .id("composer-send")
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .size(px(36.))
                                            .rounded_full()
                                            .bg(send_bg)
                                            .text_color(primary_fg)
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
                                                .size(px(16.)),
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                if this.streaming {
                                                    if let Some(cb) = on_stop.clone() {
                                                        window.defer(cx, move |window, cx| {
                                                            cb(window, cx);
                                                        });
                                                    }
                                                } else {
                                                    this.submit_draft(window, cx);
                                                }
                                            })),
                                    ),
                            ),
                    ),
            )
            .when(self.model_picker_open, |col| {
                let on_select = self.on_select_model.clone();
                let on_providers = self.on_open_providers.clone();
                col.child(
                    v_flex()
                        .id("composer-model-picker-list")
                        .w_full()
                        .max_h(px(220.))
                        .overflow_y_scroll()
                        .p_2()
                        .gap_1()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(border)
                        .bg(bg)
                        .shadow(subtle_shadow())
                        .when(self.available_models.is_empty(), |list| {
                            list.child(
                                h_flex()
                                    .id("model-picker-empty")
                                    .p_2()
                                    .justify_between()
                                    .items_center()
                                    .cursor(CursorStyle::PointingHand)
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(muted_fg)
                                            .child("No models yet. Add OpenRouter in Settings."),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(fg)
                                            .child("Open Settings →"),
                                    )
                                    .on_click(move |_, window, cx| {
                                        if let Some(cb) = &on_providers {
                                            cb(window, cx);
                                        }
                                    }),
                            )
                        })
                        .children(self.available_models.iter().take(40).map(|m| {
                            let mid = m.id.clone();
                            let cb = on_select.clone();
                            h_flex()
                                .id(ElementId::from(format!("comp-model-{}", m.id)))
                                .px_2p5()
                                .py_1p5()
                                .rounded(px(6.))
                                .justify_between()
                                .cursor(CursorStyle::PointingHand)
                                .hover(move |s| s.bg(hover_bg))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(fg)
                                        .child(m.name.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(muted_fg)
                                        .child(m.id.clone()),
                                )
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.model_picker_open = false;
                                    this.model_label = mid.clone().into();
                                    if let Some(handler) = cb.clone() {
                                        let mid = mid.clone();
                                        window.defer(cx, move |window, cx| {
                                            handler(&mid, window, cx);
                                        });
                                    }
                                    cx.notify();
                                }))
                        })),
                )
            })
            .when_some(self.pending_permission.clone(), |col, req| {
                let on_resolve = self.on_resolve_permission.clone();
                let on_once = on_resolve.clone();
                let on_session = on_resolve.clone();
                let on_always = on_resolve.clone();
                let on_deny = on_resolve;
                col.child(
                    v_flex()
                        .w_full()
                        .p_3p5()
                        .gap_2p5()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(fg)
                        .bg(bg)
                        .shadow(subtle_shadow())
                        .child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(Icon::new(IconName::Shield).size(px(15.)).text_color(fg))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(fg)
                                        .child(format!("Approval required: {}", req.tool_name)),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(muted_fg)
                                .child(req.reason),
                        )
                        .child(
                            h_flex()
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
                                                cb(PermissionDecision::AllowOnce, window, cx);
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
                                                cb(PermissionDecision::AllowSession, window, cx);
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
                                                cb(PermissionDecision::AllowAlways, window, cx);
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
                                        .hover(move |s| s.bg(hover_bg).text_color(fg))
                                        .child("Deny")
                                        .on_click(move |_, window, cx| {
                                            if let Some(cb) = &on_deny {
                                                cb(PermissionDecision::Deny, window, cx);
                                            }
                                        }),
                                ),
                        ),
                )
            })
            .child(
                h_flex()
                    .justify_between()
                    .items_center()
                    .px_2()
                    .text_size(px(11.))
                    .text_color(muted_fg)
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                h_flex()
                                    .gap_1()
                                    .items_center()
                                    .child(Icon::new(IconName::FolderOpen).size(px(12.)))
                                    .child(self.workspace_label.clone()),
                            )
                            .when(!self.active_skill_names.is_empty(), |row| {
                                row.child(
                                    h_flex()
                                        .gap_1()
                                        .items_center()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(muted)
                                        .text_size(px(10.))
                                        .text_color(fg)
                                        .child(Icon::new(IconName::Sparkles).size(px(10.)))
                                        .child(format!(
                                            "{} skill(s) ready",
                                            self.active_skill_names.len()
                                        )),
                                )
                            }),
                    )
                    .child(self.render_context_footer(cx)),
            )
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

    fn render_welcome(&self, cx: &Context<Self>) -> impl IntoElement {
        let on_send = self.on_send.clone();
        let on_folder = self.on_open_folder.clone();
        let folder_label = if self.workspace_label.as_ref() == "No folder selected" {
            SharedString::from("Select project folder")
        } else {
            self.workspace_label.clone()
        };
        let fg = cx.theme().foreground;
        let muted_fg = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let hover_bg = cx.theme().list_hover;
        let active_bg = cx.theme().list_active;
        let is_freehand = self.harness_mode == HarnessMode::Freehand;

        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .gap_6()
            .px_6()
            .py_12()
            .child(
                v_flex()
                    .items_center()
                    .gap_2p5()
                    .max_w(px(640.))
                    .child(
                        div()
                            .text_size(px(44.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child("What can I help with?"),
                    )
                    .child(
                        div()
                            .text_center()
                            .text_size(px(16.))
                            .text_color(muted_fg)
                            .child(if is_freehand {
                                "Describe a task to run with bash directly in the selected project folder."
                            } else {
                                "Point openagent at a local repository to plan, edit code, inspect diffs, and run commands."
                            }),
                    ),
            )
            .child(div().w_full().max_w(px(768.)).child(self.render_composer(cx)))
            .child(
                h_flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_2()
                    .max_w(px(768.))
                    .children(QUICK_PROMPTS.iter().map(|(label, prompt)| {
                        let cb = on_send.clone();
                        let text = (*prompt).to_owned();
                        div()
                            .id(ElementId::from(format!("quick-prompt-{label}")))
                            .px_5()
                            .py_2()
                            .rounded_full()
                            .border_1()
                            .border_color(border)
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(hover_bg))
                            .child(*label)
                            .on_click(move |_, window, cx| {
                                if let Some(handler) = &cb {
                                    handler(&text, window, cx);
                                }
                            })
                    })),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .mt_2()
                    .when(!is_freehand, |row| {
                        row.child(
                            h_flex()
                                .p_0p5()
                                .gap_0p5()
                                .rounded_full()
                                .border_1()
                                .border_color(border)
                                .children(
                                    [
                                        ExecutionEnv::Local,
                                        ExecutionEnv::Worktree,
                                        ExecutionEnv::Ssh,
                                        ExecutionEnv::Cloud,
                                    ]
                                    .into_iter()
                                    .map(|env| {
                                        let selected = self.env == env;
                                        div()
                                            .id(ElementId::from(format!("env-pill-{}", env.label())))
                                            .px_3()
                                            .py_1()
                                            .rounded_full()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor(CursorStyle::PointingHand)
                                            .when(selected, |el| el.bg(active_bg).text_color(fg))
                                            .when(!selected, |el| {
                                                el.text_color(muted_fg)
                                                    .hover(move |s| s.bg(hover_bg).text_color(fg))
                                            })
                                            .child(env.label())
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.env = env;
                                                cx.notify();
                                            }))
                                    }),
                                ),
                        )
                    })
                    .child(
                        h_flex()
                            .id("welcome-select-folder")
                            .px_4()
                            .py_1p5()
                            .gap_1p5()
                            .items_center()
                            .rounded_full()
                            .border_1()
                            .border_color(border)
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .cursor(CursorStyle::PointingHand)
                            .hover(move |s| s.bg(hover_bg))
                            .child(Icon::new(IconName::FolderOpen).size(px(14.)))
                            .child(folder_label)
                            .on_click(move |_, window, cx| {
                                if let Some(cb) = &on_folder {
                                    cb(window, cx);
                                }
                            }),
                    ),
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
                            div()
                                .flex()
                                .w_full()
                                .justify_end()
                                .child(
                                    div()
                                        .max_w(px(640.))
                                        .px_4()
                                        .py_2p5()
                                        .rounded(px(12.))
                                        .bg(muted)
                                        .text_size(px(15.))
                                        .text_color(fg)
                                        .child(msg.content.clone()),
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
                                                                .font_weight(FontWeight::SEMIBOLD)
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
                                                col.child(
                                                    v_flex()
                                                        .rounded(px(8.))
                                                        .border_1()
                                                        .border_color(border)
                                                        .bg(muted.opacity(0.6))
                                                        .child(
                                                            h_flex()
                                                                .id(ElementId::from(format!(
                                                                    "reason-hdr-{msg_id}"
                                                                )))
                                                                .px_2p5()
                                                                .py_1p5()
                                                                .gap_1p5()
                                                                .items_center()
                                                                .cursor(CursorStyle::PointingHand)
                                                                .child(
                                                                    Icon::new(
                                                                        if reason_expanded {
                                                                            IconName::ChevronDown
                                                                        } else {
                                                                            IconName::ChevronRight
                                                                        },
                                                                    )
                                                                    .size(px(11.))
                                                                    .text_color(muted_fg),
                                                                )
                                                                .child(
                                                                    Icon::new(
                                                                        IconName::BrainCircuit,
                                                                    )
                                                                    .size(px(12.5))
                                                                    .text_color(muted_fg),
                                                                )
                                                                .child(if is_thinking {
                                                                    ShimmerText::new("Thinking…")
                                                                        .id(format!(
                                                                            "think-shim-{msg_id}"
                                                                        ))
                                                                        .text_size(px(11.))
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(muted_fg)
                                                                        .into_any_element()
                                                                } else {
                                                                    div()
                                                                        .text_size(px(11.))
                                                                        .font_weight(
                                                                            FontWeight::MEDIUM,
                                                                        )
                                                                        .text_color(muted_fg)
                                                                        .child("Thought process")
                                                                        .into_any_element()
                                                                })
                                                                .on_click(move |_, _, cx| {
                                                                    if let Some(view) =
                                                                        weak_reason.upgrade()
                                                                    {
                                                                        view.update(cx, |this, cx| {
                                                                            if !this
                                                                                .expanded_reasoning
                                                                                .remove(&rk)
                                                                            {
                                                                                this.expanded_reasoning
                                                                                    .insert(
                                                                                        rk.clone(),
                                                                                    );
                                                                            }
                                                                            cx.notify();
                                                                        });
                                                                    }
                                                                }),
                                                        )
                                                        .when(reason_expanded || is_thinking, |b| {
                                                            b.child(
                                                                div()
                                                                    .px_3()
                                                                    .pb_2p5()
                                                                    .pt_1()
                                                                    .border_t_1()
                                                                    .border_color(border)
                                                                    .text_size(px(12.))
                                                                    .text_color(muted_fg)
                                                                    .child(reasoning),
                                                            )
                                                        }),
                                                )
                                            }
                                        })
                                        .children(msg.tool_calls.iter().map(|tc| {
                                            let expanded =
                                                self.expanded_tools.contains(tc.id.as_str());
                                            let wt = weak_tool.clone();
                                            let on_toggle = Rc::new(
                                                move |tid: &str,
                                                      _: &mut Window,
                                                      cx: &mut App| {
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
                                                col.child(TextView::markdown(
                                                    ElementId::from(format!("md-{msg_id}")),
                                                    msg.content.clone(),
                                                ))
                                            },
                                        )
                                        .when(
                                            msg.is_streaming
                                                && msg.content.trim().is_empty()
                                                && msg.tool_calls.is_empty(),
                                            |col| {
                                                col.child(agent_state_pill(
                                                    format!("msg-state-{msg_id}"),
                                                    self.execution_state,
                                                    cx,
                                                ))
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
                                )
                                .into_any_element()
                        }
                    })),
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
                    .px_6()
                    .pb_3()
                    .child(self.render_composer(cx)),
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
                col.child(div().px_4().pt_3().child(self.render_trust_banner(cx)))
            })
            .when(!self.provider_configured, |col| {
                col.child(div().px_4().pt_3().child(self.render_onboarding_banner(cx)))
            })
            .child(if self.messages.is_empty() {
                self.render_welcome(cx).into_any_element()
            } else {
                self.render_transcript(cx).into_any_element()
            })
    }
}
