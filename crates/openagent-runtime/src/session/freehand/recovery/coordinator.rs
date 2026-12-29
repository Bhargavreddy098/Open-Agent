//! Unified logical request coordinator decoupling transport retries from schema/compaction
//! recovery, enforcing `Retry-After` minimum delays, replay-unsafe hard stops, and global caps.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use openagent_protocol::{FallbackReason, ProviderSourceKind};

use super::budgets::{DEFAULT_MAX_TOTAL_WAIT, RunRecoveryBudget};
use super::{
    AttemptContext, AttemptError, AttemptResult, DecisionInput, LogicalRequestResult,
    RecoveryAction, RecoveryOutcome, ReplayBoundary, SchemaPatch, SendKind,
    is_context_overflow_error, is_reasoning_content_error, replay_unsafe_boundary_crossed,
};
use crate::agent::is_stream_options_error;
use crate::gateway::client::cancel::CancelToken;
use crate::gateway::client::error::{GatewayError, TimeoutStage};
use crate::gateway::recovery_types::{
    Clock, JitterSource, LogicalRequestBudget, LogicalRequestPolicy, RetryDelayDecision,
    compute_retry_delay, parse_retry_after,
};

struct RunState {
    send_kind: SendKind,
    strip_stream_options: bool,
    strip_reasoning_content: bool,
    compacted: bool,
    compactions_applied: u32,
    target_index: usize,
    envelope_started: bool,
    boundary: ReplayBoundary,
    total_wait: Duration,
}

impl RunState {
    const fn context(&self, attempt_number: u32) -> AttemptContext {
        AttemptContext {
            attempt_number,
            send_kind: self.send_kind,
            strip_stream_options: self.strip_stream_options,
            strip_reasoning_content: self.strip_reasoning_content,
            compacted: self.compacted,
            target_index: self.target_index,
        }
    }

    fn finish<T>(
        self,
        value: Option<T>,
        outcome: RecoveryOutcome,
        last_error: Option<AttemptError>,
        budget: LogicalRequestBudget,
        applied_patches: Vec<SchemaPatch>,
    ) -> LogicalRequestResult<T> {
        LogicalRequestResult {
            value,
            outcome,
            budget,
            envelope_started: self.envelope_started,
            boundary: self.boundary,
            applied_patches,
            compactions_applied: self.compactions_applied,
            target_index: self.target_index,
            last_error,
            total_wait: self.total_wait,
        }
    }
}

/// Coordinates compile-first validation, decoupled schema/compaction recovery,
/// transport retry limits, `Retry-After` minimum delays, and global send caps.
pub(crate) struct RecoveryCoordinator {
    policy: LogicalRequestPolicy,
    clock: Arc<dyn Clock>,
    jitter: Arc<dyn JitterSource>,
    overall_deadline: Instant,
    max_total_wait: Duration,
}

impl RecoveryCoordinator {
    /// Creates a new coordinator bounded by `policy`, `overall_deadline`, and
    /// [`DEFAULT_MAX_TOTAL_WAIT`].
    pub(crate) fn new(
        policy: LogicalRequestPolicy,
        clock: Arc<dyn Clock>,
        jitter: Arc<dyn JitterSource>,
        overall_deadline: Instant,
    ) -> Self {
        Self {
            policy,
            clock,
            jitter,
            overall_deadline,
            max_total_wait: DEFAULT_MAX_TOTAL_WAIT,
        }
    }

    fn can_send(input: &DecisionInput<'_>) -> bool {
        input.request_budget.can_attempt()
            && input.run_budget.total_sends < input.run_budget.max_total_sends
    }

    fn fallback_or_stop(
        input: &DecisionInput<'_>,
        reason: FallbackReason,
        stop: RecoveryOutcome,
    ) -> RecoveryAction {
        if input.has_next_fallback
            && Self::can_send(input)
            && input.run_budget.fallbacks < input.run_budget.max_fallbacks
        {
            RecoveryAction::Fallback { reason }
        } else {
            RecoveryAction::HardStop { outcome: stop }
        }
    }

    fn retry_or_fallback(
        &self,
        input: &DecisionInput<'_>,
        server_retry_after: Option<Duration>,
        reason: FallbackReason,
        stop: RecoveryOutcome,
    ) -> RecoveryAction {
        let limit = self.policy.transport_retry_limit(input.source_kind);
        if input.request_budget.transport_retries_used < limit && Self::can_send(input) {
            match compute_retry_delay(
                &self.policy,
                input.request_budget.attempts_used,
                server_retry_after,
                input.remaining_deadline,
                self.jitter.as_ref(),
            ) {
                RetryDelayDecision::Wait(delay)
                    if input.total_wait.saturating_add(delay) <= self.max_total_wait =>
                {
                    return RecoveryAction::RetrySame {
                        delay,
                        is_transport_retry: true,
                    };
                }
                RetryDelayDecision::Wait(_) | RetryDelayDecision::DeclineRetry => {}
            }
        }
        Self::fallback_or_stop(input, reason, stop)
    }

