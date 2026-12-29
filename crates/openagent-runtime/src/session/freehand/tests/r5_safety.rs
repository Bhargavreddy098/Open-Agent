//! Phase 4 Remediation Batch R5 — Behavioral TDD regression tests for:
//! - CRIT-1: Reactive compaction in Unified subagent and main-agent (fail-closed, shrink check,
//!   validated projection, durable `transcript.json` untouched)
//! - CRIT-2: Authoritative pre-wire dispatch lifecycle evidence for `BudgetReservation` and
//!   `AttemptResult::Failure { dispatched, .. }` (`Overloaded`, `Timeout(Admission)`,
//!   pre-admission `Cancelled`, `MAX_OUTBOUND_REQUEST_BYTES` `Protocol`)
//! - IMP-21: Per-target `ProviderSourceKind` retry limits across mixed fallback chains
//! - IMP-22: `router.rs` declines `Retry-After: 120` instead of clamping to 30s
//! - IMP-23: `DEFAULT_MAX_FALLBACKS == 6`, cumulative `120s` wait cap, skipping non-streaming
//!   fallback targets pre-dispatch with 0 attempts consumed
//! - IMP-24: System prompt overhead in proactive compaction at `0.82`, guard rejection emits
//!   notice & aborts projection, chronological `preserved_older` ordering, and SQLite
//!   `billed_usage` floor applied to `RunBudgetLedger`

use super::super::compaction::{CompactionError, ProjectionConfig, build_compacted_projection};
use super::super::recovery::budgets::{DEFAULT_MAX_FALLBACKS, RunBudgetLedger, RunRecoveryBudget};
use super::super::recovery::coordinator::RecoveryCoordinator;
use super::super::recovery::{AttemptError, AttemptResult, RecoveryOutcome, ReplayBoundary};
use super::super::turn::stream::unified_helpers::snapshot_target_specs;
use super::*;
use crate::context::{compact_preserving_protected, protected_tail_start};
use crate::gateway::client::cancel::CancelToken;
use crate::gateway::client::error::GatewayError;
use crate::gateway::handle::{
    ExecutionMode, GatewayRuntimeConfig, GatewayRuntimeHandle, GatewayRuntimeLimits,
};
use crate::gateway::recovery_types::{Clock, JitterSource, LogicalRequestPolicy, SystemClock};
use crate::gateway::router::{RouteDecision, decide_after_failure, parse_retry_after};
use crate::gateway::transport::{GatewayExecutionConfig, ProviderFallbackTarget};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{
    AuthHeaderMode, FallbackReason, ModelCapabilities, ProviderId, ProviderSourceKind,
};
use reqwest::StatusCode;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct FixedClock {
    inner: Mutex<(SystemTime, Instant)>,
}

impl FixedClock {
    fn new() -> Self {
        Self {
            inner: Mutex::new((UNIX_EPOCH, Instant::now())),
        }
    }

    fn advance(&self, delta: Duration) {
        let mut guard = self.inner.lock().unwrap_or_else(PoisonError::into_inner);
        guard.0 += delta;
        guard.1 += delta;
    }
}

impl Clock for FixedClock {
    fn now_system(&self) -> SystemTime {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).0
    }

    fn now_instant(&self) -> Instant {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner).1
    }
}

struct ZeroJitter;

impl JitterSource for ZeroJitter {
    fn next_ratio(&self) -> f64 {
        0.0
    }
}

fn unified_handle() -> Result<GatewayRuntimeHandle, String> {
    GatewayRuntimeHandle::start(GatewayRuntimeConfig {
        limits: GatewayRuntimeLimits::default(),
        execution_mode: ExecutionMode::Unified,
    })
    .map_err(|e| format!("failed to start GatewayRuntimeHandle: {e}"))
}

fn unified_cfg(
    base_url: String,
    workspace: PathBuf,
    session: PathBuf,
    handle: GatewayRuntimeHandle,
    streaming: bool,
) -> FreehandTurnConfig {
    let mut cfg = config(base_url, workspace, session);
    cfg.execution_mode = ExecutionMode::Unified;
    cfg.gateway_handle = Some(handle);
    cfg.api_key = Some("sk-r5-test".to_owned());
    cfg.auth_mode = AuthHeaderMode::Bearer;
    cfg.gateway = Some(GatewayExecutionConfig {
        provider_id: ProviderId::new("prov-r5"),
        connection_id: Some("conn-r5-primary".to_owned()),
        api_kind: ApiKind::OpenAiChatCompletions,
        capabilities: ModelCapabilities {
            streaming,
            stream_usage: true,
            ..ModelCapabilities::default()
        },
        stream_reasoning: true,
        ..Default::default()
    });
    cfg
}

