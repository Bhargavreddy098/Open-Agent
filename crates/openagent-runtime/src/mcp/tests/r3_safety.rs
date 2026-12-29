//! Remediation Batch R3 behavioral tests for MCP stdio safety (`MIN-11`, `IMP-16`).

use super::super::limits::{MAX_MCP_AGGREGATE_BYTES, McpRpcError};
use super::super::{McpConnectionPool, probe_mcp_server_with_secrets};
use super::{fake_config, temp_dir};
use openagent_protocol::McpConnectionState;
use openagent_protocol::policy::WorkspaceTrust;
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread;

const UNTERMINATED_FLOOD_SERVER: &str = r"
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
        result: { protocolVersion: '2025-03-26', capabilities: { tools: {} }, serverInfo: { name: 'flood', version: '1.0' } }
      });
    } else if (msg.method === 'tools/call') {
      // Emit 3.5 MiB without a trailing newline, then hold stdout open so all 5 overlap.
      const payload = Buffer.alloc(3670016, 0x61);
      process.stdout.write(payload);
      setTimeout(() => process.exit(0), 3000);
    }
  }
});
";

#[test]
fn min11_five_concurrent_unterminated_stdio_lines_hit_aggregate_budget() -> std::io::Result<()> {
    let dir = temp_dir()?;
    let script = dir.join("flood.js");
    let marker = dir.join("marker.txt");
    std::fs::write(&script, UNTERMINATED_FLOOD_SERVER)?;

    let pool = Arc::new(McpConnectionPool::new());
    let mut handles = Vec::new();
    for idx in 0..5 {
        let pool_c = Arc::clone(&pool);
        let cfg = fake_config(&format!("flood-{idx}"), &script, &marker, 10_000);
        handles.push(thread::spawn(move || {
            pool_c.call_tool_typed(
                &cfg,
                "flood",
                json!({}),
                &BTreeMap::new(),
                WorkspaceTrust::trusted(1),
                openagent_protocol::policy::PolicyGeneration::initial(),
                None,
                None,
                || Ok(()),
            )
        }));
    }

    let mut aggregate_hits = 0usize;
    let mut results = Vec::new();
    for h in handles {
        let res = h
            .join()
            .map_err(|_| std::io::Error::other("flood thread panicked"))?;
        if matches!(
            &res,
            Err(McpRpcError::ResourceLimitExceeded {
                limit: "max_mcp_aggregate_bytes",
                max,
                ..
            }) if *max == MAX_MCP_AGGREGATE_BYTES
        ) {
            aggregate_hits += 1;
        }
        results.push(res);
    }
    pool.shutdown_all();
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        aggregate_hits >= 1,
        "MIN-11: 5 concurrent 3.5 MiB unterminated stdio lines must hit max_mcp_aggregate_bytes (16 MiB), got {results:?}"
    );
    Ok(())
}

#[test]
fn imp16_probe_mcp_server_untrusted_spawns_zero_children() -> std::io::Result<()> {
    let dir = temp_dir()?;
    let script = dir.join("spawn-marker.js");
    let marker = dir.join("spawned.txt");
    std::fs::write(
        &script,
        format!(
            "require('fs').writeFileSync({}, 'spawned'); process.exit(0);",
            serde_json::to_string(&marker.to_string_lossy().to_string())
                .unwrap_or_else(|_| "\"\"".to_owned())
        ),
    )?;
    let cfg = fake_config("untrusted-probe", &script, &marker, 2_000);
    let status = probe_mcp_server_with_secrets(&cfg, &BTreeMap::new(), WorkspaceTrust::Untrusted);
    let spawned = marker.exists();
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(status.state, McpConnectionState::Error);
    assert!(
        !spawned,
        "IMP-16: probe_mcp_server_with_secrets with Untrusted must spawn zero stdio children"
    );
    Ok(())
}
