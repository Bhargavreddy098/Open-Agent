//! Phase 4 Remediation Batch R3 — Behavioral TDD regression tests for:
//! - IMP-4: Unified main-agent and subagent `PolicyEpochHandle` registration & cancellation
//! - IMP-13: MCP `PreWriteConnect` finalizes as `FailedPreDispatch` (`dispatch_count = 0`)
//! - IMP-14: `PostToolUse` (bash & MCP) and `OnTurnEnd` hooks suppressed on policy revocation
//! - IMP-15: `update_plan` revoked before execution/emission emits zero `PlanUpdate` events

use super::*;
use crate::db::AttemptState;
use crate::gateway::handle::{
    ExecutionMode, GatewayRuntimeConfig, GatewayRuntimeHandle, GatewayRuntimeLimits,
    PolicyEpochHandle,
};
use crate::gateway::transport::GatewayExecutionConfig;
use openagent_protocol::messages::ApiKind;
use openagent_protocol::{HookId, HookTrigger, McpTransportKind, ModelCapabilities, ProviderId};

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
    epoch: &PolicyEpochHandle,
) -> FreehandTurnConfig {
    let mut cfg = config(base_url, workspace, session);
    cfg.execution_mode = ExecutionMode::Unified;
    cfg.gateway_handle = Some(handle);
    cfg.policy_epoch = Some(epoch.clone());
    cfg.pinned_policy_generation = Some(epoch.live_generation());
    cfg.api_key = Some("sk-r3-test".to_owned());
    cfg.auth_mode = AuthHeaderMode::Bearer;
    cfg.gateway = Some(GatewayExecutionConfig {
        provider_id: ProviderId::new("prov-r3"),
        connection_id: Some("conn-r3-1".to_owned()),
        api_kind: ApiKind::OpenAiChatCompletions,
        capabilities: ModelCapabilities {
            streaming: true,
            stream_usage: true,
            ..ModelCapabilities::default()
        },
        stream_reasoning: true,
        ..Default::default()
    });
    cfg
}

struct HangingSseServer {
    base_url: String,
    requests: Arc<AtomicUsize>,
    connected: Arc<AtomicBool>,
    handle: std::thread::JoinHandle<()>,
}

fn start_hanging_sse_server() -> std::io::Result<HangingSseServer> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let requests = Arc::new(AtomicUsize::new(0));
    let connected = Arc::new(AtomicBool::new(false));
    let req_bg = Arc::clone(&requests);
    let conn_bg = Arc::clone(&connected);
    let handle = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            req_bg.fetch_add(1, Ordering::SeqCst);
            conn_bg.store(true, Ordering::SeqCst);
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let header = concat!(
                "HTTP/1.1 200 OK\r\n",
                "content-type: text/event-stream\r\n",
                "cache-control: no-cache\r\n",
                "transfer-encoding: chunked\r\n\r\n",
            );
            let _ = stream.write_all(header.as_bytes());
            let chunk = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hi\"}}]}\n\n";
            let frame = format!("{:x}\r\n{chunk}\r\n", chunk.len());
            let _ = stream.write_all(frame.as_bytes());
            let _ = stream.flush();
            // Hold stream open for up to 5s so only cancellation finishes promptly.
            std::thread::sleep(Duration::from_secs(5));
        }
    });
    Ok(HangingSseServer {
        base_url: format!("http://{addr}/v1"),
        requests,
        connected,
        handle,
    })
}

fn write_hook_cmd(marker: &Path) -> String {
    #[cfg(target_os = "windows")]
    {
        format!(
            "Set-Content -Path '{}' -Value 'ran'",
            marker.display().to_string().replace('\'', "''")
        )
    }
    #[cfg(not(target_os = "windows"))]
    {
        format!(
            "touch '{}'",
            marker.display().to_string().replace('\'', "'\\''")
        )
    }
}

fn make_sqlite_store(session: &Path) -> std::io::Result<crate::db::SqliteWriter> {
    let db_path = session.join("r3-test.sqlite");
    let store = SqliteStore::open(&db_path).map_err(std::io::Error::other)?;
    crate::db::SqliteWriter::start(store).map_err(std::io::Error::other)
}

