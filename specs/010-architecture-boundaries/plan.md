# Implementation Plan: Foundation 01 - Project Architecture and Layer Boundaries

**Branch**: `main` at `866a590` (working tree dirty; the feature branch `010-architecture-boundaries` is not yet created) | **Date**: 2026-12-10 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `specs/010-architecture-boundaries/spec.md`

**Note**: Planning phase only. This plan changes no runtime behavior, extracts no package, adds no dependency, and creates no `apps/cli`. It produces the enforceable architecture baseline and the artifacts `/speckit.tasks` will consume.

---

## Summary

Foundation 01 makes the existing four-layer structure **explicit, machine-checkable, and regression-proof** without moving code between packages. The repository already has the right physical shape (`packages/ai`, `apps/sidecar`, `apps/desktop`, `apps/desktop/src-tauri`), but the rules that keep it that way exist only as four ad-hoc lint rules, prose in `AGENTS.md`, and reviewer memory.

The technical approach is five additive pieces:

1. **A typed architecture checker** (`scripts/architecture/`, TypeScript compiler API only) that resolves imports, classifies targets, detects prohibited edges and cycles, validates the ownership registry and contract inventory, and enforces a fail-closed tool/sandbox readiness gate. Invoked from the existing `bun run lint`.
2. **Three canonical governance documents** under `docs/architecture/` (`layers.json`, `ownership.json`, `contracts.json`) with one narrative (`docs/architecture-boundaries.md`) that references them rather than restating them.
3. **One behavior-preserving seam split** in `apps/sidecar/src/agent-tools.ts` (registry / policy / dispatch / fixture) so authorization, dispatch, and execution have distinct owners that the checker can assert.
4. **Two contract tests** (sidecar route inventory, desktop event/status drift) that make the client-agnostic HTTP/SSE contract falsifiable.
5. **Baseline and documentation integrity records**: a captured failure-name baseline, an explicit sandbox readiness gate, and the `specs/005`/`006` numbering correction.

**Delivery order is vertical and evidence-gated**: baseline first, decisions second, contracts third, the seam split fourth, enforcement fifth, adversarial tests sixth, documentation seventh, readiness last. No step may claim the next step's evidence.

**Explicit non-goals**: no `apps/cli`, no `packages/tools`, no `packages/sandbox`, no `packages/contracts`, no sandbox wiring, no permission engine, no workspace/session/checkpoint runtime, no UI change, no route/event/payload change.

---

## Technical Context

**Language/Version**: TypeScript 5.9 (`strict: true`, `noUncheckedIndexedAccess`, `exactOptionalPropertyTypes`, `verbatimModuleSyntax`, ESM only, `.ts` extension imports) on Bun 1.x; Rust (Tauri v2) only for the IPC inventory; React 19 in the untouched presentation layer.

**Primary Dependencies**: None added. The checker uses `typescript` (already a root `devDependency`, `^5.9.3`) and Node/Bun built-ins (`node:fs`, `node:path`, `node:url`). Existing consumers keep `@openagent/ai`, `@astryxdesign/core`, `@tauri-apps/api`, `effect`.

**Storage**: No runtime storage. Governance data is version-controlled JSON under `docs/architecture/`. Secrets stay in the OS keychain/loopback vault; non-secret runtime data stays in `SidecarDataStore`. This feature adds no persistence location (FR-019).

**Testing**: `bun run typecheck` (extended with `tsconfig.scripts.json` for `scripts/**`), `bun run build:types`, `bun run lint` (style lint + architecture check), per-workspace `bun test` suites, `bun test scripts/architecture` (fixture-driven positive/negative), `bun run --cwd apps/sidecar test test/contract.test.ts`, `bun run --cwd apps/desktop test test/contract-drift.test.ts`. No browser, Docker, network, or provider credential is required.

**Target Platform**: Windows 11 + Tauri v2 WebView2 desktop shell + Bun sidecar on `127.0.0.1:0`. The checker must produce identical results on POSIX (path normalization + `path.relative`), which is asserted by unit tests over Windows- and POSIX-shaped fixture paths.

**Project Type**: Bun monorepo (`packages/*`, `apps/*`) + Rust Tauri shell. Feature type: cross-cutting architecture governance (backend + tooling), zero frontend impact.

**Performance Goals**: Complete architecture check `<= 60 s` on the current tree (NFR-002/SC-009); total `bun run lint` `<= 2x` its pre-feature runtime. The check prints measured `filesAnalyzed`, `edgesAnalyzed`, `cycles`, `durationMs`.

**Constraints**:
- Zero new runtime or dev dependency; zero network access.
- Additive and behavior-preserving: no route, payload, event, exported type, error code, security control, or sandbox policy may change (FR-022, NFR-003).
- Zero `@openagent/ai` imports and zero raw secret handling in `apps/desktop` (unchanged, now enforced).
- Fail closed: an unclassifiable member, root, or import form is a violation, never a silent skip (FR-005).
- No hosted CI exists; every gate is reachable from `package.json` scripts and must be CI-ready.
- Pre-existing desktop failures are recorded, never waived or "fixed" inside this feature.

**Scale/Scope**: 4 layers, 3 workspace packages (`packages/ai`, `apps/sidecar`, `apps/desktop`) plus the nested Rust shell (`apps/desktop/src-tauri`), 14 dependency rules (5 allow, 9 deny), 18 ownership categories, 6 SDK entries, 18 documented HTTP routes, 12 agent SSE event names (8 documented groups), 5 terminal statuses, 4 IPC commands, 24 FRs, 8 NFRs, 12 SCs. No file moves between packages.

---

## Constitution Check

*GATE: evaluated before Phase 0 research and re-checked after Phase 1 design.*

