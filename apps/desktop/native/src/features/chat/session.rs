//! Conversation session state machine.
//!
//! One `ChatSession` owns the transcript, the active request, the active agent
//! run id, and the streaming status. It is deliberately pure: the view feeds it
//! parsed stream events and acts on the returned [`SessionEffect`], so the
//! duplicate-submit, rapid-stop, stale-event, and cancellation rules are tested
//! without a window. Every turn runs through the agent lifecycle.

use crate::contracts::{
    AgentReasoningEntry, AgentRunMetadata, AgentRunStatus, AgentRunTerminalStatus,
    AgentToolCallEntry, ApprovalRequest, ChatMessage, ChatRole, ExtractedDocument, FinishDetail,
    SidecarSseError, TokenUsage, ToolCallStatus,
};

/// Whether a request is currently streaming.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SessionStatus {
    #[default]
    Idle,
    Streaming,
}

/// Why a run was stopped. Kept so the transcript can explain itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    User,
    Restart,
}

impl StopReason {
    fn message(self) -> &'static str {
        match self {
            StopReason::User => "Cancelled",
            StopReason::Restart => "Interrupted by runtime restart",
        }
    }
}

/// A parsed event from the agent SSE stream.
///
/// Parsing lives with the stream that produced it; the session only reacts to
/// the typed form, so it never sees raw JSON.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionEvent {
    TextDelta {
        id: String,
        text: String,
    },
    ReasoningStart {
        id: String,
        turn: Option<u32>,
    },
    ReasoningDelta {
        id: String,
        turn: Option<u32>,
        text: String,
    },
    ReasoningEnd {
        id: String,
        turn: Option<u32>,
    },
    ToolCallStart {
        id: String,
        name: String,
        turn: Option<u32>,
    },
    Finish {
        finish: Option<FinishDetail>,
        usage: Option<TokenUsage>,
    },
    Error(SidecarSseError),
    RunStart {
        run_id: String,
        max_turns: Option<u32>,
        max_duration_ms: Option<u32>,
        started_at: Option<u64>,
    },
    TurnStart {
        turn: u32,
        run_id: Option<String>,
    },
    ToolCall {
        id: String,
        name: String,
        turn: Option<u32>,
        input: Option<serde_json::Value>,
        provider_executed: Option<bool>,
    },
    ToolResult {
        id: String,
        name: String,
        turn: Option<u32>,
        output: Option<serde_json::Value>,
        is_error: Option<bool>,
    },
    TurnFinish {
        turn: Option<u32>,
        usage: Option<TokenUsage>,
    },
    RunFinish {
        run_id: Option<String>,
        status: AgentRunTerminalStatus,
        turns: Option<u32>,
        duration_ms: Option<u64>,
        finish: Option<FinishDetail>,
        usage: Option<TokenUsage>,
        error: Option<SidecarSseError>,
    },
    /// The host is waiting for the user to approve one tool action.
    ApprovalRequested(ApprovalRequest),
}

/// What the view must do after applying an event.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SessionEffect {
    #[default]
    None,
    /// The stream ended; nothing else to do.
    StreamEnded,
    /// The run finished or failed and the server should be told to cancel
    /// only if it is still alive; terminal runs are already done.
    CancelRun { run_id: String },
}

/// One conversation: transcript, active request, and streaming status.
///
/// The session owns the request identity. A stream event is applied only when
/// its request is still the active one, so a late event from a stopped or
/// superseded run can never mutate the transcript.
pub struct ChatSession {
    messages: Vec<ChatMessage>,
    status: SessionStatus,
    /// Identity of the in-flight assistant message, if any.
    active_request: Option<String>,
    /// Server run id of the in-flight agent run, if any.
    active_run_id: Option<String>,
    /// Whether the current agent turn has already received non-empty text.
    turn_text_started: bool,
    /// Whether any prior agent turn in the active message emitted text.
    has_any_text: bool,
    /// Usage from the latest finished request.
    usage: Option<TokenUsage>,
    /// Pending host approval the user must answer, if any.
    pending_approval: Option<ApprovalRequest>,
    /// Model-facing document text keyed by the user message that attached it,
    /// so follow-up turns keep the document in history without re-showing it.
    document_bodies: Vec<(String, String)>,
    /// Monotonic id source; message identity is never positional.
    next_id: u64,
    /// Bumped on every transcript mutation so a view can cache a snapshot and
    /// rebuild it only when the conversation actually changed.
    revision: u64,
}

