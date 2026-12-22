# Desktop shell and wiring (`apps/desktop`)

`apps/desktop/` (`openagent-desktop`, 4,345 lines across 8 Rust files) is the Tier 4 host application. Because feature crates cannot depend on `openagent-runtime` or one another, `OpenAgentShell` in `apps/desktop/src/app.rs` (3,411 lines) and `apps/desktop/src/extensions.rs` (553 lines) owns all cross-feature coordination, runtime invocation, persistence, and background event pumping.

For the four feature crates it hosts, see [`feature-crates.md`](feature-crates.md).

## Entry points and module layout

| File | Lines | Role |
| --- | ---: | --- |
| `src/main.rs` | 5 | Calls `openagent_desktop::run_native()`. |
| `src/lib.rs` | 50 | Registers `OpenAgentAssets`, calls `gpui_kit::init(cx)`, binds 6 global shortcuts, opens centered `1440x920` window (min `960x640`). |
| `src/exports.rs` | 9 | Re-exports shell, actions, and palette types. |
| `src/shell/mod.rs` | 5 | Re-exports the 6 actions declared in `crate::app`. |
| `src/dialogs/mod.rs` | 3 | Exports `palette`. |
| `src/dialogs/palette.rs` | 309 | `CommandPaletteView`, `PaletteCommand` (20 variants), and `PaletteItem`. |
| `src/extensions.rs` | 553 | Plugin catalog, local/Git install, OpenAI marketplace sync/install, plugin policy/secret callbacks, HTTP MCP creation, `reconnect_all_mcp()`, `build_freehand_extensions()`. |
| `src/app.rs` | 3,411 | `OpenAgentShell`, actions, callback wiring, 16 ms event pump, `sync_views()`, `StatusBar`, `default_automations()`. |

## Global actions and keybindings

| Shortcut | Action | Effect |
| --- | --- | --- |
| `ctrl-k` | `shell::TogglePalette` | Opens or closes `CommandPaletteView`. |
| `escape` | `shell::CloseOverlay` | Closes the palette overlay. |
| `ctrl-b` | `shell::ToggleSidebar` | Toggles left sidebar visibility. |
| `ctrl-j` | `shell::ToggleInspector` | Toggles right inspector visibility. |
| `ctrl-,` | `shell::ToggleSettings` | Toggles `ActiveScreen::Settings` vs `Workspace`. |
| `ctrl-n` | `shell::NewSession` | Creates a new session. |

## Startup and shutdown

`OpenAgentShell::new()` opens `LocalStore::open_default()`, allocates `Arc<McpConnectionPool>`, opens `SecretStore::open(store.data_dir())`, checks `rg`, builds all 5 child views, wires callbacks (including `Self::wire_extension_callbacks`), applies saved theme, seeds `default_automations()` when empty, loads project `AGENTS.md`, calls `refresh_extensions_cache()`, calls `rescan_skills(cx)`, and calls `sync_views(cx)`.

`Drop` sets `cancel_flag`, sends `PermissionDecision::Deny` on `permission_tx`, and calls `self.mcp_pool.shutdown_all()`.

## Prompt dispatch and 16 ms event pump

`OpenAgentShell::send_prompt()` always spawns `openagent_runtime::run_freehand_turn()` with `HostShellExecutor` and `extensions: Some(self.build_freehand_extensions())`, regardless of any legacy `harnessMode` value in `store.json`.

1. Requires an open workspace folder (`ws_root`) and creates `<data_dir>/freehand/<session_id>`.
2. Appends inline file attachments (`<= 24 KiB` UTF-8).
3. Builds `memory_context` containing global memory, `<workspace>/AGENTS.md` (4,000-char cap), `system_prompt_extra`, pinned skills (`build_active_skills_prompt`), and the compact `<available_skills>` catalog (`build_skills_catalog_prompt`).
4. Spawns `run_freehand_turn()` on an OS thread and polls `event_rx.try_recv()` every 16 ms.
5. `apply_agent_event()` handles all `AgentEvent` variants including `HookExecuted(rec)` (prepends into `self.recent_hooks`, capped at 30).

## Extensions wiring (`src/extensions.rs`)

- `refresh_extensions_cache()` loads embedded `plugins/catalog.json`, loads cached OpenAI marketplace entries offline from `<data_dir>/openai-plugins-repo/`, and computes prerequisite status with a shared binary lookup cache.
- `sync_extensions_view()` pushes installed plugins, catalog entries, OpenAI marketplace entries, prerequisites, permission policies, configured secret key names (never values), and recent hook executions into `SettingsView`.
- `probe_mcp_by_id()` calls `probe_mcp_server_with_secrets()` on a background thread and persists discovered tools in `McpServerConfig::cached_tools`.
- `rescan_skills()` calls `discover_all_skills()` with `enabled_plugin_skill_roots(&self.store)`.
- `apply_workspace_change()` reloads `<workspace>/AGENTS.md` and calls `rescan_skills(cx)`.

## Command palette (`src/dialogs/palette.rs`, 309 lines)

`PaletteCommand` defines 20 variants: `NewSession`, `OpenReview`, `OpenFiles`, `OpenTerminal`, `OpenWorktrees`, `OpenCheckpoints`, `OpenAutomations`, `SaveCheckpoint`, `CompactContext`, `ToggleTheme`, `OpenProviders`, `OpenMcp` (`"Settings: Plugins & MCP"`), `OpenOpenAiPlugins` (`"Settings: OpenAI Plugins"`), `OpenSkills` (`"Settings: Skills"`), `OpenPluginCatalog` (`"Extensions: Browse Plugin Catalog"`), `RescanSkills` (`"Extensions: Rescan Skills"`), `ReconnectMcp` (`"Extensions: Reconnect MCP Servers"`), `OpenHooks`, `OpenMemory`, and `SelectSession(String)`.