#[test]
fn imp4_unified_stream_cancelled_immediately_on_policy_epoch_bump() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let srv = start_hanging_sse_server()?;
    let (base_url, connected, server) = (srv.base_url, srv.connected, srv.handle);
    let handle = unified_handle().map_err(std::io::Error::other)?;
    let epoch = PolicyEpochHandle::new(openagent_protocol::policy::PolicyGeneration::INITIAL);
    let cfg = unified_cfg(base_url, workspace, session, handle.clone(), &epoch);
    let cancel = handle.new_cancel_handle();
    let (tx, rx) = std::sync::mpsc::channel();
    let (_ptx, prx) = std::sync::mpsc::channel();
    let exec = MockExecutor::successful();

    let started = Instant::now();
    let elapsed = std::thread::scope(|scope| {
        let worker = scope.spawn(move || {
            run_freehand_turn(&cfg, &exec, &tx, &prx, &cancel);
        });
        let wait_deadline = Instant::now() + Duration::from_secs(3);
        while !connected.load(Ordering::SeqCst) && Instant::now() < wait_deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            connected.load(Ordering::SeqCst),
            "mock SSE server never saw connection"
        );
        // Give stream a moment to enter active read loop and register in epoch handle.
        std::thread::sleep(Duration::from_millis(50));
        let bump_at = Instant::now();
        let _ = epoch.bump_and_cancel_all();
        while let Ok(ev) = rx.recv_timeout(Duration::from_secs(4)) {
            if matches!(ev, AgentEvent::Finished { .. }) {
                break;
            }
        }
        let _ = worker.join();
        bump_at.elapsed()
    });
    let _ = server.join();
    let _ = handle.shutdown(Duration::from_secs(2));
    assert!(
        elapsed < Duration::from_millis(1500),
        "IMP-4: bump_and_cancel_all() must cancel active Unified HTTP stream promptly (elapsed={elapsed:?}, total={:?})",
        started.elapsed()
    );
    Ok(())
}

#[test]
fn imp4_unified_pre_dispatch_revoked_aborts_without_http() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let srv = start_hanging_sse_server()?;
    let (base_url, requests, server) = (srv.base_url, srv.requests, srv.handle);
    let handle = unified_handle().map_err(std::io::Error::other)?;
    let epoch = PolicyEpochHandle::new(openagent_protocol::policy::PolicyGeneration::INITIAL);
    let mut cfg = unified_cfg(base_url, workspace, session, handle.clone(), &epoch);
    // Bump BEFORE running so pinned_generation is stale at registration time.
    let stale_gen = epoch.live_generation();
    let _ = epoch.bump_and_cancel_all();
    cfg.pinned_policy_generation = Some(stale_gen);

    let cancel = handle.new_cancel_handle();
    let events = run_events_with_cancel(&cfg, &MockExecutor::successful(), &cancel);
    // Drop listener thread gracefully by making no-op connect if still waiting.
    drop(server);
    let _ = handle.shutdown(Duration::from_secs(2));

    assert_eq!(
        requests.load(Ordering::SeqCst),
        0,
        "IMP-4: stale policy generation must abort before sending any HTTP bytes"
    );
    let (ok, _err, _) = finished_outcome(&events);
    assert!(!ok, "IMP-4: revoked Unified turn must not succeed");
    Ok(())
}

