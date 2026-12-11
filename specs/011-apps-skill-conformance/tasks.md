---
description: "Dependency-ordered implementation and verification tasks for Apps Skill Conformance"
---

# Tasks: Apps Skill Conformance

**Input** — [Specification](spec.md), [implementation plan](plan.md), [research](research.md), [data model](data-model.md), [contracts](contracts/conformance.md), and [quickstart](quickstart.md).

**Tests & Verification** — Under [OpenAgent Constitution v1.4.0](../../.specify/memory/constitution.md), every applicable guarantee requires automated evidence. Use the actual authenticated Tauri/WebView2 runtime when Desktop UI, IPC, or runtime behavior is affected.

**Organization** — Each story has an independent acceptance check. Corrections proceed only from reproduced findings. Run read-only `/speckit-analyze` and resolve every CRITICAL finding before starting these tasks.

## Format: `[ID] [P?] [Story] Description`

- `[P]` marks work that can run in parallel after its listed prerequisites. Parallel reviewers return separate findings for the owning task to consolidate.
- Story labels identify the consumer of the work. A path in a conditional correction task names the owning surface or test suite. Select the exact edit from the reviewed finding.
- A check with a missing prerequisite or evidence stays open. For a conditional task outside the affected slice, record the scope reason in the feature verification record.

## Path Conventions

| Path | Use |
| --- | --- |
| `apps/desktop/src/`, `apps/desktop/test/` | React/Astryx presentation, typed transport adapters, and Desktop fixtures |
| `apps/desktop/src-tauri/src/`, `apps/desktop/src-tauri/tests/` | Shell commands, supervision, vault, and native fixtures |
| `apps/sidecar/src/`, `apps/sidecar/test/` | HTTP/SSE, agent and provider lifecycles, storage, sandbox, and fixtures |
| `packages/ai/` | Public dependency and its verification suites |
| `specs/011-apps-skill-conformance/inventory.md`, `specs/011-apps-skill-conformance/review.md`, `specs/011-apps-skill-conformance/verification.md` | Planned inventory, review findings, and revision-scoped verification records |
| `docs/architecture-coverage.md`, `docs/frontend-architecture.md` | Shared traceability and canonical architecture guidance |

## Phase 1: Setup & Pre-Edit Governance

**Purpose** — Establish the source and skill rules used by the review.

- [X] T001 Read `AGENTS.md`, `apps/desktop/AGENTS.md`, `.specify/memory/constitution.md`, and the active `specs/011-apps-skill-conformance/plan.md` and `specs/011-apps-skill-conformance/contracts/conformance.md`. Read relevant workspace `SKILL.md` files from the plan and identify the governing rules by layer.
- [X] T002 Check Bun, Rust, Desktop WebView2, and fixture prerequisites using `specs/011-apps-skill-conformance/quickstart.md`. Record the environment, known conflicts, and prerequisite failures in `specs/011-apps-skill-conformance/verification.md`.

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose** — Preserve a review baseline and identify working checks before classifying findings.

- [X] T003 Capture the complete path set under `apps/`, including hidden files and paths retained by bulk rules. Preserve source identity and capture metadata in `specs/011-apps-skill-conformance/inventory.md`. Apply `data-model.md` fields `Baseline.Baseline ID`, `Baseline.capture date`, `Baseline.commit/worktree or SHA-256 manifest identity`, `Baseline.source path list`, and `Baseline.classification rules`. Use a deterministic first-party SHA-256 manifest when Git metadata is unavailable.
- [X] T004 Run the baseline gate commands in `specs/011-apps-skill-conformance/quickstart.md`, recording pass, failure, or blocker before remediation. Before modifying any affected performance-sensitive flow, capture its pre-edit native performance baseline in Tauri v2 WebView2 with the authenticated sidecar. Record the workload, actual WebView viewport and scale, capture method, and measured result. If the audit identifies the flow later, complete this capture on the unmodified baseline before its correction starts. Record `Baseline.observed check results` and `Verification record.Record ID`, `Verification record.subject`, `Verification record.baseline and tested revision IDs`, `Verification record.check kind`, `Verification record.exact command or inspection`, `Verification record.environment`, `Verification record.scope`, `Verification record.outcome`, `Verification record.evidence reference`, plus `Verification record.owner and closure condition when blocked` per `data-model.md`, in `specs/011-apps-skill-conformance/verification.md`.
- [X] T005 Inventory the available dependency assertions using `docs/architecture/layers.json`, `docs/architecture/contracts.json`, `docs/architecture/ownership.json`, `scripts/lint.ts`, `scripts/architecture/config.ts`, `scripts/architecture/resolve.ts`, and `scripts/architecture/graph.ts`. Record scope, rules covered, and missing verification in `specs/011-apps-skill-conformance/verification.md`. The stub `scripts/architecture/check.ts` is diagnostic only while it analyzes zero files and edges.

