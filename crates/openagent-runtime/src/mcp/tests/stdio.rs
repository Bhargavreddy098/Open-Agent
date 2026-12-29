use super::super::{McpConnectionPool, probe_mcp_server};
use super::{FAKE_FRAMED_SERVER, FAKE_SERVER, fake_config, field, io_err, temp_dir};
use crate::secrets::scoped_secret_key;
use openagent_protocol::{
    McpConnectionState, McpServerConfig, McpTransportKind, ToolApprovalDefault,
};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[test]
fn pool_reuses_session_and_recovers_after_child_exit() -> std::io::Result<()> {
    let dir = temp_dir()?;
    let script = dir.join("fake_mcp.js");
    let marker = dir.join("crash.marker");
    std::fs::write(&script, FAKE_SERVER)?;
    let config = fake_config("test-mcp", &script, &marker, 5_000);

    let pool = McpConnectionPool::new();
    let (first, _) = pool
        .call_tool(&config, "echo", json!({ "value": "a" }))
        .map_err(io_err)?;
    let (second, _) = pool
        .call_tool(&config, "echo", json!({ "value": "b" }))
        .map_err(io_err)?;
    assert_eq!(field(&first, "pid="), field(&second, "pid="));
    assert_eq!(field(&first, "init="), "1");
    assert_eq!(field(&second, "init="), "1");

    // Post-dispatch transport failure must NOT auto-retry (outcome is unknown);
    // the pool drops the dead session and recovers on the next explicit call.
    let crash_err = pool.call_tool(&config, "crash_once", json!({}));
    assert!(
        crash_err.is_err(),
        "post-dispatch crash must not auto-retry; got {crash_err:?}"
    );

    let (after_crash, _) = pool
        .call_tool(&config, "echo", json!({ "value": "c" }))
        .map_err(io_err)?;
    assert_eq!(field(&after_crash, "init="), "1");
    assert_ne!(field(&after_crash, "pid="), field(&first, "pid="));

    let (bye, _) = pool
        .call_tool(&config, "die_after", json!({}))
        .map_err(io_err)?;
    assert_eq!(field(&bye, "bye="), "1");
    thread::sleep(Duration::from_millis(100));
    let (new_echo, _) = pool
        .call_tool(&config, "echo", json!({ "value": "d" }))
        .map_err(io_err)?;
    assert_eq!(field(&new_echo, "init="), "1");
    assert_ne!(field(&new_echo, "pid="), field(&after_crash, "pid="));

    let status = probe_mcp_server(
        &config,
        openagent_protocol::policy::WorkspaceTrust::trusted(0),
    );
    assert_eq!(status.state, McpConnectionState::Connected);
    assert_eq!(status.protocol_version.as_deref(), Some("2025-03-26"));
    assert_eq!(status.tools.len(), 1);

    pool.shutdown_all();
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn stdio_enforces_real_timeout_and_injects_secrets() -> std::io::Result<()> {
    let dir = temp_dir()?;
    let script = dir.join("fake_mcp.js");
    let marker = dir.join("m.marker");
    std::fs::write(&script, FAKE_SERVER)?;
    let mut config = fake_config("timeout-mcp", &script, &marker, 200);
    config.secret_env_refs = vec!["TEST_SECRET".to_owned()];

    let mut secrets = BTreeMap::new();
    secrets.insert(
        scoped_secret_key("mcp", "timeout-mcp", "TEST_SECRET"),
        "vault-value-99".to_owned(),
    );

    let pool = McpConnectionPool::new();
    let (env_out, _) = pool
        .call_tool_with_secrets(&config, "env_echo", json!({}), &secrets, None)
        .map_err(io_err)?;
    assert_eq!(env_out, "token=vault-value-99");

    let start = Instant::now();
    let err = pool.call_tool_with_secrets(&config, "hang", json!({}), &secrets, None);
    assert!(err.is_err());
    assert!(
        start.elapsed() < Duration::from_millis(2_500),
        "hang did not time out promptly: {:?}",
        start.elapsed()
    );

    pool.shutdown_all();
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn pool_executes_different_servers_concurrently() -> std::io::Result<()> {
    let dir = temp_dir()?;
    let script = dir.join("fake_mcp.js");
    let marker = dir.join("m.marker");
    std::fs::write(&script, FAKE_SERVER)?;
    let cfg_a = fake_config("srv-a", &script, &marker, 5_000);
    let cfg_b = fake_config("srv-b", &script, &marker, 5_000);
    let pool = Arc::new(McpConnectionPool::new());

    // Warm both sessions so we measure call concurrency, not node spawn.
    let _ = pool.call_tool(&cfg_a, "echo", json!({})).map_err(io_err)?;
    let _ = pool.call_tool(&cfg_b, "echo", json!({})).map_err(io_err)?;

    let p1 = Arc::clone(&pool);
    let p2 = Arc::clone(&pool);
    let start = Instant::now();
    let h1 = thread::spawn(move || p1.call_tool(&cfg_a, "sleep_echo", json!({ "ms": 200 })));
    let h2 = thread::spawn(move || p2.call_tool(&cfg_b, "sleep_echo", json!({ "ms": 200 })));
    let r1 = h1.join().map_err(|_| io_err("join 1 failed".to_owned()))?;
    let r2 = h2.join().map_err(|_| io_err("join 2 failed".to_owned()))?;
    let elapsed = start.elapsed();

    assert!(r1.is_ok() && r2.is_ok());
    assert!(
        elapsed < Duration::from_millis(380),
        "expected parallel execution < 380 ms, got {elapsed:?}"
    );

    pool.shutdown_all();
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn stdio_supports_content_length_framing() -> std::io::Result<()> {
    let dir = temp_dir()?;
    let script = dir.join("framed.js");
    std::fs::write(&script, FAKE_FRAMED_SERVER)?;
    let cfg = McpServerConfig {
        id: "framed-mcp".to_owned(),
        name: "Framed".to_owned(),
        transport: McpTransportKind::Stdio,
        command: "node".to_owned(),
        args: vec![script.display().to_string()],
        env: BTreeMap::new(),
        headers: BTreeMap::new(),
        secret_env_refs: Vec::new(),
        url: String::new(),
        enabled: true,
        timeout_ms: 5_000,
        plugin_id: None,
        default_policy: ToolApprovalDefault::Ask,
        cached_tools: Vec::new(),
    };
    let pool = McpConnectionPool::new();
    let (out, _) = pool.call_tool(&cfg, "ping", json!({})).map_err(io_err)?;
    assert_eq!(out, "pong-framed");
    let status = probe_mcp_server(&cfg, openagent_protocol::policy::WorkspaceTrust::trusted(0));
    assert_eq!(status.state, McpConnectionState::Connected);
    assert_eq!(status.protocol_version.as_deref(), Some("2024-11-05"));
    pool.shutdown_all();
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}
