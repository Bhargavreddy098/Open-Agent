# ARCHITECTURE.md

System architecture, crate and file inventory, dependency graph, execution flow, and security boundaries for `openagent` (Rust and GPUI Kit, workspace version `2.0.0`, edition `2024`, MSRV `1.85`, 35 `.rs` files, 21,080 lines of Rust).

For contributor rules, see [`AGENTS.md`](AGENTS.md). For user-facing features, see [`FEATURES.md`](FEATURES.md). For module-level specs, start at [`docs/README.md`](docs/README.md).

## Four-tier workspace layout

The workspace separates extension contracts (`plugins/`), UI feature views (`features/`), foundational libraries and headless runtime (`crates/`), and the host shell (`apps/`).

```mermaid
flowchart TD
    subgraph T4["Tier 4: apps/ (Host Shell)"]
        desktop["openagent-desktop (bin: openagent)"]
    end

    subgraph T2["Tier 2: features/ (Zero Cross-Feature Deps)"]
        workspace["openagent-feature-workspace"]
        chat["openagent-feature-chat"]
        inspector["openagent-feature-inspector"]
        settings["openagent-feature-settings"]
    end

    subgraph T3["Tier 3: crates/ (Foundational Libraries and Runtime)"]
        runtime["openagent-runtime"]
        theme["openagent-theme"]
        protocol["openagent-protocol"]
    end

    subgraph T1["Tier 1: plugins/ (No-Recompile Extensions)"]
        plugins["SKILL.md Skills / MCP Stdio Servers / Shell Hooks"]
    end

    desktop --> workspace
    desktop --> chat
    desktop --> inspector
    desktop --> settings
    desktop --> runtime
    desktop --> theme
    desktop --> protocol

    workspace --> theme
    workspace --> protocol
    chat --> theme
    chat --> protocol
    inspector --> theme
    inspector --> protocol
    settings --> theme
    settings --> protocol

    theme --> protocol
    runtime --> protocol
    runtime -. "discovers / spawns" .-> plugins
```

### Architectural invariants

1. **`openagent-protocol` is the leaf crate.** It depends only on `serde` and `serde_json`.
2. **Feature crates have zero cross-feature or runtime dependencies.** `OpenAgentShell` in `apps/desktop/src/app.rs` mediates interactions through `Rc<dyn Fn(...)>` callbacks and `set_*` methods. Enforced by `scripts/guardrails/arch-check.mjs`.
3. **`openagent-theme` owns raw palette literals.** It configures `gpui_kit::component::Theme` in `apply_appearance()` and exports tokens, icons, and motion helpers.
4. **Tier 1 extensions require no Rust rebuild.** Skills are read from disk, MCP servers run as pooled stdio JSON-RPC 2.0 subprocesses, and hooks run via `powershell.exe` (Windows) or `sh` (POSIX).
5. **No `unsafe` code.** Root `Cargo.toml` sets `unsafe_code = "forbid"`.

## Crate and file inventory

Line counts exclude trailing EOF newline (matching editor line counts). Note that `scripts/guardrails/file-size.mjs` reports +1 per newline-terminated file because it splits on `\r?\n`. Reproduce counts with the command in [`docs/development/guardrails-and-testing.md`](docs/development/guardrails-and-testing.md).

