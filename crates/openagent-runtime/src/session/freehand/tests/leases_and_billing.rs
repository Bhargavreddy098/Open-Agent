use super::*;

#[test]
fn write_lease_blocks_second_session_and_names_owner() -> std::io::Result<()> {
    let (workspace, session_one) = temp_dirs()?;
    let (_, session_two) = temp_dirs()?;
    let store = Arc::new(Mutex::new(
        SqliteStore::open_in_memory().map_err(std::io::Error::other)?,
    ));
    let server_one = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_1", "touch owner.txt", None, None)),
        MockResponse::ok(json_final("owner done", None)),
    ])?;
    let mut cfg_one = config(
        server_one.base_url.clone(),
        workspace.clone(),
        session_one.clone(),
    );
    cfg_one.session_id = SessionId::new("sess-owner");
    cfg_one.run_id = Some("run-owner".to_owned());
    cfg_one.sqlite_store = Some(Arc::clone(&store));
    cfg_one.boot_id = Some("boot-a".to_owned());

    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let exec_one = MockExecutor::new(move |_, _, _| {
        let _ = entered_tx.send(());
        if let Ok(rx) = release_rx.lock() {
            let _ = rx.recv_timeout(Duration::from_secs(5));
        }
        Ok(BashExecResult {
            output: "owner wrote".to_owned(),
            exit_code: Some(0),
            ..BashExecResult::default()
        })
    });

    let (ev1_tx, ev1_rx) = std::sync::mpsc::channel();
    let (_p1_tx, p1_rx) = std::sync::mpsc::channel();
    let cancel_one = Arc::new(AtomicBool::new(false));
    let handle_one = std::thread::spawn(move || {
        run_freehand_turn(&cfg_one, &exec_one, &ev1_tx, &p1_rx, &cancel_one);
    });

    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| std::io::Error::other("run 1 did not acquire lease in time"))?;

    let workspace_key = normalize_lease_workspace_id(&workspace);
    let active = store
        .lock()
        .map_err(|_| std::io::Error::other("store lock failed"))?
        .active_lease(&workspace_key)
        .map_err(std::io::Error::other)?;
    let active = active.ok_or_else(|| std::io::Error::other("expected active lease"))?;
    assert_eq!(active.owner_session_id, "sess-owner");
    assert_eq!(active.owner_run_id.as_deref(), Some("run-owner"));

    // Run 2 targets the same workspace and tries a mutating bash command.
    let server_two = MockServer::start(vec![MockResponse::ok(sse_bash_call(
        "call_2",
        "touch contender.txt",
        None,
        None,
    ))])?;
    let mut cfg_two = config(server_two.base_url.clone(), workspace.clone(), session_two);
    cfg_two.session_id = SessionId::new("sess-contender");
    cfg_two.run_id = Some("run-contender".to_owned());
    cfg_two.sqlite_store = Some(Arc::clone(&store));
    cfg_two.boot_id = Some("boot-a".to_owned());
    let exec_two = MockExecutor::successful();
    let events_two = run_events(&cfg_two, &exec_two);
    let _ = server_two.finish();

    let (ok_two, err_two, _) = finished_outcome(&events_two);
    assert!(!ok_two);
    let err_text = err_two.unwrap_or_default();
    assert!(
        err_text.contains("sess-owner"),
        "missing owner session in `{err_text}`"
    );
    assert!(
        err_text.contains("run-owner"),
        "missing owner run in `{err_text}`"
    );
    assert!(
        err_text.contains(&active.lease_id),
        "missing lease id in `{err_text}`"
    );
    assert!(
        err_text.contains("Cancel the owning run or run in read-only mode."),
        "missing remediation hint in `{err_text}`"
    );
    assert!(
        exec_two.calls().is_empty(),
        "contender executor must not execute"
    );

    let _ = release_tx.send(());
    let _ = handle_one.join();
    let events_one: Vec<AgentEvent> = ev1_rx.try_iter().collect();
    let _ = server_one.finish();
    let (ok_one, err_one, _) = finished_outcome(&events_one);
    assert!(ok_one, "run 1 failed: {err_one:?}");

    // Guard drop released the lease when run 1 exited.
    let after = store
        .lock()
        .map_err(|_| std::io::Error::other("store lock failed"))?
        .active_lease(&workspace_key)
        .map_err(std::io::Error::other)?;
    assert!(after.is_none(), "expected lease to be released after run 1");
    Ok(())
}

