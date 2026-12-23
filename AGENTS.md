# AGENTS.md

Concise workspace rulebook for contributors and coding agents working in `d:\craft\code-desktop`. Read this page first, then open only the deeper doc your task requires.

## Documentation map

- [`README.md`](README.md) for quick start, provider setup, and workspace commands.
- [`ARCHITECTURE.md`](ARCHITECTURE.md) for the four-tier layout, crate and file inventory, dependency DAG, and execution flow.
- [`FEATURES.md`](FEATURES.md) for the user-facing feature catalog and shortcuts.
- [`docs/README.md`](docs/README.md) for reading paths and the complete `docs/` index:
	- Runtime: [`docs/runtime/freehand.md`](docs/runtime/freehand.md), [`docs/runtime/agent-loop.md`](docs/runtime/agent-loop.md), [`docs/runtime/tools-and-permissions.md`](docs/runtime/tools-and-permissions.md), [`docs/runtime/persistence-and-security.md`](docs/runtime/persistence-and-security.md)
	- Extensions: [`docs/extensions/plugins-and-openai-marketplace.md`](docs/extensions/plugins-and-openai-marketplace.md), [`docs/extensions/mcp.md`](docs/extensions/mcp.md), [`docs/extensions/skills-hooks-memory.md`](docs/extensions/skills-hooks-memory.md)
	- Protocol, theme, and UI: [`docs/protocol-and-theme.md`](docs/protocol-and-theme.md), [`docs/desktop/shell-and-wiring.md`](docs/desktop/shell-and-wiring.md), [`docs/desktop/feature-crates.md`](docs/desktop/feature-crates.md)
	- Verification and gaps: [`docs/development/guardrails-and-testing.md`](docs/development/guardrails-and-testing.md), [`docs/development/observability.md`](docs/development/observability.md), [`docs/development/policy.md`](docs/development/policy.md), [`docs/development/runtime-services.md`](docs/development/runtime-services.md), [`docs/development/benchmarks.md`](docs/development/benchmarks.md), [`docs/known-gaps.md`](docs/known-gaps.md)

## Four-tier workspace layout

Dependencies flow strictly downward from `apps/` to `crates/`. Feature crates have zero cross-feature dependencies and no dependency on `openagent-runtime`.

| Tier | Path | Crates / contents |
| --- | --- | --- |
| Tier 4 | `apps/` | `apps/desktop` (`openagent-desktop`, lib `openagent_desktop`, binary `openagent`) |
| Tier 3 | `crates/` | `openagent-protocol`, `openagent-theme`, `openagent-sandbox-windows`, `openagent-runtime` |
| Tier 2 | `features/` | `workspace` (`openagent-feature-workspace`), `chat` (`openagent-feature-chat`), `inspector` (`openagent-feature-inspector`), `settings` (`openagent-feature-settings`) |
| Tier 1 | `plugins/` | Offline 11-category `catalog.json` and 6 bundled `SKILL.md` skills |

## Commands

Run from `d:\craft\code-desktop`:

```powershell
cargo run -p openagent-desktop
cargo test -j 1 --workspace
cargo clippy -j 1 --workspace --all-targets
powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1
cargo bench -j 1 -p openagent-runtime --bench baseline
node scripts/bench/gate.mjs
cargo build -j 1 --release -p openagent-desktop
```

## Non-negotiable rules

