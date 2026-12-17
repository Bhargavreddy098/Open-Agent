---
description: "Task list for Foundation Gates & Freehand Baseline (013) governed by OpenAgent Constitution v1.6.0"
---

# Tasks: Foundation Gates & Freehand Baseline (`013`)

**Input**: Design documents from `/specs/013-foundation-gates-and-freehand-baseline/`

**Prerequisites**: `plan.md` (required), `spec.md` (required), `research.md`, `data-model.md`, `contracts/baseline-gates.md`, `quickstart.md`

**Tests & Verification**: Automated tests, design-system/Astryx conformance checks, architecture boundary checks, WSL2 Freehand environment/ACP verification, and actual Desktop runtime verification in Tauri v2 WebView2 are **MANDATORY** for all applicable constitutional guarantees. Generic optional-test phrasing does NOT apply.

**Organization**: Tasks are grouped by vertical slice / user story (`US1`–`US4`) to enable independent implementation, verification, and evidence-backed completion without modifying production runtime behavior in `packages/ai/src/`, `apps/sidecar/src/`, `apps/desktop/src/`, `apps/desktop/src-tauri/src/`, or `third_party/freehand/`.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: Which user story / slice this task belongs to (`US1`, `US2`, `US3`, `US4`)
- Exact repository file paths are included in every task description.

## Path Conventions

- **AI SDK**: `packages/ai/src/`, `packages/ai/test/`
- **Sidecar Runtime**: `apps/sidecar/src/`, `apps/sidecar/test/`
- **Desktop Presentation**: `apps/desktop/src/`, `apps/desktop/test/`
- **Desktop Native Shell**: `apps/desktop/src-tauri/src/`, `apps/desktop/src-tauri/Cargo.toml`
- **Architecture Enforcement**: `scripts/architecture/` (`config.ts`, `resolve.ts`, `graph.ts`, `report.ts`, `check.ts`, `rules.ts`, `architecture.test.ts`)
- **Freehand Integration**: `integrations/freehand/` (`README.md`, `VERSION`, `POLICY.md`, `patch-series.json`, `requirements.lock.txt`, `scripts/verify-freehand-env.sh`)
- **Pinned Upstream Submodule (read-only)**: `third_party/freehand/`
- **Canonical Docs & Ledgers**: `docs/architecture/`, `docs/freehand/`, `docs/adr/001-freehand-integration.md`, `docs/architecture-coverage.md`, `AGENTS.md`, `apps/desktop/AGENTS.md`

---

## Phase 1: Setup & Pre-Edit Governance

**Purpose**: Read governing instructions, inspect Astryx component contracts, hydrate locked dependencies, and capture pre-fix baseline diagnostics.

- [X] T001 Read `AGENTS.md`, `apps/desktop/AGENTS.md`, `specs/013-foundation-gates-and-freehand-baseline/spec.md`, `specs/013-foundation-gates-and-freehand-baseline/plan.md`, `specs/013-foundation-gates-and-freehand-baseline/data-model.md`, `specs/013-foundation-gates-and-freehand-baseline/contracts/baseline-gates.md`, and `specs/010-architecture-boundaries/contracts/architecture-rules.md`; inspect affected `@astryxdesign/core/*` (`0.7.23`) components via `bunx @astryxdesign/cli component --list` before touching `apps/desktop/test/`
- [X] T002 Hydrate locked workspace dependencies by running `bun install --frozen-lockfile` from the repository root (`bun.lock` must remain unmodified)
- [X] T003 Capture initial pre-fix baseline diagnostic outputs across `bun run typecheck`, `bun run build:types`, `bun run lint`, `bun run --cwd packages/ai test`, `bun run --cwd apps/sidecar test`, `bun run --cwd apps/desktop test`, and `cargo fmt/clippy/test` on `apps/desktop/src-tauri/Cargo.toml` to isolate existing failures from `013` changes

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Lock down module boundaries, fail-closed governance invariants, and cross-platform line-ending configuration before user story slices execute.

**⚠️ CRITICAL**: No user story slice may weaken fail-closed governance gates or alter production runtime behavior.

