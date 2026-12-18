//! Conversation view.
//!
//! One entity owns the session, composer input, virtualized scroller, and
//! searchable model picker. Every send starts an agent run, Stop/Esc cancels
//! it, and each streamed event is gated on request identity so late events
//! from an earlier run can never reach the next message.
//!
//! Rendering is separated from the state: `presentation` derives what a turn
//! contains, `turn` lays out one transcript row, `activity` and `sources`
//! render tool execution and attribution, and `markdown` styles response text.

use std::sync::Arc;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    alert::Alert,
    attachment::{
        Attachment, AttachmentActions, AttachmentContent, AttachmentDescription, AttachmentMedia,
        AttachmentStatus, AttachmentTitle,
    },
    button::{Button, ButtonVariants as _},
    empty::{Empty, EmptyContent, EmptyDescription, EmptyHeader, EmptyMedia, EmptyTitle},
    h_flex,
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
    marker::{Marker, MarkerContent, MarkerLoadingStyle},
    message_scroller::{MessageScroller, MessageScrollerState},
    popover::Popover,
    v_flex,
};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, ClickEvent, Context, Entity, FocusHandle, Focusable as _, FontWeight,
    IntoElement, PathPromptOptions, Render, SharedString, Subscription, TestSupportExt as _,
    Window, div, px, rems,
};

use crate::contracts::{
    ApprovalChoice, ApprovalRequest, ChatHistoryMessage, ChatMessage, ChatRole, ChatStreamRequest,
    ExtractedDocument, ModelOption, SidecarSseError,
};
use crate::features::chat::actions::{ChatActions, StreamItem};
use crate::features::chat::activity::{ActivityAction, ActivityEvent};
use crate::features::chat::events::parse_session_event;
use crate::features::chat::presentation;
use crate::features::chat::session::{ChatSession, SessionEffect, SessionEvent, StopReason};
use crate::features::chat::turn::{self, TurnOpenState};
use crate::platform::assets::provider_svg_bytes;
use crate::platform::browser::{ExternalUrlOpener, OsExternalUrlOpener};
use crate::platform::host::HostRuntime;
use crate::transport::TransportError;

pub struct OpenProviders;
impl gpui_kit::EventEmitter<OpenProviders> for ChatView {}

/// Emitted when the run stream asks the host to confirm a tool action.
pub struct ApprovalPrompt;
impl gpui_kit::EventEmitter<ApprovalPrompt> for ChatView {}

/// Emitted when a pending approval disappears without a user decision (the run
/// finished, failed or was cancelled).
pub struct ApprovalResolved;
impl gpui_kit::EventEmitter<ApprovalResolved> for ChatView {}

/// Provider/model the composer targets. Set from the model picker or Settings;
/// a send with no target is refused rather than sent blind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatTarget {
    pub connection_id: String,
    pub provider_id: String,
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
            provider_id: String::new(),
            provider_name,
            model: model.into(),
        }
    }

    /// Sets the canonical provider identifier used to resolve the local brand icon.
    pub fn with_provider_id(mut self, id: impl Into<String>) -> Self {
        self.provider_id = id.into();
        self
    }

    /// Sets the user-facing provider label displayed in the model picker trigger.
    pub fn with_provider_name(mut self, name: impl Into<String>) -> Self {
        self.provider_name = name.into();
        self
    }

    fn display_label(&self) -> String {
        if self.model.is_empty() {
            return self.provider_name.clone();
        }
        self.model.clone()
    }

    fn accessible_label(&self) -> String {
        format!("{} / {}", self.provider_name, self.model)
    }
}

/// Hidden ceiling so an agent run cannot loop forever without the user's say.
const DEFAULT_MAX_TURNS: u32 = 24;

/// One local document slot in the composer. At most one document rides a turn.
enum DocumentSlot {
    Loading { name: String },
    Ready(ExtractedDocument),
    Failed(String),
}

