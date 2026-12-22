# ARCHITECTURE.md

System architecture, crate and file inventory, dependency graph, execution flow, and security boundaries for `openagent` (Rust and GPUI Kit, workspace version `2.0.0`, edition `2024`, MSRV `1.85`). File, line, and test counts change with every edit, so they are intentionally omitted from this page; reproduce them with the snippet in [`docs/development/guardrails-and-testing.md`](docs/development/guardrails-and-testing.md).

For contributor rules, see [`AGENTS.md`](AGENTS.md). For user-facing features, see [`FEATURES.md`](FEATURES.md). For module-level specs, start at [`docs/README.md`](docs/README.md).

## Four-tier workspace layout

The workspace separates extension assets (`plugins/`), UI feature views (`features/`), foundational libraries and headless runtime (`crates/`), and the host shell (`apps/`).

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
        plugins["catalog.json / skills/ / Managed Plugins / OpenAI Marketplace Cache"]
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
    runtime -. "discovers / syncs / spawns" .-> plugins
```

### Architectural invariants

1. **`openagent-protocol` is the leaf crate.** It depends only on `serde` and `serde_json`.
2. **Feature crates have zero cross-feature or runtime dependencies.** `OpenAgentShell` in `apps/desktop/src/app.rs` and `apps/desktop/src/extensions.rs` mediates interactions through `Rc<dyn Fn(...)>` callbacks and `set_*` methods. Enforced by `scripts/guardrails/arch-check.mjs`.
3. **`openagent-theme` owns raw palette literals.** It configures `gpui_kit::component::Theme` in `apply_appearance()` and exports tokens, icons, and motion helpers.
4. **Tier 1 extensions require no Rust rebuild.** Skills are read from disk, MCP servers run over stdio or Streamable HTTP JSON-RPC 2.0, plugins install atomically under `<data_dir>/plugins/`, and hooks run via `powershell.exe` (Windows) or `sh` (POSIX) with timeouts.
5. **No `unsafe` code.** Root `Cargo.toml` sets `unsafe_code = "forbid"`.

## Crate and file inventory

One row per source file. Line counts are intentionally omitted so this table does not rot; `scripts/guardrails/file-size.mjs` reports `.rs` files over 800 lines, and the snippet in [`docs/development/guardrails-and-testing.md`](docs/development/guardrails-and-testing.md) counts files, lines, and tests on demand.

| Tier | Crate | File | Key exports and role | External deps |
| --- | --- | --- | --- | --- |
| 4 | `openagent-desktop` | `apps/desktop/src/lib.rs` | `run_native()`, asset init, global keybindings, `1440x920` window | `gpui-kit` |
| 4 | `openagent-desktop` | `apps/desktop/src/main.rs` | Thin binary calling `openagent_desktop::run_native()` | none |
| 4 | `openagent-desktop` | `apps/desktop/src/app.rs` | `OpenAgentShell`, actions, callback wiring, 16 ms `mpsc` pump, `sync_views()`, `StatusBar`, `default_automations()` | `gpui-kit` |
| 4 | `openagent-desktop` | `apps/desktop/src/extensions.rs` | Extension callbacks, catalog/local/Git/OpenAI plugin sync and install, secrets, MCP HTTP add, `build_freehand_extensions()` | `gpui-kit` |
| 4 | `openagent-desktop` | `apps/desktop/src/exports.rs` | Internal re-export index | none |
| 4 | `openagent-desktop` | `apps/desktop/src/dialogs/palette.rs` | `CommandPaletteView`, `PaletteCommand` (20 variants), `PaletteItem` | `gpui-kit` |
| 4 | `openagent-desktop` | `apps/desktop/src/shell/mod.rs` | Re-exports 6 GPUI actions from `crate::app` | none |
| 4 | `openagent-desktop` | `apps/desktop/src/dialogs/mod.rs` | Exports `palette` | none |
| 2 | `openagent-feature-workspace` | `features/workspace/src/title_bar.rs` | `TitleBar`, `TitleBarProps`, drag spacers, window controls | `gpui-kit` |
| 2 | `openagent-feature-workspace` | `features/workspace/src/sidebar.rs` | `SidebarView`, session search, workspaces, archive toggle, footer | `gpui-kit` |
| 2 | `openagent-feature-workspace` | `features/workspace/src/lib.rs` | Re-exports `SidebarView`, `TitleBar`, `TitleBarProps` | none |
| 2 | `openagent-feature-chat` | `features/chat/src/chat_view.rs` | `ChatWorkspaceView`, `AttachedFile`, welcome, composer, transcript, approval card, context bar | `gpui-kit`, `serde_json` |
| 2 | `openagent-feature-chat` | `features/chat/src/tool_cards.rs` | `render_tool_card()`, `render_plan_timeline()` | `gpui-kit`, `serde_json` |
| 2 | `openagent-feature-chat` | `features/chat/src/lib.rs` | Re-exports `ChatWorkspaceView` | none |
| 2 | `openagent-feature-inspector` | `features/inspector/src/inspector_view.rs` | `InspectorViewPanel`, `SubagentEntry`, 11 inspector views, direct terminal shell | `gpui-kit` |
| 2 | `openagent-feature-inspector` | `features/inspector/src/lib.rs` | Re-exports `InspectorViewPanel`, `SubagentEntry` | none |
| 2 | `openagent-feature-settings` | `features/settings/src/settings_view.rs` | `SettingsView` covering all 12 `SettingsSection` entries, `FreehandConfig`, Hooks | `gpui-kit` |
| 2 | `openagent-feature-settings` | `features/settings/src/extensions_view.rs` | Unified **Plugins & MCP** hub, **OpenAI Plugins** section, **Skills** section, MCP Stdio/HTTP form, Hooks trigger/history | `gpui-kit` |
| 2 | `openagent-feature-settings` | `features/settings/src/lib.rs` | Re-exports `SettingsView`, `ExtensionsTab` | none |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/freehand.rs` | Sole active loop: `run_freehand_turn()`, `FreehandTurnConfig`, `FreehandExtensions`, `HostShellExecutor`, editable `transcript.json`, MCP and `load_skill` dispatch, timed hooks, budgets | `reqwest`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/mcp.rs` | `McpConnectionPool` (per-server locks, real timeouts, stdio framing, Streamable HTTP + SSE), `probe_mcp_server_with_secrets()` | `reqwest`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/context.rs` | `estimate_tokens()`, `compute_context_metrics()`, `compute_freehand_context_metrics()`, `compact_messages()`, `compact_transcript()` | none |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/tools.rs` | 3 core tools, `build_extension_tool_definitions()`, `ResolvedMcpTool`, `evaluate_permission()`, `evaluate_mcp_permission()`, `resolve_contained_path()` | `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/store.rs` | `LocalStore`, `PersistedData` (incl. `installed_plugins`, `plugin_permissions`), `atomic_write_file()`, `validate_session_id()`, startup reconciliation | `serde`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/plugins.rs` | Manifest parsing (OpenAgent, Codex, Claude, `.mcp.json`, `hooks.json`), atomic install/update/remove, enable/disable cascade | `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/skills.rs` | Agent Skills discovery, CRLF-safe frontmatter, symlink containment, progressive catalog, `read_skill_resource()` | std `fs` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/secrets.rs` | `SecretStore` (redacted `Debug`, atomic DPAPI, scoped credentials), `mask_secret()`, `redact_secrets()`, `redact_with_values()` | `serde`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/agent.rs` | Shared HTTP/SSE helpers, `fetch_provider_models()`, `AgentEvent`, `run_session_start_hooks()`, `execute_hooks_with_timeout()` | `reqwest`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/openai_plugins.rs` | Windows-safe sparse sync and install from `https://github.com/openai/plugins.git` | `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/git.rs` | 12 git helpers including `read_git_inspector_snapshot()`, status, diff, stage, commit, worktrees | std `Command` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/plugin_catalog.rs` | Embedded `plugins/catalog.json` loader and host binary/credential prerequisite checks | `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/lib.rs` | Public re-exports | none |
| 3 | `openagent-theme` | `crates/openagent-theme/src/lib.rs` | `OpenAgentAssets`, `openagent_mark()`, `OpenAgentTokens`, `apply_appearance()`, `is_dark()`, `subtle_shadow()` | `gpui-kit` |
| 3 | `openagent-theme` | `crates/openagent-theme/src/icons.rs` | `FileIconTone`, `file_icon_for()`, tool and agent state icon/color helpers | `gpui-kit` |
| 3 | `openagent-theme` | `crates/openagent-theme/src/motion.rs` | `pulse_dot()`, `live_beacon()`, `agent_state_pill()`, `fade_reveal()`, formatters | `gpui-kit` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/models.rs` | Domain models, `BearerToken`, `ProviderSaveRequest`, MCP, skill, hook, git, checkpoint, subagent, automation, bootstrap types | `serde`, `serde_json` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/settings.rs` | `AppSettings`, `GatewaySettings`, `FreehandConfig`, `HarnessMode`, `SettingsSection` (12 variants), theme/mode enums | `serde` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/extensions.rs` | `PluginSource`, `PluginManifest`, `InstalledPlugin`, `PluginPermissionPolicy`, `CredentialSpec`, `SkillMode`, `ToolApprovalDefault`, `PluginCatalogEntry`, `OpenAiMarketplaceEntry`, `PrerequisiteStatus` | `serde` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/stream.rs` | `AgentExecutionState`, `StreamEventKind`, `StreamEvent`, `parse_sse_line()` | `serde`, `serde_json` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/ids.rs` | `define_id!` macro and 10 typed string newtypes | `serde` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/lib.rs` | Re-exports public protocol symbols | none |
| 1 | `plugins/` | `README.md`, `catalog.json`, `skills/` | Offline 11-category MCP catalog and 6 bundled gap-fill `SKILL.md` skills | none |