- [X] T004 [P] Verify `docs/architecture/layers.json` (`FoundationGateStatus.readiness` in `specs/013-foundation-gates-and-freehand-baseline/data-model.md`) keeps `realToolsEnabled === false`, `sandboxIntegrated === false`, `permissionEnginePresent === false`, and `fixtureToolsAllowed === true`, and verify `docs/architecture/ownership.json` (`FoundationGateStatus.deferredCategories` in `specs/013-foundation-gates-and-freehand-baseline/data-model.md`) keeps `harness-orchestration`, `permission-decisions`, and `workspace-runtime` as `deferred`
- [X] T005 [P] Configure `.gitattributes` to enforce `eol=lf` for `integrations/freehand/**/*.sh` so Windows checkouts do not inject CRLF line endings into WSL2 verification scripts
- [X] T006 [P] Verify Core VIII module boundaries for `013` edits in `specs/013-foundation-gates-and-freehand-baseline/plan.md`: `scripts/architecture/` owns static boundary enforcement only; `integrations/freehand/` owns Python lock, verification, and patch policy only; `apps/desktop/test/` owns deterministic presentation tests only; `packages/ai/src/`, `apps/sidecar/src/`, `apps/desktop/src/`, `apps/desktop/src-tauri/src/`, and `third_party/freehand/` remain functionally unchanged

**Checkpoint**: Governance locks, LF line-ending rules, and Core VIII boundaries are verified — user story slices can proceed.

---

## Phase 3: User Story 1 - Capture and Stabilize the Multi-Layer Baseline (Priority: P1) 🎯 MVP

**Goal**: Make every workspace offline build, typecheck, lint, test, and design-system check pass reproducibly, reconciling the pre-existing `apps/desktop/test/` assertion/teardown failures without modifying production behavior in `apps/desktop/src/`.

**Independent Test**: Run `bun run typecheck`, `bun run build:types`, `bun run --cwd packages/ai test`, `bun run --cwd apps/sidecar test`, `bun run --cwd apps/desktop test` (both full suite and isolated `apps/desktop/test/workbench-layout.test.tsx`), `bun run --cwd apps/desktop build`, `bunx @astryxdesign/cli doctor --built apps/desktop/dist`, and `cargo fmt/clippy/test` offline; verify zero unexplained failures and unchanged Chat/legacy Agent regression behavior.

### Automated Tests & Diagnostics for User Story 1 *(MANDATORY)*

- [X] T007 [US1] Run `bun run --cwd apps/desktop test` (with `apps/desktop/bunfig.toml` preloading `apps/desktop/test/setup.ts`) and per-file isolated runs across `apps/desktop/test/agent-run.test.tsx`, `apps/desktop/test/chat-session.test.tsx`, `apps/desktop/test/chat-streaming.test.tsx`, `apps/desktop/test/provider-ui.test.tsx`, and `apps/desktop/test/workbench-layout.test.tsx`, classifying each failure into stale assertion, shared `happy-dom` teardown leak, or genuine defect

### Implementation & Verification for User Story 1

