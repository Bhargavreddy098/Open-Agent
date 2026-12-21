# MCP runtime (`mcp.rs`)

`crates/openagent-runtime/src/mcp.rs` (654 lines) implements probing and pooled tool execution for Model Context Protocol (MCP) servers over stdio JSON-RPC 2.0. It is configured in **Settings -> MCP Runtime** and persisted in `store.json` under `mcpServers`.

## Transport support

| Transport | `probe_mcp_server` | `McpConnectionPool::call_tool` |
| --- | --- | --- |
| `McpTransportKind::Stdio` | Fully implemented. Spawns child, runs `initialize`, `notifications/initialized`, `tools/list`, then kills child. | Fully implemented with persistent session pooling and one transport-error retry. |
| `McpTransportKind::Http` | Stubbed. Returns `Disconnected` with `"Missing HTTP endpoint URL."` or `"Streamable HTTP handshake requires live server probe."`. | Returns `Err("Only stdio MCP tool invocation is currently supported.")`. |

No auth headers or tokens are supported. For stdio children, only `config.env` key-value pairs are forwarded via `cmd.env(k, v)`. No `CREATE_NO_WINDOW` flag or command allowlist is applied.

## Protocol framing and constants

- Protocol version is hardcoded to `"2024-11-05"` in both `probe_stdio_server` and `McpStdioSession::initialize`. Server-returned `protocolVersion` is not negotiated or validated.
- Client info is hardcoded to `{ "name": "openagent", "version": "2.0.0" }` with empty capabilities `{}`.
- Framing is newline-delimited JSON-RPC 2.0 only (`Content-Length` framing is not supported).
- `config.timeout_ms` (default `15_000`) is stored in config but **ignored** at runtime. `json_rpc_roundtrip` bounds waits solely by reading at most **32 stdout lines** looking for a matching numeric `id`. If a child hangs without writing or closing stdout, `read_line` blocks indefinitely.
- There is no `tools/list` result cache; only persistent stdio child processes are pooled.

## Connection pool (`McpConnectionPool`)

`McpConnectionPool` holds `sessions: Mutex<HashMap<String, McpStdioSession>>`. `Drop` calls `shutdown_all()`, killing and waiting every child process. Poisoned mutexes recover via `poisoned.into_inner()`.

```mermaid
sequenceDiagram
    participant Agent as agent.rs
    participant Pool as McpConnectionPool
    participant Child as Stdio MCP child

    Agent->>Pool: call_tool(config, tool_name, args)
    Pool->>Pool: Lock mutex, compute session_key and config_fingerprint
    alt Existing alive session with matching fingerprint
        Pool->>Child: tools/call (id = next_id)
    else Missing, stale fingerprint, or exited
        Pool->>Child: Spawn, initialize (id=1), notifications/initialized
        Pool->>Child: tools/call (id = next_id)
    end
    alt McpRpcError::Transport (write/EOF/>32 lines)
        Pool->>Child: Drop old session (kill + wait)
        Pool->>Child: Respawn, initialize, retry tools/call once
    else McpRpcError::Remote
        Pool-->>Agent: Return error immediately (no retry)
    end
    Pool-->>Agent: Return (extracted_text, elapsed_ms)
```

Key behaviors:

- **Keying and invalidation.** `session_key` uses trimmed `config.id` when non-empty, otherwise `command|args` joined with `\x1f`. `config_fingerprint` hashes `command`, `args`, `url`, and `env`. Any fingerprint change or dead child (`try_wait()` not `Ok(None)`) drops and replaces the session.
- **Retry policy.** Only `McpRpcError::Transport` triggers one automatic respawn and retry. JSON-RPC `error` payloads (`McpRpcError::Remote`) return immediately without retrying.
- **Lock scope.** The pool mutex stays locked across spawn, `initialize`, `tools/call`, and retry, so concurrent tool calls on one pool serialize across all MCP servers.
- **Global fallback.** `call_mcp_tool()` delegates to `DEFAULT_MCP_POOL: OnceLock<McpConnectionPool>`. `shutdown_default_mcp_pool()` shuts it down (currently unused externally; `OpenAgentShell` owns and drops its own `Arc<McpConnectionPool>`).
- **Result extraction.** Joins `result.content[].text` with `"\n"`. If empty or absent, returns `result.to_string()`, or `"(empty result)"` when `result` is missing.

## Tool naming and routing

`tool_definitions_with_mcp()` in `tools.rs` exposes discovered tools as `mcp__<sanitized_server_name>__<sanitized_tool_name>` with description prefix `"[MCP: <server_name>]"`. During execution, `resolve_mcp_target()` in `agent.rs` maps the slug back to `(McpServerStatus, McpToolInfo)` and looks up `McpServerConfig` by `id`.

Because MCP tool names are not in `is_read_only_tool()`, they follow the active permission mode (defaulting to `Ask` unless allowed by mode, session, or rule).

## Probing (`probe_mcp_server`)

Probing disabled servers returns `Disconnected` (`"Disabled"`). Probing stdio servers checks for a non-empty `command`, spawns a temporary child, runs `initialize` (id `1`), extracts `serverInfo.version`, sends `notifications/initialized`, sends `tools/list` (id `2`), parses `result.tools[]`, and **kills and waits** the child. Probing does not populate `McpConnectionPool`.

## Integration test

`mcp.rs` includes `pool_reuses_session_and_recovers_after_child_exit`, which writes an inline Node.js fake MCP server to a temp directory under `%TEMP%\openagent-mcp-test-<id>` and requires `node` on `PATH`. It asserts PID reuse (`initCount == 1`), respawn after a mid-request crash (`crash_once`), subsequent PID reuse, detection and respawn after delayed exit (`die_after`), `probe_mcp_server` returning `Connected` with 1 tool (`echo`), and clean `shutdown_all()`.
