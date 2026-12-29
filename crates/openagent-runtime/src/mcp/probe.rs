//! MCP server discovery probes (`initialize` + `tools/list`).

use super::config::{
    collect_secret_values, effective_timeout, resolve_http_headers, status_disconnected,
    status_error,
};
use super::http::{build_http_client, http_initialize, http_post_jsonrpc};
use super::limits::McpResponseBudget;
use super::parse_initialize_capabilities;
use super::stdio::McpStdioSession;
use crate::secrets::redact_with_values;
use openagent_protocol::policy::WorkspaceTrust;
use openagent_protocol::{
    McpConnectionState, McpServerConfig, McpServerStatus, McpToolInfo, McpTransportKind,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::time::Instant;

/// Performs an MCP `initialize` + `tools/list` handshake without external vault secrets.
///
/// Stdio servers fail closed without spawning when `trust` is [`WorkspaceTrust::Untrusted`].
pub fn probe_mcp_server(config: &McpServerConfig, trust: WorkspaceTrust) -> McpServerStatus {
    let empty = BTreeMap::new();
    probe_mcp_server_with_secrets(config, &empty, trust)
}

/// Performs an MCP `initialize` + `tools/list` handshake using a secret vault snapshot.
///
/// Stdio servers fail closed without spawning when `trust` is [`WorkspaceTrust::Untrusted`].
pub fn probe_mcp_server_with_secrets(
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
    trust: WorkspaceTrust,
) -> McpServerStatus {
    if !config.enabled {
        return status_disconnected(config, "Disabled", None);
    }

    match config.transport {
        McpTransportKind::Stdio => probe_stdio_server(config, secrets, trust),
        McpTransportKind::Http | _ => probe_http_server(config, secrets),
    }
}

fn probe_stdio_server(
    config: &McpServerConfig,
    secrets: &BTreeMap<String, String>,
    trust: WorkspaceTrust,
) -> McpServerStatus {
    let secret_values = collect_secret_values(config, secrets);
    if !matches!(trust, WorkspaceTrust::Trusted { .. }) {
        return status_error(
            config,
            "Workspace untrusted",
            None,
            "MCP stdio server blocked: workspace is untrusted.",
            &secret_values,
        );
    }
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
    let budget = McpResponseBudget::default();
    let mut session = match McpStdioSession::spawn(config, secrets, trust, &budget) {
        Ok(s) => s,
        Err(err) => {
            return status_error(
                config,
                "Launch failed",
                None,
                &err.message(),
                &secret_values,
            );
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
    let budget = McpResponseBudget::default();
    let client = match build_http_client(timeout) {
        Ok(c) => c,
        Err(err) => {
            return status_error(config, "HTTP error", None, &err.message(), &secret_values);
        }
    };
    let headers = resolve_http_headers(config, secrets);

    let (init_payload, session_id) =
        match http_initialize(&client, url, &headers, None, &budget, None) {
            Ok(res) => res,
            Err(err) => {
                let latency_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);
                return status_error(
                    config,
                    "Handshake failed",
                    Some(latency_ms),
                    &err.message(),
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
        &budget,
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
        server_version,
        protocol_version,
        plugin_id: config.plugin_id.clone(),
        tools,
        error: None,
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