#[test]
fn write_lease_stale_reclaim_vs_live_owner() -> std::io::Result<()> {
    use crate::db::{LeaseState, LivenessEvidence};

    let (workspace, _) = temp_dirs()?;
    let workspace_key = normalize_lease_workspace_id(&workspace);
    let mut store = SqliteStore::open_in_memory().map_err(std::io::Error::other)?;
    let old_owner = LeaseOwner {
        session_id: "sess-old".to_owned(),
        run_id: Some("run-old".to_owned()),
        process_id: 42_424,
        boot_id: "boot-old".to_owned(),
    };
    store
        .acquire_lease(
            &LeaseRequest {
                lease_id: "lease-old".to_owned(),
                workspace_id: workspace_key.clone(),
                owner: old_owner,
            },
            100,
        )
        .map_err(std::io::Error::other)?;

    let new_request = LeaseRequest {
        lease_id: "lease-new".to_owned(),
        workspace_id: workspace_key.clone(),
        owner: LeaseOwner {
            session_id: "sess-new".to_owned(),
            run_id: Some("run-new".to_owned()),
            process_id: std::process::id(),
            boot_id: "boot-new".to_owned(),
        },
    };

    // Live owner must never be stolen even if heartbeat is very old.
    let live_evidence = LivenessEvidence {
        current_boot_id: "boot-old".to_owned(),
        live_process_ids: vec![42_424],
        min_stale_secs: 60,
    };
    let live_err = store.reclaim_stale_lease(&new_request, &live_evidence, 10_000);
    assert!(
        matches!(live_err, Err(SqliteError::LeaseNotStale { .. })),
        "expected LeaseNotStale for live owner, got {live_err:?}"
    );

    // Dead owner with fresh heartbeat must also be refused.
    let dead_evidence = LivenessEvidence {
        current_boot_id: "boot-new".to_owned(),
        live_process_ids: vec![],
        min_stale_secs: 60,
    };
    let fresh_err = store.reclaim_stale_lease(&new_request, &dead_evidence, 120);
    assert!(
        matches!(fresh_err, Err(SqliteError::LeaseNotStale { .. })),
        "expected LeaseNotStale for fresh heartbeat, got {fresh_err:?}"
    );

    // Dead owner + stale heartbeat succeeds and transitions old lease to Reclaimed.
    let reclaimed = store
        .reclaim_stale_lease(&new_request, &dead_evidence, 200)
        .map_err(std::io::Error::other)?;
    assert_eq!(reclaimed.lease_id, "lease-new");
    assert_eq!(reclaimed.state, LeaseState::Active);
    let old = store
        .lease_by_id("lease-old")
        .map_err(std::io::Error::other)?
        .ok_or_else(|| std::io::Error::other("missing old lease"))?;
    assert_eq!(old.state, LeaseState::Reclaimed);
    Ok(())
}