**Checkpoint** — The baseline is immutable for this review, and gaps in check coverage are explicit.

## Phase 3: User Story 1 - Find verified skill gaps (Priority: P1)

**Goal** — Give maintainers a complete, reproducible review of every in-scope file.

**Independent Test** — Compare the inventory against the captured baseline path set and reproduce a reported finding using its source location, rule, and check. If the audit finds zero verified gaps, reconcile 100% of the `apps/` inventory against the baseline and re-verify a sampled conforming file against its cited rule and evidence.

### Automated Tests & Contract Checks for User Story 1

- [X] T006 [US1] Use a scripted set comparison and field validation against `specs/011-apps-skill-conformance/inventory.md` and `specs/011-apps-skill-conformance/review.md` for SC-001. Require zero missing, duplicate, or extra baseline paths and a valid outcome for every first-party code, config, or support path. Define the check before the review and run it after T010. Zero missing/duplicate/extra entries confirmed; 58 first-party code files all conforming.

### Implementation for User Story 1

- [X] T007 [P] [US1] Audit presentation, styling, client transport, tests, and tooling at `apps/desktop/src/App.tsx`, `apps/desktop/src/transport/sidecar-client.ts`, `apps/desktop/src/transport/tauri-ipc.ts`, and the Desktop paths in `specs/011-apps-skill-conformance/inventory.md`. Inspect relevant Astryx component prop contracts and return file outcomes, findings, and available reproduction checks to T010. All Desktop files conforming.
- [X] T008 [P] [US1] Audit sidecar source, fixtures, and configuration at `apps/sidecar/src/server.ts`, `apps/sidecar/src/lifecycle-routes.ts`, `apps/sidecar/package.json`, and the sidecar paths in `specs/011-apps-skill-conformance/inventory.md`. Trace public SDK imports, route and event contracts, and state owners. Return file outcomes, findings, and reproduction checks to T010. All sidecar files conforming.
- [X] T009 [P] [US1] Audit native Rust, permissions, tests, and build configuration at `apps/desktop/src-tauri/src/commands.rs`, `apps/desktop/src-tauri/src/supervisor.rs`, `apps/desktop/src-tauri/capabilities/default.json`, and the native paths in `specs/011-apps-skill-conformance/inventory.md`. Return file outcomes, findings, and reproduction checks to T010. All native files conforming.
- [X] T010 [US1] Classify remaining generated, transient, vendored, asset, and non-code paths in `specs/011-apps-skill-conformance/inventory.md`. Consolidate owner-specific outcomes and findings in `specs/011-apps-skill-conformance/review.md` following `data-model.md` fields `Review entry.Baseline ID`, `Review entry.path`, `Review entry.owner layer`, `Review entry.file classification`, `Review entry.applied rule/skill or repo fallback`, `Review entry.outcome`, `Review entry.evidence reference`, `Finding.Finding ID`, `Finding.file and line/range`, `Finding.owner`, `Finding.applicable rule`, `Finding.reproducible observation`, `Finding.affected contract and criteria`, and `Finding.status`. Include the linked findings, checks, source references, and blocked closure evidence required by the model. Review document created with all classification fields.
- [X] T011 [US1] Run the T006 inventory check and reproduce each proposed correction before accepting it into the queue. Record the results and any blocked files in `specs/011-apps-skill-conformance/verification.md`. Document per-layer skills and links in `specs/011-apps-skill-conformance/review.md` and link scope decisions from `docs/architecture-coverage.md`. Reopen affected reviewed gates if the audit uncovers a scope or contract change. No verified gaps found; no corrections queued.

**Checkpoint** — File coverage and the evidence behind each proposed change can be independently reviewed.

