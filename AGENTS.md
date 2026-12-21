# AGENTS.md

Concise workspace rulebook for contributors and coding agents working in `d:\craft\claude-code-desktop`. Read this page first, then open only the deeper doc your task requires.

## Documentation map

- [`README.md`](README.md) for quick start, provider setup, and workspace commands.
- [`ARCHITECTURE.md`](ARCHITECTURE.md) for the four-tier layout, crate and file inventory, dependency DAG, and execution flow.
- [`FEATURES.md`](FEATURES.md) for the user-facing feature catalog and shortcuts.
- [`docs/README.md`](docs/README.md) for reading paths and the complete `docs/` index:
  - Runtime: [`docs/runtime/agent-loop.md`](docs/runtime/agent-loop.md), [`docs/runtime/freehand.md`](docs/runtime/freehand.md), [`docs/runtime/tools-and-permissions.md`](docs/runtime/tools-and-permissions.md), [`docs/runtime/persistence-and-security.md`](docs/runtime/persistence-and-security.md)
  - Extensions: [`docs/extensions/mcp.md`](docs/extensions/mcp.md), [`docs/extensions/skills-hooks-memory.md`](docs/extensions/skills-hooks-memory.md)
  - Protocol, theme, and UI: [`docs/protocol-and-theme.md`](docs/protocol-and-theme.md), [`docs/desktop/shell-and-wiring.md`](docs/desktop/shell-and-wiring.md), [`docs/desktop/feature-crates.md`](docs/desktop/feature-crates.md)
  - Verification and gaps: [`docs/development/guardrails-and-testing.md`](docs/development/guardrails-and-testing.md), [`docs/known-gaps.md`](docs/known-gaps.md)

## Four-tier workspace layout

Dependencies flow strictly downward from `apps/` to `crates/`. Feature crates have zero cross-feature dependencies and no dependency on `openagent-runtime`.

| Tier | Path | Crates / contents |
| --- | --- | --- |
| Tier 4 | `apps/` | `apps/desktop` (`openagent-desktop`, lib `openagent_desktop`, binary `openagent`) |
| Tier 3 | `crates/` | `openagent-protocol`, `openagent-theme`, `openagent-runtime` |
| Tier 2 | `features/` | `workspace` (`openagent-feature-workspace`), `chat` (`openagent-feature-chat`), `inspector` (`openagent-feature-inspector`), `settings` (`openagent-feature-settings`) |
| Tier 1 | `plugins/` | Extension contract documentation (`SKILL.md` skills, MCP stdio servers, lifecycle shell hooks) |

## Commands

Run from `d:\craft\claude-code-desktop`:

```powershell
cargo run -p openagent-desktop
cargo test --workspace
cargo clippy --workspace --all-targets
powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1
cargo build --release -p openagent-desktop
```

## Non-negotiable rules

1. **No `unsafe` code.** `[workspace.lints.rust]` enforces `unsafe_code = "forbid"` and `missing_docs = "warn"`.
2. **Strict Clippy.** `clippy::all = "warn"`, `clippy::pedantic = "warn"`, `unwrap_used = "warn"`, `expect_used = "warn"`, and `panic = "warn"`. See [`clippy.toml`](clippy.toml) (`msrv = "1.85"`, `cognitive-complexity-threshold = 25`, `too-many-arguments-threshold = 7`).
3. **Formatting.** Edition `2024`, `max_width = 100`, `tab_spaces = 4`, `merge_derives = true`, `use_field_init_shorthand = true`, `use_try_shorthand = true` ([`.rustfmt.toml`](.rustfmt.toml)).
4. **Single UI dependency.** `gpui-kit = "1.0.0"` is the only UI crate in `[workspace.dependencies]`.
5. **Tokens stay in `openagent-theme`.** Raw hex and RGBA color literals live exclusively in `crates/openagent-theme/src/lib.rs`. Feature and app crates consume `cx.theme()`.
6. **Zero cross-feature deps.** Crates under `features/*` (`openagent-feature-*`) may depend only on `gpui-kit`, `openagent-protocol`, `openagent-theme`, and `serde_json` (in `openagent-feature-chat`). Wire interactions through `apps/desktop/src/app.rs`. Enforced by `scripts/guardrails/arch-check.mjs`.
7. **Workspace path containment.** Route filesystem tool paths in `openagent-runtime/src/tools.rs` through `resolve_contained_path`.
8. **Secret hygiene.** Never persist raw API keys into `store.json` or print them in errors. Wrap tokens in `BearerToken`, encrypt via `SecretStore` (Windows DPAPI), mask with `mask_secret`, and scrub errors with `redact_secrets`. (See [`docs/known-gaps.md`](docs/known-gaps.md) for current `SecretStore` `Debug` and unmasked input caveats.)
9. **Window button hit-testing.** In `features/workspace/src/title_bar.rs`, keep `window.prevent_default()` and `cx.stop_propagation()` on interactive buttons and `window.start_window_move()` only on `drag_spacer` divs.

## Quick routing

| Change | File(s) |
| --- | --- |
| Domain type, enum, or ID newtype | `crates/openagent-protocol/src/` (`ids.rs`, `models.rs`, `settings.rs`, `stream.rs`) |
| Colors, icons, shimmer, spinner, pulse | `crates/openagent-theme/src/` (`lib.rs`, `icons.rs`, `motion.rs`) |
| Built-in tool, permission rule, or path sandbox | `crates/openagent-runtime/src/tools.rs` (3 tools: `bash`, `update_plan`, `spawn_subagent`; keep `builtin_tools()`, `tool_definitions_json()`, `is_read_only_tool()` in sync) |
| Shared HTTP helpers, model discovery, `AgentEvent`, hooks | `crates/openagent-runtime/src/agent.rs` |
| Foundational Freehand harness, `bash` + optional `update_plan` / `spawn_subagent`, editable transcript | `crates/openagent-runtime/src/freehand.rs` |
| Pooled MCP stdio client | `crates/openagent-runtime/src/mcp.rs` |
| Skill discovery and `SKILL.md` frontmatter | `crates/openagent-runtime/src/skills.rs` |
| Persistence schema | `crates/openagent-runtime/src/store.rs` |
| Title bar or sidebar | `features/workspace/src/` |
| Welcome view, composer, transcript, tool cards, plan rail | `features/chat/src/` |
| Right inspector hub, diff, files/editor, terminal, worktrees, checkpoints, automations | `features/inspector/src/inspector_view.rs` |
| Any of the 11 Settings sections | `features/settings/src/settings_view.rs` |
| Library init and global keybindings | `apps/desktop/src/lib.rs` |
| Command Palette, callback wiring, 16 ms `mpsc` pump | `apps/desktop/src/dialogs/palette.rs`, `apps/desktop/src/app.rs` |

## Verification

Before claiming a code change is complete:

1. Run `cargo test --workspace` (37 `#[test]` functions; `mcp.rs` requires `node` on `PATH`).
2. Run `cargo clippy --workspace --all-targets`.
3. Run `powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1` (or `sh scripts/guardrails.sh`).
4. For UI changes, run `cargo run -p openagent-desktop` and check affected views in light and dark themes.
