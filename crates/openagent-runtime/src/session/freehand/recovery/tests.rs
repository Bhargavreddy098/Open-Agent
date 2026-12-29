//! Behavioral tests for `RunRecoveryBudget`, `RunBudgetLedger`, `BudgetReservation`,
//! `ReplayBoundary`, and `RecoveryCoordinator` (Task 4.7.3).

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use openagent_protocol::ProviderSourceKind;
use reqwest::StatusCode;

use super::budgets::*;
use super::coordinator::*;
use super::*;
use crate::gateway::NormalizedStreamEvent;
use crate::gateway::client::cancel::CancelToken;
use crate::gateway::client::error::{GatewayError, TimeoutStage};
use crate::gateway::recovery_types::{
    Clock, JitterSource, LogicalRequestBudget, LogicalRequestPolicy,
};

struct FakeClock {
    inner: Mutex<(SystemTime, Instant)>,
}

impl FakeClock {
    fn new(system: SystemTime, instant: Instant) -> Self {
        Self {
            inner: Mutex::new((system, instant)),
        }
    }

    fn advance(&self, delta: Duration) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.0 += delta;
        guard.1 += delta;
    }
}

impl Clock for FakeClock {
    fn now_system(&self) -> SystemTime {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).0
    }

    fn now_instant(&self) -> Instant {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).1
    }
}

struct FixedJitter(f64);

impl JitterSource for FixedJitter {
    fn next_ratio(&self) -> f64 {
        self.0
    }
}

fn coordinator(
    policy: LogicalRequestPolicy,
    clock: Arc<FakeClock>,
    jitter: f64,
    deadline_secs: u64,
) -> RecoveryCoordinator {
    let deadline = clock.now_instant() + Duration::from_secs(deadline_secs);
    RecoveryCoordinator::new(policy, clock, Arc::new(FixedJitter(jitter)), deadline)
}

fn noop_sleep(_: Duration, _: &CancelToken) -> bool {
    false
}

#[test]
fn p6_budget_reservation_preserves_post_dispatch_uncertainty() -> Result<(), BudgetExceeded> {
    let ledger = RunBudgetLedger::new(100);
    assert_eq!(ledger.snapshot().max_session_tokens, 100);

    // PreDispatch drop refunds 100%.
    {
        let res = ledger.reserve(40)?;
        assert_eq!(res.phase(), DispatchPhase::PreDispatch);
        assert_eq!(ledger.snapshot().reserved_tokens, 40);
    }
    let after_pre_drop = ledger.snapshot();
    assert_eq!(after_pre_drop.reserved_tokens, 0);
    assert_eq!(after_pre_drop.outstanding_uncertain_tokens, 0);
    assert_eq!(after_pre_drop.committed_tokens, 0);

    // PostDispatch drop preserves reserved tokens as outstanding_uncertain_tokens.
    {
        let mut res = ledger.reserve(60)?;
        res.mark_dispatched();
        assert_eq!(res.phase(), DispatchPhase::PostDispatch);
    }
    let after_post_drop = ledger.snapshot();
    assert_eq!(after_post_drop.reserved_tokens, 0);
    assert_eq!(after_post_drop.outstanding_uncertain_tokens, 60);
    assert_eq!(after_post_drop.committed_tokens, 0);

    // Concurrent subagent reserve exceeding remaining capacity (40) must fail.
    let err = ledger.reserve(41).map(drop);
    assert_eq!(
        err,
        Err(BudgetExceeded {
            max_session_tokens: 100,
            committed_tokens: 0,
            reserved_tokens: 0,
            outstanding_uncertain_tokens: 60,
            requested_tokens: 41,
        })
    );

    // HTTP 400/422/404 explicitly reconcile observed=0.
    let mut rejected = ledger.reserve(40)?;
    rejected.mark_dispatched();
    rejected.reconcile_observed(0);
    assert!(rejected.is_reconciled());
    let after_zero = ledger.snapshot();
    assert_eq!(after_zero.reserved_tokens, 0);
    assert_eq!(after_zero.committed_tokens, 0);
    assert_eq!(after_zero.outstanding_uncertain_tokens, 60);

    // max_session_tokens == 0 means unlimited.
    let unlimited = RunBudgetLedger::new(0);
    let mut big = unlimited.reserve(10_000_000)?;
    big.reconcile_estimated(5_000);
    assert_eq!(unlimited.snapshot().committed_tokens, 5_000);
    assert_eq!(unlimited.snapshot().reserved_tokens, 0);
    Ok(())
}

