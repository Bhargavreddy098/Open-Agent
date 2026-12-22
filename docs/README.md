# Documentation index

This directory holds the technical documentation for `openagent` (`2.0.0`), a native Rust and GPUI Kit desktop coding assistant. The root files stay concise for orientation, and the pages below document the current source implementation down to module symbols, limits, and gaps.

## Reading paths

Pick the path that matches your task.

- **New contributor:** Read [`../README.md`](../README.md), [`../ARCHITECTURE.md`](../ARCHITECTURE.md), and [`development/guardrails-and-testing.md`](development/guardrails-and-testing.md).
- **Agent runtime engineer:** Read [`runtime/freehand.md`](runtime/freehand.md), [`runtime/agent-loop.md`](runtime/agent-loop.md), [`runtime/tools-and-permissions.md`](runtime/tools-and-permissions.md), and [`runtime/persistence-and-security.md`](runtime/persistence-and-security.md).
- **Extension and plugin author:** Read [`../plugins/README.md`](../plugins/README.md), [`extensions/plugins-and-openai-marketplace.md`](extensions/plugins-and-openai-marketplace.md), [`extensions/mcp.md`](extensions/mcp.md), and [`extensions/skills-hooks-memory.md`](extensions/skills-hooks-memory.md).
- **Desktop and UI engineer:** Read [`protocol-and-theme.md`](protocol-and-theme.md), [`desktop/shell-and-wiring.md`](desktop/shell-and-wiring.md), and [`desktop/feature-crates.md`](desktop/feature-crates.md).
- **Security reviewer or auditor:** Read [`runtime/tools-and-permissions.md`](runtime/tools-and-permissions.md), [`runtime/persistence-and-security.md`](runtime/persistence-and-security.md), [`runtime/freehand.md`](runtime/freehand.md), and [`known-gaps.md`](known-gaps.md).

## Documentation map

| Document | Mode | Primary source files |
| --- | --- | --- |
| [`../README.md`](../README.md) | How-to | Workspace entry point, quick start, commands |
| [`../AGENTS.md`](../AGENTS.md) | Reference | Contributor and coding-agent rules, routing table |
| [`../ARCHITECTURE.md`](../ARCHITECTURE.md) | Explanation | Four-tier workspace DAG, 41-file inventory, execution overview |
| [`../FEATURES.md`](../FEATURES.md) | Reference | Implemented user-facing feature catalog by surface |
| [`runtime/freehand.md`](runtime/freehand.md) | Reference and explanation | `crates/openagent-runtime/src/freehand.rs` |
| [`runtime/agent-loop.md`](runtime/agent-loop.md) | Reference | `crates/openagent-runtime/src/agent.rs` (shared HTTP/SSE helpers, hooks) |
| [`runtime/tools-and-permissions.md`](runtime/tools-and-permissions.md) | Reference | `crates/openagent-runtime/src/tools.rs` |
| [`runtime/persistence-and-security.md`](runtime/persistence-and-security.md) | Reference | `store.rs`, `secrets.rs`, `context.rs`, `git.rs` |
| [`extensions/plugins-and-openai-marketplace.md`](extensions/plugins-and-openai-marketplace.md) | Reference | `plugins.rs`, `plugin_catalog.rs`, `openai_plugins.rs`, `plugins/catalog.json` |
| [`extensions/mcp.md`](extensions/mcp.md) | Reference | `crates/openagent-runtime/src/mcp.rs` |
| [`extensions/skills-hooks-memory.md`](extensions/skills-hooks-memory.md) | Reference | `skills.rs`, timed hooks in `agent.rs`, memory wiring |
| [`protocol-and-theme.md`](protocol-and-theme.md) | Reference | `crates/openagent-protocol/`, `crates/openagent-theme/` |
| [`desktop/shell-and-wiring.md`](desktop/shell-and-wiring.md) | Reference and explanation | `apps/desktop/src/` (`app.rs`, `extensions.rs`, `dialogs/palette.rs`) |
| [`desktop/feature-crates.md`](desktop/feature-crates.md) | Reference | `features/workspace/`, `chat/`, `inspector/`, `settings/` |
| [`development/guardrails-and-testing.md`](development/guardrails-and-testing.md) | Reference and how-to | `scripts/guardrails/`, `Cargo.toml`, config files, 97 tests |
| [`known-gaps.md`](known-gaps.md) | Reference | Verified discrepancies, unwired features, and risks |

## Moved pages

Earlier single-file docs remain as short redirect pages so existing bookmarks resolve.

- [`runtime-and-tools.md`](runtime-and-tools.md) redirects to `runtime/`.
- [`mcp-skills-hooks.md`](mcp-skills-hooks.md) redirects to `extensions/`.
- [`ui-and-protocol.md`](ui-and-protocol.md) redirects to `protocol-and-theme.md` and `desktop/`.

## Structure conventions

Each document targets one primary Diataxis mode. Facts cite real crate names, file paths, symbol names, constants, and measured line counts from the workspace. Where code comments disagree with behavior, the documentation describes the code and logs the discrepancy in [`known-gaps.md`](known-gaps.md).
