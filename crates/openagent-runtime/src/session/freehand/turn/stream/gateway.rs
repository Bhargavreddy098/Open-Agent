use super::super::{
    AgentEvent, AgentExecutionState, MessageId, StreamAccum, StreamedToolCall, TurnRunContext,
    UsageInfo, Value, emit_harness_notice,
};

/// Runs a streaming turn through the multi-provider gateway transport.
/// Returns `Ok(true)` when cancelled, `Ok(false)` when complete.
pub(in crate::session::freehand::turn) fn run_gateway_stream(
    ctx: &TurnRunContext<'_>,
    gw: &crate::gateway::transport::GatewayExecutionConfig,
    request_messages: &Value,
    msg_id: &MessageId,
    accum: &mut StreamAccum,
) -> Result<bool, String> {
    let mut gw_effective = gw.clone();
    gw_effective.stream_stall_timeout_secs = ctx.config.freehand.stream_stall_timeout_secs.max(1);
    let conv = crate::gateway::transport::try_openai_messages_to_canonical_for_provider(
        request_messages.as_array().map_or(&[][..], Vec::as_slice),
        // Do not attribute untagged historical `reasoning_details` to the *next* target provider.
        None,
    )?;
    for diag in &conv.diagnostics {
        let notice = match diag {
            crate::gateway::transport::ConversionDiagnostic::UnsupportedMultimodalToolResult {
                tool_call_id,
            } => format!(
                "Omitted unsupported multimodal image payload from tool result `{tool_call_id}`."
            ),
            crate::gateway::transport::ConversionDiagnostic::ToolResultTruncated {
                tool_call_id,
                original_bytes,
            } => format!(
                "Truncated oversized text tool result `{tool_call_id}` ({original_bytes} bytes)."
            ),
            crate::gateway::transport::ConversionDiagnostic::StructuredToolResultLimitExceeded {
                tool_call_id,
                original_bytes,
            } => format!(
                "Structured tool result `{tool_call_id}` ({original_bytes} bytes) exceeded limit."
            ),
            crate::gateway::transport::ConversionDiagnostic::ToolResultDepthExceeded {
                tool_call_id,
            } => format!(
                "Tool result `{tool_call_id}` exceeded maximum JSON nesting depth during inspection."
            ),
            crate::gateway::transport::ConversionDiagnostic::CorruptCanonicalBlocksFallback {
                message_index,
            } => format!(
                "Fell back from corrupt canonical_blocks on assistant message {message_index}."
            ),
            crate::gateway::transport::ConversionDiagnostic::CorruptOutputBlocksFallback {
                message_index,
            } => format!(
                "Fell back to flat transcript fields for assistant message {message_index} due to corrupt output_blocks."
            ),
            crate::gateway::transport::ConversionDiagnostic::UntaggedReasoningDetailsOmitted {
                message_index,
            } => format!(
                "Omitted untagged historical reasoning_details on assistant message {message_index}."
            ),
            crate::gateway::transport::ConversionDiagnostic::InvalidMultimodalToolResult {
                tool_call_id,
                reason,
            } => format!(
                "Invalid multimodal tool result `{tool_call_id}`: {reason}."
            ),
            crate::gateway::transport::ConversionDiagnostic::CorruptOpaqueBlockOmitted {
                message_index,
            } => format!(
                "Omitted corrupt flat opaque_blocks entry on assistant message {message_index}."
            ),
        };
        emit_harness_notice(
            ctx.events,
            &ctx.config.session_id,
            &ctx.config.model,
            String::new(),
            Some(notice),
        );
    }
    let canonical = conv.messages;
    let source_kind = if gw_effective.provider_id.as_str() == "managed"
        || gw_effective
            .provider_preset
            .as_deref()
            .is_some_and(|p| p.trim().eq_ignore_ascii_case("managed gateway"))
    {
        openagent_protocol::ProviderSourceKind::ManagedBackend
    } else if ctx.config.auth_mode == openagent_protocol::AuthHeaderMode::BifrostVirtualKey
        || gw_effective.provider_preset.as_deref().is_some_and(|p| {
            let lower = p.trim().to_ascii_lowercase();
            lower == "bifrost local" || lower == "self-hosted bifrost"
        })
    {
        openagent_protocol::ProviderSourceKind::SelfHostedGateway
    } else {
        openagent_protocol::ProviderSourceKind::Byok
    };
    let primary_target = crate::gateway::transport::ProviderFallbackTarget {
        target: crate::gateway::ProviderTarget {
            provider_id: gw_effective.provider_id.clone(),
            api_kind: gw_effective.api_kind,
            base_url: ctx.config.base_url.clone(),
            auth_mode: ctx.config.auth_mode,
            provider_preset: gw_effective.provider_preset.clone(),
            model_id: ctx.config.model.clone(),
            capabilities: gw_effective.capabilities,
        },
        source_kind,
        connection_id: gw_effective.connection_id.clone(),
        api_key: ctx.config.api_key.clone(),
        pricing: gw_effective.pricing,
    };
    let tool_slice: Vec<Value> = ctx.tools.as_array().cloned().unwrap_or_default();
    let stream_msg_id = msg_id.clone();
    let res = crate::gateway::transport::execute_gateway_stream(
        primary_target,
        &gw_effective.fallback_targets,
        &canonical,
        ctx.bundle.system_prompt(),
        &tool_slice,
        &gw_effective,
        ctx.max_retries,
        ctx.config.freehand.reasoning_effort,
        ctx.cancel,
        |ev| match ev {
            crate::gateway::NormalizedStreamEvent::TextDelta(d) => {
                let _ = ctx
                    .events
                    .send(AgentEvent::StateChange(AgentExecutionState::Streaming));
                let _ = ctx.events.send(AgentEvent::Token {
                    message_id: stream_msg_id.clone(),
                    delta: d.clone(),
                });
            }
            crate::gateway::NormalizedStreamEvent::ReasoningDelta(d)
                if gw_effective.stream_reasoning =>
            {
                let _ = ctx
                    .events
                    .send(AgentEvent::StateChange(AgentExecutionState::Thinking));
                let _ = ctx.events.send(AgentEvent::Reasoning {
                    message_id: stream_msg_id.clone(),
                    delta: d.clone(),
                });
            }
            _ => {}
        },
    )?;
    if res.cancelled {
        return Ok(true);
    }
    if !res.omitted_blocks.is_empty() {
        emit_omitted_block_notices(
            ctx.events,
            &ctx.config.session_id,
            &res.served_by.model_id,
            res.served_by.api_kind,
            &res.omitted_blocks,
        );
    }
    for notice in &res.fallback_notices {
        emit_harness_notice(
            ctx.events,
            &ctx.config.session_id,
            &res.served_by.model_id,
            String::new(),
            Some(notice.clone()),
        );
    }
    accum.content = res.text;
    accum.reasoning = res.reasoning;
    accum.refusal = res.refusal.unwrap_or_default();
    accum.output_blocks = res.output_blocks;
    accum.opaque_blocks = res.opaque_blocks;
    accum.execution_eligibility = res.execution_eligibility;
    accum.accepted_attempt = res.accepted_attempt;
    if !res.served_by.provider_id.is_empty() {
        accum.served_provider_override = Some(res.served_by.provider_id.as_str().to_owned());
    }
    accum.served_connection_id = res.served_connection_id;
    accum.served_model_override = Some(res.served_by.model_id).filter(|s| !s.trim().is_empty());
    accum.served_pricing_override = res.served_pricing;
    if matches!(
        accum.execution_eligibility,
        crate::gateway::decoder::ToolExecutionEligibility::Eligible
    ) {
        for (idx, tc) in res.tool_calls.into_iter().enumerate() {
            let id = tc
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let name = tc
                .pointer("/function/name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let raw_arguments = tc
                .get("rawArguments")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let args = tc
                .pointer("/function/arguments")
                .and_then(Value::as_str)
                .map_or_else(|| raw_arguments.clone().unwrap_or_default(), str::to_owned);
            let thought_signature = tc
                .get("thoughtSignature")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let item_id = tc.get("itemId").and_then(Value::as_str).map(str::to_owned);
            accum.tool_calls_map.insert(
                idx,
                StreamedToolCall {
                    id,
                    name,
                    arguments: args,
                    raw_arguments,
                    thought_signature,
                    item_id,
                },
            );
        }
    }
    if res.usage.has_any_tokens() {
        accum.turn_usage = Some(UsageInfo {
            // Keep UsageInfo.prompt inclusive so compute_cost_usd never double-subtracts cached tokens.
            prompt: res.usage.context_input_tokens(),
            completion: res.usage.output_tokens.unwrap_or(0),
            cached: res.usage.cached_read_tokens.unwrap_or(0),
            cache_write: res.usage.cache_write_tokens,
            reasoning: res.usage.reasoning_tokens,
        });
        accum.turn_raw_usage = Some(res.usage.raw_json);
    }
    Ok(false)
}

pub(in crate::session::freehand) fn emit_omitted_block_notices(
    events: &std::sync::mpsc::Sender<AgentEvent>,
    session_id: &openagent_protocol::SessionId,
    model_id: &str,
    api_kind: openagent_protocol::messages::ApiKind,
    omitted_blocks: &[openagent_protocol::messages::OmittedBlock],
) {
    let cap = super::super::MAX_OMITTED_BLOCK_NOTICES;
    for block in omitted_blocks.iter().take(cap) {
        let notice = format!(
            "Omitted block `{}` (provider `{}`, api `{}`) when routing to {}: {}",
            block.block_type,
            block.provider_id.as_str(),
            block.api_kind.as_str(),
            api_kind.as_str(),
            block.notice
        );
        emit_harness_notice(events, session_id, model_id, String::new(), Some(notice));
    }
    if omitted_blocks.len() > cap {
        let remaining = omitted_blocks.len() - cap;
        emit_harness_notice(
            events,
            session_id,
            model_id,
            String::new(),
            Some(format!(
                "Omitted {remaining} additional provider-specific block(s) when routing to {}.",
                api_kind.as_str()
            )),
        );
    }
}