impl Default for ChatSession {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatSession {
    pub fn new() -> Self {
        Self {
            messages: Vec::new(),
            status: SessionStatus::Idle,
            active_request: None,
            active_run_id: None,
            turn_text_started: false,
            has_any_text: false,
            usage: None,
            pending_approval: None,
            document_bodies: Vec::new(),
            next_id: 0,
            revision: 0,
        }
    }

    /// Monotonic counter of transcript changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn messages(&self) -> &[ChatMessage] {
        &self.messages
    }

    pub fn status(&self) -> SessionStatus {
        self.status
    }

    pub fn usage(&self) -> Option<&TokenUsage> {
        self.usage.as_ref()
    }

    pub fn active_run_id(&self) -> Option<&str> {
        self.active_run_id.as_deref()
    }

    /// The pending host approval, if the run is waiting for a decision.
    pub fn pending_approval(&self) -> Option<&ApprovalRequest> {
        self.pending_approval.as_ref()
    }

    /// Removes and returns the pending approval once the user has answered.
    pub fn take_pending_approval(&mut self) -> Option<ApprovalRequest> {
        self.pending_approval.take()
    }

    /// True when `request_id` is still the in-flight request.
    pub fn is_active_request(&self, request_id: &str) -> bool {
        self.active_request.as_deref() == Some(request_id)
    }

    /// True while a request is in flight; send is refused.
    pub fn is_streaming(&self) -> bool {
        self.status == SessionStatus::Streaming
    }

    /// Clears the transcript and any active request.
    pub fn reset(&mut self) {
        self.messages.clear();
        self.status = SessionStatus::Idle;
        self.active_request = None;
        self.active_run_id = None;
        self.pending_approval = None;
        self.usage = None;
        self.revision += 1;
    }

    /// Appends a user message and a streaming assistant placeholder, and marks
    /// the session streaming.
    ///
    /// Returns the assistant message id, which the caller uses as the request
    /// key for [`Self::apply`]. A second call while streaming returns `None`:
    /// duplicate submits never create a second request.
    pub fn begin_send(
        &mut self,
        prompt: &str,
        provider_id: &str,
        model_id: &str,
        started_at: u64,
    ) -> Option<String> {
        self.begin_send_with_document(prompt, None, provider_id, model_id, started_at)
    }

    /// Starts one turn, optionally with a local document the user attached.
    ///
    /// The transcript keeps the typed prompt and a chip summary; the model gets
    /// the prompt followed by the document block, and later turns reuse the
    /// stored block so follow-up questions still see the document.
    pub fn begin_send_with_document(
        &mut self,
        prompt: &str,
        document: Option<&ExtractedDocument>,
        provider_id: &str,
        model_id: &str,
        started_at: u64,
    ) -> Option<String> {
        let prompt = prompt.trim();
        if self.is_streaming() || (prompt.is_empty() && document.is_none()) {
            return None;
        }

        self.next_id += 1;
        let user_id = format!("msg-{}", self.next_id);
        self.next_id += 1;
        let request_id = format!("req-{}", self.next_id);
        let metadata = crate::contracts::AssistantMessageMetadata {
            provider_id: provider_id.to_owned(),
            model_id: model_id.to_owned(),
            request_id: request_id.clone(),
            started_at,
        };
        let mut user_message = ChatMessage::user(user_id, prompt);
        if let Some(document) = document {
            user_message.attachments.push(document.attachment());
            self.document_bodies
                .push((user_message.id.clone(), document.model_block()));
        }
        self.messages.push(user_message);
        self.messages.push(ChatMessage::assistant_streaming(
            request_id.clone(),
            metadata,
            Some(AgentRunMetadata::starting()),
        ));
        self.status = SessionStatus::Streaming;
        self.active_request = Some(request_id.clone());
        self.active_run_id = None;
        self.pending_approval = None;
        self.turn_text_started = false;
        self.has_any_text = false;
        self.usage = None;
        self.revision += 1;
        Some(request_id)
    }

