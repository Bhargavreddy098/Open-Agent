use super::super::POLICY_CHANGED_TOOL_MESSAGE;
use super::super::persistence::{
    IncrementalToolCommitter, ToolMessageMetadata, ToolOutcomeKind, make_execution_key,
};
use super::super::policy::policy_generation_is_current;
use super::super::recovery::budgets::{RunBudgetLedger, RunRecoveryBudget};
use super::super::{
    Duration, Instant, Mutex, Ordering, Path, PathBuf, RunUsage, SUBAGENT_MAX_CONSECUTIVE_FAILURES,
    SUBAGENT_MAX_REPEATED_CALLS, SUBAGENT_MAX_TOKENS, SUBAGENT_MAX_TURNS, SUBAGENT_TIMEOUT_SECS,
    SubagentExecCtx, SubagentId, SubagentMode, SubagentRecord, SubagentRunResult, SubagentStatus,
    Value, append_tool_message_with_outcome, atomic_write_json, build_client, check_host_budget,
    finish_subagent, json, normalize_api_base, now_ms, run_subagent_bash,
    subagent_tool_call_signature, update_active_subagent,
};
use super::bash::SubagentBashOutcome;
use super::legacy_call::execute_legacy_subagent_turn;
use super::request::{
    SubagentBatchOutcome, build_subagent_assistant_message, prepare_subagent_tool_batch,
};
use super::unified_call::execute_unified_subagent_turn;
use crate::db::AttemptState;
use crate::gateway::handle::ExecutionMode;

pub(super) struct SubagentModelTurn {
    pub(super) content: String,
    pub(super) refusal: Option<String>,
    pub(super) tool_calls: Vec<Value>,
    pub(super) finish_reason: Option<crate::gateway::FinishReason>,
    pub(super) output_blocks: Vec<crate::gateway::accumulate::OutputBlock>,
    pub(super) opaque_blocks: Vec<openagent_protocol::messages::OpaqueBlock>,
    pub(super) served_connection_id: Option<String>,
    pub(super) served_model_id: Option<String>,
}

pub(super) enum SubagentModelOutcome {
    Turn(SubagentModelTurn),
    Cancelled,
    PolicyRevoked(String),
    Failed {
        activity: &'static str,
        error: String,
    },
}

