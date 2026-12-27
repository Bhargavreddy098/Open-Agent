//! Stdio MCP child session management and JSON-RPC framing (line-delimited and
//! `Content-Length`).

use super::config::{
    config_fingerprint, effective_timeout, interpolate_env_template, resolve_secret_var,
};
use super::{McpCapabilities, PREFERRED_PROTOCOL_VERSION, parse_initialize_capabilities};
use crate::policy::baseline_host_env_allowlist;
use crate::process_service::{PipedProcess, ProcessRequest, ProcessService};
use openagent_protocol::McpServerConfig;
use openagent_protocol::policy::{
    EffectivePolicy, HostExecution, NetworkPolicy, PolicyGeneration, SandboxRequirement,
    WorkspaceRoot,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::process::{ChildStdin, ChildStdout};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub(super) enum McpRpcError {
    /// Failed before any request bytes were written to the child pipe (safe to respawn once).
    PreWriteTransport(String),
    /// Failed after request bytes were dispatched (never auto-retry; outcome is unknown).
    Transport(String),
    Timeout(String),
    Remote(String),
}

impl McpRpcError {
    pub(super) fn is_retryable(&self) -> bool {
        matches!(self, Self::PreWriteTransport(_))
    }

    pub(super) fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout(_))
    }

    pub(super) fn is_transport(&self) -> bool {
        matches!(self, Self::Transport(_))
    }

    pub(super) fn message(self) -> String {
        match self {
            Self::PreWriteTransport(msg)
            | Self::Transport(msg)
            | Self::Timeout(msg)
            | Self::Remote(msg) => msg,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FramingMode {
    LineDelimited,
    ContentLength,
}

pub(super) struct McpStdioSession {
    pub(super) fingerprint: String,
    child: PipedProcess,
    stdin: ChildStdin,
    rx: Receiver<Result<Value, String>>,
    framing: FramingMode,
    pub(super) protocol_version: String,
    pub(super) capabilities: McpCapabilities,
    pub(super) next_id: u64,
}

impl McpStdioSession {
    pub(super) fn spawn(
        config: &McpServerConfig,
        secrets: &BTreeMap<String, String>,
    ) -> Result<Self, String> {
        let (child, stdin, stdout) = spawn_stdio(config, secrets)?;
        let (tx, rx) = mpsc::channel();
        let framing_cell = Arc::new(Mutex::new(FramingMode::LineDelimited));
        let framing_reader = Arc::clone(&framing_cell);

        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                match read_next_message(&mut reader) {
                    Ok(Some((msg, detected))) => {
                        if let Ok(mut guard) = framing_reader.lock() {
                            *guard = detected;
                        }
                        if tx.send(Ok(msg)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => {
                        let _ =
                            tx.send(Err("MCP server closed stdout before replying.".to_owned()));
                        break;
                    }
                    Err(err) => {
                        let _ = tx.send(Err(err));
                        break;
                    }
                }
            }
        });

        let timeout = effective_timeout(config.timeout_ms);
        let init_timeout = timeout.max(Duration::from_secs(5));
        let mut session = Self {
            fingerprint: config_fingerprint(config, secrets),
            child,
            stdin,
            rx,
            framing: FramingMode::LineDelimited,
            protocol_version: PREFERRED_PROTOCOL_VERSION.to_owned(),
            capabilities: McpCapabilities::default(),
            next_id: 1,
        };
        let init_payload = session.initialize(init_timeout)?;
        if let Some(result) = init_payload.get("result") {
            session.capabilities = parse_initialize_capabilities(result);
            if let Some(proto) = result
                .get("protocolVersion")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                proto.clone_into(&mut session.protocol_version);
            }
        }
        if let Ok(guard) = framing_cell.lock() {
            session.framing = *guard;
        }
        Ok(session)
    }

    fn initialize(&mut self, timeout: Duration) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let payload = self
            .roundtrip(
                id,
                "initialize",
                &json!({
                    "protocolVersion": PREFERRED_PROTOCOL_VERSION,
                    "capabilities": {},
                    "clientInfo": { "name": "openagent", "version": "2.0.0" }
                }),
                timeout,
            )
            .map_err(McpRpcError::message)?;
        write_message(
            &mut self.stdin,
            &json!({
                "jsonrpc": "2.0",
                "method": "notifications/initialized",
                "params": {}
            }),
            self.framing,
        )
        .map_err(McpRpcError::message)?;
        Ok(payload)
    }

    pub(super) fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub(super) fn roundtrip(
        &mut self,
        id: u64,
        method: &str,
        params: &Value,
        timeout: Duration,
    ) -> Result<Value, McpRpcError> {
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        write_message(&mut self.stdin, &req, self.framing).map_err(|err| match err {
            McpRpcError::Transport(msg) | McpRpcError::PreWriteTransport(msg) => {
                McpRpcError::PreWriteTransport(msg)
            }
            other => other,
        })?;
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(McpRpcError::Timeout(format!(
                    "MCP timed out waiting for response to `{method}` after {} ms.",
                    timeout.as_millis()
                )));
            }
            match self.rx.recv_timeout(remaining) {
                Ok(Ok(val)) => {
                    if val.get("id").and_then(Value::as_u64) == Some(id) {
                        if let Some(err) = val.get("error") {
                            return Err(McpRpcError::Remote(format!("MCP error: {err}")));
                        }
                        return Ok(val);
                    }
                }
                Ok(Err(err)) => return Err(McpRpcError::Transport(err)),
                Err(RecvTimeoutError::Timeout) => {
                    return Err(McpRpcError::Timeout(format!(
                        "MCP timed out waiting for response to `{method}` after {} ms.",
                        timeout.as_millis()
                    )));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(McpRpcError::Transport(
                        "MCP server stdout reader disconnected.".to_owned(),
                    ));
                }
            }
        }
    }

    pub(super) fn call_tool(
        &mut self,
        tool_name: &str,
        arguments: &Value,
        timeout: Duration,
    ) -> Result<Value, McpRpcError> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.roundtrip(
            id,
            "tools/call",
            &json!({
                "name": tool_name,
                "arguments": arguments,
            }),
            timeout,
        )
    }

    pub(super) fn shutdown(&mut self) {
        self.child.kill_tree();
        let _ = self.child.wait();
    }
}

