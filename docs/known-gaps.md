# Verified gaps, partial wiring, and risks

This page records discrepancies verified directly against the current workspace source files. Each entry cites the exact file and symbol.

## Unwired or partial features

| Area | Location | Actual behavior |
| --- | --- | --- |
| Freehand harness | `crates/openagent-runtime/src/freehand.rs`, `apps/desktop/src/app.rs` | `HarnessMode::Freehand`, `FreehandConfig`, and `run_freehand_turn` are implemented and tested, but `apps/desktop` and `features/` never reference or invoke them. |
| HTTP MCP transport | `crates/openagent-runtime/src/mcp.rs` | `McpTransportKind::Http` returns stubbed `Disconnected` on probe and an error on `call_tool`. Only `Stdio` works. |
| `System` theme | `crates/openagent-theme/src/lib.rs` | `ThemeAppearance::System` falls through to `ThemeMode::Light` in `apply_appearance()` and toggles to `Dark`. |
| `ExecutionEnv` pills | `features/chat/src/chat_view.rs` | `Local`, `Worktree`, `Ssh`, and `Cloud` pills only mutate private `self.env`; no getter, setter, or callback exists. |
| Browser `Preview` | `features/inspector/src/inspector_view.rs` | Opens URLs in the external OS browser via `cx.open_url()`; there is no embedded webview. |
| `SideQuestion` | `features/inspector/src/inspector_view.rs`, `apps/desktop/src/app.rs` | Forwards `[Side question] <text>` to the main chat transcript and never displays replies inside the inspector. |
| `AutomationKind::Command` | `apps/desktop/src/app.rs` | Sends `"Run \`<payload>\` and summarize the result accurately."` to the LLM instead of running the command directly. |
| `HookExecuted` event | `apps/desktop/src/app.rs` | `apply_agent_event` matches `AgentEvent::HookExecuted(_)` as a no-op. |
| Hook trigger selector | `features/settings/src/settings_view.rs`, `apps/desktop/src/app.rs` | `add_hook` hardcodes `HookTrigger::PostToolUse`. No UI selector exists for `PreToolUse`, `OnSessionStart`, or `OnTurnEnd`. |
| Git header counts | `apps/desktop/src/app.rs` | `self.changed_files` and `self.active_branch` are never updated from git snapshots, so title bar git pill counts and `SessionCheckpoint.dirty_files` stay `0`. |
| Workspace switching | `apps/desktop/src/app.rs` | `pick_workspace_folder` omits `rescan_skills(cx)`. None of `pick_workspace_folder`, `open_workspace_path`, or `select_workspace` reload project `AGENTS.md` into `SettingsView`. |
| Session switching | `apps/desktop/src/app.rs` | `active_subagents` is not cleared on `create_new_session` or `select_session`. |
| Provider management | `apps/desktop/src/app.rs` | `send_prompt` always uses `providers.first()`, `fetch_models_for_provider` overwrites the global `models` list, and `delete_provider` leaves `models` and `default_model` populated. |
| Settings input hydration | `features/settings/src/settings_view.rs` | `set_data` does not sync `max_turns_input` or `system_prompt_input` text from persisted `AppSettings`. `workspace_agents_md` is stored and never read. `dpapi_active` has no setter. |
| Palette navigation | `apps/desktop/src/dialogs/palette.rs` | No Up/Down arrow navigation or highlighted index (`Enter` always runs index `0`). `Preview`, `SideQuestion`, and 6 of 11 settings sections are omitted. |
| Unused public exports | `git.rs`, `mcp.rs`, `secrets.rs`, `store.rs` | `remove_worktree`, `stage_file`, `unstage_file`, `shutdown_default_mcp_pool`, `LocalStore::delete_session`, and `SecretStore::reload` / `is_dpapi_active` have no callers outside their crate. |

## Security and robustness findings