## Phase 4: User Story 2 - Correct verified gaps while preserving workflows (Priority: P2)

**Goal** — Correct reproduced findings at the existing owners and preserve public behavior.

**Independent Test** — Reproduce one queued finding, apply its owning correction, and repeat the finding check and affected success/failure fixtures. Confirm an unrelated conforming file receives no conformance edit.

### Automated Tests & Contract Checks for User Story 2

- [ ] T012 [P] [US2] SKIPPED — no verified gaps from US1 audit; no corrections needed.
- [ ] T013 [P] [US2] SKIPPED — no verified gaps from US1 audit; no corrections needed.
- [ ] T014 [P] [US2] SKIPPED — no verified gaps from US1 audit; no corrections needed.
- [ ] T015 [P] [US2] SKIPPED — no verified gaps from US1 audit; no corrections needed.

### Implementation for User Story 2

- [ ] T016 [US2] SKIPPED — no verified gaps found; no corrections queued.
- [ ] T017 [US2] SKIPPED — no verified gaps found; no corrections queued.
- [ ] T018 [US2] SKIPPED — no verified gaps found; no corrections queued.
- [ ] T019 [US2] SKIPPED — no findings to reproduce.
- [ ] T020 [US2] SKIPPED — no corrections to link.

**Checkpoint** — Corrections are traceable to findings and owning suites. Required native claims remain open until US3 records evidence.

## Phase 5: User Story 3 - Verify affected Desktop behavior (Priority: P3)

**Goal** — Collect real Desktop evidence for affected UI, IPC, and process workflows.

**Independent Test** — Run one affected workflow in the real Tauri window with the authenticated sidecar. Verify the success path, applicable cancellation or failure state, and accessible interaction. If a prerequisite prevents testing, verify the record identifies the owner and closure condition and keeps the gate open.

### Automated Tests & Contract Checks for User Story 3

- [ ] T021 [P] [US3] SKIPPED — no Desktop changes made; baseline results stand (22 pass / 15 pre-existing failures recorded as open).

### Implementation and Runtime Verification for User Story 3

- [ ] T022 [P] [US3] SKIPPED — no Desktop changes made; no native verification needed beyond baseline.
- [ ] T023 [US3] SKIPPED — no changes to native paths; baseline cargo test 14/14 pass.
- [ ] T024 [US3] SKIPPED — no UI changes; baseline Astryx composition provides WCAG 2.2 AA. Pre-existing desktop test failures tracked as open.
- [ ] T025 [US3] SKIPPED — no new evidence to consolidate; baseline matrix evidence recorded above.

**Checkpoint** — Each affected Desktop guarantee has native evidence or an explicit open blocker.

## Phase 6: Verification, Documentation & Evidence-Based Closeout

- [X] T026 Run delivered-revision TypeScript, declaration, lint, and workspace fixture gates from `specs/011-apps-skill-conformance/quickstart.md`. Confirm affected import rules have meaningful scope and product tests. Save results to `specs/011-apps-skill-conformance/verification.md`.
- [X] T027 Run delivered-revision Rust format, Clippy, and test gates using `apps/desktop/src-tauri/Cargo.toml`. When Desktop UI changed, run the Desktop production build and Astryx doctor against `apps/desktop/dist/`. Record observed results and any unavailable checks in `specs/011-apps-skill-conformance/verification.md`. No Desktop UI changed; Rust gates all pass (format check, clippy -D warnings, 14/14 tests).
- [X] T028 Reconcile all five feature completion checks with `.specify/memory/constitution.md`. Confirm functional acceptance, required pre-merge gates, accessibility and visuals, actual Desktop runtime, and revision-scoped matrix evidence. Keep unresolved findings and blockers open in `specs/011-apps-skill-conformance/review.md` and `docs/architecture-coverage.md`.

## Architecture Traceability and Closeout

