//! Helper builders, projection/compilation, persistence, and trace utilities
//! for unified main-agent turn execution (`ExecutionMode::Unified`).

use super::super::super::compaction::{CompactionError, ProjectionConfig};
use super::super::super::persistence::scrub_tool_result_for_persistence;
use super::super::super::recovery::budgets::{
    BudgetReservation, RunBudgetLedger, RunRecoveryBudget,
};
use super::super::super::recovery::{AttemptContext, AttemptError};
use super::super::usage::compute_priced_cost_usd;
use super::super::{
    AgentEvent, AgentExecutionState, BilledRequestUsage, EMERGENCY_COMPACT_KEEP_RECENT,
    FreehandTurnConfig, StreamAccum, StreamedToolCall, TurnRunContext, TurnState, UsageInfo,
    UsageSource, Value, billed_request_id, emit_harness_notice, estimate_tokens, json,
    prepare_compile_inputs, record_billed_usage_for_target,
};
use super::gateway::emit_omitted_block_notices;
use crate::agent::{HarnessNotice, HarnessNoticeKind};
use crate::gateway::accumulate::OutputBlock;
use crate::gateway::client::error::PartialStreamSnapshot;
use crate::gateway::client::request::Credential;
use crate::gateway::decoder::ToolExecutionEligibility;
use crate::gateway::handle::CancelObserver;
use crate::gateway::target::{TargetSpec, normalize_connection_id};
use crate::gateway::transport::{
    ConversionDiagnostic, ProviderFallbackTarget, output_blocks_to_canonical_checked,
    synthesize_flat_canonical_blocks, try_openai_messages_to_canonical_for_provider,
};
use crate::gateway::{
    CompileOptions, CompiledProviderRequest, NormalizedUsage, ProviderAdapter, ProviderTarget,
    ReasoningMode, ToolResultRepresentation,
};
use crate::secrets::{SecretProtectionOutcome, protect_outbound_text, scrub_text_with_registry};
use crate::telemetry::{TraceEvent, TraceUsage, emit_trace_event};
use openagent_protocol::messages::{
    ApiKind, CanonicalMessage, CanonicalRole, ContentBlock, OmittedBlock, OpaqueBlock,
};
use openagent_protocol::{
    AuthHeaderMode, BearerToken, ModelCapabilities, ProviderId, ProviderSourceKind,
};
use std::sync::Mutex;
use std::sync::mpsc::Sender;

/// Edge-triggered `AgentExecutionState` emitter that suppresses duplicate consecutive states.
pub(super) struct StateEmitter<'a> {
    events: &'a Sender<AgentEvent>,
    last: Option<AgentExecutionState>,
}

impl<'a> StateEmitter<'a> {
    pub(super) const fn new(events: &'a Sender<AgentEvent>) -> Self {
        Self { events, last: None }
    }

    pub(super) fn emit(&mut self, next: AgentExecutionState) {
        if self.last != Some(next) {
            self.last = Some(next);
            let _ = self.events.send(AgentEvent::StateChange(next));
        }
    }

    pub(super) const fn note_external(&mut self, state: AgentExecutionState) {
        self.last = Some(state);
    }

    pub(super) const fn current(&self) -> Option<AgentExecutionState> {
        self.last
    }

    pub(super) const fn sync_from(&mut self, other: &StateEmitter<'_>) {
        if other.last.is_some() {
            self.last = other.last;
        }
    }
}

pub(super) fn resolve_source_kind(
    provider_id: &ProviderId,
    provider_preset: Option<&str>,
    auth_mode: AuthHeaderMode,
) -> ProviderSourceKind {
    if provider_id.as_str() == "managed"
        || provider_preset.is_some_and(|p| p.trim().eq_ignore_ascii_case("managed gateway"))
    {
        ProviderSourceKind::ManagedBackend
    } else if auth_mode == AuthHeaderMode::BifrostVirtualKey
        || provider_preset.is_some_and(|p| {
            let lower = p.trim().to_ascii_lowercase();
            lower == "bifrost local" || lower == "self-hosted bifrost"
        })
    {
        ProviderSourceKind::SelfHostedGateway
    } else {
        ProviderSourceKind::Byok
    }
}

