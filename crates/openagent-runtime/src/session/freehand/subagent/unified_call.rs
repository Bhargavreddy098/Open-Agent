//! Unified gateway non-streaming completion + `RecoveryCoordinator` execution
//! for bounded subagents (`ExecutionMode::Unified`).

use super::super::POLICY_CHANGED_TOOL_MESSAGE;
use super::super::policy::policy_generation_is_current;
use super::super::recovery::budgets::{BudgetReservation, RunBudgetLedger, RunRecoveryBudget};
use super::super::recovery::coordinator::RecoveryCoordinator;
use super::super::recovery::{
    AttemptContext, AttemptError, AttemptResult, RecoveryOutcome, ReplayBoundary,
};
use super::super::turn::stream::unified_helpers::snapshot_target_specs;
use super::super::usage::{compute_priced_cost_usd, record_subagent_billed_usage_for_target};
use super::super::{
    AgentEvent, BilledRequestUsage, Duration, Instant, Ordering, RunUsage, SUBAGENT_TIMEOUT_SECS,
    SubagentExecCtx, SubagentId, SubagentRecord, UsageSource, Value, estimate_tokens, json,
    update_active_subagent,
};
use super::runner::{SubagentModelOutcome, SubagentModelTurn};
use crate::agent::{HarnessNotice, HarnessNoticeKind};
use crate::gateway::client::cancel::CancelToken;
use crate::gateway::client::error::{GatewayCallFailure, GatewayError};
use crate::gateway::client::request::{DeadlineConfig, DecodeMode, GatewayRequest};
use crate::gateway::client::{CompletionResult, DecodedCompletion, GatewayClient};
use crate::gateway::decoder::ToolExecutionEligibility;
use crate::gateway::handle::GatewayRuntimeHandle;
use crate::gateway::recovery_types::{LogicalRequestPolicy, RingJitterSource, SystemClock};
use crate::gateway::target::TargetSpec;
use crate::gateway::transport::try_openai_messages_to_canonical_for_provider;
use crate::gateway::{
    CompileOptions, CompiledProviderRequest, NormalizedUsage, ProviderAdapter, ProviderTarget,
    ReasoningMode, ToolCallArguments,
};
use crate::secrets::{SecretProtectionOutcome, protect_outbound_text, scrub_text_with_registry};
use crate::telemetry::{TraceEvent, TraceUsage, emit_trace_event};
use openagent_protocol::ProviderSourceKind;
use openagent_protocol::messages::{ApiKind, CanonicalMessage, CanonicalRole, ContentBlock};
use std::cell::RefCell;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

struct CompiledSubagentAttempt {
    target: ProviderTarget,
    compiled: CompiledProviderRequest,
    spec: TargetSpec,
    estimated_tokens: u64,
    reservation: BudgetReservation,
}

struct SubagentScratch {
    compiled: Option<CompiledSubagentAttempt>,
    last_error_class: Option<String>,
    policy_revoked: bool,
}

fn strip_canonical_reasoning(messages: &mut [CanonicalMessage]) {
    for msg in messages.iter_mut() {
        if msg.role == CanonicalRole::Assistant {
            msg.blocks
                .retain(|block| !matches!(block, ContentBlock::Reasoning(_)));
        }
    }
}

