# ARCHITECTURE.md

System architecture, crate and module layout, dependency graph, execution flow, and security boundaries for `openagent` (`2.0.0`, Edition `2024`, MSRV `1.85`). File, line, and test counts are computed on demand rather than hardcoded; see [`docs/development/guardrails-and-testing.md`](docs/development/guardrails-and-testing.md).

For contributor rules, see [`AGENTS.md`](AGENTS.md). For user-facing features, see [`FEATURES.md`](FEATURES.md). For ordered reading paths and ownership, start at [`docs/README.md`](docs/README.md).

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
        sandbox["openagent-sandbox-windows"]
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
    runtime --> sandbox
    runtime -. "discovers / syncs / spawns" .-> plugins
```

### Architectural invariants

1. **`openagent-protocol` is the leaf crate.** It defines shared IDs, models, settings, canonical messages, stream events, extension contracts, and policy/instruction bundle types.
2. **Feature crates have zero cross-feature or runtime dependencies.** `OpenAgentShell` (`apps/desktop/src/app/` and `apps/desktop/src/extensions/`) mediates interactions through callbacks and `set_*` methods. Enforced by `scripts/guardrails/arch-check.mjs`.
3. **Zero direct I/O in `features/`.** Direct `std::fs`, `std::process`, and network calls in feature crates are banned and enforced by `scripts/guardrails/feature-io-check.mjs` (`feature-io-grandfather.json` is empty).
4. **`openagent-theme` owns design tokens.** Raw palette hex/RGBA literals, typography roles (`TypeRole`), bundled fonts, component primitives, and motion helpers (`openagent_theme::motion`) live in `crates/openagent-theme/src/`. Enforced by `typography-check.mjs` and `motion-check.mjs`.
5. **No `unsafe` outside the audited Windows leaf crate.** Root `Cargo.toml` sets `unsafe_code = "forbid"`; only `crates/openagent-sandbox-windows` is exempted for audited Win32 AppContainer, Job Object, DACL, and `CurrentUser` DPAPI FFI (`#![deny(unsafe_op_in_unsafe_fn)]`).
6. **Tier 1 extensions require no Rust rebuild.** Skills are read from disk, MCP servers run over stdio or Streamable HTTP JSON-RPC 2.0, plugins install atomically under `<data_dir>/plugins/`, and hooks run with timeouts.
7. **`spikes/` is outside the workspace.** Remaining feasibility spike `spikes/terminal-emulator/` is a standalone Cargo workspace excluded from root `Cargo.toml` (see [`docs/known-gaps.md`](docs/known-gaps.md)).

## Crate and module map

| Tier | Crate | Key modules / directories | Responsibility |
| --- | --- | --- | --- |
| 4 | `openagent-desktop` | `apps/desktop/src/lib.rs`, `main.rs` | Startup init, telemetry/panic hook, keybindings, window creation, thin binary entry point |
| 4 | `openagent-desktop` | `apps/desktop/src/app/` | `OpenAgentShell`, callback wiring, 16 ms `mpsc` event pump, workspace/session/provider/automation orchestration |
| 4 | `openagent-desktop` | `apps/desktop/src/extensions/` | Extension callbacks, catalog/local/Git/OpenAI plugin sync, scoped secrets, `build_freehand_extensions()` |
| 4 | `openagent-desktop` | `apps/desktop/src/dialogs/palette.rs`, `shell/`, `exports.rs` | Command Palette (`CommandPaletteView`, `PaletteCommand`), action re-exports |
| 2 | `openagent-feature-workspace` | `features/workspace/src/` (`title_bar/`, `sidebar/`) | `TitleBar`, drag spacers, window controls, `SidebarView`, session search, workspaces |
| 2 | `openagent-feature-chat` | `features/chat/src/` (`chat_view/`, `composer/`, `model_picker/`, `approval_card/`, `tool_cards/`, `composer_bar.rs`, `reasoning_block.rs`, `streaming_markdown.rs`) | Welcome screen, prompt composer, model picker, transcript, streaming markdown, approvals, tool cards, plan rail |
| 2 | `openagent-feature-inspector` | `features/inspector/src/inspector_view/` | `InspectorViewPanel`: diff/review, files/editor, terminal, browser preview, worktrees, checkpoints, automations, side questions |
| 2 | `openagent-feature-settings` | `features/settings/src/` (`settings_view/`, `extensions_view/`) | Settings sections, unified **Plugins & MCP**, **OpenAI Plugins**, **Skills**, **Hooks**, trusted workspaces |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/session/` (`freehand/`, `context/`, `harness/`, `instructions/`) | Active Freehand loop (`run_freehand_turn`), editable v2 transcript, compaction, instruction bundles, standalone request compiler (`harness/`) |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/tool/tools/` | 3 core tools (`bash`, `update_plan`, `spawn_subagent`), extension tool defs, permission helpers, `resolve_contained_path()` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/config/` (`agent/`, `plugins/`, `plugin_catalog.rs`, `openai_plugins.rs`, `skills/`, `secrets/`, `telemetry/`, `update/`) | Shared HTTP/SSE helpers, model discovery, hooks, plugin lifecycle & catalog, skills, OS keychain vault, telemetry/redaction, update staging |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/gateway/` | Managed gateway client, provider routing, retry/fallback, UTF-8-safe SSE streaming (`transport/`) |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/mcp/` | `McpConnectionPool`, stdio and Streamable HTTP transports, timeouts, credential injection |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/permission/` (`policy/`, `trust.rs`) | Pure policy resolver (`resolve_policy`, seven-level precedence) and workspace trust records |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/process/` (`process_service/`, `shell_exec/`, `terminal/`) | Policy-scoped `ProcessService`, host shell/editor callbacks, `vt100`-backed `TerminalEmulator` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/project/` (`git.rs`, `review/`, `workspace_fs/`) | Git snapshot/diff/worktree helpers, hash-guarded hunk review, `cap-std` `WorkspaceFs` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/storage/` (`store/`, `db/`, `billing/`, `recovery/`, `lease/`, `attempt/`) | `store.json` atomic persistence, SQLite authority (`SqliteStore`), billing ledger, recovery engine, write leases, retry attempts |
| 3 | `openagent-runtime` | `crates/openagent-runtime/benches/baseline.rs` | Deterministic benchmark harness consumed by `scripts/bench/gate.mjs` |
| 3 | `openagent-sandbox-windows` | `crates/openagent-sandbox-windows/src/` | Audited Win32 AppContainer, Job Object, DACL, and `CurrentUser` DPAPI FFI (only `unsafe` crate) |
| 3 | `openagent-theme` | `crates/openagent-theme/src/` (`lib.rs`, `tokens/`, `components/`, `motion/`, `typography.rs`, `fonts.rs`, `icons.rs`) | Brand assets, theme application, design tokens, reusable UI primitives, typography roles, motion engine |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/` (`ids.rs`, `models/`, `settings/`, `extensions.rs`, `stream.rs`, `policy/`, `messages/`) | Typed IDs, domain models, `BearerToken`, settings, stream events, policy contracts, canonical messages |
| 1 | `plugins/` | `README.md`, `catalog.json`, `skills/` | Offline 11-category MCP catalog and bundled `SKILL.md` Agent Skills |