- [X] T008 [US1] Isolate shared `happy-dom`, `@testing-library/react`, `localStorage`, viewport, and platform override teardown in `apps/desktop/test/setup.ts` and `apps/desktop/test/dom-env.ts` so `apps/desktop/test/workbench-layout.test.tsx` and sibling suites pass regardless of execution order
- [X] T009 [P] [US1] Reconcile stale presentation assertions in `apps/desktop/test/agent-run.test.tsx` and `apps/desktop/test/chat-streaming.test.tsx` against current `@astryxdesign/core/*` (`0.7.23`) and `Neutral` theme contracts (`apps/desktop/src/astryx-themes.ts`, `apps/desktop/src/themes/neutral/neutralTheme.ts`) without weakening assertions or altering `apps/desktop/src/`
- [X] T010 [P] [US1] Reconcile stale presentation assertions in `apps/desktop/test/chat-session.test.tsx` and `apps/desktop/test/provider-ui.test.tsx` against verified Chat, Settings, and provider-logo rendering (`apps/desktop/src/components/Icons.tsx`) without altering `apps/desktop/src/`
- [X] T011 [P] [US1] Run offline perf-harness unit suites `apps/desktop/test/perf-analyzer.test.ts` and `apps/desktop/test/perf-baseline-sidecar.test.ts`, validate `apps/desktop/test/perf/analyze-present-trace.mjs` and `apps/desktop/test/perf/scenario.json`, and confirm `specs/008-desktop-brand-foundation/visual-review.md` (`VDR-01`–`VDR-06`) alignment (live elevated `apps/desktop/test/perf/capture-native-baseline.ps1` execution stays in `T026`)
- [X] T012 [US1] Run full US1 offline quality gates (`bun run typecheck`, `bun run build:types`, `bun run --cwd packages/ai test`, `bun run --cwd apps/sidecar test`, `bun run --cwd apps/desktop test`, `bun run --cwd apps/desktop build`, `bunx @astryxdesign/cli doctor --built apps/desktop/dist`, and `cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --check`, `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings`, `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml`) and verify Chat (`apps/sidecar/test/sidecar.test.ts`, `apps/desktop/test/chat-session.test.tsx`, `apps/desktop/test/chat-streaming.test.tsx`) and legacy Agent (`apps/sidecar/test/agent.test.ts`, `apps/desktop/test/agent-run.test.tsx`) regression suites pass

**Checkpoint**: All workspace offline suites, Desktop build + Astryx doctor, and Rust shell checks pass cleanly with zero production behavior changes.

---

## Phase 4: User Story 2 - Close Architecture Enforcement & Scoped-Inference Foundation Gates (Priority: P1)

**Goal**: Replace the placeholder `scripts/architecture/check.ts` skeleton with full automated layer/ownership/contract/readiness enforcement wired into `bun run lint`, and verify connection-scoped `x-bf-vk` inference and gateway readiness negative/positive flows end to end.

**Independent Test**: Run `bun test scripts/architecture/architecture.test.ts`, `bun run scripts/architecture/check.ts --json`, `bun run lint`, `apps/sidecar/test/` readiness/override tests, and `bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts` (with zero `BIFROST_VIRTUAL_KEY`); verify `filesAnalyzed > 0`, `0` fatal violations, `0` cycles, and `verify-sidecar.ts` exiting `0` with `ok: true` and a valid `sidecar-smoke-proof.json` `proofPath`.

### Automated Tests & Contract Checks for User Story 2 *(MANDATORY)*

- [X] T013 [P] [US2] Create deterministic fixture test suite `scripts/architecture/architecture.test.ts` per `specs/010-architecture-boundaries/contracts/architecture-rules.md` §7 covering clean tree, prohibited named/type-only/re-export/dynamic/relative imports (`DEP-DENY-04`), off-transport `fetch`/`invoke` (`DEP-DENY-06`), `@openagent/ai/internal` (`DEP-DENY-09`), cross-layer cycle (`ARCH-CYCLE-CROSS-BOUNDARY`), intra-layer cycle (`ARCH-CYCLE-INTRA-LAYER`), unclassified/missing optional member, duplicate/incomplete deferred ownership (`ARCH-OWNERSHIP-*`), export/route/event/IPC drift (`ARCH-CONTRACT-*`), and simulated real tool (`ARCH-READINESS-REAL-TOOL`)
- [X] T014 [P] [US2] Verify and extend connection-scoped inference and gateway readiness negative tests in `apps/sidecar/test/provider-catalog-routes.test.ts`, `apps/sidecar/test/provider-connection-routes.test.ts`, `apps/sidecar/test/bifrost-resolver.test.ts`, `apps/sidecar/test/bifrost-virtual-keys.test.ts`, `apps/sidecar/test/sidecar.test.ts`, and `apps/sidecar/test/agent.test.ts` covering `GET /v1/providers/catalog` `503 GATEWAY_NOT_CONFIGURED` / `502 GATEWAY_UNAVAILABLE`, `403 MODEL_NOT_ALLOWED`, `400 INVALID_REQUEST` on `baseURL`/`provider` overrides across both `POST /v1/chat/stream` and `POST /v1/agent/run`, zero global `BIFROST_VIRTUAL_KEY` fallback, and post-disconnect `403`/`409` denial

