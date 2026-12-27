use super::super::{
    AgentEvent, AgentExecutionState, BTreeMap, Duration, INTERRUPTED_TOOL_RESULT, Instant,
    McpCallOutcome, MessageId, Ordering, POLICY_CHANGED_ERROR, POLICY_CHANGED_TOOL_MESSAGE,
    StreamAccum, StreamedToolCall, SubagentInvocation, ToolCallId, ToolStatus, TurnRunContext,
    TurnState, Value, append_tool_message, atomic_write_json, build_tool_record, emit_failure,
    finalize_active_subagents, handle_load_skill_call, handle_mcp_tool_call, json,
    note_tool_failure, policy_generation_is_current, send_finished, snapshot_transcript,
    subagent_tool_call_signature,
};
use super::bash::{BashCallOutcome, execute_bash_call};
use super::extensions::{
    execute_subagent_wave_batch, execute_update_plan_call, queue_subagent_call,
};

pub(in crate::session::freehand::turn) enum BatchOutcome {
    Continue,
    Stop,
}

pub(in crate::session::freehand::turn) fn execute_tool_batch(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    msg_id: &MessageId,
    tool_calls: &[StreamedToolCall],
    accum: &StreamAccum,
    footer: &str,
    turn_started: Instant,
) -> BatchOutcome {
    let tool_calls_json: Vec<Value> = tool_calls
        .iter()
        .map(|call| {
            let mut obj = json!({
                "id": call.id,
                "type": "function",
                "function": { "name": call.name, "arguments": call.arguments }
            });
            if let Some(sig) = &call.thought_signature {
                obj["thoughtSignature"] = Value::String(sig.clone());
            }
            if let Some(item_id) = &call.item_id {
                obj["itemId"] = Value::String(item_id.clone());
            }
            if let Some(raw) = &call.raw_arguments {
                obj["rawArguments"] = Value::String(raw.clone());
            }
            obj
        })
        .collect();
    let mut assistant = json!({
        "role": "assistant",
        "content": if accum.content.is_empty() { Value::Null } else { Value::String(accum.content.clone()) },
        "tool_calls": tool_calls_json,
    });
    if !accum.reasoning.is_empty()
        && !state.reasoning_content_stripped
        && let Some(obj) = assistant.as_object_mut()
    {
        obj.insert(
            "reasoning_content".to_owned(),
            Value::String(accum.reasoning.clone()),
        );
    }
    if !accum.opaque_blocks.is_empty()
        && let Ok(val) = serde_json::to_value(&accum.opaque_blocks)
        && let Some(obj) = assistant.as_object_mut()
    {
        obj.insert("opaque_blocks".to_owned(), val);
    }
    if !accum.output_blocks.is_empty()
        && let Ok(val) = serde_json::to_value(&accum.output_blocks)
        && let Some(obj) = assistant.as_object_mut()
    {
        obj.insert("output_blocks".to_owned(), val);
    }
    if let Some(messages) = state.transcript.as_array_mut() {
        messages.push(assistant);
    }
    if let Err(err) = atomic_write_json(ctx.transcript_path, &state.transcript) {
        emit_batch_failure(ctx, state, msg_id.clone(), err, false);
        return BatchOutcome::Stop;
    }
    if let Err(err) = snapshot_transcript(ctx.transcript_path, ctx.backup_path) {
        emit_batch_failure(ctx, state, msg_id.clone(), err, false);
        return BatchOutcome::Stop;
    }
    state.backup_available = true;
    let batch_ids: Vec<String> = tool_calls.iter().map(|c| c.id.clone()).collect();
    let mut subagent_invocations: Vec<SubagentInvocation> = Vec::new();
    let mut deferred_results: BTreeMap<String, String> = BTreeMap::new();
    let mut guard_stop: Option<String> = None;
    let max_tool_failures = ctx.config.freehand.max_consecutive_tool_failures;
    let max_repeated = ctx.config.freehand.max_repeated_tool_calls;

    if !policy_generation_is_current(ctx.config, ctx.pinned_generation) {
        for call in tool_calls {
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
            let _ = append_tool_message(&mut state.transcript, &call.id, &feedback);
        }
        let _ = atomic_write_json(ctx.transcript_path, &state.transcript);
        emit_batch_failure(
            ctx,
            state,
            msg_id.clone(),
            POLICY_CHANGED_ERROR.to_owned(),
            true,
        );
        return BatchOutcome::Stop;
    }

    for call in tool_calls {
        if ctx.cancel.load(Ordering::Relaxed) {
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
        let tool_id = ToolCallId::new(call.id.clone());
        if call.raw_arguments.is_some() {
            let err_msg = format!(
                "Invalid arguments for tool `{}`: raw malformed arguments cannot be executed.",
                call.name
            );
            let mut failed =
                build_tool_record(&tool_id, &call.name, BTreeMap::new(), ToolStatus::Error);
            failed.error = Some(err_msg.clone());
            failed.result = Some(err_msg.clone());
            let _ = ctx.events.send(AgentEvent::ToolUpdate {
                message_id: msg_id.clone(),
                record: failed,
            });
            deferred_results.insert(call.id.clone(), format!("{err_msg}\n\n{footer}"));
            if let Some(reason) = note_tool_failure(
                &mut state.consecutive_tool_failures,
                max_tool_failures,
                &call.name,
            ) {
                guard_stop = Some(reason);
                break;
            }
            continue;
        }
        let signature =
            if let Ok(parsed) = serde_json::from_str::<BTreeMap<String, Value>>(&call.arguments) {
                subagent_tool_call_signature(&call.name, &parsed)
            } else {
                format!("{}::raw::{}", call.name, call.arguments)
            };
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
                let (feedback, ok) = execute_update_plan_call(ctx, msg_id, call, &tool_id, footer);
                deferred_results.insert(call.id.clone(), feedback);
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
            "spawn_subagent" => {
                if let Some(err_fb) = queue_subagent_call(
                    ctx,
                    msg_id,
                    call,
                    &tool_id,
                    footer,
                    &mut subagent_invocations,
                ) {
                    deferred_results.insert(call.id.clone(), err_fb);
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
                let parsed_skill = if call.raw_arguments.is_some() {
                    Err(
                        "Invalid JSON object arguments for `load_skill`: raw malformed arguments cannot be executed.",
                    )
                } else {
                    match crate::gateway::decoder::parse_tool_args_strict(&call.arguments, true) {
                        crate::gateway::ToolCallArguments::Parsed(Value::Object(map)) => {
                            Ok(map.into_iter().collect::<BTreeMap<String, Value>>())
                        }
                        _ => Err(
                            "Invalid JSON object arguments for `load_skill`: expected JSON object.",
                        ),
                    }
                };
                let args_map: BTreeMap<String, Value> = match parsed_skill {
                    Ok(map) => map,
                    Err(err_msg) => {
                        let mut failed = build_tool_record(
                            &tool_id,
                            "load_skill",
                            BTreeMap::new(),
                            ToolStatus::Error,
                        );
                        failed.error = Some(err_msg.to_owned());
                        let _ = ctx.events.send(AgentEvent::ToolUpdate {
                            message_id: msg_id.clone(),
                            record: failed,
                        });
                        deferred_results.insert(call.id.clone(), format!("{err_msg}\n\n{footer}"));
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
                    &args_map,
                    ctx.config.extensions.as_ref(),
                    ctx.config,
                    footer,
                    ctx.events,
                );
                deferred_results.insert(call.id.clone(), feedback);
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
                    if call.raw_arguments.is_some() {
                        let err_msg = format!(
                            "Invalid arguments for MCP tool `{}`: raw malformed arguments cannot be executed.",
                            resolved_mcp.fn_name
                        );
                        let mut failed = build_tool_record(
                            &tool_id,
                            &resolved_mcp.fn_name,
                            BTreeMap::new(),
                            ToolStatus::Error,
                        );
                        failed.error = Some(err_msg.clone());
                        let _ = ctx.events.send(AgentEvent::ToolUpdate {
                            message_id: msg_id.clone(),
                            record: failed,
                        });
                        deferred_results.insert(call.id.clone(), format!("{err_msg}\n\n{footer}"));
                        if let Some(reason) = note_tool_failure(
                            &mut state.consecutive_tool_failures,
                            max_tool_failures,
                            &resolved_mcp.fn_name,
                        ) {
                            guard_stop = Some(reason);
                            break;
                        }
                        continue;
                    }
                    let (args_val, args_map) = if let crate::gateway::ToolCallArguments::Parsed(
                        Value::Object(map),
                    ) =
                        crate::gateway::decoder::parse_tool_args_strict(&call.arguments, true)
                    {
                        let args_map: BTreeMap<String, Value> = map.clone().into_iter().collect();
                        (Value::Object(map), args_map)
                    } else {
                        let err_msg = format!(
                            "Invalid arguments for MCP tool `{}`: expected a valid JSON object.",
                            resolved_mcp.fn_name
                        );
                        let mut failed = build_tool_record(
                            &tool_id,
                            &resolved_mcp.fn_name,
                            BTreeMap::new(),
                            ToolStatus::Error,
                        );
                        failed.error = Some(err_msg.clone());
                        let _ = ctx.events.send(AgentEvent::ToolUpdate {
                            message_id: msg_id.clone(),
                            record: failed,
                        });
                        deferred_results.insert(call.id.clone(), format!("{err_msg}\n\n{footer}"));
                        if let Some(reason) = note_tool_failure(
                            &mut state.consecutive_tool_failures,
                            max_tool_failures,
                            &resolved_mcp.fn_name,
                        ) {
                            guard_stop = Some(reason);
                            break;
                        }
                        continue;
                    };
                    match handle_mcp_tool_call(
                        &tool_id,
                        msg_id,
                        resolved_mcp,
                        args_val,
                        args_map,
                        ctx.config,
                        &mut state.policy_request,
                        ctx.run_id,
                        ctx.pinned_generation,
                        &mut state.run_lease,
                        ctx.secret_values_owned,
                        &mut state.session_allowed,
                        &mut state.new_permanent_rules,
                        footer,
                        ctx.events,
                        ctx.decisions,
                        ctx.cancel,
                    ) {
                        McpCallOutcome::Continue(feedback, ok) => {
                            deferred_results.insert(call.id.clone(), feedback);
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
                            emit_batch_cancel(ctx, state);
                            return BatchOutcome::Stop;
                        }
                        McpCallOutcome::PolicyRevoked(feedback) => {
                            let _ = append_tool_message(&mut state.transcript, &call.id, &feedback);
                            let _ = atomic_write_json(ctx.transcript_path, &state.transcript);
                            emit_batch_failure(
                                ctx,
                                state,
                                msg_id.clone(),
                                POLICY_CHANGED_ERROR.to_owned(),
                                true,
                            );
                            return BatchOutcome::Stop;
                        }
                        McpCallOutcome::LeaseConflict(err, feedback) => {
                            let _ = append_tool_message(&mut state.transcript, &call.id, &feedback);
                            let _ = atomic_write_json(ctx.transcript_path, &state.transcript);
                            emit_batch_failure(ctx, state, msg_id.clone(), err, false);
                            return BatchOutcome::Stop;
                        }
                    }
                } else if call.name == "bash" {
                    match execute_bash_call(ctx, state, msg_id, call, &tool_id, footer) {
                        BashCallOutcome::Continue { feedback, stop } => {
                            if let Some(fb) = feedback {
                                deferred_results.insert(call.id.clone(), fb);
                            }
                            if let Some(reason) = stop {
                                guard_stop = Some(reason);
                            }
                        }
                        BashCallOutcome::Cancelled => {
                            emit_batch_cancel(ctx, state);
                            return BatchOutcome::Stop;
                        }
                        BashCallOutcome::PolicyRevoked(feedback) => {
                            let _ = append_tool_message(&mut state.transcript, &call.id, &feedback);
                            let _ = atomic_write_json(ctx.transcript_path, &state.transcript);
                            emit_batch_failure(
                                ctx,
                                state,
                                msg_id.clone(),
                                POLICY_CHANGED_ERROR.to_owned(),
                                true,
                            );
                            return BatchOutcome::Stop;
                        }
                        BashCallOutcome::LeaseConflict(err, feedback) => {
                            let _ = append_tool_message(&mut state.transcript, &call.id, &feedback);
                            let _ = atomic_write_json(ctx.transcript_path, &state.transcript);
                            emit_batch_failure(ctx, state, msg_id.clone(), err, false);
                            return BatchOutcome::Stop;
                        }
                        BashCallOutcome::Fatal(err) => {
                            emit_batch_failure(ctx, state, msg_id.clone(), err, false);
                            return BatchOutcome::Stop;
                        }
                    }
                } else {
                    let err_msg = format!(
                        "Unsupported tool `{}`: available tools are bash, update_plan, spawn_subagent, and enabled extensions.",
                        call.name
                    );
                    let args_map: BTreeMap<String, Value> =
                        serde_json::from_str(&call.arguments).unwrap_or_default();
                    let mut failed =
                        build_tool_record(&tool_id, &call.name, args_map, ToolStatus::Error);
                    failed.error = Some(err_msg.clone());
                    let _ = ctx.events.send(AgentEvent::ToolUpdate {
                        message_id: msg_id.clone(),
                        record: failed,
                    });
                    deferred_results.insert(call.id.clone(), format!("{err_msg}\n\n{footer}"));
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
            &mut deferred_results,
        )
    {
        emit_batch_failure(ctx, state, msg_id.clone(), err, false);
        return BatchOutcome::Stop;
    }

    for call_id in &batch_ids {
        let content = deferred_results
            .remove(call_id)
            .unwrap_or_else(|| INTERRUPTED_TOOL_RESULT.to_owned());
        if let Err(err) = append_tool_message(&mut state.transcript, call_id, &content) {
            emit_batch_failure(ctx, state, msg_id.clone(), err, false);
            return BatchOutcome::Stop;
        }
    }
    if let Err(err) = atomic_write_json(ctx.transcript_path, &state.transcript) {
        emit_batch_failure(ctx, state, msg_id.clone(), err, false);
        return BatchOutcome::Stop;
    }
    state.last_batch_tool_ids = batch_ids;
    state.last_turn_footer = Some(footer.to_owned());
    state.emergency_compacted_this_turn = false;
    state.transcript_revision = state.transcript_revision.saturating_add(1);
    if let Some(reason) = guard_stop {
        emit_batch_failure(ctx, state, msg_id.clone(), reason, false);
        return BatchOutcome::Stop;
    }
    BatchOutcome::Continue
}

fn emit_batch_failure(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    msg_id: MessageId,
    error: String,
    cancel_subagents: bool,
) {
    finalize_active_subagents(ctx.events, ctx.active_subagents, cancel_subagents);
    state.run_usage.elapsed_secs = ctx.started.elapsed().as_secs();
    emit_failure(
        ctx.events,
        msg_id,
        error,
        std::mem::take(&mut state.run_usage),
        std::mem::take(&mut state.session_allowed),
        std::mem::take(&mut state.new_permanent_rules),
    );
}

fn emit_batch_cancel(ctx: &TurnRunContext<'_>, state: &mut TurnState) {
    finalize_active_subagents(ctx.events, ctx.active_subagents, true);
    state.run_usage.elapsed_secs = ctx.started.elapsed().as_secs();
    let _ = ctx
        .events
        .send(AgentEvent::StateChange(AgentExecutionState::Cancelled));
    send_finished(
        ctx.events,
        false,
        Some("Generation stopped by user.".to_owned()),
        std::mem::take(&mut state.run_usage),
        std::mem::take(&mut state.session_allowed),
        std::mem::take(&mut state.new_permanent_rules),
    );
}
