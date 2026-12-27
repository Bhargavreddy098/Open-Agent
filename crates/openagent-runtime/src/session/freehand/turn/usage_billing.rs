use super::super::usage::resolve_provider_label;
use super::{
    AgentEvent, AgentExecutionState, BilledRequestUsage, Duration, HookTrigger, MessageId,
    StreamAccum, StreamedToolCall, TurnRunContext, TurnState, UsageSource, Value,
    atomic_write_json, billed_request_id, compute_cost_usd, estimate_request_tokens,
    estimate_tokens, execute_hooks_with_timeout, fail_run, finalize_active_subagents,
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
        let turn_cost = if let Some(meta) = effective_pricing
            && meta.is_valid()
        {
            let cache_write = usage.cache_write.unwrap_or(0);
            let uncached = usage
                .prompt
                .saturating_sub(usage.cached)
                .saturating_sub(cache_write);
            let norm = crate::gateway::NormalizedUsage {
                input_tokens: Some(uncached),
                output_tokens: Some(usage.completion),
                cached_read_tokens: Some(usage.cached),
                cache_write_tokens: usage.cache_write,
                reasoning_tokens: usage.reasoning,
                total_tokens_reported: None,
                raw_json: Value::Null,
            };
            let (micros, _) = crate::gateway::transport::compute_cost_micros(
                &norm,
                Some(meta),
                &ctx.config.freehand,
            );
            #[allow(clippy::cast_precision_loss)]
            {
                micros as f64 / 1_000_000.0
            }
        } else {
            compute_cost_usd(
                &ctx.config.freehand,
                usage.prompt,
                usage.cached,
                usage.completion,
            )
        };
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
    state.just_reverted = false;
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
    content: &str,
    opaque_blocks: &[openagent_protocol::messages::OpaqueBlock],
    output_blocks: &[crate::gateway::accumulate::OutputBlock],
) {
    let mut assistant = json!({
        "role": "assistant",
        "content": content,
    });
    if !opaque_blocks.is_empty()
        && let Ok(val) = serde_json::to_value(opaque_blocks)
        && let Some(obj) = assistant.as_object_mut()
    {
        obj.insert("opaque_blocks".to_owned(), val);
    }
    if !output_blocks.is_empty()
        && let Ok(val) = serde_json::to_value(output_blocks)
        && let Some(obj) = assistant.as_object_mut()
    {
        obj.insert("output_blocks".to_owned(), val);
    }
    if let Some(messages) = state.transcript.as_array_mut() {
        messages.push(assistant);
    }
    if let Err(err) = atomic_write_json(ctx.transcript_path, &state.transcript) {
        fail_run(ctx, state, msg_id, err, false);
        return;
    }
    finalize_active_subagents(ctx.events, ctx.active_subagents, false);
    if hooks_active_for_trust(ctx.config)
        && let Some(ext) = ctx.config.extensions.as_ref()
        && !ext.hooks.is_empty()
    {
        let records = execute_hooks_with_timeout(
            &ext.hooks,
            HookTrigger::OnTurnEnd,
            "",
            &ctx.config.workspace_root,
            Duration::from_secs(30),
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
