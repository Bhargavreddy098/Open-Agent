# Tasks: Packages Constitution Refactor

**Input**: Design documents from `/specs/012-packages-constitution-refactor/`

**Prerequisites**: `plan.md` (required), `spec.md` (required for user stories), `research.md`, `data-model.md`, `contracts/`, `quickstart.md`

**Tests & Verification**: Automated tests, design-system/Astryx conformance checks, accessibility checks, and actual Desktop runtime verification (when frontend/runtime is affected) are **MANDATORY** for all applicable constitutional guarantees. Generic optional-test phrasing does NOT apply. For this backend-only feature, Desktop/Astryx/accessibility/runtime items are recorded as not-applicable with boundary facts (see Polish phase), per the spec's Frontend Architecture Impact.

**Organization**: Tasks are grouped by vertical slice / user story to enable independent implementation, verification, and evidence-backed completion.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies)
- **[Story]**: Which user story / slice this task belongs to (e.g., `US1`, `US2`, `US3`)
- Include exact repository file paths in every task description

## Path Conventions

- **AI SDK**: `packages/ai/src/`, `packages/ai/test/`
- **Sidecar Runtime**: `apps/sidecar/src/`, `apps/sidecar/test/`
- **Desktop Presentation**: `apps/desktop/src/`, `apps/desktop/test/`
- **Desktop Native Shell**: `apps/desktop/src-tauri/src/`, `apps/desktop/src-tauri/tests/`
- **Canonical Docs**: `docs/frontend-architecture.md`, `docs/architecture-coverage.md`, `AGENTS.md`, `apps/desktop/AGENTS.md`

## Phase 1: Setup & Pre-Edit Governance

**Purpose**: Read governing instructions and establish baseline verification prerequisites (backend-only feature: no Astryx/frontend inspection applies)

- [X] T001 Read `AGENTS.md`, `.specify/memory/constitution.md` (Core Principles I–III, VI–VIII), and `specs/012-packages-constitution-refactor/spec.md`/`plan.md`/`research.md`/`data-model.md`/`contracts/public-surface.md`/`quickstart.md` before editing any file under `packages/ai/src/`
- [X] T002 Record baseline gates in `specs/012-packages-constitution-refactor/research.md`: `bun run typecheck`, `bun run lint`, `bun test packages/ai` (expected 59 pass / 0 fail), `bun --cwd apps/sidecar test` (record exact pass count); also record the pre-feature baseline git revision (`git rev-parse HEAD`) and the existing dirty-file list (`git status --porcelain`) in the same file — "changed files" for SC-004 means files added or modified relative to that recorded T002 baseline
- [X] T003 Create the Advanced Concept Inventory scaffold at `specs/012-packages-constitution-refactor/concept-inventory.md` with columns concept/location/justification/disposition per `data-model.md` AdvancedConceptInventory.concept, AdvancedConceptInventory.location, AdvancedConceptInventory.justification, AdvancedConceptInventory.disposition
- [X] T004 Create the hand-written review checklist at `specs/012-packages-constitution-refactor/handwritten-checklist.md` from `specs/012-packages-constitution-refactor/quickstart.md` Step 4 (naming/idiom consistency, intent-only comments, zero generated markers/scaffolding, no unjustified duplication, no boundary-less file splits)

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Inventories and boundary records every slice depends on

**⚠️ CRITICAL**: No user story work can begin until this phase is complete

- [X] T005 [P] Run the duplicated-type inventory from `specs/012-packages-constitution-refactor/quickstart.md` Step 3 and record all duplicated names with dispositions in `specs/012-packages-constitution-refactor/concept-inventory.md` per `data-model.md` CanonicalContract.name, CanonicalContract.canonicalSource, CanonicalContract.mirrorOf (baseline: 39 names)
- [X] T006 [P] Record the Module Boundary Record for every area under `packages/ai/src/` (responsibility, accountable owner, public entry point, non-responsibilities, permitted dependencies) as an appendix in `specs/012-packages-constitution-refactor/data-model.md` per `data-model.md` Module.path, Module.responsibility, Module.owner, Module.publicEntry, Module.nonResponsibilities, Module.allowedDependencies
- [X] T007 Record the sidecar consumer import inventory (grep `@openagent/ai` in `apps/sidecar/src/`) and sidecar baseline test count in `specs/012-packages-constitution-refactor/research.md` per `data-model.md` PublicSurface.consumers, PublicSurface.specifier

**Checkpoint**: Foundation ready — vertical-slice implementation can now begin

---

## Phase 3: User Story 1 - Constitution-aligned packages code (Priority: P1) 🎯 MVP

