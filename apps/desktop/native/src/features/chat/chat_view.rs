//! Chat and Agent view.
//!
//! One entity owns the session, composer input, virtualized scroller, and
//! searchable model picker. Send starts a stream, Stop/Esc cancels it (and the
//! server run for Agent), and each streamed event is gated on request identity
//! so late events from an earlier run can never reach the next message.

use std::collections::HashSet;
use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Selectable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    clipboard::Clipboard,
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    message_scroller::{MessageScroller, MessageScrollerState},
    popover::Popover,
    spinner::Spinner,
    text::TextView,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, ClickEvent, Context, Entity, FocusHandle, Focusable as _, FontWeight,
    IntoElement, Render, SharedString, Subscription, TestSupportExt as _, Window, div, px,
};

use crate::contracts::{
    AgentToolCallEntry, ChatHistoryMessage, ChatMessage, ChatRole, ChatStreamRequest, ModelOption,
    SidecarSseError, TokenUsage,
};
use crate::features::chat::actions::{ChatActions, StreamItem};
use crate::features::chat::events::parse_session_event;
use crate::features::chat::session::{
    ChatMode, ChatSession, SessionEffect, SessionEvent, StopReason,
};
use crate::platform::browser::{ExternalUrlOpener, OsExternalUrlOpener};
use crate::platform::host::HostRuntime;
use crate::transport::TransportError;

pub struct OpenProviders;
impl gpui_kit::EventEmitter<OpenProviders> for ChatView {}

/// Provider/model the composer targets. Set from the model picker or Settings;
/// a send with no target is refused rather than sent blind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatTarget {
    pub connection_id: String,
    pub provider_name: String,
    pub model: String,
}

impl ChatTarget {
    /// Creates a target using the connection id as fallback provider name.
    pub fn new(connection_id: impl Into<String>, model: impl Into<String>) -> Self {
        let connection_id = connection_id.into();
        let provider_name = connection_id.clone();
        Self {
            connection_id,
            provider_name,
            model: model.into(),
        }
    }

    /// Sets the user-facing provider label displayed in the model picker trigger.
    pub fn with_provider_name(mut self, name: impl Into<String>) -> Self {
        self.provider_name = name.into();
        self
    }

    fn display_label(&self) -> String {
        format!("{} / {}", self.provider_name, self.model)
    }
}

/// Hidden ceiling so an agent run cannot loop forever without the user's say.
const DEFAULT_MAX_TURNS: u32 = 24;

/// The chat/agent surface.
pub struct ChatView {
    session: ChatSession,
    composer: Entity<TextareaState>,
    scroller: Entity<MessageScrollerState>,
    picker_query: Entity<InputState>,
    picker_trigger_focus: FocusHandle,
    picker_open: bool,
    /// Whether the picker was open when the pointer went down on the trigger.
    /// The popover dismisses itself on an outside press (the trigger included)
    /// before the button's click action runs, so the release has to know what
    /// the press started from to apply the matching toggle.
    picker_press_started_open: bool,
    available_models: Vec<ModelOption>,
    target: Option<ChatTarget>,
    runtime_ready: bool,
    actions: Option<Arc<dyn ChatActions>>,
    url_opener: Arc<dyn ExternalUrlOpener>,
    /// Expanded tool call `(id, turn)` pairs showing input/output JSON.
    expanded_tools: HashSet<(String, u32)>,
    /// Sender for the active stream, retained so Stop can signal it.
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
    /// Last transport-level or link validation failure, already safe to display.
    transport_error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl ChatView {
    /// Builds the view over the real host, or with no actions when the host
    /// failed to start.
    pub fn new(
        host: Option<Arc<HostRuntime>>,
        target: Option<ChatTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let actions = host.map(|host| Arc::new(host) as Arc<dyn ChatActions>);
        Self::with_actions(actions, target, window, cx)
    }

    /// Builds the view over an injected action source. Used by tests.
    pub fn with_actions(
        actions: Option<Arc<dyn ChatActions>>,
        target: Option<ChatTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::with_dependencies(
            actions,
            Arc::new(OsExternalUrlOpener::new()),
            target,
            window,
            cx,
        )
    }

    /// Builds the view over injected action and URL-opener seams. Used by tests.
    pub fn with_dependencies(
        actions: Option<Arc<dyn ChatActions>>,
        url_opener: Arc<dyn ExternalUrlOpener>,
        target: Option<ChatTarget>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("Ask OpenAgent anything…")
                .auto_grow(2, 5)
                .submit_on_enter(true)
        });
        let picker_query = cx.new(|cx| InputState::new(window, cx).placeholder("Search models"));
        let scroller = cx.new(|cx| MessageScrollerState::new(0, cx));
        let picker_trigger_focus = cx.focus_handle().tab_stop(true);