| Principle Group | Pre-Research Assessment | Post-Design Review |
|---|---|---|
| **Core I-II (Process Topology, Sidecar Authority & `@openagent/ai` Invariants)** | PASS. Sidecar remains the sole execution runtime; the plan adds static checks only. The SDK already has zero workspace dependencies and the checker asserts it (`DEP-ALLOW-01`, `DEP-DENY-01/02`, `ARCH-MANIFEST-EDGE`). | PASS. `layers.json` encodes the four layers; `DEP-DENY-01/02` are fatal; `packages/ai/package.json` stays unchanged. Sandbox authority is fixed by rule (`ARCH-SANDBOX-AUTHORITY`), not by moving code. |
| **Core III & V (ES6+/TS Strict, Async Errors, Rust Shell Safety)** | PASS. Checker is ESM, strict-typed, `no-any`, `try/catch/finally`-based, and passes the existing `async-await-boundary` rule. No Rust source changes, so no `.unwrap()`/`expect()`/`panic!` risk. | PASS. `tsconfig.scripts.json` extends the strict base and is chained into `bun run typecheck`; verified today that `scripts/lint.ts` already typechecks cleanly under these flags, so the extension cannot break the gate. Rust is read-only input (`Cargo.toml` + `#[tauri::command]` inventory). |
| **Core IV & Frontend I-III (Design System First, Reusability, UI/UX Consistency)** | N/A by scope: no UI surface, component, token, or theme is created or modified. The plan must not touch `apps/desktop/src`, `astryx-themes.ts`, `openagentTheme.ts`, or `Icons.tsx`. | PASS (non-impact). NFR-007 and the Visual Deviation Register entry "None" are recorded in §Frontend System Design. No Astryx component, token, or `className` change occurs; nothing to swizzle. |
| **Frontend IV-VI (Architectural Integrity, WCAG 2.2 AA, Performance & Stability)** | PASS. Architectural integrity is the feature's subject; accessibility and rendering are untouched. No animation, layout, or scroll region is introduced. | PASS. Accessibility: no interactive surface added, so no WCAG 2.2 AA delta. Performance: only build-time tooling; runtime budgets unchanged; checker budget measured against NFR-002. |
| **Core VI-VII & Frontend VII-X (Vertical Slices, RADIO/Matrix, Actual Runtime Verification, Evidence & Docs)** | PASS with recorded constraint: eight ordered slices, matrix rows already appended to `docs/architecture-coverage.md`, canonical docs identified. Actual Desktop runtime verification is **not applicable** (no UI/IPC/runtime change) and is recorded as such, not skipped silently. | PASS. RADIO rows completed (§Frontend System Design); 33 FE/AI + 12 ARCH rows mapped to a check and criterion; deferred items carry owner + trigger; evidence rules require revision + command + scope + result; pre-existing failures remain open. |

**Result**: No constitutional violation. Complexity Tracking records one justified exception class (a new `scripts/` TypeScript project) and no waivers.

---

## Project Structure

### Documentation (this feature)

```text
specs/010-architecture-boundaries/
├── plan.md                 # This file
├── research.md             # Phase 0: R-01…R-12 decisions with rejected alternatives
├── data-model.md           # Phase 1: governance entities, invariants, state transitions
├── quickstart.md           # Phase 1: reproducible baseline/gate/rollback commands
├── contracts/
│   ├── architecture-rules.md      # Checker interface, rule set, violation record, test obligation
│   ├── ownership-registry.md      # Registry schema, uniqueness invariants, violation codes
│   └── client-transport-contract.md # Routes, SSE events, error codes, drift obligations
├── adr/                    # ADR 0001-0005 for OD-01…OD-05 (decision + consequences; analysis in research.md)
├── evidence/
│   └── baseline-failures.txt      # Captured 2026-12-10 at 866a590; re-capture at Step 1 if the tree changes
├── checklists/
│   └── requirements.md     # Spec-quality checklist (present before planning)
└── tasks.md                # Phase 2 output (/speckit.tasks - not created here)
```

### Source Code (repository root)

**New files**

```text
scripts/architecture/
├── check.ts                       # CLI entry: load config -> analyze -> report -> exit
├── config.ts                      # JSON load + schema/version validation (fail closed)
├── resolve.ts                     # specifier -> ClassifiedTarget (imports, re-exports, dynamic, type-only)
├── graph.ts                       # Tarjan SCC + deterministic shortest-cycle reporting
├── report.ts                      # violation sorting, human + --json output, counts, exit code
├── rules/
│   ├── dependencies.ts            # DEP-ALLOW-*/DEP-DENY-* edges + manifest assertions + AST scans
│   ├── ownership.ts               # ARCH-OWNERSHIP-* checks
│   ├── contracts.ts               # export/route/event/IPC drift checks
│   └── readiness.ts               # tool/sandbox authority + readiness gate
├── architecture.test.ts           # positive/negative fixtures (contract §7)
└── testing/
    └── build-fixture.ts           # synthesizes temp trees; no fake repo sources committed

tsconfig.scripts.json              # strict, noEmit, includes scripts/**/*.ts

docs/architecture/
├── layers.json                    # layers, DEP-* rules, aliases, cycle policy, readiness gate
├── ownership.json                 # 18 categories (array), requiredCategoryIds
└── contracts.json                 # package entries, routes, SSE events, statuses, errors, IPC

docs/architecture-boundaries.md    # canonical narrative; references the three JSON files

specs/README.md                            # canonical spec index + numbering anomaly record
specs/006-agent-runtime/README.md          # reconstructed historical record (not a specification)

apps/sidecar/test/contract.test.ts         # every documented route reachable; undocumented -> 404
apps/desktop/test/contract-drift.test.ts   # agent event names + terminal statuses match sidecar
```

**Modified files**

```text
package.json                             # lint chains architecture check; test split per workspace; typecheck adds scripts project
apps/sidecar/src/agent-runtime.ts        # import paths only (dispatch seam)
apps/sidecar/src/server.ts               # import paths only (registry/fixture)
apps/sidecar/test/agent.test.ts          # import paths only
docs/architecture-coverage.md            # verification status/evidence column updates for this feature only
```

**New files from the seam split (Step 4)**

```text
apps/sidecar/src/tool-registry.ts        # HostAgentTool, tool context, AgentToolRegistry, SDK tool adapter
apps/sidecar/src/tool-policy.ts          # authorizeToolCall: allow/deny decision + reason, no execution
apps/sidecar/src/tool-dispatch.ts        # executeToolCall: JSON integrity, parse, single tool.execute call site
apps/sidecar/src/tool-fixture.ts         # fixtureEchoTool
```

**Deleted file (replaced by the four modules above)**

```text
apps/sidecar/src/agent-tools.ts
```

