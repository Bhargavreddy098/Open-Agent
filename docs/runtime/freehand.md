# Foundational Freehand harness (`freehand.rs`)

`crates/openagent-runtime/src/freehand.rs` is the sole active execution loop in Open-Agent. It uses Freehand as the foundational agent harness architecture:

1. Minimal descriptive system prompt without mandatory task-solving workflows.
2. Native host `bash(command, timeout_s?)` execution with model-controlled timeouts (`1..=86400`, default `120`).
3. Model-editable, provider-native JSON conversation transcript at `$FREEHAND_SESSION/transcript.json` with validation and `.bak` auto-revert.
4. Informational `[harness]` telemetry footer reporting turn, context tokens, cumulative input/output/cached tokens, cost, and elapsed minutes.

Two optional, model-controlled Open-Agent extensions are wired directly into the loop alongside `bash`:

- `update_plan(steps)` — updates the visible task checklist and emits `AgentEvent::PlanUpdate`.
- `spawn_subagent(role, task)` — launches a bounded, non-recursive subagent restricted to `bash` under the active permission policy, emitting `AgentEvent::SubagentUpdate`.

All three tool schemas come from the single registry in `crates/openagent-runtime/src/tools.rs::tool_definitions_json()` (`freehand_tool_definitions()` delegates to it).

## Shared runtime helpers (`agent.rs`)

`crates/openagent-runtime/src/agent.rs` no longer contains a duplicate agent loop (`run_agent_turn` and `AgentTurnConfig` have been removed). It retains shared HTTP/SSE helpers (`normalize_api_base`, `build_client`, `retry_delay`, `apply_auth`, `parse_openai_sse_data`), `fetch_provider_models`, `AgentEvent`, and `run_session_start_hooks`.

## Host execution (`HostShellExecutor`)

`HostShellExecutor::new(config, workspace_root, session_dir)` runs `bash -lc <command>` directly with `current_dir(&workspace_root)` and `FREEHAND_SESSION=<session_dir>`.

- On Windows, `resolve_host_bash()` checks Git for Windows paths before searching `PATH` and skips WSL stubs (`system32\bash.exe`, `sysnative\bash.exe`, `windowsapps\bash.exe`).
- On Unix, it checks `/bin/bash` and then `PATH`.
- Known provider API key env vars (`OPENROUTER_API_KEY`, `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`, `DEEPSEEK_API_KEY`, `BIFROST_VIRTUAL_KEY`) are stripped.
- `SettingsView` → Environment dynamically displays the resolved `bash` runtime path and the active three built-in tools from `openagent_runtime::builtin_tools()`.
- Timeout or cancellation terminates the process tree (`taskkill /T /F /PID` on Windows, `child.kill()` on Unix).

## Permission checks and events

- `bash` calls are checked against `evaluate_permission(..., "bash", ...)` and `classify_tool_risk("bash", ...)` (emits `bash:{first}*` allow rules and continues to honor legacy `run_command` rules).
- After each `bash` execution, `AgentEvent::WorkspaceMutated` is emitted so Inspector file/Git panels stay fresh.
- `update_plan` and `spawn_subagent` are read-only at dispatch (`is_read_only_tool`); subagent `bash` calls are still strictly gated by `evaluate_permission(..., "bash", ...)` and reject calls that require interactive approval (`Ask`).
- Bounded subagent guardrails: max 10 turns, max 50,000 tokens (capped by host budget when set), 90s timeout, stall guard (2 identical calls), failure streak guard (3 consecutive failures), and no recursion.

## Verification tests

`freehand.rs` tests cover the three-tool schema and descriptive prompt, timeout clamping, cancellation, editable transcript edits and malformed/HTTP-400 auto-revert, multimodal pass-through, status footer formatting, non-stall-aborted repeated parent `bash` calls, host budgets, `Ask`/deny and `AllowAlways` (`bash:cargo*`) rules, `update_plan`, and bounded `spawn_subagent` execution/recursion/stall/permission/token/max-step limits.