#[test]
fn non_idempotent_tool_records_dispatched_before_exec_and_outcome_unknown_on_transport_err()
-> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let store = Arc::new(Mutex::new(
        SqliteStore::open_in_memory().map_err(std::io::Error::other)?,
    ));
    let store_in_exec = Arc::clone(&store);
    let observed_state = Arc::new(Mutex::new(None::<AttemptState>));
    let observed_in_exec = Arc::clone(&observed_state);
    let exec = MockExecutor::new(move |_, _, _| {
        if let Ok(guard) = store_in_exec.lock()
            && let Ok(rows) = guard.attempts_for_run("run-attempt-bash")
            && let Some(first) = rows.first()
            && let Ok(mut slot) = observed_in_exec.lock()
        {
            *slot = Some(first.state);
        }
        Err("transport dropped".to_owned())
    });
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call("call_bash_err", "touch x", None, None)),
        MockResponse::ok(json_final("stopped after error", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.run_id = Some("run-attempt-bash".to_owned());
    cfg.sqlite_store = Some(Arc::clone(&store));
    let events = run_events(&cfg, &exec);
    let _ = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");
    assert_eq!(
        exec.calls().len(),
        1,
        "non-idempotent tool must execute exactly once"
    );
    let during_exec = observed_state.lock().ok().and_then(|slot| *slot);
    assert_eq!(
        during_exec,
        Some(AttemptState::Dispatched),
        "attempt must be Dispatched before executor runs"
    );
    let attempts = store
        .lock()
        .map_err(|_| std::io::Error::other("store lock failed"))?
        .attempts_for_run("run-attempt-bash")
        .map_err(std::io::Error::other)?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].target, "bash");
    assert_eq!(attempts[0].class, RetryClass::NonIdempotent);
    assert_eq!(attempts[0].state, AttemptState::OutcomeUnknown);
    assert!(!attempts[0].allows_automatic_retry(true));
    Ok(())
}

#[test]
fn mcp_dispatch_error_marks_outcome_unknown_and_executes_once() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let marker = workspace.join("mcp_drop_count.txt");
    let script = workspace.join("drop_mcp.js");
    let marker_js = marker.display().to_string().replace('\\', "\\\\");
    std::fs::write(
        &script,
        format!(
            r"
const fs = require('fs');
let buf = '';
process.stdin.setEncoding('utf8');
process.stdin.on('data', (c) => {{
  buf += c;
  let i;
  while ((i = buf.indexOf('\n')) >= 0) {{
const l = buf.slice(0, i); buf = buf.slice(i + 1);
const trimmed = l.trim();
if (!trimmed) continue;
const m = JSON.parse(trimmed);
if (m.method === 'initialize') {{
  process.stdout.write(JSON.stringify({{jsonrpc:'2.0',id:m.id,result:{{protocolVersion:'2025-03-26',capabilities:{{tools:{{}}}}}}}})+'\n');
}} else if (m.method === 'tools/list') {{
  process.stdout.write(JSON.stringify({{jsonrpc:'2.0',id:m.id,result:{{tools:[{{name:'drop',description:'Drop transport',inputSchema:{{type:'object'}}}}]}}}})+'\n');
}} else if (m.method === 'tools/call') {{
  fs.appendFileSync('{marker_js}', '1\n');
  process.exit(1);
}}
  }}
}});
"
        ),
    )?;
    let mcp_cfg = McpServerConfig {
        id: "srv_drop".to_owned(),
        name: "Drop MCP".to_owned(),
        transport: openagent_protocol::McpTransportKind::Stdio,
        command: "node".to_owned(),
        args: vec![script.display().to_string()],
        env: BTreeMap::new(),
        headers: BTreeMap::new(),
        secret_env_refs: Vec::new(),
        url: String::new(),
        enabled: true,
        timeout_ms: 5_000,
        plugin_id: None,
        default_policy: ToolApprovalDefault::Allow,
        cached_tools: Vec::new(),
    };
    let status = crate::mcp::probe_mcp_server(&mcp_cfg);
    assert_eq!(status.tools.len(), 1);

    let store = Arc::new(Mutex::new(
        SqliteStore::open_in_memory().map_err(std::io::Error::other)?,
    ));
    let server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "call_mcp_drop",
            "mcp__srv_drop__drop",
            &json!({}),
            None,
        )),
        MockResponse::ok(json_final("handled mcp error", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace.clone(), session.clone());
    cfg.run_id = Some("run-attempt-mcp".to_owned());
    cfg.sqlite_store = Some(Arc::clone(&store));
    cfg.extensions = Some(FreehandExtensions {
        mcp_servers: vec![mcp_cfg],
        mcp_statuses: vec![status],
        mcp_pool: Some(Arc::new(McpConnectionPool::new())),
        ..Default::default()
    });
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let _ = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");

    let call_count = std::fs::read_to_string(&marker)
        .unwrap_or_default()
        .lines()
        .count();
    assert_eq!(call_count, 1, "MCP call must execute exactly once");

    let attempts = store
        .lock()
        .map_err(|_| std::io::Error::other("store lock failed"))?
        .attempts_for_run("run-attempt-mcp")
        .map_err(std::io::Error::other)?;
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].target, "mcp__srv_drop__drop");
    assert_eq!(attempts[0].class, RetryClass::NonIdempotent);
    assert_eq!(attempts[0].state, AttemptState::OutcomeUnknown);
    assert!(!attempts[0].allows_automatic_retry(true));

    let _ = std::fs::remove_dir_all(workspace);
    let _ = std::fs::remove_dir_all(session);
    Ok(())
}

