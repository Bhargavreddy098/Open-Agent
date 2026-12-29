//! Persistent per-server MCP connection pool and process-wide fallback pool.

use super::config::{
    collect_secret_values, config_fingerprint, effective_timeout, resolve_http_headers, session_key,
};
use super::http::{build_http_client, http_initialize, http_post_jsonrpc_checked};
use super::limits::{MAX_MCP_AGGREGATE_BYTES, McpResponseBudget, McpRpcError};
use super::stdio::McpStdioSession;
use super::{McpCapabilities, effective_max_in_flight, parse_initialize_capabilities};
use crate::gateway::handle::CancelHandle;
use crate::process_service::ChildKillHandle;
use crate::secrets::redact_with_values;
use crate::session::freehand::policy_gate::PolicyEpochGate;
use openagent_protocol::policy::{PolicyGeneration, WorkspaceTrust};
use openagent_protocol::{McpServerConfig, McpTransportKind};
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// Placeholder emitted in place of unsupported MCP `image` content blocks so
/// media is never silently discarded (`HPC-9`).
pub const UNSUPPORTED_IMAGE_PLACEHOLDER: &str = "[unsupported image content]";

/// Structured output returned by [`McpConnectionPool::call_tool_typed`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct McpToolOutput {
    pub(crate) text: String,
    pub(crate) elapsed_ms: u64,
    pub(crate) unsupported_images: usize,
}

/// Prepared MCP tool call holding an initialized pooled slot reference and
/// pre-validated request parameters without holding `Mutex<ServerSlot>`.
///
/// Created by [`McpConnectionPool::prepare_call`] so callers can commit durable
/// T2 dispatch state (`Prepared -> Dispatched`) strictly outside `McpSlot` and
/// before any `tools/call` bytes are written (`IMP-13`).
pub(crate) struct PreparedMcpCall {
    entry: Arc<SlotEntry>,
    fingerprint: String,
    timeout: Duration,
    headers: BTreeMap<String, String>,
    url: String,
    tool_name: String,
    arguments: Value,
    transport: McpTransportKind,
    started: Instant,
}

/// Out-of-band cancellation and process-tree kill controls stored outside
/// `Mutex<ServerSlot>` so cancelling or shutting down a hung server never
/// blocks on the slot mutex.
struct SlotControl {
    cancel: CancelHandle,
    kill: Mutex<Option<ChildKillHandle>>,
}

impl SlotControl {
    fn new() -> Self {
        Self {
            cancel: CancelHandle::new(),
            kill: Mutex::new(None),
        }
    }

    fn set_kill(&self, handle: Option<ChildKillHandle>) {
        *self.kill.lock().unwrap_or_else(PoisonError::into_inner) = handle;
    }

    fn kill_now(&self) {
        self.cancel.cancel_no_unwind();
        let handle = self
            .kill
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(handle) = handle {
            handle.kill_tree();
        }
    }
}

/// Per-server pooled session slot serialized by a single mutex.
///
/// Tracks `max_in_flight` explicitly and defaults to [`super::DEFAULT_MAX_IN_FLIGHT`]
/// (`1`); concurrency is never inferred from transport type.
struct ServerSlot {
    stdio: Option<McpStdioSession>,
    http_client: Option<Client>,
    http_client_timeout: Option<Duration>,
    http_session_id: Option<String>,
    http_fingerprint: Option<String>,
    http_capabilities: Option<McpCapabilities>,
    /// Monotonic HTTP JSON-RPC request ID starting at `2` (`1` is reserved for `initialize`).
    http_next_id: u64,
    max_in_flight: usize,
}

impl Default for ServerSlot {
    fn default() -> Self {
        Self {
            stdio: None,
            http_client: None,
            http_client_timeout: None,
            http_session_id: None,
            http_fingerprint: None,
            http_capabilities: None,
            http_next_id: 2,
            max_in_flight: effective_max_in_flight(None),
        }
    }
}

struct SlotEntry {
    control: SlotControl,
    slot: Mutex<ServerSlot>,
}

