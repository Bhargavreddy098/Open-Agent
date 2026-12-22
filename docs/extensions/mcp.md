# MCP runtime (`mcp.rs`)

`crates/openagent-runtime/src/mcp.rs` (1,522 lines) implements probing and persistent pooled tool execution for Model Context Protocol (MCP) servers over **stdio** and **Streamable HTTP** JSON-RPC 2.0. It is managed alongside plugins in **Settings -> Plugins & MCP** and inside **Settings -> OpenAI Plugins** for marketplace installs.

For plugin manifests, catalog entries, and lifecycle management, see [`plugins-and-openai-marketplace.md`](plugins-and-openai-marketplace.md).

## Transport support

| Transport | `probe_mcp_server_with_secrets` | `McpConnectionPool::call_tool_with_secrets` |
| --- | --- | --- |
| `McpTransportKind::Stdio` | Spawns child (`CREATE_NO_WINDOW` on Windows), negotiates `protocolVersion` (`2025-03-26` preferred), runs `tools/list`, returns discovered schemas, and shuts down the probe child. | Persistent session with per-server locking (`Arc<Mutex<ServerSlot>>`), real wall-clock timeouts (`config.timeout_ms`, clamped `50..=300_000` ms, 5 s cold-start floor on `initialize`), `Content-Length` and line-delimited framing, and one respawn retry on non-timeout transport failure. |
| `McpTransportKind::Http` | Posts `initialize`, `notifications/initialized`, and `tools/list` with `Mcp-Session-Id` tracking and `${ENV_VAR}` header interpolation from `SecretStore`. | Reuses `Mcp-Session-Id`, supports `application/json` and `text/event-stream` SSE replies, enforces `config.timeout_ms`, and scrubs errors with `redact_with_values()`. |

Timed-out calls kill the hung child process immediately and do not blindly retry non-idempotent tool calls.

## Credential injection and redaction

- `secret_env_refs` declares environment variable names resolved at spawn or request time from `SecretStore` (`plugin:<plugin_id>:<ENV>`, `mcp:<server_id>:<ENV>`, exact key, or process env fallback). Raw credential values are never written to `store.json`.
- Returned error strings pass through `redact_with_values()`, which covers token prefixes (`sk-`, `ghp_`, `github_pat_`, `glpat-`, `figd_`, `xoxb-`, `ntn_`, `lin_api_`, `tvly-`, `AIza`, and `Bearer `) plus exact vault values.
- `config_fingerprint()` hashes resolved secret values so rotating a credential refreshes pooled sessions automatically.

## Freehand wiring, naming, and permissions

- `build_extension_tool_definitions()` in `tools.rs` exposes discovered tools as `mcp__<sanitized_server_id>__<sanitized_tool_name>` with deterministic collision suffixes and `[MCP: <server_name>]` descriptions.
- `run_freehand_turn()` dispatches resolved MCP calls through `McpConnectionPool::call_tool_with_secrets()` and emits `AgentEvent::ToolUpdate` with `ToolCallCategory::Mcp`.
- `evaluate_mcp_permission()` enforces plugin `denied_tools`, `Plan` mode, server or plugin `default_policy`, `Bypass`, session allowlist (`mcp__<id>:*` or exact slug), persistent allow rules, and plugin `allowed_tools` before defaulting to `Ask`.
- Discovered tools are cached on `McpServerConfig::cached_tools` after successful handshakes.

## Automated tests

- `mcp::tests::pool_reuses_session_and_recovers_after_child_exit`
- `mcp::tests::stdio_enforces_real_timeout_and_injects_secrets`
- `mcp::tests::pool_executes_different_servers_concurrently`
- `mcp::tests::stdio_supports_content_length_framing`
- `mcp::tests::streamable_http_supports_json_sse_auth_and_session_id`
- `freehand::tests::freehand_dispatches_mcp_tool_with_permissions_and_hooks`
