# Documentation index

This directory holds the technical documentation for `openagent` (`2.0.0`), a native Rust and GPUI Kit desktop coding assistant. The root files stay concise for quick orientation, and the pages below document the actual implementation down to module symbols, state machines, limits, and gaps.

## Reading paths

Pick the path that matches your task.

- **New contributor.** Read [`../README.md`](../README.md), [`../ARCHITECTURE.md`](../ARCHITECTURE.md), and [`development/guardrails-and-testing.md`](development/guardrails-and-testing.md).
- **Agent runtime engineer.** Read [`runtime/agent-loop.md`](runtime/agent-loop.md), [`runtime/tools-and-permissions.md`](runtime/tools-and-permissions.md), [`runtime/freehand.md`](runtime/freehand.md), and [`runtime/persistence-and-security.md`](runtime/persistence-and-security.md).
- **Extension author.** Read [`../plugins/README.md`](../plugins/README.md), [`extensions/mcp.md`](extensions/mcp.md), and [`extensions/skills-hooks-memory.md`](extensions/skills-hooks-memory.md).
- **Desktop and UI engineer.** Read [`protocol-and-theme.md`](protocol-and-theme.md), [`desktop/shell-and-wiring.md`](desktop/shell-and-wiring.md), and [`desktop/feature-crates.md`](desktop/feature-crates.md).
- **Security reviewer or auditor.** Read [`runtime/tools-and-permissions.md`](runtime/tools-and-permissions.md), [`runtime/persistence-and-security.md`](runtime/persistence-and-security.md), [`runtime/freehand.md`](runtime/freehand.md), and [`known-gaps.md`](known-gaps.md).

## Documentation map

| Document | Mode | Primary source files |
| --- | --- | --- |
| [`../README.md`](../README.md) | How-to | Workspace entry point, quick start, commands |
| [`../AGENTS.md`](../AGENTS.md) | Reference | Contributor and coding-agent rules, routing table |
| [`../ARCHITECTURE.md`](../ARCHITECTURE.md) | Explanation | Four-tier workspace DAG, crate inventory, execution overview |
| [`../FEATURES.md`](../FEATURES.md) | Reference | Implemented user-facing feature catalog by surface |
| [`runtime/agent-loop.md`](runtime/agent-loop.md) | Reference and explanation | `crates/openagent-runtime/src/agent.rs` |
| [`runtime/freehand.md`](runtime/freehand.md) | Reference and explanation | `crates/openagent-runtime/src/freehand.rs` |
| [`runtime/tools-and-permissions.md`](runtime/tools-and-permissions.md) | Reference | `crates/openagent-runtime/src/tools.rs` |
| [`runtime/persistence-and-security.md`](runtime/persistence-and-security.md) | Reference | `store.rs`, `secrets.rs`, `context.rs`, `git.rs` |
| [`extensions/mcp.md`](extensions/mcp.md) | Reference | `crates/openagent-runtime/src/mcp.rs` |
| [`extensions/skills-hooks-memory.md`](extensions/skills-hooks-memory.md) | Reference | `skills.rs`, hook execution in `agent.rs`, memory wiring |
| [`protocol-and-theme.md`](protocol-and-theme.md) | Reference | `crates/openagent-protocol/`, `crates/openagent-theme/` |
| [`desktop/shell-and-wiring.md`](desktop/shell-and-wiring.md) | Reference and explanation | `apps/desktop/src/` |
| [`desktop/feature-crates.md`](desktop/feature-crates.md) | Reference | `features/workspace/`, `chat/`, `inspector/`, `settings/` |
| [`development/guardrails-and-testing.md`](development/guardrails-and-testing.md) | Reference and how-to | `scripts/guardrails/`, `Cargo.toml`, config files, 37 tests |
| [`known-gaps.md`](known-gaps.md) | Reference | Verified discrepancies, unwired features, and risks |

## Moved pages

Earlier single-file docs remain as short redirect pages so existing bookmarks resolve.

- [`runtime-and-tools.md`](runtime-and-tools.md) redirects to `runtime/`.
- [`mcp-skills-hooks.md`](mcp-skills-hooks.md) redirects to `extensions/`.
- [`ui-and-protocol.md`](ui-and-protocol.md) redirects to `protocol-and-theme.md` and `desktop/`.

## Structure conventions

Each document targets one primary Diataxis mode. Facts cite real crate names, file paths, symbol names, constants, and line counts from the workspace. Where code comments disagree with behavior, the documentation describes the code and logs the discrepancy in [`known-gaps.md`](known-gaps.md).
