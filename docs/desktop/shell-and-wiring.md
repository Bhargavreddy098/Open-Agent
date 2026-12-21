# Desktop shell and wiring (`apps/desktop`)

`apps/desktop/` (`openagent-desktop`, 2,794 lines total across 7 Rust files) is the Tier 4 host application. Because feature crates cannot depend on `openagent-runtime` or one another, `OpenAgentShell` in `apps/desktop/src/app.rs` (2,422 lines) owns all cross-feature coordination, runtime invocation, persistence, and background event pumping.

For the four feature crates it hosts, see [`feature-crates.md`](feature-crates.md).

## Entry points and module layout

| File | Lines | Role |
| --- | ---: | --- |
| `src/main.rs` | 5 | Calls `openagent_desktop::run_native()`. |
| `src/lib.rs` | 49 | Registers `OpenAgentAssets`, calls `gpui_kit::init(cx)`, applies `ThemeAppearance::Light` (overwritten by saved theme in `OpenAgentShell::new`), binds 6 global shortcuts, opens centered `1440x920` window (min `960x640`) with `ComponentTitleBar::window_options()`. |
| `src/exports.rs` | 9 | Re-exports shell, actions, and palette types (`#[allow(unused_imports)]`). |
| `src/shell/mod.rs` | 5 | Re-exports the 6 actions declared in `crate::app`. |
| `src/dialogs/mod.rs` | 3 | Exports `palette`. |
| `src/dialogs/palette.rs` | 301 | `CommandPaletteView`, `PaletteCommand` (16 variants), and `PaletteItem`. |
| `src/app.rs` | 2,422 | `OpenAgentShell`, actions, callback wiring, 16 ms event pump, `sync_views()`, `StatusBar`, and `default_automations()`. |

## Global actions and keybindings

Declared in `app.rs` via `actions!(openagent, [...])` and bound globally (context `None`) in `lib.rs`:

| Shortcut | Action | Effect |
| --- | --- | --- |
| `ctrl-k` | `shell::TogglePalette` | Opens or closes `CommandPaletteView`. |
| `escape` | `shell::CloseOverlay` | Closes the palette overlay. |
| `ctrl-b` | `shell::ToggleSidebar` | Toggles left sidebar visibility. |
| `ctrl-j` | `shell::ToggleInspector` | Toggles right inspector visibility. |
| `ctrl-,` | `shell::ToggleSettings` | Toggles `ActiveScreen::Settings` vs `Workspace`. |
| `ctrl-n` | `shell::NewSession` | Creates a new session. |

## `OpenAgentShell` architecture

```mermaid
flowchart LR
    subgraph Shell["OpenAgentShell (apps/desktop/src/app.rs)"]
        State["LocalStore, SecretStore, McpConnectionPool,\nactive session/messages/plan/subagents,\ncancel_flag, permission_tx"]
        Pump["16 ms background timer pump\n(event_rx.try_recv -> apply_agent_event -> sync_views)"]
    end

    Sidebar["SidebarView"] <-->|"callbacks / set_*"| Shell
    Chat["ChatWorkspaceView"] <-->|"callbacks / set_*"| Shell
    Inspector["InspectorViewPanel"] <-->|"callbacks / set_*"| Shell
    Settings["SettingsView"] <-->|"callbacks / set_*"| Shell
    Palette["CommandPaletteView"] <-->|"on_select / on_close"| Shell
    Worker["std::thread::spawn\n(agent::run_agent_turn)"] -->|"mpsc AgentEvent"| Pump
    Shell -->|"mpsc PermissionDecision\n+ AtomicBool cancel"| Worker
```

All child callbacks capture a weak entity handle (`cx.entity().downgrade()`) and call `weak.upgrade()` to avoid retain cycles.

### Startup sequence (`OpenAgentShell::new`)

