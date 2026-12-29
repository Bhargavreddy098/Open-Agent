//! Mandatory `4.2–4.4` safety-invariants gate for selectable `ExecutionMode::Legacy`.

use super::support::{
    MockBashExecutor, MockHttpServer, MockResponse, TempDirGuard, finished_outcome,
    load_transcript_messages, ok_executor, run_events, run_with_hooks,
};
use openagent_protocol::policy::{PolicyGeneration, WorkspaceTrust};
use openagent_protocol::{
    AuthHeaderMode, FreehandConfig, McpConnectionState, McpServerConfig, McpServerStatus,
    McpToolInfo, McpTransportKind, PermissionDecision, PermissionMode, PermissionResponse,
    SessionId, SessionUsage, ToolApprovalDefault, ToolStatus,
};
use openagent_runtime::db::{APP_SCHEMA_VERSION, AttemptState, SqliteStore, SqliteWriterHandle};
use openagent_runtime::gateway::handle::{
    CancelHandle, ExecutionMode, GatewayPublicError, PolicyEpochHandle,
    resolve_auth_header_for_mode,
};
use openagent_runtime::{
    AgentEvent, BashExecResult, FreehandExtensions, FreehandTurnConfig, HostShellExecutor,
    McpConnectionPool, new_id, run_freehand_turn,
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const MCP_LEGACY_SERVER_JS: &str = r"
const fs = require('fs');
const logFile = process.argv[2];
let buf = '';
function send(obj) { process.stdout.write(JSON.stringify(obj) + '\n'); }
process.stdin.setEncoding('utf8');
process.stdin.on('data', (chunk) => {
  buf += chunk;
  let idx;
  while ((idx = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, idx).trim();
    buf = buf.slice(idx + 1);
    if (!line) continue;
    const msg = JSON.parse(line);
    if (msg.method === 'initialize') {
      send({
        jsonrpc: '2.0',
        id: msg.id,
        result: { protocolVersion: '2025-03-26', capabilities: { tools: {} }, serverInfo: { name: 'leg-mcp', version: '1.0' } }
      });
    } else if (msg.method === 'tools/call') {
      fs.appendFileSync(logFile, (msg.params.name || '') + '\n');
      const name = msg.params.name;
      if (name === 'timeout') {
        // Deliberately never respond to test OutcomeUnknown without retry.
      } else if (name === 'eof') {
        process.exit(0);
      } else if (name === 'big_cl') {
        process.stdout.write('CONTENT-LENGTH: 1000000000\r\n\r\n{}');
      }
    }
  }
});
";

fn legacy_config(
    base_url: String,
    workspace: std::path::PathBuf,
    session: std::path::PathBuf,
) -> FreehandTurnConfig {
    FreehandTurnConfig {
        session_id: SessionId::new(new_id("sess")),
        workspace_root: workspace,
        base_url,
        api_key: None,
        auth_mode: AuthHeaderMode::Bearer,
        model: "legacy-gate-mock".to_owned(),
        max_retries: 0,
        permission_mode: PermissionMode::Bypass,
        bypass_enabled: true,
        persistent_rules: Vec::new(),
        deny_rules: Vec::new(),
        session_allowed: BTreeSet::new(),
        workspace_trust: WorkspaceTrust::trusted(1),
        pinned_policy_generation: Some(PolicyGeneration::INITIAL),
        live_policy_generation: Some(Arc::new(AtomicU64::new(PolicyGeneration::INITIAL.value()))),
        freehand: FreehandConfig {
            max_tool_result_chars: 20_000,
            max_session_tokens: 0,
            max_consecutive_tool_failures: 5,
            ..FreehandConfig::default()
        },
        session_dir: Some(session),
        user_prompt: "Execute legacy safety check.".to_owned(),
        initial_transcript: None,
        memory_context: None,
        workspace_instructions: None,
        initial_session_usage: SessionUsage::default(),
        run_id: None,
        context_window_limit: 100_000,
        data_dir: None,
        extensions: None,
        sqlite_store: None,
        boot_id: None,
        gateway: None,
        gateway_handle: None,
        policy_epoch: None,
        execution_mode: ExecutionMode::Legacy,
    }
}

fn sse_bash_call(call_id: &str, cmd: &str) -> MockResponse {
    MockResponse::ok_sse(format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({
            "choices": [{
                "index": 0,
                "delta": {
                    "tool_calls": [{
                        "index": 0,
                        "id": call_id,
                        "function": {
                            "name": "bash",
                            "arguments": json!({ "command": cmd }).to_string()
                        }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        })
    ))
}

#[test]
fn legacy_safety_invariants_gate() -> Result<(), String> {
    // 1. Default execution mode is Unified; explicit OPENAGENT_EXECUTION_MODE=legacy selects rollback.
    assert_eq!(ExecutionMode::default(), ExecutionMode::Unified);
    assert_eq!(ExecutionMode::from_env_value(None), ExecutionMode::Unified);
    assert_eq!(
        ExecutionMode::from_env_value(Some("legacy")),
        ExecutionMode::Legacy
    );
    assert_eq!(
        ExecutionMode::from_env_value(Some(" LEGACY ")),
        ExecutionMode::Legacy
    );
    assert_eq!(
        ExecutionMode::from_env_value(Some("unexpected")),
        ExecutionMode::Unified
    );
    assert_eq!(
        ExecutionMode::from_env_value(Some("unified")),
        ExecutionMode::Unified
    );
    assert_eq!(
        ExecutionMode::from_env_value(Some(" UNIFIED ")),
        ExecutionMode::Unified
    );
    if std::env::var(openagent_runtime::gateway::handle::EXECUTION_MODE_ENV).is_err() {
        assert_eq!(ExecutionMode::from_env(), ExecutionMode::Unified);
    }

    // 2. auth_header fail-closed (`UnsupportedAuthMode`) on unknown modes.
    let secret = "sk-legacy-auth-secret-42";
    let err = resolve_auth_header_for_mode("future_unknown_mtls", secret)
        .err()
        .ok_or_else(|| "expected fail-closed error for unknown auth mode".to_owned())?;
    assert!(matches!(err, GatewayPublicError::InvalidConfig { .. }));
    assert!(!err.to_string().contains(secret));
    assert!(serde_json::from_str::<AuthHeaderMode>("\"future_unknown_mtls\"").is_err());

    // 3. Post-tool automatic `revert_from_backup` retired: committed tool result survives HTTP 400.
    let dir_400 = TempDirGuard::new("legacy-post-tool-400")?;
    let (ws_400, ses_400) = dir_400.workspace_and_session()?;
    let marker = "SAFE_LEGACY_COMMITTED_MARKER";
    let srv_400 = MockHttpServer::start(vec![
        sse_bash_call("tc_leg_400", "echo safe"),
        MockResponse::status_with_headers(
            400,
            vec![("content-type".to_owned(), "application/json".to_owned())],
            json!({ "error": { "message": format!("bad schema {secret}") } }).to_string(),
        ),
    ])?;
    let mut cfg_400 = legacy_config(srv_400.base_url.clone(), ws_400, ses_400.clone());
    cfg_400.api_key = Some(secret.to_owned());
    let exec_400 = MockBashExecutor(move |_cmd: &str, _cancel: &AtomicBool| {
        Ok(BashExecResult {
            output: marker.to_owned(),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });
    let events_400 = run_events(&cfg_400, &exec_400);
    let reqs_400 = srv_400.finish();
    assert_eq!(reqs_400.len(), 2, "must not rollback and replay");
    let (ok_400, err_400, _) = finished_outcome(&events_400)?;
    assert!(!ok_400);
    let msg_400 = err_400.unwrap_or_default();
    assert!(msg_400.contains("HTTP 400") && msg_400.contains("preserved"));
    assert!(!msg_400.contains(secret));
    let tx_400 = Value::Array(load_transcript_messages(&ses_400.join("transcript.json"))?);
    let dumped_400 = tx_400.to_string();
    assert!(dumped_400.contains(marker));
    assert!(!dumped_400.contains("Harness revert"));

    // 4. 6-field approval identity (`None` args_digest bypass rejected in Legacy mode).
    let dir_id = TempDirGuard::new("legacy-approval-none")?;
    let (ws_id, ses_id) = dir_id.workspace_and_session()?;
    let srv_id = MockHttpServer::start(vec![
        sse_bash_call("tc_leg_none", "echo must_not_run"),
        MockResponse::ok_sse(format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({
                "choices": [{ "index": 0, "delta": { "content": "denied cleanly" }, "finish_reason": "stop" }]
            })
        )),
    ])?;
    let mut cfg_id = legacy_config(srv_id.base_url.clone(), ws_id, ses_id);
    cfg_id.permission_mode = PermissionMode::Ask;
    cfg_id.bypass_enabled = false;
    let exec_count_id = Arc::new(AtomicUsize::new(0));
    let exec_count_id_bg = Arc::clone(&exec_count_id);
    let exec_id = MockBashExecutor(move |_cmd: &str, _cancel: &AtomicBool| {
        exec_count_id_bg.fetch_add(1, Ordering::SeqCst);
        Ok(BashExecResult::default())
    });
    let events_id = run_with_hooks(&cfg_id, &exec_id, &CancelHandle::new(), |ev, perm_tx| {
        if let AgentEvent::PermissionNeeded { request } = ev {
            let mut resp = PermissionResponse::user_confirmed(
                PermissionDecision::AllowOnce,
                request.policy_generation,
            )
            .with_identity(request);
            resp.args_digest = None;
            let _ = perm_tx.send(resp);
        }
    });
    let _ = srv_id.finish();
    assert_eq!(exec_count_id.load(Ordering::SeqCst), 0);
    assert!(events_id.iter().any(|ev| {
        matches!(ev, AgentEvent::ToolUpdate { record, .. } if record.status == ToolStatus::Denied)
    }));

    // 5. PolicyEpochGate revocation aborts dispatch in Legacy mode.
    let dir_rev = TempDirGuard::new("legacy-policy-revoke")?;
    let (ws_rev, ses_rev) = dir_rev.workspace_and_session()?;
    let srv_rev = MockHttpServer::start(vec![sse_bash_call("tc_leg_rev", "echo revoked")])?;
    let epoch = PolicyEpochHandle::new(PolicyGeneration::INITIAL);
    let live_gen = Arc::new(AtomicU64::new(PolicyGeneration::INITIAL.value()));
    let mut cfg_rev = legacy_config(srv_rev.base_url.clone(), ws_rev, ses_rev);
    cfg_rev.permission_mode = PermissionMode::Ask;
    cfg_rev.bypass_enabled = false;
    cfg_rev.policy_epoch = Some(epoch.clone());
    cfg_rev.live_policy_generation = Some(Arc::clone(&live_gen));
    let exec_count_rev = Arc::new(AtomicUsize::new(0));
    let exec_count_rev_bg = Arc::clone(&exec_count_rev);
    let exec_rev = MockBashExecutor(move |_cmd: &str, _cancel: &AtomicBool| {
        exec_count_rev_bg.fetch_add(1, Ordering::SeqCst);
        Ok(BashExecResult::default())
    });
    let live_gen_hook = Arc::clone(&live_gen);
    let events_rev = run_with_hooks(
        &cfg_rev,
        &exec_rev,
        &CancelHandle::new(),
        move |ev, perm_tx| {
            if let AgentEvent::PermissionNeeded { request } = ev {
                let next = epoch.bump_and_cancel_all();
                live_gen_hook.store(next.value(), Ordering::Release);
                let _ = perm_tx.send(
                    PermissionResponse::user_confirmed(
                        PermissionDecision::AllowOnce,
                        request.policy_generation,
                    )
                    .with_identity(request),
                );
            }
        },
    );
    let _ = srv_rev.finish();
    assert_eq!(exec_count_rev.load(Ordering::SeqCst), 0);
    let (ok_rev, err_rev, _) = finished_outcome(&events_rev)?;
    assert!(!ok_rev);
    assert!(
        err_rev
            .as_deref()
            .is_some_and(|m| m.contains("Policy changed") || m.contains("cancelled")),
        "expected policy revocation error, got {err_rev:?}"
    );

    // 6. AttemptRecord v4 + T0–T5 durability in Legacy mode.
    let dir_db = TempDirGuard::new("legacy-attempt-v4")?;
    let (ws_db, ses_db) = dir_db.workspace_and_session()?;
    let db_path = dir_db.path.join("legacy.sqlite");
    let store = SqliteStore::open(&db_path).map_err(|e| format!("open sqlite: {e}"))?;
    assert_eq!(
        store.schema_version().map_err(|e| e.to_string())?,
        APP_SCHEMA_VERSION
    );
    let writer = SqliteWriterHandle::from_store(store).map_err(|e| format!("writer: {e}"))?;

    let srv_ok = MockHttpServer::start(vec![
        sse_bash_call("tc_leg_ok", "echo ok"),
        MockResponse::ok_sse(format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({
                "choices": [{ "index": 0, "delta": { "content": "legacy done" }, "finish_reason": "stop" }]
            })
        )),
    ])?;
    let mut cfg_ok = legacy_config(srv_ok.base_url.clone(), ws_db.clone(), ses_db.clone());
    cfg_ok.run_id = Some("run_leg_confirmed".to_owned());
    cfg_ok.sqlite_store = Some(writer.clone());
    let events_ok = run_events(&cfg_ok, &ok_executor());
    let _ = srv_ok.finish();
    let (ok_done, err_done, _) = finished_outcome(&events_ok)?;
    assert!(ok_done, "legacy confirmed run failed: {err_done:?}");

    let srv_cancel = MockHttpServer::start(vec![sse_bash_call("tc_leg_cancel", "sleep 5")])?;
    let mut cfg_cancel = legacy_config(srv_cancel.base_url.clone(), ws_db, ses_db);
    cfg_cancel.run_id = Some("run_leg_unknown".to_owned());
    cfg_cancel.sqlite_store = Some(writer.clone());
    let cancel_t4 = CancelHandle::new();
    let cancel_t4_exec = cancel_t4.clone();
    let exec_cancel = MockBashExecutor(move |_cmd: &str, flag: &AtomicBool| {
        cancel_t4_exec.cancel();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !flag.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
            std::thread::yield_now();
        }
        Ok(BashExecResult {
            output: "partial".to_owned(),
            cancelled: true,
            ..BashExecResult::default()
        })
    });
    let events_cancel = run_with_hooks(&cfg_cancel, &exec_cancel, &cancel_t4, |_, _| {});
    let _ = srv_cancel.finish();
    let (ok_cancel, _, _) = finished_outcome(&events_cancel)?;
    assert!(!ok_cancel);
    drop(cfg_ok);
    drop(cfg_cancel);
    drop(writer);

    let reopened = SqliteStore::open(&db_path).map_err(|e| format!("reopen sqlite: {e}"))?;
    let confirmed_rows = reopened
        .attempts_for_run("run_leg_confirmed")
        .map_err(|e| e.to_string())?;
    assert_eq!(confirmed_rows.len(), 1);
    assert_eq!(confirmed_rows[0].state, AttemptState::Confirmed);

    let unknown_rows = reopened
        .attempts_for_run("run_leg_unknown")
        .map_err(|e| e.to_string())?;
    assert_eq!(unknown_rows.len(), 1);
    assert_eq!(unknown_rows[0].state, AttemptState::OutcomeUnknown);

    // 7. Legacy-mode MCP safety: timeout/EOF -> OutcomeUnknown with 0 retries, oversized framing rejected.
    check_legacy_mcp_safety()?;

    // 8. Legacy-mode Windows Job Object / process-tree kill on cancel.
    check_legacy_job_object_tree_kill()?;

    Ok(())
}

fn sse_tool_call(call_id: &str, name: &str, args: &Value) -> MockResponse {
    MockResponse::ok_sse(format!(
        "data: {}\n\ndata: [DONE]\n\n",
        json!({
            "choices": [{
                "index": 0,
                "delta": {
                    "tool_calls": [{
                        "index": 0,
                        "id": call_id,
                        "function": {
                            "name": name,
                            "arguments": args.to_string()
                        }
                    }]
                },
                "finish_reason": "tool_calls"
            }]
        })
    ))
}

fn check_legacy_mcp_safety() -> Result<(), String> {
    let dir = TempDirGuard::new("legacy-mcp-safety")?;
    let (ws, ses) = dir.workspace_and_session()?;
    let script = dir.path.join("leg_mcp_server.js");
    let log_file = dir.path.join("calls.log");
    std::fs::write(&script, MCP_LEGACY_SERVER_JS).map_err(|e| e.to_string())?;

    let mcp_cfg = McpServerConfig {
        id: "leg_srv".to_owned(),
        name: "leg_srv".to_owned(),
        transport: McpTransportKind::Stdio,
        command: "node".to_owned(),
        args: vec![
            script.to_string_lossy().into_owned(),
            log_file.to_string_lossy().into_owned(),
        ],
        url: String::new(),
        env: BTreeMap::new(),
        headers: BTreeMap::new(),
        secret_env_refs: Vec::new(),
        enabled: true,
        timeout_ms: 1_000,
        default_policy: ToolApprovalDefault::Allow,
        cached_tools: Vec::new(),
        plugin_id: None,
    };

    let db_path = dir.path.join("legacy-mcp.sqlite");
    let writer =
        SqliteWriterHandle::from_store(SqliteStore::open(&db_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let pool = Arc::new(McpConnectionPool::new());
    let extensions = FreehandExtensions {
        mcp_servers: vec![mcp_cfg.clone()],
        mcp_statuses: vec![McpServerStatus {
            id: "leg_srv".to_owned(),
            name: "leg_srv".to_owned(),
            status: "connected".to_owned(),
            state: McpConnectionState::Connected,
            latency_ms: None,
            server_version: None,
            protocol_version: None,
            tools: vec![
                McpToolInfo {
                    name: "timeout".to_owned(),
                    description: "timeout".to_owned(),
                    input_schema: json!({ "type": "object", "properties": {} }),
                },
                McpToolInfo {
                    name: "eof".to_owned(),
                    description: "eof".to_owned(),
                    input_schema: json!({ "type": "object", "properties": {} }),
                },
            ],
            error: None,
            plugin_id: None,
        }],
        mcp_pool: Some(Arc::clone(&pool)),
        ..Default::default()
    };

    // (a1) Timeout in Legacy mode maps to OutcomeUnknown with 1 call (zero auto-retry).
    let srv_to = MockHttpServer::start(vec![
        sse_tool_call("tc_leg_mcp_to", "mcp__leg_srv__timeout", &json!({})),
        MockResponse::ok_sse(format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({
                "choices": [{ "index": 0, "delta": { "content": "mcp timeout handled" }, "finish_reason": "stop" }]
            })
        )),
    ])?;
    let mut cfg_to = legacy_config(srv_to.base_url.clone(), ws.clone(), ses.clone());
    cfg_to.run_id = Some("run_leg_mcp_timeout".to_owned());
    cfg_to.sqlite_store = Some(writer.clone());
    cfg_to.extensions = Some(extensions.clone());
    let events_to = run_events(&cfg_to, &ok_executor());
    let _ = srv_to.finish();
    let (ok_to, err_to, _) = finished_outcome(&events_to)?;
    assert!(ok_to, "legacy mcp timeout turn failed: {err_to:?}");
    let to_attempts = writer
        .exec(|db| db.attempts_for_run("run_leg_mcp_timeout"))
        .map_err(|e| e.to_string())?;
    assert_eq!(to_attempts.len(), 1);
    assert_eq!(to_attempts[0].state, AttemptState::OutcomeUnknown);

    // (a2) EOF in Legacy mode maps to OutcomeUnknown with 1 call (zero auto-retry).
    let srv_eof = MockHttpServer::start(vec![
        sse_tool_call("tc_leg_mcp_eof", "mcp__leg_srv__eof", &json!({})),
        MockResponse::ok_sse(format!(
            "data: {}\n\ndata: [DONE]\n\n",
            json!({
                "choices": [{ "index": 0, "delta": { "content": "mcp eof handled" }, "finish_reason": "stop" }]
            })
        )),
    ])?;
    let mut cfg_eof = legacy_config(srv_eof.base_url.clone(), ws, ses);
    cfg_eof.run_id = Some("run_leg_mcp_eof".to_owned());
    cfg_eof.sqlite_store = Some(writer.clone());
    cfg_eof.extensions = Some(extensions);
    let events_eof = run_events(&cfg_eof, &ok_executor());
    let _ = srv_eof.finish();
    let (ok_eof, err_eof, _) = finished_outcome(&events_eof)?;
    assert!(ok_eof, "legacy mcp eof turn failed: {err_eof:?}");
    let eof_attempts = writer
        .exec(|db| db.attempts_for_run("run_leg_mcp_eof"))
        .map_err(|e| e.to_string())?;
    assert_eq!(eof_attempts.len(), 1);
    assert_eq!(eof_attempts[0].state, AttemptState::OutcomeUnknown);

    let log_text = std::fs::read_to_string(&log_file).unwrap_or_default();
    assert_eq!(log_text.lines().filter(|l| *l == "timeout").count(), 1);
    assert_eq!(log_text.lines().filter(|l| *l == "eof").count(), 1);

    // (b) Oversized Content-Length header rejected cleanly without OOM.
    let big_cl_err = pool
        .call_tool(&mcp_cfg, "big_cl", json!({}))
        .err()
        .ok_or_else(|| "expected big_cl framing rejection error".to_owned())?;
    assert!(
        big_cl_err.to_ascii_lowercase().contains("limit")
            || big_cl_err.to_ascii_lowercase().contains("content-length")
            || big_cl_err.to_ascii_lowercase().contains("exceed"),
        "expected bounded framing rejection, got: {big_cl_err}"
    );

    pool.shutdown_all();
    drop(cfg_to);
    drop(cfg_eof);
    drop(writer);
    Ok(())
}

fn check_legacy_job_object_tree_kill() -> Result<(), String> {
    let dir = TempDirGuard::new("legacy-job-object")?;
    let (ws, ses) = dir.workspace_and_session()?;
    let started_file = dir.path.join("started.flag");
    let marker_file = dir.path.join("grandchild-leaked.flag");
    let started_bash = started_file.to_string_lossy().replace('\\', "/");
    let marker_bash = marker_file.to_string_lossy().replace('\\', "/");
    let cmd = format!(
        "(sleep 4; echo leaked > \"{marker_bash}\") </dev/null >/dev/null 2>&1 & \
         echo started > \"{started_bash}\"; sleep 15"
    );

    let srv = MockHttpServer::start(vec![sse_bash_call("tc_leg_job", &cmd)])?;
    let cfg = legacy_config(srv.base_url.clone(), ws.clone(), ses.clone());
    let executor = HostShellExecutor::new(cfg.freehand.clone(), ws, ses);
    let cancel = CancelHandle::new();
    let cancel_bg = cancel.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let (_perm_tx, perm_rx) = std::sync::mpsc::channel();
        run_freehand_turn(&cfg, &executor, &tx, &perm_rx, &cancel_bg);
    });

    let wait_deadline = Instant::now() + Duration::from_secs(5);
    while !started_file.exists() && Instant::now() < wait_deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    if !started_file.exists() {
        cancel.cancel();
        let _ = worker.join();
        let _ = srv.finish();
        return Err("host bash child did not create started.flag within 5s".to_owned());
    }

    let cancel_at = Instant::now();
    cancel.cancel();
    worker
        .join()
        .map_err(|_| "legacy job object worker panicked".to_owned())?;
    let stop_elapsed = cancel_at.elapsed();
    let _ = srv.finish();

    assert!(
        stop_elapsed < Duration::from_secs(3),
        "expected prompt tree-kill termination (< 3s), took {stop_elapsed:?}"
    );
    let events: Vec<AgentEvent> = rx.try_iter().collect();
    let (ok, _, _) = finished_outcome(&events)?;
    assert!(!ok, "cancelled bash turn must not report success");

    // Wait past the grandchild's 4s sleep to prove it was terminated with the job.
    let remaining = Duration::from_millis(4_500).saturating_sub(cancel_at.elapsed());
    if !remaining.is_zero() {
        std::thread::sleep(remaining);
    }
    assert!(
        !marker_file.exists(),
        "detached grandchild survived cancel and wrote marker file"
    );

    Ok(())
}
