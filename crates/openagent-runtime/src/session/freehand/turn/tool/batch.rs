use super::super::{
    AgentEvent, BTreeMap, BatchToolCallRef, BatchValidationError, Duration, Instant,
    McpCallOutcome, MessageId, Ordering, POLICY_CHANGED_ERROR, POLICY_CHANGED_TOOL_MESSAGE,
    StreamAccum, StreamedToolCall, SubagentInvocation, ToolCallId, ToolOutcomeKind, ToolStatus,
    TurnRunContext, TurnState, Value, build_tool_record, handle_load_skill_call,
    handle_mcp_tool_call, make_execution_key, note_tool_failure, policy_generation_is_current,
    snapshot_transcript, subagent_tool_call_signature, validate_tool_batch,
};
use super::bash::{BashCallOutcome, execute_bash_call};
use super::commit::{
    SKIPPED_GUARD_MESSAGE, build_assistant_tool_call_message, commit_and_finalize_slot,
    commit_and_finalize_slot_with_artifact, commit_remaining_skipped, emit_batch_cancel,
    emit_batch_failure,
};
use super::extensions::{
    ReadArtifactOutcome, UpdatePlanOutcome, execute_read_artifact_call,
    execute_subagent_wave_batch, execute_update_plan_call, queue_subagent_call,
};
use crate::agent::{HarnessNotice, HarnessNoticeKind};

fn emit_durability_degraded(ctx: &TurnRunContext<'_>, context: &str, err: &str) {
    let scrubbed = crate::secrets::scrub_text_with_registry(err, ctx.secret_values_owned);
    tracing::warn!(
        error = %scrubbed,
        context = context,
        "durability degraded while persisting tool batch exit state"
    );
    let _ = ctx.events.send(AgentEvent::HarnessNotice(HarnessNotice {
        kind: HarnessNoticeKind::General,
        message: format!("Durability degraded ({context}): {scrubbed}"),
    }));
}

fn close_remaining_skipped(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    tool_calls: &[StreamedToolCall],
    committed_slots: &mut [Option<ToolOutcomeKind>],
    outcome: ToolOutcomeKind,
    message: &str,
) -> Option<String> {
    if let Err(err) =
        commit_remaining_skipped(ctx, state, tool_calls, committed_slots, outcome, message)
    {
        emit_durability_degraded(ctx, "commit_remaining_skipped", &err);
        Some(err)
    } else {
        None
    }
}

fn failure_with_durability_note(base: String, skipped_err: Option<String>) -> String {
    match skipped_err {
        Some(err) => {
            format!("{base} (durability degraded: failed to persist skipped slots: {err})")
        }
        None => base,
    }
}

pub(in crate::session::freehand::turn) enum BatchOutcome {
    Continue,
    Stop,
}