        let composer_sub = cx.subscribe_in(&composer, window, |this, state, event, window, cx| {
            // Plain Enter (and Cmd/Ctrl+Enter) submits; Shift+Enter inserts a newline.
            if matches!(event, InputEvent::PressEnter { shift: false, .. }) {
                let text = state.read(cx).value();
                this.send(text, window, cx);
            }
        });
        let picker_change_sub =
            cx.subscribe(&picker_query, |_this, _state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
        let picker_enter_sub =
            cx.subscribe_in(&picker_query, window, |this, state, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    let query = state.read(cx).value();
                    let matches = this.filtered_models(query.as_ref());
                    if matches.len() == 1
                        && let Some(option) = matches.into_iter().next()
                    {
                        this.select_model_option(&option, window, cx);
                    }
                }
            });

        let runtime_ready = actions.is_some();

        Self {
            session: ChatSession::new(),
            composer,
            scroller,
            picker_query,
            picker_trigger_focus,
            picker_open: false,
            picker_press_started_open: false,
            available_models: Vec::new(),
            target,
            runtime_ready,
            actions,
            url_opener,
            expanded_tools: HashSet::new(),
            cancel: None,
            transport_error: None,
            _subscriptions: vec![composer_sub, picker_change_sub, picker_enter_sub],
        }
    }

    /// The session, for tests and the render path.
    pub fn session(&self) -> &ChatSession {
        &self.session
    }

    /// The scroller state, for tests verifying long-transcript scrolling.
    pub fn scroller(&self) -> &Entity<MessageScrollerState> {
        &self.scroller
    }

    /// Active target, if any.
    pub fn target(&self) -> Option<&ChatTarget> {
        self.target.as_ref()
    }

    /// Current draft text in the composer.
    pub fn draft_value(&self, cx: &gpui_kit::App) -> SharedString {
        self.composer.read(cx).value()
    }

    /// Focus handle of the message composer, for keyboard-navigation checks.
    pub fn composer_focus_handle(&self, cx: &gpui_kit::App) -> FocusHandle {
        self.composer.read(cx).focus_handle(cx)
    }

    /// Focuses the message composer.
    pub fn focus_composer(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |input, cx| input.focus(window, cx));
    }

    /// Last transport or link validation failure, for tests.
    pub fn transport_error(&self) -> Option<&str> {
        self.transport_error.as_deref()
    }

    /// Updates whether the sidecar runtime is ready to accept sends.
    pub fn set_runtime_ready(&mut self, ready: bool, cx: &mut Context<Self>) {
        if self.runtime_ready != ready {
            self.runtime_ready = ready;
            if !ready {
                self.picker_open = false;
            }
            cx.notify();
        }
    }

    /// Updates the selectable models from connected providers.
    ///
    /// If the currently selected target is no longer present, selection clears
    /// so sends never target a disconnected or restarted connection.
    pub fn set_available_models(&mut self, models: Vec<ModelOption>, cx: &mut Context<Self>) {
        if let Some(current) = &self.target {
            let still_valid = models.iter().any(|option| {
                option.connection_id == current.connection_id && option.model_id == current.model
            });
            if !still_valid {
                self.target = None;
            }
        }
        self.available_models = models;
        if self.available_models.is_empty() {
            self.picker_open = false;
        }
        cx.notify();
    }

    /// Sets the provider/model the next send targets.
    pub fn set_target(&mut self, target: Option<ChatTarget>, cx: &mut Context<Self>) {
        self.target = target;
        self.transport_error = None;
        cx.notify();
    }

    /// Switches between Chat and Agent. Refused while streaming.
    pub fn set_mode(&mut self, mode: ChatMode, cx: &mut Context<Self>) {
        if self.session.set_mode(mode) {
            cx.notify();
        }
    }

    /// Toggles the searchable model picker popover (`Ctrl+/` or click).
    pub fn toggle_model_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.session.is_streaming() || self.available_models.is_empty() {
            return;
        }
        self.set_picker_open(!self.picker_open, window, cx);
    }

    /// Records whether the picker was open when a press landed on the trigger,
    /// before the popover's outside-press dismissal runs for the same press.
    fn remember_picker_press(&mut self) {
        self.picker_press_started_open = self.picker_open;
    }

    /// The trigger's click action.
    ///
    /// A popover trigger is opened and closed by the popover's own press
    /// handling, but assistive technology activates a button through its click
    /// action, so the button carries one and applies the toggle the press
    /// started from.
    fn on_picker_trigger_clicked(
        &mut self,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.session.is_streaming() || self.available_models.is_empty() {
            return;
        }
        let open = match event {
            ClickEvent::Keyboard(_) => !self.picker_open,
            _ => !self.picker_press_started_open,
        };
        self.set_picker_open(open, window, cx);
    }

    fn set_picker_open(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker_open == open {
            return;
        }
        self.picker_open = open;
        if open {
            self.picker_query
                .update(cx, |input, cx| input.set_value("", window, cx));
            self.picker_query
                .update(cx, |input, cx| input.focus(window, cx));
        } else {
            self.picker_trigger_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn select_model_option(
        &mut self,
        option: &ModelOption,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.target = Some(
            ChatTarget::new(option.connection_id.clone(), option.model_id.clone())
                .with_provider_name(option.provider_name.clone()),
        );
        self.transport_error = None;
        self.picker_open = false;
        self.focus_composer(window, cx);
        cx.notify();
    }

    fn filtered_models(&self, query: &str) -> Vec<ModelOption> {
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return self.available_models.clone();
        }
        self.available_models
            .iter()
            .filter(|option| {
                option.model_id.to_ascii_lowercase().contains(&needle)
                    || option.provider_name.to_ascii_lowercase().contains(&needle)
            })
            .cloned()
            .collect()
    }

    pub(crate) fn clear_draft(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer
            .update(cx, |input, cx| input.set_value("", window, cx));
    }

    /// Clears the transcript and any active stream.
    pub fn new_chat(&mut self, cx: &mut Context<Self>) {
        self.stop(StopReason::User, cx);
        self.session.reset();
        self.expanded_tools.clear();
        self.transport_error = None;
        self.scroller.update(cx, |state, cx| state.reset(0, cx));
        cx.notify();
    }

    /// Handles `Escape` inside Chat: closes an open model picker (returning
    /// focus to the trigger) or stops an active stream (returning focus to the
    /// composer). Returns `true` when it consumed the key.
    pub fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.picker_open {
            self.set_picker_open(false, window, cx);
            return true;
        }
        if self.session.is_streaming() {
            self.stop(StopReason::User, cx);
            self.focus_composer(window, cx);
            return true;
        }
        false
    }
}