#[test]
fn single_target_bifrost_runs_schema_and_compaction_recovery_despite_zero_transport_retries() {
    let clock = Arc::new(FakeClock::new(UNIX_EPOCH, Instant::now()));
    let policy = LogicalRequestPolicy::default();
    assert_eq!(
        policy.transport_retry_limit(ProviderSourceKind::SelfHostedGateway),
        0
    );
    let coord = coordinator(policy, clock, 0.5, 60);
    let cancel = CancelToken::new();

    // Case A: 400 stream_options strips outbound & resends attempt 2 of 4.
    let run_budget = Mutex::new(RunRecoveryBudget::default());
    let mut calls = 0_u32;
    let res = coord.execute_logical_request(
        &[ProviderSourceKind::SelfHostedGateway],
        &run_budget,
        &cancel,
        |_| Ok(()),
        |_| {},
        |ctx| {
            calls += 1;
            if calls == 1 {
                assert!(!ctx.strip_stream_options);
                AttemptResult::Failure {
                    error: AttemptError::Gateway(GatewayError::status(
                        StatusCode::BAD_REQUEST,
                        "unknown parameter: stream_options",
                    )),
                    boundary: ReplayBoundary::default(),
                    dispatched: true,
                }
            } else {
                assert!(ctx.strip_stream_options);
                assert_eq!(
                    ctx.send_kind,
                    SendKind::SchemaStrip(SchemaPatch::StripStreamOptions)
                );
                AttemptResult::Success("ok")
            }
        },
        noop_sleep,
    );
    assert_eq!(res.outcome, RecoveryOutcome::Succeeded);
    assert_eq!(res.value, Some("ok"));
    assert_eq!(res.budget.attempts_used, 2);
    assert_eq!(res.applied_patches, vec![SchemaPatch::StripStreamOptions]);

    // Case B: 400 context_length_exceeded runs reactive compaction & resends.
    let run_budget_c = Mutex::new(RunRecoveryBudget::default());
    let mut calls_c = 0_u32;
    let res_c = coord.execute_logical_request(
        &[ProviderSourceKind::SelfHostedGateway],
        &run_budget_c,
        &cancel,
        |_| Ok(()),
        |_| {},
        |ctx| {
            calls_c += 1;
            if calls_c == 1 {
                AttemptResult::Failure {
                    error: AttemptError::Gateway(GatewayError::status(
                        StatusCode::BAD_REQUEST,
                        "context_length_exceeded: prompt is too long",
                    )),
                    boundary: ReplayBoundary::default(),
                    dispatched: true,
                }
            } else {
                assert!(ctx.compacted);
                assert_eq!(ctx.send_kind, SendKind::CompactionResend);
                AttemptResult::Success("compacted")
            }
        },
        noop_sleep,
    );
    assert_eq!(res_c.outcome, RecoveryOutcome::Succeeded);
    assert_eq!(res_c.compactions_applied, 1);
    assert_eq!(res_c.budget.attempts_used, 2);

    // Case C: 503 on single-target Bifrost hard-stops with ZERO transport retries.
    let run_budget_503 = Mutex::new(RunRecoveryBudget::default());
    let mut calls_503 = 0_u32;
    let res_503 = coord.execute_logical_request::<&str, _, _, _, _>(
        &[ProviderSourceKind::SelfHostedGateway],
        &run_budget_503,
        &cancel,
        |_| Ok(()),
        |_| {},
        |_| {
            calls_503 += 1;
            AttemptResult::Failure {
                error: AttemptError::Gateway(GatewayError::status(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "upstream down",
                )),
                boundary: ReplayBoundary::default(),
                dispatched: true,
            }
        },
        noop_sleep,
    );
    assert_eq!(calls_503, 1);
    assert_eq!(res_503.outcome, RecoveryOutcome::TransportRetryable);
    assert_eq!(res_503.budget.transport_retries_used, 0);
}

