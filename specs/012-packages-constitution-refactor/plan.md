# Implementation Plan: Packages Constitution Refactor

**Branch**: `012-packages-constitution-refactor` | **Date**: 2026-12-12 | **Spec**: [spec.md](spec.md)

**Input**: Feature specification from `/specs/012-packages-constitution-refactor/spec.md`

**Note**: This template is filled in by the `/speckit-plan` command; its definition describes the execution workflow under Constitution v1.5.0.

## Summary

Align all code under `packages/` (`@openagent/ai`) to Constitution v1.5.0 Core Principles II, III, VI, VII, and VIII so the code reads as plain hand-written ESM/TypeScript using only constitution-mandated advanced concepts, while preserving observable behavior and the deterministic fixture oracle. Research (research.md) found the baseline already green (59/59 package tests, zero syntax-level style violations, declared six-entry export map); the structural deviations to fix are 39 duplicated type names between `public-types.ts` and schema-derived `core/` types, best-effort cleanup catches needing structured form, and any downstream defensive re-parsing or decorative wrappers the per-slice inventory uncovers. Delivery is six vertical slices in dependency order (core → surfaces/types → registry+providers → apis → runtime → consumer adaptations + docs), each slice independently green on typecheck, lint, and fixture suites (research R-04).

## Technical Context

**Language/Version**: TypeScript 5 (`strict: true`, native ESM, ES2022+) under Bun; Effect 3.22 (`effect`, `@effect/platform`, `@effect/platform-node`) confined to `@openagent/ai/effect` internals and schema definitions; no React, DOM, or Tauri code in `packages/`

**Primary Dependencies**: `@openagent/ai` itself (workspace package); `effect` ^3.22.6 and `@effect/platform*` (existing, unchanged); consumers: `apps/sidecar` via `@openagent/ai`, `@openagent/ai/providers`, `@openagent/ai/testing`

**Storage**: N/A — the package persists nothing; models are plain serializable records; credentials resolve lazily at request time inside redacted `Secret` wrappers (no new storage, no token retention)

**Testing**: `bun run typecheck` (workspace), `bun run lint` (constitution AST checks), `bun test packages/ai` (baseline 59 pass / 0 fail, 515 expects, 21 files), `bun --cwd apps/sidecar test` (consumer oracle), `bun run --cwd packages/ai build:types` + root-no-effect boundary tests; all offline/deterministic, no live credentials (Core VI). No cargo/Tauri gates: no Rust or desktop surface changes.

**Target Platform**: Bun/Node backend process (sidecar on `127.0.0.1:0`); package itself platform-neutral TypeScript executed only inside the sidecar runtime

**Project Type**: Workspace AI SDK package (`packages/ai`) consumed by the Bun sidecar (`apps/sidecar`); backend-only feature with zero frontend impact (spec Frontend Architecture Impact)

**Performance Goals**: No new numeric budget (clarify Q3=A): pass rule is existing deterministic fixture suites and any recorded baselines passing unchanged; zero leaked subscriptions/handles after stream cancel/close cycles (FE13/AI04 fixtures)

**Constraints**: Core II invariants (UI-agnostic, dual surface zero Effect leakage at root, schema-first contracts, fail-fast `AIError`, option precedence, redacted `Secret`); Core III (`async`/`await` outside Effect internals, unknown-narrowed structured errors, zero `any`); Core VIII (one canonical contract source, explicit entry points, ingress-only validation, pure transitions, DI ports, no cycles, no speculative sharing); behavior preserved except FR-006-required surface corrections with same-effort sidecar updates; intent-only comments and non-author hand-written review (clarify Q1/Q2); offline deterministic CI only

**Scale/Scope**: `packages/ai/src` (~44 files: `core/`, `runtime/`, `registry/`, `providers/`, `apis/`, `testing/`, entry files) plus conditional import-only adaptations in `apps/sidecar/src`; explicit exclusions per spec Scope Boundaries (no new features/providers/capabilities, no desktop/Rust/UI changes, no speculative redesigns)

## Constitution Check