> **Ordering note**: T031 (US5 type re-sourcing) runs ahead of T015 (US1 runtime slice) per the Dependencies section — pull T031 forward after T009; do not execute this phase strictly top-to-bottom.

**Goal**: Every module area under `packages/ai/src/` satisfies Core Principles II, III, and VIII (UI-agnostic, dual surface without leakage, schema-first contracts, fail-fast structured errors, strict ESM/TS, ingress-only validation, explicit module boundaries), delivered in research R-04 slice order with each slice green.

**Independent Test**: Per-area constitution audit (quickstart Step 3 greps + Core II/III/VIII checklist) shows zero open violations for the completed area, and `bun run typecheck`, `bun run lint`, `bun test packages/ai` all pass after each slice.

### Automated Tests & Contract Checks for User Story 1 *(MANDATORY for applicable guarantees)*

- [X] T008 [US1] Record per-area audit findings (Core II/III/VIII violations, R-03 catch sites) in `specs/012-packages-constitution-refactor/concept-inventory.md` before editing each area under `packages/ai/src/`

### Implementation for User Story 1

- [X] T009 [US1] Slice 1 — align `packages/ai/src/core/` (`schemas.ts`, `message.ts`, `media.ts`, `options.ts`, `request.ts`, `stream-event.ts`, `errors.ts`, `secret.ts`, `tool.ts`, `transport.ts`, `schema-adapter.ts`) to FR-001/FR-002/FR-003, preserving schema-derived canonical types per `data-model.md` CanonicalContract.canonicalSource, CanonicalContract.derivedType
- [X] T010 [US1] Verify Slice 1: `bun run typecheck`, `bun run lint`, `bun test packages/ai` all green; update `docs/architecture-coverage.md` 012 evidence for this slice in the same change (FR-009)
- [ ] T011 [US1] Slice 3 — align `packages/ai/src/registry/provider.ts`, `packages/ai/src/registry/api.ts`, `packages/ai/src/providers.ts`, and `packages/ai/src/providers/*.ts` to FR-001/FR-003 (data-driven `Provider.make`/`Api.make` composition preserved)
- [ ] T012 [US1] Verify Slice 3: `bun run typecheck`, `bun run lint`, `bun test packages/ai` all green; update `docs/architecture-coverage.md` 012 evidence for this slice
- [ ] T013 [US1] Slice 4 — align `packages/ai/src/apis.ts`, `packages/ai/src/apis/chat-completions.ts`, `packages/ai/src/apis/responses.ts`, `packages/ai/src/apis/messages.ts`, `packages/ai/src/apis/gemini.ts`, `packages/ai/src/apis/shared/sse.ts`, `packages/ai/src/apis/shared/error-map.ts`, `packages/ai/src/apis/shared/compile-helpers.ts`, `packages/ai/src/apis/shared/cache.ts`, applying research R-03 structured-cleanup dispositions to cancel/error-body catch sites
- [ ] T014 [US1] Verify Slice 4: `bun run typecheck`, `bun run lint`, `bun test packages/ai` all green; update `docs/architecture-coverage.md` 012 evidence for this slice
- [ ] T015 [US1] Slice 5 — align `packages/ai/src/runtime/executor.ts`, `packages/ai/src/runtime/tool-loop.ts`, `packages/ai/src/runtime/ai-service.ts`, `packages/ai/src/runtime/promise-client.ts`, `packages/ai/src/runtime/effect-client.ts`, `packages/ai/src/runtime/stream-transport.ts`, `packages/ai/src/runtime/stream-results.ts`, `packages/ai/src/runtime/structured-output.ts` to FR-001/FR-002/FR-003 (depends on T030/T031 type sourcing for client mapping shapes)
- [ ] T016 [US1] Verify Slice 5: `bun run typecheck`, `bun run lint`, `bun test packages/ai`, `bun --cwd apps/sidecar test` all green; update `docs/architecture-coverage.md` 012 evidence for this slice
- [ ] T017 [US1] Align entry files `packages/ai/src/index.ts`, `packages/ai/src/effect.ts`, `packages/ai/src/internal.ts`, `packages/ai/src/testing.ts` to the leak guarantees in `specs/012-packages-constitution-refactor/contracts/public-surface.md` per `data-model.md` PublicSurface.specifier, PublicSurface.entryFile, PublicSurface.stability, PublicSurface.leakGuarantee (depends on T030)

**Checkpoint**: User Story 1 areas pass audit and slice gates independently (MVP = Phases 1–3 with US5 type sourcing pulled forward — see Dependencies)

---