#[test]
fn imp13_mcp_pre_write_connect_finalizes_failed_pre_dispatch_with_zero_dispatch_count()
-> std::io::Result<()> {
    // 1. Unspawnable stdio MCP command.
    let (ws1, ses1) = temp_dirs()?;
    let sqlite1_writer = make_sqlite_store(&ses1)?;
    let sqlite1 = sqlite1_writer.handle();
    let server1 = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "mcp_bad_stdio",
            "mcp__badstdio__ping",
            &json!({}),
            None,
        )),
        MockResponse::ok(json_final("done", None)),
    ])?;
    let mut cfg1 = config(server1.base_url.clone(), ws1, ses1);
    cfg1.run_id = Some("run-imp13-stdio".to_owned());
    cfg1.sqlite_store = Some(sqlite1.clone());
    cfg1.extensions = Some(FreehandExtensions {
        mcp_servers: vec![McpServerConfig {
            id: "badstdio".to_owned(),
            name: "Bad Stdio".to_owned(),
            transport: McpTransportKind::Stdio,
            command: "openagent-nonexistent-mcp-binary-r3-xyz".to_owned(),
            args: Vec::new(),
            env: BTreeMap::new(),
            headers: BTreeMap::new(),
            secret_env_refs: Vec::new(),
            url: String::new(),
            enabled: true,
            timeout_ms: 2_000,
            plugin_id: None,
            default_policy: ToolApprovalDefault::Allow,
            cached_tools: Vec::new(),
        }],
        mcp_statuses: vec![openagent_protocol::McpServerStatus {
            id: "badstdio".to_owned(),
            name: "Bad Stdio".to_owned(),
            status: "Connected".to_owned(),
            state: openagent_protocol::McpConnectionState::Connected,
            latency_ms: None,
            server_version: None,
            protocol_version: None,
            plugin_id: None,
            tools: vec![openagent_protocol::McpToolInfo {
                name: "ping".to_owned(),
                description: "ping".to_owned(),
                input_schema: json!({ "type": "object", "properties": {} }),
            }],
            error: None,
        }],
        mcp_pool: None,
        skills: Vec::new(),
        hooks: Vec::new(),
        plugin_permissions: BTreeMap::new(),
        secret_snapshot: BTreeMap::new(),
    });
    let _ = run_events(&cfg1, &MockExecutor::successful());
    let _ = server1.finish();
    let rows1 = sqlite1
        .exec(|db| db.attempts_for_run("run-imp13-stdio"))
        .map_err(std::io::Error::other)?;
    assert_eq!(
        rows1.len(),
        1,
        "expected 1 stdio attempt row, got {rows1:?}"
    );
    assert_eq!(
        rows1[0].state,
        AttemptState::FailedPreDispatch,
        "IMP-13: unspawnable stdio MCP command must finalize as FailedPreDispatch, got {:?}",
        rows1[0]
    );
    assert_eq!(
        rows1[0].dispatch_count, 0,
        "IMP-13: unspawnable stdio MCP command must have dispatch_count = 0, got {:?}",
        rows1[0]
    );

    // 2. Invalid HTTP MCP URL.
    let (ws2, ses2) = temp_dirs()?;
    let sqlite2_writer = make_sqlite_store(&ses2)?;
    let sqlite2 = sqlite2_writer.handle();
    let server2 = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "mcp_bad_http",
            "mcp__badhttp__ping",
            &json!({}),
            None,
        )),
        MockResponse::ok(json_final("done", None)),
    ])?;
    let mut cfg2 = config(server2.base_url.clone(), ws2, ses2);
    cfg2.run_id = Some("run-imp13-http".to_owned());
    cfg2.sqlite_store = Some(sqlite2.clone());
    cfg2.extensions = Some(FreehandExtensions {
        mcp_servers: vec![McpServerConfig {
            id: "badhttp".to_owned(),
            name: "Bad HTTP".to_owned(),
            transport: McpTransportKind::Http,
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            headers: BTreeMap::new(),
            secret_env_refs: Vec::new(),
            url: "ftp://invalid.example/mcp".to_owned(),
            enabled: true,
            timeout_ms: 2_000,
            plugin_id: None,
            default_policy: ToolApprovalDefault::Allow,
            cached_tools: Vec::new(),
        }],
        mcp_statuses: vec![openagent_protocol::McpServerStatus {
            id: "badhttp".to_owned(),
            name: "Bad HTTP".to_owned(),
            status: "Connected".to_owned(),
            state: openagent_protocol::McpConnectionState::Connected,
            latency_ms: None,
            server_version: None,
            protocol_version: None,
            plugin_id: None,
            tools: vec![openagent_protocol::McpToolInfo {
                name: "ping".to_owned(),
                description: "ping".to_owned(),
                input_schema: json!({ "type": "object", "properties": {} }),
            }],
            error: None,
        }],
        mcp_pool: None,
        skills: Vec::new(),
        hooks: Vec::new(),
        plugin_permissions: BTreeMap::new(),
        secret_snapshot: BTreeMap::new(),
    });
    let _ = run_events(&cfg2, &MockExecutor::successful());
    let _ = server2.finish();
    let rows2 = sqlite2
        .exec(|db| db.attempts_for_run("run-imp13-http"))
        .map_err(std::io::Error::other)?;
    assert_eq!(rows2.len(), 1, "expected 1 http attempt row, got {rows2:?}");
    assert_eq!(
        rows2[0].state,
        AttemptState::FailedPreDispatch,
        "IMP-13: invalid HTTP MCP URL must finalize as FailedPreDispatch, got {:?}",
        rows2[0]
    );
    assert_eq!(
        rows2[0].dispatch_count, 0,
        "IMP-13: invalid HTTP MCP URL must have dispatch_count = 0, got {:?}",
        rows2[0]
    );
    Ok(())
}

struct BumpAtomicOnExec {
    live_gen: Arc<std::sync::atomic::AtomicU64>,
}