*GATE: Must pass before Phase 0 research and be re-checked post-design. Any violation or justified exception MUST be recorded in Complexity Tracking (and Visual Deviation Register for visual/accessibility variances).*

| Principle Group | Pre-Research Assessment | Post-Design Review |
|---|---|---|
| **Core I–II (Process Topology, Sidecar Authority & `@openagent/ai` Invariants)** | PASS — Package remains executed only inside the Bun sidecar; audit confirms zero UI/DOM/Tauri imports in `packages/ai`, root surface already Promise-only with an existing root-no-effect boundary test, and all six export-map entries declared/classified in `docs/architecture/contracts.json`. No execution-boundary shift proposed. | PASS — `contracts/public-surface.md` freezes all six entries with leak guarantees (root zero-Effect, `/internal` package-only, desktop zero-import); research R-02 retains entries, so no new boundary or naming violation arises. |
| **Core III & V (ES6+/TS Strict, Async Errors, Rust Shell Safety)** | PASS with one tracked cleanup item — Baseline grep found zero `var`/`require`/`.then()`/`any`/TODO/generated markers in `packages/ai/src`; strict TS + lint already enforced. Residual best-effort `.catch(() => ...)` cleanup sites (sse cancel, iterator return, error-body read) are inventoried under research R-03 and either restructured or recorded as a justified exception below — not waived silently. Core V (Rust) untouched: no `src-tauri` changes. Cargo gates are a verified no-op for every slice that touches zero files under `apps/desktop/src-tauri` (confirmed by per-slice `git status` scope); they run in full only if a slice ever touches the shell. | PASS — R-03 disposition per site (restructure where semantics identical; residual no-op cleanup as Complexity Tracking exception #1) keeps Core III's structured-cleanup rule satisfied without behavior change; no Rust gate in scope by boundary fact. |
| **Core IV & Frontend I–III (Design System First, Reusability, UI/UX Consistency)** | NOT APPLICABLE — Backend-only package refactor; no UI surface, component, token, or theme work is touched. Boundary examined: `packages/` must stay UI-agnostic (Core II), desktop imports none of it (lint-enforced). No Astryx contract can arise. | NOT APPLICABLE — Confirmed post-design: no component contracts, no visual references, Visual Deviation Register = None (see Frontend System Design). |
| **Frontend IV–VI (Architectural Integrity, WCAG 2.2 AA Accessibility, Performance & Stability)** | NOT APPLICABLE for accessibility/UI-state rows — no visible state, keyboard/focus, contrast, or scaling surface exists. Performance/stability rows PASS by clarify Q3 rule: fixture suites + baselines unchanged, deterministic stream cleanup preserved (FE13/AI04/AI16 fixtures). | NOT APPLICABLE (accessibility) / PASS (stability) — quickstart Step 2 re-runs cancel/close fixture cycles each slice; no motion, layout, or rendering surface in scope, so no contrast/focus/scaling checks can arise. |
| **Core VI–VII & Frontend VII–X (Vertical Slices, RADIO/Matrix, Actual Runtime Verification, Evidence & Docs)** | PASS — Six vertical slices in dependency order, each required green on typecheck/lint/fixtures (R-04); 33-ID matrix authored at specification (12 Applicable / 3 Already Satisfied / 18 Not Applicable) with SC-linked automated checks; baseline evidence recorded (research R-06), no preview-only claims. Desktop runtime verification is not applicable by boundary (no UI/IPC/wire change) — traced in spec Frontend Architecture Impact rather than waived. | PASS — RADIO evidence completed below (backend-only form); quickstart defines revision-scoped evidence commands per slice and matrix closure (SC-006); no environmental blocker is being disguised — suites run offline deterministically in this workspace. |
| **Core VIII (Modular Architecture & Separation of Concerns)** | CONDITIONAL PASS with named remediation — Module/entry-point structure is sound (declared export map, sidecar respects boundaries), but audit found one structural violation class: 39 duplicated type names between `public-types.ts` and schema-derived `core/` types (single-contract-source breach). Research R-01 provides the remediation design (canonical derivation + drift tests) with no unjustified exception; slices 1–2 execute it. Dependency direction preserved: `core/` ← `registry`/`apis`/`providers` ← `runtime` ← entry surfaces; no cycles introduced. | PASS — Data model makes canonical-source, mirror, and drift-test rules explicit per contract; contracts/public-surface.md forbids deep imports and unjustified duplicates at delivery (SC-001/SC-003 audits in quickstart Step 3). No file-split-only "modularization": decomposition only where a responsibility boundary is clarified (FR-004). |

**Gate result**: PASS to proceed — no unjustified violations. One justified exception tracked in Complexity Tracking (residual no-op cleanup catches, R-03). Core VIII duplication is a remediation item with an approved design (R-01), not an exception.

## Project Structure

### Documentation (this feature)

```text
specs/012-packages-constitution-refactor/
├── plan.md              # This file (/speckit-plan command output)
├── research.md          # Phase 0 output (/speckit-plan command)
├── data-model.md        # Phase 1 output (/speckit-plan command)
├── quickstart.md        # Phase 1 output (/speckit-plan command)
├── contracts/           # Phase 1 output (/speckit-plan command)
│   └── public-surface.md
├── concept-inventory.md      # Implementation artifact (tasks T003/T005/T023, updated per slice)
├── handwritten-checklist.md  # Implementation artifact (task T004, review gate T022/T036)
├── handwritten-review.md     # Implementation artifact (tasks T022/T036 review records)
└── tasks.md             # Phase 2 output (/speckit-tasks command - NOT created by /speckit-plan)
```

### Source Code (repository root)

```text
packages/ai/             # Affected: schema-first AI SDK & offline fixture tests (core/, runtime/, registry/, providers/, apis/, testing/, entry files)
apps/sidecar/src/        # Conditionally affected: import/public-surface adaptations only (FR-006), no behavior changes
apps/desktop/src/        # Not affected: zero @openagent/ai imports by rule; no UI/IPC/wire changes
apps/desktop/src-tauri/  # Not affected: no shell, IPC, or SecretStore changes
docs/                    # Architecture catalog, coverage matrix (012 rows), contracts.json if a surface correction requires reclassification
```

**Structure Decision**: Work stays inside the existing module areas — no new top-level modules, no cross-package moves. Slice order follows dependency direction toward stable contracts (research R-04): (1) `packages/ai/src/core/` contracts/schemas, (2) public surfaces and type sourcing (`packages/ai/src/public-types.ts`, `index.ts`, `effect.ts`, `packages/ai/test/types/` drift tests), (3) `packages/ai/src/registry/` + `packages/ai/src/providers/`, (4) `packages/ai/src/apis/`, (5) `packages/ai/src/runtime/`, (6) `apps/sidecar/src/` import adaptations only if slice 2 corrections require them, plus `docs/architecture-coverage.md` closure. Module responsibilities, owners, entry points, and non-responsibilities are recorded per module in data-model.md; dependency direction remains presentation-free (domain → contracts), with adapters at entry-point edges (promise-client/effect-client, executor).

## Frontend System Design and Decisions

Backend-only feature. The spec's Frontend Architecture Impact traces the examined boundaries (sidecar-only consumption, unchanged wire/error behavior, no visible state); this section records the plan-level evidence in RADIO form.

### RADIO Design Evidence

| Dimension | Required Design Evidence |
|---|---|
| **Requirements** | FR-001–FR-009 mapped to SC-001–SC-006 (spec); failure/cancellation states preserved (non-AIError failures normalize to structured errors, cancelled streams clean up deterministically — pinned by FE08/FE13/AI04/AI16 fixtures); no WCAG criterion arises (no UI surface); measurable outcomes are SC-001 zero audit violations, SC-002 suites green, SC-003 zero unmapped concepts, SC-004 non-author hand-written gate, SC-005 sidecar boundary, SC-006 matrix completeness |
| **Architecture** | Dependency direction `core/` (contracts/schemas) ← `registry/`, `apis/`, `providers/` (composition + lowering) ← `runtime/` (executor, tool loop, Promise/Effect clients) ← entry surfaces (`index.ts`, `effect.ts`, `internal.ts`, `apis.ts`, `providers.ts`, `testing.ts`); sidecar is the sole runtime consumer and the composition edge; no state owner changes — package remains stateless per request, streams owned by callers with deterministic cleanup |
| **Data Model** | data-model.md: Canonical Contract (one source, schema-derived, drift-tested mirrors), Public Surface (six declared specifiers with stability/leak guarantees), Module (responsibility/owner/entry/non-responsibilities), Advanced Concept Inventory (justification or removal); request/stream/tool lifecycles preserved verbatim; nothing persisted |
| **Interface Design** | No UI states exist in this layer. Public interface design = contracts/public-surface.md: root Promise/AsyncIterable surface with zero Effect leakage, `@openagent/ai/effect` service surface, stable `/providers` + `/apis`, fixture `/testing`, advanced-unstable `/internal` (package-only); failure interface unchanged (fail-fast normalized `AIError`); keyboard/focus contracts not applicable (no interactive surface) |
| **Optimizations** | None sought (spec Q3 decision): no new numeric budget; premature optimization is an inventory removal candidate. Measurement plan = existing fixture suites/baselines unchanged per slice (quickstart Steps 1–2); any future budget must name a workload first (Core VII) |

### Design System, Component Contracts & Visual Deviation Register *(when frontend-impacting)*

- **Theme & Token Authority**: Not applicable — no frontend files change; single Astryx authority (`astryx-themes.ts` + Neutral fork) untouched.
- **Reusable Component Contracts**: None — zero UI components used, added, or modified; `packages/` remains UI-agnostic (Core II).
- **Visual Deviation Register**: None — no visual reference exists for this backend-only change and no accessibility-driven variance arises.

### Actual Desktop Runtime Verification Plan *(mandatory when Desktop UI/IPC/runtime is affected)*

- **Supported Runtime Entry Point**: Not applicable — no Desktop UI, IPC, or runtime behavior changes. Verification boundary is the package + sidecar deterministic suites run in this workspace (quickstart Steps 1–2, 5).
- **Browser Preview Boundary**: Noted for the record: Vite browser preview (`isPreview === true`) is non-authoritative for Desktop completion and is not used as evidence anywhere in this feature.
- **Runtime Verification Flows & Blockers**: No Tauri WebView2 flow is in scope because no user-visible behavior changes; environmental blockers: none (offline suites run deterministically here). If slice 2 surface corrections alter any sidecar-visible behavior, FR-006/SC-005 require sidecar-suite proof of identical behavior before closure — mock-only evidence would be recorded as an open gate, not extrapolated.

Record chosen design, alternatives (including reuse), trade-offs, and reasons for rejection in `plan.md` or `research.md`. Link each applicable concept in `docs/architecture-coverage.md` to a decision, owner, contract, and automated verification strategy. Recheck the Constitution Check after design.

Decisions and rejected alternatives are recorded in research.md (R-01 type sourcing, R-02 entry retention, R-03 cleanup catches, R-04 slicing, R-07 validation placement); each Applicable matrix row links its spec criterion (SC-001/SC-002/SC-005) and planned automated check, with delivery evidence to be linked at closure against the delivered revision.

## Complexity Tracking

| Violation / Exception | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| Residual best-effort cleanup catches (research R-03): cancelling an already-closed reader/iterator may reject with a no-op error that current behavior intentionally discards (`apis/shared/sse.ts`, `runtime/stream-transport.ts`, `apis/shared/error-map.ts` body read) | Core III bans silent swallowing, but propagating a provably no-op cleanup rejection would change observable errors (a closed-stream cancel surfacing as request failure), violating FR-006 behavior preservation. Each retained site must be inventoried, proven no-op by existing cancel/close fixtures, and commented with intent-only rationale. | Propagating all cleanup rejections was rejected because it changes user-visible failure behavior for zero diagnostic value; blanket-retaining every `.catch(() => ...)` was rejected because it hides sites that should become structured `try/catch/finally` handling. |