1. Opens `LocalStore::open_default()`, allocates `Arc<McpConnectionPool>`, and opens `SecretStore::open(store.data_dir())`.
2. Runs `rg --version` synchronously to set `rg_available`.
3. Instantiates `sidebar`, `chat`, `inspector`, `settings_view`, and `palette`, then wires all callbacks.
4. Applies saved `store.data().settings.theme`.
5. Selects the first workspace and first session from `store.json` (default workspace name `"Open folder"`).
6. Seeds `default_automations()` when `store.data().automations` is empty and saves.
7. Calls `inspector.set_workspace_path(...)` when a workspace path is active.
8. Loads `global_memory` and `<workspace>/AGENTS.md` into `settings_view.set_memory_text(...)`.
9. Calls `rescan_skills(cx)` and `sync_views(cx)`.

### Shutdown (`Drop`)

`impl Drop for OpenAgentShell` calls `self.mcp_pool.shutdown_all()`. It does not set `cancel_flag` or unblock `permission_tx`.

## Prompt dispatch and 16 ms event pump

`OpenAgentShell::send_prompt()` returns early when `self.streaming` is already `true`.

1. Calls `ensure_active_session` (creates a session or replaces `"New session"` with the first line truncated to 44 chars).
2. Reads attached files from `chat.attached_files()` up to `MAX_ATTACH_BYTES` (`24 * 1024`) each when UTF-8 readable, appending `--- File: <path> ---\n<text>\n--- End File ---`.
3. Appends the user `ChatMessage` and saves to `store.json`.
4. Checks `store.data().providers.first()`. If missing, appends an assistant setup notice (referencing `"Preset: OpenRouter (DeepSeek)"` and Windows DPAPI) and returns.
5. If `settings.gateway.default_model` is empty, switches to **Settings -> Providers & Models** and returns.
6. Builds `AgentTurnConfig` from the first provider, `SecretStore::get_key`, workspace path (fallback `"."`), composer `permission_mode` and `effort`, guardrail settings, memory, skills, MCP servers/statuses/pool, hooks, allow rules, session allowlist, and history. Note that `HarnessMode::Freehand` is not dispatched here.
7. Spawns `std::thread::spawn` running `openagent_runtime::run_agent_turn`.
8. Spawns a GPUI task ticking every `16 ms` (`cx.background_executor().timer(Duration::from_millis(16)).await`) to drain `event_rx.try_recv()`, apply events, clear streaming flags on unexpected disconnect, and call `sync_views(cx)`.

### `AgentEvent` handling matrix (`apply_agent_event`)

| Variant | Action in `OpenAgentShell` |
| --- | --- |
| `StateChange(state)` | Updates `self.execution_state`. |
| `SubagentUpdate(sub)` | Updates matching entry in `self.active_subagents` or inserts at index `0`. |
| `HookExecuted(_)` | Ignored (no-op). |
| `MessageStart(msg)` | Appends to `self.active_messages`. |
| `Token { message_id, delta }` | Appends `delta` to matching message `content`. |
| `Reasoning { message_id, delta }` | Appends `delta` to matching message `reasoning`. |
| `ToolUpdate { message_id, record }` | Upserts `record` in matching message `tool_calls` by `id`. |
| `PlanUpdate(plan)` | Updates `self.active_plan` and persists `sess.plan`. |
| `PermissionNeeded { request }` | Displays approval bar in `chat`. |
| `WorkspaceMutated` | Calls `inspector.set_workspace_path(...)` to refresh files and git state. |
| `MessageEnd { message_id, error }` | Sets `is_streaming = false`, stores `error`, saves messages. |
| `Finished { .. }` | Appends unseen error (excluding `"Generation stopped by user."`), clears streaming/cancel/permission handles, sets `Completed` or `Idle`, updates `session_allowed_tools`, appends new `allow_rules`, increments `usage.total_requests` and `sess.total_tokens`, saves messages, clears pending permission. |

### Cancellation and approvals

- `stop_streaming()` sets `cancel_flag` (`Ordering::Relaxed`), takes and sends `PermissionDecision::Deny` on `permission_tx`, clears `streaming` and pending permission, and calls `cx.notify()`. It leaves `execution_state` unchanged until the worker emits `Finished` or disconnects.
- `resolve_permission(decision)` sends the decision on `permission_tx` (without taking it) and clears the prompt.

## Other runtime workflows