impl ChatView {
    /// Starts one request for `prompt`, if the session allows it.
    pub fn send(&mut self, prompt: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if !self.session.can_send() || prompt.trim().is_empty() {
            return;
        }
        let Some(target) = self.target.clone() else {
            self.transport_error = Some("Connect a provider and pick a model first.".to_owned());
            cx.notify();
            return;
        };
        if !self.runtime_ready {
            self.transport_error = Some("The sidecar is not running yet.".to_owned());
            cx.notify();
            return;
        }

        let Some(actions) = self.actions.clone() else {
            self.transport_error = Some("The background host is not running.".to_owned());
            cx.notify();
            return;
        };

        let history = self.session.history();
        let mode = self.session.mode();
        let Some(request_id) =
            self.session
                .begin_send(&prompt, &target.connection_id, &target.model, now_millis())
        else {
            return;
        };
        self.transport_error = None;
        self.picker_open = false;

        let expected_count = self.session.messages().len();
        self.scroller.update(cx, |state, cx| {
            if state.item_count() + 2 == expected_count {
                state.append(2, cx);
            } else {
                state.reset(expected_count, cx);
            }
            state.scroll_to_end(cx);
        });

        let request = build_request(&target, &history, &prompt, mode);
        let Some(handle) = actions.start_stream(request, mode.stream_path()) else {
            self.transport_error = Some("The sidecar is not running yet.".to_owned());
            self.session.stop(StopReason::User);
            self.sync_last_row(cx);
            cx.notify();
            return;
        };

        self.cancel = Some(handle.cancel);
        self.drain(handle.events, request_id, cx);

        // Clear the composer only after the request is accepted, so a refused
        // send never loses the user's text.
        self.composer
            .update(cx, |input, cx| input.set_value("", window, cx));
        cx.notify();
    }

