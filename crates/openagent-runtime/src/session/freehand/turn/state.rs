use super::{
    AgentEvent, AgentExecutionState, AtomicBool, BTreeMap, BTreeSet, BashExecutor, Duration,
    FreehandTurnConfig, IncrementalToolCommitter, Instant, InstructionBundle, MessageId, Mutex,
    Path, PermissionResponse, PolicyGeneration, PolicyRequest, Receiver, ResolvedMcpTool,
    RunLeaseGuard, RunUsage, Sender, SessionUsage, StreamedToolCall, SubagentId, SubagentRecord,
    UsageInfo, Value, emit_failure, estimate_request_tokens, finalize_active_subagents,
    send_finished, try_emergency_compact,
};
use crate::gateway::handle::CancelHandle;

pub(super) struct TurnRunContext<'a> {
    pub(super) config: &'a FreehandTurnConfig,
    pub(super) executor: &'a dyn BashExecutor,
    pub(super) events: &'a Sender<AgentEvent>,
    pub(super) decisions: &'a Receiver<PermissionResponse>,
    pub(super) cancel_handle: &'a CancelHandle,
    pub(super) cancel: &'a AtomicBool,
    pub(super) client: Option<&'a reqwest::blocking::Client>,
    pub(super) endpoint: &'a str,
    pub(super) run_id: &'a str,
    pub(super) pinned_generation: PolicyGeneration,
    pub(super) initial_session_usage: &'a SessionUsage,
    pub(super) active_subagents: &'a Mutex<BTreeMap<SubagentId, SubagentRecord>>,
    pub(super) session_dir: &'a Path,
    pub(super) transcript_path: &'a Path,
    pub(super) backup_path: &'a Path,
    pub(super) bundle: &'a InstructionBundle,
    pub(super) tools: &'a Value,
    pub(super) resolved_mcp_tools: &'a [ResolvedMcpTool],
    pub(super) secret_values_owned: &'a [String],
    pub(super) max_retries: u32,
    pub(super) context_limit: u64,
    pub(super) started: Instant,
    pub(super) run_recovery_budget:
        Option<&'a Mutex<crate::session::freehand::recovery::budgets::RunRecoveryBudget>>,
    pub(super) budget_ledger:
        Option<&'a crate::session::freehand::recovery::budgets::RunBudgetLedger>,
}

pub(super) struct TurnState {
    pub(super) policy_request: PolicyRequest,
    pub(super) session_allowed: BTreeSet<String>,
    pub(super) new_permanent_rules: Vec<String>,
    pub(super) run_usage: RunUsage,
    pub(super) transcript: Value,
    pub(super) turn: u64,
    pub(super) last_batch_tool_ids: Vec<String>,
    pub(super) stream_options_disabled: bool,
    pub(super) reasoning_content_stripped: bool,
    pub(super) overflow_compact_retried: bool,
    pub(super) emergency_compacted_this_turn: bool,
    pub(super) last_prompt_tokens_if_unmodified: Option<u64>,
    pub(super) transcript_revision: u64,
    pub(super) logical_turn_id: i64,
    pub(super) committer: IncrementalToolCommitter,
    pub(super) consecutive_tool_failures: u32,
    pub(super) last_tool_signature: Option<String>,
    pub(super) repeated_tool_calls: u32,
    pub(super) run_lease: Option<RunLeaseGuard>,
}

pub(super) struct StreamAccum {
    pub(super) content: String,
    pub(super) reasoning: String,
    pub(super) refusal: String,
    pub(super) output_blocks: Vec<crate::gateway::accumulate::OutputBlock>,
    pub(super) opaque_blocks: Vec<openagent_protocol::messages::OpaqueBlock>,
    pub(super) tool_calls_map: BTreeMap<usize, StreamedToolCall>,
    pub(super) execution_eligibility: crate::gateway::decoder::ToolExecutionEligibility,
    pub(super) turn_usage: Option<UsageInfo>,
    pub(super) turn_raw_usage: Option<Value>,
    pub(super) accepted_attempt: u32,
    pub(super) served_provider_override: Option<String>,
    pub(super) served_connection_id: Option<String>,
    pub(super) served_model_override: Option<String>,
    pub(super) served_pricing_override: Option<openagent_protocol::ModelPricingMeta>,
}

