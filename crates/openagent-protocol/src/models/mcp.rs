//! MCP transport, server configuration, tool discovery, and status models.

use crate::extensions::ToolApprovalDefault;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Transport protocol for an MCP server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum McpTransportKind {
    /// Local stdio subprocess.
    #[default]
    Stdio,
    /// Remote streamable HTTP endpoint.
    Http,
}

/// Connection lifecycle state of an MCP server.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum McpConnectionState {
    /// Not yet connected.
    #[default]
    Disconnected,
    /// Executing JSON-RPC `initialize` handshake.
    Connecting,
    /// Connected and serving tools.
    Connected,
    /// Connection or handshake failed.
    Error,
}

/// Tool schema metadata discovered from a connected MCP server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolInfo {
    /// Tool name exposed by the MCP server.
    pub name: String,
    /// Human-readable description.
    #[serde(default)]
    pub description: String,
    /// Optional JSON schema object describing input parameters.
    #[serde(default)]
    pub input_schema: serde_json::Value,
}

/// Configured MCP server entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerConfig {
    /// Server identifier.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Transport protocol.
    #[serde(default)]
    pub transport: McpTransportKind,
    /// Executable command for stdio transport.
    #[serde(default)]
    pub command: String,
    /// Command-line arguments for stdio transport.
    #[serde(default)]
    pub args: Vec<String>,
    /// Optional environment variables passed to the stdio subprocess.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Static HTTP headers sent with Streamable HTTP requests (`${ENV}` resolved from vault).
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    /// Credential environment variable names resolved from `SecretStore` at runtime.
    #[serde(default)]
    pub secret_env_refs: Vec<String>,
    /// Endpoint URL for streamable HTTP transport.
    #[serde(default)]
    pub url: String,
    /// Whether the server is enabled.
    #[serde(default)]
    pub enabled: bool,
    /// Handshake/request timeout in milliseconds.
    #[serde(default = "default_mcp_timeout_ms")]
    pub timeout_ms: u64,
    /// Owning plugin identifier when managed by an installed plugin.
    #[serde(default)]
    pub plugin_id: Option<String>,
    /// Default approval policy for tools exposed by this server.
    #[serde(default)]
    pub default_policy: ToolApprovalDefault,
    /// Last discovered tool metadata cached from a live probe.
    #[serde(default)]
    pub cached_tools: Vec<McpToolInfo>,
}

const fn default_mcp_timeout_ms() -> u64 {
    15_000
}

/// Runtime status snapshot for an MCP server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpServerStatus {
    /// Server identifier.
    pub id: String,
    /// Server display name.
    pub name: String,
    /// Current connection status label.
    pub status: String,
    /// Typed connection lifecycle state.
    #[serde(default)]
    pub state: McpConnectionState,
    /// Handshake round-trip latency in milliseconds.
    #[serde(default)]
    pub latency_ms: Option<u64>,
    /// Reported server version from MCP `initialize` response.
    #[serde(default)]
    pub server_version: Option<String>,
    /// Negotiated MCP protocol version (e.g. `2025-03-26`).
    #[serde(default)]
    pub protocol_version: Option<String>,
    /// Owning plugin identifier when managed by an installed plugin.
    #[serde(default)]
    pub plugin_id: Option<String>,
    /// Tools discovered from `tools/list`.
    #[serde(default)]
    pub tools: Vec<McpToolInfo>,
    /// Optional error message.
    #[serde(default)]
    pub error: Option<String>,
}