### Implementation for User Story 2

- [X] T015 [US2] Implement `scripts/architecture/rules.ts` evaluating `DEP-ALLOW-01`–`DEP-ALLOW-05`, `DEP-DENY-01`–`DEP-DENY-09` (manifest checks, `fetch`/`EventSource`/`XMLHttpRequest`/`invoke(` AST call checks, `packages/ai` DOM global checks, Rust forbidden-crate/symbol checks), `docs/architecture/ownership.json` checks, `docs/architecture/contracts.json` drift checks, and `docs/architecture/layers.json` fail-closed `FoundationGateStatus.readiness` checks (`specs/013-foundation-gates-and-freehand-baseline/data-model.md`)
- [X] T016 [US2] Complete `scripts/architecture/check.ts` wiring `loadConfig` (`scripts/architecture/config.ts`) → `enumerateSourceFiles`/`resolveImports` (`scripts/architecture/resolve.ts`) → `scripts/architecture/rules.ts` → `detectCycles` (`scripts/architecture/graph.ts`) → `buildReport`/`formatHuman` (`scripts/architecture/report.ts`), guarding CLI execution with `if (import.meta.main)` and returning pure `CheckReport` (`CheckReport.violations`, `CheckReport.skippedTargets`, `CheckReport.exceptionsApplied`, `CheckReport.counts`, `CheckReport.durationMs`, `CheckReport.exitCode` per `specs/013-foundation-gates-and-freehand-baseline/data-model.md`)
- [X] T017 [US2] Add `"check:arch": "bun run scripts/architecture/check.ts"` and update `"lint"` to `"bun run scripts/lint.ts && bun run scripts/architecture/check.ts"` in `package.json`; verify `bun run typecheck` (`tsconfig.scripts.json`), `bun test scripts/architecture/architecture.test.ts`, and `bun run lint` exit `0` with `filesAnalyzed > 0`, `0` fatal violations, and `0` cycles
- [X] T018 [US2] Execute `.agents/skills/verify-openagent/scripts/verify-sidecar.ts --out="$env:TEMP\openagent-verify-013"` with isolated `OPENAGENT_DATA_DIR`, mock Bifrost/vault, and zero global `BIFROST_VIRTUAL_KEY` per `specs/013-foundation-gates-and-freehand-baseline/contracts/baseline-gates.md` §4; verify exit `0`, `ok: true`, and valid `sidecar-smoke-proof.json` at `proofPath`, and align `.agents/skills/verify-openagent/SKILL.md` if any verification invocation flag or readiness note differs

**Checkpoint**: Architecture boundary CLI gate passes on all workspace sources with deterministic fixture coverage, and connection-scoped sidecar inference/readiness checks pass fail-closed.

---

## Phase 5: User Story 3 - Establish Reproducible Upstream Freehand Baseline & Patch Policy (Priority: P1)

**Goal**: Lock Microsoft Freehand (`0.1.5`) dependencies from `third_party/freehand/uv.lock` without mutating upstream files, codify the wrapper-first adaptation & patch policy, and run reproducible WSL2 environment, ACP `initialize` handshake, and offline `tests/test_acp.py` verification.

**Independent Test**: Run `wsl -d Ubuntu -- bash -lc 'bash /mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/integrations/freehand/scripts/verify-freehand-env.sh --run-acp-tests'`; confirm `third_party/freehand` at `67a968330f376e5b3791e2778caf27cd908c5781` with clean `git status`, `freehand 0.1.5`, lock match, credential-free `initialize` (`protocolVersion: 1`, `authMethods: []`), and 18/18 `tests/test_acp.py` passing.

### Implementation for User Story 3