    /// Applies streamed events to the session until the stream ends.
    fn drain(
        &mut self,
        mut events: tokio::sync::mpsc::UnboundedReceiver<StreamItem>,
        request_id: String,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            while let Some(item) = events.recv().await {
                let applied = this.update(cx, |this, cx| {
                    match item {
                        StreamItem::Event(event) => {
                            if let Some(event) = parse_session_event(&event) {
                                this.apply_session_event(&request_id, event, cx);
                            }
                        }
                        StreamItem::Failed(error) => this.fail_stream(&request_id, &error, cx),
                        StreamItem::Ended => this.end_stream(&request_id, cx),
                    }
                    cx.notify();
                });
                if applied.is_err() {
                    // The view was released; stop reading.
                    return;
                }
            }
        })
        .detach();
    }

    fn apply_session_event(
        &mut self,
        request_id: &str,
        event: SessionEvent,
        cx: &mut Context<Self>,
    ) {
        if !self.session.is_active_request(request_id) {
            return;
        }
        if self.session.apply(request_id, event) == SessionEffect::StreamEnded {
            self.cancel = None;
        }
        self.sync_last_row(cx);
    }

    fn fail_stream(&mut self, request_id: &str, error: &TransportError, cx: &mut Context<Self>) {
        // Ignore stale failure signals from an already-superseded stream.
        if !self.session.is_active_request(request_id) {
            return;
        }
        let message = describe_transport_error(error);
        self.transport_error = Some(message.clone());
        self.session.apply(
            request_id,
            SessionEvent::Error(SidecarSseError {
                kind: "transport".to_owned(),
                message,
                is_retryable: true,
                status: error.status,
                code: None,
            }),
        );
        self.cancel = None;
        self.sync_last_row(cx);
    }

    /// Settles the stream if it ended without a terminal event.
    fn end_stream(&mut self, request_id: &str, cx: &mut Context<Self>) {
        // Never touch a newer stream if a previous stream finishes draining late.
        if !self.session.is_active_request(request_id) {
            return;
        }
        if self.session.is_streaming() {
            self.session.apply(
                request_id,
                SessionEvent::Error(SidecarSseError {
                    kind: "transport".to_owned(),
                    code: Some("STREAM_INTERRUPTED".to_owned()),
                    message: "Response stream ended unexpectedly before completion".to_owned(),
                    is_retryable: true,
                    status: None,
                }),
            );
            self.transport_error =
                Some("The response stream ended before completion. Try again.".to_owned());
            self.sync_last_row(cx);
        }
        self.cancel = None;
    }

    /// Stops the active request and cancels the server run for Agent.
    pub fn stop(&mut self, reason: StopReason, cx: &mut Context<Self>) {
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(());
        }
        let run_id = self.session.stop(reason);
        self.sync_last_row(cx);
        if let (Some(actions), Some(run_id)) = (self.actions.clone(), run_id) {
            let receiver = actions.cancel_run(run_id);
            cx.spawn(async move |_this, _cx| {
                // Fire-and-forget: a terminal run reports it, and a failure is
                // only worth a diagnostic line.
                if let Ok(Err(error)) = receiver.await {
                    eprintln!("[chat] cancel run failed: {error}");
                }
            })
            .detach();
        }
        cx.notify();
    }

    fn sync_last_row(&self, cx: &mut Context<Self>) {
        let count = self.session.messages().len();
        if count == 0 {
            return;
        }
        self.scroller.update(cx, |state, cx| {
            if state.item_count() == count {
                state.remeasure_items(count - 1..count, cx);
            } else {
                state.reset(count, cx);
            }
        });
    }

    fn toggle_tool_detail(&mut self, key: (String, u32), msg_ix: usize, cx: &mut Context<Self>) {
        if !self.expanded_tools.remove(&key) {
            self.expanded_tools.insert(key);
        }
        let count = self.session.messages().len();
        if msg_ix < count {
            self.scroller.update(cx, |state, cx| {
                if state.item_count() == count {
                    state.remeasure_items(msg_ix..msg_ix + 1, cx);
                }
            });
        }
        cx.notify();
    }

    fn open_external_link(&mut self, url: &str, cx: &mut Context<Self>) {
        if let Err(error) = self.url_opener.open_validated(url) {
            self.transport_error = Some(error.message);
            cx.notify();
        }
    }
}