    /// Index of the active assistant message, if it still exists.
    fn active_index(&self, request_id: &str) -> Option<usize> {
        self.messages
            .iter()
            .position(|message| message.id == request_id && message.role == ChatRole::Assistant)
    }

    /// True when a send is possible right now.
    pub fn can_send(&self) -> bool {
        !self.is_streaming()
    }

    /// Builds the history payload from completed messages, excluding the
    /// streaming placeholder, so a turn is never sent twice.
    pub fn history(&self) -> Vec<crate::contracts::ChatHistoryMessage> {
        self.messages
            .iter()
            .filter(|message| {
                !message.is_streaming
                    && (!message.content.trim().is_empty() || !message.attachments.is_empty())
            })
            .map(|message| crate::contracts::ChatHistoryMessage {
                role: message.role,
                content: self.model_content(message),
            })
            .collect()
    }

    /// Transcript text plus any attached document block for the model.
    fn model_content(&self, message: &ChatMessage) -> String {
        let body = self
            .document_bodies
            .iter()
            .find(|(id, _)| id == &message.id)
            .map(|(_, body)| body.as_str());
        match body {
            None => message.content.clone(),
            Some(body) if message.content.trim().is_empty() => body.to_owned(),
            Some(body) => format!(
                "{}

{body}",
                message.content
            ),
        }
    }
}

impl ChatSession {
    /// Applies one stream event for `request_id`.
    ///
    /// Events for any request other than the active one are dropped, which is
    /// what keeps a late event from an earlier run out of the next message.
    pub fn apply(&mut self, request_id: &str, event: SessionEvent) -> SessionEffect {
        if self.active_request.as_deref() != Some(request_id) {
            return SessionEffect::None;
        }
        let Some(index) = self.active_index(request_id) else {
            return SessionEffect::None;
        };
        self.revision += 1;

        match event {
            SessionEvent::TextDelta { text, .. } => self.apply_text(index, &text),
            SessionEvent::ReasoningStart { id, turn } => {
                self.apply_reasoning_start(index, id, turn)
            }
            SessionEvent::ReasoningDelta { id, turn, text } => {
                self.apply_reasoning_delta(index, id, turn, &text)
            }
            SessionEvent::ReasoningEnd { id, turn } => self.apply_reasoning_end(index, id, turn),
            SessionEvent::Finish { usage, .. } => self.apply_finish(index, usage),
            SessionEvent::Error(error) => self.apply_error(index, error),
            SessionEvent::RunStart {
                run_id,
                max_turns,
                max_duration_ms,
                started_at,
            } => self.apply_run_start(index, run_id, max_turns, max_duration_ms, started_at),
            SessionEvent::TurnStart { turn, run_id } => self.apply_turn_start(index, turn, run_id),
            SessionEvent::ToolCallStart { id, name, turn } => {
                self.apply_tool_call_start(index, id, name, turn)
            }
            SessionEvent::ToolCall {
                id,
                name,
                turn,
                input,
                provider_executed,
            } => self.apply_tool_call(index, id, name, turn, input, provider_executed),
            SessionEvent::ToolResult {
                id,
                name,
                turn,
                output,
                is_error,
            } => self.apply_tool_result(index, id, name, turn, output, is_error),
            SessionEvent::TurnFinish { turn, usage } => self.apply_turn_finish(index, turn, usage),
            SessionEvent::ApprovalRequested(request) => {
                self.pending_approval = Some(request);
                SessionEffect::None
            }
            SessionEvent::RunFinish {
                run_id,
                status,
                turns,
                duration_ms,
                finish,
                usage,
                error,
            } => self.apply_run_finish(
                index,
                RunFinishFields {
                    run_id,
                    status,
                    turns,
                    duration_ms,
                    finish,
                    usage,
                    error,
                },
            ),
        }
    }
}