- [X] T019 [P] [US3] Export frozen dependency lock `integrations/freehand/requirements.lock.txt` from `third_party/freehand/uv.lock` via WSL2 `uv export --frozen --extra dev --format requirements-txt --no-emit-project` (`PinnedUpstreamManifest.lockSource` in `specs/013-foundation-gates-and-freehand-baseline/data-model.md`), leaving `third_party/freehand/uv.lock` unmodified
- [X] T020 [P] [US3] Audit and align `integrations/freehand/VERSION` and `integrations/freehand/README.md` with `PinnedUpstreamManifest` fields in `specs/013-foundation-gates-and-freehand-baseline/data-model.md` (`PinnedUpstreamManifest.submodulePath`, `PinnedUpstreamManifest.commit`, `PinnedUpstreamManifest.packageVersion`, `PinnedUpstreamManifest.acpProtocolVersion`, `PinnedUpstreamManifest.pythonMinimum`, `PinnedUpstreamManifest.license`, `PinnedUpstreamManifest.lockSource`)
- [X] T021 [P] [US3] Create `integrations/freehand/patch-series.json` conforming to `PatchSeriesManifest` in `specs/013-foundation-gates-and-freehand-baseline/data-model.md` (`PatchSeriesManifest.schemaVersion`, `PatchSeriesManifest.upstreamCommit`, `PatchSeriesManifest.integrationMode`, `PatchSeriesManifest.envGateVariable`, `PatchSeriesManifest.patches` initialized to `[]`)
- [X] T022 [P] [US3] Author `integrations/freehand/POLICY.md` codifying the wrapper-first adaptation contract (`OPENAGENT_BRIDGE_MODE=1`), upstream `third_party/freehand` immutability, numbered `.patch` manifest rules under `integrations/freehand/patches/` for `014`+, and clean `~/freehand-venv` recreation steps on submodule pin bumps per `specs/013-foundation-gates-and-freehand-baseline/contracts/baseline-gates.md` §3
- [X] T023 [US3] Create `integrations/freehand/scripts/verify-freehand-env.sh` implementing `specs/013-foundation-gates-and-freehand-baseline/contracts/baseline-gates.md` §2: enforce `PATH="/usr/bin:/bin:$HOME/.local/bin:$HOME/freehand-venv/bin"`, assert `third_party/freehand` `HEAD === 67a968330f376e5b3791e2778caf27cd908c5781` and clean submodule tree, verify `third_party/freehand/LICENSE` and `third_party/freehand/THIRD_PARTY_NOTICES.md`, check Python >= `3.10` and `freehand --version === freehand 0.1.5`, diff `uv export` against `integrations/freehand/requirements.lock.txt` (supporting `--lock-file <path>` override for temporary drift testing without editing tracked files), verify credential-free ACP `initialize`, and support `--run-acp-tests` with explicit `/mnt/c` OneDrive mount-latency diagnostics if timing-sensitive `tests/test_acp.py` cases exceed timeout

### Verification for User Story 3

- [X] T024 [US3] Execute `wsl -d Ubuntu -- bash -lc 'bash /mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/integrations/freehand/scripts/verify-freehand-env.sh --run-acp-tests'` and confirm `third_party/freehand` passes all checks (`18/18` `third_party/freehand/tests/test_acp.py`, credential-free `initialize`, zero upstream modifications), plus run a negative drift check against a temporary altered lock copy in `$TEMP` / `/tmp` (via `--lock-file`) to confirm fail-fast non-zero exit without touching tracked files, recording any `/mnt/c` OneDrive mount-latency timing artifact separately from deterministic protocol failures

**Checkpoint**: Pinned Freehand `0.1.5` WSL2 runtime, frozen lockfile, wrapper-first patch policy, credential-free handshake, and offline ACP tests pass reproducibly.

---

## Phase 6: User Story 4 - Verify Native Desktop Baseline & Provider Acceptance Readiness (Priority: P2)

**Goal**: Verify the unmodified native Tauri v2 WebView2 desktop shell against an authenticated local sidecar and isolated mock Bifrost/vault fixture, completing provider lifecycle acceptance and recording visual/accessibility/performance baseline status honestly.

**Independent Test**: Launch `bun run --cwd apps/desktop tauri dev` (or release binary with isolated data dir and mock Bifrost), complete `connect provider -> Chat prompt -> restart Desktop -> Chat prompt -> disconnect provider` by keyboard and pointer, and record WebView2 runtime + ETW profiling outcomes.

### Actual Desktop Runtime Verification & Profiling Baseline for User Story 4 *(MANDATORY)*

