//! Non-streaming completion runner backing [`super::super::GatewayClient::complete`].

use super::super::admission::QueueTicket;
use super::super::error::{
    GatewayCallFailure, GatewayError, PartialStreamSnapshot, block_reason_for_error,
    is_semantic_output_event,
};
use super::super::http::read_bounded_body;
use super::super::request::GatewayRequest;
use super::super::{CompletionOutcome, DecodedCompletion, GatewayOutcome};
use super::{NEXT_SYNTHETIC_ID_SEED, ResolvedDeadlines, TaskContext, send_inference_request};
use crate::gateway::accumulate::EventAccumulator;
use crate::gateway::decoder::{ToolBlockReason, ToolExecutionEligibility};
use crate::gateway::{FinishReason, NormalizedStreamEvent, ProviderAdapter};
use openagent_protocol::messages::ApiKind;
use std::sync::atomic::Ordering;

pub(in crate::gateway::client) async fn run_complete(
    ctx: TaskContext,
    queue_ticket: QueueTicket,
    req: GatewayRequest,
) -> Result<CompletionOutcome, GatewayCallFailure> {
    let deadlines = ResolvedDeadlines::from_request(&req, &ctx.limits);
    let (mut resp, _permit, overall) =
        send_inference_request(&ctx, queue_ticket, &req, &deadlines, None)
            .await
            .map_err(GatewayCallFailure::without_partial)?;

    let bytes = read_bounded_body(
        &mut resp,
        ctx.limits.max_complete_body_bytes,
        deadlines.idle,
        overall,
        &ctx.req_cancel,
        &ctx.rt_cancel,
        &req.credential,
    )
    .await
    .map_err(GatewayCallFailure::without_partial)?;

    let bytes_received = bytes.len() as u64;
    let payload = parse_completion_payload(&bytes, bytes_received, &ctx, &req)?;
    if let Some(obj) = payload.as_object()
        && !is_recognized_envelope(req.target.api_kind, obj)
    {
        return Ok(CompletionOutcome {
            decoded: DecodedCompletion::Unrecognized {
                detail: "unrecognized provider response envelope",
            },
            raw_body: req.retain_raw_body.then_some(bytes),
        });
    }

    let id_seed = NEXT_SYNTHETIC_ID_SEED.fetch_add(1, Ordering::Relaxed);
    let events = ProviderAdapter::for_api_kind(req.target.api_kind)
        .decode_completion_json_with_provenance(
            &req.target,
            &payload,
            &ctx.limits.decoder,
            Some(req.compiled.aliases.as_ref()),
            req.compiled.connection_id.as_deref(),
            id_seed,
        )
        .map_err(|err| {
            let gw_err = GatewayError::from_decode_error(err, req.credential.expose_secret());
            let partial = PartialStreamSnapshot {
                omitted_blocks: req.compiled.omitted_blocks.clone(),
                bytes_received,
                execution_eligibility: ToolExecutionEligibility::Blocked(block_reason_for_error(
                    &gw_err,
                )),
                ..PartialStreamSnapshot::default()
            };
            GatewayCallFailure::with_partial(gw_err, partial)
        })?;

    let mut acc = EventAccumulator::new(ctx.limits.decoder.clone());
    let mut inline_err: Option<GatewayError> = None;
    let mut replay_unsafe = false;
    let mut saw_finish: Option<FinishReason> = None;
    for event in events {
        if is_semantic_output_event(&event) {
            replay_unsafe = true;
        }
        if let NormalizedStreamEvent::Finish(reason) = event {
            let current_is_ok = matches!(
                saw_finish,
                None | Some(FinishReason::Stop | FinishReason::ToolCalls)
            );
            let next_is_ok = matches!(reason, FinishReason::Stop | FinishReason::ToolCalls);
            if saw_finish.is_none() || (current_is_ok && !next_is_ok) {
                saw_finish = Some(reason);
            }
        }
        if let NormalizedStreamEvent::InlineError {
            message,
            code,
            kind,
            retryable_hint,
        } = &event
            && inline_err.is_none()
        {
            inline_err = Some(GatewayError::inline_detailed(
                message,
                code.as_deref(),
                kind.as_deref(),
                *retryable_hint,
                req.credential.expose_secret(),
            ));
        }
        if let Err(err) = acc.push(event) {
            let gw_err = GatewayError::from_decode_error(err, req.credential.expose_secret());
            let reason = block_reason_for_error(&gw_err);
            return Err(finish_partial_failure(
                acc,
                gw_err,
                saw_finish,
                &req,
                bytes_received,
                replay_unsafe,
                reason,
            ));
        }
    }
    if let Some(error) = inline_err {
        return Err(finish_partial_failure(
            acc,
            error,
            saw_finish,
            &req,
            bytes_received,
            replay_unsafe,
            ToolBlockReason::ProviderError,
        ));
    }

    let completed = acc.finalize(true);
    let outcome = GatewayOutcome {
        finish_reason: completed.finish_reason,
        usage: completed.usage,
        response_id: completed.response_id,
        omitted_blocks: req.compiled.omitted_blocks.clone(),
        bytes_received,
        execution_eligibility: completed.execution_eligibility,
    };
    let decoded = DecodedCompletion::Normalized(crate::gateway::client::CompletionResult {
        outcome,
        blocks: completed.blocks,
        text: completed.text,
        reasoning: completed.reasoning,
        tool_calls: completed.tool_calls,
        opaque_blocks: completed.opaque_blocks,
        refusal: completed.refusal,
    });

    // Retain raw bytes solely in `CompletionOutcome.raw_body` (spec §5.8).
    Ok(CompletionOutcome {
        decoded,
        raw_body: req.retain_raw_body.then_some(bytes),
    })
}

