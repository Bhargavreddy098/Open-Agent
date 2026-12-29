# AGENTS.md

Workspace rulebook for contributors and coding agents working in this repository. Read this page first, then open only the deeper doc your task requires.

## Documentation map

- [`README.md`](README.md) — quick start, provider setup, and workspace commands.
- [`ARCHITECTURE.md`](ARCHITECTURE.md) — four-tier DAG, module layout, and execution flow.
- [`FEATURES.md`](FEATURES.md) — user-facing feature catalog and keyboard shortcuts.
- [`CONTRIBUTING.md`](CONTRIBUTING.md) — development workflow, commit style, and PR checklist.
- [`SECURITY.md`](SECURITY.md) — trust boundaries, secret hygiene, and vulnerability reporting.
- [`docs/README.md`](docs/README.md) — ordered reading paths, complete index, and ownership:
  - Runtime: [`docs/runtime/freehand.md`](docs/runtime/freehand.md), [`docs/runtime/agent-loop.md`](docs/runtime/agent-loop.md), [`docs/runtime/tools-and-permissions.md`](docs/runtime/tools-and-permissions.md), [`docs/runtime/persistence-and-security.md`](docs/runtime/persistence-and-security.md), [`docs/runtime/services.md`](docs/runtime/services.md)
  - Extensions: [`docs/extensions/plugins-and-openai-marketplace.md`](docs/extensions/plugins-and-openai-marketplace.md), [`docs/extensions/mcp.md`](docs/extensions/mcp.md), [`docs/extensions/skills-hooks-memory.md`](docs/extensions/skills-hooks-memory.md)
  - Desktop & UI: [`docs/desktop/protocol-and-theme.md`](docs/desktop/protocol-and-theme.md), [`docs/desktop/shell-and-wiring.md`](docs/desktop/shell-and-wiring.md), [`docs/desktop/feature-crates.md`](docs/desktop/feature-crates.md)
  - Development & gaps: [`docs/development/guardrails-and-testing.md`](docs/development/guardrails-and-testing.md), [`docs/development/observability.md`](docs/development/observability.md), [`docs/development/policy.md`](docs/development/policy.md), [`docs/development/benchmarks.md`](docs/development/benchmarks.md), [`docs/known-gaps.md`](docs/known-gaps.md)

## Four-tier workspace layout

Dependencies flow strictly downward from `apps/` to `crates/`. Feature crates have zero cross-feature dependencies and no dependency on `openagent-runtime`.

| Tier | Path | Crates / contents |
| --- | --- | --- |
| Tier 4 | `apps/` | `apps/desktop` (`openagent-desktop`, lib `openagent_desktop`, binary `openagent`) |
| Tier 3 | `crates/` | `openagent-protocol`, `openagent-theme`, `openagent-sandbox-windows`, `openagent-runtime` |
| Tier 2 | `features/` | `workspace` (`openagent-feature-workspace`), `chat` (`openagent-feature-chat`), `inspector` (`openagent-feature-inspector`), `settings` (`openagent-feature-settings`) |
| Tier 1 | `plugins/` | Offline 11-category `catalog.json` and 6 bundled `SKILL.md` skills |

## Commands

Run from the repository root:

```powershell
cargo run -p openagent-desktop
cargo test -j 1 --workspace -- --test-threads=1
cargo clippy -j 1 --workspace --all-targets -- -D warnings
cargo fmt --all -- --check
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
5. **Tokens stay in `openagent-theme`.** Raw hex/RGBA color literals live exclusively in `crates/openagent-theme/src/`. Feature and app crates consume `cx.theme()`, typography roles (`TypeRole`), and motion helpers (`openagent_theme::motion`).
6. **Zero cross-feature deps & zero direct feature I/O.** Crates under `features/*` depend only on `gpui-kit`, `openagent-protocol`, `openagent-theme`, and `serde_json` (in `openagent-feature-chat`). Wire interactions through `apps/desktop/src/app/` and `apps/desktop/src/extensions/`. Direct `std::fs`, `std::process`, and network clients in `features/` are banned and enforced by `scripts/guardrails/arch-check.mjs` and `feature-io-check.mjs`.
7. **Workspace path containment.** Route filesystem paths in `crates/openagent-runtime/src/tool/tools/` and `config/skills/` through `resolve_contained_path` and canonical prefix checks. New handle-based file operations belong in `crates/openagent-runtime/src/project/workspace_fs/` (`WorkspaceFs`), never in a canonicalize-then-reopen-by-name pattern.
8. **Secret hygiene.** Never persist raw API keys or plugin tokens into `store.json` or print them in errors. Wrap tokens in `BearerToken`, store via `SecretStore` (OS keychain through `keyring`, session-only fallback with a warning when unavailable, redacted `Debug`, scoped keys `plugin:<id>:<ENV>` / `mcp:<id>:<ENV>`), mask with `mask_secret`, and scrub errors with `redact_secrets` / `redact_with_values`.
9. **Window button hit-testing.** In `features/workspace/src/title_bar/`, keep `window.prevent_default()` and `cx.stop_propagation()` on interactive buttons and `window.start_window_move()` only on `drag_spacer` divs.

## Codebase discovery (Graphify)

This repository (`Bhargavreddy098/Open-Agent`) is indexed remotely by the Graphify MCP server (`https://api.graphify.com/mcp`, configured in the Graphify plugin). When exploring or reviewing code here:

- Prefer targeted `graphify_explore` MCP queries (pass `symbols`, a focused `question`, or `files`, and a small `limit`; use `intent: "change"` when editing to include external callers, sibling implementations, and linked tests) instead of broad greps and full-file reads.
- Use specialized Graphify tools when narrower output saves tokens: `query_graph` (how something works), `graphify_find` / `graphify_node` (symbol lookup and definition), `graphify_callers` / `graphify_trace` (callers and call paths), `graphify_impact` (blast radius), `graphify_tests_for` (linked tests), `graphify_file_neighbors` / `graphify_imports_exports` (file deps), and `graphify_rank_files` (relevant files).
- Treat line-numbered source returned by `graphify_explore` as already read, and minimize redundant full-file reads. Note that `graphify_node` may return `resolved: semantic` with a substituted symbol when no exact match exists — verify before citing or editing.
- Graphify indexes pushed GitHub commits automatically (no local index sync command). Always read local files directly before editing or when investigating uncommitted changes, unpushed branches, macros, dynamic dispatch, or moved/deleted paths.
- Use `recall` for saved repository context; call `remember` only when the user explicitly asks to persist context.
- Never compromise correctness, security, testing, or QA for token savings.

## Quick routing

| Change | Path |
| --- | --- |
| Domain types, IDs, models, settings, stream events | `crates/openagent-protocol/src/` (`ids.rs`, `models/`, `extensions.rs`, `settings/`, `stream.rs`) |
| Canonical messages, opaque blocks, continuation state | `crates/openagent-protocol/src/messages/` |
| Policy types & instruction bundle contracts | `crates/openagent-protocol/src/policy/` |
| Colors, icons, fonts, typography, components, motion | `crates/openagent-theme/src/` (`lib.rs`, `tokens/`, `components/`, `motion/`, `typography.rs`, `icons.rs`) |
| Built-in tools, MCP routing, permission rules | `crates/openagent-runtime/src/tool/tools/` (3 core tools: `bash`, `update_plan`, `spawn_subagent`, plus dynamic MCP and `load_skill`) |
| Shared HTTP helpers, model discovery, `AgentEvent`, timed hooks | `crates/openagent-runtime/src/config/agent/` |
| Managed gateway client, routing, SSE streaming | `crates/openagent-runtime/src/gateway/` |
| Active Freehand harness, extensions dispatch, transcript | `crates/openagent-runtime/src/session/freehand/` |
| Context compaction, request compiler, instruction bundles | `crates/openagent-runtime/src/session/` (`context/`, `harness/`, `instructions/`) |
| Pooled stdio and Streamable HTTP MCP client | `crates/openagent-runtime/src/mcp/` |
| Plugins, manifests, offline catalog, OpenAI marketplace sync | `crates/openagent-runtime/src/config/` (`plugins/`, `plugin_catalog.rs`, `openai_plugins.rs`), `plugins/catalog.json` |
| Agent Skills discovery, containment, `load_skill` | `crates/openagent-runtime/src/config/skills/`, `plugins/skills/` |
| Secrets vault and redaction | `crates/openagent-runtime/src/config/secrets/` |
| Tracing, redaction registry, crash reports, diagnostics export | `crates/openagent-runtime/src/config/telemetry/`, startup wiring in `apps/desktop/src/lib.rs` |
| Signed update manifest verification & staging (module-only) | `crates/openagent-runtime/src/config/update/` |
| Policy resolver and workspace trust records | `crates/openagent-runtime/src/permission/` (`policy/`, `trust.rs`) |
| Policy-scoped process service, shell exec, PTY terminal | `crates/openagent-runtime/src/process/` (`process_service/`, `shell_exec/`, `terminal/`) |
| Git helpers, hunk review, handle-based `WorkspaceFs` | `crates/openagent-runtime/src/project/` (`git.rs`, `review/`, `workspace_fs/`) |
| `store.json`, SQLite authority, billing, recovery, leases, attempts | `crates/openagent-runtime/src/storage/` (`store/`, `db/`, `billing/`, `recovery/`, `lease/`, `attempt/`) |
| Title bar or sidebar | `features/workspace/src/` (`title_bar/`, `sidebar/`) |
| Welcome view, composer, model picker, transcript, tool cards | `features/chat/src/` (`chat_view/`, `composer/`, `model_picker/`, `approval_card/`, `tool_cards/`) |
| Right inspector hub, diff, files/editor, terminal, worktrees, automations | `features/inspector/src/inspector_view/` |
| Settings sections, **Plugins & MCP**, **OpenAI Plugins**, **Skills**, **Hooks** | `features/settings/src/` (`settings_view/`, `extensions_view/`) |
| Host shell, extension wiring, Command Palette, event pump | `apps/desktop/src/` (`lib.rs`, `app/`, `extensions/`, `dialogs/palette.rs`) |
| Benchmarks & regression gate | `crates/openagent-runtime/benches/baseline.rs`, `scripts/bench/gate.mjs` |

## Verification

Before claiming a code change is complete:

1. Run `cargo test -j 1 --workspace -- --test-threads=1` (`node` required on `PATH` for MCP/Freehand tests).
2. Run `cargo clippy -j 1 --workspace --all-targets -- -D warnings`.
3. Run `cargo fmt --all -- --check`.
4. Run `powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1` (or `sh scripts/guardrails.sh`). It runs 7 checks: `arch-check`, `file-size`, `folder-shape`, `doc-check`, `feature-io-check`, `typography-check`, and `motion-check`.
5. For UI changes, run `cargo run -p openagent-desktop` and check affected views in light and dark themes.
6. Update affected docs, [`docs/known-gaps.md`](docs/known-gaps.md), and [`scripts/guardrails/doc-symbols.json`](scripts/guardrails/doc-symbols.json) in the same change. Do not hardcode file, line, or test counts that rot.

CI ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)) blocks on Windows with `cargo fmt --all -- --check`, Clippy with `-D warnings`, `cargo test -j 1 --workspace`, the redaction canary test (`cargo test -j 1 -p openagent-runtime telemetry`), and `node scripts/guardrails/run.mjs`. An advisory benchmark gate (`cargo bench -j 1 -p openagent-runtime --bench baseline` plus `node scripts/bench/gate.mjs`, `continue-on-error`) flags regressions beyond 3 combined standard deviations. Linux and macOS compile jobs are advisory.