/// The fields of a `run-finish` event, grouped so the handler stays readable.
struct RunFinishFields {
    run_id: Option<String>,
    status: AgentRunTerminalStatus,
    turns: Option<u32>,
    duration_ms: Option<u64>,
    finish: Option<FinishDetail>,
    usage: Option<TokenUsage>,
    error: Option<SidecarSseError>,
}

impl ChatSession {
    fn apply_text(&mut self, index: usize, text: &str) -> SessionEffect {
        if text.is_empty() {
            return SessionEffect::None;
        }
        let insert_break = !self.turn_text_started && self.has_any_text;
        self.turn_text_started = true;
        self.has_any_text = true;
        let message = &mut self.messages[index];
        if insert_break {
            let separator = turn_text_separator(&message.content);
            message.content.push_str(separator);
        }
        message.content.push_str(text);
        SessionEffect::None
    }

    fn apply_finish(&mut self, index: usize, usage: Option<TokenUsage>) -> SessionEffect {
        self.usage = usage.clone();
        let message = &mut self.messages[index];
        message.usage = usage;
        message.is_streaming = false;
        finalize_reasoning(&mut message.reasoning_steps);
        self.finish_stream();
        SessionEffect::StreamEnded
    }

    fn apply_error(&mut self, index: usize, error: SidecarSseError) -> SessionEffect {
        let message = &mut self.messages[index];
        message.error = Some(error);
        message.is_streaming = false;
        if let Some(run) = message.agent_run.take() {
            message.agent_run = Some(run.mark_errored());
        }
        finalize_tools(&mut message.tool_calls, "Stream failed");
        finalize_reasoning(&mut message.reasoning_steps);
        self.finish_stream();
        SessionEffect::StreamEnded
    }

    fn apply_run_start(
        &mut self,
        index: usize,
        run_id: String,
        max_turns: Option<u32>,
        max_duration_ms: Option<u32>,
        started_at: Option<u64>,
    ) -> SessionEffect {
        self.active_run_id = Some(run_id.clone());
        let message = &mut self.messages[index];
        let run = message
            .agent_run
            .get_or_insert_with(AgentRunMetadata::starting);
        run.run_id = Some(run_id);
        run.status = AgentRunStatus::RunningModel;
        run.max_turns = max_turns;
        run.max_duration_ms = max_duration_ms;
        run.started_at = started_at;
        SessionEffect::None
    }

    fn apply_turn_start(
        &mut self,
        index: usize,
        turn: u32,
        run_id: Option<String>,
    ) -> SessionEffect {
        self.turn_text_started = false;
        let message = &mut self.messages[index];
        let run = message
            .agent_run
            .get_or_insert_with(AgentRunMetadata::starting);
        if let Some(run_id) = run_id {
            run.run_id = Some(run_id);
        }
        run.status = AgentRunStatus::RunningModel;
        run.turn = turn;
        SessionEffect::None
    }

    fn apply_turn_finish(
        &mut self,
        index: usize,
        turn: Option<u32>,
        _usage: Option<TokenUsage>,
    ) -> SessionEffect {
        let message = &mut self.messages[index];
        if let (Some(run), Some(turn)) = (message.agent_run.as_mut(), turn) {
            run.turn = turn;
        }
        finalize_reasoning(&mut message.reasoning_steps);
        SessionEffect::None
    }