impl SlotEntry {
    fn new() -> Self {
        Self {
            control: SlotControl::new(),
            slot: Mutex::new(ServerSlot::default()),
        }
    }
}

/// Thread-safe pool of persistent MCP sessions with per-server locking and
/// lock-free out-of-band stdio process-tree termination.
pub struct McpConnectionPool {
    slots: Mutex<HashMap<String, Arc<SlotEntry>>>,
    budget: McpResponseBudget,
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
    /// Creates an empty connection pool with the default `16 MiB` aggregate
    /// response budget.
    pub fn new() -> Self {
        Self {
            slots: Mutex::new(HashMap::new()),
            budget: McpResponseBudget::new(MAX_MCP_AGGREGATE_BYTES),
        }
    }

    fn lock_slots(&self) -> MutexGuard<'_, HashMap<String, Arc<SlotEntry>>> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn entry_for(&self, key: &str) -> Arc<SlotEntry> {
        let mut slots = self.lock_slots();
        Arc::clone(
            slots
                .entry(key.to_owned())
                .or_insert_with(|| Arc::new(SlotEntry::new())),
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
        self.call_tool_with_secrets(config, tool_name, arguments, &empty, None)
    }

    /// Calls one tool on a persistent stdio or Streamable HTTP session using a
    /// secret snapshot and optional cancellation handle.
    pub fn call_tool_with_secrets(
        &self,
        config: &McpServerConfig,
        tool_name: &str,
        arguments: Value,
        secrets: &BTreeMap<String, String>,
        cancel: Option<&CancelHandle>,
    ) -> Result<(String, u64), String> {
        let out = self
            .call_tool_typed(
                config,
                tool_name,
                arguments,
                secrets,
                WorkspaceTrust::trusted(0),
                PolicyGeneration::initial(),
                None,
                cancel,
                || Ok(()),
            )
            .map_err(|err| {
                let secret_values = collect_secret_values(config, secrets);
                let refs: Vec<&str> = secret_values.iter().map(String::as_str).collect();
                redact_with_values(&err.message(), &refs)
            })?;
        Ok((out.text, out.elapsed_ms))
    }