## Execution flow

`openagent-desktop` runs in-process with no separate HTTP sidecar. `OpenAgentShell::send_prompt()` always dispatches `openagent_runtime::run_freehand_turn()` on a dedicated OS thread and drains `AgentEvent` messages on a 16 ms GPUI timer loop.

```mermaid
sequenceDiagram
    actor User
    participant Chat as ChatWorkspaceView
    participant Shell as OpenAgentShell (UI thread)
    participant Worker as std::thread (run_freehand_turn)
    participant LLM as OpenAI-compatible SSE API
    participant Ext as HostShell / MCP Pool / Skills / Hooks

    User->>Chat: Submit prompt
    Chat->>Shell: on_send(prompt)
    Shell->>Shell: Attach files (<= 24 KiB), snapshot FreehandTurnConfig + FreehandExtensions
    Shell->>Worker: Spawn run_freehand_turn(config, executor, event_tx, perm_rx, cancel)
    loop Every 16 ms on GPUI executor
        Shell->>Shell: event_rx.try_recv() -> apply_agent_event() -> sync_views()
    end
    loop Until assistant replies without tool calls or budget/cancel stops
        Worker->>LLM: POST /chat/completions (stream: true, 3 core + dynamic extension tools)
        LLM-->>Worker: SSE chunks (usage, reasoning, content, tool_calls)
        Worker-->>Shell: Token / Reasoning / StateChange
        alt Tool calls present
            Worker->>Worker: evaluate_permission() or evaluate_mcp_permission()
            opt ToolPolicy::Ask
                Worker-->>Shell: PermissionNeeded
                User->>Chat: Allow once / session / always / Deny
                Shell->>Worker: perm_tx.send(decision)
            end
            Worker->>Ext: PreToolUse -> bash / update_plan / spawn_subagent / mcp__* / load_skill -> PostToolUse
            Ext-->>Worker: Output / exit code / skill body / MCP result
            Worker-->>Shell: ToolUpdate / PlanUpdate / SubagentUpdate / HookExecuted / WorkspaceMutated
        else No tool calls
            Worker->>Ext: OnTurnEnd hooks
            Worker-->>Shell: Completed + Finished
        end
    end
    Shell->>Shell: Persist store.json, clear streaming state
```