**Must not be modified** (guarded by review and by the checker): `apps/desktop/src/**`, `apps/desktop/test/workbench-layout.test.tsx`, `apps/desktop/src-tauri/**`, `packages/ai/package.json`, `packages/ai/src/**`, any existing route handler, `scripts/lint.ts` rule semantics, `.specify/**`.

---

## Structure Decision

**Selected structure**: the existing four layers are retained exactly as they are physically. Nothing moves between packages; nothing is extracted; nothing is stubbed.

| Layer ID | Member | Source roots | May depend on |
|---|---|---|---|
| `ai` | `packages/ai` | `packages/ai/src`, `packages/ai/test` | external libraries (`effect`, `@effect/*`) only |
| `sidecar` | `apps/sidecar` | `apps/sidecar/src`, `apps/sidecar/test` | `ai` public entries, platform built-ins, own sources |
| `presentation` | `apps/desktop` | `apps/desktop/src`, `apps/desktop/test` | `react`, `react-dom`, `@astryxdesign/*` (incl. `theme-neutral`), `@tauri-apps/api`, build-time `@stylexjs/stylex`, own sources; sidecar via HTTP/SSE only; shell via IPC only |
| `native-shell` | `apps/desktop/src-tauri` | `apps/desktop/src-tauri/src` | Rust/Tauri crates and local modules; no TypeScript execution |

**Rule decisions**:

- `apps/cli` is **not** created. It is the only member that may be declared `optional: true` in `layers.json`, and it stays absent.
- `apps/sidecar` keeps its tools and sandbox modules in place. The only structural change is the `agent-tools.ts` responsibility split (FR-010), which is an internal seam, not a package boundary.
- `apps/sidecar` gains **no** `exports` field. It is an application; its contract is HTTP/SSE (`contracts/client-transport-contract.md`). Adding `exports` would change how `apps/sidecar/test/**` imports `../src/*` and is out of scope (R-12).
- `@openagent/ai/internal` is **kept** and classified `advanced-unstable`; consumption by `sidecar`/`presentation` is fatal (`DEP-DENY-09`). Removing a Feature 001-approved export is a breaking change outside this feature's additive mandate.
- Desktop's hand-mirrored transport types are **kept** and protected by a drift test, not a shared package (OD-04).
- The client contract is **documented and tested**, not generated (OD-02).

**Why this structure**: it satisfies "explicit permitted/prohibited edges, single ownership, enforceable" with zero migration risk. Every alternative that would improve purity (extracting `packages/tools`/`packages/sandbox`/`packages/contracts`, creating `apps/cli`) is a package addition the specification defers and this plan rejects with a recorded trigger.

---

## Architecture: Current vs Target

### Current dependency reality (verified)

```text
                    (no edge)                     (no edge)
  packages/ai  <----------------  apps/desktop  -------------->  src-tauri
       ^                              |
       |  @openagent/ai (root,         |  HTTP + bearer + SSE
       |  /providers, /testing)        |  (transport/sidecar-client.ts only)
       |                              v
  apps/sidecar  <--------------------+
       |
       |  internally: agent-routes -> agent-runtime -> agent-tools.validateAndExecuteToolCall
       |                                                   -> tool.execute (in-process)
       |
       +-- sandbox-manager.ts / docker-sandbox-backend.ts  (imported by tests only)

  Enforcement today: scripts/lint.ts
    - ui-tauri-isolation                (partial: ai -> tauri/react)
    - frontend-ai-sdk-isolation         (desktop -> @openagent/ai)
    - astryx-no-competing-ui / subpath / native-control
    - no-var, no-any, esm-only, no-silent-catch, async-await-boundary
    Gaps: no sidecar->desktop, no desktop->sidecar-source, no ai->apps, no
          type-only/re-export/dynamic resolution, no cycles, no ownership,
          no contract drift, no readiness gate, missing dirs silently skipped.
```

Two execution paths exist: `/v1/chat/stream` (single-shot) and `/v1/agent/run` (agent loop). `/v1/agent/run` is authoritative for agent work (D-03); the chat path must never gain tool execution.

### Target dependency contract (enforced)

```text
  ┌─────────────────────────────────────────────────────────────────┐
  │ native-shell  apps/desktop/src-tauri                            │
  │   supervision · token issuance · keychain/vault · HTTPS launch  │
  │   no agent/provider/tool/sandbox logic                          │
  └───────────────▲─────────────────────────────────────────────────┘
                  │ typed IPC (4 commands, inventory-checked)
  ┌───────────────┴─────────────────────────────────────────────────┐
  │ presentation  apps/desktop                                      │
  │   React + Astryx · one transport module per channel             │
  │   zero @openagent/ai · zero sidecar source · zero fs/shell       │
  └───────────────▲─────────────────────────────────────────────────┘
                  │ HTTP + bearer token + SSE (single client contract)
  ┌───────────────┴─────────────────────────────────────────────────┐
  │ sidecar  apps/sidecar                                           │
  │   routes ──> AgentRunManager ──> tool-dispatch ──> sandbox      │
  │                (single owner per responsibility)                │
  └───────────────▲─────────────────────────────────────────────────┘
                  │ @openagent/ai public entries only
  ┌───────────────┴─────────────────────────────────────────────────┐
  │ ai  packages/ai        external libraries only (effect)         │
  └─────────────────────────────────────────────────────────────────┘

  Forbidden: any upward edge, any desktop<->sidecar source edge,
             any cycle spanning layers, @openagent/ai/internal in apps.
```

**Direction invariants**: `ai` imports nothing from the workspace; `sidecar` may import `ai`; `presentation` imports neither and reaches `sidecar` only through HTTP/SSE and `native-shell` only through IPC; `native-shell` executes no TypeScript and owns no AI logic. The checker enforces direction, and the ownership registry enforces single ownership of state.

---

## Component and Interface Decisions

