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

1. **`openagent-protocol` is the leaf crate.** It depends only on `serde`, `serde_json`, and `sha2` (deterministic `InstructionBundle` hashing in `policy.rs`).
2. **Feature crates have zero cross-feature or runtime dependencies.** `OpenAgentShell` in `apps/desktop/src/app.rs` and `apps/desktop/src/extensions.rs` mediates interactions through `Rc<dyn Fn(...)>` callbacks and `set_*` methods. Enforced by `scripts/guardrails/arch-check.mjs`.
3. **`openagent-theme` owns raw palette literals.** It configures `gpui_kit::component::Theme` in `apply_appearance()` and exports tokens, icons, and motion helpers. The central motion system (`motion_system.rs`) and declarative `MotionDiv` helpers (`motion.rs`) resolve every native animation duration/easing/spring/loop and the shared `MotionPreference`.
4. **Tier 1 extensions require no Rust rebuild.** Skills are read from disk, MCP servers run over stdio or Streamable HTTP JSON-RPC 2.0, plugins install atomically under `<data_dir>/plugins/`, and hooks run via `powershell.exe` (Windows) or `sh` (POSIX) with timeouts.
5. **No `unsafe` code.** Root `Cargo.toml` sets `unsafe_code = "forbid"`.
6. **`spikes/` is outside the workspace.** Phase 0 feasibility probes are standalone Cargo workspaces (their own `[workspace]`), never joined to the root `Cargo.toml`, and are deleted once their decisions land in code. `spikes/sandbox-windows` is the only place `unsafe` is permitted, per the Phase 0.3 GO decision.

## Crate and file inventory

One row per source file. Line counts are intentionally omitted so this table does not rot; `scripts/guardrails/file-size.mjs` reports `.rs` files over 800 lines, and the snippet in [`docs/development/guardrails-and-testing.md`](docs/development/guardrails-and-testing.md) counts files, lines, and tests on demand.