## Security and persistence boundaries

| Boundary | Mechanism | Source |
| --- | --- | --- |
| Local state | Atomic unique temp-file write + `sync_all` + rename (`store.json`), corrupt-file backup, startup reconciliation. No raw API keys or plugin tokens. | `crates/openagent-runtime/src/store.rs` |
| Secret vault | Windows DPAPI (`ProtectedData`, `CurrentUser`, `CREATE_NO_WINDOW`) via atomic `provider-secrets.json`. In-memory only on non-Windows. Redacted `Debug`. Scoped keys for providers, plugins, and MCP servers. | `crates/openagent-runtime/src/secrets.rs` |
| Redaction | `BearerToken` and `ProviderSaveRequest` redact `Debug`; `mask_secret()`, `redact_secrets()`, and `redact_with_values()` scrub token prefixes, `Bearer ` tokens, and exact vault values. | `openagent-protocol/src/models.rs`, `openagent-runtime/src/secrets.rs` |
| Path and symlink containment | `resolve_contained_path()` blocks `..` escapes, unexpected prefixes, and absolute paths outside root. `skills.rs` canonicalizes skill roots and resources to reject symlink escapes. | `tools.rs`, `skills.rs`, `plugins.rs` |
| Tool approval | `evaluate_permission()` gates `bash`; `evaluate_mcp_permission()` enforces plugin deny/allow lists, `Plan`, server/plugin `default_policy`, `Bypass`, and scoped `mcp__<id>:<tool>` rules. | `crates/openagent-runtime/src/tools.rs` |
| Memory safety | `unsafe_code = "forbid"` in workspace lints. | `Cargo.toml` |

## Verified gaps and caveats

See [`docs/known-gaps.md`](docs/known-gaps.md) for the updated audit. Highlights:

1. `features/inspector/src/inspector_view.rs` still spawns `powershell.exe` / `sh` and performs direct `std::fs` reads/writes, slipping past `arch-check.mjs` (tracked as grandfathered entries by `scripts/guardrails/feature-io-check.mjs` until removed).
2. `ThemeAppearance::System` resolves to `ThemeMode::Light`, and `ExecutionEnv` pills update local UI state only.
3. Non-Windows secret persistence remains in-memory only.
4. `openagent-desktop` full parallel `cargo test --workspace` can hit Windows paging file limits (`os error 1455`); use `-j 1` or `-j 2`.
