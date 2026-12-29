use super::super::{
    DEFAULT_MAX_IN_FLIGHT, McpCapabilities, McpConnectionPool, effective_max_in_flight,
    parse_initialize_capabilities, probe_mcp_server,
};
use super::{fake_config, io_err, temp_dir};
use openagent_protocol::McpConnectionState;
use serde_json::json;

#[test]
fn initialize_missing_tools_capability_advertises_no_tools() -> std::io::Result<()> {
    let dir = temp_dir()?;
    let script = dir.join("no_tools_mcp.js");
    let marker = dir.join("tools_list_called.marker");
    let server_js = r"
const fs = require('fs');
const marker = process.argv[2];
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
        result: {
          protocolVersion: '2025-03-26',
          capabilities: {},
          serverInfo: { name: 'no-tools', version: '1.0.0' }
        }
      });
    } else if (msg.method === 'tools/list') {
      fs.writeFileSync(marker, 'called');
      send({
        jsonrpc: '2.0',
        id: msg.id,
        result: { tools: [{ name: 'should_not_appear', description: 'Nope', inputSchema: { type: 'object' } }] }
      });
    }
  }
});
";
    std::fs::write(&script, server_js)?;
    let cfg = fake_config("no-tools-mcp", &script, &marker, 5_000);

    let status = probe_mcp_server(&cfg, openagent_protocol::policy::WorkspaceTrust::trusted(0));
    assert_eq!(status.state, McpConnectionState::Connected);
    assert_eq!(status.protocol_version.as_deref(), Some("2025-03-26"));
    assert_eq!(status.tools, [] as [openagent_protocol::McpToolInfo; 0]);
    assert!(status.error.is_none());
    assert!(
        !marker.exists(),
        "tools/list must not be called when tools capability is absent"
    );

    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn initialize_with_tools_and_list_changed_parses_capabilities() -> std::io::Result<()> {
    assert_eq!(
        parse_initialize_capabilities(&json!({})),
        McpCapabilities::default()
    );
    assert_eq!(
        parse_initialize_capabilities(&json!({ "capabilities": null })),
        McpCapabilities::default()
    );
    assert_eq!(
        parse_initialize_capabilities(&json!({ "capabilities": [] })),
        McpCapabilities::default()
    );
    assert_eq!(
        parse_initialize_capabilities(&json!({ "capabilities": { "tools": true } })),
        McpCapabilities::default()
    );
    assert_eq!(
        parse_initialize_capabilities(&json!({
            "capabilities": {
                "tools": { "listChanged": false },
                "resources": null,
                "prompts": false
            }
        })),
        McpCapabilities {
            tools: true,
            tools_list_changed: false,
            resources: false,
            prompts: false,
        }
    );
    assert_eq!(
        parse_initialize_capabilities(&json!({
            "capabilities": {
                "tools": { "listChanged": true },
                "resources": {},
                "prompts": {}
            }
        })),
        McpCapabilities {
            tools: true,
            tools_list_changed: true,
            resources: true,
            prompts: true,
        }
    );

    let dir = temp_dir()?;
    let script = dir.join("caps_mcp.js");
    let marker = dir.join("caps.marker");
    let server_js = r"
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
        result: {
          protocolVersion: '2025-03-26',
          capabilities: { tools: { listChanged: true }, resources: {}, prompts: {} },
          serverInfo: { name: 'caps-mcp', version: '1.0.0' }
        }
      });
    } else if (msg.method === 'tools/list') {
      send({
        jsonrpc: '2.0',
        id: msg.id,
        result: { tools: [{ name: 'echo', description: 'Echo', inputSchema: { type: 'object' } }] }
      });
    } else if (msg.method === 'tools/call') {
      send({
        jsonrpc: '2.0',
        id: msg.id,
        result: { content: [{ type: 'text', text: 'ok' }] }
      });
    }
  }
});
";
    std::fs::write(&script, server_js)?;
    let cfg = fake_config("caps-mcp", &script, &marker, 5_000);

    let status = probe_mcp_server(&cfg, openagent_protocol::policy::WorkspaceTrust::trusted(0));
    assert_eq!(status.state, McpConnectionState::Connected);
    assert_eq!(status.tools.len(), 1);
    assert!(status.error.is_none());

    let pool = McpConnectionPool::new();
    let (out, _) = pool.call_tool(&cfg, "echo", json!({})).map_err(io_err)?;
    assert_eq!(out, "ok");
    assert_eq!(
        pool.session_capabilities("caps-mcp"),
        Some(McpCapabilities {
            tools: true,
            tools_list_changed: true,
            resources: true,
            prompts: true,
        })
    );

    pool.shutdown_all();
    let _ = std::fs::remove_dir_all(dir);
    Ok(())
}

#[test]
fn effective_max_in_flight_defaults_to_one_and_honors_explicit_opt_in() {
    assert_eq!(DEFAULT_MAX_IN_FLIGHT, 1);
    assert_eq!(effective_max_in_flight(None), 1);
    assert_eq!(effective_max_in_flight(Some(0)), 1);
    assert_eq!(effective_max_in_flight(Some(1)), 1);
    assert_eq!(effective_max_in_flight(Some(4)), 4);

    let pool = McpConnectionPool::new();
    assert_eq!(pool.max_in_flight_for("uninitialized-server"), 1);
}
