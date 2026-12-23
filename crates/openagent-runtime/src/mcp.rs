//! Stdio and Streamable HTTP JSON-RPC 2.0 client for Model Context Protocol (MCP) servers.

use crate::policy::baseline_host_env_allowlist;
use crate::process_service::{PipedProcess, ProcessRequest, ProcessService};
use crate::secrets::{redact_with_values, scoped_secret_key};
use openagent_protocol::policy::{
    EffectivePolicy, HostExecution, NetworkPolicy, PolicyGeneration, SandboxRequirement,
    WorkspaceRoot,
};
use openagent_protocol::{
    McpConnectionState, McpServerConfig, McpServerStatus, McpToolInfo, McpTransportKind,
};
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::process::{ChildStdin, ChildStdout};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

const PREFERRED_PROTOCOL_VERSION: &str = "2025-03-26";
const DEFAULT_TIMEOUT_MS: u64 = 15_000;
const MIN_TIMEOUT_MS: u64 = 50;
const MAX_TIMEOUT_MS: u64 = 300_000;

/// Default maximum number of concurrent in-flight MCP requests per server.
///
/// Concurrency is always serialized per server unless an explicit opt-in override
/// is provided; it is never inferred from the transport type.
pub const DEFAULT_MAX_IN_FLIGHT: usize = 1;

/// Returns the effective per-server in-flight request cap.
///
/// Defaults to [`DEFAULT_MAX_IN_FLIGHT`] (`1`) and clamps explicit overrides
/// to at least `1`.
#[must_use]
pub fn effective_max_in_flight(explicit_override: Option<usize>) -> usize {
    explicit_override.unwrap_or(DEFAULT_MAX_IN_FLIGHT).max(1)
}

/// Capabilities advertised by an MCP server in its `initialize` response.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct McpCapabilities {
    /// Whether the server advertised a `tools` capability object.
    pub tools: bool,
    /// Whether the server advertised `tools.listChanged: true`.
    pub tools_list_changed: bool,
    /// Whether the server advertised a `resources` capability object.
    pub resources: bool,
    /// Whether the server advertised a `prompts` capability object.
    pub prompts: bool,
}

/// Parses `result.capabilities` strictly from an MCP `initialize` result payload.
#[must_use]
pub fn parse_initialize_capabilities(result: &Value) -> McpCapabilities {
    let Some(capabilities) = result.get("capabilities") else {
        return McpCapabilities::default();
    };
    McpCapabilities {
        tools: capabilities.get("tools").is_some_and(Value::is_object),
        tools_list_changed: capabilities
            .pointer("/tools/listChanged")
            .and_then(Value::as_bool)
            == Some(true),
        resources: capabilities.get("resources").is_some_and(Value::is_object),
        prompts: capabilities.get("prompts").is_some_and(Value::is_object),
    }
}

/// Performs an MCP `initialize` + `tools/list` handshake without external vault secrets.
pub fn probe_mcp_server(config: &McpServerConfig) -> McpServerStatus {
    let empty = BTreeMap::new();
    probe_mcp_server_with_secrets(config, &empty)
}

/// Performs an MCP `initialize` + `tools/list` handshake using a secret vault snapshot.
pub fn probe_mcp_server_with_secrets(
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
) -> McpServerStatus {
    if !config.enabled {
        return status_disconnected(config, "Disabled", None);
    }

    match config.transport {
        McpTransportKind::Stdio => probe_stdio_server(config, secrets),
        McpTransportKind::Http | _ => probe_http_server(config, secrets),
    }
}

fn status_disconnected(
    config: &McpServerConfig,
    status: &str,
    error: Option<String>,
) -> McpServerStatus {
    McpServerStatus {
        id: config.id.clone(),
        name: config.name.clone(),
        status: status.to_owned(),
        state: McpConnectionState::Disconnected,
        latency_ms: None,
        server_version: None,
        protocol_version: None,
        plugin_id: config.plugin_id.clone(),
        tools: Vec::new(),
        error,
    }
}

