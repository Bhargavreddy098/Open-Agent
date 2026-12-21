//! Lightweight stdio JSON-RPC client for Model Context Protocol (MCP) servers.

use openagent_protocol::{
    McpConnectionState, McpServerConfig, McpServerStatus, McpToolInfo, McpTransportKind,
};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fmt;
use std::io::{BufRead as _, BufReader, Write as _};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Instant;

/// Performs an MCP `initialize` + `tools/list` handshake against a configured server.
pub fn probe_mcp_server(config: &McpServerConfig) -> McpServerStatus {
    if !config.enabled {
        return McpServerStatus {
            id: config.id.clone(),
            name: config.name.clone(),
            status: "Disabled".to_owned(),
            state: McpConnectionState::Disconnected,
            latency_ms: None,
            server_version: None,
            tools: Vec::new(),
            error: None,
        };
    }

    match config.transport {
        McpTransportKind::Stdio => probe_stdio_server(config),
        McpTransportKind::Http | _ => McpServerStatus {
            id: config.id.clone(),
            name: config.name.clone(),
            status: "HTTP configured".to_owned(),
            state: McpConnectionState::Disconnected,
            latency_ms: None,
            server_version: None,
            tools: Vec::new(),
            error: if config.url.trim().is_empty() {
                Some("Missing HTTP endpoint URL.".to_owned())
            } else {
                Some("Streamable HTTP handshake requires live server probe.".to_owned())
            },
        },
    }
}

enum McpRpcError {
    Transport(String),
    Remote(String),
}

impl McpRpcError {
    fn is_transport(&self) -> bool {
        matches!(self, Self::Transport(_))
    }

    fn message(self) -> String {
        match self {
            Self::Transport(msg) | Self::Remote(msg) => msg,
        }
    }
}

struct McpStdioSession {
    fingerprint: String,
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl McpStdioSession {
    fn spawn(config: &McpServerConfig) -> Result<Self, String> {
        let (child, stdin, stdout) = spawn_stdio(config)?;
        let mut session = Self {
            fingerprint: config_fingerprint(config),
            child,
            stdin,
            stdout,
            next_id: 1,
        };
        session.initialize()?;
        Ok(session)
    }

    fn initialize(&mut self) -> Result<(), String> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        json_rpc_roundtrip(
            &mut self.stdin,
            &mut self.stdout,
            id,
            "initialize",
            json!({
                "protocolVersion": "2024-11-05",
                "capabilities": {},
                "clientInfo": { "name": "openagent", "version": "2.0.0" }
            }),
        )
        .map_err(McpRpcError::message)?;
        write_notification(&mut self.stdin, "notifications/initialized", json!({}))
            .map_err(McpRpcError::message)
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn call_tool(&mut self, tool_name: &str, arguments: &Value) -> Result<Value, McpRpcError> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        json_rpc_roundtrip(
            &mut self.stdin,
            &mut self.stdout,
            id,
            "tools/call",
            json!({
                "name": tool_name,
                "arguments": arguments,
            }),
        )
    }