fn credential_from_key(raw: Option<&str>) -> Credential {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        Some(key) => Credential::Key(BearerToken::new(key.to_owned())),
        None => Credential::None,
    }
}

/// Snapshots primary and fallback [`TargetSpec`] entries once at run start.
pub(in crate::session::freehand) fn snapshot_target_specs(
    config: &FreehandTurnConfig,
) -> Vec<TargetSpec> {
    let gw = config.gateway.as_ref();
    let provider_id = gw
        .map(|g| g.provider_id.clone())
        .filter(|id| !id.is_empty())
        .unwrap_or_else(|| ProviderId::new("openai"));
    let api_kind = gw.map_or(ApiKind::OpenAiChatCompletions, |g| g.api_kind);
    let preset = gw.and_then(|g| g.provider_preset.clone());
    let primary = TargetSpec {
        source_kind: resolve_source_kind(&provider_id, preset.as_deref(), config.auth_mode),
        connection_id: gw.and_then(|g| normalize_connection_id(g.connection_id.as_deref())),
        target: ProviderTarget {
            provider_id,
            api_kind,
            base_url: config.base_url.clone(),
            auth_mode: config.auth_mode,
            provider_preset: preset,
            model_id: config.model.clone(),
            capabilities: gw.map_or_else(ModelCapabilities::default, |g| g.capabilities),
        },
        max_output_tokens: gw.and_then(|g| g.generation.max_output_tokens),
        pricing: gw.and_then(|g| g.pricing),
        credential: credential_from_key(config.api_key.as_deref()),
    };
    let mut specs = Vec::with_capacity(1 + gw.map_or(0, |g| g.fallback_targets.len()));
    specs.push(primary);
    if let Some(gw_cfg) = gw {
        for fb in &gw_cfg.fallback_targets {
            specs.push(fallback_to_spec(fb));
        }
    }
    specs
}

fn fallback_to_spec(fb: &ProviderFallbackTarget) -> TargetSpec {
    TargetSpec {
        source_kind: fb.source_kind,
        connection_id: normalize_connection_id(fb.connection_id.as_deref()),
        target: fb.target.clone(),
        max_output_tokens: None,
        pricing: fb.pricing,
        credential: credential_from_key(fb.api_key.as_deref()),
    }
}

pub(in crate::session::freehand) fn new_budget_ledger(
    config: &FreehandTurnConfig,
    initial_session_usage: &openagent_protocol::SessionUsage,
) -> RunBudgetLedger {
    let max_tokens = config.freehand.max_session_tokens;
    if max_tokens == 0 {
        return RunBudgetLedger::new(0);
    }
    let remaining = max_tokens
        .saturating_sub(initial_session_usage.total_tokens)
        .max(1);
    RunBudgetLedger::new(remaining)
}

pub(super) enum ProjectionAbort {
    Cancelled,
    SecretBlocked(String),
}