    fn decide_status_action(
        &self,
        input: &DecisionInput<'_>,
        status: u16,
        excerpt: &str,
        retry_after_raw: Option<&str>,
    ) -> RecoveryAction {
        if matches!(status, 400 | 422) {
            let can_schema = Self::can_send(input)
                && input.run_budget.schema_recoveries < input.run_budget.max_schema_recoveries;
            if can_schema
                && !input.applied_stream_options_strip
                && is_stream_options_error(status, excerpt)
            {
                return RecoveryAction::ApplySchemaPatch {
                    patch: SchemaPatch::StripStreamOptions,
                };
            }
            if can_schema
                && !input.applied_reasoning_strip
                && is_reasoning_content_error(status, excerpt)
            {
                return RecoveryAction::ApplySchemaPatch {
                    patch: SchemaPatch::StripReasoningContent,
                };
            }
            if !input.already_compacted
                && Self::can_send(input)
                && input.run_budget.compactions < input.run_budget.max_compactions
                && is_context_overflow_error(status, excerpt)
            {
                return RecoveryAction::CompactAndResend;
            }
            return RecoveryAction::HardStop {
                outcome: RecoveryOutcome::HttpPolicy,
            };
        }
        match status {
            401 | 403 => Self::fallback_or_stop(
                input,
                FallbackReason::AuthOrMissingKey,
                RecoveryOutcome::HttpPolicy,
            ),
            404 | 410 => Self::fallback_or_stop(
                input,
                FallbackReason::ModelUnavailable,
                RecoveryOutcome::HttpPolicy,
            ),
            429 => {
                let server_delay =
                    retry_after_raw.and_then(|raw| parse_retry_after(&[raw], input.now_system));
                self.retry_or_fallback(
                    input,
                    server_delay,
                    FallbackReason::RateLimited,
                    RecoveryOutcome::HttpPolicy,
                )
            }
            500..=599 => self.retry_or_fallback(
                input,
                None,
                FallbackReason::ServerError,
                RecoveryOutcome::TransportRetryable,
            ),
            _ => RecoveryAction::HardStop {
                outcome: RecoveryOutcome::HttpPolicy,
            },
        }
    }

    /// Evaluates the next recovery action for a failed attempt.
    pub(crate) fn decide_next_action(&self, input: &DecisionInput<'_>) -> RecoveryAction {
        if input.is_cancelled {
            let outcome = if input.dispatched {
                RecoveryOutcome::CancelledPostDispatch
            } else {
                RecoveryOutcome::CancelledPreDispatch
            };
            return RecoveryAction::HardStop { outcome };
        }
        match input.error {
            AttemptError::Compile(_) | AttemptError::PreWriteConnect(_) => {
                return RecoveryAction::HardStop {
                    outcome: RecoveryOutcome::LocalPreSend,
                };
            }
            AttemptError::OutcomeUnknown => {
                return RecoveryAction::HardStop {
                    outcome: RecoveryOutcome::OutcomeUnknown,
                };
            }
            AttemptError::IncompleteTools => {
                return RecoveryAction::HardStop {
                    outcome: RecoveryOutcome::BlockedIncompleteTools,
                };
            }
            AttemptError::Gateway(_) => {}
        }
        if replay_unsafe_boundary_crossed(input.boundary) {
            let outcome = match input.error {
                AttemptError::Gateway(GatewayError::Cancelled | GatewayError::Shutdown) => {
                    RecoveryOutcome::CancelledPostDispatch
                }
                AttemptError::Gateway(GatewayError::Stream(_) | GatewayError::Timeout(_)) => {
                    RecoveryOutcome::DisconnectPartial
                }
                _ => RecoveryOutcome::UnsafeBoundaryHardStop,
            };
            return RecoveryAction::HardStop { outcome };
        }
        let AttemptError::Gateway(err) = input.error else {
            return RecoveryAction::HardStop {
                outcome: RecoveryOutcome::HttpPolicy,
            };
        };
        match err {
            GatewayError::Cancelled | GatewayError::Shutdown => {
                let outcome = if input.dispatched {
                    RecoveryOutcome::CancelledPostDispatch
                } else {
                    RecoveryOutcome::CancelledPreDispatch
                };
                RecoveryAction::HardStop { outcome }
            }
            GatewayError::Overloaded { .. } => Self::fallback_or_stop(
                input,
                FallbackReason::RateLimited,
                RecoveryOutcome::TransportRetryable,
            ),
            GatewayError::Timeout(TimeoutStage::Admission | TimeoutStage::Overall) => {
                Self::fallback_or_stop(
                    input,
                    FallbackReason::Timeout,
                    RecoveryOutcome::TransportRetryable,
                )
            }
            GatewayError::Timeout(_) => self.retry_or_fallback(
                input,
                None,
                FallbackReason::Timeout,
                RecoveryOutcome::TransportRetryable,
            ),
            GatewayError::Connect(_) => self.retry_or_fallback(
                input,
                None,
                FallbackReason::ConnectError,
                RecoveryOutcome::TransportRetryable,
            ),
            GatewayError::Stream(_)
            | GatewayError::Inline {
                retryable_hint: true,
                ..
            } => self.retry_or_fallback(
                input,
                None,
                FallbackReason::ServerError,
                RecoveryOutcome::TransportRetryable,
            ),
            GatewayError::Status {
                code,
                excerpt,
                retry_after_raw,
            } => {
                self.decide_status_action(input, code.as_u16(), excerpt, retry_after_raw.as_deref())
            }
            _ => RecoveryAction::HardStop {
                outcome: RecoveryOutcome::HttpPolicy,
            },
        }
    }

