use super::super::{
    AgentEvent, AttemptState, BTreeMap, MessageId, Mutex, PermissionMode, StreamedToolCall,
    SubagentExecCtx, SubagentInvocation, SubagentMode, SubagentStatus, ToolCallId, ToolStatus,
    TurnRunContext, TurnState, Value, append_tool_message, atomic_write_json, build_tool_record,
    ensure_run_lease, execute_subagent_wave, execute_tool, finalize_attempt, parse_subagent_mode,
    prepare_and_dispatch_attempt, preview_with_footer, validate_update_plan_args,
};

pub(super) fn execute_update_plan_call(
    ctx: &TurnRunContext<'_>,
    msg_id: &MessageId,
    call: &StreamedToolCall,
    tool_id: &ToolCallId,
    footer: &str,
) -> (String, bool) {
    let args_map = match validate_update_plan_args(&call.arguments) {
        Ok(map) => map,
        Err(err_text) => {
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
            return (feedback, false);
        }
    };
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
    let attempt_id = prepare_and_dispatch_attempt(
        ctx.config.sqlite_store.as_ref(),
        ctx.run_id,
        &call.id,
        "update_plan",
    );
    let exec = execute_tool("update_plan", &args_map, &ctx.config.workspace_root);
    finalize_attempt(
        ctx.config.sqlite_store.as_ref(),
        attempt_id.as_deref(),
        if exec.ok {
            AttemptState::Confirmed
        } else {
            AttemptState::Failed
        },
    );
    if exec.ok
        && let Some(plan) = exec.plan
    {
        let _ = ctx.events.send(AgentEvent::PlanUpdate(plan));
    }
    let feedback = format!("{}\n\n{footer}", exec.output);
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
    completed.result = Some(exec.output.clone());
    if !exec.ok {
        completed.error = Some(exec.output);
    }
    let _ = ctx.events.send(AgentEvent::ToolUpdate {
        message_id: msg_id.clone(),
        record: completed,
    });
    (feedback, exec.ok)
}

pub(super) fn queue_subagent_call(
    ctx: &TurnRunContext<'_>,
    msg_id: &MessageId,
    call: &StreamedToolCall,
    tool_id: &ToolCallId,
    footer: &str,
    out: &mut Vec<SubagentInvocation>,
) -> Option<String> {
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
            return Some(format!("{err_text}\n\n{footer}"));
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
        return Some(format!("{err_text}\n\n{footer}"));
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
            return Some(format!("{err_text}\n\n{footer}"));
        }
    };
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
        call_id: call.id.clone(),
        tool_id: tool_id.clone(),
        args_map,
        role,
        task,
        mode,
    });
    None
}

pub(super) fn execute_subagent_wave_batch(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    msg_id: &MessageId,
    subagent_invocations: Vec<SubagentInvocation>,
    footer: &str,
    deferred_results: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    let needs_write_lease = !matches!(ctx.config.permission_mode, PermissionMode::Plan)
        && subagent_invocations
            .iter()
            .any(|inv| inv.mode == SubagentMode::Write);
    if needs_write_lease
        && let Err(err) = ensure_run_lease(&mut state.run_lease, ctx.config, ctx.run_id)
    {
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
            let _ = append_tool_message(&mut state.transcript, &inv.call_id, &feedback);
        }
        let _ = atomic_write_json(ctx.transcript_path, &state.transcript);
        return Err(err);
    }
    let subagent_attempts: Vec<Option<String>> = subagent_invocations
        .iter()
        .map(|inv| {
            prepare_and_dispatch_attempt(
                ctx.config.sqlite_store.as_ref(),
                ctx.run_id,
                &inv.call_id,
                "spawn_subagent",
            )
        })
        .collect();
    let shared_budget = Mutex::new(ctx.initial_session_usage.combined_with(&state.run_usage));
    let sub_ctx = SubagentExecCtx {
        parent: ctx.config,
        session_allowed: &state.session_allowed,
        executor: ctx.executor,
        events: ctx.events,
        cancel: ctx.cancel,
        shared_budget: &shared_budget,
        active_subagents: ctx.active_subagents,
        session_dir: ctx.session_dir,
        policy_run_id: ctx.run_id,
        pinned_generation: ctx.pinned_generation,
    };
    let wave_results = execute_subagent_wave(&sub_ctx, &subagent_invocations);
    for ((inv, res), attempt_id) in subagent_invocations
        .into_iter()
        .zip(wave_results)
        .zip(subagent_attempts)
    {
        let sub_outcome = match res.rec.status {
            SubagentStatus::Completed => AttemptState::Confirmed,
            SubagentStatus::Cancelled => AttemptState::OutcomeUnknown,
            _ if res.rec.error.as_deref().is_some_and(|e| {
                let lower = e.to_ascii_lowercase();
                lower.contains("time limit") || lower.contains("timed out")
            }) =>
            {
                AttemptState::OutcomeUnknown
            }
            _ => AttemptState::Failed,
        };
        finalize_attempt(
            ctx.config.sqlite_store.as_ref(),
            attempt_id.as_deref(),
            sub_outcome,
        );
        state.run_usage.add_child_usage(&res.child_usage);
        let feedback = format!("{}\n\n{footer}", res.output_text);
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
            completed.error = Some(res.output_text);
        }
        let _ = ctx.events.send(AgentEvent::ToolUpdate {
            message_id: msg_id.clone(),
            record: completed,
        });
        let _ = res.sub_id;
        deferred_results.insert(inv.call_id, feedback);
    }
    Ok(())
}
