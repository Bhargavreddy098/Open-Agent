---
name: openagent-backend-verification
description: Use when writing backend tests, adding contract/fault-injection/security tests, verifying health/readiness, profiling Bun/SQLite performance, or validating release readiness across packages/ai, apps/sidecar, and scripts/.
license: OpenAgent-Internal
---

# OpenAgent Backend Production Verification

## Scope and Non-Scope

- **In scope:** Unit, type, contract, integration, fault-injection, security, and opt-in live tests; deterministic fixtures; structured diagnostics; `/health` & readiness checks; Bun CPU/heap profiling & SQLite query-plan analysis; release verification and dependency provenance for `packages/ai`, `apps/sidecar`, `integrations/freehand`, and `scripts/`.
- **Out of scope:** Native Rust GPUI Kit UI/UIA window verification (`apps/desktop/AGENTS.md` and `gpui-kit` test guide).

## Core Engineering Concepts

1. **Layered test pyramid:**
   - **Unit & Type tests (`packages/ai/test/unit/`, `packages/ai/test/types/`):** Pure protocol compilation, schema decoding, `Secret` redaction, `root-no-effect.test.ts`, and `AIError` mapping.
   - **Contract & Governance checks (`scripts/lint.ts`, `scripts/skills/check.ts`, `scripts/architecture/check.ts`):** AST coding style rules, skill/license provenance, `layers.json`/`ownership.json`/`contracts.json` drift, and cycle checks.
   - **Integration & Fault-injection (`apps/sidecar/test/`):** Loopback `startSidecarServer` (`port: 0`), `SqliteConnectionStore`, `LifecycleStore` crash `reconcile()`, split SSE chunks, reverse-order cancellation, PID-reuse recovery, and `fake-docker.ts` / `fixtures/freehand*.ts`.
   - **Security & Adversarial tests (`sandbox.adversarial.ts`, `sandbox.hardening.test.ts`, `agent.test.ts`):** Symlink/junction escapes, `DOCKER_*` env injection, forbidden credential fields, `401`/`403` auth/origin rejections, and approval replay.
   - **Opt-in live tests (`*.live.test.ts`):** Gated by explicit environment variables (e.g., `BIFROST_RUN_LIVE_MANAGEMENT_TESTS=1`), never required for offline CI.
2. **Structured diagnostics & readiness:**
   - `/health` requires bearer auth and returns `{ status: "ok", port, uptimeMs }`.
   - Diagnostics must carry correlation (`sessionId`, `runId`, `connectionId`) without secrets or raw request payloads.
3. **Provenance & lockfile integrity:**
   - Verify `bun.lock`, `third_party/freehand/uv.lock`, `integrations/freehand/requirements.lock.txt`, `skills-lock.json`, and `.agents/skills/skills-manifest.json` remain consistent.

## Mandatory Architectural Rules

- **Never relax assertions or skip tests to go green:** Every bug fix requires a failing reproduction test first; every behavioral change requires an automated test at the owning boundary.
- **Keep tests deterministic and isolated:** Use `mkdtempSync` + `afterEach` cleanup, `port: 0`, injected `HarnessClock`, and `@openagent/ai/testing` (`TestLLM`, `TestAI`, `echoApi`, `compileRequest`). Never share mutable global state across tests.
- **Report exact command scope:** Never report filtered or skipped runs as full passes; explicitly report `pass` / `skip` / `fail` counts and any pre-existing failures observed at baseline.

See [references/verification-matrix-and-gates.md](references/verification-matrix-and-gates.md) for the exact OpenAgent command matrix, profiling/benchmark workflow, and release gate ledger.

## Implementation Workflow

1. **Discover and run baseline:** Run `bun run typecheck`, `bun run lint`, and the targeted `bun test <path>` before editing.
2. **Write the reproduction or contract test:** Use `TestLLM` / `fake-docker` / `fixtures/freehand` / `LifecycleStore` in temp dirs.
3. **Inject faults:** Test split frames, timeouts, lost responses, abort-vs-finish races, and malformed inputs.
4. **Run full backend gates:** After final edits, run `bun run lint`, `bun run typecheck`, `bun run build:types`, and `bun test` (plus Python relay tests when touching `integrations/freehand/`).

## Production Acceptance Checklist

- [ ] `bun run lint` (`scripts/lint.ts` + `check:skills` + `check:arch`) exits `0` with zero fatal violations.
- [ ] `bun run typecheck` and `bun run build:types` exit `0`.
- [ ] `bun test` passes all offline suites with zero unexplained failures or newly skipped tests.
- [ ] Release packaging (`bun run desktop:package`) bundles `sidecar/main.js` cleanly when shipping release artifacts.

## Authoritative References

- [references/verification-matrix-and-gates.md](references/verification-matrix-and-gates.md)
- Root scripts & tests: `package.json`, `scripts/lint.ts`, `scripts/skills/check.ts`, `scripts/architecture/check.ts`, `scripts/package-native-windows.ts`
- Test suites: `packages/ai/test/`, `apps/sidecar/test/`, `integrations/freehand/test_loopback_relay.py`
- Bun test & profiling docs: https://bun.sh/docs/cli/test
