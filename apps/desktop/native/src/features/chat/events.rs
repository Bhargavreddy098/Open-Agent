//! Parses raw SSE frames from `/v1/agent/run` into typed
//! [`SessionEvent`]s.
//!
//! The sidecar sends `event: <type>` with a JSON `data:` payload. Parsing is
//! total: an unknown event type or a malformed field is ignored rather than
//! reaching the session as a partial update.

use serde_json::Value;

use crate::contracts::{AgentRunTerminalStatus, FinishDetail, SidecarSseError, TokenUsage};
use crate::features::chat::session::SessionEvent;
use crate::transport::sse::SseEvent;

/// Parses one raw SSE frame, returning `None` for frames the session ignores.
pub fn parse_session_event(event: &SseEvent) -> Option<SessionEvent> {
    let payload: Value = serde_json::from_str(&event.data).unwrap_or(Value::Null);
    let kind = payload
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or(event.event.as_str());

    match kind {
        "text-delta" => Some(SessionEvent::TextDelta {
            id: text_field(&payload, "id").unwrap_or_default(),
            text: text_field(&payload, "text")?,
        }),
        "reasoning-start" => Some(SessionEvent::ReasoningStart {
            id: text_field(&payload, "id").unwrap_or_else(|| "reasoning-0".to_owned()),
            turn: number_field(&payload, "turn").map(|value| value as u32),
        }),
        "reasoning-delta" => Some(SessionEvent::ReasoningDelta {
            id: text_field(&payload, "id").unwrap_or_else(|| "reasoning-0".to_owned()),
            turn: number_field(&payload, "turn").map(|value| value as u32),
            text: text_field(&payload, "text")?,
        }),
        "reasoning-end" => Some(SessionEvent::ReasoningEnd {
            id: text_field(&payload, "id").unwrap_or_else(|| "reasoning-0".to_owned()),
            turn: number_field(&payload, "turn").map(|value| value as u32),
        }),
        "tool-call-start" => Some(SessionEvent::ToolCallStart {
            id: text_field(&payload, "id")?,
            name: text_field(&payload, "name")?,
            turn: number_field(&payload, "turn").map(|value| value as u32),
        }),
        "finish" => Some(SessionEvent::Finish {
            finish: finish_detail(payload.get("finish")),
            usage: token_usage(payload.get("usage")),
        }),
        "error" => Some(SessionEvent::Error(sse_error(&payload))),
        "run-start" => Some(SessionEvent::RunStart {
            run_id: text_field(&payload, "runId")?,
            max_turns: number_field(&payload, "maxTurns").map(|value| value as u32),
            max_duration_ms: number_field(&payload, "maxDurationMs").map(|value| value as u32),
            started_at: number_field(&payload, "startedAt"),
        }),
        "turn-start" => Some(SessionEvent::TurnStart {
            turn: number_field(&payload, "turn")? as u32,
            run_id: text_field(&payload, "runId"),
        }),
        "tool-call" => Some(SessionEvent::ToolCall {
            id: text_field(&payload, "id")?,
            name: text_field(&payload, "name")?,
            turn: number_field(&payload, "turn").map(|value| value as u32),
            input: payload.get("input").cloned(),
            provider_executed: payload.get("providerExecuted").and_then(Value::as_bool),
        }),
        "tool-result" => Some(SessionEvent::ToolResult {
            id: text_field(&payload, "id")?,
            name: text_field(&payload, "name").unwrap_or_else(|| "tool".to_owned()),
            turn: number_field(&payload, "turn").map(|value| value as u32),
            output: payload.get("output").cloned(),
            is_error: payload.get("isError").and_then(Value::as_bool),
        }),
        "turn-finish" => Some(SessionEvent::TurnFinish {
            turn: number_field(&payload, "turn").map(|value| value as u32),
            usage: token_usage(payload.get("usage")),
        }),
        "run-finish" => Some(SessionEvent::RunFinish {
            run_id: text_field(&payload, "runId"),
            status: AgentRunTerminalStatus::parse(
                text_field(&payload, "status").as_deref().unwrap_or("error"),
            ),
            turns: number_field(&payload, "turns").map(|value| value as u32),
            duration_ms: number_field(&payload, "durationMs"),
            finish: finish_detail(payload.get("finish")),
            usage: token_usage(payload.get("usage")),
            error: payload.get("error").map(sse_error),
        }),
        _ => None,
    }
}

fn text_field(payload: &Value, key: &str) -> Option<String> {
    payload.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn number_field(payload: &Value, key: &str) -> Option<u64> {
    payload.get(key).and_then(Value::as_u64)
}

fn token_usage(raw: Option<&Value>) -> Option<TokenUsage> {
    let data = raw?.as_object()?;
    let read = |key: &str| data.get(key).and_then(Value::as_u64);
    let usage = TokenUsage {
        input_tokens: read("inputTokens"),
        output_tokens: read("outputTokens"),
        total_tokens: read("totalTokens"),
    };
    if usage.input_tokens.is_none() && usage.output_tokens.is_none() && usage.total_tokens.is_none()
    {
        return None;
    }
    Some(usage)
}

fn finish_detail(raw: Option<&Value>) -> Option<FinishDetail> {
    let data = raw?.as_object()?;
    Some(FinishDetail {
        reason: data.get("reason").and_then(Value::as_str)?.to_owned(),
        detail: data
            .get("detail")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

/// Reads an error payload, falling back to a safe generic message.
fn sse_error(payload: &Value) -> SidecarSseError {
    let data = payload.get("error").unwrap_or(payload);
    match data.get("message").and_then(Value::as_str) {
        Some(message) => SidecarSseError {
            kind: data
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("stream-error")
                .to_owned(),
            message: message.to_owned(),
            is_retryable: data
                .get("isRetryable")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            status: data
                .get("status")
                .and_then(Value::as_u64)
                .map(|value| value as u16),
            code: data.get("code").and_then(Value::as_str).map(str::to_owned),
        },
        None => SidecarSseError {
            kind: "stream-error".to_owned(),
            message: "The sidecar reported an error that could not be read".to_owned(),
            is_retryable: false,
            status: None,
            code: None,
        },
    }
}
