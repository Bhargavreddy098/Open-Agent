use super::super::super::artifacts::{
    ArtifactError, ArtifactScope, ArtifactStore, MAX_READ_ARTIFACT_BYTES,
};
use super::super::super::policy_gate::policy_gate_from_config;
use super::super::{
    AgentEvent, AttemptClaim, AttemptDispatchError, AttemptState, BTreeMap, MessageId, Mutex,
    PermissionMode, StreamedToolCall, SubagentExecCtx, SubagentInvocation, SubagentMode,
    SubagentStatus, ToolCallId, ToolMessageMetadata, ToolOutcomeKind, ToolStatus, TurnRunContext,
    TurnState, Value, build_tool_record, ensure_run_lease, execute_subagent_wave, execute_tool,
    make_execution_key, parse_subagent_mode, prepare_and_dispatch_attempt, preview_with_footer,
    validate_update_plan_args,
};
use crate::store::default_data_dir;

pub(super) enum UpdatePlanOutcome {
    Continue {
        feedback: String,
        ok: bool,
        outcome: ToolOutcomeKind,
        claim: Option<AttemptClaim>,
        attempt_state: Option<AttemptState>,
    },
    Cancelled {
        claim: Option<AttemptClaim>,
    },
    Revoked {
        feedback: String,
        claim: Option<AttemptClaim>,
    },
}

pub(super) fn execute_update_plan_call(
    ctx: &TurnRunContext<'_>,
    msg_id: &MessageId,
    logical_turn_id: i64,
    call: &StreamedToolCall,
    tool_id: &ToolCallId,
    footer: &str,
) -> UpdatePlanOutcome {
    let args_map = match validate_update_plan_args(&call.arguments) {
        Ok(map) => map,
        Err(err_text) => {
            let err_text =
                crate::secrets::scrub_text_with_registry(&err_text, ctx.secret_values_owned);
            let mut failed = build_tool_record(
                tool_id,
                "update_plan",
                serde_json::from_str(&call.arguments).unwrap_or_default(),
                ToolStatus::Error,
            );
            failed.error = Some(err_text.clone());
            let feedback = format!("update_plan validation error: {err_text}\n\n{footer}");
            failed.result = Some(feedback.clone());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
            return UpdatePlanOutcome::Continue {
                feedback,
                ok: false,
                outcome: ToolOutcomeKind::ValidationFailed,
                claim: None,
                attempt_state: None,
            };
        }
    };
    if ctx.cancel.load(std::sync::atomic::Ordering::Relaxed) {
        let mut cancelled =
            build_tool_record(tool_id, "update_plan", args_map, ToolStatus::Cancelled);
        cancelled.error = Some("Cancelled by user.".to_owned());
        let _ = ctx.events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: cancelled,
        });
        return UpdatePlanOutcome::Cancelled { claim: None };
    }
    if !super::super::policy::policy_generation_is_current(ctx.config, ctx.pinned_generation) {
        let feedback = format!("{}\n\n{footer}", super::super::POLICY_CHANGED_TOOL_MESSAGE);
        let mut denied = build_tool_record(tool_id, "update_plan", args_map, ToolStatus::Denied);
        denied.error = Some(super::super::POLICY_CHANGED_TOOL_MESSAGE.to_owned());
        let _ = ctx.events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: denied,
        });
        return UpdatePlanOutcome::Revoked {
            feedback,
            claim: None,
        };
    }
    let running = build_tool_record(
        tool_id,
        "update_plan",
        args_map.clone(),
        ToolStatus::Running,
    );
    let _ = ctx.events.send(AgentEvent::ToolUpdate {
        message_id: msg_id.clone(),
        record: running,
    });
    let attempt_claim = match prepare_and_dispatch_attempt(
        ctx.config.sqlite_store.as_ref(),
        ctx.run_id,
        "main",
        Some(logical_turn_id),
        &call.id,
        "update_plan",
    ) {
        Ok(claim) => Some(claim),
        Err(AttemptDispatchError::MissingStore) => None,
        Err(err) => {
            let err_text = format!(
                "Refused update_plan dispatch: {}",
                crate::secrets::scrub_text_with_registry(&err.to_string(), ctx.secret_values_owned)
            );
            let feedback = format!("{err_text}\n\n{footer}");
            let mut failed = build_tool_record(tool_id, "update_plan", args_map, ToolStatus::Error);
            failed.error = Some(err_text);
            failed.result = Some(feedback.clone());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
            return UpdatePlanOutcome::Continue {
                feedback,
                ok: false,
                outcome: ToolOutcomeKind::SkippedGuard,
                claim: None,
                attempt_state: None,
            };
        }
    };
    let exec = execute_tool("update_plan", &args_map, &ctx.config.workspace_root);
    let (outcome, attempt_state) = if exec.ok {
        (ToolOutcomeKind::Confirmed, AttemptState::Confirmed)
    } else {
        (ToolOutcomeKind::Failed, AttemptState::Failed)
    };
    if ctx.cancel.load(std::sync::atomic::Ordering::Relaxed) {
        let mut cancelled =
            build_tool_record(tool_id, "update_plan", args_map, ToolStatus::Cancelled);
        cancelled.error = Some("Cancelled by user.".to_owned());
        let _ = ctx.events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: cancelled,
        });
        return UpdatePlanOutcome::Cancelled {
            claim: attempt_claim,
        };
    }
    if !super::super::policy::policy_generation_is_current(ctx.config, ctx.pinned_generation) {
        let feedback = format!("{}\n\n{footer}", super::super::POLICY_CHANGED_TOOL_MESSAGE);
        let mut denied = build_tool_record(tool_id, "update_plan", args_map, ToolStatus::Denied);
        denied.error = Some(super::super::POLICY_CHANGED_TOOL_MESSAGE.to_owned());
        let _ = ctx.events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: denied,
        });
        return UpdatePlanOutcome::Revoked {
            feedback,
            claim: attempt_claim,
        };
    }
    if exec.ok
        && let Some(plan) = exec.plan
    {
        let _ = ctx.events.send(AgentEvent::PlanUpdate(plan));
    }
    let scrubbed_output =
        crate::secrets::scrub_text_with_registry(&exec.output, ctx.secret_values_owned);
    let feedback = format!("{scrubbed_output}\n\n{footer}");
    let mut completed = build_tool_record(
        tool_id,
        "update_plan",
        args_map,
        if exec.ok {
            ToolStatus::Completed
        } else {
            ToolStatus::Error
        },
    );
    completed.duration_ms = Some(exec.duration_ms);
    completed.result = Some(scrubbed_output.clone());
    if !exec.ok {
        completed.error = Some(scrubbed_output);
    }
    let _ = ctx.events.send(AgentEvent::ToolUpdate {
        message_id: msg_id.clone(),
        record: completed,
    });
    UpdatePlanOutcome::Continue {
        feedback,
        ok: exec.ok,
        outcome,
        claim: attempt_claim,
        attempt_state: Some(attempt_state),
    }
}