fn sleep_cancel(
    delay: Duration,
    cancel: &CancelToken,
    legacy_flag: &std::sync::atomic::AtomicBool,
) -> bool {
    if delay.is_zero() {
        return cancel.is_cancelled() || legacy_flag.load(Ordering::Relaxed);
    }
    let deadline = Instant::now() + delay;
    while !cancel.is_cancelled() && !legacy_flag.load(Ordering::Relaxed) {
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        std::thread::sleep((deadline - now).min(Duration::from_millis(50)));
    }
    true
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

#[allow(clippy::too_many_arguments)]
fn emit_subagent_trace(
    ctx: &SubagentExecCtx<'_>,
    sub_id: &SubagentId,
    logical_turn_id: u64,
    attempt_id: &str,
    connection_id: Option<&str>,
    phase: &str,
    error_class: Option<&str>,
    recovery_decision: Option<&str>,
    duration_ms: u64,
    usage: Option<&NormalizedUsage>,
) {
    let trace_usage = usage.filter(|u| u.has_any_tokens()).map(|u| TraceUsage {
        input_tokens: u.input_tokens.unwrap_or(0),
        output_tokens: u.output_tokens.unwrap_or(0),
        cached_input_tokens: u.cached_read_tokens.unwrap_or(0),
        reasoning_tokens: u.reasoning_tokens.unwrap_or(0),
    });
    emit_trace_event(&TraceEvent {
        session_id: ctx.parent.session_id.as_str().to_owned(),
        run_id: ctx.policy_run_id.to_owned(),
        logical_turn_id: logical_turn_id.max(1),
        agent_scope: sub_id.as_str().to_owned(),
        attempt_id: attempt_id.to_owned(),
        tool_call_id: None,
        connection_id: connection_id.map(str::to_owned),
        phase: phase.to_owned(),
        error_class: error_class.map(str::to_owned),
        recovery_decision: recovery_decision.map(str::to_owned),
        duration_ms,
        usage: trace_usage,
    });
}

#[allow(clippy::too_many_arguments)]
fn compile_subagent_attempt(
    ctx: &SubagentExecCtx<'_>,
    spec: &TargetSpec,
    system_prompt: &str,
    msgs: &[Value],
    tools: &Value,
    attempt_ctx: &AttemptContext,
    ledger: &RunBudgetLedger,
) -> Result<CompiledSubagentAttempt, AttemptError> {
    let mut extra_secrets: Vec<String> = ctx
        .parent
        .extensions
        .as_ref()
        .map(|ext| ext.secret_snapshot.values().cloned().collect())
        .unwrap_or_default();
    if let Some(key) = spec.credential.expose_secret() {
        extra_secrets.push(key.to_owned());
    }
    let working = if attempt_ctx.compacted {
        match super::super::compaction::compact_for_overflow_retry(
            msgs,
            super::super::EMERGENCY_COMPACT_KEEP_RECENT,
            &extra_secrets,
            "subagent",
            &ctx.cancel_handle.observer(),
        ) {
            Ok(compacted) => compacted,
            Err(super::super::compaction::CompactionError::SecretBlocked(reason)) => {
                let msg =
                    format!("Subagent reactive compaction blocked by secret policy: {reason}");
                let _ = ctx.events.send(AgentEvent::HarnessNotice(HarnessNotice {
                    kind: HarnessNoticeKind::SecretBlocked,
                    message: msg.clone(),
                }));
                return Err(AttemptError::Compile(msg));
            }
            Err(err) => {
                let msg = format!("Subagent reactive compaction failed closed: {err}");
                let _ = ctx.events.send(AgentEvent::HarnessNotice(HarnessNotice {
                    kind: HarnessNoticeKind::General,
                    message: msg.clone(),
                }));
                return Err(AttemptError::Compile(msg));
            }
        }
    } else {
        msgs.to_vec()
    };

    let conv = try_openai_messages_to_canonical_for_provider(&working, None)
        .map_err(AttemptError::Compile)?;
    let mut canonical = conv.messages;
    if attempt_ctx.strip_reasoning_content {
        strip_canonical_reasoning(&mut canonical);
    }

    let mut target = spec.target.clone();
    if attempt_ctx.strip_stream_options {
        target.capabilities.stream_usage = false;
    }

    let gw = ctx.parent.gateway.as_ref();
    let opts =
        CompileOptions {
            system_prompt: system_prompt.to_owned(),
            tools: tools.as_array().cloned().unwrap_or_default(),
            stream: false,
            reasoning_mode: ctx.parent.freehand.reasoning_effort.map(|effort| {
                ReasoningMode::Enabled {
                    effort: Some(effort),
                    budget_tokens: None,
                }
            }),
            stream_reasoning: gw.is_none_or(|g| g.stream_reasoning),
            enable_parallel_tool_calls: gw.is_none_or(|g| g.enable_parallel_tool_calls),
            generation: gw.map_or_else(Default::default, |g| g.generation.clone()),
            reasoning_effort: ctx.parent.freehand.reasoning_effort,
            stateless_responses: target.api_kind == ApiKind::OpenAiResponses,
            connection_id: spec.connection_id.clone(),
            max_output_tokens: spec.max_output_tokens,
            continuation: None,
            ..CompileOptions::default()
        };

    let mut compiled = ProviderAdapter::for_api_kind(target.api_kind)
        .compile_checked(&target, &canonical, &opts, None)
        .map_err(|err| AttemptError::Compile(err.to_string()))?;
    let body_text = serde_json::to_string(&compiled.body)
        .map_err(|err| AttemptError::Compile(format!("serialize compiled body: {err}")))?;
    match protect_outbound_text(&body_text, &extra_secrets, true) {
        SecretProtectionOutcome::Scrubbed {
            text,
            redacted_count,
        } => {
            if redacted_count > 0 || text != body_text {
                if let Ok(scrubbed_val) = serde_json::from_str::<Value>(&text) {
                    compiled.body = scrubbed_val;
                } else {
                    let reason = "Outbound request blocked by secret policy: scrubbed request JSON could not be reparsed".to_owned();
                    let _ = ctx.events.send(AgentEvent::HarnessNotice(HarnessNotice {
                        kind: HarnessNoticeKind::SecretBlocked,
                        message: reason.clone(),
                    }));
                    return Err(AttemptError::Compile(reason));
                }
            }
        }
        SecretProtectionOutcome::BlockOutbound { reason } => {
            let _ = ctx.events.send(AgentEvent::HarnessNotice(HarnessNotice {
                kind: HarnessNoticeKind::SecretBlocked,
                message: reason.clone(),
            }));
            return Err(AttemptError::Compile(format!(
                "Outbound request blocked by secret policy: {reason}"
            )));
        }
    }

    let estimated_tokens = estimate_tokens(&body_text).max(1);
    let reservation = ledger
        .reserve(estimated_tokens)
        .map_err(|err| AttemptError::Compile(err.to_string()))?;

    Ok(CompiledSubagentAttempt {
        target,
        compiled,
        spec: spec.clone(),
        estimated_tokens,
        reservation,
    })
}

struct CompleteFailureCtx<'a> {
    sub_id: &'a SubagentId,
    logical_turn: u64,
    attempt_id: &'a str,
    attempt_started: Instant,
    spec: &'a TargetSpec,
    attempt_ctx: &'a AttemptContext,
}