| Decision area | Selected design | Evidence / artifact |
|---|---|---|
| Enforcement location (OD-01) | Separate `scripts/architecture/check.ts` chained from `bun run lint`; TypeScript compiler API only | R-01, `contracts/architecture-rules.md` §1 |
| Import resolution | Resolve real paths for relative/type-only/re-export/dynamic/`require`; classify workspace entries via `package.json`; fail closed | R-02, `data-model.md` §2.4-2.5 |
| Cycle policy | Tarjan SCC; cross-layer/cross-package fatal; intra-layer advisory | R-03 |
| Canonical data | `layers.json` + `ownership.json` + `contracts.json`, one narrative | R-04 |
| Client contract (OD-02) | Documented route/event inventory + route test + drift test; no shared package, no codegen | R-05, `contracts/client-transport-contract.md` |
| `./internal` policy (OD-03) | Keep as `advanced-unstable`, prohibit in app layers | R-06, FR-007 |
| Desktop type mirror (OD-04) | Accept duplication, add drift test, revisit on second client | R-07 |
| Sandbox sequencing (OD-05) | Fix sole authority, record unwired state, static readiness gate, defer wiring | R-08 |
| Tool seam split (FR-010) | registry / policy / dispatch / fixture; one `execute` call site | R-09 |
| Session/checkpoint/workspace | Declared deferred with accountable owner + review trigger | `ownership.json`, §Deferred |
| Chat vs agent path | `/v1/agent/run` authoritative; `/v1/chat/stream` compatibility-only | `contracts/client-transport-contract.md` §4 |

**Interface contracts produced**:

1. `contracts/architecture-rules.md` - checker entry point, layer contract, DEP rules, violation record, reserved `ARCH-*` codes, test obligation.
2. `contracts/ownership-registry.md` - registry shape, field rules, uniqueness/completeness invariants, violation codes, change rules.
3. `contracts/client-transport-contract.md` - transport envelope, 18 routes, 12 agent SSE event names (8 documented groups), 5 terminal statuses, error codes, drift obligations, versioning.

**Decision records**: `adr/0001-enforcement-location.md` … `adr/0005-sandbox-sequencing.md` capture the decision and consequences for OD-01…OD-05; `research.md` holds the alternatives and evidence. The ADRs are canonical for the decision; the research file is canonical for the analysis.

`apps/sidecar` module ownership after the split: `tool-registry.ts` declares tools, `tool-policy.ts` decides, `tool-dispatch.ts` executes exactly once, `tool-fixture.ts` provides the deterministic fixture. No behavior change: same payload validation, same error codes, same SSE frames.

---

## Implementation Sequencing (8 Steps)

Each step is a vertical slice with an explicit exit criterion. Steps 2-8 may not claim Step 1's evidence, and Step 8 may not claim a green desktop suite.

| # | Step | Deliverables | Requirements | Exit criterion |
|---|---|---|---|---|
| 1 | **Baseline verification** | `evidence/baseline-failures.txt`; revision + dirty state; gate and suite results; per-file isolated desktop runs | FR-022, NFR-008, SC-007, SC-012 | Failure-name set recorded for 4 desktop files; 9 aggregate-only failures and the OOM classified; no test or source modified |
| 2 | **Decision resolution** | `research.md` R-01…R-12 (OD-01…OD-05 resolved with alternatives/rejections) | FR-002, FR-007, FR-011, FR-012, FR-020 | Every OD has a decision, a rejected-alternative table, and a revisit trigger |
| 3 | **Dependency and ownership contracts** | `docs/architecture/layers.json`, `ownership.json`, `contracts.json`, `docs/architecture-boundaries.md`; 18 categories, 14 rules, 6 entries, 18 routes, 4 IPC commands | FR-001, FR-002, FR-007, FR-009, FR-012, FR-017, FR-023, SC-011 | Config parses, layer roots are disjoint, every required category present exactly once, every rule ID in the spec present |
| 4 | **Interface/boundary remediation** | `tool-registry.ts`, `tool-policy.ts`, `tool-dispatch.ts`, `tool-fixture.ts`; delete `agent-tools.ts`; import-only edits in 3 files; contract tests | FR-010, FR-011, FR-012, FR-014, FR-015, FR-022 | `apps/sidecar` 63/63 unchanged; routes/events/payloads byte-identical; only one `tool.execute` call site |
| 5 | **Enforcement implementation** | `scripts/architecture/**`, `tsconfig.scripts.json`, `package.json` wiring | FR-003, FR-004, FR-005, FR-013, FR-018, FR-020, FR-021 | Clean tree: 0 fatal, exit 0, `<= 60 s`; prohibited-edge fixture: exit 1 with rule ID + file:line + remediation |
| 6 | **Regression and negative testing** | `scripts/architecture/architecture.test.ts` (all contract §7 cases), `apps/sidecar/test/contract.test.ts`, `apps/desktop/test/contract-drift.test.ts` | FR-003, FR-004, FR-018, SC-002, SC-005, SC-006, SC-008 | Every listed fixture asserts its rule; clean fixture has 0 false positives; duplicate/missing ownership and drift each fail |
| 7 | **Documentation** | `docs/architecture-boundaries.md` finalized; `docs/architecture-coverage.md` evidence updated; `specs/README.md`; `specs/006-agent-runtime/README.md`; TARGET_API classification note | FR-023, FR-024, NFR-006, SC-011 | Each rule/category/decision has exactly one canonical location; `005`/`006` anomaly recorded without renaming directories |
| 8 | **Final readiness** | Full gate run; baseline failure-set comparison; open-item register; planning report | FR-022, NFR-008, SC-001…SC-012 | `fatal: 0`; no new test failure names; desktop 15 pre-existing failures and Linux sandbox/hosted-CI absence recorded as open; readiness for `/speckit.tasks` stated |

---

## Baseline Investigation Results (Step 1 evidence)

**Measured 2026-12-10 at revision `866a590` on branch `main`, with 73 uncommitted/untracked paths (46 modified, 2 deleted, 25 untracked; mostly in-progress Spec 009 UI work).**

| Command | Result | Duration |
|---|---|---|
| `bun run typecheck` | exit 0 | - |
| `bun run lint` | exit 0, 122 files | - |
| `bun run build:types` | exit 0 | - |
| `bun run --cwd packages/ai test` | 59 pass / 0 fail | - |
| `bun run --cwd apps/sidecar test` | 63 pass / 0 fail | - |
| `bun run --cwd apps/desktop test` | 22 pass / 15 fail, 37 tests, 7 files | ~80 s |
| `bun run --cwd apps/desktop test test/workbench-layout.test.tsx` | 7 pass / 0 fail | - |
| `bun test` (root, run 2) | 135 pass / 24 fail, 159 tests, 34 files | 132.8 s |
| `bun test` (root, run 1) | aborted: `memory allocation of 8589934592 bytes failed` | - |
| `bun test` (root, run 3, JUnit reporter) | aborted after 18 reported failures: `memory allocation of 17179869184 bytes failed`, exit `-1073740791` | - |

