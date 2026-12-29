//! Event emission, error-body reading, and outcome folding helpers for
//! [`super`].

use super::super::admission::{CompositeEventTicket, estimate_event_bytes};
use super::super::cancel::CancelToken;
use super::super::error::{
    GatewayError, PartialStreamSnapshot, TimeoutStage, block_reason_for_error,
    extract_retry_after_raw, is_semantic_output_event,
};
use super::super::http::read_truncated_error_body;
use super::super::request::{Credential, GatewayRequest};
use super::super::{GatewayEvent, GatewayOutcome};
use super::{ResolvedDeadlines, StreamSink, TaskContext, race_with_sink_and_deadline};
use crate::gateway::accumulate::EventAccumulator;
use crate::gateway::decoder::ToolExecutionEligibility;
use crate::gateway::limits::DecoderLimits;
use crate::gateway::{FinishReason, NormalizedStreamEvent, NormalizedUsage};
use reqwest::StatusCode;
use tokio::sync::mpsc;
use tokio::time::Instant;

pub(super) async fn read_error_or_cancel(
    ctx: &TaskContext,
    resp: &mut reqwest::Response,
    status: StatusCode,
    deadlines: &ResolvedDeadlines,
    overall: Option<Instant>,
    credential: &Credential,
    sink_tx: Option<&mpsc::Sender<(GatewayEvent, CompositeEventTicket)>>,
) -> GatewayError {
    // Capture Retry-After headers before draining the error body or dropping `resp`.
    let retry_after_raw = extract_retry_after_raw(resp.headers());
    let body_res = race_with_sink_and_deadline(
        read_truncated_error_body(
            resp,
            ctx.limits.max_error_body_bytes,
            deadlines.idle,
            overall,
            &ctx.req_cancel,
            &ctx.rt_cancel,
            credential,
        ),
        &ctx.req_cancel,
        &ctx.rt_cancel,
        sink_tx,
        overall,
    )
    .await;
    if ctx.req_cancel.is_cancelled() {
        return GatewayError::Cancelled;
    }
    if ctx.rt_cancel.is_cancelled() {
        return GatewayError::Shutdown;
    }
    if sink_tx.is_some_and(mpsc::Sender::is_closed) {
        return GatewayError::SinkClosed;
    }
    match body_res {
        Ok(excerpt) => {
            if overall.is_some_and(|at| Instant::now() >= at) {
                return GatewayError::Timeout(TimeoutStage::Overall);
            }
            GatewayError::status_with_credential_and_retry_after(
                status,
                &excerpt,
                credential.expose_secret(),
                retry_after_raw,
            )
        }
        Err(err) => err,
    }
}

pub(super) struct StreamFoldState {
    saw_explicit_finish: bool,
    saw_finish: Option<FinishReason>,
    blocked_reason: Option<crate::gateway::decoder::ToolBlockReason>,
    tool_args: std::collections::BTreeMap<usize, String>,
    tool_args_total: usize,
    saw_completed_tool: std::collections::BTreeSet<usize>,
    replay_unsafe_boundary_crossed: bool,
    partial_acc: EventAccumulator,
}

impl StreamFoldState {
    pub(super) fn new(limits: DecoderLimits) -> Self {
        Self {
            saw_explicit_finish: false,
            saw_finish: None,
            blocked_reason: None,
            tool_args: std::collections::BTreeMap::new(),
            tool_args_total: 0,
            saw_completed_tool: std::collections::BTreeSet::new(),
            replay_unsafe_boundary_crossed: false,
            partial_acc: EventAccumulator::new(limits),
        }
    }

    pub(super) fn into_snapshot(
        self,
        outcome: &GatewayOutcome,
        error: &GatewayError,
    ) -> PartialStreamSnapshot {
        let completed = self.partial_acc.finalize(false);
        let reason = self
            .blocked_reason
            .unwrap_or_else(|| block_reason_for_error(error));
        PartialStreamSnapshot {
            finish_reason: self.saw_finish,
            text: completed.text,
            reasoning: completed.reasoning,
            refusal: completed.refusal,
            blocks: completed.blocks,
            opaque_blocks: completed.opaque_blocks,
            tool_calls: completed.tool_calls,
            usage: completed.usage,
            response_id: completed
                .response_id
                .or_else(|| outcome.response_id.clone()),
            omitted_blocks: outcome.omitted_blocks.clone(),
            bytes_received: outcome.bytes_received,
            replay_unsafe_boundary_crossed: self.replay_unsafe_boundary_crossed,
            execution_eligibility: ToolExecutionEligibility::Blocked(reason),
        }
    }