    fn apply_reasoning_start(
        &mut self,
        index: usize,
        id: String,
        turn: Option<u32>,
    ) -> SessionEffect {
        let message = &mut self.messages[index];
        let resolved_turn = turn.unwrap_or_else(|| current_turn(message));
        let already_exists = message
            .reasoning_steps
            .iter()
            .any(|step| step.id == id && step.turn == resolved_turn);
        if !already_exists {
            message.reasoning_steps.push(AgentReasoningEntry {
                id,
                turn: resolved_turn,
                text: String::new(),
                is_complete: false,
                started_at: now_millis(),
                finished_at: None,
                text_offset: message.content.len(),
            });
        }
        SessionEffect::None
    }

    fn apply_reasoning_delta(
        &mut self,
        index: usize,
        id: String,
        turn: Option<u32>,
        text: &str,
    ) -> SessionEffect {
        if text.is_empty() {
            return SessionEffect::None;
        }
        let message = &mut self.messages[index];
        let resolved_turn = turn.unwrap_or_else(|| current_turn(message));
        match message
            .reasoning_steps
            .iter_mut()
            .find(|step| step.id == id && step.turn == resolved_turn)
        {
            Some(existing) => existing.text.push_str(text),
            None => message.reasoning_steps.push(AgentReasoningEntry {
                id,
                turn: resolved_turn,
                text: text.to_owned(),
                is_complete: false,
                started_at: now_millis(),
                finished_at: None,
                text_offset: message.content.len(),
            }),
        }
        SessionEffect::None
    }

    fn apply_reasoning_end(
        &mut self,
        index: usize,
        id: String,
        turn: Option<u32>,
    ) -> SessionEffect {
        let message = &mut self.messages[index];
        let current = current_turn(message);
        let finished_at = now_millis();
        let matched = match turn {
            Some(turn) => message
                .reasoning_steps
                .iter_mut()
                .find(|step| step.id == id && step.turn == turn),
            None => message
                .reasoning_steps
                .iter_mut()
                .rev()
                .find(|step| step.id == id && (!step.is_complete || step.turn == current)),
        };
        if let Some(step) = matched {
            step.is_complete = true;
            if step.finished_at.is_none() {
                step.finished_at = Some(finished_at);
            }
        }
        SessionEffect::None
    }
}

impl ChatSession {
    fn apply_tool_call_start(
        &mut self,
        index: usize,
        id: String,
        name: String,
        turn: Option<u32>,
    ) -> SessionEffect {
        let message = &mut self.messages[index];
        let resolved_turn = turn.unwrap_or_else(|| current_turn(message));
        let exists = message
            .tool_calls
            .iter()
            .any(|tool| tool.id == id && tool.turn == resolved_turn);
        if !exists {
            message.tool_calls.push(AgentToolCallEntry {
                id,
                turn: resolved_turn,
                name,
                input: None,
                output: None,
                is_error: None,
                provider_executed: None,
                status: ToolCallStatus::Running,
                started_at: now_millis(),
                finished_at: None,
                text_offset: message.content.len(),
            });
        }
        if let Some(run) = message.agent_run.as_mut() {
            run.status = AgentRunStatus::RunningTools;
            run.turn = run.turn.max(resolved_turn);
        }
        SessionEffect::None
    }

    fn apply_tool_call(
        &mut self,
        index: usize,
        id: String,
        name: String,
        turn: Option<u32>,
        input: Option<serde_json::Value>,
        provider_executed: Option<bool>,
    ) -> SessionEffect {
        let message = &mut self.messages[index];
        let resolved_turn = turn.unwrap_or_else(|| current_turn(message));

        // Preserve `started_at` and `text_offset` when `tool-call-start`
        // already anchored the entry earlier in the stream.
        match message
            .tool_calls
            .iter_mut()
            .find(|tool| tool.id == id && tool.turn == resolved_turn)
        {
            Some(existing) => {
                existing.name = name;
                existing.input = input;
                existing.provider_executed = provider_executed;
            }
            None => message.tool_calls.push(AgentToolCallEntry {
                id,
                turn: resolved_turn,
                name,
                input,
                output: None,
                is_error: None,
                provider_executed,
                status: ToolCallStatus::Running,
                started_at: now_millis(),
                finished_at: None,
                text_offset: message.content.len(),
            }),
        }

        if let Some(run) = message.agent_run.as_mut() {
            run.status = AgentRunStatus::RunningTools;
            run.turn = run.turn.max(resolved_turn);
        }
        SessionEffect::None
    }

