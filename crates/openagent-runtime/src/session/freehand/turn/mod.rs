//! Orchestration loop and phase helpers for [`run_freehand_turn`].

mod state;
pub(in crate::session::freehand) mod stream;
mod tool;
mod usage_billing;

#[cfg(test)]
pub(super) use stream::gateway::emit_omitted_block_notices;

#[cfg(test)]
pub(super) fn run_tool_batch_for_test(
    config: &FreehandTurnConfig,
    executor: &dyn BashExecutor,
    tool_calls: &[StreamedToolCall],
) -> (bool, Vec<AgentEvent>, Value) {
    let run_id = "run_batch_test";
    let session_dir = config.resolved_session_dir();
    let _ = std::fs::create_dir_all(&session_dir);
    let (transcript_path, backup_path) = transcript_paths(&session_dir);
    let initial = json!([{ "role": "user", "content": "test batch" }]);
    let _ = atomic_write_json(&transcript_path, &initial);
    let (events_tx, events_rx) = std::sync::mpsc::channel();
    let (_perm_tx, perm_rx) = std::sync::mpsc::channel();
    let cancel_handle = crate::gateway::handle::CancelHandle::new();
    let active_subagents = Mutex::new(BTreeMap::new());
    let policy_request = build_policy_request(config, run_id, &config.session_allowed, now_ms());
    let initial_policy = resolve_policy(&policy_request);
    let pinned_generation = config
        .pinned_policy_generation
        .unwrap_or(initial_policy.generation);
    let bundle = expected_trusted_inputs(config).assemble();
    let tools = freehand_tool_definitions();
    let client = reqwest::blocking::Client::new();
    let initial_session_usage = SessionUsage::default();
    let endpoint = "http://127.0.0.1:0/v1/chat/completions";
    let ctx = TurnRunContext {
        config,
        executor,
        events: &events_tx,
        decisions: &perm_rx,
        cancel_handle: &cancel_handle,
        cancel: cancel_handle.legacy_flag_ref(),
        client: Some(&client),
        endpoint,
        run_id,
        pinned_generation,
        initial_session_usage: &initial_session_usage,
        active_subagents: &active_subagents,
        session_dir: &session_dir,
        transcript_path: &transcript_path,
        backup_path: &backup_path,
        bundle: &bundle,
        tools: &tools,
        resolved_mcp_tools: &[],
        secret_values_owned: &[],
        max_retries: 0,
        context_limit: DEFAULT_CONTEXT_WINDOW_LIMIT,
        started: Instant::now(),
        run_recovery_budget: None,
        budget_ledger: None,
    };
    let mut state = TurnState {
        policy_request,
        session_allowed: config.session_allowed.clone(),
        new_permanent_rules: Vec::new(),
        run_usage: RunUsage {
            run_id: run_id.to_owned(),
            ..Default::default()
        },
        transcript: initial,
        turn: 1,
        last_batch_tool_ids: Vec::new(),
        stream_options_disabled: false,
        reasoning_content_stripped: false,
        overflow_compact_retried: false,
        emergency_compacted_this_turn: false,
        last_prompt_tokens_if_unmodified: None,
        transcript_revision: 1,
        logical_turn_id: 1,
        committer: IncrementalToolCommitter::new(1, bundle.bundle_id().to_owned()),
        consecutive_tool_failures: 0,
        last_tool_signature: None,
        repeated_tool_calls: 0,
        run_lease: None,
    };
    let accum = StreamAccum::new();
    let msg_id = MessageId::new("msg_batch_test");
    let outcome = batch::execute_tool_batch(
        &ctx,
        &mut state,
        &msg_id,
        tool_calls,
        &accum,
        "[harness] turn 1",
        Instant::now(),
    );
    drop(events_tx);
    let events = events_rx.try_iter().collect();
    (
        matches!(outcome, batch::BatchOutcome::Continue),
        events,
        state.transcript,
    )
}

