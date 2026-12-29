//! `RunEventBridge` slow-consumer bounds and Windows piped process-tree kill + cancel relay tests.

use super::support::{TempDirGuard, unified_handle};
use openagent_protocol::messages::ApiKind;
use openagent_protocol::policy::{
    EffectivePolicy, EnvPolicy, HostExecution, NetworkPolicy, PolicyGeneration, SandboxRequirement,
    WorkspaceRoot,
};
use openagent_protocol::{AuthHeaderMode, ProviderId, ProviderSourceKind};
use openagent_runtime::gateway::handle::{
    CancelHandle, DiscoverModelsRequest, GatewayPublicError, PolicyEpochHandle,
};
use openagent_runtime::process_service::{ProcessRequest, ProcessService};
use openagent_runtime::{
    AgentEvent, AggregateBridgeBudget, BridgeItem, ControlEvent, DeltaKind,
    MAX_DISPLAY_TOOL_UPDATE_BYTES, RunEnvelope, RunEventBridge, TerminalEvent, resolve_host_bash,
};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead as _, Read as _};
use std::net::TcpListener;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

#[test]
fn b1_bridge_slow_consumer_bounds() -> Result<(), String> {
    let budget = AggregateBridgeBudget::new(256 * 1024);
    let cancel = CancelHandle::new();
    let bridge = Arc::new(RunEventBridge::with_limits(
        budget.clone(),
        2,
        128 * 1024,
        Some(cancel.observer()),
    ));
    let env = RunEnvelope::new("sess_b1", "run_b1", PolicyGeneration::INITIAL.value(), ());

    assert!(bridge.push_delta(&env, "m1", DeltaKind::Text, "hello "));
    assert!(bridge.push_delta(&env, "m1", DeltaKind::Text, "world"));
    let huge = "X".repeat(MAX_DISPLAY_TOOL_UPDATE_BYTES + 1024);
    assert!(
        bridge.push_control(
            env.with_payload(ControlEvent::ToolUpdate(AgentEvent::ToolUpdate {
                message_id: openagent_protocol::MessageId::new("m1"),
                record: openagent_protocol::ToolCallRecord {
                    id: openagent_protocol::ToolCallId::new("tc1"),
                    name: "bash".to_owned(),
                    category: openagent_protocol::ToolCallCategory::Terminal,
                    args: BTreeMap::new(),
                    status: openagent_protocol::ToolStatus::Completed,
                    result: Some(huge),
                    error: None,
                    duration_ms: Some(1),
                    exit_code: Some(0),
                    diff: None,
                    additions: 0,
                    deletions: 0,
                    server_name: None,
                    retry_count: 0,
                },
            },))
        )
    );
    assert!(bridge.retained_bytes() <= 128 * 1024);
    let batch1 = bridge.drain();
    assert!(batch1.preview_truncated);
    assert_eq!(batch1.items.len(), 2);
    assert!(matches!(
        &batch1.items[0].payload,
        BridgeItem::Delta { text, .. } if text == "hello world"
    ));

    for _ in 0..2 {
        assert!(
            bridge.push_control(env.with_payload(ControlEvent::MessageStart {
                message_id: "m_ctl".to_owned(),
            }))
        );
    }
    let blocked_bridge = Arc::clone(&bridge);
    let blocked_env = env.clone();
    let entered = Arc::new(Barrier::new(2));
    let entered_bg = Arc::clone(&entered);
    let producer = std::thread::spawn(move || {
        entered_bg.wait();
        blocked_bridge.push_control(blocked_env.with_payload(ControlEvent::MessageEnd {
            message_id: "m_ctl".to_owned(),
            preview_truncated: false,
        }))
    });
    entered.wait();
    let drained = bridge.drain();
    assert_eq!(drained.items.len(), 2);
    let pushed = producer
        .join()
        .map_err(|_| "bridge producer panicked".to_owned())?;
    assert!(pushed);

    assert!(
        bridge.push_terminal(
            env.with_payload(TerminalEvent::Finished(AgentEvent::Finished {
                ok: true,
                error: None,
                session_allowed: BTreeSet::new(),
                new_permanent_rules: Vec::new(),
                run_usage: openagent_protocol::RunUsage::default(),
            },))
        )
    );
    assert!(
        !bridge.push_terminal(
            env.with_payload(TerminalEvent::Finished(AgentEvent::Finished {
                ok: false,
                error: Some("duplicate".to_owned()),
                session_allowed: BTreeSet::new(),
                new_permanent_rules: Vec::new(),
                run_usage: openagent_protocol::RunUsage::default(),
            },))
        )
    );
    let _ = bridge.drain();
    assert_eq!(budget.used_bytes(), 0);
    Ok(())
}

