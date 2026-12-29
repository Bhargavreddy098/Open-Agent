use super::super::super::artifacts::{
    ArtifactScope, ArtifactStore, PendingToolArtifact, build_head_tail_excerpt,
    persist_artifact_then_commit,
};
use super::super::super::persistence::scrub_tool_result_for_persistence;
use super::super::super::transcript::append_tool_message_with_outcome;
use super::super::{
    AgentEvent, AgentExecutionState, AttemptClaim, AttemptState, MessageId, StreamAccum,
    StreamedToolCall, ToolMessageMetadata, ToolOutcomeKind, TurnRunContext, TurnState, Value,
    emit_failure, finalize_active_subagents, json, make_execution_key, send_finished,
};

pub(super) const SKIPPED_GUARD_MESSAGE: &str =
    "[harness] Skipped due to turn guard before dispatch.";

pub(super) fn build_assistant_tool_call_message(
    tool_calls: &[StreamedToolCall],
    accum: &StreamAccum,
) -> Value {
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
    // Q4: always retain reasoning on disk so flat fields, output_blocks, and
    // canonical_blocks agree; outbound stripping happens on the request clone only.
    if !accum.reasoning.is_empty()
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
    let canonical_blocks = if accum.output_blocks.is_empty() {
        crate::gateway::transport::synthesize_flat_canonical_blocks(
            &accum.opaque_blocks,
            &accum.reasoning,
            &accum.content,
            &tool_calls_json,
            accum.served_connection_id.as_deref(),
            accum.served_model_override.as_deref(),
        )
    } else {
        crate::gateway::transport::output_blocks_to_canonical_checked(
            &accum.output_blocks,
            accum.served_connection_id.as_deref(),
            accum.served_model_override.as_deref(),
        )
    };
    crate::gateway::transport::insert_canonical_blocks(&mut assistant, canonical_blocks);
    assistant
}

