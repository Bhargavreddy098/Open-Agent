//! Stdio MCP child session management and bounded JSON-RPC framing
//! (line-delimited and ASCII case-insensitive `Content-Length`).

use super::config::{
    config_fingerprint, effective_timeout, interpolate_env_template, resolve_secret_var,
};
use super::limits::{
    MAX_MCP_HEADER_LINE_BYTES, MAX_MCP_HEADERS, MAX_MCP_JSON_DEPTH, MAX_MCP_MESSAGE_BYTES,
    McpResponseBudget, McpResponseReservation, McpRpcError, check_json_depth,
    parse_content_length_header, parse_header_name_value,
};
use super::{McpCapabilities, PREFERRED_PROTOCOL_VERSION, parse_initialize_capabilities};
use crate::gateway::handle::CancelHandle;
use crate::policy::{
    PolicyRequest, UserPolicySettings, baseline_host_env_allowlist, resolve_policy,
};
use crate::process_service::{
    ChildKillHandle, PipedProcess, PipedStdin, PipedStdout, ProcessRequest, ProcessService,
};
use crate::session::freehand::policy_gate::PolicyEpochGate;
use openagent_protocol::policy::{
    CapabilitySet, NetworkPolicy, PolicyGeneration, WorkspaceRoot, WorkspaceTrust,
};
use openagent_protocol::{McpServerConfig, PermissionMode};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufReader, Read as _, Write as _};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const READ_CHUNK_BYTES: usize = 8 * 1024;
const CANCEL_POLL_SLICE: Duration = Duration::from_millis(25);

#[derive(Clone, Copy, PartialEq, Eq)]
enum FramingMode {
    LineDelimited,
    ContentLength,
}

pub(super) struct McpStdioSession {
    pub(super) fingerprint: String,
    child: PipedProcess,
    kill_handle: ChildKillHandle,
    stdin: PipedStdin,
    rx: Receiver<Result<Value, McpRpcError>>,
    framing: FramingMode,
    pub(super) protocol_version: String,
    pub(super) capabilities: McpCapabilities,
    pub(super) next_id: u64,
}

impl McpStdioSession {
    pub(super) fn spawn(
        config: &McpServerConfig,
        secrets: &BTreeMap<String, String>,
        trust: WorkspaceTrust,
        budget: &McpResponseBudget,
    ) -> Result<Self, McpRpcError> {
        Self::spawn_with_policy(
            config,
            secrets,
            trust,
            PolicyGeneration::initial(),
            budget,
            None,
        )
    }