#[allow(clippy::too_many_lines)]
pub(in crate::session::freehand::turn) fn execute_tool_batch(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    msg_id: &MessageId,
    tool_calls: &[StreamedToolCall],
    accum: &StreamAccum,
    footer: &str,
    turn_started: Instant,
) -> BatchOutcome {
    // Two-pass atomic pre-dispatch validation across the entire batch before T0 or tool #0.
    let batch_refs: Vec<BatchToolCallRef<'_>> = tool_calls
        .iter()
        .map(|call| BatchToolCallRef {
            id: call.id.as_str(),
            name: call.name.as_str(),
            arguments: call.arguments.as_str(),
            raw_arguments: call.raw_arguments.as_deref(),
        })
        .collect();
    let max_slots = crate::gateway::limits::DecoderLimits::default().max_tool_call_slots;
    let validation = validate_tool_batch(&batch_refs, max_slots);
    if let Err(BatchValidationError::Structural(err)) = validation {
        for call in tool_calls {
            let mut failed = build_tool_record(
                &ToolCallId::new(call.id.clone()),
                &call.name,
                BTreeMap::new(),
                ToolStatus::Error,
            );
            failed.error = Some(err.clone());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
        }
        emit_batch_failure(ctx, state, msg_id.clone(), err, false);
        return BatchOutcome::Stop;
    }

    let assistant = build_assistant_tool_call_message(tool_calls, accum);
    if let Some(messages) = state.transcript.as_array_mut() {
        messages.push(assistant);
    }
    // T0: persist assistant tool_calls before any tool dispatches.
    if let Err(err) = state
        .committer
        .persist_transcript(ctx.transcript_path, &state.transcript)
    {
        emit_batch_failure(ctx, state, msg_id.clone(), err, false);
        return BatchOutcome::Stop;
    }
    if let Err(err) = snapshot_transcript(ctx.transcript_path, ctx.backup_path) {
        emit_batch_failure(ctx, state, msg_id.clone(), err, false);
        return BatchOutcome::Stop;
    }
    let batch_ids: Vec<String> = tool_calls.iter().map(|c| c.id.clone()).collect();
    let mut committed_slots: Vec<Option<ToolOutcomeKind>> = vec![None; tool_calls.len()];
    let mut subagent_invocations: Vec<SubagentInvocation> = Vec::new();
    let mut guard_stop: Option<String> = None;
    let max_tool_failures = ctx.config.freehand.max_consecutive_tool_failures;
    let max_repeated = ctx.config.freehand.max_repeated_tool_calls;

    if let Err(BatchValidationError::Arguments { bad_slot, error }) = validation {
        for (slot_idx, call) in tool_calls.iter().enumerate() {
            let slot_msg = if slot_idx == bad_slot {
                error.clone()
            } else {
                format!("Batch rejected before dispatch: {error}")
            };
            let mut failed = build_tool_record(
                &ToolCallId::new(call.id.clone()),
                &call.name,
                BTreeMap::new(),
                ToolStatus::Error,
            );
            failed.error = Some(slot_msg.clone());
            failed.result = Some(slot_msg.clone());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
            if let Err(err) = commit_and_finalize_slot(
                ctx,
                state,
                &mut committed_slots,
                slot_idx,
                &call.id,
                &call.name,
                &format!("{slot_msg}\n\n{footer}"),
                ToolOutcomeKind::ValidationFailed,
                None,
                None,
            ) {
                emit_batch_failure(ctx, state, msg_id.clone(), err, false);
                return BatchOutcome::Stop;
            }
        }
        emit_batch_failure(ctx, state, msg_id.clone(), error, false);
        return BatchOutcome::Stop;
    }

    if !policy_generation_is_current(ctx.config, ctx.pinned_generation) {
        for (slot_idx, call) in tool_calls.iter().enumerate() {
            let tool_id = ToolCallId::new(call.id.clone());
            let args_map: BTreeMap<String, Value> =
                serde_json::from_str(&call.arguments).unwrap_or_default();
            let feedback = format!("{POLICY_CHANGED_TOOL_MESSAGE}\n\n{footer}");
            let mut denied = build_tool_record(&tool_id, &call.name, args_map, ToolStatus::Denied);
            denied.error = Some(POLICY_CHANGED_TOOL_MESSAGE.to_owned());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: denied,
            });
            if let Err(err) = commit_and_finalize_slot(
                ctx,
                state,
                &mut committed_slots,
                slot_idx,
                &call.id,
                &call.name,
                &feedback,
                ToolOutcomeKind::Revoked,
                None,
                None,
            ) {
                emit_batch_failure(ctx, state, msg_id.clone(), err, true);
                return BatchOutcome::Stop;
            }
        }
        emit_batch_failure(
            ctx,
            state,
            msg_id.clone(),
            POLICY_CHANGED_ERROR.to_owned(),
            true,
        );
        return BatchOutcome::Stop;
    }

    macro_rules! commit_or_stop {
        ($slot_idx:expr, $call_id:expr, $name:expr, $content:expr, $outcome:expr, $claim:expr, $astate:expr) => {
            if let Err(err) = commit_and_finalize_slot(
                ctx,
                state,
                &mut committed_slots,
                $slot_idx,
                $call_id,
                $name,
                $content,
                $outcome,
                $claim,
                $astate,
            ) {
                emit_batch_failure(ctx, state, msg_id.clone(), err, false);
                return BatchOutcome::Stop;
            }
        };
    }

    let parsed_args = validation.unwrap_or_default();
    for (slot_idx, call) in tool_calls.iter().enumerate() {
        if ctx.cancel.load(Ordering::Relaxed) {
            if let Err(err) = commit_remaining_skipped(
                ctx,
                state,
                tool_calls,
                &mut committed_slots,
                ToolOutcomeKind::CancelledBeforeDispatch,
                "[harness] Cancelled before dispatch.",
            ) {
                emit_batch_failure(ctx, state, msg_id.clone(), err, true);
                return BatchOutcome::Stop;
            }
            emit_batch_cancel(ctx, state);
            return BatchOutcome::Stop;
        }
        if guard_stop.is_some() {
            break;
        }
        if let Some(guard) = state.run_lease.as_ref() {
            guard.heartbeat();
        }
        if let Some(limit) = ctx.config.freehand.turn_timeout_secs
            && turn_started.elapsed() >= Duration::from_secs(limit)
        {
            guard_stop = Some(format!(
                "FREEHAND stopped: turn timebox of {limit}s exceeded."
            ));
            break;
        }
        let exec_key = make_execution_key(ctx.run_id, "main", state.logical_turn_id, &call.id);
        if state.committer.blocks_key(&exec_key) {
            let err_msg = format!(
                "Refused re-dispatch of tool `{}`: unresolved cross-store reconciliation pending.",
                call.name
            );
            commit_or_stop!(
                slot_idx,
                &call.id,
                &call.name,
                &format!("{err_msg}\n\n{footer}"),
                ToolOutcomeKind::SkippedGuard,
                None,
                None
            );
            guard_stop = Some(err_msg);
            break;
        }
        let tool_id = ToolCallId::new(call.id.clone());
        let slot_args_map = parsed_args.get(slot_idx).cloned().unwrap_or_default();
        let signature = subagent_tool_call_signature(&call.name, &slot_args_map);
        if state.last_tool_signature.as_deref() == Some(signature.as_str()) {
            state.repeated_tool_calls = state.repeated_tool_calls.saturating_add(1);
        } else {
            state.last_tool_signature = Some(signature);
            state.repeated_tool_calls = 1;
        }
        if max_repeated > 0 && state.repeated_tool_calls > max_repeated {
            guard_stop = Some(format!(
                "FREEHAND stopped: stall detected, tool `{}` called {} times in a row with identical arguments.",
                call.name, state.repeated_tool_calls
            ));
            break;
        }
        match call.name.as_str() {
            "update_plan" => {
                match execute_update_plan_call(
                    ctx,
                    msg_id,
                    state.logical_turn_id,
                    call,
                    &tool_id,
                    footer,
                ) {
                    UpdatePlanOutcome::Continue {
                        feedback,
                        ok,
                        outcome,
                        claim,
                        attempt_state,
                    } => {
                        commit_or_stop!(
                            slot_idx,
                            &call.id,
                            "update_plan",
                            &feedback,
                            outcome,
                            claim.as_ref(),
                            attempt_state
                        );
                        if ok {
                            state.consecutive_tool_failures = 0;
                        } else if let Some(reason) = note_tool_failure(
                            &mut state.consecutive_tool_failures,
                            max_tool_failures,
                            "update_plan",
                        ) {
                            guard_stop = Some(reason);
                            break;
                        }
                    }
                    UpdatePlanOutcome::Cancelled { claim } => {
                        if let Some(claim) = claim {
                            let cancel_msg = format!("Cancelled by user.\n\n{footer}");
                            if let Err(err) = commit_and_finalize_slot(
                                ctx,
                                state,
                                &mut committed_slots,
                                slot_idx,
                                &call.id,
                                "update_plan",
                                &cancel_msg,
                                ToolOutcomeKind::OutcomeUnknown,
                                Some(&claim),
                                Some(super::super::AttemptState::OutcomeUnknown),
                            ) {
                                emit_durability_degraded(ctx, "update_plan_post_t2_cancel", &err);
                                let key = make_execution_key(
                                    ctx.run_id,
                                    "main",
                                    state.logical_turn_id,
                                    &call.id,
                                );
                                state.committer.finalize_or_record_t5(
                                    ctx.config.sqlite_store.as_ref(),
                                    &claim.attempt_id,
                                    &claim.claim_owner,
                                    super::super::AttemptState::OutcomeUnknown,
                                    key,
                                    ToolOutcomeKind::OutcomeUnknown,
                                    ctx.events,
                                    &ctx.config.session_id,
                                    &ctx.config.model,
                                );
                            }
                            if let Some(slot) = committed_slots.get_mut(slot_idx) {
                                *slot = Some(ToolOutcomeKind::OutcomeUnknown);
                            }
                        }
                        let _skipped_err = close_remaining_skipped(
                            ctx,
                            state,
                            tool_calls,
                            &mut committed_slots,
                            ToolOutcomeKind::CancelledBeforeDispatch,
                            "Cancelled before dispatch.",
                        );
                        emit_batch_cancel(ctx, state);
                        return BatchOutcome::Stop;
                    }
                    UpdatePlanOutcome::Revoked { feedback, claim } => {
                        let attempt_state = claim
                            .as_ref()
                            .map(|_| super::super::AttemptState::OutcomeUnknown);
                        commit_or_stop!(
                            slot_idx,
                            &call.id,
                            "update_plan",
                            &feedback,
                            ToolOutcomeKind::Revoked,
                            claim.as_ref(),
                            attempt_state
                        );
                        let skipped_err = close_remaining_skipped(
                            ctx,
                            state,
                            tool_calls,
                            &mut committed_slots,
                            ToolOutcomeKind::Revoked,
                            POLICY_CHANGED_ERROR,
                        );
                        emit_batch_failure(
                            ctx,
                            state,
                            msg_id.clone(),
                            failure_with_durability_note(
                                POLICY_CHANGED_ERROR.to_owned(),
                                skipped_err,
                            ),
                            true,
                        );
                        return BatchOutcome::Stop;
                    }
                }
            }
            "spawn_subagent" => {
                if let Some((err_fb, err_outcome)) = queue_subagent_call(
                    ctx,
                    msg_id,
                    slot_idx,
                    call,
                    &tool_id,
                    footer,
                    &mut subagent_invocations,
                ) {
                    commit_or_stop!(
                        slot_idx,
                        &call.id,
                        "spawn_subagent",
                        &err_fb,
                        err_outcome,
                        None,
                        None
                    );
                    if let Some(reason) = note_tool_failure(
                        &mut state.consecutive_tool_failures,
                        max_tool_failures,
                        "spawn_subagent",
                    ) {
                        guard_stop = Some(reason);
                        break;
                    }
                }
            }
            "load_skill" => {
                let attempt_claim = match super::super::prepare_and_dispatch_attempt(
                    ctx.config.sqlite_store.as_ref(),
                    ctx.run_id,
                    "main",
                    Some(state.logical_turn_id),
                    &call.id,
                    "load_skill",
                ) {
                    Ok(claim) => Some(claim),
                    Err(super::super::AttemptDispatchError::MissingStore) => None,
                    Err(err) => {
                        let err_text = format!(
                            "Refused load_skill dispatch: {}",
                            super::super::redact_secrets(&err.to_string())
                        );
                        let feedback = format!("{err_text}\n\n{footer}");
                        let mut failed = build_tool_record(
                            &tool_id,
                            "load_skill",
                            slot_args_map,
                            ToolStatus::Error,
                        );
                        failed.error = Some(err_text);
                        failed.result = Some(feedback.clone());
                        let _ = ctx.events.send(AgentEvent::ToolUpdate {
                            message_id: msg_id.clone(),
                            record: failed,
                        });
                        commit_or_stop!(
                            slot_idx,
                            &call.id,
                            "load_skill",
                            &feedback,
                            ToolOutcomeKind::SkippedGuard,
                            None,
                            None
                        );
                        if let Some(reason) = note_tool_failure(
                            &mut state.consecutive_tool_failures,
                            max_tool_failures,
                            "load_skill",
                        ) {
                            guard_stop = Some(reason);
                            break;
                        }
                        continue;
                    }
                };
                let (feedback, ok) = handle_load_skill_call(
                    &tool_id,
                    msg_id,
                    &slot_args_map,
                    ctx.config.extensions.as_ref(),
                    ctx.config,
                    footer,
                    ctx.events,
                );
                let (outcome, attempt_state) = if ok {
                    (
                        ToolOutcomeKind::Confirmed,
                        super::super::AttemptState::Confirmed,
                    )
                } else {
                    (ToolOutcomeKind::Failed, super::super::AttemptState::Failed)
                };
                commit_or_stop!(
                    slot_idx,
                    &call.id,
                    "load_skill",
                    &feedback,
                    outcome,
                    attempt_claim.as_ref(),
                    Some(attempt_state)
                );
                if ok {
                    state.consecutive_tool_failures = 0;
                } else if let Some(reason) = note_tool_failure(
                    &mut state.consecutive_tool_failures,
                    max_tool_failures,
                    "load_skill",
                ) {
                    guard_stop = Some(reason);
                    break;
                }
            }
            _ => {
                if let Some(resolved_mcp) = ctx
                    .resolved_mcp_tools
                    .iter()
                    .find(|t| t.fn_name == call.name)
                {
                    let args_val = Value::Object(
                        slot_args_map
                            .iter()
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect(),
                    );
                    match handle_mcp_tool_call(
                        &tool_id,
                        msg_id,
                        resolved_mcp,
                        args_val,
                        slot_args_map,
                        ctx.config,
                        &mut state.policy_request,
                        ctx.run_id,
                        state.logical_turn_id,
                        ctx.pinned_generation,
                        &mut state.run_lease,
                        ctx.secret_values_owned,
                        &mut state.session_allowed,
                        &mut state.new_permanent_rules,
                        footer,
                        ctx.events,
                        ctx.decisions,
                        ctx.cancel_handle,
                    ) {
                        McpCallOutcome::Continue {
                            feedback,
                            artifact,
                            ok,
                            outcome,
                            claim,
                            attempt_state,
                        } => {
                            if let Err(err) = commit_and_finalize_slot_with_artifact(
                                ctx,
                                state,
                                &mut committed_slots,
                                slot_idx,
                                &call.id,
                                &resolved_mcp.fn_name,
                                &feedback,
                                outcome,
                                claim.as_ref(),
                                attempt_state,
                                artifact.as_deref(),
                            ) {
                                emit_batch_failure(ctx, state, msg_id.clone(), err, false);
                                return BatchOutcome::Stop;
                            }
                            if ok {
                                state.consecutive_tool_failures = 0;
                            } else if let Some(reason) = note_tool_failure(
                                &mut state.consecutive_tool_failures,
                                max_tool_failures,
                                &resolved_mcp.fn_name,
                            ) {
                                guard_stop = Some(reason);
                                break;
                            }
                        }
                        McpCallOutcome::Cancelled => {
                            let _skipped_err = close_remaining_skipped(
                                ctx,
                                state,
                                tool_calls,
                                &mut committed_slots,
                                ToolOutcomeKind::CancelledBeforeDispatch,
                                "Cancelled before dispatch.",
                            );
                            emit_batch_cancel(ctx, state);
                            return BatchOutcome::Stop;
                        }
                        McpCallOutcome::PolicyRevoked(feedback) => {
                            commit_or_stop!(
                                slot_idx,
                                &call.id,
                                &resolved_mcp.fn_name,
                                &feedback,
                                ToolOutcomeKind::Revoked,
                                None,
                                None
                            );
                            let skipped_err = close_remaining_skipped(
                                ctx,
                                state,
                                tool_calls,
                                &mut committed_slots,
                                ToolOutcomeKind::Revoked,
                                POLICY_CHANGED_ERROR,
                            );
                            emit_batch_failure(
                                ctx,
                                state,
                                msg_id.clone(),
                                failure_with_durability_note(
                                    POLICY_CHANGED_ERROR.to_owned(),
                                    skipped_err,
                                ),
                                true,
                            );
                            return BatchOutcome::Stop;
                        }
                        McpCallOutcome::LeaseConflict(err, feedback) => {
                            commit_or_stop!(
                                slot_idx,
                                &call.id,
                                &resolved_mcp.fn_name,
                                &feedback,
                                ToolOutcomeKind::LeaseConflict,
                                None,
                                None
                            );
                            let skipped_err = close_remaining_skipped(
                                ctx,
                                state,
                                tool_calls,
                                &mut committed_slots,
                                ToolOutcomeKind::SkippedGuard,
                                &err,
                            );
                            emit_batch_failure(
                                ctx,
                                state,
                                msg_id.clone(),
                                failure_with_durability_note(err, skipped_err),
                                false,
                            );
                            return BatchOutcome::Stop;
                        }
                    }
                } else if call.name == "bash" {
                    match execute_bash_call(ctx, state, msg_id, call, &tool_id, footer) {
                        BashCallOutcome::Continue {
                            feedback,
                            artifact,
                            outcome,
                            claim,
                            attempt_state,
                            stop,
                        } => {
                            if let Some(fb) = feedback
                                && let Err(err) = commit_and_finalize_slot_with_artifact(
                                    ctx,
                                    state,
                                    &mut committed_slots,
                                    slot_idx,
                                    &call.id,
                                    "bash",
                                    &fb,
                                    outcome,
                                    claim.as_ref(),
                                    attempt_state,
                                    artifact.as_deref(),
                                )
                            {
                                emit_batch_failure(ctx, state, msg_id.clone(), err, false);
                                return BatchOutcome::Stop;
                            }
                            if let Some(reason) = stop {
                                guard_stop = Some(reason);
                            }
                        }
                        BashCallOutcome::Cancelled {
                            already_committed,
                            post_dispatch,
                        } => {
                            if already_committed {
                                if let Some(slot) = committed_slots.get_mut(slot_idx) {
                                    *slot = Some(ToolOutcomeKind::OutcomeUnknown);
                                }
                            } else if post_dispatch {
                                // Never allow a post-T2 cancelled bash slot to be written as
                                // CancelledBeforeDispatch, even if its T4 retry also fails.
                                if let Err(err) = commit_and_finalize_slot(
                                    ctx,
                                    state,
                                    &mut committed_slots,
                                    slot_idx,
                                    &call.id,
                                    "bash",
                                    &format!("Cancelled by user.\n\n{footer}"),
                                    ToolOutcomeKind::OutcomeUnknown,
                                    None,
                                    None,
                                ) {
                                    emit_durability_degraded(ctx, "post_t2_bash_cancel", &err);
                                }
                                if let Some(slot) = committed_slots.get_mut(slot_idx) {
                                    *slot = Some(ToolOutcomeKind::OutcomeUnknown);
                                }
                            }
                            let _skipped_err = close_remaining_skipped(
                                ctx,
                                state,
                                tool_calls,
                                &mut committed_slots,
                                ToolOutcomeKind::CancelledBeforeDispatch,
                                "Cancelled before dispatch.",
                            );
                            emit_batch_cancel(ctx, state);
                            return BatchOutcome::Stop;
                        }
                        BashCallOutcome::PolicyRevoked(feedback) => {
                            commit_or_stop!(
                                slot_idx,
                                &call.id,
                                "bash",
                                &feedback,
                                ToolOutcomeKind::Revoked,
                                None,
                                None
                            );
                            let skipped_err = close_remaining_skipped(
                                ctx,
                                state,
                                tool_calls,
                                &mut committed_slots,
                                ToolOutcomeKind::Revoked,
                                POLICY_CHANGED_ERROR,
                            );
                            emit_batch_failure(
                                ctx,
                                state,
                                msg_id.clone(),
                                failure_with_durability_note(
                                    POLICY_CHANGED_ERROR.to_owned(),
                                    skipped_err,
                                ),
                                true,
                            );
                            return BatchOutcome::Stop;
                        }
                        BashCallOutcome::LeaseConflict(err, feedback) => {
                            commit_or_stop!(
                                slot_idx,
                                &call.id,
                                "bash",
                                &feedback,
                                ToolOutcomeKind::LeaseConflict,
                                None,
                                None
                            );
                            let skipped_err = close_remaining_skipped(
                                ctx,
                                state,
                                tool_calls,
                                &mut committed_slots,
                                ToolOutcomeKind::SkippedGuard,
                                &err,
                            );
                            emit_batch_failure(
                                ctx,
                                state,
                                msg_id.clone(),
                                failure_with_durability_note(err, skipped_err),
                                false,
                            );
                            return BatchOutcome::Stop;
                        }
                        BashCallOutcome::Fatal(err) => {
                            let skipped_err = close_remaining_skipped(
                                ctx,
                                state,
                                tool_calls,
                                &mut committed_slots,
                                ToolOutcomeKind::SkippedGuard,
                                &err,
                            );
                            emit_batch_failure(
                                ctx,
                                state,
                                msg_id.clone(),
                                failure_with_durability_note(err, skipped_err),
                                false,
                            );
                            return BatchOutcome::Stop;
                        }
                    }
                } else if call.name == "read_artifact" {
                    match execute_read_artifact_call(
                        ctx,
                        msg_id,
                        state.logical_turn_id,
                        call,
                        &tool_id,
                        slot_args_map,
                        footer,
                    ) {
                        ReadArtifactOutcome::Continue {
                            feedback,
                            ok,
                            outcome,
                            claim,
                            attempt_state,
                        } => {
                            commit_or_stop!(
                                slot_idx,
                                &call.id,
                                "read_artifact",
                                &feedback,
                                outcome,
                                claim.as_ref(),
                                attempt_state
                            );
                            if ok {
                                state.consecutive_tool_failures = 0;
                            } else if let Some(reason) = note_tool_failure(
                                &mut state.consecutive_tool_failures,
                                max_tool_failures,
                                "read_artifact",
                            ) {
                                guard_stop = Some(reason);
                                break;
                            }
                        }
                        ReadArtifactOutcome::Cancelled { claim } => {
                            if let Some(claim) = claim {
                                let cancel_msg = format!("Cancelled by user.\n\n{footer}");
                                if let Err(err) = commit_and_finalize_slot(
                                    ctx,
                                    state,
                                    &mut committed_slots,
                                    slot_idx,
                                    &call.id,
                                    "read_artifact",
                                    &cancel_msg,
                                    ToolOutcomeKind::OutcomeUnknown,
                                    Some(&claim),
                                    Some(super::super::AttemptState::OutcomeUnknown),
                                ) {
                                    emit_durability_degraded(
                                        ctx,
                                        "read_artifact_post_t2_cancel",
                                        &err,
                                    );
                                    let key = make_execution_key(
                                        ctx.run_id,
                                        "main",
                                        state.logical_turn_id,
                                        &call.id,
                                    );
                                    state.committer.finalize_or_record_t5(
                                        ctx.config.sqlite_store.as_ref(),
                                        &claim.attempt_id,
                                        &claim.claim_owner,
                                        super::super::AttemptState::OutcomeUnknown,
                                        key,
                                        ToolOutcomeKind::OutcomeUnknown,
                                        ctx.events,
                                        &ctx.config.session_id,
                                        &ctx.config.model,
                                    );
                                }
                                if let Some(slot) = committed_slots.get_mut(slot_idx) {
                                    *slot = Some(ToolOutcomeKind::OutcomeUnknown);
                                }
                            }
                            let _skipped_err = close_remaining_skipped(
                                ctx,
                                state,
                                tool_calls,
                                &mut committed_slots,
                                ToolOutcomeKind::CancelledBeforeDispatch,
                                "Cancelled before dispatch.",
                            );
                            emit_batch_cancel(ctx, state);
                            return BatchOutcome::Stop;
                        }
                        ReadArtifactOutcome::PolicyRevoked { feedback, claim } => {
                            let attempt_state = claim
                                .as_ref()
                                .map(|_| super::super::AttemptState::OutcomeUnknown);
                            commit_or_stop!(
                                slot_idx,
                                &call.id,
                                "read_artifact",
                                &feedback,
                                ToolOutcomeKind::Revoked,
                                claim.as_ref(),
                                attempt_state
                            );
                            let skipped_err = close_remaining_skipped(
                                ctx,
                                state,
                                tool_calls,
                                &mut committed_slots,
                                ToolOutcomeKind::Revoked,
                                POLICY_CHANGED_ERROR,
                            );
                            emit_batch_failure(
                                ctx,
                                state,
                                msg_id.clone(),
                                failure_with_durability_note(
                                    POLICY_CHANGED_ERROR.to_owned(),
                                    skipped_err,
                                ),
                                true,
                            );
                            return BatchOutcome::Stop;
                        }
                    }
                } else {
                    let err_msg = format!(
                        "Unsupported tool `{}`: available tools are bash, update_plan, spawn_subagent, and enabled extensions.",
                        call.name
                    );
                    let mut failed =
                        build_tool_record(&tool_id, &call.name, slot_args_map, ToolStatus::Error);
                    failed.error = Some(err_msg.clone());
                    let _ = ctx.events.send(AgentEvent::ToolUpdate {
                        message_id: msg_id.clone(),
                        record: failed,
                    });
                    commit_or_stop!(
                        slot_idx,
                        &call.id,
                        &call.name,
                        &format!("{err_msg}\n\n{footer}"),
                        ToolOutcomeKind::ValidationFailed,
                        None,
                        None
                    );
                    if let Some(reason) = note_tool_failure(
                        &mut state.consecutive_tool_failures,
                        max_tool_failures,
                        &call.name,
                    ) {
                        guard_stop = Some(reason);
                        break;
                    }
                }
            }
        }
    }

    if guard_stop.is_none()
        && !subagent_invocations.is_empty()
        && let Err(err) = execute_subagent_wave_batch(
            ctx,
            state,
            msg_id,
            subagent_invocations,
            footer,
            &mut committed_slots,
        )
    {
        emit_batch_failure(ctx, state, msg_id.clone(), err, false);
        return BatchOutcome::Stop;
    }

    if let Err(err) = commit_remaining_skipped(
        ctx,
        state,
        tool_calls,
        &mut committed_slots,
        ToolOutcomeKind::SkippedGuard,
        SKIPPED_GUARD_MESSAGE,
    ) {
        emit_batch_failure(ctx, state, msg_id.clone(), err, false);
        return BatchOutcome::Stop;
    }

    state.last_batch_tool_ids = batch_ids;
    state.emergency_compacted_this_turn = false;
    state.transcript_revision = state.transcript_revision.saturating_add(1);
    if let Some(reason) = guard_stop {
        emit_batch_failure(ctx, state, msg_id.clone(), reason, false);
        return BatchOutcome::Stop;
    }
    BatchOutcome::Continue
}