    fn consume_run_slot(run_budget: &Mutex<RunRecoveryBudget>, send_kind: SendKind) -> bool {
        let mut guard = run_budget.lock().unwrap_or_else(PoisonError::into_inner);
        let specialized_ok = match send_kind {
            SendKind::CompactionResend => guard.try_consume_compaction().is_ok(),
            SendKind::SchemaStrip(_) => guard.try_consume_schema_recovery().is_ok(),
            SendKind::Fallback => guard.try_consume_fallback().is_ok(),
            SendKind::Initial | SendKind::TransportRetry => true,
        };
        if !specialized_ok {
            return false;
        }
        if guard.try_consume_send().is_err() {
            match send_kind {
                SendKind::CompactionResend => guard.refund_compaction(),
                SendKind::SchemaStrip(_) => guard.refund_schema_recovery(),
                SendKind::Fallback => guard.refund_fallback(),
                SendKind::Initial | SendKind::TransportRetry => {}
            }
            return false;
        }
        true
    }

    fn refund_run_slot(run_budget: &Mutex<RunRecoveryBudget>, send_kind: SendKind) {
        let mut guard = run_budget.lock().unwrap_or_else(PoisonError::into_inner);
        guard.refund_send();
        match send_kind {
            SendKind::CompactionResend => guard.refund_compaction(),
            SendKind::SchemaStrip(_) => guard.refund_schema_recovery(),
            SendKind::Fallback => guard.refund_fallback(),
            SendKind::Initial | SendKind::TransportRetry => {}
        }
    }

    fn record_kind_counter(budget: &mut LogicalRequestBudget, send_kind: SendKind) {
        match send_kind {
            SendKind::TransportRetry => budget.transport_retries_used += 1,
            SendKind::CompactionResend => budget.compactions_used += 1,
            SendKind::SchemaStrip(_) => budget.schema_recoveries_used += 1,
            SendKind::Fallback => budget.fallbacks_used += 1,
            SendKind::Initial => {}
        }
    }

    fn apply_action(
        state: &mut RunState,
        patches: &mut Vec<SchemaPatch>,
        action: RecoveryAction,
        cancel: &CancelToken,
        sleep_fn: &mut impl FnMut(Duration, &CancelToken) -> bool,
    ) -> Option<RecoveryOutcome> {
        match action {
            RecoveryAction::RetrySame {
                delay,
                is_transport_retry,
            } => {
                if sleep_fn(delay, cancel) {
                    return Some(RecoveryOutcome::CancelledPreDispatch);
                }
                state.total_wait = state.total_wait.saturating_add(delay);
                state.send_kind = if is_transport_retry {
                    SendKind::TransportRetry
                } else {
                    SendKind::Initial
                };
                None
            }
            RecoveryAction::ApplySchemaPatch { patch } => {
                match patch {
                    SchemaPatch::StripStreamOptions => state.strip_stream_options = true,
                    SchemaPatch::StripReasoningContent => state.strip_reasoning_content = true,
                }
                patches.push(patch);
                state.send_kind = SendKind::SchemaStrip(patch);
                None
            }
            RecoveryAction::CompactAndResend => {
                state.compacted = true;
                state.compactions_applied += 1;
                state.send_kind = SendKind::CompactionResend;
                None
            }
            RecoveryAction::Fallback { .. } => {
                state.target_index += 1;
                state.strip_stream_options = false;
                state.strip_reasoning_content = false;
                state.send_kind = SendKind::Fallback;
                None
            }
            RecoveryAction::HardStop { outcome } => Some(outcome),
        }
    }