fn status_error(
    config: &McpServerConfig,
    status: &str,
    latency_ms: Option<u64>,
    error: &str,
    secret_values: &[String],
) -> McpServerStatus {
    let refs: Vec<&str> = secret_values.iter().map(String::as_str).collect();
    McpServerStatus {
        id: config.id.clone(),
        name: config.name.clone(),
        status: status.to_owned(),
        state: McpConnectionState::Error,
        latency_ms,
        server_version: None,
        protocol_version: None,
        plugin_id: config.plugin_id.clone(),
        tools: Vec::new(),
        error: Some(redact_with_values(error, &refs)),
    }
}

enum McpRpcError {
    /// Failed before any request bytes were written to the child pipe (safe to respawn once).
    PreWriteTransport(String),
    /// Failed after request bytes were dispatched (never auto-retry; outcome is unknown).
    Transport(String),
    Timeout(String),
    Remote(String),
}

impl McpRpcError {
    fn is_retryable(&self) -> bool {
        matches!(self, Self::PreWriteTransport(_))
    }

    fn is_timeout(&self) -> bool {
        matches!(self, Self::Timeout(_))
    }

    fn is_transport(&self) -> bool {
        matches!(self, Self::Transport(_))
    }

    fn message(self) -> String {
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

struct McpStdioSession {
    fingerprint: String,
    child: PipedProcess,
    stdin: ChildStdin,
    rx: Receiver<Result<Value, String>>,
    framing: FramingMode,
    protocol_version: String,
    capabilities: McpCapabilities,
    next_id: u64,
}

impl McpStdioSession {
    fn spawn(config: &McpServerConfig, secrets: &BTreeMap<String, String>) -> Result<Self, String> {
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

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    fn roundtrip(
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

    fn call_tool(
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

    fn shutdown(&mut self) {
        self.child.kill_tree();
        let _ = self.child.wait();
    }
}

impl Drop for McpStdioSession {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Per-server pooled session slot serialized by a single mutex.
///
/// Tracks `max_in_flight` explicitly and defaults to [`DEFAULT_MAX_IN_FLIGHT`]
/// (`1`); concurrency is never inferred from transport type.
struct ServerSlot {
    stdio: Option<McpStdioSession>,
    http_session_id: Option<String>,
    http_fingerprint: Option<String>,
    http_capabilities: Option<McpCapabilities>,
    max_in_flight: usize,
}

impl Default for ServerSlot {
    fn default() -> Self {
        Self {
            stdio: None,
            http_session_id: None,
            http_fingerprint: None,
            http_capabilities: None,
            max_in_flight: effective_max_in_flight(None),
        }
    }
}

/// Thread-safe pool of persistent MCP sessions with per-server locking.
pub struct McpConnectionPool {
    slots: Mutex<HashMap<String, Arc<Mutex<ServerSlot>>>>,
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
            slots: Mutex::new(HashMap::new()),
        }
    }

    fn lock_slots(&self) -> MutexGuard<'_, HashMap<String, Arc<Mutex<ServerSlot>>>> {
        match self.slots.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn slot_for(&self, key: &str) -> Arc<Mutex<ServerSlot>> {
        let mut slots = self.lock_slots();
        Arc::clone(
            slots
                .entry(key.to_owned())
                .or_insert_with(|| Arc::new(Mutex::new(ServerSlot::default()))),
        )
    }

    /// Calls one tool on a persistent session without external vault secrets.
    pub fn call_tool(
        &self,
        config: &McpServerConfig,
        tool_name: &str,
        arguments: Value,
    ) -> Result<(String, u64), String> {
        let empty = BTreeMap::new();
        self.call_tool_with_secrets(config, tool_name, arguments, &empty)
    }

    /// Calls one tool on a persistent stdio or Streamable HTTP session using a secret snapshot.
    pub fn call_tool_with_secrets(
        &self,
        config: &McpServerConfig,
        tool_name: &str,
        arguments: Value,
        secrets: &BTreeMap<String, String>,
    ) -> Result<(String, u64), String> {
        if !config.enabled {
            return Err(format!("MCP server `{}` is disabled.", config.name));
        }
        let secret_values = collect_secret_values(config, secrets);
        let redact_err = |msg: String| {
            let refs: Vec<&str> = secret_values.iter().map(String::as_str).collect();
            redact_with_values(&msg, &refs)
        };

        let start = Instant::now();
        let key = session_key(config);
        let slot_arc = self.slot_for(&key);
        let mut slot = match slot_arc.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };

        let response = match config.transport {
            McpTransportKind::Stdio => {
                call_stdio_slot(&mut slot, config, tool_name, &arguments, secrets)
            }
            McpTransportKind::Http | _ => {
                call_http_slot(&mut slot, config, tool_name, &arguments, secrets)
            }
        };
        drop(slot);
        drop(arguments);

        let elapsed = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let payload = response.map_err(redact_err)?;
        Ok((extract_tool_result_text(&payload), elapsed))
    }

    /// Returns the configured in-flight request cap for a server slot,
    /// defaulting to [`DEFAULT_MAX_IN_FLIGHT`] (`1`).
    #[must_use]
    pub fn max_in_flight_for(&self, server_id: &str) -> usize {
        let slot_arc = {
            let slots = self.lock_slots();
            slots.get(server_id).map(Arc::clone)
        };
        let Some(slot_arc) = slot_arc else {
            return effective_max_in_flight(None);
        };
        let slot = match slot_arc.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        slot.max_in_flight
    }

    /// Returns the parsed capabilities from the active session for `server_id`, if any.
    #[must_use]
    pub fn session_capabilities(&self, server_id: &str) -> Option<McpCapabilities> {
        let slot_arc = {
            let slots = self.lock_slots();
            slots.get(server_id).map(Arc::clone)
        };
        let slot_arc = slot_arc?;
        let slot = match slot_arc.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        slot.stdio
            .as_ref()
            .map(|session| session.capabilities)
            .or(slot.http_capabilities)
    }

    /// Closes and removes one pooled server session.
    pub fn shutdown_server(&self, server_id: &str) {
        let removed = {
            let mut slots = self.lock_slots();
            slots.remove(server_id)
        };
        if let Some(slot_arc) = removed {
            let mut slot = match slot_arc.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            slot.stdio = None;
            slot.http_session_id = None;
            slot.http_capabilities = None;
        }
    }

    /// Terminates every pooled child process and clears HTTP session state.
    pub fn shutdown_all(&self) {
        let all: Vec<Arc<Mutex<ServerSlot>>> = {
            let mut slots = self.lock_slots();
            slots.drain().map(|(_, v)| v).collect()
        };
        for slot_arc in all {
            let mut slot = match slot_arc.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            slot.stdio = None;
            slot.http_session_id = None;
            slot.http_capabilities = None;
        }
    }
}

impl Drop for McpConnectionPool {
    fn drop(&mut self) {
        self.shutdown_all();
    }
}

fn call_stdio_slot(
    slot: &mut ServerSlot,
    config: &McpServerConfig,
    tool_name: &str,
    arguments: &Value,
    secrets: &BTreeMap<String, String>,
) -> Result<Value, String> {
    let fingerprint = config_fingerprint(config, secrets);
    let timeout = effective_timeout(config.timeout_ms);

    let needs_spawn = slot
        .stdio
        .as_mut()
        .is_none_or(|s| s.fingerprint != fingerprint || !s.is_alive());
    if needs_spawn {
        slot.stdio = None;
        slot.stdio = Some(McpStdioSession::spawn(config, secrets)?);
    }

    let first = match slot.stdio.as_mut() {
        Some(session) => session.call_tool(tool_name, arguments, timeout),
        None => return Err("MCP session unavailable after spawn.".to_owned()),
    };
    match first {
        Ok(payload) => Ok(payload),
        Err(err) if err.is_timeout() => {
            // Do not blindly retry timed-out calls; kill the hung child and report immediately.
            slot.stdio = None;
            Err(err.message())
        }
        Err(err) if err.is_retryable() => {
            slot.stdio = None;
            let mut session = McpStdioSession::spawn(config, secrets)?;
            let retried = session.call_tool(tool_name, arguments, timeout);
            if retried.is_ok() {
                slot.stdio = Some(session);
            }
            retried.map_err(McpRpcError::message)
        }
        Err(err) if err.is_transport() => {
            // Bytes were already written to the server: do NOT auto-retry (outcome unknown).
            slot.stdio = None;
            Err(err.message())
        }
        Err(err) => Err(err.message()),
    }
}

fn call_http_slot(
    slot: &mut ServerSlot,
    config: &McpServerConfig,
    tool_name: &str,
    arguments: &Value,
    secrets: &BTreeMap<String, String>,
) -> Result<Value, String> {
    let url = config.url.trim();
    if url.is_empty() {
        return Err("Missing HTTP endpoint URL.".to_owned());
    }
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err("HTTP MCP endpoint URL must start with http:// or https://.".to_owned());
    }
    let fingerprint = config_fingerprint(config, secrets);
    let timeout = effective_timeout(config.timeout_ms);
    let client = build_http_client(timeout)?;
    let headers = resolve_http_headers(config, secrets);

    if slot.http_fingerprint.as_deref() != Some(fingerprint.as_str()) {
        slot.http_session_id = None;
        slot.http_capabilities = None;
        slot.http_fingerprint = Some(fingerprint);
    }

    if slot.http_session_id.is_none() {
        let (init_payload, sid) = http_initialize(&client, url, &headers, None)?;
        slot.http_capabilities = Some(
            init_payload
                .get("result")
                .map(parse_initialize_capabilities)
                .unwrap_or_default(),
        );
        slot.http_session_id = sid;
    }

    let body = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": tool_name,
            "arguments": arguments,
        }
    });
    let (payload, sid) = http_post_jsonrpc(
        &client,
        url,
        &headers,
        slot.http_session_id.as_deref(),
        &body,
        2,
    )?;
    if let Some(new_sid) = sid {
        slot.http_session_id = Some(new_sid);
    }
    Ok(payload)
}