#[test]
fn compile_error_does_not_burn_attempt_or_recovery_budget() {
    let clock = Arc::new(FakeClock::new(UNIX_EPOCH, Instant::now()));
    let coord = coordinator(LogicalRequestPolicy::default(), clock, 0.5, 60);
    let run_budget = Mutex::new(RunRecoveryBudget::default());
    let cancel = CancelToken::new();
    let mut pre_send_called = false;
    let mut send_called = false;

    let res = coord.execute_logical_request::<(), _, _, _, _>(
        &[ProviderSourceKind::Byok, ProviderSourceKind::Byok],
        &run_budget,
        &cancel,
        |_| Err(AttemptError::Compile("invalid schema".to_owned())),
        |_| pre_send_called = true,
        |_| {
            send_called = true;
            AttemptResult::Success(())
        },
        noop_sleep,
    );

    assert_eq!(res.outcome, RecoveryOutcome::LocalPreSend);
    assert!(!pre_send_called);
    assert!(!send_called);
    assert_eq!(res.budget.attempts_used, 0);
    let guard = run_budget.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(guard.total_sends, 0);
    assert_eq!(guard.schema_recoveries, 0);
    assert_eq!(guard.compactions, 0);
    assert_eq!(guard.fallbacks, 0);
}

#[test]
fn replay_unsafe_boundary_crossed_hard_stops_on_mid_stream_error_or_cancel() {
    let clock = Arc::new(FakeClock::new(UNIX_EPOCH, Instant::now()));
    let coord = coordinator(LogicalRequestPolicy::default(), clock, 0.5, 60);
    let cancel = CancelToken::new();

    // Mid-stream error after semantic output -> DisconnectPartial, 1 send only.
    let run_budget = Mutex::new(RunRecoveryBudget::default());
    let mut calls = 0_u32;
    let mut boundary = ReplayBoundary::default();
    boundary.note_semantic_output();
    let res = coord.execute_logical_request::<(), _, _, _, _>(
        &[
            ProviderSourceKind::Byok,
            ProviderSourceKind::Byok,
            ProviderSourceKind::Byok,
        ],
        &run_budget,
        &cancel,
        |_| Ok(()),
        |_| {},
        |_| {
            calls += 1;
            AttemptResult::Failure {
                error: AttemptError::Gateway(GatewayError::stream("connection reset")),
                boundary,
                dispatched: true,
            }
        },
        noop_sleep,
    );
    assert_eq!(calls, 1);
    assert_eq!(res.outcome, RecoveryOutcome::DisconnectPartial);
    assert_eq!(res.budget.transport_retries_used, 0);

    // Mid-stream cancel after semantic output -> CancelledPostDispatch, 1 send only.
    let run_budget_cancel = Mutex::new(RunRecoveryBudget::default());
    let res_cancel = coord.execute_logical_request::<(), _, _, _, _>(
        &[
            ProviderSourceKind::Byok,
            ProviderSourceKind::Byok,
            ProviderSourceKind::Byok,
        ],
        &run_budget_cancel,
        &cancel,
        |_| Ok(()),
        |_| {},
        |_| AttemptResult::Failure {
            error: AttemptError::Gateway(GatewayError::Cancelled),
            boundary,
            dispatched: true,
        },
        noop_sleep,
    );
    assert_eq!(res_cancel.outcome, RecoveryOutcome::CancelledPostDispatch);
}

#[test]
fn overloaded_and_timeout_overall_skip_same_target_retry() {
    let clock = Arc::new(FakeClock::new(UNIX_EPOCH, Instant::now()));
    let coord = coordinator(LogicalRequestPolicy::default(), clock, 0.5, 60);
    let budget = LogicalRequestBudget {
        attempts_used: 1,
        max_total_attempts: 4,
        transport_retries_used: 0,
        compactions_used: 0,
        schema_recoveries_used: 0,
        fallbacks_used: 0,
    };
    let run_budget = RunRecoveryBudget::default();
    let now = UNIX_EPOCH;

    for err in [
        AttemptError::Gateway(GatewayError::Overloaded {
            max_concurrent: 4,
            max_queued: 8,
        }),
        AttemptError::Gateway(GatewayError::Timeout(TimeoutStage::Admission)),
        AttemptError::Gateway(GatewayError::Timeout(TimeoutStage::Overall)),
    ] {
        let action_single = coord.decide_next_action(&DecisionInput {
            source_kind: ProviderSourceKind::Byok,
            error: &err,
            boundary: ReplayBoundary::default(),
            dispatched: true,
            has_next_fallback: false,
            request_budget: &budget,
            run_budget: &run_budget,
            applied_stream_options_strip: false,
            applied_reasoning_strip: false,
            already_compacted: false,
            now_system: now,
            remaining_deadline: Duration::from_secs(30),
            total_wait: Duration::ZERO,
            is_cancelled: false,
        });
        assert_eq!(
            action_single,
            RecoveryAction::HardStop {
                outcome: RecoveryOutcome::TransportRetryable
            },
            "expected TransportRetryable HardStop for {err:?}"
        );
        let action_fallback = coord.decide_next_action(&DecisionInput {
            source_kind: ProviderSourceKind::Byok,
            error: &err,
            boundary: ReplayBoundary::default(),
            dispatched: true,
            has_next_fallback: true,
            request_budget: &budget,
            run_budget: &run_budget,
            applied_stream_options_strip: false,
            applied_reasoning_strip: false,
            already_compacted: false,
            now_system: now,
            remaining_deadline: Duration::from_secs(30),
            total_wait: Duration::ZERO,
            is_cancelled: false,
        });
        assert!(
            matches!(action_fallback, RecoveryAction::Fallback { .. }),
            "expected Fallback (never RetrySame) for {err:?}, got {action_fallback:?}"
        );
    }
}