## Phase 4: User Story 2 - Hand-written appearance (Priority: P1)

**Goal**: All changed files read as hand-written: repo-consistent naming/idioms, intent-only comments, zero generated markers/scaffolding, repeated logic written once (FR-004, clarify Q2=A).

**Independent Test**: Machine-trace grep scan (quickstart Step 3) returns zero findings, and a non-author reviewer passes every changed file against `specs/012-packages-constitution-refactor/handwritten-checklist.md` (clarify Q1=A).

### Automated Tests & Contract Checks for User Story 2 *(MANDATORY for applicable guarantees)*

- [ ] T018 [US2] Run the machine-trace scan from `specs/012-packages-constitution-refactor/quickstart.md` Step 3 over `packages/ai/src/` and record findings in `specs/012-packages-constitution-refactor/concept-inventory.md`

### Implementation for User Story 2

- [ ] T019 [US2] Intent-only comment and naming/idiom pass over `packages/ai/src/core/`, `packages/ai/src/registry/`, and `packages/ai/src/providers/` after their US1 slices (T009/T011) complete
- [ ] T020 [US2] Intent-only comment and naming/idiom pass over `packages/ai/src/apis/` and `packages/ai/src/runtime/` after T013/T015 complete; factor repeated blocks found in these areas into single implementations in the same files
- [ ] T021 [US2] Intent-only comment and naming/idiom pass over entry files `packages/ai/src/index.ts`, `packages/ai/src/effect.ts`, `packages/ai/src/internal.ts`, `packages/ai/src/apis.ts`, `packages/ai/src/providers.ts`, `packages/ai/src/testing.ts`, and `packages/ai/src/testing/*.ts` after T017 completes
- [ ] T022 [US2] Non-author hand-written review gate: reviewer who is not the author records per-file pass/fail against `specs/012-packages-constitution-refactor/handwritten-checklist.md` in `specs/012-packages-constitution-refactor/handwritten-review.md` (create); failures return to T019–T021 before US2 closes

**Checkpoint**: User Stories 1 and 2 both pass independently

---

## Phase 5: User Story 3 - Only related advanced concepts (Priority: P2)

**Goal**: Every advanced concept under `packages/ai/src/` either traces to a Constitution v1.5.0 mandate (Core II/III/VIII per clarify Q1=A) or is removed; no speculative abstractions or downstream defensive re-parsing remain (FR-005, FR-007).

**Independent Test**: `specs/012-packages-constitution-refactor/concept-inventory.md` shows zero entries with `justification: none` and `disposition: keep`, and all suites pass after removals.

### Automated Tests & Contract Checks for User Story 3 *(MANDATORY for applicable guarantees)*

- [ ] T023 [US3] Complete the concept inventory for `runtime/` and `apis/` in `specs/012-packages-constitution-refactor/concept-inventory.md`, marking each AdvancedConceptInventory.concept with AdvancedConceptInventory.justification or AdvancedConceptInventory.disposition per `data-model.md` AdvancedConceptInventory.justification, AdvancedConceptInventory.disposition

### Implementation for User Story 3

- [ ] T024 [US3] Remove downstream defensive re-parsing sites identified in `specs/012-packages-constitution-refactor/concept-inventory.md` (expected areas: `packages/ai/src/runtime/stream-transport.ts`, `packages/ai/src/runtime/structured-output.ts`, `packages/ai/src/apis/shared/compile-helpers.ts`), keeping single ingress validation per research R-07
- [ ] T025 [US3] Remove speculative wrappers/abstractions marked `disposition: remove` in `specs/012-packages-constitution-refactor/concept-inventory.md` across `packages/ai/src/` (including redundant conversion-only code superseded by T031)
- [ ] T026 [US3] Verify removal safety: `bun run typecheck`, `bun run lint`, `bun test packages/ai` all green and inventory shows zero unmapped concepts (depends on T009–T017)

**Checkpoint**: User Story 3 passes with inventory closure

---

## Phase 6: User Story 4 - Behavior and consumers preserved (Priority: P2)

**Goal**: Observable behavior, streaming/tool semantics, error shapes, and credential redaction are identical to baseline; sidecar consumers work unchanged except FR-006-required surface adaptations (FR-006).

**Independent Test**: `bun test packages/ai` (still 59+ pass / 0 fail) and `bun --cwd apps/sidecar test` pass against the refactored package with behavior evidence recorded.

### Automated Tests & Contract Checks for User Story 4 *(MANDATORY for applicable guarantees)*

