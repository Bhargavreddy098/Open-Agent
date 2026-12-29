//! Single-attempt gateway dispatch, failure classification, and terminal
//! turn completion helpers for unified main-agent execution (`ExecutionMode::Unified`).

use super::super::super::recovery::budgets::BudgetReservation;
use super::super::super::recovery::{
    AttemptContext, AttemptError, AttemptResult, LogicalRequestResult, PostToolPayloadRejected,
    RecoveryOutcome, ReplayBoundary,
};
use super::super::{
    AgentEvent, AgentExecutionState, Duration, Instant, MessageId, Ordering, TurnRunContext,
    TurnState, emit_harness_notice, estimate_tokens, finalize_active_subagents, send_finished,
};
use super::unified_helpers::{
    CompiledAttempt, StateEmitter, account_partial_usage, emit_unified_trace,
    has_semantic_partial_output, persist_non_tool_assistant_message,
};
use crate::agent::{HarnessNotice, HarnessNoticeKind};
use crate::gateway::accumulate::{CompletedToolCall, EventAccumulator, OutputBlock};
use crate::gateway::client::cancel::CancelToken;
use crate::gateway::client::error::{GatewayCallFailure, GatewayError, PartialStreamSnapshot};
use crate::gateway::client::request::{DeadlineConfig, DecodeMode, GatewayRequest};
use crate::gateway::client::{DecodedCompletion, GatewayClient, GatewayEvent};
use crate::gateway::decoder::ToolExecutionEligibility;
use crate::gateway::limits::DecoderLimits;
use crate::gateway::target::TargetSpec;
use crate::gateway::{NormalizedStreamEvent, NormalizedUsage, ToolResultRepresentation};
use crate::secrets::scrub_text_with_registry;
use openagent_protocol::messages::{OmittedBlock, OpaqueBlock};
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

pub(super) struct CompletedModelResponse {
    pub(super) text: String,
    pub(super) reasoning: String,
    pub(super) refusal: Option<String>,
    pub(super) output_blocks: Vec<OutputBlock>,
    pub(super) opaque_blocks: Vec<OpaqueBlock>,
    pub(super) tool_calls: Vec<CompletedToolCall>,
    pub(super) usage: NormalizedUsage,
    pub(super) eligibility: ToolExecutionEligibility,
    pub(super) diagnostics: Vec<crate::gateway::transport::ConversionDiagnostic>,
    pub(super) representations: Vec<ToolResultRepresentation>,
    pub(super) omitted_blocks: Vec<OmittedBlock>,
}

pub(super) struct AttemptScratch<'a> {
    pub(super) compiled: Option<CompiledAttempt>,
    pub(super) last_partial: Option<Box<PartialStreamSnapshot>>,
    pub(super) last_target_index: usize,
    pub(super) last_error_class: Option<String>,
    pub(super) secret_blocked_reason: Option<String>,
    pub(super) state_emitter: StateEmitter<'a>,
    pub(super) context_cache: crate::harness::ContextCache,
}