    fn apply_tool_result(
        &mut self,
        index: usize,
        id: String,
        name: String,
        turn: Option<u32>,
        output: Option<serde_json::Value>,
        is_error: Option<bool>,
    ) -> SessionEffect {
        let message = &mut self.messages[index];
        let current = current_turn(message);
        let is_error = is_error.unwrap_or(false);
        let status = if is_error {
            ToolCallStatus::Error
        } else {
            ToolCallStatus::Complete
        };
        let finished_at = now_millis();
        let text_offset = message.content.len();

        match find_tool_index(&message.tool_calls, &id, turn, current) {
            Some(match_index) => {
                let tool = &mut message.tool_calls[match_index];
                tool.output = output;
                tool.is_error = is_error.then_some(true);
                tool.status = status;
                tool.finished_at = Some(finished_at);
            }
            None => message.tool_calls.push(AgentToolCallEntry {
                id,
                turn: turn.unwrap_or(current),
                name,
                input: None,
                output,
                is_error: is_error.then_some(true),
                provider_executed: None,
                status,
                started_at: finished_at,
                finished_at: Some(finished_at),
                text_offset,
            }),
        }

        let has_running = message.tool_calls.iter().any(|tool| tool.is_in_flight());
        if let Some(run) = message.agent_run.as_mut() {
            run.status = if has_running {
                AgentRunStatus::RunningTools
            } else {
                AgentRunStatus::RunningModel
            };
        }
        SessionEffect::None
    }

    fn apply_run_finish(&mut self, index: usize, fields: RunFinishFields) -> SessionEffect {
        self.usage = fields.usage.clone();
        let message = &mut self.messages[index];
        message.usage = fields.usage;
        let run_id = fields.run_id.or_else(|| {
            message
                .agent_run
                .as_ref()
                .and_then(|run| run.run_id.clone())
        });
        let run_error = if fields.status == AgentRunTerminalStatus::Error {
            Some(fields.error.unwrap_or_else(|| {
                SidecarSseError {
                    kind: "agent".to_owned(),
                    message: fields
                        .finish
                        .as_ref()
                        .and_then(|finish| finish.detail.clone())
                        .unwrap_or_else(|| "Agent run failed".to_owned()),
                    is_retryable: false,
                    status: None,
                    code: None,
                }
            }))
        } else {
            fields.error
        };
        let tool_reason = run_error
            .as_ref()
            .map(|err| err.message.as_str())
            .unwrap_or_else(|| fields.status.label());

        if let Some(run) = message.agent_run.as_mut() {
            run.run_id = run_id;
            run.status = terminal_to_status(fields.status);
            if let Some(turns) = fields.turns {
                run.turn = turns;
            }
            run.duration_ms = fields.duration_ms;
            run.finish = fields.finish;
        }
        finalize_tools(&mut message.tool_calls, tool_reason);
        finalize_reasoning(&mut message.reasoning_steps);
        if let Some(error) = run_error {
            message.error = Some(error);
        }
        message.is_streaming = false;
        self.finish_stream();
        SessionEffect::StreamEnded
    }