#[test]
fn run_recovery_budget_exhaustion_blocks_shared_main_and_subagent_sends() {
    let default_budget = RunRecoveryBudget::default();
    assert_eq!(default_budget.max_total_sends, 48);

    let shared = Arc::new(Mutex::new(RunRecoveryBudget::default()));
    let succeeded = Arc::new(AtomicU32::new(0));
    let mut handles = Vec::new();
    for _ in 0..4 {
        let b = Arc::clone(&shared);
        let ok = Arc::clone(&succeeded);
        handles.push(thread::spawn(move || {
            for _ in 0..20 {
                let mut guard = b.lock().unwrap_or_else(PoisonError::into_inner);
                if guard.try_consume_send().is_ok() {
                    ok.fetch_add(1, Ordering::Relaxed);
                }
            }
        }));
    }
    for h in handles {
        assert!(h.join().is_ok(), "thread must not panic");
    }
    assert_eq!(succeeded.load(Ordering::Relaxed), 48);
    let mut guard = shared.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(guard.total_sends, 48);
    assert_eq!(
        guard.try_consume_send(),
        Err(RunBudgetError::TotalSendsExhausted { used: 48, max: 48 })
    );
}

#[test]
fn coordinator_respects_retry_after_minimum_delay_end_to_end() {
    let clock = Arc::new(FakeClock::new(UNIX_EPOCH, Instant::now()));
    let clock_for_sleep = Arc::clone(&clock);
    let coord = coordinator(LogicalRequestPolicy::default(), clock, 0.0, 60);
    let run_budget = Mutex::new(RunRecoveryBudget::default());
    let cancel = CancelToken::new();
    let mut recorded_sleeps = Vec::new();
    let mut calls = 0_u32;

    let res = coord.execute_logical_request(
        &[ProviderSourceKind::Byok],
        &run_budget,
        &cancel,
        |_| Ok(()),
        |_| {},
        |_| {
            calls += 1;
            if calls == 1 {
                AttemptResult::Failure {
                    error: AttemptError::Gateway(
                        GatewayError::status_with_credential_and_retry_after(
                            StatusCode::TOO_MANY_REQUESTS,
                            "slow down",
                            None,
                            Some("12".to_owned()),
                        ),
                    ),
                    boundary: ReplayBoundary::default(),
                    dispatched: true,
                }
            } else {
                AttemptResult::Success("recovered")
            }
        },
        |dur, _| {
            recorded_sleeps.push(dur);
            clock_for_sleep.advance(dur);
            false
        },
    );

    assert_eq!(res.outcome, RecoveryOutcome::Succeeded);
    assert_eq!(recorded_sleeps, vec![Duration::from_secs(12)]);
    assert_eq!(res.total_wait, Duration::from_secs(12));
}

#[test]
fn g5_sse_keepalive_only_does_not_latch_unsafe_boundary_while_continuation_update_does() {
    let mut boundary = ReplayBoundary::default();
    boundary.note_stream_event(&NormalizedStreamEvent::Usage(
        crate::gateway::NormalizedUsage::default(),
    ));
    assert!(boundary.sse_keepalive_only);
    assert!(!replay_unsafe_boundary_crossed(boundary));

    boundary.note_stream_event(&NormalizedStreamEvent::StreamDone);
    assert!(boundary.sse_keepalive_only);
    assert!(!replay_unsafe_boundary_crossed(boundary));

    boundary.note_stream_event(&NormalizedStreamEvent::ContinuationUpdate {
        response_id: "resp_1".to_owned(),
    });
    assert!(!boundary.sse_keepalive_only);
    assert!(boundary.continuation_updated);
    assert!(replay_unsafe_boundary_crossed(boundary));
}

