//! Unified async gateway main-agent turn execution (`ExecutionMode::Unified`).

use super::super::super::recovery::budgets::RunRecoveryBudget;
use super::super::super::recovery::coordinator::RecoveryCoordinator;
use super::super::super::recovery::{AttemptError, AttemptResult, ReplayBoundary};
use super::super::{
    AgentEvent, AgentExecutionState, BTreeMap, BashExecutor, ChatMessage, Duration,
    FreehandTurnConfig, IncrementalToolCommitter, Instant, MessageId, MessageRole, Mutex, Ordering,
    PermissionResponse, RunUsage, Sender, StreamAccum, StreamedToolCall, SubagentId,
    SubagentRecord, TurnRunContext, TurnState, batch, build_extension_tool_definitions,
    build_policy_request, check_host_budget, check_turn_guards, effective_initial_session_usage,
    emit_failure, emit_harness_notice, expected_trusted_inputs, finish_without_tool_calls,
    freehand_tool_definitions, initial_logical_turn_id, initial_transcript, new_id, now_ms,
    persist_run_instruction_bundle, read_transcript_revision, resolve_policy,
    skill_usable_for_trust, transcript_paths,
};
use super::attempt_dispatch::{
    AttemptScratch, TerminalTurnMeta, execute_single_attempt, finish_cancelled, finish_failed,
    handle_terminal_turn_failure, sleep_cancel_token,
};
use super::unified_helpers::{
    ProjectionAbort, StateEmitter, build_turn_projection, compile_attempt_request,
    emit_compile_notices, emit_unified_trace, new_budget_ledger,
    persist_non_tool_assistant_message, populate_stream_accum, snapshot_target_specs,
};
use crate::agent::{HarnessNotice, HarnessNoticeKind};
use crate::gateway::decoder::{ToolBlockReason, ToolExecutionEligibility};
use crate::gateway::handle::{CancelHandle, ExecutionMode, GatewayRuntimeHandle};
use crate::gateway::recovery_types::{LogicalRequestPolicy, RingJitterSource, SystemClock};
use crate::gateway::target::TargetSpec;
use openagent_protocol::SkillMode;
use std::cell::RefCell;
use std::sync::Arc;
use std::sync::mpsc::Receiver;