    fn shutdown(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for McpStdioSession {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Thread-safe pool of persistent stdio MCP server sessions keyed by server id.
pub struct McpConnectionPool {
    sessions: Mutex<HashMap<String, McpStdioSession>>,
}

impl Default for McpConnectionPool {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for McpConnectionPool {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpConnectionPool").finish_non_exhaustive()
    }
}

impl McpConnectionPool {
    /// Creates an empty connection pool.
    pub fn new() -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
        }
    }

    fn lock_sessions(&self) -> MutexGuard<'_, HashMap<String, McpStdioSession>> {
        match self.sessions.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// Calls one tool on a persistent session, respawning once on transport failure.
    pub fn call_tool(
        &self,
        config: &McpServerConfig,
        tool_name: &str,
        arguments: Value,
    ) -> Result<(String, u64), String> {
        if !matches!(config.transport, McpTransportKind::Stdio) {
            return Err("Only stdio MCP tool invocation is currently supported.".to_owned());
        }
        if !config.enabled {
            return Err(format!("MCP server `{}` is disabled.", config.name));
        }
        let start = Instant::now();
        let key = session_key(config);
        let fingerprint = config_fingerprint(config);
        let mut sessions = self.lock_sessions();

        if let Some(existing) = sessions.get_mut(&key)
            && (existing.fingerprint != fingerprint || !existing.is_alive())
        {
            sessions.remove(&key);
        }
        if !sessions.contains_key(&key) {
            let session = McpStdioSession::spawn(config)?;
            sessions.insert(key.clone(), session);
        }

        let first = match sessions.get_mut(&key) {
            Some(session) => session.call_tool(tool_name, &arguments),
            None => return Err("MCP session unavailable after spawn.".to_owned()),
        };
        let response = match first {
            Ok(payload) => Ok(payload),
            Err(err) if err.is_transport() => {
                sessions.remove(&key);
                let mut session = McpStdioSession::spawn(config)?;
                let retried = session.call_tool(tool_name, &arguments);
                sessions.insert(key, session);
                retried.map_err(McpRpcError::message)
            }
            Err(err) => Err(err.message()),
        };
        drop(arguments);
        let elapsed = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let payload = response?;
        Ok((extract_tool_result_text(&payload), elapsed))
    }

    /// Closes and removes one pooled server session.
    pub fn shutdown_server(&self, server_id: &str) {
        let mut sessions = self.lock_sessions();
        sessions.remove(server_id);
    }

    /// Terminates every pooled child process.
    pub fn shutdown_all(&self) {
        let mut sessions = self.lock_sessions();
        sessions.clear();
    }
}

impl Drop for McpConnectionPool {
    fn drop(&mut self) {
        self.shutdown_all();
    }
}

static DEFAULT_MCP_POOL: OnceLock<McpConnectionPool> = OnceLock::new();

fn default_pool() -> &'static McpConnectionPool {
    DEFAULT_MCP_POOL.get_or_init(McpConnectionPool::new)
}

/// Calls a single tool through the process-wide fallback stdio pool.
pub fn call_mcp_tool(
    config: &McpServerConfig,
    tool_name: &str,
    arguments: Value,
) -> Result<(String, u64), String> {
    default_pool().call_tool(config, tool_name, arguments)
}

/// Shuts down every session held by the process-wide fallback pool.
pub fn shutdown_default_mcp_pool() {
    if let Some(pool) = DEFAULT_MCP_POOL.get() {
        pool.shutdown_all();
    }
}

fn session_key(config: &McpServerConfig) -> String {
    let id = config.id.trim();
    if id.is_empty() {
        format!("{}|{}", config.command.trim(), config.args.join("\u{1f}"))
    } else {
        id.to_owned()
    }
}

fn config_fingerprint(config: &McpServerConfig) -> String {
    format!(
        "{}|{}|{}|{:?}",
        config.command.trim(),
        config.args.join("\u{1f}"),
        config.url.trim(),
        config.env
    )
}