    pub(super) fn spawn_with_policy(
        config: &McpServerConfig,
        secrets: &BTreeMap<String, String>,
        trust: WorkspaceTrust,
        policy_generation: PolicyGeneration,
        budget: &McpResponseBudget,
        cancel: Option<&CancelHandle>,
    ) -> Result<Self, McpRpcError> {
        if !matches!(trust, WorkspaceTrust::Trusted { .. }) {
            return Err(McpRpcError::PreWriteConnect {
                msg: "MCP stdio server blocked: workspace is untrusted.".to_owned(),
            });
        }
        let (child, stdin, stdout) = spawn_stdio(config, secrets, trust, policy_generation)?;
        let kill_handle = child.kill_handle();
        let (tx, rx) = mpsc::sync_channel(16);
        let framing_cell = Arc::new(Mutex::new(FramingMode::LineDelimited));
        let framing_reader = Arc::clone(&framing_cell);
        let reader_budget = budget.clone();

        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                match read_next_message(&mut reader, &reader_budget) {
                    Ok(Some((msg, detected))) => {
                        if let Ok(mut guard) = framing_reader.lock() {
                            *guard = detected;
                        }
                        if tx.send(Ok(msg)).is_err() {
                            break;
                        }
                    }
                    Ok(None) => {
                        let _ = tx.send(Err(McpRpcError::PostWriteTransportClosed {
                            msg: "MCP server closed stdout before replying.".to_owned(),
                        }));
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
            kill_handle,
            stdin,
            rx,
            framing: FramingMode::LineDelimited,
            protocol_version: PREFERRED_PROTOCOL_VERSION.to_owned(),
            capabilities: McpCapabilities::default(),
            next_id: 1,
        };
        let init_payload = session.initialize(init_timeout, cancel, &framing_cell)?;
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
        Ok(session)
    }

    pub(super) fn kill_handle(&self) -> ChildKillHandle {
        self.kill_handle.clone()
    }

    fn initialize(
        &mut self,
        timeout: Duration,
        cancel: Option<&CancelHandle>,
        framing_cell: &Arc<Mutex<FramingMode>>,
    ) -> Result<Value, McpRpcError> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let payload = self.roundtrip_checked(
            id,
            "initialize",
            &json!({
                "protocolVersion": PREFERRED_PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "openagent", "version": "2.0.0" }
            }),
            timeout,
            PolicyGeneration::initial(),
            None,
            cancel,
            || Ok(()),
        )?;
        // Update framing BEFORE sending `notifications/initialized` so Content-Length
        // stdio servers receive the notification in their detected framing mode.
        if let Ok(guard) = framing_cell.lock() {
            self.framing = *guard;
        }
        let notify = json!({
            "jsonrpc": "2.0",
            "method": "notifications/initialized",
            "params": {}
        });
        let encoded = serde_json::to_vec(&notify).map_err(|e| McpRpcError::PreWriteSerialize {
            msg: format!("MCP serialize error: {e}"),
        })?;
        write_message_bytes(&mut self.stdin, &encoded, self.framing)?;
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
        self.roundtrip_checked(
            id,
            method,
            params,
            timeout,
            PolicyGeneration::initial(),
            None,
            None,
            || Ok(()),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn roundtrip_checked(
        &mut self,
        id: u64,
        method: &str,
        params: &Value,
        timeout: Duration,
        pinned_generation: PolicyGeneration,
        policy_gate: Option<&PolicyEpochGate>,
        cancel: Option<&CancelHandle>,
        on_before_dispatch: impl FnOnce() -> Result<(), McpRpcError>,
    ) -> Result<Value, McpRpcError> {
        let req = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let encoded = serde_json::to_vec(&req).map_err(|e| McpRpcError::PreWriteSerialize {
            msg: format!("MCP serialize error: {e}"),
        })?;

        if cancel.is_some_and(CancelHandle::is_cancelled) {
            return Err(McpRpcError::Cancelled);
        }

        // Linearizable revocation check immediately before pipe write (HPC-3).
        let _policy_ticket = if let Some(gate) = policy_gate {
            let local_cancel;
            let cancel_ref = if let Some(c) = cancel {
                c
            } else {
                local_cancel = CancelHandle::new();
                &local_cancel
            };
            let ticket = gate
                .authorize_and_enter(pinned_generation, cancel_ref)
                .map_err(|_| McpRpcError::Cancelled)?;
            Some(ticket)
        } else {
            None
        };

        // Commit T2 Dispatched strictly after connect/serialize/policy checks and
        // immediately before pipe bytes are written.
        on_before_dispatch()?;

        write_message_bytes(&mut self.stdin, &encoded, self.framing)?;
        let deadline = Instant::now() + timeout;
        loop {
            if cancel.is_some_and(CancelHandle::is_cancelled) {
                self.child.kill_tree();
                return Err(McpRpcError::Cancelled);
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                self.child.kill_tree();
                return Err(McpRpcError::PostWriteTimeout {
                    msg: format!(
                        "MCP timed out waiting for response to `{method}` after {} ms.",
                        timeout.as_millis()
                    ),
                });
            }
            let slice = remaining.min(CANCEL_POLL_SLICE);
            match self.rx.recv_timeout(slice) {
                Ok(Ok(val)) => {
                    if is_jsonrpc_notification(&val) {
                        continue;
                    }
                    let Some(resp_id) = val.get("id").and_then(Value::as_u64) else {
                        return Err(McpRpcError::PostWriteProtocolError {
                            msg: format!(
                                "MCP response for `{method}` is missing a valid integer id (expected {id})."
                            ),
                        });
                    };
                    if resp_id != id {
                        return Err(McpRpcError::PostWriteProtocolError {
                            msg: format!(
                                "MCP response id mismatch for `{method}`: expected {id}, got {resp_id}."
                            ),
                        });
                    }
                    if let Some(err) = val.get("error") {
                        let code = err.get("code").and_then(Value::as_i64);
                        let msg = err
                            .get("message")
                            .and_then(Value::as_str)
                            .map_or_else(|| err.to_string(), str::to_owned);
                        return Err(McpRpcError::RemoteError { code, msg });
                    }
                    return Ok(val);
                }
                Ok(Err(err)) => return Err(err),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(McpRpcError::PostWriteTransportClosed {
                        msg: "MCP server stdout reader disconnected.".to_owned(),
                    });
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn call_tool(
        &mut self,
        tool_name: &str,
        arguments: &Value,
        timeout: Duration,
        pinned_generation: PolicyGeneration,
        policy_gate: Option<&PolicyEpochGate>,
        cancel: Option<&CancelHandle>,
        on_before_dispatch: impl FnOnce() -> Result<(), McpRpcError>,
    ) -> Result<Value, McpRpcError> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        self.roundtrip_checked(
            id,
            "tools/call",
            &json!({
                "name": tool_name,
                "arguments": arguments,
            }),
            timeout,
            pinned_generation,
            policy_gate,
            cancel,
            on_before_dispatch,
        )
    }

    pub(super) fn shutdown(&mut self) {
        self.child.shutdown();
    }
}

impl Drop for McpStdioSession {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn is_jsonrpc_notification(val: &Value) -> bool {
    val.get("method").is_some() && val.get("id").is_none()
}

fn spawn_stdio(
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
    trust: WorkspaceTrust,
    policy_generation: PolicyGeneration,
) -> Result<(PipedProcess, PipedStdin, PipedStdout), McpRpcError> {
    let cwd = std::env::current_dir().map_err(|e| McpRpcError::PreWriteConnect {
        msg: format!("Failed to determine working directory for MCP server: {e}"),
    })?;
    let root = WorkspaceRoot::new(&cwd).map_err(|e| McpRpcError::PreWriteConnect {
        msg: format!("Invalid working directory for MCP server: {e}"),
    })?;
    let mut extra_env = BTreeMap::new();
    for (k, v) in &config.env {
        extra_env.insert(k.clone(), interpolate_env_template(v, config, secrets));
    }
    for env_var in &config.secret_env_refs {
        if let Some(val) = resolve_secret_var(config, secrets, env_var) {
            extra_env.insert(env_var.trim().to_owned(), val);
        }
    }
    let mut policy_req =
        PolicyRequest::new(trust, PermissionMode::Ask, CapabilitySet::host_process());
    policy_req.user_settings = UserPolicySettings {
        env_allowlist: baseline_host_env_allowlist(),
        network: NetworkPolicy::Deny,
        ..UserPolicySettings::default()
    };
    policy_req.workspace_root = Some(root);
    let mut policy = resolve_policy(&policy_req);
    policy.generation = policy_generation;

    let request = ProcessRequest {
        program: config.command.trim().to_owned(),
        args: config.args.clone(),
        cwd,
        timeout: effective_timeout(config.timeout_ms),
        output_cap_bytes: 0,
        extra_env,
    };
    let service = ProcessService::new();
    let mut child =
        service
            .spawn_piped(&request, &policy)
            .map_err(|e| McpRpcError::PreWriteConnect {
                msg: format!("Failed to spawn `{}`: {e}", config.command),
            })?;
    let stdin = child
        .take_stdin()
        .ok_or_else(|| McpRpcError::PreWriteConnect {
            msg: "MCP child stdin unavailable".to_owned(),
        })?;
    let stdout = child
        .take_stdout()
        .ok_or_else(|| McpRpcError::PreWriteConnect {
            msg: "MCP child stdout unavailable".to_owned(),
        })?;
    if let Some(mut stderr) = child.take_stderr() {
        thread::spawn(move || {
            let _ = std::io::copy(&mut stderr, &mut std::io::sink());
        });
    }
    Ok((child, stdin, stdout))
}

fn write_message_bytes(
    stdin: &mut PipedStdin,
    encoded: &[u8],
    framing: FramingMode,
) -> Result<(), McpRpcError> {
    match framing {
        FramingMode::ContentLength => {
            write!(stdin, "Content-Length: {}\r\n\r\n", encoded.len()).map_err(|e| {
                McpRpcError::WritePartialOrFlush {
                    msg: format!("MCP write error: {e}"),
                }
            })?;
            stdin
                .write_all(encoded)
                .map_err(|e| McpRpcError::WritePartialOrFlush {
                    msg: format!("MCP write error: {e}"),
                })?;
        }
        FramingMode::LineDelimited => {
            stdin
                .write_all(encoded)
                .and_then(|()| stdin.write_all(b"\n"))
                .map_err(|e| McpRpcError::WritePartialOrFlush {
                    msg: format!("MCP write error: {e}"),
                })?;
        }
    }
    stdin.flush().map_err(|e| McpRpcError::WritePartialOrFlush {
        msg: format!("MCP flush error: {e}"),
    })
}

fn read_bounded_line<R: std::io::BufRead>(
    reader: &mut R,
    max_bytes: usize,
    limit_name: &'static str,
    lease: &mut McpResponseReservation,
    out: &mut Vec<u8>,
) -> Result<bool, McpRpcError> {
    out.clear();
    loop {
        let available = match reader.fill_buf() {
            Ok(buf) => buf,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => {
                return Err(McpRpcError::PostWriteTransportClosed {
                    msg: format!("MCP read error: {e}"),
                });
            }
        };
        if available.is_empty() {
            return Ok(!out.is_empty());
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            if out.len().saturating_add(take) > max_bytes {
                return Err(McpRpcError::ResourceLimitExceeded {
                    limit: limit_name,
                    max: max_bytes,
                    post_write: true,
                });
            }
            lease.try_grow(take, true)?;
            out.extend_from_slice(&available[..take]);
            reader.consume(take);
            return Ok(true);
        }
        let len = available.len();
        if out.len().saturating_add(len) > max_bytes {
            return Err(McpRpcError::ResourceLimitExceeded {
                limit: limit_name,
                max: max_bytes,
                post_write: true,
            });
        }
        lease.try_grow(len, true)?;
        out.extend_from_slice(available);
        reader.consume(len);
    }
}

fn read_next_message(
    reader: &mut BufReader<PipedStdout>,
    budget: &McpResponseBudget,
) -> Result<Option<(Value, FramingMode)>, McpRpcError> {
    let mut line = Vec::new();
    loop {
        let mut lease = budget.try_reserve(0, true)?;
        if !read_bounded_line(
            reader,
            MAX_MCP_MESSAGE_BYTES,
            "max_mcp_message_bytes",
            &mut lease,
            &mut line,
        )? {
            return Ok(None);
        }
        let trimmed = trim_ascii_whitespace(&line);
        if trimmed.is_empty() {
            continue;
        }
        if !trimmed.starts_with(b"{")
            && !trimmed.starts_with(b"[")
            && let Ok(header_str) = std::str::from_utf8(trimmed)
            && parse_header_name_value(header_str).is_some()
        {
            if header_str.len() > MAX_MCP_HEADER_LINE_BYTES {
                return Err(McpRpcError::ResourceLimitExceeded {
                    limit: "max_mcp_header_line_bytes",
                    max: MAX_MCP_HEADER_LINE_BYTES,
                    post_write: true,
                });
            }
            drop(lease);
            return read_content_length_frame(reader, header_str, budget);
        }

        check_json_depth(trimmed, MAX_MCP_JSON_DEPTH)?;
        if let Ok(val) = serde_json::from_slice::<Value>(trimmed) {
            return Ok(Some((val, FramingMode::LineDelimited)));
        }
    }
}

fn read_content_length_frame(
    reader: &mut BufReader<PipedStdout>,
    first_header: &str,
    budget: &McpResponseBudget,
) -> Result<Option<(Value, FramingMode)>, McpRpcError> {
    if first_header.len() > MAX_MCP_HEADER_LINE_BYTES {
        return Err(McpRpcError::ResourceLimitExceeded {
            limit: "max_mcp_header_line_bytes",
            max: MAX_MCP_HEADER_LINE_BYTES,
            post_write: true,
        });
    }
    let mut header_count: usize = 1;
    let mut content_length = parse_content_length_header(first_header, MAX_MCP_MESSAGE_BYTES)?;
    let mut line = Vec::new();
    loop {
        let mut header_lease = budget.try_reserve(0, true)?;
        if !read_bounded_line(
            reader,
            MAX_MCP_HEADER_LINE_BYTES,
            "max_mcp_header_line_bytes",
            &mut header_lease,
            &mut line,
        )? {
            return Ok(None);
        }
        let trimmed = trim_ascii_whitespace(&line);
        if trimmed.is_empty() {
            break;
        }
        header_count = header_count.saturating_add(1);
        if header_count > MAX_MCP_HEADERS {
            return Err(McpRpcError::ResourceLimitExceeded {
                limit: "max_mcp_headers",
                max: MAX_MCP_HEADERS,
                post_write: true,
            });
        }
        let header_str =
            std::str::from_utf8(trimmed).map_err(|_| McpRpcError::PostWriteProtocolError {
                msg: "Non-UTF-8 MCP framing header.".to_owned(),
            })?;
        if let Some(len) = parse_content_length_header(header_str, MAX_MCP_MESSAGE_BYTES)? {
            if content_length.is_some() {
                return Err(McpRpcError::PostWriteProtocolError {
                    msg: "Duplicate Content-Length header in MCP stdio frame.".to_owned(),
                });
            }
            content_length = Some(len);
        }
    }

    let Some(len) = content_length else {
        return Err(McpRpcError::PostWriteProtocolError {
            msg: "MCP header frame missing Content-Length.".to_owned(),
        });
    };
    let mut lease = budget.try_reserve(0, true)?;
    let mut body = Vec::new();
    let mut limited = reader.take(len as u64);
    let mut chunk = [0u8; READ_CHUNK_BYTES];
    while body.len() < len {
        let wanted = (len - body.len()).min(chunk.len());
        match limited.read(&mut chunk[..wanted]) {
            Ok(0) => {
                return Err(McpRpcError::PostWriteTransportClosed {
                    msg: "MCP framed body ended prematurely.".to_owned(),
                });
            }
            Ok(n) => {
                lease.try_grow(n, true)?;
                body.extend_from_slice(&chunk[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                return Err(McpRpcError::PostWriteTransportClosed {
                    msg: format!("MCP framed body read error: {e}"),
                });
            }
        }
    }
    check_json_depth(&body, MAX_MCP_JSON_DEPTH)?;
    let val = serde_json::from_slice::<Value>(&body).map_err(|e| {
        McpRpcError::PostWriteProtocolError {
            msg: format!("Invalid framed JSON-RPC payload: {e}"),
        }
    })?;
    Ok(Some((val, FramingMode::ContentLength)))
}

fn trim_ascii_whitespace(mut bytes: &[u8]) -> &[u8] {
    while let Some(first) = bytes.first() {
        if first.is_ascii_whitespace() {
            bytes = &bytes[1..];
        } else {
            break;
        }
    }
    while let Some(last) = bytes.last() {
        if last.is_ascii_whitespace() {
            bytes = &bytes[..bytes.len() - 1];
        } else {
            break;
        }
    }
    bytes
}