    fn record_partial_event(
        &mut self,
        event: &NormalizedStreamEvent,
        credential: &Credential,
    ) -> Result<(), GatewayError> {
        if is_semantic_output_event(event) {
            self.replay_unsafe_boundary_crossed = true;
        }
        if let NormalizedStreamEvent::Finish(reason) = event {
            let current_is_ok = matches!(
                self.saw_finish,
                None | Some(FinishReason::Stop | FinishReason::ToolCalls)
            );
            let next_is_ok = matches!(reason, FinishReason::Stop | FinishReason::ToolCalls);
            if self.saw_finish.is_none() || (current_is_ok && !next_is_ok) {
                self.saw_finish = Some(*reason);
            }
        }
        self.partial_acc
            .push(event.clone())
            .map_err(|err| GatewayError::from_decode_error(err, credential.expose_secret()))
    }
    fn block_once(&mut self, reason: crate::gateway::decoder::ToolBlockReason) {
        if self.blocked_reason.is_none() {
            self.blocked_reason = Some(reason);
        }
    }

    pub(super) fn finalize(&self, outcome: &mut GatewayOutcome) {
        if let Some(reason) = self.blocked_reason {
            outcome.execution_eligibility =
                crate::gateway::decoder::ToolExecutionEligibility::Blocked(reason);
            return;
        }
        if !self.saw_explicit_finish {
            outcome.finish_reason = FinishReason::Incomplete;
            outcome.execution_eligibility =
                crate::gateway::decoder::ToolExecutionEligibility::Blocked(
                    crate::gateway::decoder::ToolBlockReason::MissingTerminalEvent,
                );
            return;
        }
        for (idx, buf) in &self.tool_args {
            if self.saw_completed_tool.contains(idx) {
                continue;
            }
            if !matches!(
                crate::gateway::decoder::parse_tool_args_strict(buf, true),
                crate::gateway::ToolCallArguments::Parsed(serde_json::Value::Object(_))
            ) {
                outcome.execution_eligibility =
                    crate::gateway::decoder::ToolExecutionEligibility::Blocked(
                        crate::gateway::decoder::ToolBlockReason::InvalidArguments,
                    );
                return;
            }
        }
    }
}

pub(super) async fn emit_frame(
    decoder: &mut crate::gateway::decoder::StreamDecoder,
    credential: &Credential,
    frame: crate::gateway::sse::SseFrame,
    outcome: &mut GatewayOutcome,
    fold_state: &mut StreamFoldState,
    limits: &crate::gateway::limits::DecoderLimits,
    sink: &StreamSink<'_>,
) -> Result<(), GatewayError> {
    let events = decoder
        .push_frame(frame.event.as_deref(), &frame.data)
        .map_err(|err| GatewayError::from_decode_error(err, credential.expose_secret()))?;
    emit_events(events, credential, outcome, fold_state, limits, sink).await
}

pub(super) async fn emit_events(
    events: Vec<NormalizedStreamEvent>,
    credential: &Credential,
    outcome: &mut GatewayOutcome,
    fold_state: &mut StreamFoldState,
    limits: &crate::gateway::limits::DecoderLimits,
    sink: &StreamSink<'_>,
) -> Result<(), GatewayError> {
    let mut iter = events.into_iter();
    while let Some(ev) = iter.next() {
        if let NormalizedStreamEvent::InlineError {
            message,
            code,
            kind,
            retryable_hint,
        } = &ev
        {
            let err = GatewayError::inline_detailed(
                message,
                code.as_deref(),
                kind.as_deref(),
                *retryable_hint,
                credential.expose_secret(),
            );
            fold_state.block_once(crate::gateway::decoder::ToolBlockReason::ProviderError);
            let _ = fold_state.record_partial_event(&ev, credential);
            // Fold any trailing metadata/usage/continuation events from the same frame
            // before returning the inline error so `PartialStreamSnapshot` stays complete.
            for trailing in iter {
                if !matches!(trailing, NormalizedStreamEvent::InlineError { .. }) {
                    let _ = fold_state.record_partial_event(&trailing, credential);
                    let _ = fold_event(outcome, fold_state, &trailing, limits, credential);
                }
            }
            return Err(err);
        }
        fold_event(outcome, fold_state, &ev, limits, credential)?;
        fold_state.record_partial_event(&ev, credential)?;
        let event_bytes = estimate_event_bytes(&ev);
        let ticket = acquire_ticket_or_closed(sink, event_bytes).await?;
        send_event_cancel_safe_inner(
            sink.event_tx,
            GatewayEvent::Provider(ev),
            ticket,
            sink.req_cancel,
            sink.rt_cancel,
            sink.overall,
        )
        .await?;
    }
    Ok(())
}