fn probe_stdio_server(config: &McpServerConfig) -> McpServerStatus {
    if config.command.trim().is_empty() {
        return McpServerStatus {
            id: config.id.clone(),
            name: config.name.clone(),
            status: "Missing command".to_owned(),
            state: McpConnectionState::Error,
            latency_ms: None,
            server_version: None,
            tools: Vec::new(),
            error: Some("Configure an executable command for this stdio MCP server.".to_owned()),
        };
    }

    let start = Instant::now();
    let (mut child, mut stdin, mut stdout) = match spawn_stdio(config) {
        Ok(triple) => triple,
        Err(err) => {
            return McpServerStatus {
                id: config.id.clone(),
                name: config.name.clone(),
                status: "Launch failed".to_owned(),
                state: McpConnectionState::Error,
                latency_ms: None,
                server_version: None,
                tools: Vec::new(),
                error: Some(err),
            };
        }
    };

    let init_res = json_rpc_roundtrip(
        &mut stdin,
        &mut stdout,
        1,
        "initialize",
        json!({
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": { "name": "openagent", "version": "2.0.0" }
        }),
    );

    let init_payload = match init_res {
        Ok(val) => val,
        Err(err) => {
            let _ = child.kill();
            let _ = child.wait();
            return McpServerStatus {
                id: config.id.clone(),
                name: config.name.clone(),
                status: "Handshake failed".to_owned(),
                state: McpConnectionState::Error,
                latency_ms: Some(u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX)),
                server_version: None,
                tools: Vec::new(),
                error: Some(err.message()),
            };
        }
    };

    let server_version = init_payload
        .get("result")
        .and_then(|r| r.get("serverInfo"))
        .and_then(|info| info.get("version"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    let _ = write_notification(&mut stdin, "notifications/initialized", json!({}));

    let tools_res = json_rpc_roundtrip(&mut stdin, &mut stdout, 2, "tools/list", json!({}));
    let _ = child.kill();
    let _ = child.wait();
    let latency_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);

    let tools = match tools_res {
        Ok(val) => parse_tools_list(&val),
        Err(err) => {
            return McpServerStatus {
                id: config.id.clone(),
                name: config.name.clone(),
                status: "Connected (no tools)".to_owned(),
                state: McpConnectionState::Connected,
                latency_ms: Some(latency_ms),
                server_version,
                tools: Vec::new(),
                error: Some(err.message()),
            };
        }
    };

    McpServerStatus {
        id: config.id.clone(),
        name: config.name.clone(),
        status: format!("{} tool(s)", tools.len()),
        state: McpConnectionState::Connected,
        latency_ms: Some(latency_ms),
        server_version,
        tools,
        error: None,
    }
}

fn spawn_stdio(config: &McpServerConfig) -> Result<(Child, ChildStdin, BufReader<ChildStdout>), String> {
    let mut cmd = Command::new(config.command.trim());
    cmd.args(&config.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (k, v) in &config.env {
        cmd.env(k, v);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn `{}`: {e}", config.command))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "MCP child stdin unavailable".to_owned())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "MCP child stdout unavailable".to_owned())?;
    Ok((child, stdin, BufReader::new(stdout)))
}

fn write_notification(
    stdin: &mut ChildStdin,
    method: &str,
    params: Value,
) -> Result<(), McpRpcError> {
    let msg = json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params,
    });
    writeln!(stdin, "{msg}")
        .map_err(|e| McpRpcError::Transport(format!("MCP stdin write failed: {e}")))?;
    stdin
        .flush()
        .map_err(|e| McpRpcError::Transport(format!("MCP stdin flush failed: {e}")))
}

fn json_rpc_roundtrip(
    stdin: &mut ChildStdin,
    stdout: &mut BufReader<ChildStdout>,
    id: u64,
    method: &str,
    params: Value,
) -> Result<Value, McpRpcError> {
    let req = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    writeln!(stdin, "{req}")
        .map_err(|e| McpRpcError::Transport(format!("MCP write error: {e}")))?;
    stdin
        .flush()
        .map_err(|e| McpRpcError::Transport(format!("MCP flush error: {e}")))?;

    let mut line = String::new();
    for _ in 0..32 {
        line.clear();
        let read = stdout
            .read_line(&mut line)
            .map_err(|e| McpRpcError::Transport(format!("MCP read error: {e}")))?;
        if read == 0 {
            return Err(McpRpcError::Transport(
                "MCP server closed stdout before replying.".to_owned(),
            ));
        }
        let Ok(val) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if val.get("id").and_then(Value::as_u64) == Some(id) {
            if let Some(err) = val.get("error") {
                return Err(McpRpcError::Remote(format!("MCP error: {err}")));
            }
            return Ok(val);
        }
    }
    Err(McpRpcError::Transport(format!(
        "MCP timed out waiting for response to `{method}`."
    )))
}