    /// Calls one tool with full policy, revocation, cancellation, and
    /// pre-dispatch commit callback (`on_before_dispatch`) returning typed
    /// [`McpRpcError`] variants.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn call_tool_typed(
        &self,
        config: &McpServerConfig,
        tool_name: &str,
        arguments: Value,
        secrets: &BTreeMap<String, String>,
        trust: WorkspaceTrust,
        policy_generation: PolicyGeneration,
        policy_gate: Option<&PolicyEpochGate>,
        cancel: Option<&CancelHandle>,
        on_before_dispatch: impl FnOnce() -> Result<(), McpRpcError>,
    ) -> Result<McpToolOutput, McpRpcError> {
        if !config.enabled {
            return Err(McpRpcError::PreWriteConnect {
                msg: format!("MCP server `{}` is disabled.", config.name),
            });
        }

        let start = Instant::now();
        let key = session_key(config);
        let entry = self.entry_for(&key);
        let mut slot = entry.slot.lock().unwrap_or_else(PoisonError::into_inner);
        let effective_cancel = cancel.unwrap_or(&entry.control.cancel);

        let response = match config.transport {
            McpTransportKind::Stdio => call_stdio_slot(
                &mut slot,
                &entry.control,
                config,
                tool_name,
                &arguments,
                secrets,
                trust,
                policy_generation,
                &self.budget,
                policy_gate,
                effective_cancel,
                on_before_dispatch,
            ),
            McpTransportKind::Http | _ => call_http_slot(
                &mut slot,
                config,
                tool_name,
                &arguments,
                secrets,
                &self.budget,
                policy_generation,
                policy_gate,
                effective_cancel,
                on_before_dispatch,
            ),
        };
        drop(slot);
        drop(arguments);

        let elapsed_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
        let payload = response?;
        let (text, unsupported_images) = extract_tool_result_text_and_media(&payload);
        Ok(McpToolOutput {
            text,
            elapsed_ms,
            unsupported_images,
        })
    }

    /// Prepares a pooled MCP session (validate config/URL, spawn/initialize stdio
    /// or HTTP session, validate request JSON serialization) and releases
    /// `McpSlot` before returning so callers can commit SQLite T2 strictly
    /// outside `McpSlot` (`IMP-13`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare_call(
        &self,
        config: &McpServerConfig,
        tool_name: &str,
        arguments: Value,
        secrets: &BTreeMap<String, String>,
        trust: WorkspaceTrust,
        policy_generation: PolicyGeneration,
        cancel: Option<&CancelHandle>,
    ) -> Result<PreparedMcpCall, McpRpcError> {
        if !config.enabled {
            return Err(McpRpcError::PreWriteConnect {
                msg: format!("MCP server `{}` is disabled.", config.name),
            });
        }
        let started = Instant::now();
        let key = session_key(config);
        let entry = self.entry_for(&key);
        let effective_cancel = cancel.unwrap_or(&entry.control.cancel);
        if entry.control.cancel.is_cancelled() || effective_cancel.is_cancelled() {
            return Err(McpRpcError::Cancelled);
        }

        // Pre-validate JSON serialization before spawning or committing T2.
        let _ = serde_json::to_vec(&json!({
            "name": tool_name,
            "arguments": &arguments,
        }))
        .map_err(|e| McpRpcError::PreWriteSerialize {
            msg: format!("MCP serialize error: {e}"),
        })?;

        let fingerprint = config_fingerprint(config, secrets);
        let timeout = effective_timeout(config.timeout_ms);
        let headers = resolve_http_headers(config, secrets);
        let url = config.url.trim().to_owned();

        {
            let mut slot = entry.slot.lock().unwrap_or_else(PoisonError::into_inner);
            if config.transport == McpTransportKind::Stdio {
                if !matches!(trust, WorkspaceTrust::Trusted { .. }) {
                    return Err(McpRpcError::PreWriteConnect {
                        msg: "MCP stdio server blocked: workspace is untrusted.".to_owned(),
                    });
                }
                let needs_spawn = slot
                    .stdio
                    .as_mut()
                    .is_none_or(|s| s.fingerprint != fingerprint || !s.is_alive());
                if needs_spawn {
                    entry.control.set_kill(None);
                    slot.stdio = None;
                    let session = McpStdioSession::spawn_with_policy(
                        config,
                        secrets,
                        trust,
                        policy_generation,
                        &self.budget,
                        Some(effective_cancel),
                    )?;
                    entry.control.set_kill(Some(session.kill_handle()));
                    slot.stdio = Some(session);
                }
            } else {
                if url.is_empty() {
                    return Err(McpRpcError::PreWriteConnect {
                        msg: "Missing HTTP endpoint URL.".to_owned(),
                    });
                }
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    return Err(McpRpcError::PreWriteConnect {
                        msg: "HTTP MCP endpoint URL must start with http:// or https://."
                            .to_owned(),
                    });
                }
                if slot.http_fingerprint.as_deref() != Some(fingerprint.as_str()) {
                    slot.http_session_id = None;
                    slot.http_capabilities = None;
                    slot.http_next_id = 2;
                    slot.http_fingerprint = Some(fingerprint.clone());
                }
                if slot.http_client.is_none() || slot.http_client_timeout != Some(timeout) {
                    slot.http_client = Some(build_http_client(timeout)?);
                    slot.http_client_timeout = Some(timeout);
                }
                if slot.http_session_id.is_none() {
                    let client =
                        slot.http_client
                            .as_ref()
                            .ok_or_else(|| McpRpcError::PreWriteConnect {
                                msg: "HTTP MCP client unavailable.".to_owned(),
                            })?;
                    let (init_payload, sid) = http_initialize(
                        client,
                        &url,
                        &headers,
                        None,
                        &self.budget,
                        Some(effective_cancel),
                    )?;
                    slot.http_capabilities = Some(
                        init_payload
                            .get("result")
                            .map(parse_initialize_capabilities)
                            .unwrap_or_default(),
                    );
                    slot.http_session_id = sid;
                    slot.http_next_id = 2;
                }
            }
        }

        Ok(PreparedMcpCall {
            entry,
            fingerprint,
            timeout,
            headers,
            url,
            tool_name: tool_name.to_owned(),
            arguments,
            transport: config.transport,
            started,
        })
    }

    /// Dispatches a previously prepared MCP tool call after T2 has committed,
    /// checking cancellation and `PolicyEpochGate` immediately before writing
    /// bytes to the pipe or socket. Never retries post-dispatch.
    pub(crate) fn dispatch_prepared(
        &self,
        prepared: PreparedMcpCall,
        policy_generation: PolicyGeneration,
        policy_gate: Option<&PolicyEpochGate>,
        cancel: Option<&CancelHandle>,
    ) -> Result<McpToolOutput, McpRpcError> {
        let mut slot = prepared
            .entry
            .slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let effective_cancel = cancel.unwrap_or(&prepared.entry.control.cancel);
        if prepared.entry.control.cancel.is_cancelled() || effective_cancel.is_cancelled() {
            return Err(McpRpcError::Cancelled);
        }

        let response = if prepared.transport == McpTransportKind::Stdio {
            let Some(session) = slot.stdio.as_mut() else {
                return Err(McpRpcError::PreWriteConnect {
                    msg: "MCP stdio session unavailable at dispatch.".to_owned(),
                });
            };
            if session.fingerprint != prepared.fingerprint || !session.is_alive() {
                prepared.entry.control.set_kill(None);
                slot.stdio = None;
                return Err(McpRpcError::PreWriteConnect {
                    msg: "MCP stdio session exited before dispatch.".to_owned(),
                });
            }
            let result = session.call_tool(
                &prepared.tool_name,
                &prepared.arguments,
                prepared.timeout,
                policy_generation,
                policy_gate,
                Some(effective_cancel),
                || Ok(()),
            );
            if let Err(ref err) = result
                && err.should_evict_session()
            {
                prepared.entry.control.set_kill(None);
                slot.stdio = None;
            }
            result
        } else {
            if slot.http_fingerprint.as_deref() != Some(prepared.fingerprint.as_str()) {
                return Err(McpRpcError::PreWriteConnect {
                    msg: "HTTP MCP session configuration changed before dispatch.".to_owned(),
                });
            }
            let request_id = slot.http_next_id;
            slot.http_next_id = slot.http_next_id.saturating_add(1);
            let Some(client) = slot.http_client.as_ref() else {
                return Err(McpRpcError::PreWriteConnect {
                    msg: "HTTP MCP client unavailable at dispatch.".to_owned(),
                });
            };
            let body = json!({
                "jsonrpc": "2.0",
                "id": request_id,
                "method": "tools/call",
                "params": {
                    "name": &prepared.tool_name,
                    "arguments": &prepared.arguments,
                }
            });
            let (payload, sid) = http_post_jsonrpc_checked(
                client,
                &prepared.url,
                &prepared.headers,
                slot.http_session_id.as_deref(),
                &body,
                request_id,
                &self.budget,
                policy_generation,
                policy_gate,
                Some(effective_cancel),
                || Ok(()),
            )?;
            if let Some(new_sid) = sid {
                slot.http_session_id = Some(new_sid);
            }
            Ok(payload)
        };
        drop(slot);
        drop(prepared.arguments);

        let elapsed_ms = u64::try_from(prepared.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let payload = response?;
        let (text, unsupported_images) = extract_tool_result_text_and_media(&payload);
        Ok(McpToolOutput {
            text,
            elapsed_ms,
            unsupported_images,
        })
    }

    /// Cancels an active server call and kills its stdio Job Object process
    /// tree without locking `Mutex<ServerSlot>`. Removes the cancelled entry so
    /// subsequent calls do not remain permanently poisoned with `Cancelled`.
    pub fn cancel_server(&self, server_id: &str) {
        let entry = {
            let mut slots = self.lock_slots();
            slots.remove(server_id)
        };
        if let Some(entry) = entry {
            entry.control.kill_now();
        }
    }

    /// Returns the configured in-flight request cap for a server slot,
    /// defaulting to [`super::DEFAULT_MAX_IN_FLIGHT`] (`1`).
    #[must_use]
    pub fn max_in_flight_for(&self, server_id: &str) -> usize {
        let entry = {
            let slots = self.lock_slots();
            slots.get(server_id).map(Arc::clone)
        };
        let Some(entry) = entry else {
            return effective_max_in_flight(None);
        };
        entry
            .slot
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .max_in_flight
    }

    /// Returns the parsed capabilities from the active session for `server_id`, if any.
    #[must_use]
    pub fn session_capabilities(&self, server_id: &str) -> Option<McpCapabilities> {
        let entry = {
            let slots = self.lock_slots();
            slots.get(server_id).map(Arc::clone)
        };
        let entry = entry?;
        let slot = entry.slot.lock().unwrap_or_else(PoisonError::into_inner);
        slot.stdio
            .as_ref()
            .map(|session| session.capabilities)
            .or(slot.http_capabilities)
    }

    /// Closes and removes one pooled server session without blocking on busy
    /// HTTP/stdio slots (`try_lock`, `HPE-3`).
    pub fn shutdown_server(&self, server_id: &str) {
        let removed = {
            let mut slots = self.lock_slots();
            slots.remove(server_id)
        };
        if let Some(entry) = removed {
            teardown_entry(&entry);
        }
    }

    /// Terminates every pooled child process and clears HTTP session state
    /// without blocking on busy slots (`try_lock`, `HPE-3`).
    pub fn shutdown_all(&self) {
        let all: Vec<Arc<SlotEntry>> = {
            let mut slots = self.lock_slots();
            slots.drain().map(|(_, v)| v).collect()
        };
        for entry in all {
            teardown_entry(&entry);
        }
    }
}