use super::*;
use state::{
    StreamAccum, TurnRunContext, TurnState, cancel_run, check_turn_guards, fail_run,
    maybe_emergency_compact,
};
use stream::gateway::run_gateway_stream;
use stream::http::{HttpStreamOutcome, open_openai_stream};
use stream::sse::{SseOutcome, read_openai_sse_stream};
use tool::batch;
use usage_billing::{account_turn_usage, finish_without_tool_calls};

/// Runs one FREEHAND turn with editable transcript memory, permission gating, and host hard budgets.
#[allow(clippy::too_many_lines)]
pub fn run_freehand_turn(
    config: &FreehandTurnConfig,
    executor: &dyn BashExecutor,
    events: &Sender<AgentEvent>,
    decisions: &Receiver<PermissionResponse>,
    cancel: &crate::gateway::handle::CancelHandle,
) {
    let execution_mode = config.execution_mode;
    if execution_mode == crate::gateway::handle::ExecutionMode::Unified {
        stream::unified::run_unified_turn(config, executor, events, decisions, cancel);
        return;
    }
    let span = tracing::info_span!(
        "run_freehand_turn",
        session_id = %config.session_id.as_str(),
        model = %config.model,
    );
    let _span_guard = span.enter();
    let session_allowed = config.session_allowed.clone();
    let new_permanent_rules: Vec<String> = Vec::new();
    let run_id = config
        .run_id
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| new_id("run"));
    let mut policy_request = build_policy_request(config, &run_id, &session_allowed, now_ms());
    let initial_policy = resolve_policy(&policy_request);
    let pinned_generation = config
        .pinned_policy_generation
        .unwrap_or(initial_policy.generation);
    policy_request.previous_policy = Some(initial_policy.with_generation(pinned_generation));
    let initial_session_usage = effective_initial_session_usage(config);
    let run_usage = RunUsage {
        run_id: run_id.clone(),
        ..Default::default()
    };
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
    let client = match build_stream_client() {
        Ok(client) => client,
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
    let _ = events.send(AgentEvent::StateChange(AgentExecutionState::Preparing));
    let endpoint = format!("{}/chat/completions", normalize_api_base(&config.base_url));
    let ext_ref = config.extensions.as_ref();
    let has_enabled_skills = ext_ref.is_some_and(|ext| {
        ext.skills.iter().any(|s| {
            s.enabled && !matches!(s.mode, SkillMode::Disabled) && skill_usable_for_trust(s, config)
        })
    });
    let (tools, resolved_mcp_tools): (Value, Vec<ResolvedMcpTool>) = match ext_ref {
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
    let ctx = TurnRunContext {
        config,
        executor,
        events,
        decisions,
        cancel_handle: cancel,
        cancel: cancel.legacy_flag_ref(),
        client: Some(&client),
        endpoint: &endpoint,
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
        run_recovery_budget: None,
        budget_ledger: None,
    };
    let mut state = TurnState {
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
    let mut context_cache = crate::harness::ContextCache::new();
    let mut cached_compile_inputs: Option<(
        u64,
        String,
        Value,
        Vec<crate::harness::MessageOrigin>,
    )> = None;

    loop {
        state.run_usage.elapsed_secs = ctx.started.elapsed().as_secs();
        if let Some(guard) = state.run_lease.as_ref() {
            guard.heartbeat();
        }
        if ctx.cancel.load(Ordering::Relaxed) {
            cancel_run(&ctx, state, None);
            return;
        }
        let max_turns = u64::from(ctx.config.freehand.max_agent_turns);
        if max_turns > 0 && state.turn >= max_turns {
            fail_run(
                &ctx,
                state,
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
            fail_run(&ctx, state, MessageId::new(new_id("msg")), reason, false);
            return;
        }
        maybe_emergency_compact(&ctx, &mut state);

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
        let bundle_id = ctx.bundle.bundle_id().to_owned();
        let (envelope, origins) = match cached_compile_inputs.take() {
            Some((rev, id, env, orig)) if rev == state.transcript_revision && id == bundle_id => {
                (env, orig)
            }
            _ => prepare_compile_inputs(
                ctx.bundle,
                &state.transcript,
                state.transcript_revision,
                ctx.run_id,
            ),
        };
        let request_messages = compile_with_context_cache(
            &mut context_cache,
            ctx.bundle,
            &envelope,
            &origins,
            state.transcript_revision,
            &state.transcript,
        );
        cached_compile_inputs = Some((state.transcript_revision, bundle_id, envelope, origins));

        let mut accum = StreamAccum::new();
        let use_gateway_transport = ctx.config.gateway.as_ref().is_some_and(|gw| {
            gw.api_kind != openagent_protocol::messages::ApiKind::OpenAiChatCompletions
                || !gw.fallback_targets.is_empty()
        });
        if use_gateway_transport && let Some(gw) = ctx.config.gateway.as_ref() {
            match run_gateway_stream(&ctx, gw, &request_messages, &msg_id, &mut accum) {
                Ok(true) => {
                    cancel_run(&ctx, state, Some(msg_id));
                    return;
                }
                Ok(false) => {}
                Err(err) => {
                    fail_run(&ctx, state, msg_id, err, false);
                    return;
                }
            }
        } else {
            let resp = match open_openai_stream(&ctx, &mut state, &request_messages, &msg_id) {
                HttpStreamOutcome::Response(resp, attempt) => {
                    accum.accepted_attempt = attempt;
                    resp
                }
                HttpStreamOutcome::RetryTurn => continue,
                HttpStreamOutcome::Cancelled => {
                    cancel_run(&ctx, state, Some(msg_id));
                    return;
                }
                HttpStreamOutcome::PostToolRejected(rejected) => {
                    fail_run(&ctx, state, msg_id, rejected.to_user_message(), false);
                    return;
                }
                HttpStreamOutcome::Failed(err) => {
                    fail_run(&ctx, state, msg_id, err, false);
                    return;
                }
            };
            match read_openai_sse_stream(&ctx, resp, &msg_id, &mut accum) {
                SseOutcome::Complete => {}
                SseOutcome::Cancelled => {
                    cancel_run(&ctx, state, Some(msg_id));
                    return;
                }
                SseOutcome::Failed(err) => {
                    fail_run(&ctx, state, msg_id, err, false);
                    return;
                }
            }
        }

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
        let (footer, turn_token_total) =
            account_turn_usage(&ctx, &mut state, current_turn, &accum, &tool_calls);
        let combined = ctx.initial_session_usage.combined_with(&state.run_usage);
        if let Some(reason) = check_host_budget(&ctx.config.freehand, &combined) {
            fail_run(&ctx, state, msg_id, reason, false);
            return;
        }
        if let crate::gateway::decoder::ToolExecutionEligibility::Blocked(reason) =
            accum.execution_eligibility
        {
            let detail = if reason == crate::gateway::decoder::ToolBlockReason::Refusal
                && !accum.refusal.trim().is_empty()
            {
                format!(
                    "Model refused the request: {} ({} tool call(s) were not executed.)",
                    crate::secrets::redact_secrets(accum.refusal.trim()),
                    tool_calls.len()
                )
            } else {
                format!(
                    "Response blocked due to unsafe or incomplete terminal state ({reason:?}); {} tool call(s) were not executed.",
                    tool_calls.len()
                )
            };
            fail_run(&ctx, state, msg_id, detail, false);
            return;
        }
        if tool_calls.is_empty() {
            let _ = ctx.events.send(AgentEvent::MessageEnd {
                message_id: msg_id.clone(),
                error: None,
            });
            finish_without_tool_calls(&ctx, state, msg_id, &accum);
            return;
        }
        if let Some(reason) = check_turn_guards(&ctx, turn_token_total, turn_started) {
            fail_run(&ctx, state, msg_id, reason, false);
            return;
        }
        let _ = ctx.events.send(AgentEvent::MessageEnd {
            message_id: msg_id.clone(),
            error: None,
        });
        if matches!(
            batch::execute_tool_batch(
                &ctx,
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
    }
}