pub(super) fn build_turn_projection(
    ctx: &TurnRunContext<'_>,
    transcript: &Value,
    run_budget: &Mutex<RunRecoveryBudget>,
    cancel: &CancelObserver,
) -> Result<(Vec<Value>, bool), ProjectionAbort> {
    let conversation: Vec<Value> = crate::instructions::transcript_messages(transcript)
        .unwrap_or(&[])
        .iter()
        .filter(|m| {
            !matches!(
                m.get("role").and_then(Value::as_str),
                Some("system" | "developer")
            )
        })
        .cloned()
        .collect();
    let system_prompt_overhead = estimate_tokens(ctx.bundle.system_prompt());
    let tool_schema_overhead =
        estimate_tokens(&serde_json::to_string(ctx.tools).unwrap_or_default());
    let proj_cfg = ProjectionConfig {
        context_window_tokens: ctx.context_limit,
        proactive_compact_ratio: ctx
            .config
            .freehand
            .context_management
            .validated_proactive_compact_ratio(),
        keep_recent: EMERGENCY_COMPACT_KEEP_RECENT,
        system_prompt_overhead,
        reserved_output_tokens: crate::context::DEFAULT_RESERVED_OUTPUT_TOKENS,
        tool_schema_overhead,
        reasoning_overhead: crate::context::DEFAULT_REASONING_OVERHEAD_TOKENS,
        extra_secrets: ctx.secret_values_owned.to_vec(),
    };
    let mut guard = run_budget
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match super::super::super::compaction::build_compacted_projection(
        &conversation,
        &proj_cfg,
        &mut guard,
        cancel,
    ) {
        Ok(proj) => Ok((proj.messages, proj.compacted)),
        Err(CompactionError::Cancelled) => Err(ProjectionAbort::Cancelled),
        Err(CompactionError::SecretBlocked(reason)) => Err(ProjectionAbort::SecretBlocked(reason)),
        Err(CompactionError::NoCompactableContent) => Ok((conversation, false)),
        Err(
            err @ (CompactionError::BudgetExhausted(_)
            | CompactionError::InvalidRatio(_)
            | CompactionError::GuardRejected(_)),
        ) => {
            let _ = ctx.events.send(AgentEvent::HarnessNotice(HarnessNotice {
                kind: HarnessNoticeKind::General,
                message: format!("Proactive compaction skipped: {err}"),
            }));
            Ok((conversation, false))
        }
    }
}

pub(super) struct CompiledAttempt {
    pub(super) target: ProviderTarget,
    pub(super) compiled: CompiledProviderRequest,
    pub(super) diagnostics: Vec<ConversionDiagnostic>,
    pub(super) estimated_tokens: u64,
    pub(super) reservation: BudgetReservation,
}