impl Drop for McpConnectionPool {
    fn drop(&mut self) {
        self.shutdown_all();
    }
}

fn teardown_entry(entry: &SlotEntry) {
    entry.control.kill_now();
    if let Ok(mut slot) = entry.slot.try_lock() {
        slot.stdio = None;
        slot.http_session_id = None;
        slot.http_capabilities = None;
        slot.http_client = None;
        slot.http_client_timeout = None;
        slot.http_next_id = 2;
    }
}

#[allow(clippy::too_many_arguments)]
fn call_stdio_slot(
    slot: &mut ServerSlot,
    control: &SlotControl,
    config: &McpServerConfig,
    tool_name: &str,
    arguments: &Value,
    secrets: &BTreeMap<String, String>,
    trust: WorkspaceTrust,
    policy_generation: PolicyGeneration,
    budget: &McpResponseBudget,
    policy_gate: Option<&PolicyEpochGate>,
    cancel: &CancelHandle,
    on_before_dispatch: impl FnOnce() -> Result<(), McpRpcError>,
) -> Result<Value, McpRpcError> {
    let fingerprint = config_fingerprint(config, secrets);
    let timeout = effective_timeout(config.timeout_ms);

    if control.cancel.is_cancelled() || cancel.is_cancelled() {
        return Err(McpRpcError::Cancelled);
    }

    let needs_spawn = slot
        .stdio
        .as_mut()
        .is_none_or(|s| s.fingerprint != fingerprint || !s.is_alive());
    if needs_spawn {
        control.set_kill(None);
        slot.stdio = None;
        let session = McpStdioSession::spawn_with_policy(
            config,
            secrets,
            trust,
            policy_generation,
            budget,
            Some(cancel),
        )?;
        control.set_kill(Some(session.kill_handle()));
        slot.stdio = Some(session);
    }

    let result = match slot.stdio.as_mut() {
        Some(session) => session.call_tool(
            tool_name,
            arguments,
            timeout,
            policy_generation,
            policy_gate,
            Some(cancel),
            on_before_dispatch,
        ),
        None => {
            return Err(McpRpcError::PreWriteConnect {
                msg: "MCP session unavailable after spawn.".to_owned(),
            });
        }
    };
    if let Err(ref err) = result
        && err.should_evict_session()
    {
        control.set_kill(None);
        slot.stdio = None;
    }
    // Never retry internally after a call error (HR2-5): propagate typed error directly.
    result
}