#[test]
fn b1_windows_piped_tree_kill_and_cancel_relay_panic() -> Result<(), String> {
    let dir = TempDirGuard::new("piped-tree-kill")?;
    let marker = dir.path.join("grandchild_leak.txt");
    let env = EnvPolicy::new(["PATH", "SystemRoot", "COMSPEC", "WINDIR", "TEMP", "TMP"]);
    let policy = EffectivePolicy {
        generation: PolicyGeneration::INITIAL,
        fs_read_roots: vec![WorkspaceRoot::new(&dir.path)?],
        fs_write_roots: vec![WorkspaceRoot::new(&dir.path)?],
        network: NetworkPolicy::Deny,
        env,
        host_execution: HostExecution::Allowed,
        sandbox_required: SandboxRequirement::NotRequired,
    };
    let (program, args) = if let Ok(bash) = resolve_host_bash() {
        (
            bash.to_string_lossy().into_owned(),
            vec![
                "-lc".to_owned(),
                "((sleep 4; echo LEAK > grandchild_leak.txt) & echo READY; sleep 30)".to_owned(),
            ],
        )
    } else {
        (
            "cmd".to_owned(),
            vec![
                "/C".to_owned(),
                "start /b cmd /c \"ping -n 5 127.0.0.1 >nul & echo LEAK > grandchild_leak.txt\" & echo READY & ping -n 30 127.0.0.1 >nul".to_owned(),
            ],
        )
    };
    let req = ProcessRequest {
        program,
        args,
        cwd: dir.path.clone(),
        timeout: Duration::from_secs(30),
        output_cap_bytes: 0,
        extra_env: BTreeMap::new(),
    };
    let mut child = ProcessService::new()
        .spawn_piped(&req, &policy)
        .map_err(|e| format!("spawn_piped: {e}"))?;
    drop(child.take_stdin());
    drop(child.take_stderr());
    let stdout = child
        .take_stdout()
        .ok_or_else(|| "missing piped stdout".to_owned())?;
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let (eof_tx, eof_rx) = std::sync::mpsc::channel();
    let reader_handle = std::thread::spawn(move || {
        let mut reader = std::io::BufReader::new(stdout);
        let mut line = String::new();
        let ready = reader.read_line(&mut line).is_ok() && line.contains("READY");
        let _ = ready_tx.send(ready);
        let mut rest = Vec::new();
        let _ = eof_tx.send(reader.read_to_end(&mut rest).is_ok());
    });
    let got_ready = ready_rx
        .recv_timeout(Duration::from_secs(5))
        .map_err(|_| "timed out waiting for READY".to_owned())?;
    assert!(got_ready, "child did not emit READY");

    let kill_start = Instant::now();
    child.kill_tree();
    let _ = child.wait();
    let eof_ok = eof_rx
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| "stdout stayed open after kill_tree".to_owned())?;
    assert!(eof_ok);
    assert!(kill_start.elapsed() < Duration::from_secs(2));
    let _ = reader_handle.join();
    assert!(
        !marker.exists(),
        "killed grandchild must not write leak marker"
    );

    let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let accepted = Arc::new(Barrier::new(2));
    let accepted_bg = Arc::clone(&accepted);
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let srv_thread = std::thread::spawn(move || {
        if let Ok((_stream, _)) = listener.accept() {
            accepted_bg.wait();
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
        }
    });

    let handle = unified_handle()?;
    let cancel = handle.new_cancel_handle();
    let observer = cancel.observer();
    let epoch = PolicyEpochHandle::new(PolicyGeneration::INITIAL);
    let next_gen = epoch.bump_and_cancel_all();
    assert_eq!(next_gen, PolicyGeneration::INITIAL.next());

    let h_req = handle.clone();
    let c_req = cancel.clone();
    let req_thread = std::thread::spawn(move || {
        h_req.discover_models(
            DiscoverModelsRequest {
                provider_id: ProviderId::new("prov-cancel"),
                provider_name: "CancelTest".to_owned(),
                source_kind: ProviderSourceKind::Byok,
                api_kind: ApiKind::OpenAiChatCompletions,
                base_url: format!("http://{addr}/v1"),
                auth_mode: AuthHeaderMode::None,
                api_key: None,
            },
            &c_req,
        )
    });

    accepted.wait();
    cancel.cancel_no_unwind();
    assert!(observer.is_cancelled());
    let req_res = req_thread
        .join()
        .map_err(|_| "discover_models thread panicked".to_owned())?;
    assert!(
        matches!(
            req_res,
            Err(GatewayPublicError::Cancelled | GatewayPublicError::Shutdown)
        ),
        "expected Cancelled/Shutdown after cancel_no_unwind, got {req_res:?}"
    );
    let _ = release_tx.send(());
    let _ = srv_thread.join();
    assert!(handle.shutdown(Duration::from_secs(5)));
    assert!(handle.shutdown(Duration::from_secs(2)));
    Ok(())
}