/// The conversation surface.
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
    /// Which disclosure surfaces (activity groups, tool details, sources,
    /// response details) are open. State only; presentation stays derived.
    open: TurnOpenState,
    /// Cached transcript snapshot. Rebuilt only when the session revision
    /// changes, so frames that do not touch the conversation never clone it.
    snapshot: Option<Arc<Vec<ChatMessage>>>,
    snapshot_revision: u64,
    /// Sender for the active stream, retained so Stop can signal it.
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
    /// Last transport-level or link validation failure, already safe to display.
    transport_error: Option<String>,
    /// Local file waiting to ride the next message, if any.
    document: Option<DocumentSlot>,
    document_task: Option<gpui_kit::Task<()>>,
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
                .placeholder("Ask anything…")
                .auto_grow(2, 6)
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
            open: TurnOpenState::default(),
            snapshot: None,
            snapshot_revision: 0,
            cancel: None,
            transport_error: None,
            document: None,
            document_task: None,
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
                .with_provider_id(option.provider_id.clone())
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
        self.remove_document(cx);
        self.session.reset();
        self.open.clear();
        self.snapshot = None;
        self.transport_error = None;
        self.scroller.update(cx, |state, cx| state.reset(0, cx));
        cx.notify();
    }

    /// Handles `Escape` inside the conversation: closes an open model picker (returning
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
        if !self.session.can_send() || self.document_loading() {
            return;
        }
        let document = self.attached_document().cloned();
        if prompt.trim().is_empty() && document.is_none() {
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
        let Some(request_id) = self.session.begin_send_with_document(
            &prompt,
            document.as_ref(),
            &target.connection_id,
            &target.model,
            now_millis(),
        ) else {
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

        let request = build_request(&target, &history, &prompt, document.as_ref());
        let Some(handle) = actions.start_stream(request) else {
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
        self.document = None;
        cx.notify();
    }

    /// The extracted document ready for the next send, if any.
    pub fn attached_document(&self) -> Option<&ExtractedDocument> {
        match self.document.as_ref() {
            Some(DocumentSlot::Ready(document)) => Some(document),
            _ => None,
        }
    }

    fn document_loading(&self) -> bool {
        matches!(self.document, Some(DocumentSlot::Loading { .. }))
    }

    /// Opens the platform file picker and attaches the chosen file.
    pub fn pick_document(&mut self, cx: &mut Context<Self>) {
        self.transport_error = None;
        if !self.runtime_ready {
            self.transport_error = Some("The sidecar is not running yet.".to_owned());
            cx.notify();
            return;
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(SharedString::from("Attach a file")),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(mut paths))) = receiver.await else {
                return;
            };
            let Some(path) = paths.drain(..).next() else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.attach_document_path(path, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Starts extraction for one user-picked file path. This is the seam the
    /// file picker calls, and the entry tests drive without a dialog.
    pub fn attach_document_path(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        let name = path
            .file_name()
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_else(|| "document.pdf".to_owned());
        let Some(actions) = self.actions.clone() else {
            self.document = Some(DocumentSlot::Failed(
                "The sidecar is not running yet.".to_owned(),
            ));
            cx.notify();
            return;
        };
        self.transport_error = None;
        self.document = Some(DocumentSlot::Loading { name });
        let receiver = actions.extract_document(path.to_string_lossy().into_owned());
        self.document_task = Some(cx.spawn(async move |this, cx| {
            let outcome = receiver.await;
            let _ = this.update(cx, |this, cx| {
                this.document = Some(match outcome {
                    Ok(Ok(document)) => DocumentSlot::Ready(document),
                    Ok(Err(error)) => DocumentSlot::Failed(describe_document_error(&error)),
                    Err(_) => DocumentSlot::Failed("Reading the file was interrupted.".to_owned()),
                });
                cx.notify();
            });
        }));
        cx.notify();
    }

    /// Drops the pending document or its error.
    pub fn remove_document(&mut self, cx: &mut Context<Self>) {
        self.document_task = None;
        self.document = None;
        cx.notify();
    }

    /// Applies streamed events to the session until the stream ends.
    fn drain(
        &mut self,
        mut events: tokio::sync::mpsc::UnboundedReceiver<StreamItem>,
        request_id: String,
        cx: &mut Context<Self>,
    ) {
        let animate = !cx.reduce_motion();
        cx.spawn(async move |this, cx| {
            let frame = std::time::Duration::from_millis(16);
            let mut displayed = 0;
            while let Some(item) = events.recv().await {
                let event = match item {
                    StreamItem::Event(raw) => {
                        let Some(event) = parse_session_event(&raw) else {
                            continue;
                        };
                        event
                    }
                    StreamItem::Failed(error) => {
                        let _ = this.update(cx, |this, cx| {
                            this.fail_stream(&request_id, &error, cx);
                            cx.notify();
                        });
                        return;
                    }
                    StreamItem::Ended => {
                        let _ = this.update(cx, |this, cx| {
                            this.end_stream(&request_id, cx);
                            cx.notify();
                        });
                        return;
                    }
                };
                // Give queued deltas a frame to paint before a buffered reply finishes.
                if animate && let SessionEvent::TextDelta { id, text } = &event {
                    let mut remaining = text.as_str();
                    let step = (text.len() / 24).max(16);
                    while !remaining.is_empty() {
                        let end = remaining.ceil_char_boundary(step.min(remaining.len()));
                        let (part, rest) = remaining.split_at(end);
                        let applied = this.update(cx, |this, cx| {
                            if !this.session.is_active_request(&request_id) {
                                return false;
                            }
                            this.apply_session_event(
                                &request_id,
                                SessionEvent::TextDelta {
                                    id: id.clone(),
                                    text: part.to_owned(),
                                },
                                cx,
                            );
                            cx.notify();
                            true
                        });
                        if !matches!(applied, Ok(true)) {
                            return;
                        }
                        remaining = rest;
                        displayed += part.len();
                        if displayed >= step + events.len() / 4 {
                            cx.background_executor().timer(frame).await;
                            displayed = 0;
                        }
                    }
                    continue;
                }
                let tool_started = matches!(event, SessionEvent::ToolCall { .. });
                if this
                    .update(cx, |this, cx| {
                        this.apply_session_event(&request_id, event, cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
                if animate && tool_started {
                    cx.background_executor().timer(frame).await;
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
        let approval_requested = matches!(event, SessionEvent::ApprovalRequested(_));
        let had_approval = self.session.pending_approval().is_some();
        if self.session.apply(request_id, event) == SessionEffect::StreamEnded {
            self.cancel = None;
        }
        if approval_requested {
            cx.emit(ApprovalPrompt);
        } else if had_approval && self.session.pending_approval().is_none() {
            cx.emit(ApprovalResolved);
        }
        self.sync_last_row(cx);
    }

    /// The pending host approval, if the run is waiting for a decision.
    pub fn pending_approval(&self) -> Option<ApprovalRequest> {
        self.session.pending_approval().cloned()
    }

    /// Sends the user's answer for the pending approval and clears the prompt.
    pub fn decide_approval(&mut self, choice: ApprovalChoice, cx: &mut Context<Self>) {
        let Some(request) = self.session.take_pending_approval() else {
            return;
        };
        let Some(actions) = self.actions.clone() else {
            self.transport_error = Some("Approval decisions are unavailable here.".to_owned());
            cx.notify();
            return;
        };
        let receiver = actions.decide_approval(request.approval_id, choice);
        cx.spawn(async move |this, cx| {
            let message = match receiver.await {
                Ok(Ok(_)) => None,
                Ok(Err(error)) => Some(describe_transport_error(&error)),
                Err(_) => Some("The approval request was cancelled before it finished.".to_owned()),
            };
            if let Some(message) = message {
                let _ = this.update(cx, |this, cx| {
                    this.transport_error = Some(message);
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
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

    /// Stops the active request and cancels the server run.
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

    fn remeasure_transcript(&mut self, cx: &mut Context<Self>) {
        let count = self.session.messages().len();
        if count == 0 {
            return;
        }
        self.scroller.update(cx, |state, cx| {
            if state.item_count() == count {
                let _ = state.remeasure_items(0..count, cx);
            }
        });
        cx.notify();
    }

    /// Applies a disclosure toggle or link open reported by a turn surface.
    fn on_activity_event(&mut self, event: ActivityEvent, cx: &mut Context<Self>) {
        match event {
            ActivityEvent::SetGroup { key, open } => {
                self.open.groups.insert(key, open);
                self.remeasure_transcript(cx);
            }
            ActivityEvent::ToggleTool(key) => {
                if !self.open.tools.remove(&key) {
                    self.open.tools.insert(key);
                }
                self.remeasure_transcript(cx);
            }
            ActivityEvent::ToggleReasoning(key) => {
                if !self.open.reasoning.remove(&key) {
                    self.open.reasoning.insert(key);
                }
                self.remeasure_transcript(cx);
            }
            ActivityEvent::ToggleSources(message_id) => {
                if !self.open.sources.remove(&message_id) {
                    self.open.sources.insert(message_id);
                }
                self.remeasure_transcript(cx);
            }
            ActivityEvent::ToggleDetails(message_id) => {
                if !self.open.details.remove(&message_id) {
                    self.open.details.insert(message_id);
                }
                self.remeasure_transcript(cx);
            }
            ActivityEvent::OpenUrl(url) => self.open_external_link(&url, cx),
        }
    }

    fn open_external_link(&mut self, url: &str, cx: &mut Context<Self>) {
        if let Err(error) = self.url_opener.open_validated(url) {
            self.transport_error = Some(error.message);
            cx.notify();
        }
    }

    /// Rebuilds the transcript snapshot only when the session changed.
    fn transcript_snapshot(&mut self) -> Arc<Vec<ChatMessage>> {
        let revision = self.session.revision();
        if self.snapshot_revision == revision
            && let Some(snapshot) = &self.snapshot
        {
            return snapshot.clone();
        }
        let snapshot = Arc::new(self.session.messages().to_vec());
        self.snapshot = Some(snapshot.clone());
        self.snapshot_revision = revision;
        snapshot
    }

    /// Live state of the response still in flight, if any.
    fn live_status(&self) -> Option<String> {
        let last = self.session.messages().last()?;
        if last.role != ChatRole::Assistant {
            return None;
        }
        presentation::live_status(last)
    }
}

impl ChatView {
    fn render_model_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let streaming = self.session.is_streaming();
        let has_models = !self.available_models.is_empty();
        let disabled = streaming || !has_models || !self.runtime_ready;

        let trigger_label = self
            .target
            .as_ref()
            .map(ChatTarget::display_label)
            .unwrap_or_else(|| "Select model".to_owned());
        let trigger_a11y = self
            .target
            .as_ref()
            .map(ChatTarget::accessible_label)
            .unwrap_or_else(|| "Select model".to_owned());
        let provider_icon = self
            .target
            .as_ref()
            .map(|target| target.provider_id.as_str())
            .and_then(provider_svg_bytes);

        let trigger_content = h_flex()
            .min_w_0()
            .gap_1p5()
            .items_center()
            .child(match provider_icon {
                Some(bytes) => Icon::default()
                    .data(bytes)
                    .small()
                    .text_color(cx.theme().foreground),
                None => Icon::new(gpui_kit::assets::IconName::Sparkles)
                    .small()
                    .text_color(cx.theme().muted_foreground),
            })
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if self.target.is_some() {
                        cx.theme().foreground
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(trigger_label),
            )
            .child(
                Icon::new(IconName::ChevronDown)
                    .small()
                    .text_color(cx.theme().muted_foreground),
            );

        let trigger = Button::new("model-picker")
            .ghost()
            .small()
            .rounded_full()
            .selected(self.picker_open)
            .disabled(disabled)
            .accessibility_label(trigger_a11y)
            .track_focus(&self.picker_trigger_focus)
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.remember_picker_press()))
            .on_click(cx.listener(|this, event, window, cx| {
                this.on_picker_trigger_clicked(event, window, cx)
            }))
            .child(trigger_content);

        if disabled {
            return trigger.into_any_element();
        }

        let query = self.picker_query.read(cx).value();
        let filtered = self.filtered_models(query.as_ref());
        let selected_target = self.target.clone();
        let picker_query = self.picker_query.clone();
        let chat_entity = cx.entity().downgrade();

        Popover::new("model-picker-popover")
            .anchor(Anchor::BottomLeft)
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
        let loading = self.document_loading();
        let can_send = self.target.is_some() && self.runtime_ready && !loading;
        let focused = self.composer_focus_handle(cx).is_focused(window);

        let toolbar = h_flex()
            .w_full()
            .flex_wrap()
            .gap_2()
            .px_3()
            .pb_3()
            .pt_1()
            .items_center()
            .justify_between()
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .items_center()
                    .min_w_0()
                    .child(
                        Button::new("attach-document")
                            .icon(gpui_kit::assets::IconName::Paperclip)
                            .label("Attach")
                            .tooltip("Attach PDF, text, Markdown, CSV, or JSON")
                            .accessibility_label("Attach file")
                            .ghost()
                            .small()
                            .disabled(!self.runtime_ready || loading || streaming)
                            .on_click(cx.listener(|this, _, _, cx| this.pick_document(cx))),
                    )
                    .child(self.render_model_picker(cx)),
            )
            .when(streaming, |this| {
                this.child(
                    Button::new("stop")
                        .icon(IconName::Square)
                        .tooltip("Stop")
                        .accessibility_label("Stop")
                        .outline()
                        .rounded_full()
                        .on_click(cx.listener(|this, _, _, cx| this.stop(StopReason::User, cx))),
                )
            })
            .when(!streaming, |this| {
                this.child(
                    h_flex().gap_2().items_center().child(
                        Button::new("send")
                            .icon(IconName::ArrowUp)
                            .tooltip("Send message")
                            .accessibility_label("Send")
                            .primary()
                            .rounded_full()
                            .disabled(!can_send)
                            .on_click(cx.listener(|this, _, window, cx| {
                                let text = this.composer.read(cx).value();
                                this.send(text, window, cx);
                            })),
                    ),
                )
            });

        let theme = cx.theme();
        v_flex()
            .id("composer")
            .test_support()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(if focused { theme.ring } else { theme.border })
            .bg(theme.muted.opacity(0.5))
            .when(self.document.is_some(), |this| {
                this.child(self.render_document_chip(cx))
            })
            .child(
                div()
                    .id("chat-input")
                    .test_support()
                    .w_full()
                    .px_4()
                    .pt_3()
                    .pb_1()
                    .child(
                        Textarea::new(&self.composer)
                            .appearance(false)
                            .accessibility_id("chat-input")
                            .aria_label("Message"),
                    ),
            )
            .child(toolbar)
    }

    fn render_document_chip(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (icon, label, detail, status) = match self.document.as_ref() {
            None => return div().into_any_element(),
            Some(DocumentSlot::Loading { name }) => (
                gpui_kit::assets::IconName::FileText,
                format!("Reading {name}"),
                None,
                AttachmentStatus::Processing,
            ),
            Some(DocumentSlot::Failed(message)) => (
                gpui_kit::assets::IconName::CircleAlert,
                "File not attached".to_owned(),
                Some(message.clone()),
                AttachmentStatus::Failed,
            ),
            Some(DocumentSlot::Ready(document)) => {
                let pages = match document.pages {
                    0 => format!("{} characters", document.characters),
                    1 => "1 page".to_owned(),
                    count => format!("{count} pages"),
                };
                let mut detail = pages;
                if document.ocr_used {
                    detail.push_str(" · OCR");
                }
                if document.truncated {
                    detail.push_str(" · first part only");
                }
                (
                    gpui_kit::assets::IconName::FileText,
                    document.name.clone(),
                    Some(detail),
                    AttachmentStatus::Complete,
                )
            }
        };
        let accessible = match &detail {
            Some(detail) => format!("{label}, {detail}"),
            None => label.clone(),
        };
        let mut content = AttachmentContent::new().title(AttachmentTitle::new(label));
        if let Some(detail) = detail {
            content = content.description(AttachmentDescription::new(detail));
        }
        let card = Attachment::new()
            .id("composer-attachment-card")
            .status(status)
            .media(
                AttachmentMedia::new().child(Icon::new(icon).small().text_color(
                    if status.is_failed() {
                        theme.danger
                    } else {
                        theme.muted_foreground
                    },
                )),
            )
            .content(content)
            .actions(
                AttachmentActions::new().child(
                    Button::new("remove-document")
                        .icon(gpui_kit::assets::IconName::X)
                        .tooltip("Remove attachment")
                        .accessibility_label("Remove attachment")
                        .ghost()
                        .rounded_full()
                        .on_click(cx.listener(|this, _, _, cx| this.remove_document(cx))),
                ),
            );
        div()
            .id("composer-attachment")
            .test_support()
            .role(gpui_kit::Role::Status)
            .aria_label(accessible)
            .mx_3()
            .mt_3()
            .min_w_0()
            .child(card)
            .into_any_element()
    }

    fn render_welcome(&self, roomy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let setup = self.available_models.is_empty() && self.target.is_none();
        let muted = cx.theme().muted_foreground;

        let mut header = EmptyHeader::new()
            .media(
                EmptyMedia::new()
                    .with_variant(gpui_kit::component::empty::EmptyMediaVariant::Icon)
                    .child(
                        gpui_kit::img("brand/openagent-mark.svg")
                            .size_10()
                            .flex_shrink_0(),
                    ),
            )
            .title(
                EmptyTitle::new()
                    .text_2xl()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(cx.theme().foreground)
                    .child("What should we work on?"),
            );
        if roomy {
            header = header.description(
                EmptyDescription::new()
                    .child("Ask a question, research a topic, or attach a file."),
            );
        }

        let mut content_column = EmptyContent::new().items_center().gap_3();
        if setup {
            content_column = content_column.child(
                Button::new("setup-provider")
                    .icon(IconName::Plus)
                    .label("Connect a provider")
                    .outline()
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(OpenProviders))),
            );
        }
        if !setup && self.target.is_none() {
            content_column = content_column.child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child("Choose a model to start a conversation."),
            );
        }

        h_flex().w_full().justify_center().px_5().pb_8().child(
            div()
                .id("transcript-empty")
                .test_support()
                .w_full()
                .max_w(rems(turn::COLUMN_MAX_WIDTH_REMS))
                .child(
                    Empty::new()
                        .border_0()
                        .p_0()
                        .header(header)
                        .content(content_column),
                ),
        )
    }

    fn render_transcript(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let messages = self.transcript_snapshot();
        let open = self.open.clone();
        let weak_view = cx.entity().downgrade();
        let action: ActivityAction = Arc::new(move |event, window, cx| {
            let _ = weak_view.update(cx, |this, cx| this.on_activity_event(event, cx));
            let _ = window;
        });
        let fade = cx.theme().background;
        div()
            .id("transcript")
            .role(gpui_kit::Role::List)
            .aria_label("Conversation")
            .test_support()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(
                MessageScroller::new(
                    "transcript-scroller",
                    self.scroller.clone(),
                    move |index, window, cx| {
                        let Some(message) = messages.get(index) else {
                            return div().into_any_element();
                        };
                        turn::render_row(message, &open, &action, window, cx)
                    },
                )
                .with_bottom_fade(fade),
            )
            .into_any_element()
    }

    fn render_live_status(&self, label: String, cx: &gpui_kit::App) -> impl IntoElement {
        div()
            .id("chat-status")
            .role(gpui_kit::Role::Status)
            .test_support()
            .aria_label(label.clone())
            .w_full()
            .min_w_0()
            .child(
                Marker::new()
                    .loading(!cx.reduce_motion())
                    .with_loading_style(MarkerLoadingStyle::Spinner)
                    .content(MarkerContent::new().text(label)),
            )
    }

    fn render_transport_error(&self, error: String, cx: &gpui_kit::App) -> impl IntoElement {
        let _ = cx;
        div()
            .id("chat-error")
            .test_support()
            .role(gpui_kit::Role::Status)
            .aria_label(error.clone())
            .w_full()
            .min_w_0()
            .child(Alert::error("chat-error-alert", error))
    }

    fn render_dock(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let compact = window.viewport_size().width < window.rem_size() * 44.;
        let muted = cx.theme().muted_foreground;
        v_flex()
            .id("composer-dock")
            .w_full()
            .flex_shrink_0()
            .items_center()
            .px(if compact {
                gpui_kit::rems(0.75).to_pixels(window.rem_size())
            } else {
                gpui_kit::rems(1.25).to_pixels(window.rem_size())
            })
            .pt_2()
            .pb_4()
            .child(
                v_flex()
                    .w_full()
                    .max_w(rems(turn::COLUMN_MAX_WIDTH_REMS))
                    .min_w_0()
                    .gap_2()
                    .when_some(self.live_status(), |column, label| {
                        column.child(self.render_live_status(label, cx))
                    })
                    .when_some(self.transport_error.clone(), |column, error| {
                        column.child(self.render_transport_error(error, cx))
                    })
                    .child(self.render_composer(window, cx))
                    .when(self.session.messages().is_empty(), |column| {
                        column.child(
                            h_flex().w_full().justify_center().child(
                                div()
                                    .text_xs()
                                    .text_color(muted)
                                    .child("Enter to send   ·   Shift+Enter for a new line"),
                            ),
                        )
                    }),
            )
    }
}

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let empty = self.session.messages().is_empty();
        let roomy = window.viewport_size().height >= window.rem_size() * 28.;
        let body = if empty {
            self.render_welcome(roomy, cx).into_any_element()
        } else {
            self.render_transcript(cx)
        };
        let dock = self.render_dock(window, cx).into_any_element();
        v_flex()
            .id("chat-section")
            .test_support()
            .size_full()
            .items_center()
            .bg(cx.theme().background)
            .child(
                v_flex()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .justify_center()
                    .child(body),
            )
            .child(dock)
    }
}

/// Builds the agent run request.
///
/// Sends `prompt` on the first turn and `messages` once history exists, with the
/// agent turn ceiling always applied.
fn build_request(
    target: &ChatTarget,
    history: &[ChatHistoryMessage],
    prompt: &str,
    document: Option<&ExtractedDocument>,
) -> ChatStreamRequest {
    let typed = prompt.trim();
    let content = match document {
        None => typed.to_owned(),
        Some(document) if typed.is_empty() => document.model_block(),
        Some(document) => format!(
            "{typed}

{}",
            document.model_block()
        ),
    };
    let user_turn = ChatHistoryMessage {
        role: ChatRole::User,
        content,
    };

    let mut request = ChatStreamRequest {
        connection_id: target.connection_id.clone(),
        model: target.model.clone(),
        system: None,
        prompt: None,
        messages: None,
        max_turns: Some(DEFAULT_MAX_TURNS),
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

    request
}

/// Renders a document-extraction failure. A 4xx from the sidecar already
/// carries a person-readable reason (missing profile, encrypted PDF, no text),
/// so the machine code prefix is stripped and the reason is shown instead of a
/// generic HTTP status line.
fn describe_document_error(error: &TransportError) -> String {
    use crate::transport::TransportErrorCode;
    let is_client_error = error
        .status
        .is_some_and(|status| (400..500).contains(&status));
    if error.code == TransportErrorCode::Http && is_client_error {
        if let Some((prefix, detail)) = error.message.split_once(": ")
            && !prefix.is_empty()
            && prefix
                .chars()
                .all(|character| character.is_ascii_uppercase() || character == '_')
            && !detail.trim().is_empty()
        {
            return detail.trim().to_owned();
        }
        return error.message.clone();
    }
    describe_transport_error(error)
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

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}