impl ChatView {
    fn render_mode_button(&self, mode: ChatMode, cx: &mut Context<Self>) -> impl IntoElement {
        Button::new(SharedString::from(format!(
            "mode-{}",
            mode.label().to_lowercase()
        )))
        .label(mode.label())
        .ghost()
        .small()
        .selected(self.session.mode() == mode)
        .disabled(self.session.is_streaming())
        .on_click(cx.listener(move |this, _, _, cx| this.set_mode(mode, cx)))
    }

    fn render_model_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let streaming = self.session.is_streaming();
        let has_models = !self.available_models.is_empty();
        let disabled = streaming || !has_models || !self.runtime_ready;

        let trigger_label = self
            .target
            .as_ref()
            .map(ChatTarget::display_label)
            .unwrap_or_else(|| "Select model".to_owned());

        let trigger = Button::new("model-picker")
            .label(trigger_label)
            .icon(IconName::ChevronsUpDown)
            .outline()
            .small()
            .disabled(disabled)
            .track_focus(&self.picker_trigger_focus)
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.remember_picker_press()))
            .on_click(cx.listener(|this, event, window, cx| {
                this.on_picker_trigger_clicked(event, window, cx)
            }));

        if disabled {
            return trigger.into_any_element();
        }

        let query = self.picker_query.read(cx).value();
        let filtered = self.filtered_models(query.as_ref());
        let selected_target = self.target.clone();
        let picker_query = self.picker_query.clone();
        let chat_entity = cx.entity().downgrade();

        Popover::new("model-picker-popover")
            .anchor(Anchor::TopLeft)
            .open(self.picker_open)
            .on_open_change({
                let chat_entity = chat_entity.clone();
                move |open, window, cx| {
                    let next = *open;
                    let _ = chat_entity.update(cx, |this, cx| {
                        this.set_picker_open(next, window, cx);
                    });
                }
            })
            .trigger(trigger)
            .content(move |_, _, _| {
                let rows = if filtered.is_empty() {
                    div()
                        .id("model-picker-empty")
                        .test_support()
                        .text_sm()
                        .text_color(gpui_kit::hsla(0., 0., 0.5, 1.))
                        .child("No matching models")
                        .into_any_element()
                } else {
                    v_flex()
                        .id("model-picker-list")
                        .role(gpui_kit::Role::List)
                        .aria_label("Available models")
                        .test_support()
                        .max_h(px(240.))
                        .gap_1()
                        .children(filtered.iter().map(|option| {
                            let is_selected = selected_target.as_ref().is_some_and(|current| {
                                current.connection_id == option.connection_id
                                    && current.model == option.model_id
                            });
                            let option_clone = option.clone();
                            let chat_entity = chat_entity.clone();
                            Button::new(SharedString::from(format!(
                                "model-option:{}:{}",
                                option.connection_id, option.model_id
                            )))
                            .label(format!("{} / {}", option.provider_name, option.model_id))
                            .ghost()
                            .small()
                            .selected(is_selected)
                            .on_click(move |_, window, cx| {
                                let _ = chat_entity.update(cx, |this, cx| {
                                    this.select_model_option(&option_clone, window, cx);
                                });
                            })
                        }))
                        .into_any_element()
                };

                v_flex()
                    .id("model-picker-dialog")
                    .role(gpui_kit::Role::Dialog)
                    .aria_label("Select model and provider")
                    .test_support()
                    .w(px(300.))
                    .gap_2()
                    .child(
                        Input::new(&picker_query)
                            .id("model-search")
                            .aria_label("Search models")
                            .small(),
                    )
                    .child(rows)
                    .into_any_element()
            })
            .into_any_element()
    }

    fn render_composer(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let streaming = self.session.is_streaming();
        let can_send = self.target.is_some() && self.runtime_ready;
        let toolbar = h_flex()
            .w_full()
            .flex_wrap()
            .gap_2()
            .justify_between()
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .min_w_0()
                    .child(
                        h_flex()
                            .bg(cx.theme().muted)
                            .rounded(cx.theme().radius)
                            .p_0p5()
                            .child(self.render_mode_button(ChatMode::Chat, cx))
                            .child(self.render_mode_button(ChatMode::Agent, cx)),
                    )
                    .child(self.render_model_picker(cx)),
            )
            .when(streaming, |this| {
                this.child(
                    Button::new("stop")
                        .label("Stop")
                        .icon(IconName::Close)
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| this.stop(StopReason::User, cx))),
                )
            })
            .when(!streaming, |this| {
                this.child(
                    Button::new("send")
                        .label("Send")
                        .icon(IconName::ArrowUp)
                        .primary()
                        .disabled(!can_send)
                        .on_click(cx.listener(|this, _, window, cx| {
                            let text = this.composer.read(cx).value();
                            this.send(text, window, cx);
                        })),
                )
            });
        v_flex()
            .id("composer")
            .w_full()
            .gap_3()
            .p_3()
            .flex_shrink_0()
            .rounded_xl()
            .border_1()
            .border_color(cx.theme().input)
            .when(
                self.composer_focus_handle(cx).is_focused(window),
                |surface| surface.border_2().border_color(cx.theme().ring),
            )
            .bg(cx.theme().background)
            .shadow_sm()
            .child(
                div().id("chat-input").test_support().w_full().child(
                    Textarea::new(&self.composer)
                        .appearance(false)
                        .accessibility_id("chat-input")
                        .aria_label("Message"),
                ),
            )
            .child(toolbar)
    }

    fn render_welcome(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let setup = self.available_models.is_empty() && self.target.is_none();
        let agent = self.session.mode() == ChatMode::Agent;
        v_flex()
            .id("transcript-empty")
            .test_support()
            .items_center()
            .gap_3()
            .pb_2()
            .child(gpui_kit::img("brand/openagent-mark.svg").size_12())
            .child(
                div()
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(if agent {
                        "What should we work on?"
                    } else {
                        "How can I help?"
                    }),
            )
            .when(setup, |column| {
                column.child(
                    Button::new("setup-provider")
                        .icon(IconName::Plus)
                        .label("Connect a provider")
                        .outline()
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(OpenProviders))),
                )
            })
            .when(!setup && self.target.is_none(), |column| {
                column.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child("Choose a model to start a conversation."),
                )
            })
    }

    fn render_transcript(&self, cx: &mut Context<Self>) -> AnyElement {
        let messages: Arc<Vec<ChatMessage>> = Arc::new(self.session.messages().to_vec());
        let expanded_tools = self.expanded_tools.clone();
        let weak_view = cx.entity().downgrade();

        div()
            .id("transcript")
            .role(gpui_kit::Role::List)
            .aria_label("Conversation")
            .test_support()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(MessageScroller::new(
                "transcript-scroller",
                self.scroller.clone(),
                move |index, _window, cx| {
                    let Some(message) = messages.get(index) else {
                        return div().into_any_element();
                    };
                    render_message_row(message, index, &expanded_tools, weak_view.clone(), cx)
                },
            ))
            .into_any_element()
    }

    fn render_status(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let streaming = self.session.is_streaming();
        let label = match self.session.usage().and_then(TokenUsage::label) {
            Some(usage) => usage,
            None if streaming => "Generating…".to_owned(),
            None => "Ready".to_owned(),
        };

        h_flex()
            .id("chat-status")
            .role(gpui_kit::Role::Status)
            .test_support()
            .aria_label(label.clone())
            .gap_2()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .when(streaming, |this| this.child(Spinner::new().small()))
            .child(SharedString::from(label))
    }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.session.messages().is_empty();
        let roomy = window.viewport_size().height >= window.rem_size() * 28.;
        v_flex()
            .id("chat-section")
            .test_support()
            .size_full()
            .items_center()
            .px_4()
            .py_3()
            .child(
                v_flex()
                    .h_full()
                    .w_full()
                    .max_w(gpui_kit::rems(44.))
                    .gap_3()
                    .justify_center()
                    .when(empty && roomy, |column| {
                        column.child(self.render_welcome(cx))
                    })
                    .when(!empty, |column| column.child(self.render_transcript(cx)))
                    .when(
                        self.session.is_streaming() || self.session.usage().is_some(),
                        |column| column.child(self.render_status(cx)),
                    )
                    .when_some(self.transport_error.clone(), |column, error| {
                        column.child(
                            div()
                                .id("chat-error")
                                .test_support()
                                .text_sm()
                                .text_color(cx.theme().danger)
                                .child(SharedString::from(error)),
                        )
                    })
                    .child(self.render_composer(window, cx))
                    .when(empty && roomy, |column| {
                        column.child(
                            h_flex()
                                .justify_center()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child("Enter to send   ·   Shift+Enter for a new line"),
                        )
                    }),
            )
    }
}