pub(super) fn queue_subagent_call(
    ctx: &TurnRunContext<'_>,
    msg_id: &MessageId,
    slot_idx: usize,
    call: &StreamedToolCall,
    tool_id: &ToolCallId,
    footer: &str,
    out: &mut Vec<SubagentInvocation>,
) -> Option<(String, ToolOutcomeKind)> {
    let args_map: BTreeMap<String, Value> =
        if let crate::gateway::ToolCallArguments::Parsed(Value::Object(map)) =
            crate::gateway::decoder::parse_tool_args_strict(&call.arguments, true)
        {
            map.into_iter().collect()
        } else {
            let err_text = "spawn_subagent requires a valid JSON object for arguments.";
            let mut failed = build_tool_record(
                tool_id,
                "spawn_subagent",
                BTreeMap::new(),
                ToolStatus::Error,
            );
            failed.error = Some(err_text.to_owned());
            failed.result = Some(err_text.to_owned());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
            return Some((
                format!("{err_text}\n\n{footer}"),
                ToolOutcomeKind::ValidationFailed,
            ));
        };
    let role = args_map
        .get("role")
        .and_then(Value::as_str)
        .unwrap_or("Subagent")
        .trim()
        .to_owned();
    let task = args_map
        .get("task")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_owned();
    if task.is_empty() {
        let err_text = "spawn_subagent requires a non-empty `task` string.";
        let mut failed = build_tool_record(tool_id, "spawn_subagent", args_map, ToolStatus::Error);
        failed.error = Some(err_text.to_owned());
        let _ = ctx.events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: failed,
        });
        return Some((
            format!("{err_text}\n\n{footer}"),
            ToolOutcomeKind::ValidationFailed,
        ));
    }
    let mode = match parse_subagent_mode(&args_map) {
        Ok(m) => m,
        Err(err_text) => {
            let mut failed =
                build_tool_record(tool_id, "spawn_subagent", args_map, ToolStatus::Error);
            failed.error = Some(err_text.clone());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
            return Some((
                format!("{err_text}\n\n{footer}"),
                ToolOutcomeKind::ValidationFailed,
            ));
        }
    };
    if matches!(ctx.config.permission_mode, PermissionMode::Plan) && mode == SubagentMode::Write {
        let err_text = "Write subagents are denied in Plan mode (read-only).";
        let mut denied = build_tool_record(tool_id, "spawn_subagent", args_map, ToolStatus::Denied);
        denied.error = Some(err_text.to_owned());
        let _ = ctx.events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: denied,
        });
        return Some((format!("{err_text}\n\n{footer}"), ToolOutcomeKind::Denied));
    }
    let running = build_tool_record(
        tool_id,
        "spawn_subagent",
        args_map.clone(),
        ToolStatus::Running,
    );
    let _ = ctx.events.send(AgentEvent::ToolUpdate {
        message_id: msg_id.clone(),
        record: running,
    });
    out.push(SubagentInvocation {
        slot_idx,
        call_id: call.id.clone(),
        tool_id: tool_id.clone(),
        args_map,
        role,
        task,
        mode,
    });
    None
}