- **Providers and models.** `save_provider_and_fetch` deduplicates by `base_url.trim_end_matches('/')`, selects `AuthHeaderMode::BifrostVirtualKey` if `base_url` contains `"bifrost"` (case-insensitive) else `Bearer`, stores keys via `SecretStore::set_key`, moves the provider to index `0`, and runs `fetch_provider_models` on the background executor. Fetching overwrites the global `store.data_mut().models` list. `delete_provider` leaves `models` and `default_model` populated.
- **MCP.** `add_mcp_server` splits args on whitespace (no quoting), hardcodes `McpTransportKind::Stdio` and `timeout_ms: 15_000`, inserts at index `0`, saves, and probes. `probe_mcp_by_id` shuts down any pooled child first, marks `Connecting`, runs `probe_mcp_server` in the background, and stores the status.
- **Hooks.** `add_hook` hardcodes `HookTrigger::PostToolUse` and `enabled: true`. `fire_session_start_hooks` spawns a detached thread calling `run_session_start_hooks` and logs failures to `stderr` after `redact_secrets`.
- **Checkpoints and compaction.** `create_checkpoint` reads `head_short_sha` and snapshots messages, plan, and `self.changed_files`. `compact_active_context` returns early if `active_messages.len() <= 3`, saves a `"Before compaction"` checkpoint, and calls `compact_messages(&sid, &messages, 4)`.
- **Automations.** `default_automations()` seeds 3 tasks: `auto_verify_tests` (`cargo test --workspace`), `auto_clippy` (`cargo clippy --workspace --all-targets`), and `auto_review_diff` (prompt). `run_automation` switches to `Workspace` and sends all tasks through `send_prompt` (even `AutomationKind::Command` asks the LLM to run the command rather than executing directly).
- **Retrying tools.** `chat.on_retry_tool` sends a generic prompt asking the model to inspect the error and retry, rather than re-running the specific tool.
- **Git actions.** `refresh_inspector_git`, `stage_all_inspector_git`, `commit_inspector_git`, and `add_inspector_worktree` run `openagent_runtime` functions on the background executor, push results to `inspector`, and chain a refresh after mutations. Note: `self.changed_files` and `self.active_branch` are never updated from git snapshots.

## `sync_views()` and `StatusBar`

`sync_views()` pushes cloned snapshots to all four views on startup, mutation, and every 16 ms pump tick that drains at least one event:

- `sidebar`: workspaces, sessions, provider connected flag, provider label.
- `chat`: provider configured, workspace label, model label, available models, `send_on_enter`, `auto_scroll`, execution state, context metrics, active skills, messages, plan, streaming flag.
- `inspector`: subagents, flattened reversed tool calls as background tasks, checkpoints, automations, active skill count. It does not call `set_git_status`.
- `settings_view`: settings, providers, usage, hardcoded app version `"2.0.0"`, `store.json` path, models, allow rules, built-in tools, `rg_available`, MCP data, skills, hooks.

`StatusBar` (shown when `show_status_bar` is `true`) renders `agent_state_pill`, a `Terminal` shortcut button, a live `MCP <connected>` pulsing badge, conditional active subagent count, `ctx <used> / <limit>` (recomputed on each render), and `chat.permission_mode().label()`.

## Command palette (`src/dialogs/palette.rs`, 301 lines)

- `PaletteCommand` defines 16 variants: `NewSession`, `OpenReview`, `OpenFiles`, `OpenTerminal`, `OpenWorktrees`, `OpenCheckpoints`, `OpenAutomations`, `SaveCheckpoint`, `CompactContext`, `ToggleTheme`, `OpenProviders`, `OpenMcp`, `OpenSkills`, `OpenHooks`, `OpenMemory`, and `SelectSession(String)`.
- `open_palette` populates 15 static commands plus up to 10 recent sessions. `Preview`, `SideQuestion`, and 6 of 11 settings sections are omitted.
- Filters case-insensitively against `label` or `group`, capped at 18 visible items.
- Layout is `560px` wide, `max_h(440px)`. Clicking the backdrop closes it.
- Pressing `Enter` runs `filtered_items().first()`. There is no Up/Down arrow navigation or highlighted selection index.