fn render_message_row(
    message: &ChatMessage,
    msg_ix: usize,
    expanded_tools: &HashSet<(String, u32)>,
    weak_view: gpui_kit::WeakEntity<ChatView>,
    cx: &gpui_kit::App,
) -> AnyElement {
    let is_user = message.role == ChatRole::User;
    let muted = cx.theme().muted_foreground;
    let foreground = cx.theme().foreground;
    let danger = cx.theme().danger;
    let radius = cx.theme().radius;
    let row_bg = if is_user {
        cx.theme().muted
    } else {
        cx.theme().background
    };

    let header = h_flex()
        .justify_between()
        .gap_2()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(muted)
                .child(if is_user { "You" } else { "Assistant" }),
        )
        .when(!is_user && !message.content.is_empty(), |this| {
            this.child(
                Clipboard::new(SharedString::from(format!("copy:{}", message.id)))
                    .value(message.content.clone())
                    .accessibility_label("Copy message"),
            )
        });

    let body = if is_user {
        div()
            .text_sm()
            .text_color(foreground)
            .child(SharedString::from(message.content.clone()))
            .into_any_element()
    } else if message.content.is_empty() && message.is_streaming {
        div()
            .text_sm()
            .text_color(muted)
            .child("…")
            .into_any_element()
    } else if message.content.is_empty() {
        div().into_any_element()
    } else {
        let link_view = weak_view.clone();
        TextView::markdown(
            SharedString::from(format!("message-body:{}", message.id)),
            message.content.clone(),
        )
        .selectable(true)
        .on_link_click(move |url, _event, _window, cx| {
            let url = url.to_string();
            let _ = link_view.update(cx, |this, cx| {
                this.open_external_link(&url, cx);
            });
        })
        .into_any_element()
    };

    v_flex()
        .id(SharedString::from(format!("message:{}", message.id)))
        .role(gpui_kit::Role::ListItem)
        .aria_label(format!(
            "{} message",
            if is_user { "User" } else { "Assistant" }
        ))
        .test_support()
        .w_full()
        .gap_1()
        .px_3()
        .py_2()
        .rounded(radius)
        .bg(row_bg)
        .child(header)
        .child(body)
        .when(!message.tool_calls.is_empty(), |this| {
            this.child(
                v_flex()
                    .gap_1()
                    .children(message.tool_calls.iter().map(|tool| {
                        let expanded = expanded_tools.contains(&(tool.id.clone(), tool.turn));
                        render_tool_row(tool, msg_ix, expanded, weak_view.clone(), cx)
                    })),
            )
        })
        .when_some(message.agent_run.clone(), |this, run| {
            this.child(
                div()
                    .id(SharedString::from(format!("run-status:{}", message.id)))
                    .test_support()
                    .text_xs()
                    .text_color(muted)
                    .child(SharedString::from(format!(
                        "{} · turn {}{}",
                        run.status.label(),
                        run.turn,
                        run.duration_ms
                            .map(|ms| format!(" · {ms} ms"))
                            .unwrap_or_default()
                    ))),
            )
        })
        .when_some(message.error.clone(), |this, error| {
            this.child(
                div()
                    .id(SharedString::from(format!("message-error:{}", message.id)))
                    .test_support()
                    .text_sm()
                    .text_color(danger)
                    .child(SharedString::from(error.message)),
            )
        })
        .into_any_element()
}