/// Races composite event-budget acquisition against request cancellation,
/// runtime shutdown, receiver disconnect, and overall deadline in canonical
/// precedence order.
async fn acquire_ticket_or_closed(
    sink: &StreamSink<'_>,
    event_bytes: usize,
) -> Result<CompositeEventTicket, GatewayError> {
    race_with_sink_and_deadline(
        CompositeEventTicket::acquire_with_runtime(
            sink.stream_budget,
            sink.aggregate_budget,
            event_bytes,
            sink.req_cancel,
            sink.rt_cancel,
            sink.overall,
        ),
        sink.req_cancel,
        sink.rt_cancel,
        Some(sink.event_tx),
        sink.overall,
    )
    .await
    .map_err(|err| map_cancel_err(err, sink.req_cancel, sink.rt_cancel))
}

/// Reserves a channel slot before moving `ticket`, guaranteeing the byte budget
/// reservations are immediately released on cancellation, shutdown, consumer
/// disconnect, or overall deadline expiry.
#[cfg(test)]
pub(super) async fn send_event_cancel_safe(
    event_tx: &mpsc::Sender<(GatewayEvent, CompositeEventTicket)>,
    event: GatewayEvent,
    ticket: CompositeEventTicket,
    req_cancel: &CancelToken,
    rt_cancel: &CancelToken,
    overall: Option<Instant>,
) -> Result<(), GatewayError> {
    send_event_cancel_safe_inner(event_tx, event, ticket, req_cancel, rt_cancel, overall).await
}

async fn send_event_cancel_safe_inner(
    event_tx: &mpsc::Sender<(GatewayEvent, CompositeEventTicket)>,
    event: GatewayEvent,
    ticket: CompositeEventTicket,
    req_cancel: &CancelToken,
    rt_cancel: &CancelToken,
    overall: Option<Instant>,
) -> Result<(), GatewayError> {
    let permit = race_with_sink_and_deadline(
        async {
            event_tx
                .reserve()
                .await
                .map_err(|_| GatewayError::SinkClosed)
        },
        req_cancel,
        rt_cancel,
        Some(event_tx),
        overall,
    )
    .await?;
    permit.send((event, ticket));
    Ok(())
}

pub(super) fn empty_outcome(req: &GatewayRequest) -> GatewayOutcome {
    GatewayOutcome {
        finish_reason: FinishReason::Stop,
        usage: NormalizedUsage::default(),
        response_id: None,
        omitted_blocks: req.compiled.omitted_blocks.clone(),
        bytes_received: 0,
        execution_eligibility: crate::gateway::decoder::ToolExecutionEligibility::Eligible,
    }
}