impl StreamAccum {
    pub(super) fn new() -> Self {
        Self {
            content: String::new(),
            reasoning: String::new(),
            refusal: String::new(),
            output_blocks: Vec::new(),
            opaque_blocks: Vec::new(),
            tool_calls_map: BTreeMap::new(),
            execution_eligibility: crate::gateway::decoder::ToolExecutionEligibility::Eligible,
            turn_usage: None,
            turn_raw_usage: None,
            accepted_attempt: 0,
            served_provider_override: None,
            served_connection_id: None,
            served_model_override: None,
            served_pricing_override: None,
        }
    }
}

pub(super) fn cancel_run(ctx: &TurnRunContext<'_>, state: TurnState, msg_id: Option<MessageId>) {
    finalize_active_subagents(ctx.events, ctx.active_subagents, true);
    let mut run_usage = state.run_usage;
    run_usage.elapsed_secs = ctx.started.elapsed().as_secs();
    let _ = ctx
        .events
        .send(AgentEvent::StateChange(AgentExecutionState::Cancelled));
    if let Some(message_id) = msg_id {
        let _ = ctx.events.send(AgentEvent::MessageEnd {
            message_id,
            error: None,
        });
    }
    send_finished(
        ctx.events,
        false,
        Some("Generation stopped by user.".to_owned()),
        run_usage,
        state.session_allowed,
        state.new_permanent_rules,
    );
}

pub(super) fn fail_run(
    ctx: &TurnRunContext<'_>,
    state: TurnState,
    msg_id: MessageId,
    error: String,
    cancel_subagents: bool,
) {
    finalize_active_subagents(ctx.events, ctx.active_subagents, cancel_subagents);
    let mut run_usage = state.run_usage;
    run_usage.elapsed_secs = ctx.started.elapsed().as_secs();
    emit_failure(
        ctx.events,
        msg_id,
        error,
        run_usage,
        state.session_allowed,
        state.new_permanent_rules,
    );
}

pub(super) fn maybe_emergency_compact(ctx: &TurnRunContext<'_>, state: &mut TurnState) {
    if !ctx
        .config
        .freehand
        .context_management
        .emergency_compact_enabled
        || state.emergency_compacted_this_turn
        || ctx.context_limit == 0
    {
        return;
    }
    let context_for_check = state
        .last_prompt_tokens_if_unmodified
        .unwrap_or_else(|| estimate_request_tokens(&state.transcript, ctx.tools));
    let threshold = f64::from(
        ctx.config
            .freehand
            .context_management
            .emergency_compact_threshold
            .clamp(0.5, 1.0),
    );
    #[allow(clippy::cast_precision_loss)]
    let utilization = context_for_check as f64 / ctx.context_limit as f64;
    if utilization < threshold {
        return;
    }
    state.emergency_compacted_this_turn = true;
    let reason = format!(
        "context utilization {:.0}% >= {:.0}%",
        utilization * 100.0,
        threshold * 100.0
    );
    if try_emergency_compact(
        ctx.transcript_path,
        ctx.session_dir,
        &mut state.transcript,
        ctx.events,
        ctx.config,
        crate::session::freehand::compaction::EmergencyCompactOptions {
            reason: &reason,
            cancel: ctx.cancel_handle,
            preserve_active_batch: true,
        },
    )
    .is_ok()
    {
        state.last_prompt_tokens_if_unmodified = None;
        state.transcript_revision = state.transcript_revision.saturating_add(1);
        state.committer.refresh_cache_from_disk(ctx.transcript_path);
    }
}

pub(super) fn check_turn_guards(
    ctx: &TurnRunContext<'_>,
    turn_token_total: u64,
    turn_started: Instant,
) -> Option<String> {
    if ctx.config.freehand.max_turn_tokens > 0
        && turn_token_total > ctx.config.freehand.max_turn_tokens
    {
        return Some(format!(
            "FREEHAND stopped: turn token cap exceeded ({turn_token_total} of {} tokens).",
            ctx.config.freehand.max_turn_tokens
        ));
    }
    if let Some(limit) = ctx.config.freehand.turn_timeout_secs
        && turn_started.elapsed() >= Duration::from_secs(limit)
    {
        return Some(format!(
            "FREEHAND stopped: turn timebox of {limit}s exceeded."
        ));
    }
    None
}