### Root causes, classified

| Finding | Root cause | Classification | Owner |
|---|---|---|---|
| 15 desktop failures | The in-progress redesign moved model selection into `ComposerModelPicker`; the header now renders "Chat" + "Ready" and no longer contains `OpenAI / gpt-4o` or a provider combobox. `agent-run.test.tsx`, `chat-session.test.tsx`, `chat-streaming.test.tsx`, `provider-ui.test.tsx` still assert the old header/settings structure, and `provider-ui` now finds multiple "Sidecar vault unavailable" nodes. | Pre-existing UI/test drift. **Not** architecture, **not** caused by 010. | Separate `D-04` reconciliation feature |
| 9 aggregate-only failures | Cross-file DOM pollution in one Bun process: leftover `region` nodes named "Settings"/"Navigation" make `getByRole` ambiguous (`workbench-layout.test.tsx` 7/7 isolated vs 4/7 aggregate). | Test isolation defect, exposed only by the aggregate runner. | `D-04` |
| 8 GiB / 16 GiB allocation failure | Nondeterministic memory pressure from accumulating large failure DOM snapshots in one process. Three root runs: one aborted at 8 GiB, one aborted at 16 GiB after 18 failures, one completed with 135 pass / 24 fail. | Tooling/memory pressure, not a code defect. | `D-04` (per-workspace execution removes the aggregate gate dependency) |
| Missing `specs/006` | Feature 006 (agent runtime) was implemented (`dc7f1e6`) but its spec directory was never created; `agent-routes.ts:41` and `agent.test.ts:157` still cite "Feature 006". | Documentation defect (A-31). | This feature (documentation only) |
| Duplicate `specs/005` | `005-chat-auth-hardening` (`ff045d5`) and `005-swiss-workbench-ui` (`ac10519`) both exist; no renumbering is safe because links are relative. | Historical anomaly. | This feature (index + note, no rename) |

**Consequences for this plan**:

1. Root `test` becomes per-workspace execution in separate processes, plus `bun test scripts/architecture`. `bun test` at the root remains a documented diagnostic, not a gate. This is a **reliability** change to the gate, not a relaxation: the same suites run, and the desktop suite is still required to be compared by failure name.
2. Desktop failures stay red and are recorded as open. Feature 010's pass condition is **zero new failure names**, verified by diffing the recorded list.
3. No assertion is edited, no test is skipped, no discovery pattern is narrowed, and no heap flag is raised to mask the OOM.
4. Desktop runtime verification is out of scope because no UI/IPC/runtime behavior changes; that is recorded explicitly, not treated as a silent skip.

---

## Sandbox Non-Integration and Readiness Gate (FR-011, OD-05)

**Verified execution path (no sandbox call exists)**:

```text
POST /v1/agent/run
  -> handleAgentRoutes (agent-routes.ts:43)
  -> parseAgentRunPayload (validation.ts:271)
  -> AgentRunManager.startRun (agent-runtime.ts:191)
  -> client.stream (agent-runtime.ts:310)
  -> Message.toolCalls (agent-runtime.ts:392)
  -> validateAndExecuteToolCall (agent-runtime.ts:427 -> agent-tools.ts:241)
  -> tool.parseInput + tool.execute (agent-tools.ts:260-266)   [in-process]
  -> SSE tool-result (agent-runtime.ts:438)
```

`SandboxManager` is referenced only by `apps/sidecar/test/sandbox*.ts` and `apps/sidecar/test/support/fake-docker.ts`. `server.ts`, `agent-runtime.ts`, `agent-routes.ts`, and `main.ts` never import it. Only `fixtureEchoTool` is registered, and only when `OPENAGENT_ENABLE_FIXTURE_TOOL=1`.

**Readiness gate (fail-closed, static, no runtime change)**:

| Gate condition | Enforcement |
|---|---|
| `readiness.realToolsEnabled === false` | Config invariant; `true` requires every `requiredBeforeRealTools` entry green + linked evidence |
| Any registered tool other than `fixtureEchoTool` in `apps/sidecar/src` | `ARCH-READINESS-REAL-TOOL` (fatal): real tools require sandbox + permission integration |
| A non-fixture tool exists while `SandboxManager` is absent from the run composition | `ARCH-READINESS-SANDBOX-UNWIRED` (fatal) |
| Any module outside the sandbox modules imports `docker-sandbox-backend.ts` | `ARCH-SANDBOX-AUTHORITY` (fatal) unless listed as an approved composition seam |
| Any module other than `tool-dispatch.ts` calls `HostAgentTool.execute` | `ARCH-TOOL-AUTHORITY` (fatal) |

**What this feature does and does not claim**: it fixes the authority, records the debt, and makes the unsafe future state impossible to ship silently. It does **not** integrate the sandbox, and passing isolated sandbox tests is explicitly not evidence of integration.

**Dependency for later foundations**: the tool-execution foundation must wire `SandboxManager` into the run composition and introduce the permission decision seam before flipping `realToolsEnabled`. Owner: sandbox + sidecar maintainers. Trigger: first command-execution or file-editing tool.

---

## Architecture Enforcement Design (summary)