fn map_subagent_outcome(res: &super::super::SubagentRunResult) -> (ToolOutcomeKind, AttemptState) {
    match res.rec.status {
        SubagentStatus::Completed => (ToolOutcomeKind::Confirmed, AttemptState::Confirmed),
        SubagentStatus::Cancelled => (
            ToolOutcomeKind::OutcomeUnknown,
            AttemptState::OutcomeUnknown,
        ),
        _ if res.rec.error.as_deref().is_some_and(|e| {
            let lower = e.to_ascii_lowercase();
            lower.contains("time limit") || lower.contains("timed out")
        }) =>
        {
            (
                ToolOutcomeKind::OutcomeUnknown,
                AttemptState::OutcomeUnknown,
            )
        }
        _ => (ToolOutcomeKind::Failed, AttemptState::Failed),
    }
}

pub(super) fn execute_subagent_wave_batch(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    msg_id: &MessageId,
    subagent_invocations: Vec<SubagentInvocation>,
    footer: &str,
    committed_slots: &mut [Option<ToolOutcomeKind>],
) -> Result<(), String> {
    let needs_write_lease = !matches!(ctx.config.permission_mode, PermissionMode::Plan)
        && subagent_invocations
            .iter()
            .any(|inv| inv.mode == SubagentMode::Write);
    if needs_write_lease
        && let Err(err) = ensure_run_lease(&mut state.run_lease, ctx.config, ctx.run_id)
    {
        let err = crate::secrets::scrub_text_with_registry(&err, ctx.secret_values_owned);
        for inv in subagent_invocations {
            let feedback = format!("{err}\n\n{footer}");
            let mut denied = build_tool_record(
                &inv.tool_id,
                "spawn_subagent",
                inv.args_map,
                ToolStatus::Denied,
            );
            denied.error = Some(err.clone());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: denied,
            });
            state.committer.commit_tool_result(
                ctx.transcript_path,
                &mut state.transcript,
                &inv.call_id,
                &feedback,
                ToolMessageMetadata {
                    name: "spawn_subagent",
                    is_error: true,
                    outcome: ToolOutcomeKind::LeaseConflict,
                    attempt_id: None,
                    run_id: Some(ctx.run_id),
                    agent_scope: Some("main"),
                    logical_turn_id: Some(state.logical_turn_id),
                },
            )?;
            if let Some(slot) = committed_slots.get_mut(inv.slot_idx) {
                *slot = Some(ToolOutcomeKind::LeaseConflict);
            }
        }
        return Err(err);
    }
    let mut claimed_invocations: Vec<(SubagentInvocation, Option<AttemptClaim>)> =
        Vec::with_capacity(subagent_invocations.len());
    for inv in subagent_invocations {
        let exec_key = make_execution_key(ctx.run_id, "main", state.logical_turn_id, &inv.call_id);
        if state.committer.blocks_key(&exec_key) {
            let err_text =
                "Refused spawn_subagent re-dispatch: pending cross-store reconciliation."
                    .to_owned();
            let feedback = format!("{err_text}\n\n{footer}");
            state.committer.commit_tool_result(
                ctx.transcript_path,
                &mut state.transcript,
                &inv.call_id,
                &feedback,
                ToolMessageMetadata {
                    name: "spawn_subagent",
                    is_error: true,
                    outcome: ToolOutcomeKind::SkippedGuard,
                    attempt_id: None,
                    run_id: Some(ctx.run_id),
                    agent_scope: Some("main"),
                    logical_turn_id: Some(state.logical_turn_id),
                },
            )?;
            if let Some(slot) = committed_slots.get_mut(inv.slot_idx) {
                *slot = Some(ToolOutcomeKind::SkippedGuard);
            }
            continue;
        }
        match prepare_and_dispatch_attempt(
            ctx.config.sqlite_store.as_ref(),
            ctx.run_id,
            "main",
            Some(state.logical_turn_id),
            &inv.call_id,
            "spawn_subagent",
        ) {
            Ok(claim) => claimed_invocations.push((inv, Some(claim))),
            Err(AttemptDispatchError::MissingStore) => claimed_invocations.push((inv, None)),
            Err(err) => {
                let err_text = format!(
                    "Refused spawn_subagent dispatch: {}",
                    crate::secrets::scrub_text_with_registry(
                        &err.to_string(),
                        ctx.secret_values_owned
                    )
                );
                let feedback = format!("{err_text}\n\n{footer}");
                let mut failed = build_tool_record(
                    &inv.tool_id,
                    "spawn_subagent",
                    inv.args_map,
                    ToolStatus::Error,
                );
                failed.error = Some(err_text);
                failed.result = Some(feedback.clone());
                let _ = ctx.events.send(AgentEvent::ToolUpdate {
                    message_id: msg_id.clone(),
                    record: failed,
                });
                state.committer.commit_tool_result(
                    ctx.transcript_path,
                    &mut state.transcript,
                    &inv.call_id,
                    &feedback,
                    ToolMessageMetadata {
                        name: "spawn_subagent",
                        is_error: true,
                        outcome: ToolOutcomeKind::SkippedGuard,
                        attempt_id: None,
                        run_id: Some(ctx.run_id),
                        agent_scope: Some("main"),
                        logical_turn_id: Some(state.logical_turn_id),
                    },
                )?;
                if let Some(slot) = committed_slots.get_mut(inv.slot_idx) {
                    *slot = Some(ToolOutcomeKind::SkippedGuard);
                }
            }
        }
    }
    if claimed_invocations.is_empty() {
        return Ok(());
    }
    let (runnable_invocations, subagent_attempts): (Vec<_>, Vec<_>) =
        claimed_invocations.into_iter().unzip();
    let shared_budget = Mutex::new(ctx.initial_session_usage.combined_with(&state.run_usage));
    let sub_ctx = SubagentExecCtx {
        parent: ctx.config,
        session_allowed: &state.session_allowed,
        executor: ctx.executor,
        events: ctx.events,
        cancel_handle: ctx.cancel_handle,
        cancel: ctx.cancel,
        shared_budget: &shared_budget,
        active_subagents: ctx.active_subagents,
        session_dir: ctx.session_dir,
        policy_run_id: ctx.run_id,
        pinned_generation: ctx.pinned_generation,
        sqlite_store: ctx.config.sqlite_store.clone(),
        parent_has_lease: state.run_lease.is_some(),
        run_recovery_budget: ctx.run_recovery_budget,
        budget_ledger: ctx.budget_ledger,
    };

    // Per-child durable wave sink: commits each child's outcome to parent transcript.json and
    // runs T5 finalization IMMEDIATELY as soon as that child finishes (before wave join waits
    // for sibling children).
    let logical_turn_id = state.logical_turn_id;
    let sink_state = Mutex::new((
        &mut state.transcript,
        &mut state.committer,
        Vec::<(usize, ToolOutcomeKind)>::new(),
        None::<String>,
    ));
    let on_child_done = |idx: usize, res: &super::super::SubagentRunResult| {
        let Some(inv) = runnable_invocations.get(idx) else {
            return;
        };
        let attempt_claim = subagent_attempts.get(idx).and_then(Option::as_ref);
        let (outcome_kind, attempt_state) = map_subagent_outcome(res);
        let scrubbed_out =
            crate::secrets::scrub_text_with_registry(&res.output_text, ctx.secret_values_owned);
        let feedback = format!("{scrubbed_out}\n\n{footer}");
        let Ok(mut guard) = sink_state.lock() else {
            return;
        };
        let (transcript, committer, sink_committed, first_err) = &mut *guard;
        if let Err(err) = committer.commit_tool_result(
            ctx.transcript_path,
            transcript,
            &inv.call_id,
            &feedback,
            ToolMessageMetadata {
                name: "spawn_subagent",
                is_error: !res.ok,
                outcome: outcome_kind,
                attempt_id: attempt_claim.map(|c| c.attempt_id.as_str()),
                run_id: Some(ctx.run_id),
                agent_scope: Some("main"),
                logical_turn_id: Some(logical_turn_id),
            },
        ) {
            if first_err.is_none() {
                *first_err = Some(err);
            }
            return;
        }
        sink_committed.push((inv.slot_idx, outcome_kind));
        if let Some(claim) = attempt_claim {
            let key = make_execution_key(ctx.run_id, "main", logical_turn_id, &inv.call_id);
            committer.finalize_or_record_t5(
                ctx.config.sqlite_store.as_ref(),
                &claim.attempt_id,
                &claim.claim_owner,
                attempt_state,
                key,
                outcome_kind,
                ctx.events,
                &ctx.config.session_id,
                &ctx.config.model,
            );
        }
    };

    let wave_results = execute_subagent_wave(&sub_ctx, &runnable_invocations, &on_child_done);
    let (_, _, sink_committed, sink_err) = sink_state
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for (slot_idx, outcome_kind) in sink_committed {
        if let Some(slot) = committed_slots.get_mut(slot_idx) {
            *slot = Some(outcome_kind);
        }
    }
    if let Some(err) = sink_err {
        return Err(err);
    }

    for ((inv, res), attempt_claim) in runnable_invocations
        .into_iter()
        .zip(wave_results)
        .zip(subagent_attempts)
    {
        state.run_usage.add_child_usage(&res.child_usage);
        let scrubbed_out =
            crate::secrets::scrub_text_with_registry(&res.output_text, ctx.secret_values_owned);
        let feedback = format!("{scrubbed_out}\n\n{footer}");
        if committed_slots
            .get(inv.slot_idx)
            .is_none_or(Option::is_none)
        {
            let (outcome_kind, attempt_state) = map_subagent_outcome(&res);
            state.committer.commit_tool_result(
                ctx.transcript_path,
                &mut state.transcript,
                &inv.call_id,
                &feedback,
                ToolMessageMetadata {
                    name: "spawn_subagent",
                    is_error: !res.ok,
                    outcome: outcome_kind,
                    attempt_id: attempt_claim.as_ref().map(|c| c.attempt_id.as_str()),
                    run_id: Some(ctx.run_id),
                    agent_scope: Some("main"),
                    logical_turn_id: Some(state.logical_turn_id),
                },
            )?;
            if let Some(slot) = committed_slots.get_mut(inv.slot_idx) {
                *slot = Some(outcome_kind);
            }
            if let Some(claim) = attempt_claim.as_ref() {
                let key =
                    make_execution_key(ctx.run_id, "main", state.logical_turn_id, &inv.call_id);
                state.committer.finalize_or_record_t5(
                    ctx.config.sqlite_store.as_ref(),
                    &claim.attempt_id,
                    &claim.claim_owner,
                    attempt_state,
                    key,
                    outcome_kind,
                    ctx.events,
                    &ctx.config.session_id,
                    &ctx.config.model,
                );
            }
        }
        let mut completed = build_tool_record(
            &inv.tool_id,
            "spawn_subagent",
            inv.args_map,
            if res.ok {
                ToolStatus::Completed
            } else {
                ToolStatus::Error
            },
        );
        completed.duration_ms = Some(res.duration_ms);
        completed.result = Some(preview_with_footer(&feedback, footer));
        if !res.ok {
            completed.error = Some(scrubbed_out);
        }
        let _ = ctx.events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: completed,
        });
        let _ = res.sub_id;
    }
    Ok(())
}

