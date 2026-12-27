//! Persistent per-server MCP connection pool and process-wide fallback pool.

use super::config::{
    collect_secret_values, config_fingerprint, effective_timeout, resolve_http_headers, session_key,
};
use super::http::{build_http_client, http_initialize, http_post_jsonrpc};
use super::stdio::{McpRpcError, McpStdioSession};
use super::{McpCapabilities, effective_max_in_flight, parse_initialize_capabilities};
use crate::secrets::redact_with_values;
use openagent_protocol::{McpServerConfig, McpTransportKind};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

/// Per-server pooled session slot serialized by a single mutex.
///
/// Tracks `max_in_flight` explicitly and defaults to [`super::DEFAULT_MAX_IN_FLIGHT`]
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
    /// defaulting to [`super::DEFAULT_MAX_IN_FLIGHT`] (`1`).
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