1. **No `unsafe` code outside the audited Windows leaf crate.** `[workspace.lints.rust]` enforces `unsafe_code = "forbid"` and `missing_docs = "warn"`; only `crates/openagent-sandbox-windows` is exempted for audited Win32 `AppContainer`, Job Object, DACL, and `CurrentUser` DPAPI FFI (`#![deny(unsafe_op_in_unsafe_fn)]`).
2. **Strict Clippy.** `clippy::all = "warn"`, `clippy::pedantic = "warn"`, `unwrap_used = "warn"`, `expect_used = "warn"`, and `panic = "warn"`. See [`clippy.toml`](clippy.toml) (`msrv = "1.85"`, `cognitive-complexity-threshold = 25`, `too-many-arguments-threshold = 7`).
3. **Formatting.** Edition `2024`, `max_width = 100`, `tab_spaces = 4`, `merge_derives = true`, `use_field_init_shorthand = true`, `use_try_shorthand = true` ([`.rustfmt.toml`](.rustfmt.toml)).
4. **Single UI dependency.** `gpui-kit = "1.0.0"` is the only UI crate in `[workspace.dependencies]`.
5. **Tokens stay in `openagent-theme`.** Raw hex and RGBA color literals live exclusively in `crates/openagent-theme/src/lib.rs`. Feature and app crates consume `cx.theme()`.
6. **Zero cross-feature deps.** Crates under `features/*` (`openagent-feature-*`) may depend only on `gpui-kit`, `openagent-protocol`, `openagent-theme`, and `serde_json` (in `openagent-feature-chat`). Wire interactions through `apps/desktop/src/app.rs` and `apps/desktop/src/extensions.rs`. Enforced by `scripts/guardrails/arch-check.mjs`. Direct `std::fs`, `std::process`, and network clients in `features/` are banned; legacy usages are tracked in `scripts/guardrails/feature-io-grandfather.json` by `feature-io-check.mjs` and the list only shrinks.
7. **Workspace path containment.** Route filesystem paths in `openagent-runtime/src/tools.rs` and `skills.rs` through `resolve_contained_path` and canonical prefix checks. New handle-based file operations belong in `openagent-runtime/src/workspace_fs.rs` (`WorkspaceFs`), never in a canonicalize-then-reopen-by-name pattern.
8. **Secret hygiene.** Never persist raw API keys or plugin tokens into `store.json` or print them in errors. Wrap tokens in `BearerToken`, store via `SecretStore` (OS keychain through `keyring`, session-only fallback with a warning when unavailable, redacted `Debug`, scoped keys `plugin:<id>:<ENV>` / `mcp:<id>:<ENV>`), mask with `mask_secret`, and scrub errors with `redact_secrets` / `redact_with_values`.
9. **Window button hit-testing.** In `features/workspace/src/title_bar.rs`, keep `window.prevent_default()` and `cx.stop_propagation()` on interactive buttons and `window.start_window_move()` only on `drag_spacer` divs.

## Quick routing