- **Inputs**: `docs/architecture/*.json`, workspace manifests, TypeScript/TSX source, Rust `#[tauri::command]` inventory, `Cargo.toml` crate list.
- **Pipeline**: enumerate -> resolve -> classify -> assert rules -> detect cycles -> validate governance -> emit sorted report.
- **Fail-closed points**: unknown member, missing non-optional member, overlapping root, unresolved relative/workspace import, non-literal dynamic import, undeclared alias, `require`, unknown SDK entry, unreadable governance file, unknown `schemaVersion`.
- **Diagnostics**: every violation carries `ruleId`, `severity`, `file`, optional `line`, optional `edge`, `message`, `remediation`; skipped targets and applied exceptions are always printed; output is deterministic and sorted.
- **Integration**: `bun run lint` runs style lint then the architecture check; `--json` output is stable for future CI. No hosted CI is assumed.
- **Rust rule precision (DEP-DENY-07)**: detection is an IPC inventory diff plus a crate/API scan for agent, provider, tool, or sandbox capability. `std::process`/`tokio::process` in `supervisor.rs` (child supervision) and `browser.rs` (`open_external_url` launch) are approved and allowlisted by path; a blanket process-spawn ban would be a false positive and is explicitly rejected.
- **Fixture strategy**: tests synthesize temporary repositories via `scripts/architecture/testing/build-fixture.ts`; fake violating sources are never committed to the real tree.
- **Test obligation**: the 19 cases in `contracts/architecture-rules.md` §7, including type-only, re-export, dynamic, relative cross-layer, off-transport `fetch`, `./internal`, cycle injection, unclassified member, duplicate ownership, export/event/IPC drift, simulated real tool, and `execute` outside dispatch.

---

## Public and Internal Export Decisions (OD-03, FR-007)

| SDK entry | Stability | Application use | Enforcement |
|---|---|---|---|
| `@openagent/ai` | stable | allowed in `sidecar` | `DEP-ALLOW-02` |
| `@openagent/ai/effect` | stable | allowed in `sidecar` | `DEP-ALLOW-02` |
| `@openagent/ai/testing` | stable (test-only) | tests only | `DEP-ALLOW-02` |
| `@openagent/ai/apis` | stable | allowed | `DEP-ALLOW-02` |
| `@openagent/ai/providers` | stable | allowed | `DEP-ALLOW-02` |
| `@openagent/ai/internal` | advanced / unsupported for applications | **prohibited** in `sidecar` and `presentation` | `DEP-DENY-09` |

`apps/sidecar` has no `exports` field and gains none; its contract is HTTP/SSE. `docs/TARGET_API.md` is recorded as a **target/aspirational** document (it names entries such as `@openagent/ai/experimental` that do not exist); `contracts.json` is derived from `package.json`, never from `TARGET_API.md`.

---

## Frontend System Design and Decisions

**Frontend impact: none** (NFR-007; spec boundary assessment). This section records non-impact rather than omitting it. The canonical frontend-impact statement, boundary examination, and coverage-matrix entry live in `spec.md` §7 ("Frontend Architecture Impact"); this plan cross-references it rather than restating it.

### RADIO Design Evidence

| Dimension | Evidence |
|---|---|
| **Requirements** | No user-facing workflow, state, or WCAG criterion changes. The only requirement is non-regression: desktop failure-name set unchanged (FR-022, SC-007). |
| **Architecture** | Presentation keeps its single state owner (`useChatSession`), single sidecar transport (`transport/sidecar-client.ts`), single IPC transport (`transport/tauri-ipc.ts`), and zero `@openagent/ai`. Now statically enforced (`DEP-DENY-04/05/06`). |
| **Data Model** | No client entity, state transition, or persistence change. Desktop transcript remains in memory; secrets remain outside the WebView. |
| **Interface Design** | No component, prop, visual state, keyboard path, or focus behavior is added or modified. No Astryx component is composed, swizzled, or re-themed. |
| **Optimizations** | No render, latency, scroll, or animation change. The only measured budget is build-time checker performance (NFR-002). |

### Design System, Component Contracts & Visual Deviation Register

- **Theme & Token Authority**: untouched. `apps/desktop/src/astryx-themes.ts` and `themes/openagent/openagentTheme.ts` remain the only token authority; no token is added.
- **Reusable Component Contracts**: none created or changed. No `@astryxdesign/core/*` import, `Icons.tsx` icon, or shared composite is modified.
- **Visual Deviation Register**: **None** (zero visual surfaces affected).

### Actual Desktop Runtime Verification Plan

- **Applicable**: **No.** No UI, IPC, route, or runtime behavior changes; there is no flow to verify in the Tauri WebView2 runtime.
- **Browser Preview Boundary**: Vite preview is likewise not used as evidence; neither preview nor mockup could establish anything here.
- **Runtime blockers**: none introduced. The pre-existing desktop suite failures are recorded as open under `D-04` and are not re-verified or waived by this feature.

### Matrix linkage

`docs/architecture-coverage.md` already carries the `### 010-architecture-boundaries` section: 33 FE/AI rows (9 Applicable, 2 Already Satisfied, 22 Not Applicable) and 12 ARCH rows. Step 7 updates the verification/evidence column only; classifications and decisions do not change.

---

## Requirement-to-Verification Traceability