#[test]
fn all_sends_including_fallback_and_compaction_count_against_global_cap() {
    let clock = Arc::new(FakeClock::new(UNIX_EPOCH, Instant::now()));
    let coord = coordinator(LogicalRequestPolicy::default(), clock, 0.5, 60);
    let run_budget = Mutex::new(RunRecoveryBudget::default());
    let cancel = CancelToken::new();
    let mut kinds = Vec::new();

    let res = coord.execute_logical_request::<(), _, _, _, _>(
        &[
            ProviderSourceKind::SelfHostedGateway,
            ProviderSourceKind::SelfHostedGateway,
            ProviderSourceKind::SelfHostedGateway,
        ],
        &run_budget,
        &cancel,
        |_| Ok(()),
        |_| {},
        |ctx| {
            kinds.push(ctx.send_kind);
            match kinds.len() {
                1 => AttemptResult::Failure {
                    error: AttemptError::Gateway(GatewayError::status(
                        StatusCode::BAD_REQUEST,
                        "context_length_exceeded: prompt too long",
                    )),
                    boundary: ReplayBoundary::default(),
                    dispatched: true,
                },
                2 => AttemptResult::Failure {
                    error: AttemptError::Gateway(GatewayError::status(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "down",
                    )),
                    boundary: ReplayBoundary::default(),
                    dispatched: true,
                },
                3 => AttemptResult::Failure {
                    error: AttemptError::Gateway(GatewayError::status(
                        StatusCode::BAD_REQUEST,
                        "unknown parameter: stream_options",
                    )),
                    boundary: ReplayBoundary::default(),
                    dispatched: true,
                },
                _ => AttemptResult::Failure {
                    error: AttemptError::Gateway(GatewayError::status(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "still down",
                    )),
                    boundary: ReplayBoundary::default(),
                    dispatched: true,
                },
            }
        },
        noop_sleep,
    );

    assert_eq!(kinds.len(), 4);
    assert_eq!(
        kinds,
        vec![
            SendKind::Initial,
            SendKind::CompactionResend,
            SendKind::Fallback,
            SendKind::SchemaStrip(SchemaPatch::StripStreamOptions),
        ]
    );
    assert_eq!(res.budget.attempts_used, 4);
    assert_eq!(res.budget.max_total_attempts, 4);
    let guard = run_budget.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(guard.total_sends, 4);
    assert_eq!(guard.compactions, 1);
    assert_eq!(guard.fallbacks, 1);
    assert_eq!(guard.schema_recoveries, 1);
}

#[test]
fn budget_reservation_reconcile_partial_uses_max_observed_and_floor() -> Result<(), BudgetExceeded>
{
    let ledger = RunBudgetLedger::new(1_000);

    let mut r1 = ledger.reserve(300)?;
    r1.mark_dispatched();
    r1.reconcile_partial(120, 200);
    assert_eq!(ledger.snapshot().committed_tokens, 200);
    assert_eq!(ledger.snapshot().reserved_tokens, 0);

    let mut r2 = ledger.reserve(300)?;
    r2.mark_dispatched();
    r2.reconcile_partial(280, 200);
    assert_eq!(ledger.snapshot().committed_tokens, 480);
    assert_eq!(ledger.snapshot().reserved_tokens, 0);
    Ok(())
}

#[test]
fn e_new_2_repeat_context_overflow_does_not_recompact_unchanged_slice() {
    let now = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let clock = Arc::new(FakeClock::new(now, Instant::now()));
    let coord = coordinator(LogicalRequestPolicy::default(), clock, 0.5, 30);
    let run_budget = Mutex::new(RunRecoveryBudget::default());
    let cancel = CancelToken::new();
    let mut kinds = Vec::new();
    let res: LogicalRequestResult<()> = coord.execute_logical_request(
        &[ProviderSourceKind::Byok],
        &run_budget,
        &cancel,
        |_| Ok(()),
        |_| {},
        |ctx| {
            kinds.push(ctx.send_kind);
            AttemptResult::Failure {
                error: AttemptError::Gateway(GatewayError::status(
                    StatusCode::BAD_REQUEST,
                    "prompt is too long: maximum context length exceeded",
                )),
                boundary: ReplayBoundary::default(),
                dispatched: true,
            }
        },
        noop_sleep,
    );
    assert_eq!(
        kinds,
        vec![SendKind::Initial, SendKind::CompactionResend],
        "must NOT re-compact unchanged slice after first compaction already ran"
    );
    assert_eq!(res.compactions_applied, 1);
    assert_eq!(
        res.outcome,
        RecoveryOutcome::HttpPolicy,
        "repeat context overflow after compaction must hard stop"
    );
}