impl Drop for McpStdioSession {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn spawn_stdio(
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
) -> Result<(PipedProcess, ChildStdin, ChildStdout), String> {
    let cwd = std::env::current_dir()
        .map_err(|e| format!("Failed to determine working directory for MCP server: {e}"))?;
    let root = WorkspaceRoot::new(&cwd)
        .map_err(|e| format!("Invalid working directory for MCP server: {e}"))?;
    let mut extra_env = BTreeMap::new();
    for (k, v) in &config.env {
        extra_env.insert(k.clone(), interpolate_env_template(v, config, secrets));
    }
    for env_var in &config.secret_env_refs {
        if let Some(val) = resolve_secret_var(config, secrets, env_var) {
            extra_env.insert(env_var.trim().to_owned(), val);
        }
    }
    let policy = EffectivePolicy {
        generation: PolicyGeneration::initial(),
        fs_read_roots: vec![root],
        fs_write_roots: Vec::new(),
        network: NetworkPolicy::Deny,
        env: baseline_host_env_allowlist(),
        host_execution: HostExecution::Allowed,
        sandbox_required: SandboxRequirement::NotRequired,
    };
    let request = ProcessRequest {
        program: config.command.trim().to_owned(),
        args: config.args.clone(),
        cwd,
        timeout: effective_timeout(config.timeout_ms),
        output_cap_bytes: 0,
        extra_env,
    };
    let service = ProcessService::new();
    let mut child = service
        .spawn_piped(&request, &policy)
        .map_err(|e| format!("Failed to spawn `{}`: {e}", config.command))?;
    let stdin = child
        .take_stdin()
        .ok_or_else(|| "MCP child stdin unavailable".to_owned())?;
    let stdout = child
        .take_stdout()
        .ok_or_else(|| "MCP child stdout unavailable".to_owned())?;
    if let Some(mut stderr) = child.take_stderr() {
        thread::spawn(move || {
            let _ = std::io::copy(&mut stderr, &mut std::io::sink());
        });
    }
    Ok((child, stdin, stdout))
}

fn write_message(
    stdin: &mut ChildStdin,
    msg: &Value,
    framing: FramingMode,
) -> Result<(), McpRpcError> {
    let json = serde_json::to_string(msg)
        .map_err(|e| McpRpcError::Transport(format!("MCP serialize error: {e}")))?;
    match framing {
        FramingMode::ContentLength => {
            write!(stdin, "Content-Length: {}\r\n\r\n{json}", json.len())
                .map_err(|e| McpRpcError::Transport(format!("MCP write error: {e}")))?;
        }
        FramingMode::LineDelimited => {
            writeln!(stdin, "{json}")
                .map_err(|e| McpRpcError::Transport(format!("MCP write error: {e}")))?;
        }
    }
    stdin
        .flush()
        .map_err(|e| McpRpcError::Transport(format!("MCP flush error: {e}")))
}

fn read_next_message(
    reader: &mut BufReader<ChildStdout>,
) -> Result<Option<(Value, FramingMode)>, String> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("MCP read error: {e}"))?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix("Content-Length:")
            .or_else(|| trimmed.strip_prefix("content-length:"))
        {
            let len: usize = rest
                .trim()
                .parse()
                .map_err(|e| format!("Invalid Content-Length header: {e}"))?;
            // Drain remaining headers until blank line.
            loop {
                line.clear();
                let h = reader
                    .read_line(&mut line)
                    .map_err(|e| format!("MCP header read error: {e}"))?;
                if h == 0 {
                    return Ok(None);
                }
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut body = vec![0u8; len];
            reader
                .read_exact(&mut body)
                .map_err(|e| format!("MCP framed body read error: {e}"))?;
            let val = serde_json::from_slice::<Value>(&body)
                .map_err(|e| format!("Invalid framed JSON-RPC payload: {e}"))?;
            return Ok(Some((val, FramingMode::ContentLength)));
        }
        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
            return Ok(Some((val, FramingMode::LineDelimited)));
        }
    }
}
