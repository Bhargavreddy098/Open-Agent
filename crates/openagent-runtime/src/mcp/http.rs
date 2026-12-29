//! Streamable HTTP JSON-RPC 2.0 transport helpers for MCP servers.
//!
//! **Known limitation (`HR2-5`):** Blocking `reqwest::blocking::Client` HTTP
//! MCP requests (up to `300s`) cannot be aborted instantaneously on cancel or
//! policy revocation until Phase 6 migrates this transport off blocking
//! `reqwest`. Pre-send cancellation and policy-epoch checks run immediately
//! before `req.send()`, and pool shutdown uses `try_lock()` so busy HTTP slots
//! never stall shutdown.

use super::PREFERRED_PROTOCOL_VERSION;
use super::limits::{
    MAX_MCP_JSON_DEPTH, MAX_MCP_MESSAGE_BYTES, McpResponseBudget, McpRpcError, check_json_depth,
};
use crate::gateway::handle::CancelHandle;
use crate::session::freehand::policy_gate::PolicyEpochGate;
use openagent_protocol::policy::PolicyGeneration;
use reqwest::blocking::{Client, Response};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Read as _;
use std::time::Duration;

const READ_CHUNK_BYTES: usize = 8 * 1024;

pub(super) fn build_http_client(timeout: Duration) -> Result<Client, McpRpcError> {
    Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .map_err(|e| McpRpcError::PreWriteConnect {
            msg: format!("Failed to build HTTP MCP client: {e}"),
        })
}

