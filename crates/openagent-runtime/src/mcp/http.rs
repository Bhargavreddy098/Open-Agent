//! Streamable HTTP JSON-RPC 2.0 transport helpers for MCP servers.

use super::PREFERRED_PROTOCOL_VERSION;
use reqwest::blocking::Client;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Duration;

pub(super) fn build_http_client(timeout: Duration) -> Result<Client, String> {
    Client::builder()
        .timeout(timeout)
        .build()
        .map_err(|e| format!("Failed to build HTTP MCP client: {e}"))
}

pub(super) fn http_initialize(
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

pub(super) fn http_post_jsonrpc(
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