pub(super) enum ReadArtifactOutcome {
    Continue {
        feedback: String,
        ok: bool,
        outcome: ToolOutcomeKind,
        claim: Option<AttemptClaim>,
        attempt_state: Option<AttemptState>,
    },
    Cancelled {
        claim: Option<AttemptClaim>,
    },
    PolicyRevoked {
        feedback: String,
        claim: Option<AttemptClaim>,
    },
}

#[allow(clippy::too_many_lines)]
pub(super) fn execute_read_artifact_call(
    ctx: &TurnRunContext<'_>,
    msg_id: &MessageId,
    logical_turn_id: i64,
    call: &StreamedToolCall,
    tool_id: &ToolCallId,
    slot_args_map: BTreeMap<String, Value>,
    footer: &str,
) -> ReadArtifactOutcome {
    if let Some(unknown) = slot_args_map
        .keys()
        .find(|k| !matches!(k.as_str(), "artifact_id" | "offset" | "max_bytes"))
    {
        let err_msg = format!(
            "read_artifact received unexpected argument `{unknown}`; allowed arguments are artifact_id, offset, max_bytes."
        );
        let mut failed = build_tool_record(tool_id, &call.name, slot_args_map, ToolStatus::Error);
        failed.error = Some(err_msg.clone());
        let _ = ctx.events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: failed,
        });
        return ReadArtifactOutcome::Continue {
            feedback: format!("{err_msg}\n\n{footer}"),
            ok: false,
            outcome: ToolOutcomeKind::ValidationFailed,
            claim: None,
            attempt_state: None,
        };
    }

    let Some(artifact_id) = slot_args_map
        .get("artifact_id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
    else {
        let err_msg = "read_artifact requires a non-empty `artifact_id` string.".to_owned();
        let mut failed = build_tool_record(tool_id, &call.name, slot_args_map, ToolStatus::Error);
        failed.error = Some(err_msg.clone());
        let _ = ctx.events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: failed,
        });
        return ReadArtifactOutcome::Continue {
            feedback: format!("{err_msg}\n\n{footer}"),
            ok: false,
            outcome: ToolOutcomeKind::ValidationFailed,
            claim: None,
            attempt_state: None,
        };
    };
    let offset = slot_args_map
        .get("offset")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let max_bytes = slot_args_map
        .get("max_bytes")
        .and_then(Value::as_u64)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(MAX_READ_ARTIFACT_BYTES)
        .clamp(1, MAX_READ_ARTIFACT_BYTES);

    let running = build_tool_record(
        tool_id,
        "read_artifact",
        slot_args_map.clone(),
        ToolStatus::Running,
    );
    let _ = ctx.events.send(AgentEvent::ToolUpdate {
        message_id: msg_id.clone(),
        record: running,
    });

    let claim = match prepare_and_dispatch_attempt(
        ctx.config.sqlite_store.as_ref(),
        ctx.run_id,
        "main",
        Some(logical_turn_id),
        &call.id,
        "read_artifact",
    ) {
        Ok(claim) => Some(claim),
        Err(AttemptDispatchError::MissingStore) => None,
        Err(err) => {
            let err_text = format!(
                "Refused read_artifact dispatch: {}",
                crate::secrets::scrub_text_with_registry(&err.to_string(), ctx.secret_values_owned)
            );
            let feedback = format!("{err_text}\n\n{footer}");
            let mut failed =
                build_tool_record(tool_id, "read_artifact", slot_args_map, ToolStatus::Error);
            failed.error = Some(err_text);
            failed.result = Some(feedback.clone());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
            return ReadArtifactOutcome::Continue {
                feedback,
                ok: false,
                outcome: ToolOutcomeKind::SkippedGuard,
                claim: None,
                attempt_state: None,
            };
        }
    };

    let data_dir = ctx.config.data_dir.clone().unwrap_or_else(default_data_dir);
    let scope = ArtifactScope::new(
        ctx.config.workspace_root.to_string_lossy(),
        ctx.config.session_id.as_str(),
        "main",
    );
    let policy_gate = policy_gate_from_config(ctx.config);
    let policy_arg = policy_gate
        .as_ref()
        .map(|gate| (gate, ctx.pinned_generation));
    let cancel_obs = ctx.cancel_handle.observer();

    let read_result = ArtifactStore::open(&data_dir).and_then(|store| {
        store.read_text_range(
            &scope,
            &artifact_id,
            offset,
            max_bytes,
            &cancel_obs,
            policy_arg,
            ctx.secret_values_owned,
        )
    });

    match read_result {
        Ok(mut res) => {
            res.content =
                crate::secrets::scrub_text_with_registry(&res.content, ctx.secret_values_owned);
            res.byte_len = u64::try_from(res.content.len()).unwrap_or(u64::MAX);
            let encoded = serde_json::to_string(&res).unwrap_or_else(|_| res.content.clone());
            let feedback = format!("{encoded}\n\n{footer}");
            let mut completed = build_tool_record(
                tool_id,
                "read_artifact",
                slot_args_map,
                ToolStatus::Completed,
            );
            completed.result = Some(preview_with_footer(&feedback, footer));
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: completed,
            });
            ReadArtifactOutcome::Continue {
                feedback,
                ok: true,
                outcome: ToolOutcomeKind::Confirmed,
                claim,
                attempt_state: Some(AttemptState::Confirmed),
            }
        }
        Err(ArtifactError::Cancelled) => ReadArtifactOutcome::Cancelled { claim },
        Err(ArtifactError::PolicyRevoked) => {
            let feedback = format!("{}\n\n{footer}", super::super::POLICY_CHANGED_TOOL_MESSAGE);
            let mut denied =
                build_tool_record(tool_id, "read_artifact", slot_args_map, ToolStatus::Denied);
            denied.error = Some(super::super::POLICY_CHANGED_TOOL_MESSAGE.to_owned());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: denied,
            });
            ReadArtifactOutcome::PolicyRevoked { feedback, claim }
        }
        Err(err) => {
            let err_text =
                crate::secrets::scrub_text_with_registry(&err.to_string(), ctx.secret_values_owned);
            let feedback = format!("read_artifact error: {err_text}\n\n{footer}");
            let mut failed =
                build_tool_record(tool_id, "read_artifact", slot_args_map, ToolStatus::Error);
            failed.error = Some(err_text);
            failed.result = Some(feedback.clone());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
            ReadArtifactOutcome::Continue {
                feedback,
                ok: false,
                outcome: ToolOutcomeKind::Failed,
                claim,
                attempt_state: Some(AttemptState::Failed),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{AttemptState, SqliteStore, SqliteWriter};
    use crate::gateway::handle::CancelHandle;
    use crate::session::freehand::config::FreehandTurnConfig;
    use crate::session::freehand::tools::BashExecResult;
    use openagent_protocol::{AuthHeaderMode, FreehandConfig, SessionId, SessionUsage};
    use std::collections::BTreeSet;
    use std::path::Path;
    use std::sync::atomic::AtomicBool;

    struct NoopExec;
    impl crate::session::freehand::tools::BashExecutor for NoopExec {
        fn execute(
            &self,
            _command: &str,
            _timeout_s: u64,
            _cancel: &AtomicBool,
        ) -> Result<BashExecResult, String> {
            Ok(BashExecResult::default())
        }
    }

    #[test]
    fn imp8_read_artifact_cancel_after_t2_carries_claim() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!(
            "oa_imp8_ext_{}_{}",
            std::process::id(),
            crate::store::new_id("t")
        ));
        let ws = dir.join("ws");
        let data_dir = dir.join("data");
        std::fs::create_dir_all(&ws).map_err(|e| e.to_string())?;
        let db_path = dir.join("authority.sqlite");
        let writer = SqliteWriter::start(SqliteStore::open(&db_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let store = writer.handle();

        let scope = ArtifactScope::new(ws.to_string_lossy(), "ses_imp8", "main");
        let art = ArtifactStore::open(&data_dir)
            .map_err(|e| e.to_string())?
            .put(&scope, "run-imp8", b"payload", "text/plain", false, &[])
            .map_err(|e| e.to_string())?;

        let cfg = FreehandTurnConfig {
            session_id: SessionId::new("ses_imp8"),
            workspace_root: ws,
            base_url: "http://127.0.0.1:1".to_owned(),
            api_key: None,
            auth_mode: AuthHeaderMode::Bearer,
            model: "test-model".to_owned(),
            max_retries: 0,
            permission_mode: PermissionMode::Bypass,
            bypass_enabled: true,
            persistent_rules: Vec::new(),
            deny_rules: Vec::new(),
            session_allowed: BTreeSet::new(),
            workspace_trust: openagent_protocol::policy::WorkspaceTrust::trusted(0),
            pinned_policy_generation: None,
            live_policy_generation: None,
            freehand: FreehandConfig::default(),
            session_dir: Some(dir.clone()),
            user_prompt: "test".to_owned(),
            initial_transcript: None,
            memory_context: None,
            workspace_instructions: None,
            initial_session_usage: SessionUsage::default(),
            run_id: Some("run-imp8".to_owned()),
            context_window_limit: 0,
            data_dir: Some(data_dir),
            extensions: None,
            sqlite_store: Some(store.clone()),
            boot_id: Some("boot".to_owned()),
            gateway: None,
            gateway_handle: None,
            policy_epoch: None,
            execution_mode: crate::gateway::handle::ExecutionMode::Legacy,
        };
        let (ev_tx, _ev_rx) = std::sync::mpsc::channel();
        let (_dec_tx, dec_rx) = std::sync::mpsc::channel();
        let cancel_handle = CancelHandle::new();
        cancel_handle.cancel();
        let cancel = AtomicBool::new(true);
        let active = Mutex::new(BTreeMap::new());
        let secrets = Vec::new();
        let mcp = Vec::new();
        let bundle = openagent_protocol::policy::InstructionBundle::new(
            "bundle-imp8",
            1,
            "",
            "",
            Vec::new(),
            Vec::new(),
            "",
        );
        let tools_val = Value::Array(Vec::new());
        let initial_usage = SessionUsage::default();
        let ctx = TurnRunContext {
            config: &cfg,
            executor: &NoopExec,
            events: &ev_tx,
            decisions: &dec_rx,
            cancel_handle: &cancel_handle,
            cancel: &cancel,
            client: None,
            endpoint: "http://127.0.0.1:1",
            run_id: "run-imp8",
            pinned_generation: openagent_protocol::policy::PolicyGeneration::initial(),
            initial_session_usage: &initial_usage,
            active_subagents: &active,
            session_dir: &dir,
            transcript_path: Path::new("unused"),
            backup_path: Path::new("unused"),
            bundle: &bundle,
            tools: &tools_val,
            resolved_mcp_tools: &mcp,
            secret_values_owned: &secrets,
            max_retries: 0,
            context_limit: 100_000,
            started: std::time::Instant::now(),
            run_recovery_budget: None,
            budget_ledger: None,
        };
        let call = StreamedToolCall {
            id: "ra_cancel_1".to_owned(),
            name: "read_artifact".to_owned(),
            arguments: serde_json::json!({ "artifact_id": art.artifact_id }).to_string(),
            raw_arguments: None,
            thought_signature: None,
            item_id: None,
        };
        let mut args_map = BTreeMap::new();
        args_map.insert("artifact_id".to_owned(), Value::String(art.artifact_id));
        let out = execute_read_artifact_call(
            &ctx,
            &MessageId::new("m1"),
            1,
            &call,
            &ToolCallId::new("ra_cancel_1"),
            args_map,
            "",
        );
        match out {
            ReadArtifactOutcome::Cancelled { claim } => {
                let claim = claim.ok_or_else(|| "claim must be carried on cancel".to_owned())?;
                assert_eq!(claim.key.tool_call_id, "ra_cancel_1");
                let att_id = claim.attempt_id.clone();
                let owner = claim.claim_owner.clone();
                store
                    .exec(move |db| {
                        db.finalize_attempt(&att_id, &owner, AttemptState::OutcomeUnknown, None, 10)
                            .map(|_| ())
                    })
                    .map_err(|e| e.to_string())?;
            }
            _ => return Err("expected ReadArtifactOutcome::Cancelled".to_owned()),
        }
        writer.shutdown();
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }
}
