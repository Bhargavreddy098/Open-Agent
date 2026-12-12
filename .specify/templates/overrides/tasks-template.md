---

description: "Task list template for feature implementation governed by OpenAgent Constitution v1.5.0"
---

# Tasks: [FEATURE NAME]

**Input**: Design documents from `/specs/[###-feature-name]/`

**Prerequisites**: `plan.md` (required), `spec.md` (required for user stories), `research.md`, `data-model.md`, `contracts/`

**Tests & Verification**: Automated tests, design-system/Astryx conformance checks, accessibility checks, and actual Desktop runtime verification (when frontend/runtime is affected) are **MANDATORY** for all applicable constitutional guarantees. Generic optional-test phrasing does NOT apply.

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

<!--
  ============================================================================
  IMPORTANT: Replace all sample tasks below with actual tasks derived from
  spec.md, plan.md (RADIO + contracts + runtime verification plan), data-model.md,
  contracts/, and docs/architecture-coverage.md.
  ============================================================================
-->

## Phase 1: Setup & Pre-Edit Governance

**Purpose**: Read governing instructions, inspect Astryx component contracts, and establish baseline verification prerequisites

- [ ] T001 Read `AGENTS.md`, `apps/desktop/AGENTS.md`, active feature `spec.md`/`plan.md`/`contracts/`, and inspect affected `@astryxdesign/core/*` components via `bunx @astryxdesign/cli`
- [ ] T002 Verify clean baseline quality gates (`bun run typecheck`, `bun run lint`, workspace tests, and `cargo` checks if Rust is in scope)

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Shared contracts, theme/token definitions, or backend/IPC boundaries that MUST be complete before user story slices begin

**⚠️ CRITICAL**: No user story work can begin until this phase is complete

- [ ] T003 [P] Define/update typed contracts and schemas at affected boundaries (e.g., `packages/ai/src/`, `apps/sidecar/src/`, `apps/desktop/src/transport/`) and derive canonical types from their schemas
- [ ] T004 [P] Define/update centralized semantic tokens or Astryx theme entries in `apps/desktop/src/themes/neutral/neutralTheme.ts` / `apps/desktop/src/astryx-themes.ts` (no ad-hoc component overrides)
- [ ] T005 [P] Record module boundaries for affected areas: responsibility, accountable owner, public entry point, non-responsibilities, permitted dependency direction, and pure-state/effect split (Core VIII)

**Checkpoint**: Foundation ready — vertical-slice implementation can now begin

---

## Phase 3: User Story 1 - [Title] (Priority: P1) 🎯 MVP

**Goal**: [Brief description of what this vertical slice delivers]

**Independent Test**: [How to verify this story independently in unit/integration fixtures and actual runtime]

### Automated Tests & Contract Checks for User Story 1 *(MANDATORY for applicable guarantees)*

> **NOTE: Write failing tests FIRST or alongside the slice before closing the story; every applicable matrix row requires an automated check**

- [ ] T005 [P] [US1] Deterministic unit/contract test covering [state transitions / transport / UI behavior] in `[workspace]/test/[name].test.ts(x)`
- [ ] T006 [P] [US1] Accessibility, keyboard-navigation, focus-restoration, and layout/state test for [US1 surfaces] in `apps/desktop/test/[name].test.tsx`

### Implementation for User Story 1

- [ ] T007 [US1] Implement authoritative state/runtime logic in `[file path]`
- [ ] T008 [US1] Compose Astryx UI primitives and shared components (`@astryxdesign/core/*`, `Icons.tsx`) in `apps/desktop/src/components/[Component].tsx`
- [ ] T009 [US1] Verify UI interaction states (`default`, `hover`, `focus-visible`, `active`, `selected`, `loading`/`aria-busy`, `empty`, `error`, `disabled`, `success`), scroll/layout stability, and reduced motion

**Checkpoint**: User Story 1 passes automated tests and local slice gates

---

## Phase 4: User Story 2 - [Title] (Priority: P2)

**Goal**: [Brief description of what this vertical slice delivers]

**Independent Test**: [How to verify this story independently]

### Automated Tests & Contract Checks for User Story 2 *(MANDATORY for applicable guarantees)*

- [ ] T010 [P] [US2] Deterministic unit/integration test for [US2 behavior] in `[workspace]/test/[name].test.ts(x)`

### Implementation for User Story 2

- [ ] T011 [US2] Implement [US2 slice] in `[file path]`
- [ ] T012 [US2] Integrate and verify accessibility, state ownership, and boundary isolation

**Checkpoint**: User Stories 1 and 2 both pass independently

---

## Phase N: Verification, Documentation & Evidence-Based Closeout

**Purpose**: Mandatory constitutional pre-merge checks, actual Desktop runtime verification, canonical documentation updates, and matrix evidence recording

- [ ] TXXX [P] Run full TypeScript, AST lint, and offline workspace test suites (`bun run typecheck`, `bun run build:types`, `bun run lint`, `bun run --cwd packages/ai test`, `bun run --cwd apps/sidecar test`, `bun run --cwd apps/desktop test`)
- [ ] TXXX [P] Run Desktop production build & Astryx doctor (`bun run --cwd apps/desktop build`, `bunx @astryxdesign/cli doctor --built apps/desktop/dist`)
- [ ] TXXX [P] Run Rust/Tauri gates when shell/IPC is in scope (`cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`)
- [ ] TXXX Run Actual Desktop Runtime Verification in the supported Tauri v2 WebView2 desktop app connected to the authenticated sidecar (exercise live flows, visual rendering at target viewports, keyboard/accessibility flows, cancellation, and zero console/page errors; document any environmental blocker as an open gate without waiving)
- [ ] TXXX Update canonical design docs, component contracts, Visual Deviation Register (if applicable), and revision-scoped verification evidence in `docs/architecture-coverage.md`

---

## Architecture Traceability and Closeout

For each applicable matrix ID (`FE01`–`FE17`, `AI01`–`AI16`) and criterion (`SC-*`), map the vertical slice and task IDs covering implementation, automated testing, actual runtime verification (where applicable), and documentation:

| Concept ID | Criterion (`SC-*`) | Vertical Slice | Implementation Task(s) | Automated Test & Runtime Task(s) | Doc / Matrix Closeout Task(s) |
|---|---|---|---|---|---|
| [e.g., FE14] | [SC-002] | [US1] | [T008, T009] | [T006, TXXX] | [TXXX] |

Before starting implementation, run read-only `/speckit-analyze` under the repository `AGENTS.md` rules and resolve all CRITICAL architecture or constitutional blockers. Under Constitution Frontend Principle IX (Evidence-Based Completion), a feature MUST NOT be marked complete until all applicable gates pass on the delivered revision with recorded commands, scopes, and results (any unverified requirement or environmental blocker MUST be recorded explicitly as open).