fn strip_canonical_reasoning(messages: &mut [CanonicalMessage]) {
    for msg in messages.iter_mut() {
        if msg.role == CanonicalRole::Assistant {
            msg.blocks
                .retain(|block| !matches!(block, ContentBlock::Reasoning(_)));
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compile_attempt_request(
    ctx: &TurnRunContext<'_>,
    spec: &TargetSpec,
    projected_messages: &[Value],
    attempt_ctx: &AttemptContext,
    is_proactively_compacted: bool,
    transcript_revision: u64,
    context_cache: &mut crate::harness::ContextCache,
    ledger: &RunBudgetLedger,
) -> Result<CompiledAttempt, AttemptError> {
    let mut working = projected_messages.to_vec();
    if attempt_ctx.compacted {
        let cancel_obs = ctx.cancel_handle.observer();
        match super::super::super::compaction::compact_for_overflow_retry(
            &working,
            EMERGENCY_COMPACT_KEEP_RECENT,
            ctx.secret_values_owned,
            ctx.bundle.bundle_id(),
            &cancel_obs,
        ) {
            Ok(compacted) => working = compacted,
            Err(CompactionError::SecretBlocked(reason)) => {
                let msg = format!("Reactive compaction blocked by secret policy: {reason}");
                return Err(AttemptError::Compile(msg));
            }
            Err(err) => {
                let msg = format!("Reactive compaction failed closed: {err}");
                let _ = ctx.events.send(AgentEvent::HarnessNotice(HarnessNotice {
                    kind: HarnessNoticeKind::General,
                    message: msg.clone(),
                }));
                return Err(AttemptError::Compile(msg));
            }
        }
    }

    let working_val = Value::Array(working);
    let (envelope, origins) =
        prepare_compile_inputs(ctx.bundle, &working_val, transcript_revision, ctx.run_id);
    let request_messages = if !is_proactively_compacted && !attempt_ctx.compacted {
        super::super::super::instructions::compile_with_context_cache(
            context_cache,
            ctx.bundle,
            &envelope,
            &origins,
            transcript_revision,
            &working_val,
        )
    } else {
        match crate::harness::compile_request_with_revision(
            ctx.bundle,
            &envelope,
            &[],
            &origins,
            Some(transcript_revision),
        ) {
            Ok(compiled) => Value::Array(compiled.messages),
            Err(_) => working_val,
        }
    };

    let conv = try_openai_messages_to_canonical_for_provider(
        request_messages.as_array().map_or(&[][..], Vec::as_slice),
        None,
    )
    .map_err(AttemptError::Compile)?;
    let mut canonical = conv.messages;
    if attempt_ctx.strip_reasoning_content {
        strip_canonical_reasoning(&mut canonical);
    }

    let mut target = spec.target.clone();
    if attempt_ctx.strip_stream_options {
        target.capabilities.stream_usage = false;
    }

    let gw = ctx.config.gateway.as_ref();
    let continuation = gw
        .and_then(|g| g.continuation.as_ref())
        .filter(|c| c.provider_id == target.provider_id && c.api_kind == target.api_kind);
    let opts = CompileOptions {
        system_prompt: ctx.bundle.system_prompt().to_owned(),
        tools: ctx.tools.as_array().cloned().unwrap_or_default(),
        stream: target.capabilities.streaming,
        reasoning_mode: ctx
            .config
            .freehand
            .reasoning_effort
            .map(|effort| ReasoningMode::Enabled {
                effort: Some(effort),
                budget_tokens: None,
            }),
        stream_reasoning: gw.is_none_or(|g| g.stream_reasoning),
        enable_parallel_tool_calls: gw.is_none_or(|g| g.enable_parallel_tool_calls),
        generation: gw.map_or_else(Default::default, |g| g.generation.clone()),
        reasoning_effort: ctx.config.freehand.reasoning_effort,
        stateless_responses: target.api_kind == ApiKind::OpenAiResponses && continuation.is_none(),
        connection_id: spec.connection_id.clone(),
        max_output_tokens: spec.max_output_tokens,
        continuation: continuation.cloned(),
        ..CompileOptions::default()
    };

    let mut compiled = ProviderAdapter::for_api_kind(target.api_kind)
        .compile_checked(&target, &canonical, &opts, None)
        .map_err(|err| AttemptError::Compile(err.to_string()))?;

    let mut extra_secrets = ctx.secret_values_owned.to_vec();
    if let Some(key) = spec.credential.expose_secret() {
        extra_secrets.push(key.to_owned());
    }
    let body_text = serde_json::to_string(&compiled.body)
        .map_err(|err| AttemptError::Compile(format!("serialize compiled body: {err}")))?;
    match protect_outbound_text(&body_text, &extra_secrets, true) {
        SecretProtectionOutcome::Scrubbed {
            text,
            redacted_count,
        } => {
            if redacted_count > 0 || text != body_text {
                if let Ok(scrubbed_val) = serde_json::from_str::<Value>(&text) {
                    compiled.body = scrubbed_val;
                } else {
                    return Err(AttemptError::Compile(
                        "Outbound request blocked by secret policy: scrubbed request JSON could not be reparsed"
                            .to_owned(),
                    ));
                }
            }
        }
        SecretProtectionOutcome::BlockOutbound { reason } => {
            // `unified.rs` captures this compile error and `attempt_dispatch.rs`
            // emits `HarnessNoticeKind::SecretBlocked` once at terminal turn failure.
            return Err(AttemptError::Compile(format!(
                "Outbound request blocked by secret policy: {reason}"
            )));
        }
    }

    let estimated_tokens = estimate_tokens(&body_text).max(1);
    let reservation = ledger
        .reserve(estimated_tokens)
        .map_err(|err| AttemptError::Compile(err.to_string()))?;

    Ok(CompiledAttempt {
        target,
        compiled,
        diagnostics: conv.diagnostics,
        estimated_tokens,
        reservation,
    })
}

pub(super) fn emit_compile_notices(
    ctx: &TurnRunContext<'_>,
    model_id: &str,
    api_kind: ApiKind,
    diagnostics: &[ConversionDiagnostic],
    representations: &[ToolResultRepresentation],
    omitted_blocks: &[OmittedBlock],
) {
    for diag in diagnostics {
        let notice = match diag {
            ConversionDiagnostic::UnsupportedMultimodalToolResult { tool_call_id } => format!(
                "Omitted unsupported multimodal image payload from tool result `{tool_call_id}`."
            ),
            ConversionDiagnostic::ToolResultTruncated {
                tool_call_id,
                original_bytes,
            } => format!(
                "Truncated oversized text tool result `{tool_call_id}` ({original_bytes} bytes)."
            ),
            ConversionDiagnostic::StructuredToolResultLimitExceeded {
                tool_call_id,
                original_bytes,
            } => format!(
                "Structured tool result `{tool_call_id}` ({original_bytes} bytes) exceeded limit."
            ),
            ConversionDiagnostic::ToolResultDepthExceeded { tool_call_id } => format!(
                "Tool result `{tool_call_id}` exceeded maximum JSON nesting depth during inspection."
            ),
            ConversionDiagnostic::CorruptCanonicalBlocksFallback { message_index } => format!(
                "Fell back from corrupt canonical_blocks on assistant message {message_index}."
            ),
            ConversionDiagnostic::CorruptOutputBlocksFallback { message_index } => format!(
                "Fell back to flat transcript fields for assistant message {message_index} due to corrupt output_blocks."
            ),
            ConversionDiagnostic::UntaggedReasoningDetailsOmitted { message_index } => format!(
                "Omitted untagged historical reasoning_details on assistant message {message_index}."
            ),
            ConversionDiagnostic::InvalidMultimodalToolResult {
                tool_call_id,
                reason,
            } => format!("Invalid multimodal tool result `{tool_call_id}`: {reason}."),
            ConversionDiagnostic::CorruptOpaqueBlockOmitted { message_index } => format!(
                "Omitted corrupt flat opaque_blocks entry on assistant message {message_index}."
            ),
        };
        emit_harness_notice(
            ctx.events,
            &ctx.config.session_id,
            model_id,
            String::new(),
            Some(notice),
        );
    }

    for rep in representations {
        if let ToolResultRepresentation::PartialUnsupportedMedia {
            tool_call_id,
            omitted_images,
            reason,
        } = rep
        {
            let _ = ctx.events.send(AgentEvent::HarnessNotice(HarnessNotice {
                kind: HarnessNoticeKind::UnsupportedMedia,
                message: format!(
                    "Tool result `{tool_call_id}` omitted {omitted_images} unsupported image(s): {reason}"
                ),
            }));
        }
    }

    if !omitted_blocks.is_empty() {
        emit_omitted_block_notices(
            ctx.events,
            &ctx.config.session_id,
            model_id,
            api_kind,
            omitted_blocks,
        );
    }
}

pub(super) fn populate_stream_accum(
    accum: &mut StreamAccum,
    model_resp: &mut super::attempt_dispatch::CompletedModelResponse,
    spec: &TargetSpec,
    accepted_attempt: u32,
) {
    accum.content = std::mem::take(&mut model_resp.text);
    accum.reasoning = std::mem::take(&mut model_resp.reasoning);
    accum.refusal = model_resp.refusal.take().unwrap_or_default();
    accum.output_blocks = std::mem::take(&mut model_resp.output_blocks);
    accum.opaque_blocks = std::mem::take(&mut model_resp.opaque_blocks);
    accum.execution_eligibility = model_resp.eligibility;
    accum.accepted_attempt = accepted_attempt;
    if !spec.target.provider_id.is_empty() {
        accum.served_provider_override = Some(spec.target.provider_id.as_str().to_owned());
    }
    accum.served_connection_id.clone_from(&spec.connection_id);
    accum.served_model_override =
        (!spec.target.model_id.trim().is_empty()).then(|| spec.target.model_id.clone());
    accum.served_pricing_override = spec.pricing;

    if matches!(model_resp.eligibility, ToolExecutionEligibility::Eligible) {
        for tc in std::mem::take(&mut model_resp.tool_calls) {
            let (arguments, raw_arguments) = match tc.arguments {
                crate::gateway::ToolCallArguments::Parsed(val) => (val.to_string(), None),
                crate::gateway::ToolCallArguments::InvalidRaw { raw, .. } => {
                    (raw.clone(), Some(raw))
                }
            };
            accum.tool_calls_map.insert(
                tc.index,
                StreamedToolCall {
                    id: tc.id,
                    name: tc.name,
                    arguments,
                    raw_arguments,
                    thought_signature: tc.thought_signature,
                    item_id: tc.item_id,
                },
            );
        }
    }

    if model_resp.usage.has_any_tokens() {
        accum.turn_usage = Some(UsageInfo {
            prompt: model_resp.usage.context_input_tokens(),
            completion: model_resp.usage.output_tokens.unwrap_or(0),
            cached: model_resp.usage.cached_read_tokens.unwrap_or(0),
            cache_write: model_resp.usage.cache_write_tokens,
            reasoning: model_resp.usage.reasoning_tokens,
        });
        accum.turn_raw_usage = Some(model_resp.usage.raw_json.clone());
    }
}

/// Persists non-executable assistant output (`Refusal` or `PartialStreamSnapshot`)
/// without any `"tool_calls"` field or `OutputBlock::ToolCall` entries.
#[allow(clippy::too_many_arguments)]
pub(super) fn persist_non_tool_assistant_message(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    text: &str,
    reasoning: &str,
    refusal: Option<&str>,
    output_blocks: &[OutputBlock],
    opaque_blocks: &[OpaqueBlock],
    served_connection_id: Option<&str>,
    served_model_id: Option<&str>,
) -> Result<(), String> {
    let scrubbed_text = scrub_tool_result_for_persistence(text, ctx.secret_values_owned)
        .unwrap_or_else(|_| scrub_text_with_registry(text, ctx.secret_values_owned));
    let scrubbed_reasoning = scrub_tool_result_for_persistence(reasoning, ctx.secret_values_owned)
        .unwrap_or_else(|_| scrub_text_with_registry(reasoning, ctx.secret_values_owned));
    let scrubbed_refusal = refusal
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| scrub_text_with_registry(s, ctx.secret_values_owned));

    let mut non_tool_blocks: Vec<OutputBlock> = output_blocks
        .iter()
        .filter(|b| !matches!(b, OutputBlock::ToolCall(_)))
        .cloned()
        .collect();
    if non_tool_blocks.is_empty()
        && let Some(ref ref_text) = scrubbed_refusal
    {
        non_tool_blocks.push(OutputBlock::Refusal(ref_text.clone()));
    }

    let has_content = !scrubbed_text.is_empty()
        || !scrubbed_reasoning.is_empty()
        || scrubbed_refusal.is_some()
        || !non_tool_blocks.is_empty()
        || !opaque_blocks.is_empty();
    if !has_content {
        return Ok(());
    }

    let mut assistant = json!({
        "role": "assistant",
        "content": scrubbed_text,
    });
    if !scrubbed_reasoning.is_empty()
        && let Some(obj) = assistant.as_object_mut()
    {
        obj.insert(
            "reasoning_content".to_owned(),
            Value::String(scrubbed_reasoning.clone()),
        );
    }
    if !opaque_blocks.is_empty()
        && let Ok(val) = serde_json::to_value(opaque_blocks)
        && let Some(obj) = assistant.as_object_mut()
    {
        obj.insert("opaque_blocks".to_owned(), val);
    }
    if !non_tool_blocks.is_empty()
        && let Ok(val) = serde_json::to_value(&non_tool_blocks)
        && let Some(obj) = assistant.as_object_mut()
    {
        obj.insert("output_blocks".to_owned(), val);
    }
    let canonical_blocks = if non_tool_blocks.is_empty() {
        synthesize_flat_canonical_blocks(
            opaque_blocks,
            &scrubbed_reasoning,
            &scrubbed_text,
            &[],
            served_connection_id,
            served_model_id,
        )
    } else {
        output_blocks_to_canonical_checked(&non_tool_blocks, served_connection_id, served_model_id)
    };
    crate::gateway::transport::insert_canonical_blocks(&mut assistant, canonical_blocks);
    if let Some(messages) = state.transcript.as_array_mut() {
        messages.push(assistant);
    }
    state
        .committer
        .persist_transcript(ctx.transcript_path, &state.transcript)
}

pub(super) fn account_partial_usage(
    ctx: &TurnRunContext<'_>,
    state: &mut TurnState,
    current_turn: u64,
    partial: &PartialStreamSnapshot,
    spec: Option<&TargetSpec>,
    attempt: u32,
) {
    if !partial.usage.has_any_tokens() {
        return;
    }
    let prompt = partial.usage.context_input_tokens();
    let cached = partial.usage.cached_read_tokens.unwrap_or(0);
    let completion = partial.usage.output_tokens.unwrap_or(0);
    let pricing = spec.and_then(|s| s.pricing);
    let turn_cost = compute_priced_cost_usd(
        &ctx.config.freehand,
        prompt,
        cached,
        partial.usage.cache_write_tokens,
        completion,
        partial.usage.reasoning_tokens,
        pricing,
    );
    state.run_usage.input_tokens = state.run_usage.input_tokens.saturating_add(prompt);
    state.run_usage.cached_tokens = state.run_usage.cached_tokens.saturating_add(cached);
    state.run_usage.output_tokens = state.run_usage.output_tokens.saturating_add(completion);
    state.run_usage.cost_usd += turn_cost;
    state.run_usage.last_context_tokens = prompt;

    let provider = spec
        .map(|s| s.target.provider_id.as_str().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_owned());
    let model = spec
        .map(|s| s.target.model_id.clone())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| ctx.config.model.clone());
    let raw_usage_json =
        serde_json::to_string(&partial.usage.raw_json).unwrap_or_else(|_| "{}".to_owned());
    record_billed_usage_for_target(
        ctx.config,
        &billed_request_id(ctx.run_id, current_turn, attempt),
        ctx.run_id,
        &provider,
        &model,
        &BilledRequestUsage {
            run_id: ctx.run_id,
            turn_index: current_turn,
            attempt,
            prompt_tokens: prompt,
            completion_tokens: completion,
            cost_usd: turn_cost,
            source: UsageSource::Provider,
            raw_usage_json,
        },
    );
}

pub(super) fn has_semantic_partial_output(partial: &PartialStreamSnapshot) -> bool {
    !partial.text.is_empty()
        || !partial.reasoning.is_empty()
        || partial
            .refusal
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty())
        || !partial.opaque_blocks.is_empty()
        || partial
            .blocks
            .iter()
            .any(|b| !matches!(b, OutputBlock::ToolCall(_)))
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_unified_trace(
    ctx: &TurnRunContext<'_>,
    logical_turn_id: i64,
    attempt_id: &str,
    connection_id: Option<&str>,
    phase: &str,
    error_class: Option<&str>,
    recovery_decision: Option<&str>,
    duration_ms: u64,
    usage: Option<&NormalizedUsage>,
) {
    let trace_usage = usage.filter(|u| u.has_any_tokens()).map(|u| TraceUsage {
        input_tokens: u.input_tokens.unwrap_or(0),
        output_tokens: u.output_tokens.unwrap_or(0),
        cached_input_tokens: u.cached_read_tokens.unwrap_or(0),
        reasoning_tokens: u.reasoning_tokens.unwrap_or(0),
    });
    emit_trace_event(&TraceEvent {
        session_id: ctx.config.session_id.as_str().to_owned(),
        run_id: ctx.run_id.to_owned(),
        logical_turn_id: u64::try_from(logical_turn_id.max(1)).unwrap_or(1),
        agent_scope: "main".to_owned(),
        attempt_id: attempt_id.to_owned(),
        tool_call_id: None,
        connection_id: connection_id.map(str::to_owned),
        phase: phase.to_owned(),
        error_class: error_class.map(str::to_owned),
        recovery_decision: recovery_decision.map(str::to_owned),
        duration_ms,
        usage: trace_usage,
    });
}