/// One tool row: name, status, and expandable bounded input/output summary.
fn render_tool_row(
    tool: &AgentToolCallEntry,
    msg_ix: usize,
    expanded: bool,
    weak_view: gpui_kit::WeakEntity<ChatView>,
    cx: &gpui_kit::App,
) -> impl IntoElement {
    let detail = match (&tool.output, tool.is_error) {
        (Some(output), Some(true)) => format!("failed: {output}"),
        (Some(output), _) => format!("done: {output}"),
        (None, _) => "running…".to_owned(),
    };
    let key = (tool.id.clone(), tool.turn);
    let toggle_label = format!("{} · {}", tool.name, tool.status.label());

    v_flex()
        .id(SharedString::from(format!(
            "tool:{}:{}",
            tool.id, tool.turn
        )))
        .test_support()
        .gap_1()
        .pl_2()
        .border_l_2()
        .border_color(cx.theme().border)
        .child(
            h_flex().child(
                Button::new(SharedString::from(format!(
                    "tool-toggle:{}:{}",
                    tool.id, tool.turn
                )))
                .label(toggle_label)
                .ghost()
                .xsmall()
                .on_click(move |_, _, cx| {
                    let key = key.clone();
                    let _ = weak_view.update(cx, |this, cx| {
                        this.toggle_tool_detail(key, msg_ix, cx);
                    });
                }),
            ),
        )
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(truncate(&detail, 240)),
        )
        .when(expanded, |this| {
            let input_text = tool
                .input
                .as_ref()
                .map(|value| truncate(&value.to_string(), 600))
                .unwrap_or_else(|| "—".to_owned());
            let output_text = tool
                .output
                .as_ref()
                .map(|value| truncate(&value.to_string(), 600))
                .unwrap_or_else(|| "—".to_owned());
            this.child(
                v_flex()
                    .id(SharedString::from(format!(
                        "tool-detail:{}:{}",
                        tool.id, tool.turn
                    )))
                    .test_support()
                    .gap_1()
                    .p_2()
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().muted)
                    .text_xs()
                    .child(SharedString::from(format!("Input: {input_text}")))
                    .child(SharedString::from(format!("Output: {output_text}"))),
            )
        })
}