fn make_long_text(tag: &str, words: usize) -> String {
    format!("{tag} {}", "context ".repeat(words))
}

#[test]
fn crit1_subagent_reactive_compaction_shrinks_second_request_on_context_overflow()
-> Result<(), String> {
    let handle = unified_handle()?;
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let padding = make_long_text("EARLY_SUBAGENT_CONTEXT", 800);
    let srv = MockServer::start(vec![
        // Parent turn 1: spawn subagent
        MockResponse::ok(sse_tool_call(
            "p_sub_compact",
            "spawn_subagent",
            &json!({ "role": "Compactor", "task": "run multiple steps", "mode": "read_only" }),
            Some(json!({ "prompt_tokens": 10, "completion_tokens": 5 })),
        )),
        // Subagent turns 1..6 build enough older non-protected messages to compact.
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "step1" }),
            5,
        )),
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "step2" }),
            5,
        )),
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "step3" }),
            5,
        )),
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "step4" }),
            5,
        )),
        MockResponse::ok(json_subagent_tool_call(
            "bash",
            &json!({ "command": "step5" }),
            5,
        )),
        // Subagent turn 6 attempt 1 overflows context; attempt 2 MUST be strictly smaller.
        MockResponse::status(
            400,
            r#"{"error":{"message":"context_length_exceeded: maximum context length exceeded"}}"#,
        ),
        MockResponse::ok(json_subagent_final("Compacted subagent succeeded.", 8)),
        // Parent finishes
        MockResponse::ok(json_final("All done.", None)),
    ])
    .map_err(|e| e.to_string())?;

    let cfg = unified_cfg(srv.base_url.clone(), ws, ses.clone(), handle, true);
    let exec = MockExecutor::new(move |cmd, _, _| {
        Ok(BashExecResult {
            output: format!("out({cmd}): {padding}"),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });
    let events = run_events(&cfg, &exec);
    let reqs = srv.finish();
    let (ok, err, _) = finished_outcome(&events);
    assert!(
        ok,
        "expected parent to succeed after subagent compaction: {err:?}"
    );

    // reqs: [0]=parent1, [1..5]=sub1..5, [6]=sub6_attempt1(400), [7]=sub6_attempt2(ok), [8]=parent2
    assert_eq!(reqs.len(), 9, "expected 9 HTTP requests");
    let before_bytes = serde_json::to_string(&reqs[6])
        .map_err(|e| e.to_string())?
        .len();
    let after_bytes = serde_json::to_string(&reqs[7])
        .map_err(|e| e.to_string())?
        .len();
    assert!(
        after_bytes < before_bytes,
        "CRIT-1: subagent reactive compaction MUST shrink attempt 2 ({after_bytes} >= {before_bytes})"
    );
    assert!(
        reqs[7].to_string().contains("Compacted Context Summary"),
        "CRIT-1: expected compacted summary in subagent attempt 2"
    );

    // Durable child transcript must remain untouched (still contains raw step1 output).
    let sub_dir = std::fs::read_dir(ses.join("subagents"))
        .map_err(|e| e.to_string())?
        .find_map(Result::ok)
        .ok_or_else(|| "missing subagent directory".to_owned())?;
    let child_tr = std::fs::read_to_string(sub_dir.path().join("transcript.json"))
        .map_err(|e| e.to_string())?;
    assert!(
        child_tr.contains("EARLY_SUBAGENT_CONTEXT"),
        "durable child transcript.json must stay untouched during reactive compaction"
    );
    Ok(())
}

#[test]
fn crit1_main_turn_uncompactable_overflow_aborts_without_identical_resend() -> Result<(), String> {
    let handle = unified_handle()?;
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    // Short single-turn conversation: nothing old enough to compact.
    let srv = MockServer::start(vec![
        MockResponse::status(
            400,
            r#"{"error":{"message":"context_length_exceeded: prompt is too long"}}"#,
        ),
        MockResponse::ok(json_final("MUST_NOT_SEND_IDENTICAL_PAYLOAD", None)),
    ])
    .map_err(|e| e.to_string())?;

    let cfg = unified_cfg(srv.base_url.clone(), ws, ses, handle, true);
    let events = run_events(&cfg, &MockExecutor::successful());
    let reqs = srv.finish();
    let (ok, err, _) = finished_outcome(&events);
    assert!(!ok, "expected failure on uncompactable overflow");
    assert_eq!(
        reqs.len(),
        1,
        "CRIT-1: uncompactable overflow MUST abort cleanly without sending identical 2nd request"
    );
    let msg = err.unwrap_or_default().to_lowercase();
    assert!(
        msg.contains("compact") || msg.contains("context") || msg.contains("overflow"),
        "expected compaction failure detail, got: {msg}"
    );
    Ok(())
}

#[test]
fn crit2_pre_dispatch_failures_refund_budget_and_report_cancelled_pre_dispatch()
-> Result<(), String> {
    use std::sync::atomic::AtomicBool;

    let limits = GatewayRuntimeLimits {
        max_concurrent_requests: 1,
        max_queued_requests: 1,
        admission_timeout: Duration::from_millis(80),
        ..GatewayRuntimeLimits::default()
    };
    let overloaded_handle = GatewayRuntimeHandle::start(GatewayRuntimeConfig {
        limits,
        execution_mode: ExecutionMode::Unified,
    })
    .map_err(|e| e.to_string())?;
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let (url_slow, srv_slow) = paced_sse_server(
        vec!["data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"slow\"}}]}\n\n".to_owned()],
        Duration::from_millis(600),
        None,
        None,
    )
    .map_err(|e| e.to_string())?;
    let mut cfg = unified_cfg(url_slow, ws, ses, overloaded_handle.clone(), true);
    cfg.freehand.max_session_tokens = 2_000;
    let specs = snapshot_target_specs(&cfg);
    let make_req = |mode, body| crate::gateway::client::request::GatewayRequest {
        source_kind: specs[0].source_kind,
        target: specs[0].target.clone(),
        compiled: crate::gateway::CompiledProviderRequest {
            url: format!("{}/chat/completions", cfg.base_url.trim_end_matches('/')),
            headers: Vec::new(),
            body,
            aliases: Arc::new(crate::gateway::alias::ToolAliasMap::default()),
            omitted_blocks: Vec::new(),
            tool_result_representations: Vec::new(),
            connection_id: None,
        },
        credential: specs[0].credential.clone(),
        mode,
        deadlines: crate::gateway::client::request::DeadlineConfig::default(),
        retain_raw_body: false,
    };
    let body_small =
        json!({"model": "gpt-test", "stream": true, "messages": [{"role":"user","content":"hi"}]});

    // Occupy active slot (1) and queue slot (1), then send req 3 -> Overloaded,
    // and verify req 2 -> Timeout(Admission) or Overloaded.
    let c_active = Arc::clone(&overloaded_handle.inner.client);
    let active_req = make_req(
        crate::gateway::client::request::DecodeMode::Stream,
        body_small.clone(),
    );
    let active_cancel = CancelToken::new();
    let ac = active_cancel.clone();
    let active_flag = Arc::new(AtomicBool::new(false));
    let af = Arc::clone(&active_flag);
    let t_active = std::thread::spawn(move || {
        let _ = c_active.stream_with_partial(active_req, &ac, af, |_| {});
    });
    let wait_start = Instant::now();
    while overloaded_handle.inner.client.admission().available_slots() > 0
        && wait_start.elapsed() < Duration::from_secs(2)
    {
        std::thread::sleep(Duration::from_millis(10));
    }

    // Queue holder (waits for admission timeout).
    let ledger = RunBudgetLedger::new(2_000);
    let mut res_queue = ledger.reserve(400).map_err(|e| e.to_string())?;
    let flag_queue = Arc::new(AtomicBool::new(false));
    res_queue.bind_dispatch_signal(Arc::clone(&flag_queue));
    let c_queue = Arc::clone(&overloaded_handle.inner.client);
    let queued_req = make_req(
        crate::gateway::client::request::DecodeMode::Stream,
        body_small.clone(),
    );
    let fq = Arc::clone(&flag_queue);
    let t_queue = std::thread::spawn(move || {
        let cancel_q = CancelToken::new();
        c_queue.stream_with_partial(queued_req, &cancel_q, fq, |_| {})
    });
    std::thread::sleep(Duration::from_millis(20));

    // 1. Overloaded (active + queue both occupied).
    let mut res_over = ledger.reserve(400).map_err(|e| e.to_string())?;
    let flag_over = Arc::new(AtomicBool::new(false));
    res_over.bind_dispatch_signal(Arc::clone(&flag_over));
    let cancel_over = CancelToken::new();
    let out_over = overloaded_handle.inner.client.stream_with_partial(
        make_req(
            crate::gateway::client::request::DecodeMode::Stream,
            body_small.clone(),
        ),
        &cancel_over,
        Arc::clone(&flag_over),
        |_| {},
    );
    let Err(fail_over) = out_over else {
        return Err("expected Overloaded error".to_owned());
    };
    assert!(
        matches!(fail_over.error, GatewayError::Overloaded { .. }),
        "expected Overloaded, got {:?}",
        fail_over.error
    );
    assert!(
        !flag_over.load(Ordering::Acquire),
        "CRIT-2: Overloaded must keep dispatched=false"
    );
    drop(res_over);

    // 2. Timeout(Admission) / Overloaded wait on queued request.
    let out_queue = t_queue
        .join()
        .map_err(|_| "queue thread panicked".to_owned())?;
    active_cancel.cancel();
    let _ = t_active.join();
    let _ = srv_slow.join();
    let Err(fail_queue) = out_queue else {
        return Err("expected admission failure on queued request".to_owned());
    };
    assert!(
        matches!(
            fail_queue.error,
            GatewayError::Overloaded { .. }
                | GatewayError::Timeout(crate::gateway::client::error::TimeoutStage::Admission)
        ),
        "expected Overloaded/Timeout(Admission), got {:?}",
        fail_queue.error
    );
    assert!(
        !flag_queue.load(Ordering::Acquire),
        "CRIT-2: admission timeout must keep dispatched=false"
    );
    drop(res_queue);

    // 3. Pre-admission Cancelled must leave dispatched=false, refund 100%, and report CancelledPreDispatch.
    let mut res_cancel = ledger.reserve(300).map_err(|e| e.to_string())?;
    let flag_cancel = Arc::new(AtomicBool::new(false));
    res_cancel.bind_dispatch_signal(Arc::clone(&flag_cancel));
    let cancel_pre = CancelToken::new();
    cancel_pre.cancel();
    let out_cancel = overloaded_handle.inner.client.stream_with_partial(
        make_req(
            crate::gateway::client::request::DecodeMode::Stream,
            body_small,
        ),
        &cancel_pre,
        Arc::clone(&flag_cancel),
        |_| {},
    );
    assert!(matches!(
        out_cancel.as_ref().err().map(|f| &f.error),
        Some(GatewayError::Cancelled)
    ));
    assert!(
        !flag_cancel.load(Ordering::Acquire),
        "CRIT-2: pre-admission cancel must keep dispatched=false"
    );
    drop(res_cancel);

    // 4. MAX_OUTBOUND_REQUEST_BYTES Protocol error via complete_with_partial must leave dispatched=false.
    let mut res_proto = ledger.reserve(500).map_err(|e| e.to_string())?;
    let flag_proto = Arc::new(AtomicBool::new(false));
    res_proto.bind_dispatch_signal(Arc::clone(&flag_proto));
    let huge_body = json!({
        "model": "gpt-test",
        "stream": false,
        "messages": [{
            "role": "user",
            "content": "x".repeat(crate::gateway::MAX_OUTBOUND_REQUEST_BYTES + 1024)
        }]
    });
    let out_proto = overloaded_handle.inner.client.complete_with_partial(
        make_req(
            crate::gateway::client::request::DecodeMode::Complete,
            huge_body,
        ),
        &CancelToken::new(),
        Arc::clone(&flag_proto),
    );
    assert!(matches!(
        out_proto.as_ref().err().map(|f| &f.error),
        Some(GatewayError::Protocol(_))
    ));
    assert!(
        !flag_proto.load(Ordering::Acquire),
        "CRIT-2: MAX_OUTBOUND_REQUEST_BYTES Protocol error must keep dispatched=false"
    );
    drop(res_proto);

    let snap = ledger.snapshot();
    assert_eq!(
        snap.reserved_tokens, 0,
        "all pre-dispatch reservations must be freed"
    );
    assert_eq!(
        snap.outstanding_uncertain_tokens, 0,
        "CRIT-2: proven pre-dispatch failures must refund 100% (uncertain=0)"
    );

    let coord = RecoveryCoordinator::new(
        LogicalRequestPolicy::default(),
        Arc::new(SystemClock),
        Arc::new(ZeroJitter),
        Instant::now() + Duration::from_secs(30),
    );
    let rb = Mutex::new(RunRecoveryBudget::default());
    let res_pre = coord.execute_logical_request::<(), _, _, _, _>(
        &[ProviderSourceKind::Byok],
        &rb,
        &cancel_pre,
        |_| Ok(()),
        |_| {},
        |_| AttemptResult::Failure {
            error: AttemptError::Gateway(GatewayError::Cancelled),
            boundary: ReplayBoundary::default(),
            dispatched: false,
        },
        |_, _| false,
    );
    assert_eq!(res_pre.outcome, RecoveryOutcome::CancelledPreDispatch);
    Ok(())
}

#[test]
fn imp21_mixed_fallback_chain_enforces_source_kind_per_target() -> Result<(), String> {
    let handle = unified_handle()?;
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;

    // Primary: BYOK (returns 500 x3 => 1 initial + 2 retries), Fallback: SelfHostedGateway (returns 500 => MUST get exactly 1 send, 0 retries!)
    let srv_byok = MockServer::start(vec![
        MockResponse::status(500, "byok err 1"),
        MockResponse::status(500, "byok err 2"),
        MockResponse::status(500, "byok err 3"),
    ])
    .map_err(|e| e.to_string())?;
    let srv_gw = MockServer::start(vec![
        MockResponse::status(500, "gw err 1"),
        MockResponse::status(500, "gw err 2_SHOULD_NOT_HAPPEN"),
    ])
    .map_err(|e| e.to_string())?;

    let mut cfg = unified_cfg(srv_byok.base_url.clone(), ws, ses, handle.clone(), false);
    if let Some(gw) = cfg.gateway.as_mut() {
        gw.fallback_targets.push(ProviderFallbackTarget {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            connection_id: Some("conn-gw-fb".to_owned()),
            target: crate::gateway::ProviderTarget {
                provider_id: ProviderId::new("gw-fb"),
                api_kind: ApiKind::OpenAiChatCompletions,
                base_url: srv_gw.base_url.clone(),
                auth_mode: AuthHeaderMode::Bearer,
                provider_preset: Some("Self-Hosted Bifrost".to_owned()),
                model_id: "gpt-gw".to_owned(),
                capabilities: ModelCapabilities {
                    streaming: false,
                    ..ModelCapabilities::default()
                },
            },
            api_key: Some("sk-gw".to_owned()),
            pricing: None,
        });
    }
    let _events = run_events(&cfg, &MockExecutor::successful());
    let byok_reqs = srv_byok.finish();
    let gw_reqs = srv_gw.finish();
    assert_eq!(byok_reqs.len(), 3, "BYOK primary should get 1 + 2 retries");
    assert_eq!(
        gw_reqs.len(),
        1,
        "IMP-21: SelfHostedGateway fallback MUST get 0 transport retries (1 send total), got {}",
        gw_reqs.len()
    );

    // Reverse: SelfHostedGateway primary (500 => 1 send, 0 retries) -> BYOK fallback (500, 500, 200 => retries allowed!)
    let (ws2, ses2) = temp_dirs().map_err(|e| e.to_string())?;
    let srv_gw2 = MockServer::start(vec![
        MockResponse::status(500, "gw primary err 1"),
        MockResponse::status(500, "gw primary err 2_NO"),
    ])
    .map_err(|e| e.to_string())?;
    let srv_byok2 = MockServer::start(vec![
        MockResponse::status(500, "byok fb err 1"),
        MockResponse::status(500, "byok fb err 2"),
        MockResponse::ok(json_subagent_final("BYOK recovered on retry 2!", 8)),
    ])
    .map_err(|e| e.to_string())?;

    let mut cfg2 = unified_cfg(srv_gw2.base_url.clone(), ws2, ses2, handle, false);
    cfg2.auth_mode = AuthHeaderMode::BifrostVirtualKey;
    if let Some(gw) = cfg2.gateway.as_mut() {
        gw.provider_preset = Some("Self-Hosted Bifrost".to_owned());
        gw.fallback_targets.push(ProviderFallbackTarget {
            source_kind: ProviderSourceKind::Byok,
            connection_id: Some("conn-byok-fb".to_owned()),
            target: crate::gateway::ProviderTarget {
                provider_id: ProviderId::new("byok-fb"),
                api_kind: ApiKind::OpenAiChatCompletions,
                base_url: srv_byok2.base_url.clone(),
                auth_mode: AuthHeaderMode::Bearer,
                provider_preset: None,
                model_id: "gpt-byok".to_owned(),
                capabilities: ModelCapabilities {
                    streaming: false,
                    ..ModelCapabilities::default()
                },
            },
            api_key: Some("sk-byok".to_owned()),
            pricing: None,
        });
    }
    let events2 = run_events(&cfg2, &MockExecutor::successful());
    let rev_gw_reqs = srv_gw2.finish();
    let rev_byok_reqs = srv_byok2.finish();
    let (ok2, err2, _) = finished_outcome(&events2);
    assert_eq!(
        rev_gw_reqs.len(),
        1,
        "SelfHostedGateway primary gets 1 send"
    );
    assert_eq!(
        rev_byok_reqs.len(),
        3,
        "IMP-21: BYOK fallback after SelfHostedGateway MUST allow retries (expected 3 sends)"
    );
    assert!(ok2, "expected BYOK fallback retry to succeed: {err2:?}");
    Ok(())
}

#[test]
fn imp22_router_declines_retry_after_over_30s_instead_of_clamping() {
    let parsed = parse_retry_after(Some("120"));
    assert_eq!(
        parsed,
        Some(Duration::from_secs(120)),
        "IMP-22: parse_retry_after must not clamp 120s down to 30s"
    );
    assert_eq!(
        decide_after_failure(false, 0, 2, FallbackReason::RateLimited, true, parsed, true,),
        RouteDecision::Fallback(FallbackReason::RateLimited),
        "IMP-22: Retry-After: 120 (> 30s) must decline retry and fall back"
    );
    assert_eq!(
        decide_after_failure(
            false,
            0,
            2,
            FallbackReason::RateLimited,
            true,
            parsed,
            false,
        ),
        RouteDecision::HardStop,
        "IMP-22: Retry-After: 120 (> 30s) without fallback must HardStop"
    );
}

#[test]
fn imp23_max_fallbacks_6_cumulative_wait_cap_120s_and_skip_non_streaming_fallback()
-> Result<(), String> {
    assert_eq!(DEFAULT_MAX_FALLBACKS, 6, "IMP-23: spec §6/§19 requires 6");

    // Cumulative wait cap of 120s: 1st retry waits 65s (<= 120s); 2nd retry (130s > 120s) declines.
    let policy_cap = LogicalRequestPolicy::new(
        6,
        0,
        2,
        Duration::from_secs(65),
        Duration::from_millis(500),
        Duration::from_secs(8),
    )
    .map_err(|e| e.to_string())?;
    let clock = Arc::new(FixedClock::new());
    let clock_sleep = Arc::clone(&clock);
    let coord_cap = RecoveryCoordinator::new(
        policy_cap,
        clock,
        Arc::new(ZeroJitter),
        clock_sleep.now_instant() + Duration::from_secs(600),
    );
    let rb = Mutex::new(RunRecoveryBudget::default());
    let cancel = CancelToken::new();
    let mut calls = 0_u32;
    let res = coord_cap.execute_logical_request::<(), _, _, _, _>(
        &[ProviderSourceKind::Byok],
        &rb,
        &cancel,
        |_| Ok(()),
        |_| {},
        |_| {
            calls += 1;
            AttemptResult::Failure {
                error: AttemptError::Gateway(GatewayError::status_with_credential_and_retry_after(
                    StatusCode::TOO_MANY_REQUESTS,
                    "rate limited",
                    None,
                    Some("65".to_owned()),
                )),
                boundary: ReplayBoundary::default(),
                dispatched: true,
            }
        },
        |delay, _| {
            clock_sleep.advance(delay);
            false
        },
    );
    assert_eq!(
        calls, 2,
        "IMP-23: 1st retry waits 65s (total 65s <= 120s); 2nd retry (130s > 120s) MUST be declined! got {calls} calls"
    );
    assert_eq!(res.total_wait, Duration::from_secs(65));

    // Non-streaming fallback skipped pre-dispatch consuming 0 attempts on streaming main-agent request.
    let handle = unified_handle()?;
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let srv_primary = MockServer::start(vec![MockResponse::status(503, "primary down")])
        .map_err(|e| e.to_string())?;
    let srv_non_stream = MockServer::start(vec![MockResponse::ok(json_final(
        "SHOULD_BE_SKIPPED",
        None,
    ))])
    .map_err(|e| e.to_string())?;
    let srv_stream2 = MockServer::start(vec![MockResponse::ok(json_final("stream2 ok", None))])
        .map_err(|e| e.to_string())?;

    let mut cfg = unified_cfg(srv_primary.base_url.clone(), ws, ses, handle, true);
    cfg.auth_mode = AuthHeaderMode::BifrostVirtualKey;
    if let Some(gw) = cfg.gateway.as_mut() {
        gw.provider_preset = Some("Self-Hosted Bifrost".to_owned());
        gw.fallback_targets.push(ProviderFallbackTarget {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            connection_id: Some("conn-non-stream".to_owned()),
            target: crate::gateway::ProviderTarget {
                provider_id: ProviderId::new("non-stream"),
                api_kind: ApiKind::OpenAiChatCompletions,
                base_url: srv_non_stream.base_url.clone(),
                auth_mode: AuthHeaderMode::Bearer,
                provider_preset: None,
                model_id: "gpt-non-stream".to_owned(),
                capabilities: ModelCapabilities {
                    streaming: false,
                    ..ModelCapabilities::default()
                },
            },
            api_key: Some("sk-ns".to_owned()),
            pricing: None,
        });
        gw.fallback_targets.push(ProviderFallbackTarget {
            source_kind: ProviderSourceKind::SelfHostedGateway,
            connection_id: Some("conn-stream2".to_owned()),
            target: crate::gateway::ProviderTarget {
                provider_id: ProviderId::new("stream2"),
                api_kind: ApiKind::OpenAiChatCompletions,
                base_url: srv_stream2.base_url.clone(),
                auth_mode: AuthHeaderMode::Bearer,
                provider_preset: None,
                model_id: "gpt-stream2".to_owned(),
                capabilities: ModelCapabilities {
                    streaming: true,
                    ..ModelCapabilities::default()
                },
            },
            api_key: Some("sk-s2".to_owned()),
            pricing: None,
        });
    }
    let events = run_events(&cfg, &MockExecutor::successful());
    let p_reqs = srv_primary.finish();
    let ns_reqs = srv_non_stream.finish();
    let s2_reqs = srv_stream2.finish();
    let (ok, err, _) = finished_outcome(&events);
    assert_eq!(p_reqs.len(), 1);
    assert_eq!(
        ns_reqs.len(),
        0,
        "IMP-23: non-streaming fallback must be skipped pre-dispatch on streaming request"
    );
    assert_eq!(s2_reqs.len(), 1);
    assert!(ok, "expected stream2 fallback to succeed: {err:?}");
    Ok(())
}

#[test]
fn imp24_compaction_system_overhead_guard_chronology_and_sqlite_floor() -> Result<(), String> {
    // (a) Chronological ordering for `preserved_older` relative to summary message.
    let signed_first = json!({
        "role": "assistant",
        "content": "EARLY_SIGNED",
        "opaque_blocks": [{
            "kind": "thinking",
            "provider": "anthropic",
            "signature": "sig_early_chron"
        }]
    });
    let messages = vec![
        signed_first.clone(),
        json!({ "role": "user", "content": make_long_text("MID_COMPACTABLE_1", 200) }),
        json!({ "role": "assistant", "content": make_long_text("MID_COMPACTABLE_2", 200) }),
        json!({ "role": "user", "content": "recent1" }),
        json!({ "role": "assistant", "content": "recent2" }),
    ];
    let (compacted, removed, _summary) = compact_preserving_protected(&messages, 2, &[])?;
    assert!(removed >= 2);
    let signed_pos = compacted
        .iter()
        .position(|m| m == &signed_first)
        .ok_or_else(|| "signed message missing".to_owned())?;
    let summary_pos = compacted
        .iter()
        .position(|m| {
            m.get("content")
                .and_then(Value::as_str)
                .is_some_and(|c| c.contains("Compacted Context Summary"))
        })
        .ok_or_else(|| "summary message missing".to_owned())?;
    assert!(
        signed_pos < summary_pos,
        "IMP-24: preserved older message (idx {signed_pos}) MUST stay BEFORE summary of later messages (idx {summary_pos})"
    );

    // (b) `guard_compacted_transcript` rejects non-leading `developer` role surviving into projection.
    let bad_messages = vec![
        json!({ "role": "user", "content": make_long_text("OLD_1", 600) }),
        json!({ "role": "assistant", "content": make_long_text("OLD_2", 600) }),
        json!({ "role": "user", "content": "tail1" }),
        json!({ "role": "developer", "content": "sneaky injected developer role" }),
    ];
    let cfg = ProjectionConfig {
        context_window_tokens: 2_000,
        proactive_compact_ratio: 0.82,
        keep_recent: 2,
        system_prompt_overhead: 0,
        reserved_output_tokens: 100,
        tool_schema_overhead: 100,
        reasoning_overhead: 100,
        extra_secrets: Vec::new(),
    };
    let mut rb = RunRecoveryBudget::default();
    let cancel = CancelHandle::new();
    let guard_res = build_compacted_projection(&bad_messages, &cfg, &mut rb, &cancel.observer());
    assert!(
        matches!(guard_res, Err(CompactionError::GuardRejected(_))),
        "IMP-24: build_compacted_projection must invoke guard_compacted_transcript, got {guard_res:?}"
    );
    assert_eq!(rb.compactions, 0, "guard rejection must not consume budget");
    let _ = protected_tail_start(&bad_messages, 2);

    // (c) Large system prompt + small conversation triggers proactive compaction at 0.82.
    let handle = unified_handle()?;
    let (ws, ses) = temp_dirs().map_err(|e| e.to_string())?;
    let srv = MockServer::start(vec![MockResponse::ok(json_subagent_final("ok", 5))])
        .map_err(|e| e.to_string())?;
    let mut cfg_sys = unified_cfg(srv.base_url.clone(), ws, ses, handle, false);
    cfg_sys.context_window_limit = 4_000;
    // System prompt via workspace_instructions consumes bulk of context window.
    cfg_sys.workspace_instructions = Some("S".repeat(12_000));
    cfg_sys.initial_transcript = Some(vec![
        json!({ "role": "user", "content": "u1 older context ".repeat(20) }),
        json!({ "role": "assistant", "content": "a1 older reply ".repeat(20) }),
        json!({ "role": "user", "content": "u2" }),
        json!({ "role": "assistant", "content": "a2" }),
        json!({ "role": "user", "content": "u3" }),
        json!({ "role": "assistant", "content": "a3" }),
        json!({ "role": "user", "content": "u4" }),
        json!({ "role": "assistant", "content": "a4" }),
        json!({ "role": "user", "content": "latest" }),
    ]);
    let events_sys = run_events(&cfg_sys, &MockExecutor::successful());
    let reqs_sys = srv.finish();
    let (ok_sys, _, _) = finished_outcome(&events_sys);
    assert!(ok_sys);
    assert!(
        reqs_sys[0]
            .to_string()
            .contains("Compacted Context Summary"),
        "IMP-24: large system prompt + small conversation should trigger proactive compaction at 0.82"
    );

    // (b2) Real `run_freehand_turn` emits a user-visible HarnessNotice when proactive compaction
    // hits `BudgetExhausted` on turn 4 (after 3 compacted turns).
    {
        let handle_n = unified_handle()?;
        let (ws_n, ses_n) = temp_dirs().map_err(|e| e.to_string())?;
        let srv_n = MockServer::start(vec![
            MockResponse::ok(sse_bash_call("c_b1", "echo 1", None, None)),
            MockResponse::ok(sse_bash_call("c_b2", "echo 2", None, None)),
            MockResponse::ok(sse_bash_call("c_b3", "echo 3", None, None)),
            MockResponse::ok(json_final("done", None)),
        ])
        .map_err(|e| e.to_string())?;
        let mut cfg_n = unified_cfg(srv_n.base_url.clone(), ws_n, ses_n, handle_n, true);
        cfg_n.context_window_limit = 6_000;
        cfg_n.initial_transcript = Some(vec![
            json!({ "role": "user", "content": make_long_text("B_OLD_1", 1_000) }),
            json!({ "role": "assistant", "content": make_long_text("B_OLD_2", 1_000) }),
            json!({ "role": "user", "content": "u1" }),
            json!({ "role": "assistant", "content": "a1" }),
            json!({ "role": "user", "content": "u2" }),
            json!({ "role": "assistant", "content": "a2" }),
        ]);
        let events_n = run_events(&cfg_n, &MockExecutor::successful());
        let _ = srv_n.finish();
        assert!(
            events_n.iter().any(|e| matches!(
                e,
                AgentEvent::HarnessNotice(n)
                    if n.message.contains("Proactive compaction skipped")
                        && n.message.contains("budget exhausted")
            )),
            "IMP-24: run_freehand_turn must emit HarnessNotice on BudgetExhausted, got {events_n:?}"
        );
    }

    // (d) Checkpoint restore with SQLite billed_usage > initial_session_usage caps RunBudgetLedger.
    let handle2 = unified_handle()?;
    let db =
        SqliteWriterHandle::from_store(SqliteStore::open_in_memory().map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let session_id = SessionId::new("sess-r5-sqlite-floor");
    db.exec({
        let sid = session_id.as_str().to_owned();
        move |conn| {
            conn.insert_billed_usage(&crate::db::BilledUsage {
                request_id: "prior:req-1".to_owned(),
                run_id: "prior-run".to_owned(),
                session_id: sid,
                provider: "prov-r5".to_owned(),
                model: "gpt-test".to_owned(),
                prompt_tokens: 900,
                completion_tokens: 80,
                total_tokens: 980,
                cost_usd_micros: 1_000,
                source: UsageSource::Provider,
                occurred_at: 1,
                raw_usage_json: "{}".to_owned(),
            })
        }
    })
    .map_err(|e| e.to_string())?;

    let (ws3, ses3) = temp_dirs().map_err(|e| e.to_string())?;
    let srv3 = MockServer::start(vec![MockResponse::ok(json_final("should not send", None))])
        .map_err(|e| e.to_string())?;
    let mut cfg3 = unified_cfg(srv3.base_url.clone(), ws3, ses3, handle2, false);
    cfg3.session_id = session_id;
    cfg3.sqlite_store = Some(db);
    cfg3.initial_session_usage = SessionUsage::default();
    cfg3.freehand.max_session_tokens = 1_000;
    // Remaining after SQLite floor (980) is only 20 tokens — a prompt > 20 tokens MUST be rejected by RunBudgetLedger.
    cfg3.initial_transcript = Some(vec![json!({
        "role": "user",
        "content": "word ".repeat(200)
    })]);
    let events3 = run_events(&cfg3, &MockExecutor::successful());
    let reqs3 = srv3.finish();
    assert_eq!(
        reqs3.len(),
        0,
        "IMP-24: RunBudgetLedger must respect SQLite billed_usage floor (980/1000)"
    );
    let (ok3, err3, _) = finished_outcome(&events3);
    assert!(!ok3);
    assert!(
        err3.unwrap_or_default().to_lowercase().contains("budget"),
        "expected budget exceeded error"
    );
    Ok(())
}