fn parse_tools_list(payload: &Value) -> Vec<McpToolInfo> {
    let Some(items) = payload
        .get("result")
        .and_then(|r| r.get("tools"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|item| {
            let name = item.get("name").and_then(Value::as_str)?.to_owned();
            let description = item
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let input_schema = item.get("inputSchema").cloned().unwrap_or(Value::Null);
            Some(McpToolInfo {
                name,
                description,
                input_schema,
            })
        })
        .collect()
}

fn extract_tool_result_text(payload: &Value) -> String {
    if let Some(content) = payload
        .get("result")
        .and_then(|r| r.get("content"))
        .and_then(Value::as_array)
    {
        let parts: Vec<String> = content
            .iter()
            .filter_map(|item| {
                item.get("text")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .collect();
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    payload
        .get("result")
        .map_or_else(|| "(empty result)".to_owned(), |v| v.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::new_id;
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    const FAKE_SERVER: &str = r"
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
      send({ jsonrpc: '2.0', id: msg.id, result: { protocolVersion: '2024-11-05', capabilities: { tools: {} }, serverInfo: { name: 'fake-mcp', version: '1.0.0' } } });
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
      } else {
        sendResult(msg.id, 'pid=' + process.pid + ';init=' + initCount + ';arg=' + (args.value || ''));
      }
    }
  }
});
";

    fn temp_dir() -> std::io::Result<PathBuf> {
        let dir = std::env::temp_dir().join(format!("openagent-mcp-test-{}", new_id("mcp")));
        std::fs::create_dir_all(&dir)?;
        Ok(dir)
    }

    fn io_err(err: String) -> std::io::Error {
        std::io::Error::other(err)
    }

    fn field(text: &str, key: &str) -> String {
        text.split(';')
            .find_map(|part| part.strip_prefix(key))
            .unwrap_or_default()
            .to_owned()
    }

    fn fake_config(script: &Path, marker: &Path) -> McpServerConfig {
        McpServerConfig {
            id: "test-mcp".to_owned(),
            name: "Fake MCP".to_owned(),
            transport: McpTransportKind::Stdio,
            command: "node".to_owned(),
            args: vec![
                script.display().to_string(),
                marker.display().to_string(),
            ],
            env: BTreeMap::new(),
            url: String::new(),
            enabled: true,
            timeout_ms: 5_000,
        }
    }

    #[test]
    fn pool_reuses_session_and_recovers_after_child_exit() -> std::io::Result<()> {
        let dir = temp_dir()?;
        let script = dir.join("fake_mcp.js");
        let marker = dir.join("crash.marker");
        std::fs::write(&script, FAKE_SERVER)?;
        let config = fake_config(&script, &marker);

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

        let (crash, _) = pool
            .call_tool(&config, "crash_once", json!({}))
            .map_err(io_err)?;
        assert_eq!(field(&crash, "recovered="), "1");
        assert_eq!(field(&crash, "init="), "1");
        assert_ne!(field(&crash, "pid="), field(&first, "pid="));

        let (after_crash, _) = pool
            .call_tool(&config, "echo", json!({ "value": "c" }))
            .map_err(io_err)?;
        assert_eq!(field(&after_crash, "pid="), field(&crash, "pid="));

        let (bye, _) = pool
            .call_tool(&config, "die_after", json!({}))
            .map_err(io_err)?;
        assert_eq!(field(&bye, "bye="), "1");
        std::thread::sleep(std::time::Duration::from_millis(100));
        let (new_echo, _) = pool
            .call_tool(&config, "echo", json!({ "value": "d" }))
            .map_err(io_err)?;
        assert_eq!(field(&new_echo, "init="), "1");
        assert_ne!(field(&new_echo, "pid="), field(&after_crash, "pid="));

        let status = probe_mcp_server(&config);
        assert_eq!(status.state, McpConnectionState::Connected);
        assert_eq!(status.tools.len(), 1);

        pool.shutdown_all();
        drop(pool);
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }
}