static DEFAULT_MCP_POOL: OnceLock<McpConnectionPool> = OnceLock::new();

fn default_pool() -> &'static McpConnectionPool {
    DEFAULT_MCP_POOL.get_or_init(McpConnectionPool::new)
}

/// Calls a single tool through the process-wide fallback pool.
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

fn effective_timeout(timeout_ms: u64) -> Duration {
    let ms = if timeout_ms == 0 {
        DEFAULT_TIMEOUT_MS
    } else {
        timeout_ms.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS)
    };
    Duration::from_millis(ms)
}

fn session_key(config: &McpServerConfig) -> String {
    let id = config.id.trim();
    if id.is_empty() {
        format!("{}|{}", config.command.trim(), config.args.join("\u{1f}"))
    } else {
        id.to_owned()
    }
}

fn resolve_secret_var(
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
    env_var: &str,
) -> Option<String> {
    let name = env_var.trim();
    if name.is_empty() {
        return None;
    }
    if let Some(pid) = config.plugin_id.as_deref().filter(|s| !s.trim().is_empty()) {
        let key = scoped_secret_key("plugin", pid, name);
        if let Some(val) = secrets.get(&key).filter(|v| !v.trim().is_empty()) {
            return Some(val.clone());
        }
    }
    let mcp_key = scoped_secret_key("mcp", &config.id, name);
    if let Some(val) = secrets.get(&mcp_key).filter(|v| !v.trim().is_empty()) {
        return Some(val.clone());
    }
    if let Some(val) = secrets.get(name).filter(|v| !v.trim().is_empty()) {
        return Some(val.clone());
    }
    std::env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

fn collect_secret_values(
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
) -> Vec<String> {
    let mut vals = Vec::new();
    for env_var in &config.secret_env_refs {
        if let Some(v) = resolve_secret_var(config, secrets, env_var) {
            vals.push(v);
        }
    }
    for v in secrets.values() {
        if !v.trim().is_empty() {
            vals.push(v.clone());
        }
    }
    vals
}

fn resolve_http_headers(
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in &config.headers {
        out.insert(k.clone(), interpolate_env_template(v, config, secrets));
    }
    out
}

fn interpolate_env_template(
    template: &str,
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let after_open = &rest[start + 2..];
        let Some(end) = after_open.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let var_name = &after_open[..end];
        if let Some(val) = resolve_secret_var(config, secrets, var_name) {
            out.push_str(&val);
        }
        rest = &after_open[end + 1..];
    }
    out.push_str(rest);
    out
}