- [X] T025 [US4] Run native Tauri v2 WebView2 runtime acceptance (`bun run --cwd apps/desktop tauri dev` or release binary connected to authenticated sidecar and mock Bifrost/vault fixture) per `docs/provider-connections.md` and `specs/013-foundation-gates-and-freehand-baseline/plan.md`: exercise keyboard-only and pointer `connect provider -> Chat prompt -> restart Desktop -> Chat prompt -> disconnect provider`, verifying zero uncaught page errors, zero unexpected `console.error`s, zero HTTP `>= 400` failures, `focus-visible` (`>= 3:1`), contrast (`>= 4.5:1`), `200%` text scaling, and `prefers-reduced-motion: reduce`
- [X] T026 [US4] Execute `apps/desktop/test/perf/capture-native-baseline.ps1` (with `apps/desktop/test/perf/analyze-present-trace.mjs`) on the native Tauri WebView2 session, or capture and isolate the Windows `0xc5585011` (`SeSystemProfilePrivilege`) non-elevated ETW profiling blocker as an explicit open gate without fabricating pass metrics

**Checkpoint**: Native Desktop Tauri WebView2 runtime acceptance and visual/accessibility/profiling status are verified and recorded with full honesty.

---

## Phase 7: Verification, Documentation & Evidence-Based Closeout

**Purpose**: Capture revision-attributed baseline evidence, cross-check ADR/roadmap/parity governance docs, re-run all final gates on the delivered revision, and close out `docs/architecture-coverage.md`.