fn parse_completion_payload(
    bytes: &[u8],
    bytes_received: u64,
    ctx: &TaskContext,
    req: &GatewayRequest,
) -> Result<serde_json::Value, GatewayCallFailure> {
    let fail = |err: GatewayError| {
        let partial = PartialStreamSnapshot {
            omitted_blocks: req.compiled.omitted_blocks.clone(),
            bytes_received,
            execution_eligibility: ToolExecutionEligibility::Blocked(block_reason_for_error(&err)),
            ..PartialStreamSnapshot::default()
        };
        GatewayCallFailure::with_partial(err, partial)
    };
    let body_str = std::str::from_utf8(bytes)
        .map_err(|_| fail(GatewayError::protocol("invalid UTF-8 in completion body")))?;
    let trimmed = body_str.trim();
    if trimmed == "[DONE]" {
        return Err(fail(GatewayError::protocol(
            "non-streaming completion body must be a JSON object, not SSE [DONE]",
        )));
    }
    if trimmed.len() > ctx.limits.decoder.max_temp_json_bytes {
        return Err(fail(GatewayError::from_decode_error(
            crate::gateway::limits::DecodeError::LimitExceeded {
                limit: "max_temp_json_bytes",
                max: ctx.limits.decoder.max_temp_json_bytes,
            },
            req.credential.expose_secret(),
        )));
    }
    let payload: serde_json::Value = serde_json::from_str(trimmed).map_err(|err| {
        fail(GatewayError::protocol_with_credential(
            &format!("invalid JSON in completion body: {err}"),
            req.credential.expose_secret(),
        ))
    })?;
    if !payload.is_object() {
        return Err(fail(GatewayError::protocol(
            "non-streaming completion body must be a JSON object",
        )));
    }
    Ok(payload)
}

fn is_recognized_envelope(
    api_kind: ApiKind,
    obj: &serde_json::Map<String, serde_json::Value>,
) -> bool {
    if obj.get("error").is_some_and(|e| !e.is_null()) {
        return true;
    }
    match api_kind {
        ApiKind::OpenAiChatCompletions => obj.contains_key("choices"),
        ApiKind::OpenAiResponses => {
            obj.contains_key("output")
                || obj
                    .get("response")
                    .and_then(|r| r.get("error"))
                    .is_some_and(|e| !e.is_null())
                || obj.get("type").and_then(serde_json::Value::as_str) == Some("response.failed")
                || matches!(
                    obj.get("status").and_then(serde_json::Value::as_str),
                    Some("failed" | "incomplete" | "cancelled" | "completed" | "in_progress")
                )
        }
        ApiKind::AnthropicMessages => {
            matches!(
                obj.get("type").and_then(serde_json::Value::as_str),
                Some("message" | "error")
            ) || obj.get("content").is_some_and(serde_json::Value::is_array)
        }
        ApiKind::GeminiGenerateContent => {
            obj.contains_key("candidates") || obj.contains_key("promptFeedback")
        }
    }
}

fn finish_partial_failure(
    acc: EventAccumulator,
    error: GatewayError,
    finish_reason: Option<FinishReason>,
    req: &GatewayRequest,
    bytes_received: u64,
    replay_unsafe_boundary_crossed: bool,
    reason: ToolBlockReason,
) -> GatewayCallFailure {
    let completed = acc.finalize(false);
    let partial = PartialStreamSnapshot {
        finish_reason,
        text: completed.text,
        reasoning: completed.reasoning,
        refusal: completed.refusal,
        blocks: completed.blocks,
        opaque_blocks: completed.opaque_blocks,
        tool_calls: completed.tool_calls,
        usage: completed.usage,
        response_id: completed.response_id,
        omitted_blocks: req.compiled.omitted_blocks.clone(),
        bytes_received,
        replay_unsafe_boundary_crossed,
        execution_eligibility: ToolExecutionEligibility::Blocked(reason),
    };
    GatewayCallFailure::with_partial(error, partial)
}
