//! Stdio and Streamable HTTP JSON-RPC 2.0 client for Model Context Protocol (MCP) servers.

mod config;
mod http;
mod limits;
mod pool;
mod probe;
mod stdio;

#[cfg(test)]
mod tests;

pub use limits::McpRpcError;
pub use pool::{McpConnectionPool, call_mcp_tool, shutdown_default_mcp_pool};
pub use probe::{probe_mcp_server, probe_mcp_server_with_secrets};

use serde_json::Value;

const PREFERRED_PROTOCOL_VERSION: &str = "2025-03-26";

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