/// Executes a main-agent turn using the unified gateway runtime handle.
///
/// Fails closed if `config.gateway_handle` is `None` or if `execution_mode`
/// is not [`ExecutionMode::Unified`]; never falls back to legacy HTTP.
#[allow(clippy::too_many_lines)]
pub(in crate::session::freehand::turn) fn run_unified_turn(
    config: &FreehandTurnConfig,
    executor: &dyn BashExecutor,
    events: &Sender<AgentEvent>,
    decisions: &Receiver<PermissionResponse>,
    cancel: &CancelHandle,
) {
    let span = tracing::info_span!(
        "run_unified_turn",
        session_id = %config.session_id.as_str(),
        model = %config.model,
    );
    let _span_guard = span.enter();

    let execution_mode = config.execution_mode;
    let session_allowed = config.session_allowed.clone();
    let new_permanent_rules: Vec<String> = Vec::new();
    let run_id = config
        .run_id
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| new_id("run"));
    let run_usage = RunUsage {
        run_id: run_id.clone(),
        ..Default::default()
    };

    if execution_mode != ExecutionMode::Unified {
        emit_failure(
            events,
            MessageId::new(new_id("msg")),
            "Internal error: run_unified_turn invoked without ExecutionMode::Unified.".to_owned(),
            run_usage,
            session_allowed,
            new_permanent_rules,
        );
        return;
    }

    let Some(gateway_handle) = config.gateway_handle.as_ref() else {
        emit_failure(
            events,
            MessageId::new(new_id("msg")),
            "Unified execution mode requires a GatewayRuntimeHandle, but none was provided."
                .to_owned(),
            run_usage,
            session_allowed,
            new_permanent_rules,
        );
        return;
    };

    let target_specs = snapshot_target_specs(config);
    let overall_turn_timeout = config.freehand.turn_timeout_secs.map(Duration::from_secs);

    let mut policy_request = build_policy_request(config, &run_id, &session_allowed, now_ms());
    let initial_policy = resolve_policy(&policy_request);
    let pinned_generation = config
        .pinned_policy_generation
        .unwrap_or(initial_policy.generation);
    policy_request.previous_policy = Some(initial_policy.with_generation(pinned_generation));
    let initial_session_usage = effective_initial_session_usage(config);
    let active_subagents: Mutex<BTreeMap<SubagentId, SubagentRecord>> = Mutex::new(BTreeMap::new());
    let session_dir = config.resolved_session_dir();
    if let Err(err) = std::fs::create_dir_all(&session_dir) {
        emit_failure(
            events,
            MessageId::new(new_id("msg")),
            format!("Failed to create FREEHAND session directory: {err}"),
            run_usage,
            session_allowed,
            new_permanent_rules,
        );
        return;
    }

    let (transcript_path, backup_path) = transcript_paths(&session_dir);
    let (transcript, init_notices) = match initial_transcript(config, &transcript_path) {
        Ok(value) => value,
        Err(err) => {
            emit_failure(
                events,
                MessageId::new(new_id("msg")),
                err,
                run_usage,
                session_allowed,
                new_permanent_rules,
            );
            return;
        }
    };
    let bundle = match persist_run_instruction_bundle(config, &session_dir) {
        Ok(bundle) => bundle,
        Err(err) => {
            emit_harness_notice(
                events,
                &config.session_id,
                &config.model,
                format!("[harness] Instruction bundle not persisted: {err}"),
                None,
            );
            expected_trusted_inputs(config).assemble()
        }
    };
    for notice in init_notices {
        emit_harness_notice(events, &config.session_id, &config.model, notice, None);
    }

    let ext_ref = config.extensions.as_ref();
    let has_enabled_skills = ext_ref.is_some_and(|ext| {
        ext.skills.iter().any(|s| {
            s.enabled && !matches!(s.mode, SkillMode::Disabled) && skill_usable_for_trust(s, config)
        })
    });
    let (tools, resolved_mcp_tools) = match ext_ref {
        Some(ext) if !ext.mcp_statuses.is_empty() || has_enabled_skills => {
            build_extension_tool_definitions(&ext.mcp_statuses, has_enabled_skills)
        }
        _ => (freehand_tool_definitions(), Vec::new()),
    };
    let mut secret_values_owned: Vec<String> = ext_ref
        .map(|ext| ext.secret_snapshot.values().cloned().collect())
        .unwrap_or_default();
    if let Some(key) = config.api_key.as_ref().filter(|s| !s.is_empty()) {
        secret_values_owned.push(key.clone());
    }

    let transcript_revision = read_transcript_revision(&transcript_path).max(1);
    let next_logical_turn_id =
        initial_logical_turn_id(&transcript, config.sqlite_store.as_ref(), &run_id);
    let committer =
        IncrementalToolCommitter::new(transcript_revision, bundle.bundle_id().to_owned());

    let run_recovery_budget = Mutex::new(RunRecoveryBudget::default());
    let budget_ledger = new_budget_ledger(config, &initial_session_usage);

    let ctx = TurnRunContext {
        config,
        executor,
        events,
        decisions,
        cancel_handle: cancel,
        cancel: cancel.legacy_flag_ref(),
        client: None,
        endpoint: "",
        run_id: &run_id,
        pinned_generation,
        initial_session_usage: &initial_session_usage,
        active_subagents: &active_subagents,
        session_dir: &session_dir,
        transcript_path: &transcript_path,
        backup_path: &backup_path,
        bundle: &bundle,
        tools: &tools,
        resolved_mcp_tools: &resolved_mcp_tools,
        secret_values_owned: &secret_values_owned,
        max_retries: config.max_retries.min(4),
        context_limit: config.resolved_context_window_limit(),
        started: Instant::now(),
        run_recovery_budget: Some(&run_recovery_budget),
        budget_ledger: Some(&budget_ledger),
    };
    let state = TurnState {
        policy_request,
        session_allowed,
        new_permanent_rules,
        run_usage,
        transcript,
        turn: 0,
        last_batch_tool_ids: Vec::new(),
        stream_options_disabled: false,
        reasoning_content_stripped: false,
        overflow_compact_retried: false,
        emergency_compacted_this_turn: false,
        last_prompt_tokens_if_unmodified: None,
        transcript_revision,
        logical_turn_id: next_logical_turn_id,
        committer,
        consecutive_tool_failures: 0,
        last_tool_signature: None,
        repeated_tool_calls: 0,
        run_lease: None,
    };

    let mut state_emitter = StateEmitter::new(events);
    let mut context_cache = crate::harness::ContextCache::new();
    state_emitter.emit(AgentExecutionState::Preparing);

    run_turn_loop(
        &ctx,
        state,
        gateway_handle,
        &target_specs,
        overall_turn_timeout,
        &run_recovery_budget,
        &budget_ledger,
        &mut state_emitter,
        &mut context_cache,
    );
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn run_turn_loop<'a>(
    ctx: &TurnRunContext<'a>,
    mut state: TurnState,
    gateway_handle: &GatewayRuntimeHandle,
    target_specs: &[TargetSpec],
    overall_turn_timeout: Option<Duration>,
    run_recovery_budget: &Mutex<RunRecoveryBudget>,
    budget_ledger: &crate::session::freehand::recovery::budgets::RunBudgetLedger,
    state_emitter: &mut StateEmitter<'a>,
    context_cache: &mut crate::harness::ContextCache,
) {
    let cancel_obs = ctx.cancel_handle.observer();
    loop {
        state.run_usage.elapsed_secs = ctx.started.elapsed().as_secs();
        if let Some(guard) = state.run_lease.as_ref() {
            guard.heartbeat();
        }
        if ctx.cancel_handle.is_cancelled() || ctx.cancel.load(Ordering::Relaxed) {
            finish_cancelled(ctx, state, state_emitter, None);
            return;
        }
        let max_turns = u64::from(ctx.config.freehand.max_agent_turns);
        if max_turns > 0 && state.turn >= max_turns {
            finish_failed(
                ctx,
                state,
                state_emitter,
                MessageId::new(new_id("msg")),
                format!(
                    "FREEHAND stopped: reached the maximum of {max_turns} agent turns per run."
                ),
                false,
            );
            return;
        }
        let pre_combined = ctx.initial_session_usage.combined_with(&state.run_usage);
        if let Some(reason) = check_host_budget(&ctx.config.freehand, &pre_combined) {
            finish_failed(
                ctx,
                state,
                state_emitter,
                MessageId::new(new_id("msg")),
                reason,
                false,
            );
            return;
        }

        state_emitter.emit(AgentExecutionState::Preparing);
        let turn_started = Instant::now();
        let current_turn = state.turn.saturating_add(1);
        let msg_id = MessageId::new(new_id("msg"));
        let _ = ctx.events.send(AgentEvent::MessageStart(ChatMessage {
            id: msg_id.clone(),
            session_id: ctx.config.session_id.clone(),
            role: MessageRole::Assistant,
            content: String::new(),
            reasoning: None,
            tool_calls: Vec::new(),
            plan: Vec::new(),
            created_at: now_ms(),
            model: Some(ctx.config.model.clone()),
            error: None,
            is_streaming: true,
        }));

        let (projected_messages, is_proactively_compacted) =
            match build_turn_projection(ctx, &state.transcript, run_recovery_budget, &cancel_obs) {
                Ok(proj) => proj,
                Err(ProjectionAbort::Cancelled) => {
                    finish_cancelled(ctx, state, state_emitter, Some(msg_id));
                    return;
                }
                Err(ProjectionAbort::SecretBlocked(reason)) => {
                    let _ = ctx.events.send(AgentEvent::HarnessNotice(HarnessNotice {
                        kind: HarnessNoticeKind::SecretBlocked,
                        message: reason.clone(),
                    }));
                    finish_failed(
                        ctx,
                        state,
                        state_emitter,
                        msg_id,
                        format!("Proactive compaction blocked by secret policy: {reason}"),
                        false,
                    );
                    return;
                }
            };

        let turn_deadline = overall_turn_timeout.map_or_else(
            || turn_started + Duration::from_secs(86_400),
            |d| turn_started + d,
        );
        let coordinator = RecoveryCoordinator::new(
            LogicalRequestPolicy::default(),
            Arc::new(SystemClock),
            Arc::new(RingJitterSource),
            turn_deadline,
        );
        let scratch = RefCell::new(AttemptScratch {
            compiled: None,
            last_partial: None,
            last_target_index: 0,
            last_error_class: None,
            secret_blocked_reason: None,
            state_emitter: StateEmitter::new(ctx.events),
            context_cache: std::mem::take(context_cache),
        });
        if let Some(last) = state_emitter.current() {
            scratch.borrow_mut().state_emitter.note_external(last);
        }
        let primary_streaming = target_specs
            .first()
            .is_some_and(|s| s.target.capabilities.streaming);
        let effective_specs: Vec<&TargetSpec> = target_specs
            .iter()
            .enumerate()
            .filter(|(idx, spec)| {
                let keep = *idx == 0 || !primary_streaming || spec.target.capabilities.streaming;
                if !keep {
                    emit_harness_notice(
                        ctx.events,
                        &ctx.config.session_id,
                        &spec.target.model_id,
                        String::new(),
                        Some(format!(
                            "Skipped non-streaming fallback target {} ({}) on streaming request.",
                            spec.target.provider_id, spec.target.model_id
                        )),
                    );
                }
                keep
            })
            .map(|(_, spec)| spec)
            .collect();
        let target_source_kinds: Vec<openagent_protocol::ProviderSourceKind> =
            effective_specs.iter().map(|s| s.source_kind).collect();

        let logical_res = coordinator.execute_logical_request(
            &target_source_kinds,
            run_recovery_budget,
            ctx.cancel_handle.token(),
            |attempt_ctx| {
                let spec = effective_specs
                    .get(attempt_ctx.target_index)
                    .ok_or_else(|| {
                        AttemptError::Compile("target index out of bounds".to_owned())
                    })?;
                let mut sc = scratch.borrow_mut();
                match compile_attempt_request(
                    ctx,
                    spec,
                    &projected_messages,
                    attempt_ctx,
                    is_proactively_compacted,
                    state.transcript_revision,
                    &mut sc.context_cache,
                    budget_ledger,
                ) {
                    Ok(compiled) => {
                        sc.compiled = Some(compiled);
                        Ok(())
                    }
                    Err(err) => {
                        if let AttemptError::Compile(ref msg) = err
                            && msg.contains("secret policy")
                        {
                            sc.secret_blocked_reason = Some(msg.clone());
                        }
                        Err(err)
                    }
                }
            },
            |attempt_ctx| {
                if attempt_ctx.attempt_number > 1 {
                    scratch
                        .borrow_mut()
                        .state_emitter
                        .emit(AgentExecutionState::Recovering);
                }
            },
            |attempt_ctx| {
                let (compiled, spec) = {
                    let mut sc = scratch.borrow_mut();
                    let Some(compiled) = sc.compiled.take() else {
                        return AttemptResult::Failure {
                            error: AttemptError::Compile("missing compiled attempt".to_owned()),
                            boundary: ReplayBoundary::default(),
                            dispatched: false,
                        };
                    };
                    let Some(spec) = effective_specs.get(attempt_ctx.target_index) else {
                        return AttemptResult::Failure {
                            error: AttemptError::Compile("missing target spec".to_owned()),
                            boundary: ReplayBoundary::default(),
                            dispatched: false,
                        };
                    };
                    (compiled, *spec)
                };
                execute_single_attempt(
                    ctx,
                    &state,
                    current_turn,
                    &msg_id,
                    &gateway_handle.inner.client,
                    spec,
                    primary_streaming,
                    compiled,
                    attempt_ctx,
                    overall_turn_timeout,
                    &scratch,
                )
            },
            |delay, cancel_tok| {
                scratch
                    .borrow_mut()
                    .state_emitter
                    .emit(AgentExecutionState::Recovering);
                sleep_cancel_token(delay, cancel_tok)
            },
        );

        let mut sc = scratch.into_inner();
        *context_cache = std::mem::take(&mut sc.context_cache);
        state_emitter.sync_from(&sc.state_emitter);

        if let Some(mut model_resp) = logical_res.value {
            let winning_spec = effective_specs
                .get(logical_res.target_index)
                .copied()
                .unwrap_or(&target_specs[0]);
            emit_compile_notices(
                ctx,
                &winning_spec.target.model_id,
                winning_spec.target.api_kind,
                &model_resp.diagnostics,
                &model_resp.representations,
                &model_resp.omitted_blocks,
            );
            if logical_res.target_index > 0 {
                let primary = &target_specs[0].target;
                emit_harness_notice(
                    ctx.events,
                    &ctx.config.session_id,
                    &winning_spec.target.model_id,
                    String::new(),
                    Some(format!(
                        "Fallback: {} ({}) switched to {} ({}).",
                        primary.provider_id,
                        primary.model_id,
                        winning_spec.target.provider_id,
                        winning_spec.target.model_id
                    )),
                );
            }

            let mut accum = StreamAccum::new();
            populate_stream_accum(
                &mut accum,
                &mut model_resp,
                winning_spec,
                logical_res.budget.attempts_used.saturating_sub(1),
            );
            let mut tool_calls: Vec<StreamedToolCall> = std::mem::take(&mut accum.tool_calls_map)
                .into_values()
                .collect();
            for call in &mut tool_calls {
                if call.id.is_empty() {
                    call.id = new_id("call");
                }
                if call.raw_arguments.is_none() && call.arguments.trim().is_empty() {
                    "{}".clone_into(&mut call.arguments);
                }
            }
            let (footer, turn_token_total) = super::super::usage_billing::account_turn_usage(
                ctx,
                &mut state,
                current_turn,
                &accum,
                &tool_calls,
            );
            let combined = ctx.initial_session_usage.combined_with(&state.run_usage);
            if let Some(reason) = check_host_budget(&ctx.config.freehand, &combined) {
                finish_failed(ctx, state, state_emitter, msg_id, reason, false);
                return;
            }
            if let ToolExecutionEligibility::Blocked(reason) = accum.execution_eligibility {
                if let Err(err) = persist_non_tool_assistant_message(
                    ctx,
                    &mut state,
                    &accum.content,
                    &accum.reasoning,
                    (!accum.refusal.trim().is_empty()).then_some(accum.refusal.as_str()),
                    &accum.output_blocks,
                    &accum.opaque_blocks,
                    accum.served_connection_id.as_deref(),
                    accum.served_model_override.as_deref(),
                ) {
                    finish_failed(ctx, state, state_emitter, msg_id, err, false);
                    return;
                }
                let detail = if reason == ToolBlockReason::Refusal
                    && !accum.refusal.trim().is_empty()
                {
                    format!(
                        "Model refused the request: {} ({} tool call(s) were not executed.)",
                        crate::secrets::scrub_text_with_registry(
                            accum.refusal.trim(),
                            ctx.secret_values_owned,
                        ),
                        tool_calls.len()
                    )
                } else {
                    format!(
                        "Response blocked due to unsafe or incomplete terminal state ({reason:?}); {} tool call(s) were not executed.",
                        tool_calls.len()
                    )
                };
                emit_unified_trace(
                    ctx,
                    state.logical_turn_id,
                    &format!("t{current_turn}:blocked"),
                    winning_spec.connection_id.as_deref(),
                    "turn_blocked",
                    Some(&format!("{reason:?}")),
                    Some("hard_stop"),
                    u64::try_from(turn_started.elapsed().as_millis()).unwrap_or(u64::MAX),
                    Some(&model_resp.usage),
                );
                finish_failed(ctx, state, state_emitter, msg_id, detail, false);
                return;
            }
            if tool_calls.is_empty() {
                let _ = ctx.events.send(AgentEvent::MessageEnd {
                    message_id: msg_id.clone(),
                    error: None,
                });
                state_emitter.note_external(AgentExecutionState::Completed);
                finish_without_tool_calls(ctx, state, msg_id, &accum);
                return;
            }
            if let Some(reason) = check_turn_guards(ctx, turn_token_total, turn_started) {
                finish_failed(ctx, state, state_emitter, msg_id, reason, false);
                return;
            }
            let _ = ctx.events.send(AgentEvent::MessageEnd {
                message_id: msg_id.clone(),
                error: None,
            });
            if matches!(
                batch::execute_tool_batch(
                    ctx,
                    &mut state,
                    &msg_id,
                    &tool_calls,
                    &accum,
                    &footer,
                    turn_started,
                ),
                batch::BatchOutcome::Stop
            ) {
                return;
            }
            state.logical_turn_id = state.logical_turn_id.saturating_add(1);
            continue;
        }

        handle_terminal_turn_failure(
            ctx,
            state,
            state_emitter,
            TerminalTurnMeta {
                msg_id,
                current_turn,
                turn_started,
            },
            &effective_specs,
            sc,
            &logical_res,
        );
        return;
    }
}
