# Foundational Freehand harness (`freehand.rs`)

`crates/openagent-runtime/src/freehand.rs` is the sole active execution loop in `openagent-desktop`. It combines a minimal prompt and native host `bash` execution with editable transcript memory, host budgets, and optional extension dispatch.

## Core architecture

1. Minimal descriptive system prompt (`FREEHAND_SYSTEM_PROMPT`) without mandatory task-solving workflows.
2. Native host `bash(command, timeout_s?)` execution with model-controlled timeouts (`1..=86400`, default `120`).
3. Model-editable, provider-native JSON conversation transcript at `$FREEHAND_SESSION/transcript.json` with validation, `.bak` snapshots, and automatic revert on malformed edits or HTTP 400/422 rejection. Model edits that add, remove, modify, or relocate `system` messages are not trusted: `repair_untrusted_system_messages()` restores the leading trusted system region from the harness snapshot after each bash round, keeps every other model edit, and flags the attempt both as a UI harness notice and as a model-visible note on the tool result.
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

`HostShellExecutor::new(config, workspace_root, session_dir)` runs `bash -lc <command>` through the policy-scoped `ProcessService` with `cwd = workspace_root`, `FREEHAND_SESSION=<session_dir>` passed as request-scoped `extra_env`, and an `EffectivePolicy` that carries the baseline host env allowlist (`baseline_host_env_allowlist()`, which excludes provider API keys and other credential-like variables).

- `BashExecutor` has defaulted `execute_with_policy` and `execute_in_context_with_policy` methods; the main-loop bash tool and the subagent bash path call them with the run's resolved policy, adding the subagent worktree and session directory to the read/write roots. `execute` and `execute_in_context` build a default host policy rooted at their workspace root for direct/test callers.
- A policy that forbids host execution returns a denial before any spawn; a policy that requires a sandbox fails closed with `Unavailable` because no sandbox backend is admitted yet.
- On Windows, `resolve_host_bash()` checks Git for Windows paths before searching `PATH` and skips WSL stubs (`system32\bash.exe`, `sysnative\bash.exe`, `windowsapps\bash.exe`).
- On Unix, it checks `/bin/bash` and then `PATH`.
- Timeout or cancellation kills the child and process tree through the service (best-effort `taskkill /T /F` on Windows, terminate/kill on Unix), and stdout/stderr are capped at `max_output_bytes`.

## Permission checks and timed hooks

- `bash` calls check `evaluate_permission(..., "bash", ...)` and `classify_tool_risk("bash", ...)` (emits `bash:{first}*` rules and honors legacy `run_command` rules).
- Session grants are scoped: "Allow session"/"Allow always" insert the exact `bash:<command>` rule, never the bare tool name, and `session_grant_covers()` (matching `tools.rs::match_rule` semantics) upgrades a later `Ask` to `Allow` only when the scoped grant covers the command. A `tool:*` rule can never degrade to tool-wide. The same scoped-grant check applies inside `run_subagent_bash()`.
- MCP calls check `evaluate_mcp_permission()` and `classify_mcp_tool_risk()` (emits scoped `mcp__<server_id>:<tool_name>` rules).
- `load_skill` runs read-only against enabled skills with strict directory containment.
- When `extensions.hooks` is non-empty, `execute_hooks_with_timeout()` (30 s cap) runs `PreToolUse` and `PostToolUse` around `bash` and MCP calls and `OnTurnEnd` when a turn finishes without tool calls, emitting `AgentEvent::HookExecuted`.
- Bounded subagent guardrails: max 10 turns, max 50,000 tokens (capped by host budget), 90 s timeout, stall guard (2 identical calls), failure streak guard (3 consecutive failures), and no recursion.

## Main-loop guardrails and context caps

`run_freehand_turn()` enforces the safety caps carried by `FreehandConfig` (`apps/desktop/src/app.rs` copies the user-facing `AppSettings` guard fields into the config at run start; serde defaults keep old stores loadable). Each violated guard stops the loop with a visible failure reason and finalizes the pending tool batch consistently:

| Guard | `FreehandConfig` field | Default |
| --- | --- | --- |
| Agent turn cap | `max_agent_turns` | 20 |
| Consecutive tool failures | `max_consecutive_tool_failures` | 3 |
| Repeated identical calls | `max_repeated_tool_calls` | 2 |
| Per-turn prompt + completion tokens | `max_turn_tokens` | 200,000 |
| Per-turn wall-clock timebox | `turn_timeout_secs` | 300 |

Context and streaming caps:

- `max_tool_result_chars` (default 16,000, `0` disables) caps bash and MCP results entering the transcript: `cap_tool_result_content()` keeps head plus tail around an explicit `[harness] tool output truncated: ...` marker, so the stored result is provably within the cap. The UI preview path (`preview_with_footer()`, 2,400 chars) is separate and unchanged.
- The streaming client uses a connect timeout only (no total timeout); a stall watchdog based on time since the last chunk (`stream_stall_timeout_secs`, default 180) aborts a stalled stream while polling the cancel flag.
- `reasoning_effort: Option<EffortLevel>` is sent as `"reasoning_effort"` only when `Some`; when `None` the field is omitted so providers that reject it keep working. No UI writer sets it yet (the composer effort pill is inert; see [`../known-gaps.md`](../known-gaps.md)).

## Automated tests

Tests in `freehand.rs` cover the 3-tool prompt contract, timeout clamping, cancellation, editable transcript edits and auto-revert, untrusted system-message repair, multimodal pass-through, status footers, budgets, `Ask`/deny and scoped `AllowSession`/`AllowAlways` grants, the five main-loop guards, tool-result capping, stream completion and stall abort, `reasoning_effort` request inclusion/omission, `update_plan`, `read_only` and `write` subagent isolation, `freehand_dispatches_load_skill_and_blocks_traversal`, and `freehand_dispatches_mcp_tool_with_permissions_and_hooks`.
