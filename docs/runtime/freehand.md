# Foundational Freehand harness (`freehand.rs`)

`crates/openagent-runtime/src/freehand.rs` (6,183 lines, 38 unit tests) is the sole active execution loop in `openagent-desktop`. It combines a minimal prompt and native host `bash` execution with editable transcript memory, host budgets, and optional extension dispatch.

## Core architecture

1. Minimal descriptive system prompt (`FREEHAND_SYSTEM_PROMPT`) without mandatory task-solving workflows.
2. Native host `bash(command, timeout_s?)` execution with model-controlled timeouts (`1..=86400`, default `120`).
3. Model-editable, provider-native JSON conversation transcript at `$FREEHAND_SESSION/transcript.json` with validation, `.bak` snapshots, and automatic revert on malformed edits or HTTP 400/422 rejection.
4. Informational `[harness]` telemetry footer reporting turn, context tokens, cumulative input/output/cached tokens, cost, and elapsed minutes.

Two optional, model-controlled core extensions are registered alongside `bash` in `crates/openagent-runtime/src/tools.rs::tool_definitions_json()`:

- `update_plan(steps)` updates the visible task checklist and emits `AgentEvent::PlanUpdate`.
- `spawn_subagent(role, task, mode?)` launches a bounded, non-recursive subagent restricted to `bash` (`read_only` default or isolated git worktree `write` mode), emitting `AgentEvent::SubagentUpdate`.

## Dynamic extension snapshot (`FreehandExtensions`)

`FreehandTurnConfig` accepts `extensions: Option<FreehandExtensions>` (built by `apps/desktop/src/extensions.rs::build_freehand_extensions()`):

- `mcp_servers: Vec<McpServerConfig>` and `mcp_statuses: Vec<McpServerStatus>`
- `mcp_pool: Option<Arc<McpConnectionPool>>`
- `secret_snapshot: BTreeMap<String, String>` (redacted in `Debug`, used for credential injection and exact-value error scrubbing)
- `skills: Vec<SkillInfo>`
- `hooks: Vec<HookConfig>`
- `plugin_permissions: BTreeMap<String, PluginPermissionPolicy>`

When `extensions` contains discovered MCP tools or enabled skills, `run_freehand_turn()` calls `build_extension_tool_definitions()` to attach:

- `mcp__<sanitized_server_id>__<sanitized_tool_name>` routed via `handle_mcp_tool_call()`, gated by `evaluate_mcp_permission()`, executed through `McpConnectionPool::call_tool_with_secrets()`, and scrubbed with `redact_with_values()`.
- A single read-only `load_skill(skill_id, resource?)` tool routed via `handle_load_skill_call()` and `skills::read_skill_resource()` with canonical path and symlink containment.

`freehand_tool_definitions()` and `tool_definitions_json()` remain strictly at the 3 core built-in tools.

## Host execution (`HostShellExecutor`)

`HostShellExecutor::new(config, workspace_root, session_dir)` runs `bash -lc <command>` directly with `current_dir(&workspace_root)` and `FREEHAND_SESSION=<session_dir>`.

- On Windows, `resolve_host_bash()` checks Git for Windows paths before searching `PATH` and skips WSL stubs (`system32\bash.exe`, `sysnative\bash.exe`, `windowsapps\bash.exe`).
- On Unix, it checks `/bin/bash` and then `PATH`.
- Known provider API key env vars (`OPENROUTER_API_KEY`, `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `DEEPSEEK_API_KEY`, `BIFROST_VIRTUAL_KEY`) are stripped.
- Timeout or cancellation terminates the process tree (`taskkill /T /F /PID` on Windows, `child.kill()` on Unix).

## Permission checks and timed hooks

- `bash` calls check `evaluate_permission(..., "bash", ...)` and `classify_tool_risk("bash", ...)` (emits `bash:{first}*` rules and honors legacy `run_command` rules).
- MCP calls check `evaluate_mcp_permission()` and `classify_mcp_tool_risk()` (emits scoped `mcp__<server_id>:<tool_name>` rules).
- `load_skill` runs read-only against enabled skills with strict directory containment.
- When `extensions.hooks` is non-empty, `execute_hooks_with_timeout()` (30 s cap) runs `PreToolUse` and `PostToolUse` around `bash` and MCP calls and `OnTurnEnd` when a turn finishes without tool calls, emitting `AgentEvent::HookExecuted`.
- Bounded subagent guardrails: max 10 turns, max 50,000 tokens (capped by host budget), 90 s timeout, stall guard (2 identical calls), failure streak guard (3 consecutive failures), and no recursion.

## Automated tests (38)

Tests in `freehand.rs` cover the 3-tool prompt contract, timeout clamping, cancellation, editable transcript edits and auto-revert, multimodal pass-through, status footers, budgets, `Ask`/deny and `AllowAlways` rules, `update_plan`, `read_only` and `write` subagent isolation, `freehand_dispatches_load_skill_and_blocks_traversal`, and `freehand_dispatches_mcp_tool_with_permissions_and_hooks`.