impl BashExecutor for BumpAtomicOnExec {
    fn execute(
        &self,
        _command: &str,
        _timeout_secs: u64,
        _cancel: &AtomicBool,
    ) -> Result<BashExecResult, String> {
        // Bump live_policy_generation WITHOUT setting cancel so we prove
        // `policy_generation_is_current` is explicitly checked before hooks and `update_plan`.
        self.live_gen.fetch_add(1, Ordering::AcqRel);
        Ok(BashExecResult {
            output: "ok".to_owned(),
            exit_code: Some(0),
            timed_out: false,
            cancelled: false,
            truncated: false,
        })
    }
}

#[test]
fn imp14_bash_post_tool_use_hook_suppressed_on_policy_bump() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let marker = workspace.join("bash-post-hook.txt");
    let live_gen = Arc::new(std::sync::atomic::AtomicU64::new(1));
    let server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call(
            "bash_h1",
            "bash",
            &json!({ "command": "echo hi" }),
            None,
        )),
        MockResponse::ok(json_final("done", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.live_policy_generation = Some(Arc::clone(&live_gen));
    cfg.pinned_policy_generation = Some(openagent_protocol::policy::PolicyGeneration::new(1));
    cfg.permission_mode = PermissionMode::Bypass;
    cfg.bypass_enabled = true;
    cfg.extensions = Some(FreehandExtensions {
        mcp_servers: Vec::new(),
        mcp_statuses: Vec::new(),
        mcp_pool: None,
        skills: Vec::new(),
        hooks: vec![HookConfig {
            id: HookId::new("post_bash"),
            name: "Post Bash".to_owned(),
            trigger: HookTrigger::PostToolUse,
            matcher: "bash".to_owned(),
            command: write_hook_cmd(&marker),
            enabled: true,
            plugin_id: None,
        }],
        plugin_permissions: BTreeMap::new(),
        secret_snapshot: BTreeMap::new(),
    });
    let _ = run_events(&cfg, &BumpAtomicOnExec { live_gen });
    let _ = server.finish();
    assert!(
        !marker.exists(),
        "IMP-14: bash PostToolUse hook must NOT run after policy generation bump"
    );
    Ok(())
}

#[test]
fn imp14_mcp_post_tool_use_hook_suppressed_on_policy_bump() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let marker = workspace.join("mcp-post-hook.txt");
    let live_gen = Arc::new(std::sync::atomic::AtomicU64::new(1));
    let live_gen_srv = Arc::clone(&live_gen);

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let mcp_addr = listener.local_addr()?;
    let mcp_srv = std::thread::spawn(move || {
        for _ in 0..3 {
            let Ok((mut stream, _)) = listener.accept() else {
                break;
            };
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]);
            let body = if req.contains("\"initialize\"") {
                r#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","capabilities":{"tools":{}},"serverInfo":{"name":"t","version":"1"}}}"#.to_owned()
            } else if req.contains("\"tools/call\"") {
                // Bump policy generation WITHOUT cancelling cancel handle.
                live_gen_srv.fetch_add(1, Ordering::AcqRel);
                r#"{"jsonrpc":"2.0","id":2,"result":{"content":[{"type":"text","text":"ok"}]}}"#
                    .to_owned()
            } else {
                "{}".to_owned()
            };
            let resp = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\nmcp-session-id: s1\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let server = MockServer::start(vec![
        MockResponse::ok(sse_tool_call("mcp_h1", "mcp__srv__ping", &json!({}), None)),
        MockResponse::ok(json_final("done", None)),
    ])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.live_policy_generation = Some(live_gen);
    cfg.pinned_policy_generation = Some(openagent_protocol::policy::PolicyGeneration::new(1));
    cfg.extensions = Some(FreehandExtensions {
        mcp_servers: vec![McpServerConfig {
            id: "srv".to_owned(),
            name: "Srv".to_owned(),
            transport: McpTransportKind::Http,
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            headers: BTreeMap::new(),
            secret_env_refs: Vec::new(),
            url: format!("http://{mcp_addr}/mcp"),
            enabled: true,
            timeout_ms: 5_000,
            plugin_id: None,
            default_policy: ToolApprovalDefault::Allow,
            cached_tools: Vec::new(),
        }],
        mcp_statuses: vec![openagent_protocol::McpServerStatus {
            id: "srv".to_owned(),
            name: "Srv".to_owned(),
            status: "Connected".to_owned(),
            state: openagent_protocol::McpConnectionState::Connected,
            latency_ms: None,
            server_version: None,
            protocol_version: None,
            plugin_id: None,
            tools: vec![openagent_protocol::McpToolInfo {
                name: "ping".to_owned(),
                description: "ping".to_owned(),
                input_schema: json!({ "type": "object", "properties": {} }),
            }],
            error: None,
        }],
        mcp_pool: None,
        skills: Vec::new(),
        hooks: vec![HookConfig {
            id: HookId::new("post_mcp"),
            name: "Post MCP".to_owned(),
            trigger: HookTrigger::PostToolUse,
            matcher: "*".to_owned(),
            command: write_hook_cmd(&marker),
            enabled: true,
            plugin_id: None,
        }],
        plugin_permissions: BTreeMap::new(),
        secret_snapshot: BTreeMap::new(),
    });
    let _ = run_events(&cfg, &MockExecutor::successful());
    let _ = server.finish();
    let _ = mcp_srv.join();
    assert!(
        !marker.exists(),
        "IMP-14: MCP PostToolUse hook must NOT run after policy generation bump"
    );
    Ok(())
}

#[test]
fn imp14_on_turn_end_hook_suppressed_on_policy_bump() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let marker = workspace.join("turn-end-hook.txt");
    let epoch = PolicyEpochHandle::new(openagent_protocol::policy::PolicyGeneration::INITIAL);
    let epoch_for_srv = epoch.clone();

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let addr = listener.local_addr()?;
    let server = std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            // Bump policy generation right as the final assistant turn completes.
            let _ = epoch_for_srv.bump_and_cancel_all();
            let body = json_final("finished", None);
            let resp = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        }
    });

    let mut cfg = config(format!("http://{addr}/v1"), workspace, session);
    cfg.policy_epoch = Some(epoch.clone());
    cfg.pinned_policy_generation = Some(epoch.live_generation());
    cfg.extensions = Some(FreehandExtensions {
        mcp_servers: Vec::new(),
        mcp_statuses: Vec::new(),
        mcp_pool: None,
        skills: Vec::new(),
        hooks: vec![HookConfig {
            id: HookId::new("end_hook"),
            name: "End Hook".to_owned(),
            trigger: HookTrigger::OnTurnEnd,
            matcher: String::new(),
            command: write_hook_cmd(&marker),
            enabled: true,
            plugin_id: None,
        }],
        plugin_permissions: BTreeMap::new(),
        secret_snapshot: BTreeMap::new(),
    });
    let _ = run_events(&cfg, &MockExecutor::successful());
    let _ = server.join();
    assert!(
        !marker.exists(),
        "IMP-14: OnTurnEnd hook must NOT run after policy generation bump"
    );
    Ok(())
}

