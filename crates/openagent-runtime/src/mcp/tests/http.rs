use super::super::{McpConnectionPool, probe_mcp_server_with_secrets};
use super::io_err;
use crate::secrets::scoped_secret_key;
use openagent_protocol::{
    McpConnectionState, McpServerConfig, McpTransportKind, ToolApprovalDefault,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::thread;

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
        headers: BTreeMap::from([("Authorization".to_owned(), "Bearer ${API_TOKEN}".to_owned())]),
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

    let status = probe_mcp_server_with_secrets(
        &cfg,
        &secrets,
        openagent_protocol::policy::WorkspaceTrust::trusted(0),
    );
    assert_eq!(status.state, McpConnectionState::Connected);
    assert_eq!(status.tools.len(), 1);
    assert_eq!(status.protocol_version.as_deref(), Some("2025-03-26"));

    let pool = McpConnectionPool::new();
    let (res, _) = pool
        .call_tool_with_secrets(&cfg, "hello", json!({}), &secrets, None)
        .map_err(io_err)?;
    assert_eq!(res, "sse-ok;sid=true");
    let _ = server.join();
    Ok(())
}