/// Builds the request for the current mode.
///
/// Both Chat and Agent send `prompt` on the first turn and `messages` once
/// history exists, matching the legacy sidecar client contract.
fn build_request(
    target: &ChatTarget,
    history: &[ChatHistoryMessage],
    prompt: &str,
    mode: ChatMode,
) -> ChatStreamRequest {
    let user_turn = ChatHistoryMessage {
        role: ChatRole::User,
        content: prompt.trim().to_owned(),
    };

    let mut request = ChatStreamRequest {
        connection_id: target.connection_id.clone(),
        model: target.model.clone(),
        system: None,
        prompt: None,
        messages: None,
        max_turns: None,
        max_duration_ms: None,
        tools: None,
    };

    if history.is_empty() {
        request.prompt = Some(user_turn.content);
    } else {
        let mut messages = history.to_vec();
        messages.push(user_turn);
        request.messages = Some(messages);
    }

    if mode == ChatMode::Agent {
        request.max_turns = Some(DEFAULT_MAX_TURNS);
    }
    request
}

/// Renders a transport failure as one short, secret-free sentence.
fn describe_transport_error(error: &TransportError) -> String {
    use crate::transport::TransportErrorCode;
    match error.code {
        TransportErrorCode::NotRunning => "The sidecar is not running yet.".to_owned(),
        TransportErrorCode::Timeout => "The sidecar did not answer in time.".to_owned(),
        TransportErrorCode::Network => "Could not reach the sidecar.".to_owned(),
        TransportErrorCode::Http => match error.status {
            Some(400) => "The request was rejected. Check the model and provider.".to_owned(),
            Some(401) => "The sidecar rejected the session token.".to_owned(),
            Some(404) => "That model or connection no longer exists.".to_owned(),
            Some(status) => format!("The sidecar answered with HTTP {status}."),
            None => "The sidecar rejected the request.".to_owned(),
        },
        TransportErrorCode::InvalidPayload => {
            "The sidecar returned an unexpected payload.".to_owned()
        }
        TransportErrorCode::UnknownOutcome => {
            "The connection dropped before the result was confirmed.".to_owned()
        }
    }
}

/// Shortens long tool output so one row cannot dominate the transcript.
fn truncate(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let mut shortened: String = text.chars().take(limit).collect();
    shortened.push('…');
    shortened
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}