| Requirement | Delivered by | Verified by |
|---|---|---|
| FR-001 four layers, fail-closed mapping | `layers.json`, `config.ts` | `ARCH-UNCLASSIFIED-MEMBER`, `ARCH-MISSING-MEMBER` fixtures |
| FR-002 stable DEP rule IDs | `layers.json` rules + rationale | Config validation; rule-ID uniqueness test |
| FR-003 prohibited edges detected (specifier/type-only/dynamic/relative) | `resolve.ts`, `rules/dependencies.ts` | `architecture.test.ts` cases 2-6 |
| FR-004 cycles detected with path | `graph.ts` | Injected cycle fixture; `ARCH-CYCLE-CROSS-BOUNDARY` |
| FR-005 fail closed on unclassifiable input | `resolve.ts`, `config.ts` | Unknown member/root/alias/dynamic-import fixtures |
| FR-006 SDK zero workspace deps + zero forbidden imports | `DEP-ALLOW-01`, `DEP-DENY-01/02` | Manifest assertion + import scan + existing `build:types` |
| FR-007 stable vs `./internal`; apps must not import it | `contracts.json` entries | `DEP-DENY-09` fixture; contract export drift check |
| FR-008 SDK independently testable | unchanged | `packages/ai` 59/59 with no sidecar |
| FR-009 one named owner per responsibility | `ownership.json` (18 categories) | `ARCH-OWNERSHIP-*` checks |
| FR-010 distinct definition/dispatch/policy/sandbox seams | Step 4 split | `ARCH-TOOL-AUTHORITY`; sidecar 63/63 unchanged |
| FR-011 sandbox sole authority; non-integration recorded | `readiness` block; `ARCH-SANDBOX-AUTHORITY` | Readiness fixtures; path trace in this plan |
| FR-012 single documented client contract | `client-transport-contract.md`, `contracts.json` | `apps/sidecar/test/contract.test.ts`; desktop typecheck |
| FR-013 future client reusable, none added | contract + `apps/cli` optional-absent | `ARCH-MISSING-MEMBER` does not fire; no CLI directory exists |
| FR-014 desktop zero AI/sidecar/fs/shell/orchestration | `DEP-DENY-04/05`, `DEP-DENY-07` | Bypass fixtures; current tree reports 0 |
| FR-015 single transport per channel | `DEP-ALLOW-04`, `DEP-DENY-06` | Off-transport `fetch`/`invoke` fixtures |
| FR-016 Tauri responsibilities separated | `DEP-ALLOW-05`, `DEP-DENY-07` | IPC inventory drift; forbidden-crate scan; `supervisor.rs` allowlisted for child spawn |
| FR-017 one machine-checkable ownership registry | `ownership.json` + schema | Registry validation on every check run |
| FR-018 ownership failure modes | `rules/ownership.ts` | Duplicate, missing, unknown module, incomplete deferral fixtures |
| FR-019 secrets/non-secret persistence unchanged | `ownership.json` persistence fields | `ARCH-OWNERSHIP-*`; no new store added |
| FR-020 runs in existing gates, offline | `package.json` wiring, `tsconfig.scripts.json` | Full gate run with network unavailable |
| FR-021 actionable violation output | `report.ts` | `SC-008` sampling test; deterministic sort test |
| FR-022 additive, baseline preserved | Steps 4 + 8 | Failure-name diff; 59/59 and 63/63 re-run |
| FR-023 single canonical documentation location | `docs/architecture-boundaries.md` | Cross-reference audit; duplicate-ID check |
| FR-024 deferred capabilities with owner + trigger | `ownership.json` deferred entries | `ARCH-OWNERSHIP-DEFERRED-INCOMPLETE`; review of five deferred categories |
| NFR-001 determinism/offline/platform parity | `report.ts`, resolver normalization | Repeat-run byte equality; Windows/POSIX path fixtures |
| NFR-002 <= 60 s and <= 2x lint | single-pass analysis | Measured `durationMs`; before/after lint timing |
| NFR-003 additive compatibility | Step 4 constraints | Contract tests; route/event diff |
| NFR-004 security preservation | no auth/origin/policy edits | Existing sidecar auth tests; readiness gate |
| NFR-005 testability/isolation | fake-driven tests | Sidecar tests use in-memory vault/store and fake Docker |
| NFR-006 documentation governance | three JSON + one narrative | Duplicate-statement review; single-source rule |
| NFR-007 frontend non-impact | no UI files touched | `git diff --stat` shows zero `apps/desktop` UI paths |
| NFR-008 evidence integrity | `evidence/`, open-item register | Revision + command + scope + result recorded |
| SC-001 0 violations on clean tree | checker + config | Clean run `fatal: 0`, exit 0 |
| SC-002 >=12 prohibited-edge cases, 0 FN/0 FP | fixture suite | `architecture.test.ts` |
| SC-003 SDK 0 forbidden imports and 0 workspace deps | rules + declarations | `DEP-*` checks + `build:types` output scan |
| SC-004 desktop 0 bypasses | `DEP-DENY-04/05/06` | Clean-tree scan + bypass fixtures |
| SC-005 100% ownership coverage | 18 categories | Registry validation + duplicate/missing fixtures |
| SC-006 0 layer-crossing cycles | `graph.ts` | Clean run `cycles: 0`; injected cycle fixture |
| SC-007 gates preserved, 0 new desktop failures | Step 8 | Full gate run + failure-set comparison |
| SC-008 100% violations actionable | `report.ts` | Sample >=3 violations, assert all fields |
| SC-009 performance | measurement | `durationMs <= 60_000` |
| SC-010 single implementation site per concern | ownership + authority rules | `ARCH-TOOL-AUTHORITY`, `ARCH-SANDBOX-AUTHORITY`, ownership review |
| SC-011 33/33 + 12/12 classified, 0 duplicate IDs | matrix | `docs/architecture-coverage.md` audit + ID uniqueness check |
| SC-012 honest baseline | baseline record | Pre-existing failures, Linux sandbox, no-CI listed as open |

---

## Risks, Migration, and Rollback

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Checker produces false positives on legitimate edges (e.g., `supervisor.rs` spawning the sidecar, `packages/ai` using platform-neutral `ReadableStream`) | Medium | Blocks the gate | Narrow rules to declared layers/entries; Rust scan allowlists supervision-only process use; every exception is explicit and printed; fixtures assert clean-tree 0 |
| Checker false negatives (re-export/type-only/dynamic escapes) | Medium | False confidence | Resolution covers all five edge forms; non-literal dynamic import is fatal; adversarial fixtures in Step 6 |
| Seam split changes behavior | Low | Sidecar regression | Import-path-only diff in callers; 63/63 must pass unchanged; route/event contract test |
| Baseline shifts under in-progress Spec 009 UI work | High | Attribution confusion | Baseline captured in Step 1 with dirty marker; Step 8 compares names, not counts; any count delta is explained before proceeding |
| `bun run lint` runtime doubles | Low | Developer friction | Single-pass resolver; measured budget; 60 s hard bound |
| Ownership registry rots | Medium | Governance debt | Checker validates existence, layer, evidence, and deferral completeness on every run |
| Readiness gate blocks legitimate future work | Certain (by design) | Requires deliberate enablement | Gate lists `requiredBeforeRealTools`; enabling requires sandbox + permission evidence, not a config edit alone |
| Documentation duplicates rules | Medium | Conflicting authority | JSON is the only rule authority; narrative references it; duplicate-ID audit |
| Governance JSON edited without code review | Low | Weakened rules | Rules require a rationale; removing a rule/category requires a spec amendment |

**Migration**: none at runtime. Two script entries change; one sidecar module is replaced by four with identical behavior; new docs/scripts are additive. No dependency, lockfile, route, payload, event, error code, export, or token changes. `docs/TARGET_API.md` is reclassified as aspirational in documentation only.

**Rollback**: revert `package.json`, restore `agent-tools.ts`, revert three import-path lines, delete `scripts/architecture/`, `docs/architecture/`, additive tests, and spec docs, then re-run the baseline gates. Rollback is not a way to suppress a real violation.