fn config_fingerprint(config: &McpServerConfig, secrets: &BTreeMap<String, String>) -> String {
    let mut secret_hash: u64 = 14_695_981_039_346_656_037;
    for env_var in &config.secret_env_refs {
        let val = resolve_secret_var(config, secrets, env_var).unwrap_or_default();
        for byte in env_var.bytes().chain([0]).chain(val.bytes()) {
            secret_hash ^= u64::from(byte);
            secret_hash = secret_hash.wrapping_mul(1_099_511_628_211);
        }
    }
    format!(
        "{:?}|{}|{}|{}|{:?}|{:?}|{secret_hash}",
        config.transport,
        config.command.trim(),
        config.args.join("\u{1f}"),
        config.url.trim(),
        config.env,
        config.headers,
    )
}

fn probe_stdio_server(
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
) -> McpServerStatus {
    let secret_values = collect_secret_values(config, secrets);
    if config.command.trim().is_empty() {
        return status_error(
            config,
            "Missing command",
            None,
            "Configure an executable command for this stdio MCP server.",
            &secret_values,
        );
    }

    let start = Instant::now();
    let timeout = effective_timeout(config.timeout_ms);
    let mut session = match McpStdioSession::spawn(config, secrets) {
        Ok(s) => s,
        Err(err) => {
            return status_error(config, "Launch failed", None, &err, &secret_values);
        }
    };
    let protocol_version = Some(session.protocol_version.clone());

    if !session.capabilities.tools {
        session.shutdown();
        let latency_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        return McpServerStatus {
            id: config.id.clone(),
            name: config.name.clone(),
            status: "Connected (no tools)".to_owned(),
            state: McpConnectionState::Connected,
            latency_ms: Some(latency_ms),
            server_version: None,
            protocol_version,
            plugin_id: config.plugin_id.clone(),
            tools: Vec::new(),
            error: None,
        };
    }

    let tools_res = session.roundtrip(session.next_id, "tools/list", &json!({}), timeout);
    session.next_id = session.next_id.saturating_add(1);
    session.shutdown();
    let latency_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);

    let tools = match tools_res {
        Ok(val) => parse_tools_list(&val),
        Err(err) => {
            let refs: Vec<&str> = secret_values.iter().map(String::as_str).collect();
            return McpServerStatus {
                id: config.id.clone(),
                name: config.name.clone(),
                status: "Connected (no tools)".to_owned(),
                state: McpConnectionState::Connected,
                latency_ms: Some(latency_ms),
                server_version: None,
                protocol_version,
                plugin_id: config.plugin_id.clone(),
                tools: Vec::new(),
                error: Some(redact_with_values(&err.message(), &refs)),
            };
        }
    };

    McpServerStatus {
        id: config.id.clone(),
        name: config.name.clone(),
        status: format!("{} tool(s)", tools.len()),
        state: McpConnectionState::Connected,
        latency_ms: Some(latency_ms),
        server_version: None,
        protocol_version,
        plugin_id: config.plugin_id.clone(),
        tools,
        error: None,
    }
}