fn handle_complete_failure(
    ctx: &SubagentExecCtx<'_>,
    meta: &CompleteFailureCtx<'_>,
    failure: GatewayCallFailure,
    dispatched: bool,
    mut reservation: BudgetReservation,
    scratch: &RefCell<SubagentScratch>,
) -> AttemptResult<(CompletionResult, TargetSpec, u32)> {
    let mut boundary = ReplayBoundary::default();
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
        drop(reservation);
    }

    let err_class = error_class_label(&failure.error);
    emit_subagent_trace(
        ctx,
        meta.sub_id,
        meta.logical_turn,
        meta.attempt_id,
        meta.spec.connection_id.as_deref(),
        "model_request",
        Some(err_class),
        Some(&format!("{:?}", meta.attempt_ctx.send_kind)),
        u64::try_from(meta.attempt_started.elapsed().as_millis()).unwrap_or(u64::MAX),
        Some(&failure.partial.usage),
    );
    scratch.borrow_mut().last_error_class = Some(err_class.to_owned());
    AttemptResult::Failure {
        error: AttemptError::Gateway(failure.error),
        boundary,
        dispatched,
    }
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(super) fn execute_unified_subagent_turn(
    ctx: &SubagentExecCtx<'_>,
    gateway_handle: &GatewayRuntimeHandle,
    sub_id: &SubagentId,
    sub_turn: usize,
    system_prompt: &str,
    msgs: &[Value],
    tools: &Value,
    run_recovery_budget: &Mutex<RunRecoveryBudget>,
    budget_ledger: &RunBudgetLedger,
    child_usage: &mut RunUsage,
    rec: &mut SubagentRecord,
    start: Instant,
) -> SubagentModelOutcome {
    let remaining_budget =
        Duration::from_secs(SUBAGENT_TIMEOUT_SECS).saturating_sub(start.elapsed());
    if remaining_budget.is_zero() {
        return SubagentModelOutcome::Failed {
            activity: "Timed out",
            error: format!("Subagent stopped: time limit of {SUBAGENT_TIMEOUT_SECS}s exceeded."),
        };
    }

    let target_specs = snapshot_target_specs(ctx.parent);
    let target_source_kinds: Vec<ProviderSourceKind> =
        target_specs.iter().map(|s| s.source_kind).collect();
    let logical_turn = u64::try_from(sub_turn).unwrap_or(0).saturating_add(1);
    let client: &GatewayClient = &gateway_handle.inner.client;
    let coordinator = RecoveryCoordinator::new(
        LogicalRequestPolicy::default(),
        Arc::new(SystemClock),
        Arc::new(RingJitterSource),
        Instant::now() + remaining_budget,
    );
    let scratch = RefCell::new(SubagentScratch {
        compiled: None,
        last_error_class: None,
        policy_revoked: false,
    });

    let logical_res = coordinator.execute_logical_request(
        &target_source_kinds,
        run_recovery_budget,
        ctx.cancel_handle.token(),
        |attempt_ctx| {
            if ctx.cancel.load(Ordering::Relaxed) || ctx.cancel_handle.is_cancelled() {
                return Err(AttemptError::Gateway(GatewayError::Cancelled));
            }
            if !policy_generation_is_current(ctx.parent, ctx.pinned_generation) {
                scratch.borrow_mut().policy_revoked = true;
                return Err(AttemptError::Compile(
                    POLICY_CHANGED_TOOL_MESSAGE.to_owned(),
                ));
            }
            let spec = target_specs
                .get(attempt_ctx.target_index)
                .ok_or_else(|| AttemptError::Compile("target index out of bounds".to_owned()))?;
            let compiled = compile_subagent_attempt(
                ctx,
                spec,
                system_prompt,
                msgs,
                tools,
                attempt_ctx,
                budget_ledger,
            )?;
            scratch.borrow_mut().compiled = Some(compiled);
            Ok(())
        },
        |attempt_ctx| {
            if attempt_ctx.attempt_number > 1 {
                rec.activity = format!("Retrying (attempt {})...", attempt_ctx.attempt_number);
                update_active_subagent(ctx.events, ctx.active_subagents, rec);
            }
        },
        |attempt_ctx| {
            let Some(compiled_attempt) = scratch.borrow_mut().compiled.take() else {
                return AttemptResult::Failure {
                    error: AttemptError::Compile("missing compiled attempt".to_owned()),
                    boundary: ReplayBoundary::default(),
                    dispatched: false,
                };
            };
            let attempt_started = Instant::now();
            let attempt_id = format!(
                "{}:sub-{}:t{logical_turn}:a{}",
                ctx.policy_run_id,
                sub_id.as_str(),
                attempt_ctx.attempt_number
            );
            let spec = compiled_attempt.spec;
            let est_tokens = compiled_attempt.estimated_tokens;
            let mut reservation = compiled_attempt.reservation;
            let req = GatewayRequest {
                source_kind: spec.source_kind,
                target: compiled_attempt.target,
                compiled: compiled_attempt.compiled,
                credential: spec.credential.clone(),
                mode: DecodeMode::Complete,
                deadlines: DeadlineConfig {
                    idle_timeout: Some(Duration::from_secs(
                        ctx.parent.freehand.stream_stall_timeout_secs.max(1),
                    )),
                    overall_deadline: Some(remaining_budget),
                    ..DeadlineConfig::default()
                },
                retain_raw_body: false,
            };
            let _epoch_guard = if let Some(epoch) = ctx.parent.policy_epoch.as_ref() {
                match crate::gateway::handle::PolicyEpochRegistrationGuard::try_register(
                    epoch,
                    ctx.pinned_generation,
                    ctx.cancel_handle.token().clone(),
                ) {
                    Ok(guard) => Some(guard),
                    Err(_live_gen) => {
                        reservation.reconcile_observed(0);
                        scratch.borrow_mut().policy_revoked = true;
                        return AttemptResult::Failure {
                            error: AttemptError::PreWriteConnect(
                                POLICY_CHANGED_TOOL_MESSAGE.to_owned(),
                            ),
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
            match client.complete_with_partial(
                req,
                ctx.cancel_handle.token(),
                Arc::clone(&dispatched_flag),
            ) {
                Ok(comp_out) => match comp_out.decoded {
                    DecodedCompletion::Normalized(res) => {
                        if res.outcome.usage.has_any_tokens() {
                            reservation.reconcile_observed(res.outcome.usage.total_tokens());
                        } else {
                            reservation.reconcile_estimated(est_tokens);
                        }
                        emit_subagent_trace(
                            ctx,
                            sub_id,
                            logical_turn,
                            &attempt_id,
                            spec.connection_id.as_deref(),
                            "model_request",
                            None,
                            Some("succeeded"),
                            u64::try_from(attempt_started.elapsed().as_millis())
                                .unwrap_or(u64::MAX),
                            Some(&res.outcome.usage),
                        );
                        AttemptResult::Success((res, spec, attempt_ctx.attempt_number))
                    }
                    DecodedCompletion::Unrecognized { detail } => {
                        reservation.reconcile_observed(0);
                        emit_subagent_trace(
                            ctx,
                            sub_id,
                            logical_turn,
                            &attempt_id,
                            spec.connection_id.as_deref(),
                            "model_request",
                            Some("unrecognized_completion"),
                            Some("hard_stop"),
                            u64::try_from(attempt_started.elapsed().as_millis())
                                .unwrap_or(u64::MAX),
                            None,
                        );
                        AttemptResult::Failure {
                            error: AttemptError::Gateway(GatewayError::protocol(detail)),
                            boundary: ReplayBoundary::default(),
                            dispatched: true,
                        }
                    }
                },
                Err(failure) => handle_complete_failure(
                    ctx,
                    &CompleteFailureCtx {
                        sub_id,
                        logical_turn,
                        attempt_id: &attempt_id,
                        attempt_started,
                        spec: &spec,
                        attempt_ctx,
                    },
                    failure,
                    dispatched_flag.load(Ordering::Acquire),
                    reservation,
                    &scratch,
                ),
            }
        },
        |delay, cancel_tok| sleep_cancel(delay, cancel_tok, ctx.cancel),
    );

    let sc = scratch.into_inner();
    if sc.policy_revoked {
        return SubagentModelOutcome::PolicyRevoked(POLICY_CHANGED_TOOL_MESSAGE.to_owned());
    }

    let Some((res, winning_spec, accepted_attempt_1based)) = logical_res.value else {
        let is_cancelled = matches!(
            logical_res.outcome,
            RecoveryOutcome::CancelledPreDispatch | RecoveryOutcome::CancelledPostDispatch
        ) || ctx.cancel_handle.is_cancelled()
            || ctx.cancel.load(Ordering::Relaxed);
        emit_subagent_trace(
            ctx,
            sub_id,
            logical_turn,
            &format!(
                "{}:sub-{}:t{logical_turn}:terminal",
                ctx.policy_run_id,
                sub_id.as_str()
            ),
            target_specs
                .get(logical_res.target_index)
                .and_then(|s| s.connection_id.as_deref()),
            if is_cancelled {
                "turn_cancel"
            } else {
                "turn_error"
            },
            sc.last_error_class.as_deref(),
            Some(&format!("{:?}", logical_res.outcome)),
            u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX),
            None,
        );
        if is_cancelled {
            return SubagentModelOutcome::Cancelled;
        }
        let err = match &logical_res.last_error {
            Some(AttemptError::Compile(msg) | AttemptError::PreWriteConnect(msg)) => {
                scrub_text_with_registry(msg, &[])
            }
            Some(AttemptError::Gateway(e)) => e.to_string(),
            Some(AttemptError::IncompleteTools) => {
                "Subagent response ended with incomplete tool call fragments.".to_owned()
            }
            Some(AttemptError::OutcomeUnknown) => {
                "Subagent request ended in uncertain state; replay blocked.".to_owned()
            }
            None => format!("Subagent request stopped ({:?}).", logical_res.outcome),
        };
        return SubagentModelOutcome::Failed {
            activity: "Request failed",
            error: err,
        };
    };

    let attempt_idx = accepted_attempt_1based.saturating_sub(1);
    let eligible = matches!(
        res.outcome.execution_eligibility,
        ToolExecutionEligibility::Eligible
    );
    let tool_calls: Vec<Value> = if eligible {
        res.tool_calls
            .into_iter()
            .map(|tc| {
                let args_str = match tc.arguments {
                    ToolCallArguments::Parsed(val) => val.to_string(),
                    ToolCallArguments::InvalidRaw { raw, .. } => raw,
                };
                json!({
                    "id": tc.id,
                    "type": "function",
                    "function": {
                        "name": tc.name,
                        "arguments": args_str,
                    }
                })
            })
            .collect()
    } else {
        Vec::new()
    };

    let (in_tok, cached_tokens, out_tok, source, raw_usage_json) =
        if res.outcome.usage.has_any_tokens() {
            let prompt = res.outcome.usage.context_input_tokens();
            let cached = res.outcome.usage.cached_read_tokens.unwrap_or(0);
            let completion = res.outcome.usage.output_tokens.unwrap_or(0);
            let raw = serde_json::to_string(&res.outcome.usage.raw_json)
                .unwrap_or_else(|_| "{}".to_owned());
            (prompt, cached, completion, UsageSource::Provider, raw)
        } else {
            let est_in = estimate_tokens(&serde_json::to_string(msgs).unwrap_or_default());
            let est_out = estimate_tokens(&res.text).saturating_add(estimate_tokens(
                &serde_json::to_string(&tool_calls).unwrap_or_default(),
            ));
            child_usage.estimated = true;
            let raw = json!({
                "estimated": true,
                "prompt_tokens": est_in,
                "completion_tokens": est_out,
            })
            .to_string();
            (est_in, 0, est_out, UsageSource::Estimated, raw)
        };
    let sub_turn_cost = compute_priced_cost_usd(
        &ctx.parent.freehand,
        in_tok,
        cached_tokens,
        res.outcome.usage.cache_write_tokens,
        out_tok,
        res.outcome.usage.reasoning_tokens,
        winning_spec.pricing,
    );
    child_usage.input_tokens = child_usage.input_tokens.saturating_add(in_tok);
    child_usage.cached_tokens = child_usage.cached_tokens.saturating_add(cached_tokens);
    child_usage.output_tokens = child_usage.output_tokens.saturating_add(out_tok);
    child_usage.cost_usd += sub_turn_cost;
    if in_tok > 0 {
        child_usage.last_context_tokens = in_tok;
    }
    child_usage.turns = child_usage.turns.saturating_add(1);
    rec.tokens_used = child_usage.total_tokens();

    let provider_label = if winning_spec.target.provider_id.is_empty() {
        "unknown"
    } else {
        winning_spec.target.provider_id.as_str()
    };
    let model_name = if winning_spec.target.model_id.trim().is_empty() {
        ctx.parent.model.as_str()
    } else {
        winning_spec.target.model_id.as_str()
    };
    record_subagent_billed_usage_for_target(
        ctx.parent,
        rec.id.as_str(),
        provider_label,
        model_name,
        &BilledRequestUsage {
            run_id: ctx.policy_run_id,
            turn_index: logical_turn,
            attempt: attempt_idx,
            prompt_tokens: in_tok,
            completion_tokens: out_tok,
            cost_usd: sub_turn_cost,
            source,
            raw_usage_json,
        },
    );

    if let ToolExecutionEligibility::Blocked(reason) = res.outcome.execution_eligibility
        && res.refusal.is_none()
    {
        return SubagentModelOutcome::Failed {
            activity: "Blocked tool call",
            error: format!(
                "Subagent blocked tool execution due to unsafe or incomplete terminal state ({reason:?})."
            ),
        };
    }

    SubagentModelOutcome::Turn(SubagentModelTurn {
        content: res.text,
        refusal: res.refusal,
        tool_calls,
        finish_reason: Some(res.outcome.finish_reason),
        output_blocks: res.blocks,
        opaque_blocks: res.opaque_blocks,
        served_connection_id: winning_spec.connection_id,
        served_model_id: Some(model_name.to_owned()),
    })
}