---

## Deferred Scope (explicit, with owner and trigger)

| Deferred item | Owner | Review trigger | Recorded in |
|---|---|---|---|
| `apps/cli` / second client | sidecar maintainers | named headless/automation requirement | `layers.json` optional member + spec §1.8.1 |
| `packages/tools` extraction | sidecar maintainers | second runtime consumer or >=3 real tools | spec §1.8.2 |
| `packages/sandbox` extraction | sandbox maintainers | out-of-process sandbox requirement or security review | spec §1.8.3 |
| Sandbox wiring into the run path | sandbox + sidecar maintainers | first command/file tool | readiness gate + spec §5 |
| Permission/approval engine | sidecar maintainers + security reviewer | first tool with external effect | `ownership.json` (`permission-decisions`) |
| Workspace runtime | sidecar maintainers | first file-editing tool | `ownership.json` (`workspace-runtime`) |
| Conversation session persistence | sidecar maintainers | multi-conversation persistence requirement | `ownership.json` (`session-lifecycle`) |
| Checkpoint coordination | sidecar maintainers | first recoverable long-running task | `ownership.json` (`checkpoint-coordination`) |
| MCP client | sidecar maintainers | MCP requirement | spec §1.8 (AI13 Not Applicable) |
| Shared `packages/contracts` | sidecar + desktop maintainers | second non-desktop client or third drift bug | R-07 |
| Desktop test/UI reconciliation (`D-04`) | desktop maintainers | Spec 009 completion | baseline record + this plan |
| Hosted CI | repository maintainers | CI provider decision | `quickstart.md` §10 |

No deferred item is stubbed with dead code, and none is described as implemented.

---

## Documentation Integrity Remediation (A-31)

| Action | Detail |
|---|---|
| Add `specs/README.md` | Canonical index; records two `005-*` directories and the absent original `006-*` |
| Add `specs/006-agent-runtime/README.md` | Marked "Reconstructed historical record - not an original specification"; links implementation commit `dc7f1e6`, `apps/sidecar/test/agent.test.ts`, and the routes delivered |
| Do **not** rename `005-*` | Relative links in `docs/architecture-coverage.md`, `docs/frontend-architecture.md`, and prior specs would break; renaming rewrites accepted history |
| Reclassify `docs/TARGET_API.md` | Target/aspirational, not the current SDK contract; `contracts.json` derives from `package.json` |
| Leave code comments citing "Feature 006" | They are accurate about the delivered capability; the reconstructed record explains the numbering. Changing them is cosmetic and outside additive scope |

---

## Complexity Tracking

| Violation / Exception | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| New `scripts/architecture/` TypeScript project + `tsconfig.scripts.json` | Graph analysis, ownership validation, cycle detection, and readiness gating cannot be expressed as per-file lint rules; the logic must be independently testable | Extending `scripts/lint.ts` in place mixes style checks with graph analysis, creates a ~700-line untested module, and lets a resolver bug break style linting (R-01) |
| Adding an `EXCEPTION-APPLIED` mechanism | Legitimate, reviewed seams exist (e.g., fixture registration, sandbox composition) | A binary on/off switch or wildcard suppression hides violations and violates FR-005/FR-021 |
| Accepting duplicated desktop transport types | A shared package is a new workspace member, which the specification and user instruction forbid | Extracting `packages/contracts` expands scope and creates a second package to version before any second consumer exists (R-07) |
| Keeping `@openagent/ai/internal` published | It was explicitly approved by Feature 001 and removing it is a breaking SDK change | Removing or condition-gating it does not prevent application imports better than `DEP-DENY-09` (R-06) |
| Root `test` script changes from one aggregate run to per-workspace runs | Aggregate execution produces 9 order-dependent false failures and an intermittent 8 GiB abort, destroying attribution | Excluding desktop waives failures; `--bail` hides results; raising the heap masks the leak (R-10) |
| Recorded (not fixed) desktop failures | They are caused by uncommitted Spec 009 UI work outside this feature's scope | Editing assertions or UI would violate NFR-007, FR-022, and the user's ownership of in-progress work |

---

## Post-Design Constitution Recheck

| Gate | Result | Evidence |
|---|---|---|
| Core I-II | PASS | Layers and DEP rules encode sidecar authority and SDK purity; `packages/ai` unchanged; 0 workspace deps |
| Core III & V | PASS | Checker is strict ESM with no `any`; `tsconfig.scripts.json` chained into typecheck; no Rust edits |
| Core IV & Frontend I-III | PASS (N/A) | Zero UI/theme/component/token changes; Visual Deviation Register "None" |
| Frontend IV-VI | PASS | No accessibility or rendering delta; only build-time performance budget |
| Core VI-VII & Frontend VII-X | PASS with open items | 8 slices, matrix linked, runtime verification explicitly not applicable, baseline failures recorded open |
| Data/contract integrity | PASS | Three versioned JSON authorities + one narrative; contracts tested for drift |
| Additive-only | PASS | No route/payload/event/export/security/policy removal; seam split is behavior-preserving |

**Blocking issues**: none for `/speckit.tasks`.

**Open items carried forward** (must not be reported as passed): desktop 15 pre-existing failures and aggregate-only failures (`D-04`), Linux sandbox runtime qualification, absence of hosted CI, and the sandbox/permission/permission-engine wiring assigned to later foundations.

---

## Readiness for `/speckit.tasks`

The plan is task-ready. `/speckit.tasks` should generate work items that:

1. Preserve the eight-step order and the exit criterion of each step.
2. Map every task to at least one FR/NFR/SC and to one gate command from `quickstart.md`.
3. Treat Step 4 (seam split) as the only source change in `apps/sidecar` and forbid edits to `apps/desktop/**`.
4. Include the 19 fixture cases from `contracts/architecture-rules.md` §7 as individual test tasks.
5. Include baseline capture (Step 1) as a prerequisite task whose output is compared in Step 8.
6. Include documentation tasks for `specs/README.md` and `specs/006-agent-runtime/README.md`, and forbid renaming `005-*`.
7. Never generate tasks that wire the sandbox, add packages, add dependencies, add a CLI, or modify desktop UI/tests.