| Tier | Crate | File | Lines | Key exports and role | External deps |
| --- | --- | --- | ---: | --- | --- |
| 4 | `openagent-desktop` | `apps/desktop/src/lib.rs` | 49 | `run_native()`, asset init, global keybindings, `1440x920` window | `gpui-kit` |
| 4 | `openagent-desktop` | `apps/desktop/src/main.rs` | 5 | Thin binary calling `openagent_desktop::run_native()` | none |
| 4 | `openagent-desktop` | `apps/desktop/src/app.rs` | 2,535 | `OpenAgentShell`, actions, callback wiring, 16 ms `mpsc` pump, `sync_views()`, Standard/FREEHAND dispatch, `StatusBar`, `default_automations()` | `gpui-kit` |
| 4 | `openagent-desktop` | `apps/desktop/src/exports.rs` | 9 | Internal re-export index | none |
| 4 | `openagent-desktop` | `apps/desktop/src/dialogs/palette.rs` | 301 | `CommandPaletteView`, `PaletteCommand` (16 variants), `PaletteItem` | `gpui-kit` |
| 4 | `openagent-desktop` | `apps/desktop/src/shell/mod.rs` | 5 | Re-exports 6 GPUI actions from `crate::app` | none |
| 4 | `openagent-desktop` | `apps/desktop/src/dialogs/mod.rs` | 3 | Exports `palette` | none |
| 2 | `openagent-feature-workspace` | `features/workspace/src/title_bar.rs` | 564 | `TitleBar`, `TitleBarProps`, drag spacers, window controls | `gpui-kit` |
| 2 | `openagent-feature-workspace` | `features/workspace/src/sidebar.rs` | 644 | `SidebarView`, session search, workspaces, archive toggle, footer | `gpui-kit` |
| 2 | `openagent-feature-workspace` | `features/workspace/src/lib.rs` | 7 | Re-exports `SidebarView`, `TitleBar`, `TitleBarProps` | none |
| 2 | `openagent-feature-chat` | `features/chat/src/chat_view.rs` | 1,506 | `ChatWorkspaceView`, `AttachedFile`, welcome, composer, transcript, approval card, context bar | `gpui-kit`, `serde_json` |
| 2 | `openagent-feature-chat` | `features/chat/src/tool_cards.rs` | 714 | `render_tool_card()`, `render_plan_timeline()` | `gpui-kit`, `serde_json` |
| 2 | `openagent-feature-chat` | `features/chat/src/lib.rs` | 7 | Re-exports `ChatWorkspaceView` | none |
| 2 | `openagent-feature-inspector` | `features/inspector/src/inspector_view.rs` | 2,869 | `InspectorViewPanel`, `SubagentEntry`, 11 inspector views, direct terminal shell | `gpui-kit` |
| 2 | `openagent-feature-inspector` | `features/inspector/src/lib.rs` | 5 | Re-exports `InspectorViewPanel`, `SubagentEntry` | none |
| 2 | `openagent-feature-settings` | `features/settings/src/settings_view.rs` | 2,673 | `SettingsView` covering all 11 `SettingsSection` views, including harness mode and `FreehandConfig` controls | `gpui-kit` |
| 2 | `openagent-feature-settings` | `features/settings/src/lib.rs` | 5 | Re-exports `SettingsView` | none |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/agent.rs` | 2,051 | `run_agent_turn()`, `AgentTurnConfig`, `AgentEvent`, `fetch_provider_models()`, `normalize_api_base()`, `parse_openai_sse_data()`, `run_session_start_hooks()`, inline subagent runner | `reqwest`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/freehand.rs` | 2,302 | `run_freehand_turn()`, `FreehandTurnConfig`, `BashExecutor`, `HostShellExecutor`, `resolve_host_bash()`, editable `transcript.json` with auto-revert, host token/cost budgets, UI notices | `reqwest`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/tools.rs` | 1,025 | 12 built-in tools, `tool_definitions_with_mcp()`, `evaluate_permission()`, `classify_tool_category()`, `classify_tool_risk()`, `resolve_contained_path()` | `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/mcp.rs` | 654 | `McpConnectionPool`, `probe_mcp_server()`, `call_mcp_tool()`, `shutdown_default_mcp_pool()` | `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/git.rs` | 311 | 12 git helpers including `read_git_inspector_snapshot()`, status, diff, stage, commit, worktrees | std `Command` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/secrets.rs` | 254 | `SecretStore` (Windows DPAPI), `mask_secret()`, `redact_secrets()` | `serde`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/store.rs` | 205 | `LocalStore`, `PersistedData`, `default_data_dir()`, `new_id()`, `now_ms()` | `serde`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/skills.rs` | 181 | `discover_skills()`, `read_skill_instructions()`, `build_active_skills_prompt()`, `parse_frontmatter()` | std `fs` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/context.rs` | 143 | `estimate_tokens()`, `compute_context_metrics()`, `compact_messages()` | none |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/lib.rs` | 189 | Re-exports and 8 unit tests | none |
| 3 | `openagent-theme` | `crates/openagent-theme/src/lib.rs` | 241 | `OpenAgentAssets`, `openagent_mark()`, `OpenAgentTokens`, `apply_appearance()`, `is_dark()`, `subtle_shadow()` | `gpui-kit` |
| 3 | `openagent-theme` | `crates/openagent-theme/src/icons.rs` | 184 | `FileIconTone`, `file_icon_for()`, tool and agent state icon/color helpers | `gpui-kit` |
| 3 | `openagent-theme` | `crates/openagent-theme/src/motion.rs` | 184 | `pulse_dot()`, `live_beacon()`, `agent_state_pill()`, `fade_reveal()`, formatters | `gpui-kit` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/models.rs` | 1,038 | Domain models, `BearerToken`, `ProviderSaveRequest`, MCP, skill, hook, git, checkpoint, subagent, automation, bootstrap types | `serde`, `serde_json` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/settings.rs` | 490 | `AppSettings`, `GatewaySettings`, `FreehandConfig`, `HarnessMode`, `ThemeAppearance`, `PermissionMode`, `EffortLevel`, `InspectorView`, `SettingsSection`, `DiffViewMode` | `serde` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/stream.rs` | 220 | `AgentExecutionState`, `StreamEventKind`, `StreamEvent`, `parse_sse_line()` | `serde`, `serde_json` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/ids.rs` | 95 | `define_id!` macro and 10 typed string newtypes | `serde` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/lib.rs` | 31 | Re-exports public protocol symbols | none |
| 1 | `plugins/` | `plugins/README.md` | 8 | Tier 1 extension contract overview | none |

## Execution flow

`openagent-desktop` runs in-process with no separate HTTP sidecar. `OpenAgentShell::send_prompt()` spawns an OS thread running `agent::run_agent_turn` and drains events on a 16 ms GPUI timer loop.

```mermaid
sequenceDiagram
    actor User
    participant Chat as ChatWorkspaceView
    participant Shell as OpenAgentShell (UI thread)
    participant Worker as std::thread (run_agent_turn)
    participant LLM as OpenAI-compatible SSE API
    participant Tool as tools / mcp / hooks / subagent

    User->>Chat: Submit prompt
    Chat->>Shell: on_send(prompt)
    Shell->>Shell: Expand attachments (<= 24 KiB), snapshot AgentTurnConfig
    Shell->>Worker: Spawn run_agent_turn(config, event_tx, perm_rx, cancel)
    loop Every 16 ms on GPUI executor
        Shell->>Shell: event_rx.try_recv() -> apply_agent_event() -> sync_views()
    end
    loop Up to max_turns (1..=60)
        Worker->>LLM: POST /chat/completions (stream: true)
        LLM-->>Worker: SSE chunks (usage, reasoning, content, tool_calls)
        Worker-->>Shell: Token / Reasoning / StateChange
        alt Tool calls present
            Worker->>Worker: evaluate_permission()
            opt ToolPolicy::Ask
                Worker-->>Shell: PermissionNeeded
                User->>Chat: Allow once / session / always / Deny
                Shell->>Worker: perm_tx.send(decision)
            end
            Worker->>Tool: PreToolUse -> dispatch -> PostToolUse
            Tool-->>Worker: Output / diff / exit code / plan
            Worker-->>Shell: ToolUpdate / PlanUpdate / WorkspaceMutated
        else No tool calls
            Worker->>Tool: OnTurnEnd hooks
            Worker-->>Shell: Completed + Finished
        end
    end
    Shell->>Shell: Persist store.json, clear streaming state