#[allow(clippy::too_many_arguments)]
fn call_http_slot(
    slot: &mut ServerSlot,
    config: &McpServerConfig,
    tool_name: &str,
    arguments: &Value,
    secrets: &BTreeMap<String, String>,
    budget: &McpResponseBudget,
    policy_generation: PolicyGeneration,
    policy_gate: Option<&PolicyEpochGate>,
    cancel: &CancelHandle,
    on_before_dispatch: impl FnOnce() -> Result<(), McpRpcError>,
) -> Result<Value, McpRpcError> {
    let url = config.url.trim();
    if url.is_empty() {
        return Err(McpRpcError::PreWriteConnect {
            msg: "Missing HTTP endpoint URL.".to_owned(),
        });
    }
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(McpRpcError::PreWriteConnect {
            msg: "HTTP MCP endpoint URL must start with http:// or https://.".to_owned(),
        });
    }
    let fingerprint = config_fingerprint(config, secrets);
    let timeout = effective_timeout(config.timeout_ms);
    let headers = resolve_http_headers(config, secrets);

    if slot.http_fingerprint.as_deref() != Some(fingerprint.as_str()) {
        slot.http_session_id = None;
        slot.http_capabilities = None;
        slot.http_next_id = 2;
        slot.http_fingerprint = Some(fingerprint);
    }
    if slot.http_client.is_none() || slot.http_client_timeout != Some(timeout) {
        slot.http_client = Some(build_http_client(timeout)?);
        slot.http_client_timeout = Some(timeout);
    }
    let client = slot
        .http_client
        .as_ref()
        .ok_or_else(|| McpRpcError::PreWriteConnect {
            msg: "HTTP MCP client unavailable.".to_owned(),
        })?;

    if slot.http_session_id.is_none() {
        let (init_payload, sid) =
            http_initialize(client, url, &headers, None, budget, Some(cancel))?;
        slot.http_capabilities = Some(
            init_payload
                .get("result")
                .map(parse_initialize_capabilities)
                .unwrap_or_default(),
        );
        slot.http_session_id = sid;
        slot.http_next_id = 2;
    }

    let request_id = slot.http_next_id;
    slot.http_next_id = slot.http_next_id.saturating_add(1);
    let body = json!({
        "jsonrpc": "2.0",
        "id": request_id,
        "method": "tools/call",
        "params": {
            "name": tool_name,
            "arguments": arguments,
        }
    });
    let (payload, sid) = http_post_jsonrpc_checked(
        client,
        url,
        &headers,
        slot.http_session_id.as_deref(),
        &body,
        request_id,
        budget,
        policy_generation,
        policy_gate,
        Some(cancel),
        on_before_dispatch,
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

fn extract_tool_result_text_and_media(payload: &Value) -> (String, usize) {
    let mut unsupported_images = 0usize;
    if let Some(content) = payload
        .get("result")
        .and_then(|r| r.get("content"))
        .and_then(Value::as_array)
    {
        let mut parts = Vec::with_capacity(content.len());
        for item in content {
            if let Some(text) = item.get("text").and_then(Value::as_str) {
                parts.push(text.to_owned());
            } else if item.get("type").and_then(Value::as_str) == Some("image") {
                unsupported_images = unsupported_images.saturating_add(1);
                if let Some(mime) = item
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .filter(|m| !m.trim().is_empty())
                {
                    parts.push(format!("{UNSUPPORTED_IMAGE_PLACEHOLDER} ({mime})"));
                } else {
                    parts.push(UNSUPPORTED_IMAGE_PLACEHOLDER.to_owned());
                }
            }
        }
        if !parts.is_empty() {
            return (parts.join("\n"), unsupported_images);
        }
    }
    let text = payload.get("result").map_or_else(
        || "(empty result)".to_owned(),
        std::string::ToString::to_string,
    );
    (text, unsupported_images)
}