- [X] T027 [P] Record the complete revision-scoped `BaselineRecord` in `docs/freehand/baseline-5.0.md` citing `BaselineRecord.revision`, `BaselineRecord.capturedAt`, `BaselineRecord.checks`, `BaselineRecord.regressionGates`, and `BaselineRecord.openBlockers` per `specs/013-foundation-gates-and-freehand-baseline/data-model.md` (distinguishing passed scopes from any open environmental blockers)
- [X] T028 [P] Cross-check and align `docs/adr/001-freehand-integration.md`, `docs/freehand/feature-parity.md`, and `docs/freehand/implementation-roadmap.md` against verified `013` baseline facts (confirming pinned commit `67a968330f376e5b3791e2778caf27cd908c5781`, `0.1.5` parity, keeping `014`–`022` runtime/sandbox/permission capabilities marked `planned`/`deferred`, and noting that `docs/freehand/implementation-roadmap.md`'s `ARCH01`–`ARCH12` shorthand maps into the canonical 33-row `FE01`–`FE17` + `AI01`–`AI16` schema in `docs/architecture-coverage.md`)
- [X] T029 Re-run all mandatory final verification gates on the delivered revision: `bun run typecheck`, `bun run build:types`, `bun run lint`, `bun run scripts/architecture/check.ts`, `bun test scripts/architecture/architecture.test.ts`, `bun run --cwd packages/ai test`, `bun run --cwd apps/sidecar test`, `bun run --cwd apps/desktop test`, `bun run --cwd apps/desktop build`, `bunx @astryxdesign/cli doctor --built apps/desktop/dist`, `cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --check`, `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings`, `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml`, `bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --out="$env:TEMP\openagent-verify-013"`, and WSL2 `verify-freehand-env.sh --run-acp-tests`
- [X] T030 Update `docs/architecture-coverage.md#feature-013-foundation-gates-and-freehand-baseline` with revision-scoped verification status, exact commands, scopes, test counts, and explicit open environmental blockers (`0xc5585011` if reproduced, Linux `/proc/self/fd` qualification deferred to Linux host)

---

## Dependencies & Execution Order

### Phase Dependencies

- **Phase 1 (Setup & Pre-Edit Governance)**: `T001` → `T002` → `T003` (must complete before any edits or fixes so pre-fix diagnostics are accurate).
- **Phase 2 (Foundational)**: `T004`, `T005`, `T006` run in parallel immediately after `T003` and block `US1`–`US4` edits.
- **Phase 3 (US1 — Multi-Layer Baseline)**: Depends on Phase 2 (`T007` → `T008` → `{T009, T010, T011}` → `T012`). Note: `T012` waits until `T008`–`T011` finish.
- **Phase 4 (US2 — Architecture Gate & Scoped Inference)**: Depends on Phase 2 (`{T013, T014}` can start alongside US1; `T015` → `T016` → `T017`; `T018` depends on `T014` and `T012` sidecar stability).
- **Phase 5 (US3 — Freehand Baseline & Patch Policy)**: Depends on `T005` (LF `.gitattributes`) and Phase 2 (`{T019, T020, T021, T022}` in parallel → `T023` → `T024`). Independent of `US1` and `US2` once Phase 2 completes!
- **Phase 6 (US4 — Native Desktop Acceptance)**: Depends on `US1` (`T012` clean desktop build/tests) and `US2` (`T018` scoped inference verified) → `T025` → `T026`.
- **Phase 7 (Closeout)**: Depends on `US1`–`US4` (`{T027, T028}` in parallel → `T029` final full-revision verification → `T030` matrix closeout).

### Parallel Execution Examples

- **Phase 2**: Run `T004` (governance JSON audit), `T005` (`.gitattributes`), and `T006` (Core VIII boundary check) concurrently.
- **User Story 1 (`US1`)**: After `T008` (`setup.ts`/`dom-env.ts` isolation), run `T009` (`agent-run` + `chat-streaming`), `T010` (`chat-session` + `provider-ui`), and `T011` (`perf/` & `008` VDR check) in parallel.
- **User Story 2 (`US2`)**: Run `T013` (`architecture.test.ts` fixtures) and `T014` (sidecar readiness/resolver tests) in parallel before wiring `T015`–`T017`.
- **User Story 3 (`US3`)**: Run `T019` (`requirements.lock.txt`), `T020` (`VERSION`/`README.md`), `T021` (`patch-series.json`), and `T022` (`POLICY.md`) in parallel; US3 as a whole can run concurrently with US1/US2 after Phase 2.
- **Phase 7 (Closeout)**: Run `T027` (`baseline-5.0.md`) and `T028` (`ADR`/`feature-parity`/`roadmap` alignment) in parallel before `T029` and `T030`.

### Implementation Strategy

- **MVP First (`US1` + `US2` + `US3`, all Priority P1)**: Complete Phase 1–2, stabilize desktop tests and offline package gates (`US1`), close the `scripts/architecture/check.ts` and scoped Bifrost verification gates (`US2`), and lock/verify the WSL2 Freehand `0.1.5` baseline (`US3`).
- **Incremental Delivery (`US4` Priority P2 + Closeout)**: Run native Tauri WebView2 acceptance and ETW baseline check (`US4`), then capture `baseline-5.0.md`, re-run all checks on the final revision, and close out `docs/architecture-coverage.md`.

---

## Architecture Traceability and Closeout

All 33 concepts (`FE01`–`FE17`, `AI01`–`AI16`) from `docs/architecture-coverage.md#feature-013-foundation-gates-and-freehand-baseline` mapped to `013` criteria and tasks:

| Concept ID | Classification | Criterion (`SC-*`) | Vertical Slice | Implementation / Verification Task(s) | Automated Test & Runtime Task(s) | Doc / Matrix Closeout Task(s) |
|---|---|---|---|---|---|---|
| `FE01` | Applicable | `SC-001` | `US2` | `T015`, `T016`, `T017` | `T013`, `T029` | `T027`, `T030` |
| `FE02` | Already Satisfied | `SC-001` | `US1` | `T008`, `T010` | `T007`, `T012`, `T029` | `T027`, `T030` |
| `FE03` | Already Satisfied | `SC-001` | `US1` | `T008`, `T009`, `T010` | `T007`, `T012`, `T029` | `T027`, `T030` |
| `FE04` | Already Satisfied | `SC-001`, `SC-002` | `US1`, `US2` | `T015`, `T016` | `T013`, `T018`, `T029` | `T027`, `T030` |
| `FE05` | Already Satisfied | `SC-001` | `US1` | `T008`, `T009` | `T007`, `T012`, `T029` | `T027`, `T030` |
| `FE06` | Already Satisfied | `SC-002` | `US2` | `T018` | `T014`, `T018`, `T029` | `T027`, `T030` |
| `FE07` | Already Satisfied | `SC-002` | `US2` | `T018` | `T014`, `T018`, `T029` | `T027`, `T030` |
| `FE08` | Already Satisfied | `SC-001`, `SC-002` | `US1`, `US2` | `T009`, `T018` | `T012`, `T018`, `T029` | `T027`, `T030` |
| `FE09` | Not Applicable | — | — | — | — | `T030` |
| `FE10` | Already Satisfied | `SC-004` | `US4` | `T025` | `T012`, `T025`, `T029` | `T027`, `T030` |
| `FE11` | Not Applicable | — | — | — | — | `T030` |
| `FE12` | Not Applicable | — | — | — | — | `T030` |
| `FE13` | Already Satisfied | `SC-001` | `US1` | `T010` | `T012`, `T025`, `T029` | `T027`, `T030` |
| `FE14` | Applicable | `SC-004` | `US1`, `US4` | `T009`, `T010`, `T011` | `T012`, `T025`, `T029` | `T027`, `T030` |
| `FE15` | Applicable | `SC-002`, `SC-003` | `US2`, `US3` | `T018`, `T022`, `T023` | `T014`, `T018`, `T024`, `T029` | `T027`, `T030` |
| `FE16` | Applicable | `SC-001`, `SC-004` | `US1`, `US4` | `T011`, `T026` | `T012`, `T026`, `T029` | `T027`, `T030` |
| `FE17` | Applicable | `SC-001`, `SC-003`, `SC-004` | `US1`, `US3`, `US4` | `T008`–`T011`, `T019`–`T023` | `T012`, `T024`, `T025`, `T029` | `T027`, `T028`, `T030` |
| `AI01` | Already Satisfied | `SC-001`, `SC-002` | `US1`, `US2` | `T009`, `T018` | `T012`, `T018`, `T029` | `T027`, `T030` |
| `AI02` | Already Satisfied | `SC-001` | `US1` | `T009` | `T012`, `T029` | `T027`, `T030` |
| `AI03` | Already Satisfied | `SC-001` | `US1` | `T012` | `T012`, `T029` | `T027`, `T030` |
| `AI04` | Already Satisfied | `SC-001` | `US1` | `T012` | `T012`, `T029` | `T027`, `T030` |
| `AI05` | Already Satisfied | `SC-001` | `US1` | `T010` | `T012`, `T029` | `T027`, `T030` |
| `AI06` | Already Satisfied | `SC-001` | `US1` | `T012` | `T012`, `T029` | `T027`, `T030` |
| `AI07` | Not Applicable | — | — | — | — | `T030` |
| `AI08` | Already Satisfied | `SC-001` | `Phase 2`, `US2` | `T004`, `T015`, `T016` | `T013`, `T029` | `T027`, `T030` |
| `AI09` | Not Applicable | — | — | — | — | `T030` |
| `AI10` | Not Applicable | — | — | — | — | `T030` |
| `AI11` | Not Applicable | — | — | — | — | `T030` |
| `AI12` | Already Satisfied | `SC-001` | `US1` | `T012` | `T012`, `T029` | `T027`, `T030` |
| `AI13` | Not Applicable | — | — | — | — | `T030` |
| `AI14` | Already Satisfied | `SC-001` | `Phase 2`, `US2` | `T004`, `T015`, `T016` | `T012`, `T013`, `T029` | `T027`, `T030` |
| `AI15` | Already Satisfied | `SC-001` | `US1` | `T012` | `T012`, `T029` | `T027`, `T030` |
| `AI16` | Already Satisfied | `SC-001` | `US1` | `T012` | `T012`, `T029` | `T027`, `T030` |

Before starting implementation, run read-only `/speckit-analyze` under the repository `AGENTS.md` rules and resolve all CRITICAL architecture or constitutional blockers. Under Constitution Frontend Principle IX (Evidence-Based Completion), this feature MUST NOT be marked complete until all applicable gates pass on the delivered revision with recorded commands, scopes, and results (any unverified requirement or environmental blocker MUST be recorded explicitly as open).