```

### FREEHAND execution path (`HarnessMode::Freehand`)

`OpenAgentShell::send_prompt()` runs direct host FREEHAND mode (`crates/openagent-runtime/src/freehand.rs::run_freehand_turn()` with `HostShellExecutor`) as the sole active desktop execution mode, regardless of any legacy `harnessMode` value in `store.json`. It requires an open project folder (`workspace_root`), creates `<data_dir>/freehand/<session_id>`, and spawns a dedicated OS thread communicating over the shared 16 ms `mpsc` event pump with approval decisions on `perm_rx`. It does not expose a `Standard` / `FREEHAND` mode switcher in Settings -> General.

The FREEHAND loop sends raw provider-native JSON messages from editable `$FREEHAND_SESSION/transcript.json` and advertises the three built-in tools from `openagent-runtime::tool_definitions_json()`: `bash(command, timeout_s?)` plus the optional extensions `update_plan(steps)` and `spawn_subagent(role, task)`. Each `bash` call runs through `HostShellExecutor`, which resolves native host `bash` (skipping WSL stubs on Windows) and spawns `bash -lc <command>` directly in `workspace_root` with the current OS user's permissions, `FREEHAND_SESSION` set to the host session directory, and well-known provider API key environment variables stripped. Before executing `bash`, `run_freehand_turn()` checks `evaluate_permission("bash", ...)` so the user can choose per-command approval (`Ask`, `Accept edits`, `Plan mode`, `Auto mode`, or saved allow rules, including legacy `run_command` rules) or Full Access (`Bypass permissions`). Subagents spawned via `spawn_subagent` are bounded, non-recursive, and restricted to `bash` under the active permission policy. Timeout or cancellation terminates the process tree (`taskkill /T /F /PID` on Windows, `child.kill()` on Unix). Transcript edits are validated, snapshotted to `.bak`, auto-reverted on malformed JSON or HTTP 400/422 rejection, and surfaced through transcript notices. `SettingsView` dynamically renders the active runtime tools from `builtin_tools()` and the resolved host `bash` path. See [`docs/runtime/freehand.md`](docs/runtime/freehand.md).

## Security and persistence boundaries

| Boundary | Mechanism | Source |
| --- | --- | --- |
| Local state | Atomic temp-file rename (`store.json.tmp` -> `store.json`) in `%APPDATA%\openagent` or `$HOME/.openagent`. No raw API keys. | `crates/openagent-runtime/src/store.rs` |
| API key vault | Windows DPAPI (`ProtectedData`, `CurrentUser`) via `powershell.exe` into `provider-secrets.json`. In-memory only on non-Windows. Env var fallbacks when absent. | `crates/openagent-runtime/src/secrets.rs` |
| Redaction | `BearerToken` and `ProviderSaveRequest` redact `Debug`; `mask_secret()` and `redact_secrets()` mask/scrub `sk-` keys. | `openagent-protocol/src/models.rs`, `openagent-runtime/src/secrets.rs` |
| Path containment | `resolve_contained_path()` blocks `..` escapes, unexpected roots/prefixes, and canonicalized absolute paths outside `workspace_root`. | `crates/openagent-runtime/src/tools.rs` |
| Tool approval | `evaluate_permission()` checks read-only, `Plan`, `Bypass`, session allowlist, persistent rules, `AcceptEdits`, and `Auto` prefixes before `Ask`. | `crates/openagent-runtime/src/tools.rs` |
| Memory safety | `unsafe_code = "forbid"` in workspace lints. | `Cargo.toml` |

## Verified gaps and caveats

See [`docs/known-gaps.md`](docs/known-gaps.md) for the complete audit. Highlights:

1. `features/inspector/src/inspector_view.rs` spawns `powershell.exe` / `sh` and performs direct `std::fs` reads/writes, bypassing `openagent-runtime` and slipping past `arch-check.mjs`.
2. `McpTransportKind::Http` is stubbed; `McpServerConfig.timeout_ms` is ignored (32-line read loop instead).
3. `ThemeAppearance::System` resolves to `ThemeMode::Light`, and `ExecutionEnv` pills update local UI state only.
4. `openagent-protocol` comments still reference an older server/SQLite/`opencode serve` design; the desktop app runs in-process over `store.json` and `mpsc`.