    /// Stops the active request: marks the assistant message, finalizes tools,
    /// and clears the active identities.
    ///
    /// Returns the run id to cancel server-side, if an agent run was active.
    /// Calling it while idle is a no-op returning `None`.
    pub fn stop(&mut self, reason: StopReason) -> Option<String> {
        let request_id = self.active_request.clone()?;
        let run_id = self.active_run_id.clone();

        if let Some(index) = self.active_index(&request_id) {
            let message = &mut self.messages[index];
            message.is_streaming = false;
            if let Some(mut run) = message.agent_run.take() {
                if !run.status.is_terminal() {
                    run.status = AgentRunStatus::Cancelled;
                }
                message.agent_run = Some(run);
            }
            finalize_tools(&mut message.tool_calls, reason.message());
            finalize_reasoning(&mut message.reasoning_steps);
            if reason == StopReason::Restart {
                message.error = Some(SidecarSseError {
                    kind: "restart".to_owned(),
                    message: "Response stopped while the local runtime restarted".to_owned(),
                    is_retryable: true,
                    status: None,
                    code: None,
                });
            }
        }

        self.finish_stream();
        self.revision += 1;
        run_id
    }

    /// Marks the stream over and clears active identities in one place.
    fn finish_stream(&mut self) {
        self.status = SessionStatus::Idle;
        self.active_request = None;
        self.active_run_id = None;
        self.pending_approval = None;
        self.turn_text_started = false;
        self.has_any_text = false;
    }
}

fn terminal_to_status(status: AgentRunTerminalStatus) -> AgentRunStatus {
    match status {
        AgentRunTerminalStatus::Completed => AgentRunStatus::Completed,
        AgentRunTerminalStatus::MaxTurns => AgentRunStatus::MaxTurns,
        AgentRunTerminalStatus::Timeout => AgentRunStatus::Timeout,
        AgentRunTerminalStatus::Cancelled => AgentRunStatus::Cancelled,
        AgentRunTerminalStatus::Error => AgentRunStatus::Error,
    }
}

fn current_turn(message: &ChatMessage) -> u32 {
    match &message.agent_run {
        Some(run) if run.turn > 0 => run.turn,
        _ => 1,
    }
}

/// Finds the tool row a result belongs to.
///
/// A result carries a turn when it can; without one, the running row with the
/// same id is the only safe match, falling back to the most recent row with
/// that id because ids may repeat across turns.
fn find_tool_index(
    tool_calls: &[AgentToolCallEntry],
    id: &str,
    turn: Option<u32>,
    current: u32,
) -> Option<usize> {
    if let Some(turn) = turn {
        return tool_calls
            .iter()
            .position(|tool| tool.id == id && tool.turn == turn);
    }

    tool_calls
        .iter()
        .position(|tool| tool.id == id && tool.is_in_flight())
        .or_else(|| {
            tool_calls
                .iter()
                .enumerate()
                .rev()
                .find(|(_, tool)| tool.id == id && tool.turn == current)
                .map(|(index, _)| index)
        })
}

/// Settles every still-running tool, so a stopped or finished run leaves no
/// spinner behind.
fn finalize_tools(tool_calls: &mut [AgentToolCallEntry], reason: &str) {
    let finished_at = now_millis();
    for tool in tool_calls.iter_mut().filter(|tool| tool.is_in_flight()) {
        tool.status = ToolCallStatus::Error;
        tool.is_error = Some(true);
        if tool.output.is_none() {
            tool.output = Some(serde_json::json!({ "error": reason }));
        }
        tool.finished_at = Some(finished_at);
    }
}

/// Closes any in-flight reasoning segments when a turn, run, or stream settles.
fn finalize_reasoning(steps: &mut [AgentReasoningEntry]) {
    let finished_at = now_millis();
    for step in steps.iter_mut().filter(|step| step.is_in_flight()) {
        step.is_complete = true;
        if step.finished_at.is_none() {
            step.finished_at = Some(finished_at);
        }
    }
}

/// Agent turns are concatenated, so a new turn's text needs a visible break.
fn turn_text_separator(existing: &str) -> &'static str {
    if existing.ends_with("\n\n") {
        ""
    } else if existing.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    }
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}