#[allow(clippy::too_many_arguments)]
pub(super) fn commit_and_finalize_slot(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    committed_slots: &mut [Option<ToolOutcomeKind>],
    slot_idx: usize,
    call_id: &str,
    tool_name: &str,
    content: &str,
    outcome: ToolOutcomeKind,
    claim: Option<&AttemptClaim>,
    attempt_state: Option<AttemptState>,
) -> Result<(), String> {
    commit_and_finalize_slot_with_artifact(
        ctx,
        state,
        committed_slots,
        slot_idx,
        call_id,
        tool_name,
        content,
        outcome,
        claim,
        attempt_state,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn commit_and_finalize_slot_with_artifact(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    committed_slots: &mut [Option<ToolOutcomeKind>],
    slot_idx: usize,
    call_id: &str,
    tool_name: &str,
    content: &str,
    outcome: ToolOutcomeKind,
    claim: Option<&AttemptClaim>,
    attempt_state: Option<AttemptState>,
    pending_artifact: Option<&PendingToolArtifact>,
) -> Result<(), String> {
    if let (Some(art), Some(data_dir)) = (pending_artifact, ctx.config.data_dir.as_deref()) {
        let fallback_reason = match ArtifactStore::open(data_dir) {
            Ok(store) => {
                let scope = ArtifactScope::new(
                    ctx.config.workspace_root.to_string_lossy(),
                    ctx.config.session_id.as_str(),
                    "main",
                );
                let mut t4_attempted = false;
                let res = persist_artifact_then_commit(
                    &store,
                    &scope,
                    ctx.run_id,
                    art.content.as_bytes(),
                    art.mime_type,
                    false,
                    ctx.secret_values_owned,
                    |meta| {
                        t4_attempted = true;
                        let scrubbed_full = crate::secrets::scrub_text_with_registry(
                            &art.content,
                            ctx.secret_values_owned,
                        );
                        let body = if art.mime_type == "application/json" {
                            json!({
                                "truncated": true,
                                "original_bytes": meta.byte_len,
                                "artifact_id": meta.artifact_id,
                                "hint": "Use read_artifact to read bounded UTF-8 slices."
                            })
                            .to_string()
                        } else {
                            build_head_tail_excerpt(&meta.artifact_id, &scrubbed_full).content
                        };
                        let final_content = if art.suffix.is_empty() {
                            body
                        } else {
                            format!("{body}\n\n{}", art.suffix)
                        };
                        commit_artifact_t4(
                            ctx,
                            state,
                            call_id,
                            tool_name,
                            outcome,
                            claim,
                            &final_content,
                            &meta.artifact_id,
                            meta.byte_len,
                        )
                    },
                );
                match res {
                    Ok(_) => {
                        finish_slot_after_t4(
                            ctx,
                            state,
                            committed_slots,
                            slot_idx,
                            call_id,
                            outcome,
                            claim,
                            attempt_state,
                        );
                        return Ok(());
                    }
                    Err(err) if t4_attempted => {
                        return Err(err.to_string());
                    }
                    Err(err) => {
                        let scrubbed = crate::secrets::scrub_text_with_registry(
                            &err.to_string(),
                            ctx.secret_values_owned,
                        );
                        tracing::warn!(
                            error = %scrubbed,
                            tool = tool_name,
                            "artifact store put failed; falling back to bounded excerpt"
                        );
                        scrubbed
                    }
                }
            }
            Err(err) => {
                let scrubbed = crate::secrets::scrub_text_with_registry(
                    &err.to_string(),
                    ctx.secret_values_owned,
                );
                tracing::warn!(
                    error = %scrubbed,
                    tool = tool_name,
                    "artifact store open failed; falling back to bounded excerpt"
                );
                scrubbed
            }
        };
        let degraded = format!(
            "{}\n\n[harness] artifact spill unavailable ({fallback_reason}); showing bounded excerpt.",
            art.fallback_content
        );
        state.committer.commit_tool_result(
            ctx.transcript_path,
            &mut state.transcript,
            call_id,
            &degraded,
            ToolMessageMetadata {
                name: tool_name,
                is_error: outcome.is_error_default(),
                outcome,
                attempt_id: claim.map(|c| c.attempt_id.as_str()),
                run_id: Some(ctx.run_id),
                agent_scope: Some("main"),
                logical_turn_id: Some(state.logical_turn_id),
            },
        )?;
        finish_slot_after_t4(
            ctx,
            state,
            committed_slots,
            slot_idx,
            call_id,
            outcome,
            claim,
            attempt_state,
        );
        return Ok(());
    }
    state.committer.commit_tool_result(
        ctx.transcript_path,
        &mut state.transcript,
        call_id,
        content,
        ToolMessageMetadata {
            name: tool_name,
            is_error: outcome.is_error_default(),
            outcome,
            attempt_id: claim.map(|c| c.attempt_id.as_str()),
            run_id: Some(ctx.run_id),
            agent_scope: Some("main"),
            logical_turn_id: Some(state.logical_turn_id),
        },
    )?;
    finish_slot_after_t4(
        ctx,
        state,
        committed_slots,
        slot_idx,
        call_id,
        outcome,
        claim,
        attempt_state,
    );
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn commit_artifact_t4(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    call_id: &str,
    tool_name: &str,
    outcome: ToolOutcomeKind,
    claim: Option<&AttemptClaim>,
    final_content: &str,
    artifact_id: &str,
    original_bytes: u64,
) -> Result<(), String> {
    let scrubbed = scrub_tool_result_for_persistence(final_content, ctx.secret_values_owned)?;
    append_tool_message_with_outcome(
        &mut state.transcript,
        call_id,
        &scrubbed,
        ToolMessageMetadata {
            name: tool_name,
            is_error: outcome.is_error_default(),
            outcome,
            attempt_id: claim.map(|c| c.attempt_id.as_str()),
            run_id: Some(ctx.run_id),
            agent_scope: Some("main"),
            logical_turn_id: Some(state.logical_turn_id),
        },
    )?;
    if let Some(obj) = state
        .transcript
        .as_array_mut()
        .and_then(|arr| arr.last_mut())
        .and_then(Value::as_object_mut)
    {
        obj.insert(
            "artifact_id".to_owned(),
            Value::String(artifact_id.to_owned()),
        );
        obj.insert("original_bytes".to_owned(), json!(original_bytes));
        obj.insert("truncated".to_owned(), Value::Bool(true));
    }
    state
        .committer
        .persist_transcript(ctx.transcript_path, &state.transcript)
}

#[allow(clippy::too_many_arguments)]
fn finish_slot_after_t4(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    committed_slots: &mut [Option<ToolOutcomeKind>],
    slot_idx: usize,
    call_id: &str,
    outcome: ToolOutcomeKind,
    claim: Option<&AttemptClaim>,
    attempt_state: Option<AttemptState>,
) {
    if let Some(slot) = committed_slots.get_mut(slot_idx) {
        *slot = Some(outcome);
    }
    // T5 runs strictly AFTER T4 transcript commit succeeds.
    if let (Some(claim), Some(target_state)) = (claim, attempt_state) {
        let key = make_execution_key(ctx.run_id, "main", state.logical_turn_id, call_id);
        state.committer.finalize_or_record_t5(
            ctx.config.sqlite_store.as_ref(),
            &claim.attempt_id,
            &claim.claim_owner,
            target_state,
            key,
            outcome,
            ctx.events,
            &ctx.config.session_id,
            &ctx.config.model,
        );
    }
}

pub(super) fn commit_remaining_skipped(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    tool_calls: &[StreamedToolCall],
    committed_slots: &mut [Option<ToolOutcomeKind>],
    outcome: ToolOutcomeKind,
    message: &str,
) -> Result<(), String> {
    for (slot_idx, call) in tool_calls.iter().enumerate() {
        if committed_slots.get(slot_idx).is_some_and(Option::is_some) {
            continue;
        }
        commit_and_finalize_slot(
            ctx,
            state,
            committed_slots,
            slot_idx,
            &call.id,
            &call.name,
            message,
            outcome,
            None,
            None,
        )?;
    }
    Ok(())
}

pub(super) fn emit_batch_failure(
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

pub(super) fn emit_batch_cancel(ctx: &TurnRunContext<'_>, state: &mut TurnState) {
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