fn probe_http_server(
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
) -> McpServerStatus {
    let secret_values = collect_secret_values(config, secrets);
    let url = config.url.trim();
    if url.is_empty() {
        return status_disconnected(
            config,
            "Missing URL",
            Some("Missing HTTP endpoint URL.".to_owned()),
        );
    }
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return status_error(
            config,
            "Invalid URL",
            None,
            "HTTP MCP endpoint URL must start with http:// or https://.",
            &secret_values,
        );
    }

    let start = Instant::now();
    let timeout = effective_timeout(config.timeout_ms);
    let client = match build_http_client(timeout) {
        Ok(c) => c,
        Err(err) => return status_error(config, "HTTP error", None, &err, &secret_values),
    };
    let headers = resolve_http_headers(config, secrets);

    let (init_payload, session_id) = match http_initialize(&client, url, &headers, None) {
        Ok(res) => res,
        Err(err) => {
            let latency_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
            return status_error(
                config,
                "Handshake failed",
                Some(latency_ms),
                &err,
                &secret_values,
            );
        }
    };

    let server_version = init_payload
        .get("result")
        .and_then(|r| r.get("serverInfo"))
        .and_then(|info| info.get("version"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let protocol_version = init_payload
        .get("result")
        .and_then(|r| r.get("protocolVersion"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let capabilities = init_payload
        .get("result")
        .map(parse_initialize_capabilities)
        .unwrap_or_default();

    if !capabilities.tools {
        let latency_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        return McpServerStatus {
            id: config.id.clone(),
            name: config.name.clone(),
            status: "Connected (no tools)".to_owned(),
            state: McpConnectionState::Connected,
            latency_ms: Some(latency_ms),
            server_version,
            protocol_version,
            plugin_id: config.plugin_id.clone(),
            tools: Vec::new(),
            error: None,
        };
    }

    let tools_body = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/list",
        "params": {}
    });
    let tools_res = http_post_jsonrpc(
        &client,
        url,
        &headers,
        session_id.as_deref(),
        &tools_body,
        2,
    );
    let latency_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);

    let tools = match tools_res {
        Ok((val, _)) => parse_tools_list(&val),
        Err(err) => {
            let refs: Vec<&str> = secret_values.iter().map(String::as_str).collect();
            return McpServerStatus {
                id: config.id.clone(),
                name: config.name.clone(),
                status: "Connected (no tools)".to_owned(),
                state: McpConnectionState::Connected,
                latency_ms: Some(latency_ms),
                server_version,
                protocol_version,
                plugin_id: config.plugin_id.clone(),
                tools: Vec::new(),
                error: Some(redact_with_values(&err, &refs)),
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
        protocol_version,
        plugin_id: config.plugin_id.clone(),
        tools,
        error: None,
    }
}

fn build_http_client(timeout: Duration) -> Result<Client, String> {
    Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|e| format!("Failed to build HTTP MCP client: {e}"))
}

fn http_initialize(
    client: &Client,
    url: &str,
    headers: &BTreeMap<String, String>,
    session_id: Option<&str>,
) -> Result<(Value, Option<String>), String> {
    let init_body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": PREFERRED_PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "openagent", "version": "2.0.0" }
        }
    });
    let (payload, sid) = http_post_jsonrpc(client, url, headers, session_id, &init_body, 1)?;
    let _ = http_post_notification(
        client,
        url,
        headers,
        sid.as_deref().or(session_id),
        &json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
            "params": {}
        }),
    );
    Ok((payload, sid))
}