#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(crate) fn run_bounded_subagent(
    ctx: &SubagentExecCtx<'_>,
    sub_id: &SubagentId,
    role: &str,
    task: &str,
    mode: SubagentMode,
    workspace_root: &Path,
    worktree_path: Option<PathBuf>,
    worktree_branch: Option<String>,
) -> SubagentRunResult {
    let start = Instant::now();
    let child_session_dir = ctx.session_dir.join("subagents").join(sub_id.as_str());
    let mut child_usage = RunUsage {
        run_id: sub_id.as_str().to_owned(),
        ..Default::default()
    };
    let rec = SubagentRecord {
        id: sub_id.clone(),
        session_id: ctx.parent.session_id.clone(),
        role: role.to_owned(),
        task: task.to_owned(),
        status: SubagentStatus::Starting,
        activity: "Starting subagent...".to_owned(),
        output: None,
        error: None,
        started_at: now_ms(),
        duration_ms: None,
        tokens_used: 0,
        tool_calls_count: 0,
    };
    update_active_subagent(ctx.events, ctx.active_subagents, &rec);
    let mut rec = rec;

    let is_unified = ctx.parent.execution_mode == ExecutionMode::Unified;
    if is_unified && ctx.parent.gateway_handle.is_none() {
        return finish_subagent(
            ctx.events,
            ctx.active_subagents,
            rec,
            SubagentStatus::Failed,
            "Launch failed",
            None,
            Some(
                "Unified execution mode requires a GatewayRuntimeHandle, but none was provided."
                    .to_owned(),
            ),
            child_usage,
            start,
            worktree_path,
            worktree_branch,
        );
    }

    if let Err(err) = std::fs::create_dir_all(&child_session_dir) {
        return finish_subagent(
            ctx.events,
            ctx.active_subagents,
            rec,
            SubagentStatus::Failed,
            "Session setup failed",
            None,
            Some(format!("Failed to create subagent session dir: {err}")),
            child_usage,
            start,
            worktree_path,
            worktree_branch,
        );
    }

    let legacy_client = if is_unified {
        None
    } else {
        match build_client(45) {
            Ok(c) => Some(c),
            Err(e) => {
                return finish_subagent(
                    ctx.events,
                    ctx.active_subagents,
                    rec,
                    SubagentStatus::Failed,
                    "Launch failed",
                    None,
                    Some(e),
                    child_usage,
                    start,
                    worktree_path,
                    worktree_branch,
                );
            }
        }
    };

    let endpoint = format!(
        "{}/chat/completions",
        normalize_api_base(&ctx.parent.base_url)
    );
    let tools =
        super::request::subagent_tool_definitions_for_mode(matches!(mode, SubagentMode::Write));
    let mode_label = match mode {
        SubagentMode::Write => "write (scoped to assigned workspace/worktree)",
        _ => "read-only (mutating bash commands are blocked)",
    };
    let subagent_system_prompt = format!(
        "You are a focused bounded subagent with role `{role}` ({mode_label}) working inside `{}`. \
         Use `bash` only when allowed by policy. Never spawn another subagent. \
         Return a concise, grounded summary of findings.",
        workspace_root.display()
    );
    let mut msgs = vec![
        json!({ "role": "system", "content": subagent_system_prompt }),
        json!({ "role": "user", "content": task.to_owned() }),
    ];
    let child_transcript_path = child_session_dir.join("transcript.json");
    if let Err(err) = atomic_write_json(&child_transcript_path, &Value::Array(msgs.clone())) {
        return finish_subagent(
            ctx.events,
            ctx.active_subagents,
            rec,
            SubagentStatus::Failed,
            "Transcript init failed",
            None,
            Some(format!("Failed to persist subagent transcript: {err}")),
            child_usage,
            start,
            worktree_path,
            worktree_branch,
        );
    }

    rec.status = SubagentStatus::Running;
    "Running...".clone_into(&mut rec.activity);
    update_active_subagent(ctx.events, ctx.active_subagents, &rec);

    // Standalone fallback budgets are used only by direct unit callers; Unified
    // turns always supply the parent run's shared recovery budget and token ledger.
    let fallback_recovery_budget = Mutex::new(RunRecoveryBudget::default());
    let fallback_ledger = if ctx.parent.freehand.max_session_tokens == 0 {
        RunBudgetLedger::new(0)
    } else {
        let baseline = super::super::usage::effective_initial_session_usage(ctx.parent);
        RunBudgetLedger::new(
            ctx.parent
                .freehand
                .max_session_tokens
                .saturating_sub(baseline.total_tokens)
                .max(1),
        )
    };
    let recovery_budget = ctx.run_recovery_budget.unwrap_or(&fallback_recovery_budget);
    let budget_ledger = ctx.budget_ledger.unwrap_or(&fallback_ledger);

    let token_ceiling = if ctx.parent.freehand.max_session_tokens > 0 {
        ctx.parent
            .freehand
            .max_session_tokens
            .min(SUBAGENT_MAX_TOKENS)
    } else {
        SUBAGENT_MAX_TOKENS
    };
    let mut consecutive_failures = 0u32;
    let mut last_signature: Option<String> = None;
    let mut repeated_calls = 0u32;
    let mut subagent_committer = IncrementalToolCommitter::new(0, String::new());

    let mut scrub_extras: Vec<String> = ctx
        .parent
        .extensions
        .as_ref()
        .map(|ext| ext.secret_snapshot.values().cloned().collect())
        .unwrap_or_default();
    if let Some(k) = ctx.parent.api_key.as_deref().filter(|k| !k.is_empty()) {
        scrub_extras.push(k.to_owned());
    }
    let scrub =
        |raw: &str| -> String { crate::secrets::scrub_text_with_registry(raw, &scrub_extras) };
    let record_ledger = |usage: &RunUsage| {
        if let Ok(mut ledger) = ctx.shared_budget.lock() {
            ledger.apply_run(usage);
        }
    };

    macro_rules! finish {
        ($status:expr, $activity:expr, $output:expr, $error:expr) => {{
            child_usage.elapsed_secs = start.elapsed().as_secs();
            record_ledger(&child_usage);
            finish_subagent(
                ctx.events,
                ctx.active_subagents,
                rec,
                $status,
                $activity,
                $output,
                $error,
                child_usage,
                start,
                worktree_path,
                worktree_branch,
            )
        }};
    }

    for sub_turn in 0..SUBAGENT_MAX_TURNS {
        if ctx.cancel.load(Ordering::Relaxed) || ctx.cancel_handle.is_cancelled() {
            return finish!(
                SubagentStatus::Cancelled,
                "Cancelled",
                None,
                Some("Subagent cancelled.".to_owned())
            );
        }
        if !policy_generation_is_current(ctx.parent, ctx.pinned_generation) {
            return finish!(
                SubagentStatus::Failed,
                "Policy revoked",
                None,
                Some(POLICY_CHANGED_TOOL_MESSAGE.to_owned())
            );
        }
        if start.elapsed() >= Duration::from_secs(SUBAGENT_TIMEOUT_SECS) {
            let reason =
                format!("Subagent stopped: time limit of {SUBAGENT_TIMEOUT_SECS}s exceeded.");
            return finish!(SubagentStatus::Failed, "Timed out", None, Some(reason));
        }
        if child_usage.total_tokens() >= token_ceiling {
            let reason = format!(
                "Subagent stopped: token budget of {token_ceiling} tokens reached ({} used).",
                child_usage.total_tokens()
            );
            return finish!(SubagentStatus::Failed, "Token budget", None, Some(reason));
        }
        if let Ok(ledger) = ctx.shared_budget.lock() {
            let projected = ledger.combined_with(&child_usage);
            if let Some(reason) = check_host_budget(&ctx.parent.freehand, &projected) {
                drop(ledger);
                return finish!(SubagentStatus::Failed, "Session budget", None, Some(reason));
            }
        }

        let model_outcome = if let Some(gw_handle) = ctx.parent.gateway_handle.as_ref()
            && is_unified
        {
            execute_unified_subagent_turn(
                ctx,
                gw_handle,
                sub_id,
                sub_turn,
                &subagent_system_prompt,
                &msgs,
                &tools,
                recovery_budget,
                budget_ledger,
                &mut child_usage,
                &mut rec,
                start,
            )
        } else if let Some(client) = legacy_client.as_ref() {
            execute_legacy_subagent_turn(
                ctx,
                client,
                &endpoint,
                sub_turn,
                &msgs,
                &tools,
                &mut child_usage,
                &mut rec,
            )
        } else {
            SubagentModelOutcome::Failed {
                activity: "Launch failed",
                error: "Missing gateway runtime handle in Unified mode.".to_owned(),
            }
        };

        let mut model_turn = match model_outcome {
            SubagentModelOutcome::Turn(t) => t,
            SubagentModelOutcome::Cancelled => {
                return finish!(
                    SubagentStatus::Cancelled,
                    "Cancelled",
                    None,
                    Some("Subagent cancelled.".to_owned())
                );
            }
            SubagentModelOutcome::PolicyRevoked(msg) => {
                return finish!(SubagentStatus::Failed, "Policy revoked", None, Some(msg));
            }
            SubagentModelOutcome::Failed { activity, error } => {
                return finish!(SubagentStatus::Failed, activity, None, Some(error));
            }
        };

        if let Some(refusal_text) = &model_turn.refusal {
            return finish!(
                SubagentStatus::Failed,
                "Refused",
                None,
                Some(scrub(&format!("Subagent refused: {refusal_text}")))
            );
        }
        if model_turn.tool_calls.is_empty() {
            if !matches!(
                model_turn.finish_reason,
                Some(crate::gateway::FinishReason::Stop)
            ) {
                return finish!(
                    SubagentStatus::Failed,
                    "Incomplete response",
                    None,
                    Some(format!(
                        "Subagent stopped with non-complete finish_reason {:?}.",
                        model_turn.finish_reason
                    ))
                );
            }
            let summary: String = model_turn.content.chars().take(1_200).collect();
            let output = if summary.is_empty() {
                "(no subagent response)".to_owned()
            } else {
                summary
            };
            msgs.push(build_subagent_assistant_message(ctx, &model_turn, false));
            if let Err(err) = atomic_write_json(&child_transcript_path, &Value::Array(msgs)) {
                return finish!(
                    SubagentStatus::Failed,
                    "Transcript write failed",
                    None,
                    Some(format!("Failed to persist subagent transcript: {err}"))
                );
            }
            return finish!(SubagentStatus::Completed, "Completed", Some(output), None);
        }
        if !matches!(
            model_turn.finish_reason,
            Some(crate::gateway::FinishReason::Stop | crate::gateway::FinishReason::ToolCalls)
        ) {
            return finish!(
                SubagentStatus::Failed,
                "Blocked tool call",
                None,
                Some(format!(
                    "Subagent blocked tool execution due to finish_reason {:?}.",
                    model_turn.finish_reason
                ))
            );
        }

        let validated_calls = match prepare_subagent_tool_batch(
            ctx,
            sub_id,
            sub_turn,
            &mut model_turn,
            &mut msgs,
            &child_transcript_path,
        ) {
            SubagentBatchOutcome::Validated(calls) => calls,
            SubagentBatchOutcome::RetryTurn => {
                consecutive_failures = consecutive_failures.saturating_add(1);
                if consecutive_failures >= SUBAGENT_MAX_CONSECUTIVE_FAILURES {
                    return finish!(
                        SubagentStatus::Failed,
                        "Invalid tool arguments",
                        None,
                        Some("Subagent stopped after repeated invalid tool arguments.".to_owned())
                    );
                }
                continue;
            }
            SubagentBatchOutcome::Fail { activity, error } => {
                return finish!(SubagentStatus::Failed, activity, None, Some(error));
            }
        };

        let child_logical_turn_id = i64::try_from(sub_turn).unwrap_or(0).saturating_add(1);
        msgs.push(build_subagent_assistant_message(ctx, &model_turn, true));
        if let Err(err) = atomic_write_json(&child_transcript_path, &Value::Array(msgs.clone())) {
            return finish!(
                SubagentStatus::Failed,
                "Transcript write failed",
                None,
                Some(format!("Failed to persist subagent transcript: {err}"))
            );
        }

        for (call_id, tool_name, parsed_args, args_raw) in validated_calls {
            if ctx.cancel.load(Ordering::Relaxed) || ctx.cancel_handle.is_cancelled() {
                return finish!(
                    SubagentStatus::Cancelled,
                    "Cancelled",
                    None,
                    Some("Subagent cancelled.".to_owned())
                );
            }
            let signature = subagent_tool_call_signature(&tool_name, &parsed_args);
            if last_signature.as_deref() == Some(signature.as_str()) {
                repeated_calls = repeated_calls.saturating_add(1);
            } else {
                last_signature = Some(signature);
                repeated_calls = 1;
            }
            if repeated_calls >= SUBAGENT_MAX_REPEATED_CALLS {
                let reason = format!(
                    "Subagent stopped: stall detected, tool `{tool_name}` called {repeated_calls} times in a row with identical arguments."
                );
                return finish!(SubagentStatus::Failed, "Stall detected", None, Some(reason));
            }

            rec.tool_calls_count = rec.tool_calls_count.saturating_add(1);
            rec.activity = format!("Tool: {tool_name}");
            update_active_subagent(ctx.events, ctx.active_subagents, &rec);
            let exec_key = make_execution_key(
                ctx.policy_run_id,
                sub_id.as_str(),
                child_logical_turn_id,
                &call_id,
            );
            if subagent_committer.blocks_key(&exec_key) {
                let err_text = format!(
                    "Refused subagent `{tool_name}` re-dispatch: unresolved cross-store reconciliation pending."
                );
                let mut arr = Value::Array(msgs);
                if let Err(werr) = append_tool_message_with_outcome(
                    &mut arr,
                    &call_id,
                    &err_text,
                    ToolMessageMetadata {
                        name: &tool_name,
                        is_error: true,
                        outcome: ToolOutcomeKind::SkippedGuard,
                        attempt_id: None,
                        run_id: Some(ctx.policy_run_id),
                        agent_scope: Some(sub_id.as_str()),
                        logical_turn_id: Some(child_logical_turn_id),
                    },
                )
                .and_then(|()| atomic_write_json(&child_transcript_path, &arr))
                {
                    return finish!(
                        SubagentStatus::Failed,
                        "Transcript write failed",
                        None,
                        Some(werr)
                    );
                }
                return finish!(
                    SubagentStatus::Failed,
                    "Reconciliation pending",
                    None,
                    Some(err_text)
                );
            }

            match run_subagent_bash(
                ctx.parent,
                ctx.session_allowed,
                ctx.policy_run_id,
                sub_id.as_str(),
                child_logical_turn_id,
                ctx.sqlite_store.as_ref(),
                ctx.pinned_generation,
                ctx.executor,
                mode,
                workspace_root,
                &child_session_dir,
                &call_id,
                &tool_name,
                &args_raw,
                ctx.events,
                ctx.cancel_handle,
                ctx.cancel,
                ctx.parent_has_lease,
            ) {
                SubagentBashOutcome::PolicyRevoked {
                    message: rev_msg,
                    claim: child_claim,
                } => {
                    let mut arr = Value::Array(msgs);
                    let t4_res = append_tool_message_with_outcome(
                        &mut arr,
                        &call_id,
                        &rev_msg,
                        ToolMessageMetadata {
                            name: &tool_name,
                            is_error: true,
                            outcome: ToolOutcomeKind::Revoked,
                            attempt_id: child_claim.as_ref().map(|c| c.attempt_id.as_str()),
                            run_id: Some(ctx.policy_run_id),
                            agent_scope: Some(sub_id.as_str()),
                            logical_turn_id: Some(child_logical_turn_id),
                        },
                    )
                    .and_then(|()| atomic_write_json(&child_transcript_path, &arr));
                    if let Some(claim) = child_claim.as_ref() {
                        subagent_committer.finalize_or_record_t5(
                            ctx.sqlite_store.as_ref(),
                            &claim.attempt_id,
                            &claim.claim_owner,
                            AttemptState::OutcomeUnknown,
                            exec_key,
                            ToolOutcomeKind::Revoked,
                            ctx.events,
                            &ctx.parent.session_id,
                            &ctx.parent.model,
                        );
                    }
                    if let Err(err) = t4_res {
                        let scrubbed_err = scrub(&err);
                        tracing::warn!(
                            error = %scrubbed_err,
                            tool_call_id = %call_id,
                            "failed to persist subagent PolicyRevoked tool result"
                        );
                        return finish!(
                            SubagentStatus::Failed,
                            "Transcript write failed",
                            None,
                            Some(format!(
                                "{rev_msg} (failed to persist subagent transcript: {scrubbed_err})"
                            ))
                        );
                    }
                    return finish!(
                        SubagentStatus::Failed,
                        "Policy revoked",
                        None,
                        Some(rev_msg)
                    );
                }
                SubagentBashOutcome::Completed {
                    ok,
                    output_text,
                    outcome,
                    attempt_state,
                    cancelled,
                    claim: child_claim,
                } => {
                    let mut arr = Value::Array(msgs);
                    if let Err(err) = append_tool_message_with_outcome(
                        &mut arr,
                        &call_id,
                        &output_text,
                        ToolMessageMetadata {
                            name: &tool_name,
                            is_error: !ok,
                            outcome,
                            attempt_id: child_claim.as_ref().map(|c| c.attempt_id.as_str()),
                            run_id: Some(ctx.policy_run_id),
                            agent_scope: Some(sub_id.as_str()),
                            logical_turn_id: Some(child_logical_turn_id),
                        },
                    )
                    .and_then(|()| atomic_write_json(&child_transcript_path, &arr))
                    {
                        if let Some(claim) = child_claim.as_ref() {
                            subagent_committer.finalize_or_record_t5(
                                ctx.sqlite_store.as_ref(),
                                &claim.attempt_id,
                                &claim.claim_owner,
                                AttemptState::OutcomeUnknown,
                                exec_key,
                                ToolOutcomeKind::OutcomeUnknown,
                                ctx.events,
                                &ctx.parent.session_id,
                                &ctx.parent.model,
                            );
                        }
                        return finish!(
                            SubagentStatus::Failed,
                            "Transcript write failed",
                            None,
                            Some(format!("Failed to persist subagent tool result: {err}"))
                        );
                    }
                    if let Some(claim) = child_claim.as_ref() {
                        subagent_committer.finalize_or_record_t5(
                            ctx.sqlite_store.as_ref(),
                            &claim.attempt_id,
                            &claim.claim_owner,
                            attempt_state,
                            exec_key,
                            outcome,
                            ctx.events,
                            &ctx.parent.session_id,
                            &ctx.parent.model,
                        );
                    }
                    if cancelled {
                        return finish!(
                            SubagentStatus::Cancelled,
                            "Cancelled",
                            None,
                            Some("Subagent cancelled.".to_owned())
                        );
                    }
                    msgs = arr.as_array().cloned().unwrap_or_default();
                    if ok {
                        consecutive_failures = 0;
                    } else {
                        consecutive_failures = consecutive_failures.saturating_add(1);
                        if consecutive_failures >= SUBAGENT_MAX_CONSECUTIVE_FAILURES {
                            let reason = format!(
                                "Subagent stopped: {consecutive_failures} consecutive tool failures (last tool: `{tool_name}`)."
                            );
                            return finish!(
                                SubagentStatus::Failed,
                                "Tool failures",
                                None,
                                Some(reason)
                            );
                        }
                    }
                    rec.activity = format!("{tool_name}: {}", if ok { "ok" } else { "error" });
                    update_active_subagent(ctx.events, ctx.active_subagents, &rec);
                }
            }
        }
    }

    let reason =
        format!("Subagent stopped: reached max steps per subagent ({SUBAGENT_MAX_TURNS}).");
    finish!(SubagentStatus::Failed, "Max steps", None, Some(reason))
}
