> **Amended 2026-12-17 (agent-only).** Chat and Agent mode references in this plan are historical. OpenAgent now has one unified agent prompt path with no mode selector. Freehand is the target sole internal agent harness. Paths have moved into domain folders (`agent/`, `sessions/`, `gateway/connections/`, `harness/freehand/`). See [the parity matrix](../../docs/freehand/feature-parity.md).

# Implementation Plan: Foundation Gates & Freehand Baseline

**Branch**: `feature/freehand-integration` (Feature `013-foundation-gates-and-freehand-baseline`) | **Date**: 2026-12-14 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/013-foundation-gates-and-freehand-baseline/spec.md`

## Summary

Close all open Foundation Phases 1–4 quality/architecture/runtime gates and complete Phase 5.0 (baseline preservation, connection-scoped Bifrost verification, readiness checks, ADR alignment) and Phase 5.1 (pinned Microsoft Freehand `0.1.5` WSL2 lock, environment verification script, offline ACP test verification, and wrapper-first patch policy) without modifying production Chat, Agent, Sidecar, or Desktop runtime behavior.

Vertical-slice delivery order:
1. **Slice 1 (Hydration & Offline Baseline):** Run `bun install --frozen-lockfile`, complete `scripts/architecture/check.ts` (wiring existing `config.ts`, `resolve.ts`, `graph.ts`, `report.ts` + rule assertions), add fixture tests for `checkArchitecture`, and capture initial baseline measurements.
2. **Slice 2 (Desktop Test & Visual Baseline Reconciliation):** Diagnose and fix stale assertions / shared `happy-dom` teardown leakage in `apps/desktop/test/` so `bun run --cwd apps/desktop test` exits `0` cleanly while keeping `apps/desktop/src/` unchanged; verify `008` Visual Deviation Register alignment.
3. **Slice 3 (Scoped Inference & Gateway Readiness Gate):** Verify `verify-sidecar.ts` connection-scoped `x-bf-vk` flows and add/verify explicit `GATEWAY_NOT_CONFIGURED` / `GATEWAY_UNAVAILABLE` readiness checks without global key fallback.
4. **Slice 4 (Freehand Dependency Lock & Patch Policy):** Export `integrations/freehand/requirements.lock.txt` from `third_party/freehand/uv.lock`, create `integrations/freehand/scripts/verify-freehand-env.sh`, `patch-series.json`, and `POLICY.md`, and run `tests/test_acp.py` + credential-free `initialize` handshake.
5. **Slice 5 (Native Desktop Acceptance & Baseline Record):** Execute native Tauri v2 WebView2 acceptance (`connect -> Chat -> restart -> Chat -> disconnect`), record `docs/freehand/baseline-5.0.md`, and update `docs/architecture-coverage.md` (`013` verification evidence) and `docs/freehand/feature-parity.md`.

## Technical Context

**Language/Version**: TypeScript 5 (`strict: true`, ESM), React 19, Rust (Tauri v2), Python 3.12.16 (`requires-python >= 3.10` in WSL2 Ubuntu), POSIX `sh`/`bash`

**Primary Dependencies**: Bun `1.4.4+`, `@openagent/ai`, `@astryxdesign/core/*` (`0.7.23`), `@astryxdesign/theme-neutral`, `happy-dom`, `typescript`, Microsoft FreeHand `0.1.5` (`third_party/freehand` at `67a968330f376e5b3791e2778caf27cd908c5781`), `uv` `0.13.15`

**Storage**: Read-only baseline/governance artifacts (`docs/freehand/baseline-5.0.md`, `integrations/freehand/requirements.lock.txt`, `patch-series.json`); existing `LifecycleStore` (`v1`) and OS `SecretStore` vault schemas unchanged

**Testing**: `bun run typecheck`, `bun run build:types`, `bun run lint`, `bun run scripts/architecture/check.ts`, `bun run --cwd packages/ai test`, `bun run --cwd apps/sidecar test`, `bun run --cwd apps/desktop test`, `bun run --cwd apps/desktop build`, `bunx @astryxdesign/cli doctor --built apps/desktop/dist`, `cargo fmt/clippy/test`, `verify-sidecar.ts`, WSL2 `verify-freehand-env.sh --run-acp-tests`, native Tauri WebView2 acceptance

**Target Platform**: Windows 11 desktop (`Tauri v2 WebView2` + `Bun` sidecar on `127.0.0.1:0`) + WSL2 Ubuntu (`~/freehand-venv`) for Freehand verification

**Project Type**: Multi-workspace monorepo (`packages/ai`, `apps/sidecar`, `apps/desktop` + `src-tauri`, `scripts/`, `integrations/freehand/`, `third_party/freehand/`)

**Performance Goals**: Architecture checker `check.ts` completes in `< 5 s` on full repo; desktop streaming baseline preserves `008` ceiling (`candidate p95 <= 100 ms` where profiling is permitted, or recorded `0xc5585011` blocker)

**Constraints**: Zero production runtime behavior changes; zero `@openagent/ai` imports in `apps/desktop`; zero raw secrets in Freehand or WebView; zero modifications to `third_party/freehand/` or `third_party/freehand/uv.lock`; `layers.json` `readiness.realToolsEnabled` remains `false`

**Scale/Scope**: Repository-wide verification gates, `scripts/architecture/`, `apps/desktop/test/`, `integrations/freehand/`, `docs/freehand/`, `docs/architecture-coverage.md`; excludes `014`–`022` implementation

## Constitution Check

*GATE: Passed pre-research and re-checked post-design.*

**Applied Workspace Skills (`.agents/skills/`):**
- `apps/sidecar` & `scripts/`: `error-handling-patterns`, `api-design-principles`
- `apps/desktop`: `vercel-composition-patterns`, `design-system-patterns`, `accessibility-compliance`
- Cross-layer & verification: `verify-openagent`, `wcag-audit-patterns`
- (`packages/ai` and `apps/desktop/src-tauri` have no source edits in `013`; `effect` and `rust-async-patterns` invariants are preserved and verified by existing gates.)

| Principle Group | Pre-Research Assessment | Post-Design Review |
|---|---|---|
| **Core I–II (Process Topology, Sidecar Authority & `@openagent/ai` Invariants)** | No changes to `packages/ai` or process boundaries; Freehand remains isolated in WSL2 with credential-free handshake only | Confirmed: zero `@openagent/ai` edits, zero Freehand execution inside sidecar/UI, `verify-sidecar.ts` enforces `127.0.0.1:0` + Bearer auth |
| **Core III & V (ES6+/TS Strict, Async Errors, Rust Shell Safety)** | `scripts/architecture/check.ts` must compile under `tsconfig.scripts.json` (`strict: true`, zero `any`, ESM only) and `cargo` gates must pass | Confirmed: `check.ts` uses strict typed imports and `import.meta.main` guard; zero Rust edits |
| **Core IV & Frontend I–III (Design System First, Reusability, UI/UX Consistency)** | Zero `apps/desktop/src/` redesign; desktop test fixes align with existing `@astryxdesign/core/*` (`0.7.23`) and `Neutral` theme authority | Confirmed: `astryx doctor --built apps/desktop/dist` and `008` VDR alignment preserved |
| **Frontend IV–VI (Architectural Integrity, WCAG 2.2 AA, Performance & Stability)** | Native acceptance tests keyboard-only completion, contrast, `200%` scale, reduced motion, and zero console/network errors | Confirmed: native acceptance + `008` `baseline.md` profiling gate explicitly tracked in `quickstart.md` |
| **Core VI–VII & Frontend VII–X (Vertical Slices, RADIO/Matrix, Actual Runtime Verification, Evidence & Docs)** | 33-concept matrix linked in `docs/architecture-coverage.md`; vertical slices ordered; Tauri WebView2 runtime check planned | Confirmed: all 33 rows mapped; `docs/freehand/baseline-5.0.md` records exact revision & scope without extrapolating blockers |
| **Core VIII (Modular Architecture & Separation of Concerns)** | `scripts/architecture/check.ts` reuses `config.ts`/`resolve.ts`/`graph.ts`/`report.ts` without duplicating logic; `integrations/freehand/` owns Python lock/verify only | Confirmed: `checkArchitecture()` is pure and testable without `process.exit()` side effects; zero cycles or speculative abstractions |

## Project Structure

### Documentation (this feature)

```text
specs/013-foundation-gates-and-freehand-baseline/
├── spec.md              # Feature specification (completed)
├── checklists/
│   └── requirements.md  # Spec quality validation checklist (completed)
├── plan.md              # This file (/speckit-plan)
├── research.md          # Phase 0 findings & dependency diagnostics
├── data-model.md        # BaselineRecord, PinnedUpstreamManifest, PatchSeriesManifest, CheckReport
├── quickstart.md        # Ordered validation commands
└── contracts/
    └── baseline-gates.md # CLI, WSL2 verification, patch-policy, and sidecar smoke contracts
```

### Source Code (repository root)

```text
package.json                                 # [MODIFY] Wire check:arch / architecture gate if missing from lint/scripts
scripts/architecture/check.ts                # [MODIFY] Complete CLI wiring (loadConfig -> resolveImports -> rules -> detectCycles -> report), import.meta.main guard
scripts/architecture/rules.ts                # [NEW] Rule evaluator for DEP-ALLOW-01..05, DEP-DENY-01..09 & governance checks (if cleanest separation)
scripts/architecture/architecture.test.ts    # [NEW] Deterministic fixture tests for checkArchitecture() per architecture-rules.md §7
apps/desktop/test/                           # [MODIFY] Reconcile pre-existing failing assertions / happy-dom teardown isolation only (no src/ behavior changes)
integrations/freehand/
├── README.md                                # [RETAIN / LINK] Existing pinned facts
├── VERSION                                  # [RETAIN / LINK] Existing version metadata
├── POLICY.md                                # [NEW] Wrapper-first adaptation, upgrade & patch policy
├── patch-series.json                        # [NEW] Audited patch manifest (empty [] for 013)
├── requirements.lock.txt                    # [NEW] Frozen export from third_party/freehand/uv.lock
└── scripts/
    └── verify-freehand-env.sh               # [NEW] WSL2 pin, license, lock, ACP handshake & test_acp.py verifier
docs/freehand/
├── baseline-5.0.md                          # [NEW] Revision-attributed Phase 5.0 / Phases 1–4 baseline results
└── feature-parity.md                        # [MODIFY] Confirm baseline statuses for Phase 5.1 rows
docs/architecture-coverage.md                # [MODIFY] Update 013 verification status & evidence after checks run
```

**Structure Decision**: Keep all production layers (`packages/ai`, `apps/sidecar/src`, `apps/desktop/src`, `apps/desktop/src-tauri/src`, `third_party/freehand`) functionally unchanged. Confine `013` code changes strictly to `scripts/architecture/` (completing the `010` checker), `apps/desktop/test/` (fixing stale test assertions/teardown), `integrations/freehand/` (Python lock/verification/policy), and `docs/` verification records.

## Frontend System Design and Decisions

Feature `013` has **zero new UI surfaces, controls, or state mutations** (`spec.md` §Frontend Architecture Impact). Existing `docs/architecture-coverage.md#feature-013-foundation-gates-and-freehand-baseline` maps all 33 concepts (`FE01`–`FE17`, `AI01`–`AI16`).

### RADIO Design Evidence

| Dimension | Design Evidence |
|---|---|
| **Requirements** | Reconcile failing assertions in `apps/desktop/test/` (`agent-run`, `chat-session`, `chat-streaming`, `provider-ui`); confirm WCAG 2.2 AA (`4.5:1` / `3:1`, `200%` scale, `prefers-reduced-motion`, keyboard-only flow) and native Tauri vault acceptance (`SC-001`, `SC-004`). |
| **Architecture** | Preserve `App -> features -> transport -> contracts`; complete `scripts/architecture/check.ts` enforcing `DEP-ALLOW-01..05` and `DEP-DENY-01..09` (`FE01`, `FE04`, `FE15`). |
| **Data Model** | No schema or state owner changes; `LifecycleStore` (`v1`), `SqliteConnectionStore`, and `useChatSession` remain unchanged (`FE03`, `FE10`). |
| **Interface Design** | Existing Chat/Settings Astryx states verified untouched (`FE02`, `FE05`, `FE14`). |
| **Optimizations** | Architecture check completes in `< 5 s`; `008` native streaming `p95 <= 100 ms` checked or Windows `0xc5585011` blocker recorded (`FE16`). |

### Design System, Component Contracts & Visual Deviation Register

- **Theme & Token Authority**: Single authority preserved in `apps/desktop/src/astryx-themes.ts` and `apps/desktop/src/themes/neutral/neutralTheme.ts`; shared icons in `apps/desktop/src/components/Icons.tsx`. No new tokens or components introduced.
- **Reusable Component Contracts**: Existing `@astryxdesign/core/*` (`0.7.23`) contracts unchanged; `bunx @astryxdesign/cli doctor --built apps/desktop/dist` verifies bundle integrity.
- **Visual Deviation Register**: No new deviations introduced beyond approved `VDR-01`–`VDR-06` in [specs/008-desktop-brand-foundation/visual-review.md](../008-desktop-brand-foundation/visual-review.md).

### Actual Desktop Runtime Verification Plan

- **Supported Runtime Entry Point**: `bun run --cwd apps/desktop tauri dev` (or release `openagent-desktop.exe`) connected to authenticated Bun sidecar + isolated mock Bifrost/vault fixture (`OPENAGENT_SIDECAR_ENTRY` / mock upstream).
- **Browser Preview Boundary**: Vite preview (`isPreview === true`) is explicitly non-authoritative and will NOT be used to claim `013` Desktop completion.
- **Runtime Verification Flows & Blockers**:
  1. Keyboard + pointer completion: provider connect -> Chat prompt -> restart Desktop -> Chat prompt -> disconnect revocation.
  2. Assert zero uncaught page errors, zero unexpected `console.error`s, zero failed network requests (`>= 400`), visible `focus-visible` indicators, `200%` scale sanity, and `prefers-reduced-motion`.
  3. Attempt `apps/desktop/test/perf/capture-native-baseline.ps1`; if Windows `0xc5585011` (`SeSystemProfilePrivilege`) blocks ETW capture in the non-elevated session, explicitly record it as an open environmental gate in `docs/freehand/baseline-5.0.md` and `docs/architecture-coverage.md`.

## Complexity Tracking

| Violation / Exception | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| Environmental profiling blocker (`0xc5585011`) | Windows non-elevated session lacks `SeSystemProfilePrivilege` for `wpr -start GPU` | Modifying permanent OS security policy violates host safety; captured cleanly as an open gate if un-elevated |
| WSL2 mount latency / PATH differences | Checkout resides on Windows `/mnt/c` OneDrive mount with Windows `git.exe` on default WSL PATH | Cloning a duplicate copy outside workspace breaks single-repo submodule tracking; `verify-freehand-env.sh` enforces Linux `PATH=/usr/bin:/bin` deterministically |