pub(super) fn http_initialize(
    client: &Client,
    url: &str,
    headers: &BTreeMap<String, String>,
    session_id: Option<&str>,
    budget: &McpResponseBudget,
    cancel: Option<&CancelHandle>,
) -> Result<(Value, Option<String>), McpRpcError> {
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
    let (payload, sid) = http_post_jsonrpc_checked(
        client,
        url,
        headers,
        session_id,
        &init_body,
        1,
        budget,
        PolicyGeneration::initial(),
        None,
        cancel,
        || Ok(()),
    )?;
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
) -> Result<(), McpRpcError> {
    let encoded = serde_json::to_vec(body).map_err(|e| McpRpcError::PreWriteSerialize {
        msg: format!("HTTP MCP serialize failed: {e}"),
    })?;
    let mut req = client
        .post(url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(encoded);
    if let Some(sid) = session_id {
        req = req.header("Mcp-Session-Id", sid);
    }
    for (k, v) in headers {
        if !k.trim().is_empty() {
            req = req.header(k.trim(), v.as_str());
        }
    }
    let _ = req.send().map_err(|e| map_reqwest_send_error(&e))?;
    Ok(())
}

pub(super) fn http_post_jsonrpc(
    client: &Client,
    url: &str,
    headers: &BTreeMap<String, String>,
    session_id: Option<&str>,
    body: &Value,
    expected_id: u64,
    budget: &McpResponseBudget,
) -> Result<(Value, Option<String>), McpRpcError> {
    http_post_jsonrpc_checked(
        client,
        url,
        headers,
        session_id,
        body,
        expected_id,
        budget,
        PolicyGeneration::initial(),
        None,
        None,
        || Ok(()),
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn http_post_jsonrpc_checked(
    client: &Client,
    url: &str,
    headers: &BTreeMap<String, String>,
    session_id: Option<&str>,
    body: &Value,
    expected_id: u64,
    budget: &McpResponseBudget,
    pinned_generation: PolicyGeneration,
    policy_gate: Option<&PolicyEpochGate>,
    cancel: Option<&CancelHandle>,
    on_before_dispatch: impl FnOnce() -> Result<(), McpRpcError>,
) -> Result<(Value, Option<String>), McpRpcError> {
    let encoded = serde_json::to_vec(body).map_err(|e| McpRpcError::PreWriteSerialize {
        msg: format!("HTTP MCP serialize failed: {e}"),
    })?;
    let mut req = client
        .post(url)
        .header("Content-Type", "application/json")
        .header("Accept", "application/json, text/event-stream")
        .body(encoded);
    if let Some(sid) = session_id {
        req = req.header("Mcp-Session-Id", sid);
    }
    for (k, v) in headers {
        if !k.trim().is_empty() {
            req = req.header(k.trim(), v.as_str());
        }
    }

    if cancel.is_some_and(CancelHandle::is_cancelled) {
        return Err(McpRpcError::Cancelled);
    }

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

    on_before_dispatch()?;

    let resp = req.send().map_err(|e| map_reqwest_send_error(&e))?;
    let status = resp.status();
    if status.is_redirection() {
        return Err(McpRpcError::PostWriteProtocolError {
            msg: format!("HTTP MCP redirect ({status}) rejected."),
        });
    }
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

    let body_bytes = read_bounded_http_body(resp, MAX_MCP_MESSAGE_BYTES, budget)?;
    if !status.is_success() {
        let preview: String = String::from_utf8_lossy(&body_bytes)
            .chars()
            .take(240)
            .collect();
        return Err(McpRpcError::PostWriteProtocolError {
            msg: format!("HTTP {status}: {preview}"),
        });
    }

    let payload = if content_type.contains("text/event-stream") {
        parse_sse_jsonrpc_response(&body_bytes, expected_id)?
    } else {
        parse_json_response(&body_bytes, expected_id)?
    };
    if let Some(err) = payload.get("error") {
        let code = err.get("code").and_then(Value::as_i64);
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .map_or_else(|| err.to_string(), str::to_owned);
        return Err(McpRpcError::RemoteError { code, msg });
    }
    Ok((payload, new_sid))
}

fn map_reqwest_send_error(err: &reqwest::Error) -> McpRpcError {
    let msg = format!("HTTP MCP request failed: {err}");
    if err.is_timeout() {
        McpRpcError::PostWriteTimeout { msg }
    } else if err.is_connect() {
        McpRpcError::PreWriteConnect { msg }
    } else if err.is_redirect() {
        McpRpcError::PostWriteProtocolError { msg }
    } else {
        // Covers `err.is_body()` and any unclassified post-request transport error conservatively.
        McpRpcError::PostWriteTransportClosed { msg }
    }
}

fn read_bounded_http_body(
    mut resp: Response,
    max_bytes: usize,
    budget: &McpResponseBudget,
) -> Result<Vec<u8>, McpRpcError> {
    if let Some(cl) = resp.content_length()
        && usize::try_from(cl).is_ok_and(|len| len > max_bytes)
    {
        return Err(McpRpcError::ResourceLimitExceeded {
            limit: "max_mcp_message_bytes",
            max: max_bytes,
            post_write: true,
        });
    }
    let mut lease = budget.try_reserve(0, true)?;
    let mut out = Vec::new();
    let mut chunk = [0u8; READ_CHUNK_BYTES];
    loop {
        match resp.read(&mut chunk) {
            Ok(0) => return Ok(out),
            Ok(n) => {
                if out.len().saturating_add(n) > max_bytes {
                    return Err(McpRpcError::ResourceLimitExceeded {
                        limit: "max_mcp_message_bytes",
                        max: max_bytes,
                        post_write: true,
                    });
                }
                lease.try_grow(n, true)?;
                out.extend_from_slice(&chunk[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                return Err(McpRpcError::PostWriteTimeout {
                    msg: format!("Timed out reading HTTP MCP response: {e}"),
                });
            }
            Err(e) => {
                return Err(McpRpcError::PostWriteTransportClosed {
                    msg: format!("Failed reading HTTP MCP response: {e}"),
                });
            }
        }
    }
}

fn parse_json_response(body: &[u8], expected_id: u64) -> Result<Value, McpRpcError> {
    check_json_depth(body, MAX_MCP_JSON_DEPTH)?;
    let val =
        serde_json::from_slice::<Value>(body).map_err(|e| McpRpcError::PostWriteProtocolError {
            msg: format!("Invalid JSON-RPC HTTP response: {e}"),
        })?;
    let Some(resp_id) = val.get("id").and_then(Value::as_u64) else {
        return Err(McpRpcError::PostWriteProtocolError {
            msg: format!(
                "HTTP MCP JSON response is missing a valid integer id (expected {expected_id})."
            ),
        });
    };
    if resp_id != expected_id {
        return Err(McpRpcError::PostWriteProtocolError {
            msg: format!(
                "HTTP MCP JSON response id mismatch: expected {expected_id}, got {resp_id}."
            ),
        });
    }
    Ok(val)
}

fn parse_sse_jsonrpc_response(body: &[u8], expected_id: u64) -> Result<Value, McpRpcError> {
    let text = std::str::from_utf8(body).map_err(|_| McpRpcError::PostWriteProtocolError {
        msg: "HTTP MCP SSE stream was not valid UTF-8.".to_owned(),
    })?;
    for line in text.lines() {
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            continue;
        };
        let payload = data.trim();
        if payload.is_empty() || payload == "[DONE]" {
            continue;
        }
        check_json_depth(payload.as_bytes(), MAX_MCP_JSON_DEPTH)?;
        let val = serde_json::from_str::<Value>(payload).map_err(|e| {
            McpRpcError::PostWriteProtocolError {
                msg: format!("Invalid JSON-RPC payload in SSE stream: {e}"),
            }
        })?;
        if val.get("method").is_some() && val.get("id").is_none() {
            continue;
        }
        let Some(resp_id) = val.get("id").and_then(Value::as_u64) else {
            return Err(McpRpcError::PostWriteProtocolError {
                msg: format!(
                    "HTTP MCP SSE response is missing a valid integer id (expected {expected_id})."
                ),
            });
        };
        if resp_id != expected_id {
            return Err(McpRpcError::PostWriteProtocolError {
                msg: format!(
                    "HTTP MCP SSE response id mismatch: expected {expected_id}, got {resp_id}."
                ),
            });
        }
        return Ok(val);
    }
    Err(McpRpcError::PostWriteProtocolError {
        msg: "SSE stream ended without a matching JSON-RPC response.".to_owned(),
    })
}