fn fold_event(
    outcome: &mut GatewayOutcome,
    fold_state: &mut StreamFoldState,
    event: &NormalizedStreamEvent,
    limits: &crate::gateway::limits::DecoderLimits,
    credential: &Credential,
) -> Result<(), GatewayError> {
    match event {
        NormalizedStreamEvent::RefusalDelta(text) if !text.is_empty() => {
            fold_state.block_once(crate::gateway::decoder::ToolBlockReason::Refusal);
            if let Some(reason) = fold_state.blocked_reason {
                outcome.execution_eligibility =
                    crate::gateway::decoder::ToolExecutionEligibility::Blocked(reason);
            }
        }
        NormalizedStreamEvent::Finish(reason) => {
            fold_state.saw_explicit_finish = true;
            let current_is_ok = matches!(
                outcome.finish_reason,
                FinishReason::Stop | FinishReason::ToolCalls
            );
            let next_is_ok = matches!(reason, FinishReason::Stop | FinishReason::ToolCalls);
            if current_is_ok {
                outcome.finish_reason = *reason;
            }
            if !next_is_ok {
                fold_state.block_once(match reason {
                    FinishReason::Length | FinishReason::Incomplete => {
                        crate::gateway::decoder::ToolBlockReason::IncompleteOutput
                    }
                    FinishReason::ContentFilter => {
                        crate::gateway::decoder::ToolBlockReason::ContentFiltered
                    }
                    FinishReason::Refusal => crate::gateway::decoder::ToolBlockReason::Refusal,
                    _ => crate::gateway::decoder::ToolBlockReason::IncompleteOutput,
                });
                if let Some(reason) = fold_state.blocked_reason {
                    outcome.execution_eligibility =
                        crate::gateway::decoder::ToolExecutionEligibility::Blocked(reason);
                }
            }
        }
        NormalizedStreamEvent::ToolCallDelta {
            index,
            arguments_delta,
            ..
        } => {
            if !fold_state.tool_args.contains_key(index)
                && fold_state.tool_args.len() >= limits.max_tool_call_slots
            {
                return Err(GatewayError::from_decode_error(
                    crate::gateway::limits::DecodeError::LimitExceeded {
                        limit: "max_tool_call_slots",
                        max: limits.max_tool_call_slots,
                    },
                    credential.expose_secret(),
                ));
            }
            let next_total = fold_state
                .tool_args_total
                .saturating_add(arguments_delta.len());
            let entry = fold_state.tool_args.entry(*index).or_default();
            let next_slot = entry.len().saturating_add(arguments_delta.len());
            if next_slot > limits.max_tool_args_bytes_per_call {
                return Err(GatewayError::from_decode_error(
                    crate::gateway::limits::DecodeError::LimitExceeded {
                        limit: "max_tool_args_bytes_per_call",
                        max: limits.max_tool_args_bytes_per_call,
                    },
                    credential.expose_secret(),
                ));
            }
            if next_total > limits.max_tool_args_bytes_total {
                return Err(GatewayError::from_decode_error(
                    crate::gateway::limits::DecodeError::LimitExceeded {
                        limit: "max_tool_args_bytes_total",
                        max: limits.max_tool_args_bytes_total,
                    },
                    credential.expose_secret(),
                ));
            }
            entry.push_str(arguments_delta);
            fold_state.tool_args_total = next_total;
        }
        NormalizedStreamEvent::ToolCallComplete {
            index, arguments, ..
        } => {
            if let Some(removed) = fold_state.tool_args.remove(index) {
                fold_state.tool_args_total =
                    fold_state.tool_args_total.saturating_sub(removed.len());
            }
            fold_state.saw_completed_tool.insert(*index);
            let blocked = matches!(
                arguments,
                crate::gateway::ToolCallArguments::InvalidRaw { .. }
            ) || matches!(
                arguments,
                crate::gateway::ToolCallArguments::Parsed(v) if !v.is_object()
            );
            if blocked {
                fold_state.block_once(crate::gateway::decoder::ToolBlockReason::InvalidArguments);
                if let Some(reason) = fold_state.blocked_reason {
                    outcome.execution_eligibility =
                        crate::gateway::decoder::ToolExecutionEligibility::Blocked(reason);
                }
            }
        }
        NormalizedStreamEvent::Usage(usage) => {
            outcome
                .usage
                .merge_from_bounded(usage, limits.max_metadata_bytes)
                .map_err(|err| GatewayError::from_decode_error(err, credential.expose_secret()))?;
        }
        NormalizedStreamEvent::ContinuationUpdate { response_id } => {
            outcome.response_id = Some(response_id.clone());
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn map_cancel_err(
    err: GatewayError,
    req_cancel: &CancelToken,
    rt_cancel: &CancelToken,
) -> GatewayError {
    if matches!(err, GatewayError::Cancelled)
        && !req_cancel.is_cancelled()
        && rt_cancel.is_cancelled()
    {
        GatewayError::Shutdown
    } else {
        err
    }
}