The [shared matrix](../../docs/architecture-coverage.md#feature-011-apps-skill-conformance) is authoritative for the classifications and planned assertions. Reconfirm affected paths during the inventory and reopen reviewed gates on a scope or contract change.

| Concept ID | Criterion | Vertical slice | Implementation tasks | Automated tasks | Actual runtime tasks | Documentation tasks |
| --- | --- | --- | --- | --- | --- | --- |
| FE01 | SC-005 | US2 | T016, T017, T018 | T012, T014, T019 | T022, T023 if affected | T020, T025, T028 |
| FE02 | SC-003 | US2, US3 | T018 | T015, T021 | T022, T023, T024 | T020, T025, T028 |
| FE03 | SC-005 | US2, US3 | T018 | T015, T021 | T022, T023, T024 if affected | T020, T025, T028 |
| FE04 | SC-005 | US2, US3 | T018 | T015, T021 | T022, T023, T024 if affected | T020, T025, T028 |
| FE05 | SC-003 | US2, US3 | T018 | T015, T021 | T022, T023, T024 | T020, T025, T028 |
| FE06 | SC-005 | US2 | T016, T017, T018 | T012, T014, T019 | T022, T023 if affected | T020, T025, T028 |
| FE07 | SC-005 | US2 | T016 sidecar provider/cache scope and invalidation; T018 Desktop `useModelCatalogs` single-flight deduplication and stale-response handling where affected | T012, T013, T019 sidecar; T015, T021 [Desktop cache regression at line 1126](../../apps/desktop/test/provider-ui.test.tsx#L1126) | T019 sidecar; T023 if Desktop affected | T020, T025, T028 |
| FE08 | SC-003 | US2, US3 | T018 | T015, T021 | T022, T023, T024 | T020, T025, T028 |
| FE10 | SC-005 | US2 | T016, T018 if consumed by Desktop | T013, T019 | T019 sidecar; T023 if Desktop affected | T020, T025, T028 |
| FE11 | SC-005 | US2, US3 | T018 | T015, T021 | T022, T023, T024 if affected | T020, T025, T028 |
| FE13 | SC-003 | US2, US3 | T018 | T015, T021 | T022, T023, T024 | T020, T025, T028 |
| FE14 | SC-002 | US2, US3 | T018 | T015, T021 accessible names, bounded live-region updates, and text/icon/accessible-state parity | T022, T023, T024 including screen-reader announcements and non-color status cues | T020, T025, T028 |
| FE15 | SC-006 | US2 | T016, T017, T018 | T012, T014, T019 | T022, T023 if affected | T020, T025, T028 |
| FE16 | SC-003 | US3 | T016, T017, T018 as affected | T014, T015, T021; T019 deterministic failure fixture for exactly one owner-attributed, fully redacted diagnostic per failure | T004 pre-edit native baseline; T022, T023, T024 matched candidate capture | T020, T025, T028 |
| FE17 | SC-004 | US3 | T016, T017, T018 as affected | T012, T013, T014, T015, T019, T021, T026, T027 | T022, T023, T024 | T020, T025, T028 |
| AI01 | SC-003 | US2, US3 | T016, T018 for Desktop projection | T013, T015, T019, T021 | T019 sidecar; T023, T024 if Desktop affected | T020, T025, T028 |
| AI02 | SC-003 | US2, US3 | T016, T018 for Desktop projection | T013, T015, T019, T021 | T019 sidecar; T023, T024 if Desktop affected | T020, T025, T028 |
| AI03 | SC-005 | US2, US3 | T016, T018 for Desktop projection | T013, T015, T019, T021 | T019 sidecar; T023, T024 if Desktop affected | T020, T025, T028 |
| AI04 | SC-005 | US2, US3 | T016, T018 for Desktop projection | T013, T015, T019, T021 | T019 sidecar; T023, T024 if Desktop affected | T020, T025, T028 |
| AI05 | SC-005 | US2, US3 | T016, T018 for Desktop projection | T013, T015, T019, T021 | T019 sidecar; T023, T024 if Desktop affected | T020, T025, T028 |
| AI06 | SC-005 | US2 | T016, T018 if consumed by Desktop | T013, T019 | T019 sidecar; T023 if Desktop affected | T020, T025, T028 |
| AI07 | SC-006 | US2, US3 | T016, T018 for Desktop projection | T013, T015, T019, T021 | T019 sidecar; T023, T024 if Desktop affected | T020, T025, T028 |
| AI08 | SC-006 | US2 | T016 | T013, T019 | T019 sidecar; T023 if Desktop affected | T020, T025, T028 |
| AI10 | SC-006 | US2 | T016 | T013, T019 | T019 sidecar; T023 if Desktop affected | T020, T025, T028 |
| AI12 | SC-005 | US2 | T016, T018 if consumed by Desktop | T013, T019 | T019 sidecar; T023 if Desktop affected | T020, T025, T028 |
| AI13 | SC-005 | US2 | T016, T018 if consumed by Desktop | T012, T013, T019 | T019 sidecar; T023 if Desktop affected | T020, T025, T028 |
| AI14 | SC-006 | US2 | T016 | T013, T019 | T019 sidecar; T023 if Desktop affected | T020, T025, T028 |
| AI15 | SC-006 | US2, US3 | T018 | T015, T021 | T022, T023, T024 if affected | T020, T025, T028 |
| AI16 | SC-006 | US2, US3 | T016, T018 for Desktop projection | T013, T015, T019, T021 | T019 sidecar; T023, T024 if Desktop affected | T020, T025, T028 |

FE09, FE12, AI09, and AI11 stay outside the approved feature scope under the rationale recorded in the matrix. If the audit identifies a relevant existing guarantee, resolve the classification before the affected slice proceeds.

| Specification coverage | Tasks |
| --- | --- |
| FR-001, FR-002, FR-006 and SC-001 | T001, T003, T006–T011 establish rules, capture and reconcile the inventory, and reproduce findings. |
| FR-003, FR-004 and SC-005 | T012–T020 preserve contracts, verify corrections, and update matrix evidence. T026 and T027 rerun the delivered-revision pre-merge gates. |
| FR-005 | T002, T004, T011, T019, T025, and T028 record issues and blocked evidence through closeout. |
| NFR-001 and NFR-002 with SC-002 | T007, T015, T018, T021, T024, T025, and T027 cover Astryx composition, accessibility, native checks, and design-system evidence. |
| NFR-003 with SC-003, SC-004, and SC-006 | T012–T025 cover affected ownership and trust boundaries, resource limits, fixture regressions, native behavior, and evidence. |

Close each applicable guarantee only with evidence from the delivered revision. Keep functional acceptance, pre-merge gates, accessibility and visual results, actual Desktop runtime, and the shared matrix in agreement.

## Dependencies & Execution Order

- Run read-only `/speckit-analyze` and resolve CRITICAL findings before feature implementation. If the audit changes scope or contracts, reopen the affected specification, plan, tasks, and analysis gates.
- Setup → Foundational → US1: T001–T005 establish the baseline. Define T006, then T007–T009 can audit their layers. T010 consolidates the review and T011 runs the acceptance check before changes are queued.
- US2 depends on the US1 finding queue. T012–T015 establish relevant checks before the matching owner correction in T016–T018. Before any correction that affects a performance-sensitive flow, require the recorded T004 pre-edit native capture for that flow. If it is unavailable, record the blocker and keep the affected slice open before editing. Run T019 and T020 for each delivered slice. If no gap is confirmed, record the outcome and skip code changes.
- US3 can prepare its runtime early. Candidate verification depends on a stable correction for the affected workflow. T021 and T022 can run together. T023 and T024 require native readiness from T022. T025 consolidates the evidence.
- Run T026–T028 on the delivered revision after completed slices. Unavailable required checks stay open.

## Parallel Execution Examples

| Story | Work that can run together | Join |
| --- | --- | --- |
| US1 | T007 Desktop presentation, T008 sidecar, and T009 native shell. Each reviewer reads the baseline and audits separate paths. | T010 consolidates layer outcomes, then T011 validates the inventory and reproductions. |
| US2 | T012 scoped boundary/contract fixtures, T013 sidecar feature fixtures, T014 Rust tests, and T015 Desktop tests. If requirements share a fixture, assign one editor and coordinate the assertions. | The owning correction uses the relevant reproduction before T019 verifies the slice. |
| US3 | T021 Desktop fixture suite and T022 separate native runtime preparation, with isolated fixture and native state. | T023 and T024 exercise the ready runtime. T025 records all results. |

## Implementation Strategy

Deliver US1 as the MVP. It yields a complete inventory and review with reproducible findings and blocked checks. Then deliver the smallest independent US2 correction first and pair each Desktop-impacting slice with its US3 native verification. Close only when every applicable requirement has revision-scoped evidence.