- [ ] T027 [US4] Run behavior-preservation subsets in `packages/ai/test/` (stream cancel/close cycles, tool-loop terminal transitions, `Secret` redaction and `compileRequest` redaction fixtures) and record results in `specs/012-packages-constitution-refactor/research.md` (depends on T009–T017)

### Implementation for User Story 4

- [ ] T028 [US4] Apply sidecar consumer adaptations ONLY if T030 surface corrections require them: update import specifiers/types in the affected files among `apps/sidecar/src/server.ts`, `apps/sidecar/src/provider-manager.ts`, `apps/sidecar/src/plugin-registry.ts`, `apps/sidecar/src/model-resolver.ts`, `apps/sidecar/src/agent-runtime.ts`, `apps/sidecar/src/agent-tools.ts`, `apps/sidecar/src/agent-types.ts`, `apps/sidecar/src/model-discovery.ts`, `apps/sidecar/src/sse.ts`, `apps/sidecar/src/validation.ts`; otherwise record "no consumer change required" in `specs/012-packages-constitution-refactor/research.md` (depends on T030)
- [ ] T029 [US4] Re-verify consumer boundary: `bun --cwd apps/sidecar test` green and record revision-scoped evidence in `docs/architecture-coverage.md` 012 rows (SC-005) (depends on T028)

**Checkpoint**: User Story 4 passes with behavior evidence at the delivered revision

---

## Phase 7: User Story 5 - One canonical contract source (Priority: P3)

**Goal**: Each canonical contract has exactly one authoritative source; the 39 duplicated type names are eliminated or reduced to drift-tested mirrors per research R-01 (FR-008).

**Independent Test**: Duplicated-type inventory (quickstart Step 3) shows zero unjustified duplicates, and `packages/ai/test/types/` drift/boundary tests pass.

### Automated Tests & Contract Checks for User Story 5 *(MANDATORY for applicable guarantees)*

- [ ] T030 [P] [US5] Add/extend compile-time drift and boundary tests in `packages/ai/test/types/` (type-equality assertions for retained mirrors per `data-model.md` CanonicalContract.driftTest, CanonicalContract.mirrorOf, plus root-no-effect assertions per `data-model.md` PublicSurface.leakGuarantee)

### Implementation for User Story 5

- [ ] T031 [US5] Re-source public types in `packages/ai/src/public-types.ts` and `packages/ai/src/index.ts`: re-export canonical core types where shape-identical, retain hand-written definitions only for genuinely Promise-specific shapes, per `data-model.md` CanonicalContract.derivedType, CanonicalContract.canonicalSource, CanonicalContract.exposedSurfaces (depends on T009)
- [ ] T032 [US5] Simplify client mappings in `packages/ai/src/runtime/promise-client.ts` and `packages/ai/src/runtime/effect-client.ts` to consume canonical types directly, deleting conversion-only code made redundant by T031 (depends on T031)
- [ ] T033 [US5] Verify canonical sourcing: `bun run --cwd packages/ai build:types`, `bun test packages/ai/test/types`, `bun test packages/ai`, duplicated-type inventory shows only justified drift-tested mirrors (depends on T030–T032)

**Checkpoint**: User Story 5 passes; US1 entry alignment (T017) and US4 consumer check (T028) can now close

---

## Phase N: Verification, Documentation & Evidence-Based Closeout

**Purpose**: Mandatory constitutional pre-merge checks, canonical documentation updates, and matrix evidence recording. Desktop/Astryx/accessibility/runtime items are not-applicable by boundary fact (no frontend impact — spec Frontend Architecture Impact); they are recorded as such, not skipped silently.

- [ ] T034 [P] Run full applicable gates: `bun run typecheck`, `bun run build:types` (root), `bun run lint`, `bun test packages/ai`, `bun --cwd apps/sidecar test` from repo root (desktop build/doctor and cargo gates only if those trees were touched — expected: untouched, record N/A in matrix)
- [ ] T035 Run final audits from `specs/012-packages-constitution-refactor/quickstart.md` Steps 3–4 (duplicated-type inventory, machine-trace scan, concept-inventory closure) and record results in `specs/012-packages-constitution-refactor/concept-inventory.md`
- [ ] T036 Record final non-author hand-written sign-off in `specs/012-packages-constitution-refactor/handwritten-review.md` for 100% of changed files under `packages/ai/src/` (SC-004)
- [ ] T037 Update `docs/architecture-coverage.md` 012 rows from Planned to delivered evidence (exact revision, commands, scope, results per row) and `docs/architecture/contracts.json` only if a surface correction changed a stability classification; record the no-Tauri-runtime-required boundary fact in `specs/012-packages-constitution-refactor/research.md`

---

## Dependencies & Execution Order