| Change | File(s) |
| --- | --- |
| Domain type, enum, or ID newtype | `crates/openagent-protocol/src/` (`ids.rs`, `models.rs`, `extensions.rs`, `settings.rs`, `stream.rs`) |
| Colors, icons, shimmer, spinner, pulse | `crates/openagent-theme/src/` (`lib.rs`, `icons.rs`, `motion.rs`) |
| Built-in tools, MCP routing, permission rules | `crates/openagent-runtime/src/tools.rs` (3 core tools: `bash`, `update_plan`, `spawn_subagent`, plus dynamic MCP and `load_skill`) |
| Shared HTTP helpers, model discovery, `AgentEvent`, timed hooks | `crates/openagent-runtime/src/agent.rs` |
| Active Freehand harness, extensions dispatch, editable transcript | `crates/openagent-runtime/src/freehand.rs` |
| Pooled stdio and Streamable HTTP MCP client | `crates/openagent-runtime/src/mcp.rs` |
| Plugins, manifests, offline catalog, OpenAI marketplace sync | `crates/openagent-runtime/src/` (`plugins.rs`, `plugin_catalog.rs`, `openai_plugins.rs`), `plugins/catalog.json` |
| Agent Skills discovery, containment, progressive catalog, `load_skill` | `crates/openagent-runtime/src/skills.rs`, `plugins/skills/` |
| Persistence schema and atomic writes | `crates/openagent-runtime/src/store.rs` |
| Secrets vault and redaction | `crates/openagent-runtime/src/secrets.rs` |
| Title bar or sidebar | `features/workspace/src/` |
| Welcome view, composer, transcript, tool cards, plan rail | `features/chat/src/` |
| Right inspector hub, diff, files/editor, terminal, worktrees, checkpoints, automations | `features/inspector/src/inspector_view.rs` |
| 12 Settings sections, unified **Plugins & MCP**, **OpenAI Plugins**, **Skills**, **Hooks** | `features/settings/src/` (`settings_view.rs`, `extensions_view.rs`) |
| Tracing, redaction registry, crash reports, diagnostics export | `crates/openagent-runtime/src/telemetry.rs`, startup wiring in `apps/desktop/src/lib.rs` |
| Pure workspace policy resolver and precedence (called per tool decision by `run_freehand_turn`), trust ceiling inputs | `crates/openagent-protocol/src/policy.rs`, `crates/openagent-runtime/src/policy.rs` |
| Workspace trust records, trust banner and Settings -> Permissions Trusted Workspaces revoke wiring | `crates/openagent-runtime/src/trust.rs`, `apps/desktop/src/app.rs`, `features/chat/src/chat_view.rs`, `features/settings/src/settings_view.rs` |
| Handle-based `WorkspaceFs` containment (inspector editor read/write and workspace file listing) | `crates/openagent-runtime/src/workspace_fs.rs`, `crates/openagent-runtime/src/shell_exec.rs` |
| Trusted instruction bundle core and transcript v2 helpers (wired into Freehand) | `crates/openagent-runtime/src/instructions.rs` |
| SQLite authority (migrations, leases, attempts, `billed_usage`, `recovery_transactions`; module-only) | `crates/openagent-runtime/src/db.rs` |
| Billing ledger service, recovery transaction engine (module-only) | `crates/openagent-runtime/src/billing.rs`, `crates/openagent-runtime/src/recovery.rs` |
| Workspace write lease state machine, retry classification (module-only) | `crates/openagent-runtime/src/lease.rs`, `crates/openagent-runtime/src/attempt.rs` |
| Policy-scoped process service (wired into Freehand host bash) and fail-closed sandbox admission | `crates/openagent-runtime/src/process_service.rs`, `crates/openagent-runtime/src/freehand.rs` |
| Request compiler, origin labels, revision-keyed context cache, compaction guard (module-only) | `crates/openagent-runtime/src/harness.rs` |
| PTY terminal emulator, change origins and hunk review (module-only) | `crates/openagent-runtime/src/terminal.rs`, `crates/openagent-runtime/src/review.rs` |
| Signed update manifest verification and crash-safe staging (module-only) | `crates/openagent-runtime/src/update.rs` |
| Canonical messages, opaque provider blocks, continuation state (protocol types only) | `crates/openagent-protocol/src/messages.rs` |
| Benchmark baseline harness and regression gate | `crates/openagent-runtime/benches/baseline.rs`, `scripts/bench/gate.mjs` |
| Library init and global keybindings | `apps/desktop/src/lib.rs` |
| Host shell, extension wiring, Command Palette, 16 ms `mpsc` pump | `apps/desktop/src/` (`app.rs`, `extensions.rs`, `dialogs/palette.rs`) |

## Verification

Before claiming a code change is complete:

1. Run `cargo test -j 1 --workspace` (the `mcp.rs` and `freehand.rs` MCP tests require `node` on `PATH`).
2. Run `cargo clippy -j 1 --workspace --all-targets`.
3. Run `powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1` (or `sh scripts/guardrails.sh`). It runs `arch-check`, `file-size`, `folder-shape`, `doc-check` (relative doc links resolve, `scripts/guardrails/doc-symbols.json` symbols exist in source, no stale hardcoded counts), and `feature-io-check` (no new direct I/O in feature crates).
4. For UI changes, run `cargo run -p openagent-desktop` and check affected views in light and dark themes.
5. Update affected docs, `docs/known-gaps.md`, and source comments in the same change. Do not hardcode file, line, or test counts that rot.

CI ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)) blocks on Windows with `cargo fmt --all -- --check`, Clippy with `-D warnings`, `cargo test -j 1 --workspace`, the redaction canary test (`cargo test -j 1 -p openagent-runtime telemetry`), and `node scripts/guardrails/run.mjs`. An advisory benchmark gate (`cargo bench -j 1 -p openagent-runtime --bench baseline` plus `node scripts/bench/gate.mjs`, `continue-on-error`) flags cases that slow beyond 3 combined standard deviations of the recorded baseline. Linux and macOS compile jobs are advisory.