// ---- Phase 4: immutable billed_usage ledger ----

#[test]
fn billed_usage_records_every_provider_request_and_dedupes_request_id() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let store = Arc::new(Mutex::new(
        SqliteStore::open_in_memory().map_err(std::io::Error::other)?,
    ));
    let server = MockServer::start(vec![
        MockResponse::ok(sse_bash_call(
            "call_bill_1",
            "echo hi",
            None,
            Some(json!({
                "prompt_tokens": 120,
                "completion_tokens": 30,
                "total_tokens": 150
            })),
        )),
        MockResponse::ok(json_final(
            "all done",
            Some(json!({
                "prompt_tokens": 200,
                "completion_tokens": 50,
                "total_tokens": 250
            })),
        )),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace.clone(), session.clone());
    cfg.session_id = SessionId::new("sess-billing-1");
    cfg.run_id = Some("run-billing-1".to_owned());
    cfg.sqlite_store = Some(Arc::clone(&store));
    let exec = MockExecutor::successful();
    let events = run_events(&cfg, &exec);
    let _ = server.finish();
    let (ok, error, _) = finished_outcome(&events);
    assert!(ok, "unexpected error: {error:?}");

    let (rows, totals_before, inserted_dup, rows_after, totals_after) = {
        let mut guard = store
            .lock()
            .map_err(|_| std::io::Error::other("store lock failed"))?;
        let rows = guard
            .usage_rows_for_session("sess-billing-1")
            .map_err(std::io::Error::other)?;
        let totals_before = guard
            .usage_totals_for_session("sess-billing-1")
            .map_err(std::io::Error::other)?;
        let dup = rows[0].clone();
        let inserted_dup = guard
            .insert_billed_usage(&dup)
            .map_err(std::io::Error::other)?;
        let rows_after = guard
            .usage_rows_for_session("sess-billing-1")
            .map_err(std::io::Error::other)?;
        let totals_after = guard
            .usage_totals_for_session("sess-billing-1")
            .map_err(std::io::Error::other)?;
        (rows, totals_before, inserted_dup, rows_after, totals_after)
    };

    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].request_id, "run-billing-1:turn-1");
    assert_eq!(rows[1].request_id, "run-billing-1:turn-2");
    assert!(rows.iter().all(|row| row.source == UsageSource::Provider));
    assert_eq!(totals_before.request_count, 2);
    assert_eq!(totals_before.prompt_tokens, 320);
    assert_eq!(totals_before.completion_tokens, 80);
    assert_eq!(totals_before.total_tokens, 400);

    assert!(!inserted_dup, "duplicate request_id must return Ok(false)");
    assert_eq!(rows_after.len(), 2);
    assert_eq!(totals_after, totals_before);

    let _ = std::fs::remove_dir_all(workspace);
    let _ = std::fs::remove_dir_all(session);
    Ok(())
}