| Tier | Crate | File | Key exports and role | External deps |
| --- | --- | --- | --- | --- |
| 4 | `openagent-desktop` | `apps/desktop/src/lib.rs` | `run_native()`, asset init, global keybindings, `1440x920` window, startup motion preference sync | `gpui-kit` |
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
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/secrets.rs` | `SecretStore` (redacted `Debug`, OS keychain through `keyring`, session-only fallback when the keychain is unavailable, scoped credentials, legacy `provider-secrets.json` detection), `mask_secret()`, `redact_secrets()`, `redact_with_values()` | `keyring`, `serde`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/telemetry.rs` | `init_telemetry()` rolling-file subscriber, `redact_for_log()` registry, `install_panic_hook()` crash reports, `export_diagnostics()` | `serde`, `tracing`, `tracing-subscriber`, `tracing-appender` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/policy.rs` | Pure policy resolver: `resolve_policy()`, `resolve_tool_permission()`, seven-level `Precedence` truth tables, called by `run_freehand_turn` for every bash/MCP decision | none |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/trust.rs` | IO-free workspace trust store over `PersistedData::workspace_trust`: `normalize_key()`, `lookup()`, `trust_level()`, `set_trusted()`, `set_untrusted()`, `clear()` (missing record = untrusted) | none |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/workspace_fs.rs` | `WorkspaceFs` handle-relative containment on `cap-std`: `validate_relative()`, bounded reads, version-checked temp-plus-rename writes, `FileVersion`, `FsError` | `cap-std`, `sha2` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/instructions.rs` | Trusted instruction bundle core: `ExpectedTrustedInputs::assemble()`, `save_bundle()`/`current_bundle()`, transcript v2 helpers (`migrate_transcript_v1()`, `compile_request_messages()`, `validate_conversation_messages()`) | `serde`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/db.rs` | SQLite authority: `SqliteStore` (`Db`), versioned checksummed migrations, write leases, attempt rows, append-only `billed_usage` with rejection triggers, `recovery_transactions` with compare-and-swap transitions (module-only, Phase 4) | `rusqlite`, `sha2`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/billing.rs` | `BillingService`, `BillingRequest`, `RecordOutcome`, `ModelPricing`, `priced_cost`, session and global aggregates with revisions, restore invariance check (module-only) | none |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/recovery.rs` | `RecoveryEngine`, `RecoveryManifest`, `RecoveryFileEntry`, `RecoveryOutcome`, hash-verified idempotent startup recovery with `NeedsManual` on conflicts (module-only) | `sha2`, `serde`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/lease.rs` | `WorkspaceLeaseManager`, `LeaseState`, `WorkspaceWriteLease`, `OwnerLiveness`, clock-free lease state machine (module-only) | `serde` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/attempt.rs` | `AttemptRecord`, `RetryClass`, `AttemptState`, `ReplaySupport`, retry classification state machine (module-only) | `serde` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/process_service.rs` | `ProcessService`, `SandboxAdmission`, `ProcessRequest`, `ProcessOutcome`, `build_env` policy-scoped spawning with fail-closed admission (module-only) | none |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/harness.rs` | `compile_request`, `CompiledRequest`, `ContextCache`, `guard_compacted_transcript`, `MessageOrigin`, bundle-first request compiler (module-only) | `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/terminal.rs` | `TerminalEmulator` over `vt100`, `TerminalSnapshot`, key encoding, bounded raw log (module-only) | `vt100` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/review.rs` | `FileChange`, `ChangeOrigin`, `Hunk`, `UnifiedDiffFile`, `ApplyReport`, hash-guarded diff review and revert (module-only) | `sha2`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/update.rs` | `SignedUpdateManifest`, `UpdateManifest`, `UpdateJournal`, `StagedUpdate`, Ed25519 signature and artifact hash verification with crash-safe staging (module-only) | `ring`, `serde`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/shell_exec.rs` | Host shell and file callbacks backing the inspector panel | none |
| 3 | `openagent-runtime` | `crates/openagent-runtime/benches/baseline.rs` | Deterministic benchmark baseline binary (`harness = false`): transcript, token, compaction, SSE, store, and diff-hunk cases | `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/agent.rs` | Shared HTTP/SSE helpers, `fetch_provider_models()`, `AgentEvent`, `run_session_start_hooks()`, `execute_hooks_with_timeout()` | `reqwest`, `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/openai_plugins.rs` | Windows-safe sparse sync and install from `https://github.com/openai/plugins.git` | `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/git.rs` | 12 git helpers including `read_git_inspector_snapshot()`, status, diff, stage, commit, worktrees | std `Command` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/plugin_catalog.rs` | Embedded `plugins/catalog.json` loader and host binary/credential prerequisite checks | `serde_json` |
| 3 | `openagent-runtime` | `crates/openagent-runtime/src/lib.rs` | Public re-exports | none |
| 3 | `openagent-theme` | `crates/openagent-theme/src/lib.rs` | `OpenAgentAssets`, `openagent_mark()`, `OpenAgentTokens`, `apply_appearance()`, `is_dark()`, `subtle_shadow()` | `gpui-kit` |
| 3 | `openagent-theme` | `crates/openagent-theme/src/icons.rs` | `FileIconTone`, `file_icon_for()`, tool and agent state icon/color helpers | `gpui-kit` |
| 3 | `openagent-theme` | `crates/openagent-theme/src/motion.rs` | `pulse_dot()`, `live_beacon()`, `agent_state_pill()`, `fade_reveal()`, formatters; resolves timing and loops from `motion_system` | `gpui-kit` |
| 3 | `openagent-theme` | `crates/openagent-theme/src/motion_system.rs` | Central motion tokens, durations, `EasingPreset`, springs, global `MotionPreference` helpers, `ambient_animation()`, `MotionPresence` | `gpui-kit`, `openagent-protocol` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/models.rs` | Domain models, `BearerToken`, `ProviderSaveRequest`, MCP, skill, hook, git, checkpoint, subagent, automation, bootstrap types | `serde`, `serde_json` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/settings.rs` | `AppSettings`, `GatewaySettings`, `FreehandConfig`, `HarnessMode`, `SettingsSection` (12 variants), theme/mode enums | `serde` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/extensions.rs` | `PluginSource`, `PluginManifest`, `InstalledPlugin`, `PluginPermissionPolicy`, `CredentialSpec`, `SkillMode`, `ToolApprovalDefault`, `PluginCatalogEntry`, `OpenAiMarketplaceEntry`, `PrerequisiteStatus` | `serde` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/stream.rs` | `AgentExecutionState`, `StreamEventKind`, `StreamEvent`, `parse_sse_line()` | `serde`, `serde_json` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/ids.rs` | `define_id!` macro and 10 typed string newtypes | `serde` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/policy.rs` | `WorkspaceRoot`, `WorkspaceTrust`, `CapabilitySet`, `NetworkPolicy`, `EnvPolicy`, `EffectivePolicy`, `PolicyGeneration`, hash-verified `InstructionBundle`, `ContentOrigin` | `serde`, `sha2` |
| 3 | `openagent-protocol` | `crates/openagent-protocol/src/messages.rs` | Canonical messages and blocks, `OpaqueBlock`, `ProviderCompatibility`, `prepare_conversation_for_provider`, `ContinuationState`, replay validation (module-only) | `serde`, `serde_json` |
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
| Secret vault | OS keychain through `keyring` (Windows Credential Manager, macOS Keychain, Linux Secret Service). When the keychain is locked or unavailable, persistent saving is denied with a visible warning and secrets stay in session-only memory. No PowerShell child process is spawned for secrets. Legacy `provider-secrets.json` DPAPI envelopes are detected and left untouched. Redacted `Debug`. Scoped keys for providers, plugins, and MCP servers. | `crates/openagent-runtime/src/secrets.rs` |
| Redaction | `BearerToken` and `ProviderSaveRequest` redact `Debug`; `mask_secret()`, `redact_secrets()`, and `redact_with_values()` scrub token prefixes, `Bearer ` tokens, and exact vault values. `telemetry.rs` wraps every log event in `redact_for_log()` (token patterns plus a `SecretStore`-populated exact-value registry) and scrubs crash reports and diagnostics exports. | `openagent-protocol/src/models.rs`, `openagent-runtime/src/secrets.rs`, `openagent-runtime/src/telemetry.rs` |
| Path and symlink containment | `resolve_contained_path()` blocks `..` escapes, unexpected prefixes, and absolute paths outside root. `skills.rs` canonicalizes skill roots and resources to reject symlink escapes. | `tools.rs`, `skills.rs`, `plugins.rs` |
| Tool approval | The pure policy resolver gates `bash`, subagent bash, and MCP calls (precedence: hard deny, explicit deny from persisted `deny_rules` and plugin policies, trust ceiling, session grants, persistent allow rules, mode default, default ask); `evaluate_permission()` / `evaluate_mcp_permission()` remain exported legacy matchers. | `crates/openagent-runtime/src/policy.rs`, `crates/openagent-runtime/src/freehand.rs` |
| Workspace policy | Pure resolver maps trust, settings, grants, mode, and capability probes to `EffectivePolicy` with a seven-level precedence table and is called by `run_freehand_turn` for every bash, subagent bash, and MCP decision. The trust ceiling reads the persisted workspace trust record; an untrusted workspace hard-denies host execution while no sandbox backend exists. `HostShellExecutor` runs through the policy-scoped `ProcessService` (`basis`: `resolve_policy`, baseline host env allowlist, `FREEHAND_SESSION` as explicit `extra_env`, timeout, cancellation, output cap), while `SandboxAdmission` still reports `Unsupported` on every platform and hooks, git, MCP stdio, and inspector shell spawns are not yet routed through the service. | `openagent-protocol/src/policy.rs`, `openagent-runtime/src/policy.rs`, `openagent-runtime/src/trust.rs`, `openagent-runtime/src/process_service.rs`, `openagent-runtime/src/freehand.rs` |
| Workspace trust records | `store.json` `workspaceTrust` map keyed by validated absolute path; missing records fail closed to untrusted. The chat banner's **Trust workspace** button persists a trusted record; Settings -> Permissions lists trusted workspaces and revokes a record through `set_untrusted`, store save, and a view refresh. | `openagent-runtime/src/trust.rs`, `apps/desktop/src/app.rs`, `features/chat/src/chat_view.rs`, `features/settings/src/settings_view.rs` |
| Handle-based containment | `WorkspaceFs` opens the workspace root once as a `cap-std` directory handle and performs validated handle-relative operations with temp-plus-rename writes and hash checks, so symlink, junction, and swap races cannot redirect writes outside the root. Inspector editor reads and writes route through it (`shell_exec::read_text_file_in` / `write_text_file_in`); Freehand tools do not yet. | `openagent-runtime/src/workspace_fs.rs`, `openagent-runtime/src/shell_exec.rs` |
| Trusted instructions | `InstructionBundle` is immutable and hash-verified on deserialize. Freehand writes transcript format v2 (conversation messages only, with `transcript.json.v1.bak` on migration), persists the session bundle as `instruction-bundle.json`, and compiles each request from the bundle via `instructions::compile_request_messages`. The shell supplies raw workspace `AGENTS.md` text through `FreehandTurnConfig::workspace_instructions` so it is labeled trusted or untrusted. The standalone `harness.rs` compiler is not called by Freehand yet. | `openagent-protocol/src/policy.rs`, `openagent-runtime/src/instructions.rs`, `openagent-runtime/src/freehand.rs`, `apps/desktop/src/app.rs` |
| Memory safety | `unsafe_code = "forbid"` in workspace lints. | `Cargo.toml` |

## Verified gaps and caveats

See [`docs/known-gaps.md`](docs/known-gaps.md) for the updated audit. Highlights:

1. Feature-crate direct I/O is nearly gone: the inspector's former `powershell.exe` / `sh` spawn and direct `std::fs` editor IO now route through `openagent-runtime::shell_exec` callbacks wired in `apps/desktop/src/app.rs`. The only remaining grandfathered entry is one `std::fs::metadata` stat for attached-file sizes in `features/chat/src/chat_view.rs`, tracked by `scripts/guardrails/feature-io-check.mjs`.
2. `ThemeAppearance::System` resolves to `ThemeMode::Light`, and `ExecutionEnv` pills update local UI state only.
3. Non-Windows secret persistence remains in-memory only.
4. `openagent-desktop` full parallel `cargo test --workspace` can hit Windows paging file limits (`os error 1455`); use `-j 1` or `-j 2`.
