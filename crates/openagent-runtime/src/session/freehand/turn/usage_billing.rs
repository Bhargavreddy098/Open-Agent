use super::super::usage::{compute_priced_cost_usd, resolve_provider_label};
use super::{
    AgentEvent, AgentExecutionState, BilledRequestUsage, Duration, HookTrigger, MessageId,
    StreamAccum, StreamedToolCall, TurnRunContext, TurnState, UsageSource, Value,
    billed_request_id, compute_cost_usd, estimate_request_tokens, estimate_tokens,
    execute_hooks_with_timeout, fail_run, finalize_active_subagents,
    format_harness_footer_with_limit, hooks_active_for_trust, json, record_billed_usage_for_target,
    record_billed_usage_row, send_finished,
};

/// Updates run usage, records immutable billing row, and returns `(footer, turn_token_total)`.
pub(super) fn account_turn_usage(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    current_turn: u64,
    accum: &StreamAccum,
    tool_calls: &[StreamedToolCall],
) -> (String, u64) {
    let turn_token_total;
    let context_tokens = if let Some(usage) = accum.turn_usage {
        let effective_pricing = accum
            .served_pricing_override
            .or_else(|| ctx.config.gateway.as_ref().and_then(|g| g.pricing));
        let turn_cost = compute_priced_cost_usd(
            &ctx.config.freehand,
            usage.prompt,
            usage.cached,
            usage.cache_write,
            usage.completion,
            usage.reasoning,
            effective_pricing,
        );
        state.run_usage.input_tokens = state.run_usage.input_tokens.saturating_add(usage.prompt);
        state.run_usage.cached_tokens = state.run_usage.cached_tokens.saturating_add(usage.cached);
        state.run_usage.output_tokens = state
            .run_usage
            .output_tokens
            .saturating_add(usage.completion);
        state.run_usage.cost_usd += turn_cost;
        state.run_usage.last_context_tokens = usage.prompt;
        state.last_prompt_tokens_if_unmodified = Some(usage.prompt);
        turn_token_total = usage.prompt.saturating_add(usage.completion);
        let raw_usage_json = accum
            .turn_raw_usage
            .as_ref()
            .and_then(|value| serde_json::to_string(value).ok())
            .unwrap_or_else(|| "{}".to_owned());
        let billed_provider = accum
            .served_provider_override
            .clone()
            .unwrap_or_else(|| resolve_provider_label(ctx.config));
        let billed_model = accum
            .served_model_override
            .clone()
            .unwrap_or_else(|| ctx.config.model.clone());
        record_billed_usage_for_target(
            ctx.config,
            &billed_request_id(ctx.run_id, current_turn, accum.accepted_attempt),
            ctx.run_id,
            &billed_provider,
            &billed_model,
            &BilledRequestUsage {
                run_id: ctx.run_id,
                turn_index: current_turn,
                attempt: accum.accepted_attempt,
                prompt_tokens: usage.prompt,
                completion_tokens: usage.completion,
                cost_usd: turn_cost,
                source: UsageSource::Provider,
                raw_usage_json,
            },
        );
        usage.prompt
    } else {
        let est_prompt = estimate_request_tokens(&state.transcript, ctx.tools);
        let tc_text: String = tool_calls
            .iter()
            .map(|c| format!("{}{}", c.name, c.arguments))
            .collect::<Vec<_>>()
            .join(" ");
        let est_out = estimate_tokens(&accum.content)
            .saturating_add(estimate_tokens(&accum.reasoning))
            .saturating_add(estimate_tokens(&tc_text));
        let turn_cost = compute_cost_usd(&ctx.config.freehand, est_prompt, 0, est_out);
        state.run_usage.input_tokens = state.run_usage.input_tokens.saturating_add(est_prompt);
        state.run_usage.output_tokens = state.run_usage.output_tokens.saturating_add(est_out);
        state.run_usage.cost_usd += turn_cost;
        state.run_usage.last_context_tokens = est_prompt;
        state.run_usage.estimated = true;
        state.last_prompt_tokens_if_unmodified = None;
        turn_token_total = est_prompt.saturating_add(est_out);
        let raw_usage_json = json!({
            "estimated": true,
            "prompt_tokens": est_prompt,
            "completion_tokens": est_out,
        })
        .to_string();
        record_billed_usage_row(
            ctx.config,
            &BilledRequestUsage {
                run_id: ctx.run_id,
                turn_index: current_turn,
                attempt: accum.accepted_attempt,
                prompt_tokens: est_prompt,
                completion_tokens: est_out,
                cost_usd: turn_cost,
                source: UsageSource::Estimated,
                raw_usage_json,
            },
        );
        est_prompt
    };
    state.turn = current_turn;
    state.run_usage.turns = state.turn;
    state.run_usage.elapsed_secs = ctx.started.elapsed().as_secs();
    state.overflow_compact_retried = false;

    let combined = ctx.initial_session_usage.combined_with(&state.run_usage);
    let footer = format_harness_footer_with_limit(
        combined.total_turns,
        context_tokens,
        ctx.context_limit,
        combined.total_input_tokens,
        combined.total_cached_tokens,
        combined.total_output_tokens,
        combined.total_cost_usd,
        combined.total_elapsed_secs / 60,
    );
    (footer, turn_token_total)
}

pub(super) fn finish_without_tool_calls(
    ctx: &TurnRunContext<'_>,
    mut state: TurnState,
    msg_id: MessageId,
    accum: &StreamAccum,
) {
    let mut assistant = json!({
        "role": "assistant",
        "content": accum.content,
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
            &[],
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
    if let Some(messages) = state.transcript.as_array_mut() {
        messages.push(assistant);
    }
    if let Err(err) = state
        .committer
        .persist_transcript(ctx.transcript_path, &state.transcript)
    {
        fail_run(ctx, state, msg_id, err, false);
        return;
    }
    finalize_active_subagents(ctx.events, ctx.active_subagents, false);
    if hooks_active_for_trust(ctx.config)
        && let Some(ext) = ctx.config.extensions.as_ref()
        && !ext.hooks.is_empty()
        && !ctx.cancel.load(std::sync::atomic::Ordering::Relaxed)
        && super::super::policy::policy_generation_is_current(ctx.config, ctx.pinned_generation)
    {
        let records = execute_hooks_with_timeout(
            &ext.hooks,
            HookTrigger::OnTurnEnd,
            "",
            &ctx.config.workspace_root,
            &ctx.config.workspace_trust,
            Duration::from_secs(30),
            Some(ctx.cancel_handle),
        );
        for rec in records {
            let _ = ctx.events.send(AgentEvent::HookExecuted(rec));
        }
    }
    let _ = ctx
        .events
        .send(AgentEvent::StateChange(AgentExecutionState::Completed));
    send_finished(
        ctx.events,
        true,
        None,
        state.run_usage,
        state.session_allowed,
        state.new_permanent_rules,
    );
}