    /// Executes one logical request across compile, send, retry, schema strip, compaction,
    /// and fallback steps while enforcing per-target source-kind retry limits, cumulative
    /// wait cap, and per-request / run-wide budgets.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn execute_logical_request<T, C, P, S, W>(
        &self,
        target_source_kinds: &[ProviderSourceKind],
        run_budget: &Mutex<RunRecoveryBudget>,
        cancel: &CancelToken,
        mut compile: C,
        mut pre_send: P,
        mut send: S,
        mut sleep_fn: W,
    ) -> LogicalRequestResult<T>
    where
        C: FnMut(&AttemptContext) -> Result<(), AttemptError>,
        P: FnMut(&AttemptContext),
        S: FnMut(&AttemptContext) -> AttemptResult<T>,
        W: FnMut(Duration, &CancelToken) -> bool,
    {
        let target_count = target_source_kinds.len();
        let mut budget = LogicalRequestBudget::new(&self.policy);
        let mut patches = Vec::new();
        let mut state = RunState {
            send_kind: SendKind::Initial,
            strip_stream_options: false,
            strip_reasoning_content: false,
            compacted: false,
            compactions_applied: 0,
            target_index: 0,
            envelope_started: false,
            boundary: ReplayBoundary::default(),
            total_wait: Duration::ZERO,
        };
        if target_count == 0 {
            return state.finish(None, RecoveryOutcome::LocalPreSend, None, budget, patches);
        }
        loop {
            if cancel.is_cancelled() {
                return state.finish(
                    None,
                    RecoveryOutcome::CancelledPreDispatch,
                    None,
                    budget,
                    patches,
                );
            }
            let remaining = self
                .overall_deadline
                .saturating_duration_since(self.clock.now_instant());
            if remaining.is_zero() {
                return state.finish(
                    None,
                    RecoveryOutcome::TransportRetryable,
                    None,
                    budget,
                    patches,
                );
            }
            if let Err(err) = compile(&state.context(budget.attempts_used.saturating_add(1))) {
                return state.finish(
                    None,
                    RecoveryOutcome::LocalPreSend,
                    Some(err),
                    budget,
                    patches,
                );
            }
            if !Self::consume_run_slot(run_budget, state.send_kind) {
                return state.finish(None, RecoveryOutcome::HttpPolicy, None, budget, patches);
            }
            let Ok(attempt_number) = budget.try_consume_attempt() else {
                Self::refund_run_slot(run_budget, state.send_kind);
                return state.finish(None, RecoveryOutcome::HttpPolicy, None, budget, patches);
            };
            Self::record_kind_counter(&mut budget, state.send_kind);
            let ctx = state.context(attempt_number);
            pre_send(&ctx);
            match send(&ctx) {
                AttemptResult::Success(val) => {
                    state.envelope_started = true;
                    return state.finish(
                        Some(val),
                        RecoveryOutcome::Succeeded,
                        None,
                        budget,
                        patches,
                    );
                }
                AttemptResult::Failure {
                    error,
                    boundary,
                    dispatched,
                } => {
                    state.boundary = boundary;
                    if replay_unsafe_boundary_crossed(boundary) {
                        state.envelope_started = true;
                    }
                    if matches!(error, AttemptError::PreWriteConnect(_)) && !dispatched {
                        budget.attempts_used = budget.attempts_used.saturating_sub(1);
                        Self::refund_run_slot(run_budget, state.send_kind);
                        return state.finish(
                            None,
                            RecoveryOutcome::LocalPreSend,
                            Some(error),
                            budget,
                            patches,
                        );
                    }
                    let snapshot = *run_budget.lock().unwrap_or_else(PoisonError::into_inner);
                    let source_kind = target_source_kinds
                        .get(state.target_index)
                        .copied()
                        .unwrap_or(ProviderSourceKind::SelfHostedGateway);
                    let action = self.decide_next_action(&DecisionInput {
                        source_kind,
                        error: &error,
                        boundary,
                        dispatched,
                        has_next_fallback: state.target_index + 1 < target_count,
                        request_budget: &budget,
                        run_budget: &snapshot,
                        applied_stream_options_strip: state.strip_stream_options,
                        applied_reasoning_strip: state.strip_reasoning_content,
                        already_compacted: state.compacted,
                        now_system: self.clock.now_system(),
                        remaining_deadline: self
                            .overall_deadline
                            .saturating_duration_since(self.clock.now_instant()),
                        total_wait: state.total_wait,
                        is_cancelled: cancel.is_cancelled(),
                    });
                    if let Some(outcome) =
                        Self::apply_action(&mut state, &mut patches, action, cancel, &mut sleep_fn)
                    {
                        return state.finish(None, outcome, Some(error), budget, patches);
                    }
                }
            }
        }
    }
}