## Execution flow

`openagent-desktop` runs the agent runtime in-process. `OpenAgentShell` dispatches `openagent_runtime::run_freehand_turn()` on a dedicated OS thread and drains `AgentEvent` messages on a 16 ms GPUI timer loop.

```mermaid
sequenceDiagram
    actor User
    participant Chat as ChatWorkspaceView
    participant Shell as OpenAgentShell (UI thread)
    participant Worker as std::thread (run_freehand_turn)
    participant LLM as Gateway / OpenAI-compatible SSE API
    participant Ext as ProcessService / MCP Pool / Skills / Hooks

    User->>Chat: Submit prompt
    Chat->>Shell: on_send(prompt)
    Shell->>Shell: Attach files, snapshot FreehandTurnConfig + FreehandExtensions
    Shell->>Worker: Spawn run_freehand_turn(config, executor, event_tx, perm_rx, cancel)
    loop Every 16 ms on GPUI executor
        Shell->>Shell: event_rx.try_recv() -> apply_agent_event() -> sync_views()
    end
    loop Until assistant replies without tool calls or budget/cancel stops
        Worker->>LLM: Stream request (3 core + dynamic extension tools)
        LLM-->>Worker: SSE deltas (usage, reasoning, content, tool_calls)
        Worker-->>Shell: Token / Reasoning / StateChange
        alt Tool calls present
            Worker->>Worker: resolve_policy() per tool / MCP call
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

| Boundary | Mechanism | Primary path |
| --- | --- | --- |
| Local state | Atomic temp write + `sync_all` + rename (`store.json`), corrupt-file backup, startup reconciliation. No raw API keys or plugin tokens. | `crates/openagent-runtime/src/storage/store/` |
| Secret vault | OS keychain via `keyring` (session-only memory fallback with warning when unavailable). Scoped keys for providers, plugins, and MCP servers. Legacy Windows DPAPI migration via `openagent-sandbox-windows`. | `crates/openagent-runtime/src/config/secrets/` |
| Redaction | `BearerToken` / `ProviderSaveRequest` redact `Debug`; `mask_secret()`, `redact_secrets()`, `redact_with_values()`, and `redact_for_log()` scrub logs, errors, crash reports, and diagnostics exports. | `crates/openagent-protocol/src/models/auth.rs`, `config/secrets/redact.rs`, `config/telemetry/` |
| Managed gateway | Desktop stores only a device session token in the OS keychain; Bifrost endpoint and virtual keys stay server-side behind `backend/`. | `crates/openagent-runtime/src/gateway/`, `backend/` |
| Path containment | `resolve_contained_path()` blocks `..` escapes and absolute paths outside root; `WorkspaceFs` uses a `cap-std` directory handle with hash-checked writes (used by inspector editor). | `crates/openagent-runtime/src/tool/tools/execute.rs`, `project/workspace_fs/` |
| Policy & trust | `resolve_policy()` enforces hard deny, explicit deny rules, trust ceiling (missing trust record = untrusted), session grants, persistent rules, mode default, and default ask on every Freehand bash/MCP call. | `crates/openagent-runtime/src/permission/` |
| Trusted instructions | Hash-verified `InstructionBundle` persisted as `instruction-bundle.json`; Freehand writes v2 transcripts (conversation messages only) and prepends trusted instructions per request. | `crates/openagent-protocol/src/policy/instructions.rs`, `crates/openagent-runtime/src/session/instructions/` |
| Memory safety | `unsafe_code = "forbid"` workspace-wide except audited `crates/openagent-sandbox-windows`. | `Cargo.toml`, `crates/openagent-sandbox-windows/` |

See [`SECURITY.md`](SECURITY.md) for invariants and reporting, and [`docs/known-gaps.md`](docs/known-gaps.md) for open caveats and unverified surfaces.