fn http_post_notification(
    client: &Client,
    url: &str,
    headers: &BTreeMap<String, String>,
    session_id: Option<&str>,
    body: &Value,
) -> Result<(), String> {
    let mut req = client
        .post(url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .json(body);
    if let Some(sid) = session_id {
        req = req.header("Mcp-Session-Id", sid);
    }
    for (k, v) in headers {
        if !k.trim().is_empty() {
            req = req.header(k.trim(), v.as_str());
        }
    }
    let _ = req
        .send()
        .map_err(|e| format!("HTTP MCP notify failed: {e}"))?;
    Ok(())
}

fn http_post_jsonrpc(
    client: &Client,
    url: &str,
    headers: &BTreeMap<String, String>,
    session_id: Option<&str>,
    body: &Value,
    expected_id: u64,
) -> Result<(Value, Option<String>), String> {
    let mut req = client
        .post(url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .json(body);
    if let Some(sid) = session_id {
        req = req.header("Mcp-Session-Id", sid);
    }
    for (k, v) in headers {
        if !k.trim().is_empty() {
            req = req.header(k.trim(), v.as_str());
        }
    }
    let resp = req
        .send()
        .map_err(|e| format!("HTTP MCP request failed: {e}"))?;
    let status = resp.status();
    let new_sid = resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let content_type = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let text = resp
        .text()
        .map_err(|e| format!("Failed reading HTTP MCP response: {e}"))?;
    if !status.is_success() {
        let preview: String = text.chars().take(240).collect();
        return Err(format!("HTTP {status}: {preview}"));
    }

    let payload = if content_type.contains("text/event-stream") {
        parse_sse_jsonrpc_response(&text, expected_id)?
    } else {
        serde_json::from_str::<Value>(&text)
            .map_err(|e| format!("Invalid JSON-RPC HTTP response: {e}"))?
    };
    if let Some(err) = payload.get("error") {
        return Err(format!("MCP error: {err}"));
    }
    Ok((payload, new_sid))
}

fn parse_sse_jsonrpc_response(body: &str, expected_id: u64) -> Result<Value, String> {
    let mut last_obj = None;
    for line in body.lines() {
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            continue;
        };
        let payload = data.trim();
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(payload) {
            if val.get("id").and_then(Value::as_u64) == Some(expected_id) {
                return Ok(val);
            }
            last_obj = Some(val);
        }
    }
    last_obj.ok_or_else(|| "SSE stream ended without a matching JSON-RPC response.".to_owned())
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
            .filter_map(|item| item.get("text").and_then(Value::as_str).map(str::to_owned))
            .collect();
        if !parts.is_empty() {
            return parts.join("\n");
        }
    }
    payload.get("result").map_or_else(
        || "(empty result)".to_owned(),
        std::string::ToString::to_string,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::new_id;
    use openagent_protocol::ToolApprovalDefault;
    use std::net::TcpListener;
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

    const FAKE_FRAMED_SERVER: &str = r"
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

    fn fake_config(id: &str, script: &Path, marker: &Path, timeout_ms: u64) -> McpServerConfig {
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

        let status = probe_mcp_server(&config);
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
            .call_tool_with_secrets(&config, "env_echo", json!({}), &secrets)
            .map_err(io_err)?;
        assert_eq!(env_out, "token=vault-value-99");

        let start = Instant::now();
        let err = pool.call_tool_with_secrets(&config, "hang", json!({}), &secrets);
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
        let status = probe_mcp_server(&cfg);
        assert_eq!(status.state, McpConnectionState::Connected);
        assert_eq!(status.protocol_version.as_deref(), Some("2024-11-05"));
        pool.shutdown_all();
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }

    #[test]
    fn streamable_http_supports_json_sse_auth_and_session_id() -> std::io::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let server = thread::spawn(move || {
            for stream_res in listener.incoming().take(6) {
                let Ok(mut stream) = stream_res else {
                    break;
                };
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let lower = req.to_ascii_lowercase();
                if !lower.contains("authorization: bearer http-secret-xyz123") {
                    let body = "unauthorized";
                    let _ = write!(
                        stream,
                        "HTTP/1.1 401 Unauthorized\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    continue;
                }
                let body_part = req.split("\r\n\r\n").nth(1).unwrap_or("{}");
                let msg: Value = serde_json::from_str(body_part).unwrap_or(Value::Null);
                let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
                let id = msg.get("id").and_then(Value::as_u64).unwrap_or(0);
                if method == "initialize" {
                    let body = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": "2025-03-26",
                            "capabilities": { "tools": {} },
                            "serverInfo": { "version": "2.0" }
                        }
                    })
                    .to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nMcp-Session-Id: sess-42\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                } else if method == "notifications/initialized" {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                } else if method == "tools/list" {
                    let body = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "tools": [{ "name": "hello", "description": "Hello HTTP", "inputSchema": { "type": "object" } }] }
                    })
                    .to_string();
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                } else if method == "tools/call" {
                    let has_sid = lower.contains("mcp-session-id: sess-42");
                    let sse = format!(
                        "event: message\ndata: {}\n\n",
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "content": [{ "type": "text", "text": format!("sse-ok;sid={has_sid}") }] }
                        })
                    );
                    let _ = write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
                        sse.len()
                    );
                }
            }
        });

        let cfg = McpServerConfig {
            id: "http-mcp".to_owned(),
            name: "HTTP MCP".to_owned(),
            transport: McpTransportKind::Http,
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            headers: BTreeMap::from([(
                "Authorization".to_owned(),
                "Bearer ${API_TOKEN}".to_owned(),
            )]),
            secret_env_refs: vec!["API_TOKEN".to_owned()],
            url: format!("http://{addr}/mcp"),
            enabled: true,
            timeout_ms: 5_000,
            plugin_id: None,
            default_policy: ToolApprovalDefault::Ask,
            cached_tools: Vec::new(),
        };
        let mut secrets = BTreeMap::new();
        secrets.insert(
            scoped_secret_key("mcp", "http-mcp", "API_TOKEN"),
            "http-secret-xyz123".to_owned(),
        );

        let status = probe_mcp_server_with_secrets(&cfg, &secrets);
        assert_eq!(status.state, McpConnectionState::Connected);
        assert_eq!(status.tools.len(), 1);
        assert_eq!(status.protocol_version.as_deref(), Some("2025-03-26"));

        let pool = McpConnectionPool::new();
        let (res, _) = pool
            .call_tool_with_secrets(&cfg, "hello", json!({}), &secrets)
            .map_err(io_err)?;
        assert_eq!(res, "sse-ok;sid=true");
        let _ = server.join();
        Ok(())
    }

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

        let status = probe_mcp_server(&cfg);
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

        let status = probe_mcp_server(&cfg);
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
}
