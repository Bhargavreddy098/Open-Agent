# ADR 0005 - Sandbox authority is fixed now; integration is deferred behind a readiness gate

**Status**: Accepted (2026-12-10) | **Resolves**: OD-05 | **Feature**: `010-architecture-boundaries`

## Context

`SandboxManager`/`SandboxBackend` are implemented and adversarially tested in isolation, but unreachable from the agent path. Verified path: `/v1/agent/run` -> `AgentRunManager.startRun` -> `validateAndExecuteToolCall` -> `tool.execute`, all in-process. `SandboxManager` is imported only by `apps/sidecar/test/sandbox*.ts` and the fake-Docker support module. Only `fixtureEchoTool` is registered, and only when `OPENAGENT_ENABLE_FIXTURE_TOOL=1`.

## Decision

1. Fix `SandboxManager`/`SandboxBackend` as the sole sandbox execution authority (documented and statically enforced).
2. Record the non-integration as a hard dependency, not as completed work.
3. Add a fail-closed readiness gate (`readiness.realToolsEnabled: false`) with fatal rules: `ARCH-READINESS-REAL-TOOL`, `ARCH-READINESS-SANDBOX-UNWIRED`, `ARCH-SANDBOX-AUTHORITY`, `ARCH-TOOL-AUTHORITY`.
4. Defer wiring to the tool-execution foundation.

## Consequences

- Current runtime behavior is unchanged; no route, tool, or payload changes.
- A future real tool cannot ship silently while the sandbox and permission seam are unwired.
- Flipping the gate requires evidence for every `requiredBeforeRealTools` entry; it is not a one-field edit.
- Passing isolated sandbox tests is explicitly not evidence of integration.

## Alternatives rejected

Wiring `SandboxManager` now (out of scope; requires workspace runtime and permission decisions); documenting the debt without a gate (lets a real tool bypass the sandbox); extracting `packages/sandbox` (deferred by spec §1.8.3). Path trace and gate table: [../plan.md](../plan.md), [research.md](../research.md) R-08.