| Area | Location | Detail |
| --- | --- | --- |
| Feature shell spawn | `features/inspector/src/inspector_view.rs` | Runs `Command::new("powershell.exe")` / `Command::new("sh")` directly. `scripts/guardrails/arch-check.mjs` only scans for `Command::new("git")`. |
| Feature direct file I/O | `features/inspector/src/inspector_view.rs` | `Editor` uses `std::fs::read_to_string` and `std::fs::write` directly instead of routing through `resolve_contained_path`. |
| Relative symlink check | `crates/openagent-runtime/src/tools.rs` | `resolve_contained_path` checks relative paths syntactically without canonicalizing existing symlinks inside the workspace. |
| `SecretStore` `Debug` | `crates/openagent-runtime/src/secrets.rs` | Derives `#[derive(Debug)]`, so `{:?}` prints raw `keys`. |
| `redact_secrets` early break | `crates/openagent-runtime/src/secrets.rs` | Breaks out of prefix loop if a prefix match has fewer than 8 key chars, skipping later secrets with that same prefix. Only covers `sk-or-v1-`, `sk-or-`, `sk-bf-`, and `sk-`. |
| Plain API key field | `features/settings/src/settings_view.rs` | `provider_api_key` uses an unmasked `InputState`. |
| Unbounded subprocesses | `tools.rs`, `git.rs`, `mcp.rs`, `agent.rs`, `secrets.rs` | No wall-clock timeouts on `run_command`, `git`, `execute_hooks`, DPAPI PowerShell calls, or stdio MCP reads (`config.timeout_ms` is ignored). |
| Global MCP mutex | `crates/openagent-runtime/src/mcp.rs` | `McpConnectionPool` holds its `Mutex` across spawn, handshake, call, and retry, serializing calls across all servers. |
| UTF-8 byte slice | `features/inspector/src/inspector_view.rs` | `task_label` slices `&trimmed[..40]` by byte index, which can panic on multi-byte UTF-8 characters. |
| Composer streaming Enter | `features/chat/src/chat_view.rs` | `submit_draft` does not guard against `self.streaming`. |
| Shutdown cleanup | `apps/desktop/src/app.rs` | `OpenAgentShell::drop` shuts down `mcp_pool` without setting `cancel_flag` or sending `Deny` on `permission_tx`. |
| Windows worktree `is_current` | `crates/openagent-runtime/src/git.rs` | `root.canonicalize()` yields `\\?\C:\...`, which may not match Git's `C:/...` output. |
| Double `git status` | `crates/openagent-runtime/src/git.rs` | `read_git_inspector_snapshot` runs `git status --short --branch` and then calls `read_git_status_full`, which runs it again. |
| `default_data_dir` vs `user_home_dir` | `store.rs`, `skills.rs` | `store.rs` checks `APPDATA` then `HOME`; `skills.rs` checks `USERPROFILE` then `HOME`. |
| `streaming` re-renders | `apps/desktop/src/app.rs` | The 16 ms pump calls `sync_views(cx)` on every tick that drains events, cloning full collections into all four views. |
| `OpenAgentTokens::smoke` | `crates/openagent-theme/src/lib.rs` | Defined for both themes but unmapped in `apply_appearance()`. |
| `ContextMetrics::default()` | `crates/openagent-protocol/src/models.rs` | Returns `limit_tokens: 0` while serde default is `128_000`. |
| `Freehand` test assertion | `crates/openagent-runtime/src/freehand.rs` | `container_executor_builds_scoped_container_command` checks `"sk-or-v1-testsecret123456"` instead of fixture `"sk-or-v1-secret123456"` and duplicates `"hunter2"`. |
| Monolithic files | `scripts/guardrails/file-size.mjs` | 8 `.rs` files exceed the 800-line monitor threshold (`inspector_view.rs` 2,869, `app.rs` 2,422, `settings_view.rs` 2,297, `freehand.rs` 2,215, `agent.rs` 2,051, `chat_view.rs` 1,453, `models.rs` 1,038, `tools.rs` 1,025). |

## Stale doc comments in source code

These source comments describe an older server/SQLite/web architecture that does not match the standalone desktop implementation:

- `crates/openagent-protocol/src/lib.rs`: calls the crate "Layer 1" (`AGENTS.md` calls `crates/` Tier 3).
- `crates/openagent-protocol/src/models.rs`: references "openagent server", `GET /v1/bootstrap`, "SQLite database file path", "OS keychain", and HTTP `BearerToken` headers.
- `crates/openagent-protocol/src/settings.rs`: references "backend SQLite store" and "backend".
- `crates/openagent-protocol/src/stream.rs`: references `opencode serve`, `GET /v1/events`, and a "loopback SSE stream".
- `crates/openagent-theme/src/lib.rs`: references `apps/web/src/components/TitleBar.tsx`.
- `crates/openagent-runtime/src/store.rs`: describes `now_ms()` as "monotonic" (it uses `SystemTime::now()`).
- `crates/openagent-runtime/src/git.rs`: `read_git_diff` doc says "working tree + staged" (returns one or the other depending on `staged`).
- `apps/desktop/src/dialogs/palette.rs`: `set_items` doc claims it clears stale queries (`prepare_open` does).
