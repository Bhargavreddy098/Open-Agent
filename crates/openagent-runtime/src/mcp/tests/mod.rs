//! Tests for the MCP stdio/HTTP client, connection pool, and capability parsing.

mod capabilities;
mod hardening;
mod http;
mod r3_safety;
mod stdio;

use crate::store::new_id;
use openagent_protocol::{McpServerConfig, McpTransportKind, ToolApprovalDefault};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub(super) const FAKE_SERVER: &str = r"
const fs = require('fs');
const marker = process.argv[2];
let initCount = 0;
let buf = '';
function send(obj) { process.stdout.write(JSON.stringify(obj) + '\n'); }
function sendResult(id, text) {
  send({ jsonrpc: '2.0', id, result: { content: [{ type: 'text', text }] } });
}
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
      initCount += 1;
      send({ jsonrpc: '2.0', id: msg.id, result: { protocolVersion: '2025-03-26', capabilities: { tools: {} }, serverInfo: { name: 'fake-mcp', version: '1.0.0' } } });
    } else if (msg.method === 'notifications/initialized') {
      // no reply needed
    } else if (msg.method === 'tools/list') {
      send({ jsonrpc: '2.0', id: msg.id, result: { tools: [{ name: 'echo', description: 'Echo', inputSchema: { type: 'object', properties: {} } }] } });
    } else if (msg.method === 'tools/call') {
      const name = msg.params.name;
      const args = msg.params.arguments || {};
      if (name === 'crash_once') {
        if (!fs.existsSync(marker)) {
          fs.writeFileSync(marker, '1');
          process.exit(1);
        }
        sendResult(msg.id, 'pid=' + process.pid + ';init=' + initCount + ';recovered=1');
      } else if (name === 'die_after') {
        sendResult(msg.id, 'pid=' + process.pid + ';init=' + initCount + ';bye=1');
        setTimeout(() => process.exit(0), 10);
      } else if (name === 'hang') {
        // intentionally never reply
      } else if (name === 'sleep_echo') {
        setTimeout(() => sendResult(msg.id, 'slept=' + (args.ms || 0)), args.ms || 200);
      } else if (name === 'env_echo') {
        sendResult(msg.id, 'token=' + (process.env.TEST_SECRET || 'missing'));
      } else {
        sendResult(msg.id, 'pid=' + process.pid + ';init=' + initCount + ';arg=' + (args.value || ''));
      }
    }
  }
});
";

pub(super) const FAKE_FRAMED_SERVER: &str = r"
let buf = Buffer.alloc(0);
function send(obj) {
  const json = Buffer.from(JSON.stringify(obj), 'utf8');
  process.stdout.write(`Content-Length: ${json.length}\r\n\r\n`);
  process.stdout.write(json);
}
process.stdin.on('data', (chunk) => {
  buf = Buffer.concat([buf, chunk]);
  while (true) {
    const str = buf.toString('utf8');
    const sep = str.indexOf('\r\n\r\n');
    const nl = str.indexOf('\n');
    if (sep >= 0 && str.slice(0, sep).toLowerCase().includes('content-length:')) {
      const m = str.slice(0, sep).match(/content-length:\s*(\d+)/i);
      const len = Number(m[1]);
      if (buf.length < sep + 4 + len) break;
      const msg = JSON.parse(buf.slice(sep + 4, sep + 4 + len).toString('utf8'));
      buf = buf.slice(sep + 4 + len);
      handle(msg);
    } else if (nl >= 0) {
      const line = buf.slice(0, nl).toString('utf8').trim();
      buf = buf.slice(nl + 1);
      if (line) handle(JSON.parse(line));
    } else {
      break;
    }
  }
});
function handle(msg) {
  if (msg.method === 'initialize') {
    send({ jsonrpc: '2.0', id: msg.id, result: { protocolVersion: '2024-11-05', capabilities: { tools: {} }, serverInfo: { name: 'framed', version: '1.0' } } });
  } else if (msg.method === 'tools/list') {
    send({ jsonrpc: '2.0', id: msg.id, result: { tools: [{ name: 'ping', description: 'Ping', inputSchema: { type: 'object' } }] } });
  } else if (msg.method === 'tools/call') {
    send({ jsonrpc: '2.0', id: msg.id, result: { content: [{ type: 'text', text: 'pong-framed' }] } });
  }
}
";

pub(super) fn temp_dir() -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("openagent-mcp-test-{}", new_id("mcp")));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

pub(super) fn io_err(err: String) -> std::io::Error {
    std::io::Error::other(err)
}

pub(super) fn field(text: &str, key: &str) -> String {
    text.split(';')
        .find_map(|part| part.strip_prefix(key))
        .unwrap_or_default()
        .to_owned()
}

pub(super) fn fake_config(
    id: &str,
    script: &Path,
    marker: &Path,
    timeout_ms: u64,
) -> McpServerConfig {
    McpServerConfig {
        id: id.to_owned(),
        name: "Fake MCP".to_owned(),
        transport: McpTransportKind::Stdio,
        command: "node".to_owned(),
        args: vec![script.display().to_string(), marker.display().to_string()],
        env: BTreeMap::new(),
        headers: BTreeMap::new(),
        secret_env_refs: Vec::new(),
        url: String::new(),
        enabled: true,
        timeout_ms,
        plugin_id: None,
        default_policy: ToolApprovalDefault::Ask,
        cached_tools: Vec::new(),
    }
}