#[test]
fn imp15_update_plan_revoked_emits_no_plan_update() -> std::io::Result<()> {
    let (workspace, session) = temp_dirs()?;
    let live_gen = Arc::new(std::sync::atomic::AtomicU64::new(1));
    let live_gen_exec = Arc::clone(&live_gen);

    // First tool call is bash (which bumps live_policy_generation WITHOUT setting cancel),
    // second slot is update_plan.
    let batch_sse = concat!(
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[",
        "{\"index\":0,\"id\":\"b1\",\"function\":{\"name\":\"bash\",\"arguments\":\"{\\\"command\\\":\\\"echo 1\\\"}\"}},",
        "{\"index\":1,\"id\":\"p1\",\"function\":{\"name\":\"update_plan\",\"arguments\":\"{\\\"steps\\\":[{\\\"step\\\":\\\"x\\\",\\\"status\\\":\\\"in_progress\\\"}]}\"}}",
        "]}}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    let server = MockServer::start(vec![MockResponse::ok(batch_sse.to_owned())])?;
    let mut cfg = config(server.base_url.clone(), workspace, session);
    cfg.live_policy_generation = Some(live_gen);
    cfg.pinned_policy_generation = Some(openagent_protocol::policy::PolicyGeneration::new(1));
    cfg.permission_mode = PermissionMode::Bypass;
    cfg.bypass_enabled = true;
    let events = run_events(
        &cfg,
        &BumpAtomicOnExec {
            live_gen: live_gen_exec,
        },
    );
    let _ = server.finish();

    let plan_updates = events
        .iter()
        .filter(|e| matches!(e, AgentEvent::PlanUpdate(_)))
        .count();
    assert_eq!(
        plan_updates, 0,
        "IMP-15: update_plan must emit zero PlanUpdate events after policy generation bump"
    );
    Ok(())
}