- Phase 1 → Phase 2 → all stories. Phase 2 inventories (T005–T007) block every slice.
- **US1 slice order is sequential by dependency direction**: T009 (core) → T011 (registry/providers) → T013 (apis) → T015 (runtime) → T017 (entry files). Each slice's verify task (T010/T012/T014/T016) gates the next.
- **US5 pulled forward**: T031 (type re-sourcing) depends only on T009 and unblocks T017 (US1 entry alignment), T015/T032 (client mappings), and T028 (sidecar adaptations). Recommended order: T029–T033 immediately after T009, before closing US1 runtime/entry slices.
- **US2 per-area passes follow US1 same-area slices** (T019 after T009/T011; T020 after T013/T015; T021 after T017); the T022 review gate depends on T019–T021.
- **US3 depends on US1** (inventory must be complete per area before removals are safe) and on T031/T032 for redundant-conversion removal.
- **US4 verification (T027/T029) depends on all US1/US5 implementation slices**; T028 is conditional on T031 corrections.
- **Polish (T034–T037) depends on all story checkpoints.**

## Parallel Execution Examples

- T005 and T006 can run in parallel (different artifacts: inventory vs. module records); T007 parallel with both.
- T030 (drift tests in `packages/ai/test/types/`) is `[P]` against T009's core edits once core types are frozen — different files, no shared edits.
- US2 area pass T019 (core/registry/providers comments) can run in parallel with US1 slices T013/T015 (apis/runtime) — disjoint files, provided T009/T011 for those areas are complete.
- Within a single area, US1 implementation and US2 comment passes touch the same files and must remain sequential.

## Implementation Strategy

- **MVP scope**: Phases 1–2 + US1 core slice (T009/T010) + US5 type sourcing (T030–T033) — delivers constitution-aligned canonical contracts and surfaces, the highest-risk structural fix, with the full fixture oracle green.
- **Incremental delivery**: continue US1 remaining slices (registry/providers → apis → runtime → entry), interleaving US2 passes per area; then US3 removals, US4 behavior evidence, and Polish closeout. Every slice ends green on typecheck + lint + packages suites (Core VI); no slice closes with a red oracle.
- **Rollback safety**: because behavior is preserved and slices are per-area, any failing slice reverts independently without affecting completed areas.

## Architecture Traceability and Closeout

| Concept ID | Criterion (`SC-*`) | Vertical Slice | Implementation Task(s) | Automated Test & Runtime Task(s) | Doc / Matrix Closeout Task(s) |
|---|---|---|---|---|---|
| FE01 | SC-001 | US1 | T009, T011, T015, T017 | T008, T010, T012, T016, T034 | T037 |
| FE06 | SC-002 | US1 | T009, T013 | T008, T014, T034 | T037 |
| FE07 | SC-002 | US1 | T009 (cache options preserved) | T010, T034 | T037 |
| FE08 | SC-002 | US1 | T013, T015 | T014, T016, T027 | T037 |
| FE13 | SC-002 | US1 | T013, T015 | T014, T016, T027 | T037 |
| FE15 | SC-001, SC-002 | US1 | T009, T015 | T010, T016, T027 | T037 |
| FE16 | SC-002 | US1 | T009, T013 | T014, T034 | T037 |
| FE17 | SC-002, SC-005 | US4, US5 | T031, T032 | T027, T029, T030, T033, T034 | T037 |
| AI01 | SC-002 | US1 | T013 | T014, T027 | T037 |
| AI03 | SC-002 | US1 | T009 (event schemas preserved) | T010, T034 | T037 |
| AI04 | SC-002 | US1 | T015 | T016, T027 | T037 |
| AI05 | SC-002 | US5 | T031 | T033 | T037 |
| AI08 | SC-002 | US1 | T011, T015 | T012, T016 | T037 |
| AI15 | SC-002 | US1 | T009, T013 | T010, T014 | T037 |
| AI16 | SC-002 | US1 | T009, T015 | T010, T016, T027 | T037 |

All other catalog IDs (FE02–FE05, FE09–FE12, FE14, AI02, AI06, AI07, AI09–AI14) are Not Applicable per the spec classification — no tasks; the boundary facts are recorded in the spec catalog table and matrix rationale.

Before starting implementation, run read-only `/speckit-analyze` under the repository `AGENTS.md` rules and resolve all CRITICAL architecture or constitutional blockers. Under Constitution Frontend Principle IX (Evidence-Based Completion), a feature MUST NOT be marked complete until all applicable gates pass on the delivered revision with recorded commands, scopes, and results (any unverified requirement or environmental blocker MUST be recorded explicitly as open).
