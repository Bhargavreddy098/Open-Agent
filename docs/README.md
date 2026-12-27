# Documentation index

Technical documentation for `openagent` (`2.0.0`), a native Rust and GPUI Kit desktop coding assistant. Root documents cover orientation and governance; active technical docs live under `docs/`; historical and in-progress plans are archived under `docs/plans/`.

## User and setup

- [`../README.md`](../README.md) — quick start, provider and managed gateway setup, workspace commands.
- [`../FEATURES.md`](../FEATURES.md) — implemented user-facing features and keyboard shortcuts.
- [`../CONTRIBUTING.md`](../CONTRIBUTING.md) — local setup, branch/PR style, and verification checklist.
- [`../SECURITY.md`](../SECURITY.md) — security invariants, secret hygiene, and vulnerability reporting.
- [`../backend/README.md`](../backend/README.md) — managed gateway and Bifrost Docker setup.

## Internals (recommended reading order)

Read in sequence to understand how the workspace fits together:

1. [`../ARCHITECTURE.md`](../ARCHITECTURE.md) — four-tier DAG, module layout, and execution flow.
2. [`desktop/protocol-and-theme.md`](desktop/protocol-and-theme.md) — `openagent-protocol` contracts and `openagent-theme` design system.
3. [`runtime/agent-loop.md`](runtime/agent-loop.md) — shared HTTP/SSE helpers, model discovery, `AgentEvent`, and hooks.
4. [`runtime/freehand.md`](runtime/freehand.md) — active direct host Freehand harness and editable transcript.
5. [`runtime/tools-and-permissions.md`](runtime/tools-and-permissions.md) — core built-in tools, extension routing, path containment, and permissions.
6. [`development/policy.md`](development/policy.md) — workspace trust, capabilities, and policy precedence.
7. [`runtime/persistence-and-security.md`](runtime/persistence-and-security.md) — `store.json`, OS keychain secrets, context compaction, and git helpers.
8. [`runtime/services.md`](runtime/services.md) — foundational runtime services (`db`, `billing`, `recovery`, `lease`, `attempt`, `process_service`, `harness`, `terminal`, `review`, `update`, `messages`).
9. [`extensions/plugins-and-openai-marketplace.md`](extensions/plugins-and-openai-marketplace.md) — unified plugins, `plugins/catalog.json`, and `openai/plugins` sync.
10. [`extensions/mcp.md`](extensions/mcp.md) — pooled stdio and Streamable HTTP MCP client.
11. [`extensions/skills-hooks-memory.md`](extensions/skills-hooks-memory.md) — Agent Skills discovery, dynamic `load_skill`, hooks, and `AGENTS.md` memory.
12. [`desktop/shell-and-wiring.md`](desktop/shell-and-wiring.md) — `OpenAgentShell`, event pumping, extension wiring, and command palette.
13. [`desktop/feature-crates.md`](desktop/feature-crates.md) — the four Tier 2 feature crates.

## Development, operations, and gaps

- [`../AGENTS.md`](../AGENTS.md) — workspace rules, routing table, and CI summary.
- [`development/guardrails-and-testing.md`](development/guardrails-and-testing.md) — lints, all 7 guardrail checks, and test strategy.
- [`development/observability.md`](development/observability.md) — tracing, log redaction, crash reports, and diagnostics export.
- [`development/benchmarks.md`](development/benchmarks.md) — benchmark baseline harness, regression gate, and desktop smoke script.
- [`known-gaps.md`](known-gaps.md) — verified discrepancies, unwired features, remaining feasibility spike, and risks.

## Documentation ownership

| Area | Owner doc | Primary code path |
| --- | --- | --- |
| Quick start & onboarding | [`../README.md`](../README.md) | `Cargo.toml`, `.env.example` |
| Contributor & agent rules | [`../AGENTS.md`](../AGENTS.md), [`../CONTRIBUTING.md`](../CONTRIBUTING.md) | `scripts/guardrails/`, `.github/workflows/ci.yml` |
| Security invariants | [`../SECURITY.md`](../SECURITY.md) | `crates/openagent-sandbox-windows/`, `config/secrets/`, `permission/` |
| Architecture & DAG | [`../ARCHITECTURE.md`](../ARCHITECTURE.md) | `apps/`, `features/`, `crates/`, `plugins/` |
| Runtime harness & tools | `docs/runtime/*` | `crates/openagent-runtime/src/` |
| Plugins, MCP, skills | `docs/extensions/*`, [`../plugins/README.md`](../plugins/README.md) | `crates/openagent-runtime/src/{mcp,config}/`, `plugins/` |
| Protocol, theme & UI | `docs/desktop/*` | `crates/openagent-{protocol,theme}/`, `features/`, `apps/desktop/` |
| Guardrails, policy, telemetry, perf | `docs/development/*` | `scripts/`, `config/telemetry/`, `permission/policy/`, `benches/` |
| Open gaps & risks | [`known-gaps.md`](known-gaps.md) | Workspace-wide |

## Archived plans and audits (`docs/plans/`)

Historical designs and in-progress roadmaps kept for context. When they disagree with active docs above, the active docs and source code win.

- [`plans/refactor-plan.md`](plans/refactor-plan.md) — phased remediation plan for the runtime and security hardening.
- [`plans/audit-and-roadmap.md`](plans/audit-and-roadmap.md) — 25-concept architecture audit and roadmap.
- [`plans/design-system-plan.md`](plans/design-system-plan.md) — design system implementation plan (tokens, typography, motion).
- [`plans/design-system-audit.md`](plans/design-system-audit.md) — design system audit against reference apps.
- [`plans/gateway-implementation-plan.md`](plans/gateway-implementation-plan.md) — managed backend gateway and Bifrost Docker integration plan.

## Conventions

Facts cite real crate names, paths, and symbol names. File, line, and test counts are computed on demand rather than hardcoded. Where code and comments disagree, docs describe current behavior and log discrepancies in [`known-gaps.md`](known-gaps.md).