pub(super) struct TerminalTurnMeta {
    pub(super) msg_id: MessageId,
    pub(super) current_turn: u64,
    pub(super) turn_started: Instant,
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn execute_single_attempt(
    ctx: &TurnRunContext<'_>,
    state: &TurnState,
    current_turn: u64,
    msg_id: &MessageId,
    client: &GatewayClient,
    spec: &TargetSpec,
    primary_streaming: bool,
    compiled_attempt: CompiledAttempt,
    attempt_ctx: &AttemptContext,
    overall_turn_timeout: Option<Duration>,
    scratch: &RefCell<AttemptScratch<'_>>,
) -> AttemptResult<CompletedModelResponse> {
    let attempt_started = Instant::now();
    let attempt_id = format!(
        "{}:t{current_turn}:a{}",
        ctx.run_id, attempt_ctx.attempt_number
    );
    let streaming = compiled_attempt.target.capabilities.streaming;
    if primary_streaming && attempt_ctx.target_index > 0 && !streaming {
        let mut reservation = compiled_attempt.reservation;
        reservation.reconcile_observed(0);
        return AttemptResult::Failure {
            error: AttemptError::PreWriteConnect(
                "non-streaming fallback skipped on streaming request".to_owned(),
            ),
            boundary: ReplayBoundary::default(),
            dispatched: false,
        };
    }
    let stream_reasoning = ctx
        .config
        .gateway
        .as_ref()
        .is_none_or(|g| g.stream_reasoning);
    let diagnostics = compiled_attempt.diagnostics;
    let representations = compiled_attempt
        .compiled
        .tool_result_representations
        .clone();
    let est_tokens = compiled_attempt.estimated_tokens;
    let mut reservation = compiled_attempt.reservation;

    let req = GatewayRequest {
        source_kind: spec.source_kind,
        target: compiled_attempt.target,
        compiled: compiled_attempt.compiled,
        credential: spec.credential.clone(),
        mode: if streaming {
            DecodeMode::Stream
        } else {
            DecodeMode::Complete
        },
        deadlines: DeadlineConfig {
            idle_timeout: Some(Duration::from_secs(
                ctx.config.freehand.stream_stall_timeout_secs.max(1),
            )),
            overall_deadline: overall_turn_timeout,
            ..DeadlineConfig::default()
        },
        retain_raw_body: false,
    };

    // Register cancellation token with the policy-epoch gate strictly before
    // dispatching HTTP bytes so `bump_and_cancel_all()` cancels this stream
    // immediately and stale generations abort pre-dispatch (`IMP-4`).
    let _epoch_guard = if let Some(epoch) = ctx.config.policy_epoch.as_ref() {
        match crate::gateway::handle::PolicyEpochRegistrationGuard::try_register(
            epoch,
            ctx.pinned_generation,
            ctx.cancel_handle.token().clone(),
        ) {
            Ok(guard) => Some(guard),
            Err(_live_gen) => {
                reservation.reconcile_observed(0);
                let msg = super::super::POLICY_CHANGED_ERROR.to_owned();
                scratch.borrow_mut().last_error_class = Some("policy_revoked".to_owned());
                return AttemptResult::Failure {
                    error: AttemptError::PreWriteConnect(msg),
                    boundary: ReplayBoundary::default(),
                    dispatched: false,
                };
            }
        }
    } else {
        None
    };

    let dispatched_flag = Arc::new(AtomicBool::new(false));
    reservation.bind_dispatch_signal(Arc::clone(&dispatched_flag));

    if streaming {
        let mut acc = EventAccumulator::new(DecoderLimits::default());
        let mut boundary = ReplayBoundary::default();
        let stream_res = client.stream_with_partial(
            req,
            ctx.cancel_handle.token(),
            Arc::clone(&dispatched_flag),
            |gw_ev| {
                let GatewayEvent::Provider(ev) = gw_ev;
                boundary.note_stream_event(ev);
                let _ = acc.push(ev.clone());
                match ev {
                    NormalizedStreamEvent::TextDelta(delta) if !delta.is_empty() => {
                        scratch
                            .borrow_mut()
                            .state_emitter
                            .emit(AgentExecutionState::Streaming);
                        let _ = ctx.events.send(AgentEvent::Token {
                            message_id: msg_id.clone(),
                            delta: delta.clone(),
                        });
                    }
                    NormalizedStreamEvent::ReasoningDelta(delta)
                        if stream_reasoning && !delta.is_empty() =>
                    {
                        scratch
                            .borrow_mut()
                            .state_emitter
                            .emit(AgentExecutionState::Thinking);
                        let _ = ctx.events.send(AgentEvent::Reasoning {
                            message_id: msg_id.clone(),
                            delta: delta.clone(),
                        });
                    }
                    NormalizedStreamEvent::RefusalDelta(text) if !text.is_empty() => {
                        let _ = ctx.events.send(AgentEvent::Refusal {
                            message_id: msg_id.clone(),
                            text: scrub_text_with_registry(text, ctx.secret_values_owned),
                        });
                    }
                    _ => {}
                }
            },
        );

        match stream_res {
            Ok(outcome) => {
                let completed = acc.finalize(true);
                let eligibility = if matches!(
                    outcome.execution_eligibility,
                    ToolExecutionEligibility::Blocked(_)
                ) {
                    outcome.execution_eligibility
                } else {
                    completed.execution_eligibility
                };
                if outcome.usage.has_any_tokens() {
                    reservation.reconcile_observed(outcome.usage.total_tokens());
                } else {
                    reservation.reconcile_estimated(est_tokens);
                }
                emit_unified_trace(
                    ctx,
                    state.logical_turn_id,
                    &attempt_id,
                    spec.connection_id.as_deref(),
                    "model_request",
                    None,
                    Some("succeeded"),
                    u64::try_from(attempt_started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    Some(&outcome.usage),
                );
                AttemptResult::Success(CompletedModelResponse {
                    text: completed.text,
                    reasoning: completed.reasoning,
                    refusal: completed.refusal,
                    output_blocks: completed.blocks,
                    opaque_blocks: completed.opaque_blocks,
                    tool_calls: completed.tool_calls,
                    usage: outcome.usage,
                    eligibility,
                    diagnostics,
                    representations,
                    omitted_blocks: outcome.omitted_blocks,
                })
            }
            Err(failure) => handle_attempt_failure(
                ctx,
                state,
                spec,
                attempt_ctx,
                &attempt_id,
                attempt_started,
                failure,
                boundary,
                dispatched_flag.load(Ordering::Acquire),
                reservation,
                scratch,
            ),
        }
    } else {
        match client.complete_with_partial(
            req,
            ctx.cancel_handle.token(),
            Arc::clone(&dispatched_flag),
        ) {
            Ok(comp_out) => match comp_out.decoded {
                DecodedCompletion::Normalized(res) => {
                    if stream_reasoning && !res.reasoning.is_empty() {
                        scratch
                            .borrow_mut()
                            .state_emitter
                            .emit(AgentExecutionState::Thinking);
                        let _ = ctx.events.send(AgentEvent::Reasoning {
                            message_id: msg_id.clone(),
                            delta: res.reasoning.clone(),
                        });
                    }
                    if !res.text.is_empty() {
                        scratch
                            .borrow_mut()
                            .state_emitter
                            .emit(AgentExecutionState::Streaming);
                        let _ = ctx.events.send(AgentEvent::Token {
                            message_id: msg_id.clone(),
                            delta: res.text.clone(),
                        });
                    }
                    if let Some(ref ref_text) = res.refusal
                        && !ref_text.trim().is_empty()
                    {
                        let _ = ctx.events.send(AgentEvent::Refusal {
                            message_id: msg_id.clone(),
                            text: scrub_text_with_registry(ref_text, ctx.secret_values_owned),
                        });
                    }
                    if res.outcome.usage.has_any_tokens() {
                        reservation.reconcile_observed(res.outcome.usage.total_tokens());
                    } else {
                        reservation.reconcile_estimated(est_tokens);
                    }
                    emit_unified_trace(
                        ctx,
                        state.logical_turn_id,
                        &attempt_id,
                        spec.connection_id.as_deref(),
                        "model_request",
                        None,
                        Some("succeeded"),
                        u64::try_from(attempt_started.elapsed().as_millis()).unwrap_or(u64::MAX),
                        Some(&res.outcome.usage),
                    );
                    AttemptResult::Success(CompletedModelResponse {
                        text: res.text,
                        reasoning: res.reasoning,
                        refusal: res.refusal,
                        output_blocks: res.blocks,
                        opaque_blocks: res.opaque_blocks,
                        tool_calls: res.tool_calls,
                        usage: res.outcome.usage,
                        eligibility: res.outcome.execution_eligibility,
                        diagnostics,
                        representations,
                        omitted_blocks: res.outcome.omitted_blocks,
                    })
                }
                DecodedCompletion::Unrecognized { detail } => {
                    reservation.reconcile_observed(0);
                    let err = GatewayError::protocol(detail);
                    emit_unified_trace(
                        ctx,
                        state.logical_turn_id,
                        &attempt_id,
                        spec.connection_id.as_deref(),
                        "model_request",
                        Some("unrecognized_completion"),
                        Some("hard_stop"),
                        u64::try_from(attempt_started.elapsed().as_millis()).unwrap_or(u64::MAX),
                        None,
                    );
                    AttemptResult::Failure {
                        error: AttemptError::Gateway(err),
                        boundary: ReplayBoundary::default(),
                        dispatched: true,
                    }
                }
            },
            Err(failure) => handle_attempt_failure(
                ctx,
                state,
                spec,
                attempt_ctx,
                &attempt_id,
                attempt_started,
                failure,
                ReplayBoundary::default(),
                dispatched_flag.load(Ordering::Acquire),
                reservation,
                scratch,
            ),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_attempt_failure(
    ctx: &TurnRunContext<'_>,
    state: &TurnState,
    spec: &TargetSpec,
    attempt_ctx: &AttemptContext,
    attempt_id: &str,
    attempt_started: Instant,
    failure: GatewayCallFailure,
    mut boundary: ReplayBoundary,
    dispatched: bool,
    mut reservation: BudgetReservation,
    scratch: &RefCell<AttemptScratch<'_>>,
) -> AttemptResult<CompletedModelResponse> {
    if failure.partial.replay_unsafe_boundary_crossed {
        boundary.note_semantic_output();
    }
    if dispatched {
        reservation.mark_dispatched();
    }
    if failure.partial.replay_unsafe_boundary_crossed || failure.partial.usage.has_any_tokens() {
        let floor = if failure.partial.usage.has_any_tokens() {
            0
        } else {
            estimate_tokens(&failure.partial.text)
        };
        reservation.reconcile_partial(failure.partial.usage.total_tokens(), floor);
    } else if matches!(
        failure.error,
        GatewayError::Status { code, .. } if matches!(code.as_u16(), 400 | 401 | 403 | 404 | 410 | 422)
    ) || !dispatched
    {
        reservation.reconcile_observed(0);
    } else {
        // Uncertain post-dispatch failure: drop reservation in PostDispatch phase so
        // outstanding_uncertain_tokens holds it conservatively.
        drop(reservation);
    }

    let err_class = error_class_label(&failure.error);
    emit_unified_trace(
        ctx,
        state.logical_turn_id,
        attempt_id,
        spec.connection_id.as_deref(),
        "model_request",
        Some(err_class),
        Some(&format!("{:?}", attempt_ctx.send_kind)),
        u64::try_from(attempt_started.elapsed().as_millis()).unwrap_or(u64::MAX),
        Some(&failure.partial.usage),
    );
    {
        let mut sc = scratch.borrow_mut();
        sc.last_target_index = attempt_ctx.target_index;
        sc.last_error_class = Some(err_class.to_owned());
        sc.last_partial = Some(failure.partial);
    }
    AttemptResult::Failure {
        error: AttemptError::Gateway(failure.error),
        boundary,
        dispatched,
    }
}

const fn error_class_label(err: &GatewayError) -> &'static str {
    match err {
        GatewayError::Endpoint(_) => "endpoint",
        GatewayError::Credential(_) => "credential",
        GatewayError::Connect(_) => "connect",
        GatewayError::Timeout(_) => "timeout",
        GatewayError::Redirect(_) => "redirect",
        GatewayError::Status { .. } => "http_status",
        GatewayError::Stream(_) => "stream",
        GatewayError::Inline { .. } => "inline_error",
        GatewayError::Protocol(_) => "protocol",
        GatewayError::SecretBlocked(_) => "secret_blocked",
        GatewayError::SinkClosed => "sink_closed",
        GatewayError::Overloaded { .. } => "overloaded",
        GatewayError::Cancelled => "cancelled",
        GatewayError::Shutdown => "shutdown",
        GatewayError::ReentrantCall => "reentrant_call",
    }
}

fn format_terminal_error(
    ctx: &TurnRunContext<'_>,
    state: &TurnState,
    logical_res: &LogicalRequestResult<CompletedModelResponse>,
) -> String {
    if let Some(AttemptError::Gateway(GatewayError::Status { code, .. })) = &logical_res.last_error
        && matches!(code.as_u16(), 400 | 422)
        && !state.last_batch_tool_ids.is_empty()
    {
        let raw = logical_res
            .last_error
            .as_ref()
            .map_or_else(String::new, |e| format!("{e:?}"));
        let rejected = PostToolPayloadRejected::new(
            code.as_u16(),
            scrub_text_with_registry(&raw, ctx.secret_values_owned),
        );
        emit_harness_notice(
            ctx.events,
            &ctx.config.session_id,
            &ctx.config.model,
            String::new(),
            Some(rejected.to_user_message()),
        );
        return rejected.to_user_message();
    }

    match &logical_res.last_error {
        Some(AttemptError::Compile(msg) | AttemptError::PreWriteConnect(msg)) => {
            scrub_text_with_registry(msg, ctx.secret_values_owned)
        }
        Some(AttemptError::Gateway(err)) => err.to_string(),
        Some(AttemptError::IncompleteTools) => {
            "Response ended with incomplete tool call fragments; execution blocked.".to_owned()
        }
        Some(AttemptError::OutcomeUnknown) => {
            "Request ended in uncertain state; automatic replay blocked.".to_owned()
        }
        None => format!("Unified gateway turn stopped ({:?}).", logical_res.outcome),
    }
}

pub(super) fn handle_terminal_turn_failure<'a>(
    ctx: &TurnRunContext<'a>,
    mut state: TurnState,
    state_emitter: &mut StateEmitter<'a>,
    meta: TerminalTurnMeta,
    target_specs: &[&TargetSpec],
    sc: AttemptScratch<'_>,
    logical_res: &LogicalRequestResult<CompletedModelResponse>,
) {
    if let Some(reason) = sc.secret_blocked_reason {
        let _ = ctx.events.send(AgentEvent::HarnessNotice(HarnessNotice {
            kind: HarnessNoticeKind::SecretBlocked,
            message: reason,
        }));
    } else if let Some(AttemptError::Gateway(GatewayError::SecretBlocked(ref reason))) =
        logical_res.last_error
    {
        let _ = ctx.events.send(AgentEvent::HarnessNotice(HarnessNotice {
            kind: HarnessNoticeKind::SecretBlocked,
            message: reason.to_string(),
        }));
    }

    if let Some(partial) = sc.last_partial.as_deref() {
        let partial_spec = target_specs.get(sc.last_target_index).copied();
        account_partial_usage(
            ctx,
            &mut state,
            meta.current_turn,
            partial,
            partial_spec,
            logical_res.budget.attempts_used.saturating_sub(1),
        );
        if has_semantic_partial_output(partial)
            && let Err(err) = persist_non_tool_assistant_message(
                ctx,
                &mut state,
                &partial.text,
                &partial.reasoning,
                partial.refusal.as_deref(),
                &partial.blocks,
                &partial.opaque_blocks,
                partial_spec.and_then(|s| s.connection_id.as_deref()),
                partial_spec.map(|s| s.target.model_id.as_str()),
            )
        {
            finish_failed(ctx, state, state_emitter, meta.msg_id, err, false);
            return;
        }
    }

    let is_cancelled = matches!(
        logical_res.outcome,
        RecoveryOutcome::CancelledPreDispatch | RecoveryOutcome::CancelledPostDispatch
    ) || ctx.cancel_handle.is_cancelled()
        || ctx.cancel.load(Ordering::Relaxed);

    emit_unified_trace(
        ctx,
        state.logical_turn_id,
        &format!("t{}:terminal", meta.current_turn),
        target_specs
            .get(sc.last_target_index)
            .and_then(|s| s.connection_id.as_deref()),
        if is_cancelled {
            "turn_cancel"
        } else {
            "turn_error"
        },
        sc.last_error_class.as_deref(),
        Some(&format!("{:?}", logical_res.outcome)),
        u64::try_from(meta.turn_started.elapsed().as_millis()).unwrap_or(u64::MAX),
        sc.last_partial.as_deref().map(|p| &p.usage),
    );

    if is_cancelled {
        finish_cancelled(ctx, state, state_emitter, Some(meta.msg_id));
        return;
    }

    let err_msg = format_terminal_error(ctx, &state, logical_res);
    finish_failed(ctx, state, state_emitter, meta.msg_id, err_msg, false);
}

pub(super) fn sleep_cancel_token(delay: Duration, cancel: &CancelToken) -> bool {
    if delay.is_zero() {
        return cancel.is_cancelled();
    }
    let deadline = Instant::now() + delay;
    while !cancel.is_cancelled() {
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        std::thread::sleep((deadline - now).min(Duration::from_millis(50)));
    }
    true
}

pub(super) fn finish_cancelled(
    ctx: &TurnRunContext<'_>,
    mut state: TurnState,
    state_emitter: &mut StateEmitter<'_>,
    msg_id: Option<MessageId>,
) {
    finalize_active_subagents(ctx.events, ctx.active_subagents, true);
    state.run_usage.elapsed_secs = ctx.started.elapsed().as_secs();
    state_emitter.emit(AgentExecutionState::Cancelled);
    if let Some(message_id) = msg_id {
        let _ = ctx.events.send(AgentEvent::MessageEnd {
            message_id,
            error: None,
        });
    }
    send_finished(
        ctx.events,
        false,
        Some("Generation stopped by user.".to_owned()),
        state.run_usage,
        state.session_allowed,
        state.new_permanent_rules,
    );
}

pub(super) fn finish_failed(
    ctx: &TurnRunContext<'_>,
    mut state: TurnState,
    state_emitter: &mut StateEmitter<'_>,
    msg_id: MessageId,
    error: String,
    cancel_subagents: bool,
) {
    finalize_active_subagents(ctx.events, ctx.active_subagents, cancel_subagents);
    state.run_usage.elapsed_secs = ctx.started.elapsed().as_secs();
    state_emitter.emit(AgentExecutionState::Error);
    let _ = ctx.events.send(AgentEvent::MessageEnd {
        message_id: msg_id,
        error: Some(error.clone()),
    });
    send_finished(
        ctx.events,
        false,
        Some(error),
        state.run_usage,
        state.session_allowed,
        state.new_permanent_rules,
    );
}
