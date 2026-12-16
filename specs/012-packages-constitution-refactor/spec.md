> **Historical record.** This specification documents work completed before the Phase 9 desktop cutover (2026-12-15). Any React/Astryx/Vite/Tauri desktop presentation it describes was removed from the repository; current governance lives in [AGENTS.md](../AGENTS.md), [docs/frontend-architecture.md](../docs/frontend-architecture.md), and `docs/architecture/*.json`. See [specs/README.md](../README.md) for what remains live.

# Feature Specification: Packages Constitution Refactor

**Feature Branch**: `012-packages-constitution-refactor`

**Created**: 2026-12-12

**Status**: Draft

**Input**: User description: "In the `packages` folder path, the type of code, logic, style of code, and concepts are not aligned with our constitution, so we need to modify them accordingly. The code must look exactly hand-written, and only related advanced concepts should be used."

## Clarifications

### Session 2026-12-12

- Q: Who is allowed to pass the hand-written style review so this feature can be accepted? (SC-004) → A: Any reviewer except the change's author, applying the written hand-written checklist.
- Q: How strict should the comment rules be for code that must look hand-written? (FR-004) → A: Intent-only — keep comments explaining intent, non-obvious decisions, and public-contract behavior; remove comments that merely restate what the next line of code obviously does.
- Q: How will we decide that the refactor caused no performance regression? (NFR-003) → A: Existing deterministic fixture suites and any recorded baselines passing unchanged is the pass rule; no new numeric performance budget is introduced.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Constitution-aligned packages code (Priority: P1)

A maintainer opening any file under `packages/` finds code that follows the project
constitution: modern ESM/TypeScript only, `async`/`await` at the Promise boundary,
typed structured errors, strict typing with no loose escapes, and the SDK invariants
held (UI-agnostic package, dual public surface with no internals leaked into the root
surface, schema-first canonical contracts, fail-fast before network I/O, normalized
errors, layered options with safe caching defaults, lazily-resolved redacted
credentials). Module boundaries are explicit: each module has one responsibility, a
declared public entry point, and dependencies point only toward stable contracts.

**Why this priority**: This is the core request — the constitution is the project's
governing standard, and `packages/` is the foundation every other layer depends on.
Misaligned foundation code propagates confusion into the sidecar and desktop.

**Independent Test**: Can be fully tested by auditing every file under `packages/`
against the constitution checklist (Core Principles II, III, VI, VIII) and confirming
zero open violations, while the existing deterministic test suites still pass.

**Acceptance Scenarios**:

1. **Given** any source file under `packages/`, **When** it is audited against Core Principle III, **Then** it contains no legacy module style, no callback pyramids, no untyped escapes, no silent error swallowing, and every asynchronous boundary uses structured error handling with deterministic cleanup.
2. **Given** the package's root public surface, **When** a consumer imports it, **Then** only the plain Promise/AsyncIterable surface is visible and no internal implementation types leak through it, while the `@openagent/ai/effect` surface retains its full capability.
3. **Given** a canonical contract (request, message, media, stream event, error, usage), **When** its type is needed anywhere, **Then** there is exactly one canonical source for it and any mirrored copy is covered by a drift test.
4. **Given** an unsupported option or modality, **When** a request is prepared, **Then** it fails explicitly before any network activity instead of being silently dropped.

---

### User Story 2 - Hand-written appearance (Priority: P1)

A reader of `packages/` code cannot tell it was machine-produced: naming, idioms,
file organization, and comment habits match the hand-written style of the rest of the
repository. There are no generated-file markers, no boilerplate scaffolding, no
comments that merely narrate the next line, and no copy-pasted blocks that a human
author would have factored or written once.

**Why this priority**: The user explicitly requires the code to look hand-written.
Uniform, human-consistent style is also what makes the constitution alignment in
Story 1 reviewable at a glance instead of only by tooling.

**Independent Test**: Can be verified by a reviewer who is not the change's author
applying a written hand-written-style checklist (naming consistency, comment intent,
absence of generated markers and redundant scaffolding, idiomatic brevity) to every
changed file.

**Acceptance Scenarios**:

1. **Given** any file under `packages/`, **When** it is searched for machine-production traces, **Then** none are found: no "do not edit" generated headers, no narrating comments, no placeholder/TODO scaffolding left behind.
2. **Given** two neighboring modules, **When** their naming and idioms are compared, **Then** they are consistent with each other and with the repository's established hand-written conventions.
3. **Given** a repetitive block, **When** it appears more than once, **Then** it is written once and reused, matching how a human author would factor shared logic.

---

### User Story 3 - Only related advanced concepts (Priority: P2)

Every advanced concept used in `packages/` earns its place by serving a concrete
requirement of the SDK's invariants (schema-first contracts, the dual public surface,
provider/API composition, fail-fast capability discipline, credential safety, or
streaming/tool execution). Concepts that are decorative, speculative, or imported
from unrelated domains are removed and replaced with the plain equivalent that a
human author would reach for first. No new abstraction is added without a current
requirement that a simpler design cannot meet.

**Why this priority**: Advanced concepts that don't serve the domain are the main
source of "machine-generated looking" complexity; removing them is what makes the
code read as deliberate human work. It depends on Story 1's invariant map.

**Independent Test**: Can be verified by an inventory of advanced concepts in
`packages/` where each entry maps to a named invariant or requirement, and every
unmapped concept has been removed or replaced with a passing test suite.

**Acceptance Scenarios**:

1. **Given** the concept inventory for `packages/`, **When** each advanced concept is traced, **Then** every remaining concept names the invariant or requirement it serves.
2. **Given** a removed concept, **When** the package tests run, **Then** all deterministic fixture tests pass unchanged, proving the concept was decorative.
3. **Given** a proposed new abstraction, **When** it has no current requirement, **Then** it is not introduced (no speculative providers, modalities, or shared modules).

---

### User Story 4 - Behavior and consumers preserved (Priority: P2)

Existing consumers of the package (the local sidecar runtime, and any tooling using
the package's test fixtures) keep working exactly as before: same observable
behavior, same streaming and tool-execution semantics, same error shapes. The
refactor changes how the code is written, not what it does.

**Why this priority**: A style/logic alignment that breaks the runtime would force
changes across the whole workspace and destroy the regression oracle (the existing
fixture suites) that proves the alignment is safe.

**Independent Test**: Can be verified by running the package's deterministic fixture
suites and the sidecar suite against the refactored code with zero failures; any
consumer edits are limited to the public-surface adaptations FR-006 permits.

**Acceptance Scenarios**:

1. **Given** the refactored package, **When** a consumer request flows through provider composition, streaming, and tool execution, **Then** the observable events, results, and errors match the pre-refactor behavior.
2. **Given** an interrupted stream or cancelled operation, **When** cleanup runs, **Then** resources are released deterministically exactly as before, with no leaked handles or late writes.
3. **Given** a credential-bearing request, **When** errors or logs are produced, **Then** credentials remain redacted and never appear in diagnostics.

---

### User Story 5 - One canonical contract source (Priority: P3)

Each canonical type in the package has a single authoritative definition derived from
its schema where the constitution requires schema-first contracts. Where a contract
is legitimately mirrored across the dual public surface, the canonical source is
identified and a contract/fixture test proves the copies cannot drift apart silently.

**Why this priority**: Duplicated hand-maintained type mirrors are the highest-risk
alignment gap found in this package; fixing them keeps future hand-written edits
safe. It is separable from Stories 1–3 and can land last.

**Independent Test**: Can be verified by listing every public type, naming its
canonical source, and showing a drift test for each deliberate mirror.

**Acceptance Scenarios**:

1. **Given** a public type on either surface, **When** its definition is traced, **Then** exactly one canonical source exists.
2. **Given** a deliberate mirror across the dual surface, **When** one side changes, **Then** a contract test fails until the other side is updated.

---

### Edge Cases

- **Constitution-mandated complexity vs. simplification**: concepts the constitution itself mandates for this package (schema-first contracts, the dual surface) must not be "simplified away" in the name of hand-written plainness; removing them would violate Core Principle II.
- **Intentionally different idioms**: internal implementation code is constitutionally allowed different async idioms from the public Promise facade; homogenizing them for visual uniformity must not leak internal types into the root surface or change cancellation semantics.
- **File splitting without boundaries**: splitting a large file into smaller files without clarifying responsibility, ownership, or dependency direction is explicitly not an improvement under Core Principle VIII and must not be reported as one.
- **Behavior drift in streaming/tool loops**: reordering or "cleaning up" stream handling can change event order, terminal-state handling, or cleanup timing; fixture suites are the oracle and must catch any drift.
- **Credential handling regression**: touching request preparation risks leaking credentials into third-party downloads, logs, or error text; redaction behavior must be re-verified after any change.
- **Reviewer subjectivity**: "looks hand-written" is judgment-prone; the checklist in Story 2 exists so acceptance is repeatable by a second reviewer, not a vibe. The reviewer must not be the change's author.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: All code under `packages/` MUST satisfy Core Principle II invariants at delivery: strictly UI-agnostic (no UI framework, DOM-only, or native-shell imports), dual public surface with no implementation types leaked into the root surface, schema-first canonical contracts, data-driven provider/API composition with plain serializable models, fail-fast capability discipline normalized to structured errors, strict option layering with safe caching defaults, and lazily-resolved redacted credentials that never leak to third-party destinations.
- **FR-002**: All code under `packages/` MUST satisfy Core Principle III: native ESM and modern language features only (no legacy module style, no callback pyramids); `async`/`await` at every non-internal async boundary; structured error handling where caught values are treated as unknown and narrowed, original context is preserved, silent swallowing is forbidden, and cleanup runs deterministically; strict typing with explicit discriminated unions and zero untyped escapes in public contracts.
- **FR-003**: All code under `packages/` MUST satisfy Core Principle VIII modular architecture: every module has one documented responsibility, an accountable owner, an explicit public entry point, and stated non-responsibilities; consumers must not deep-import internals; dependency direction points only from volatile layers toward stable contracts with no cycles; untrusted data is validated once at ingress and converted to canonical models; state transitions are pure and independently testable; side effects are isolated at explicit boundaries with cancellation and cleanup; shared code is promoted only for a second real consumer.
- **FR-004**: Code under `packages/` MUST read as hand-written: naming, idioms, and organization consistent with the repository's established human conventions; comments follow an intent-only rule — they explain intent, non-obvious decisions, and public-contract behavior, and comments that merely restate what the next line of code obviously does MUST be removed (no line narration, no generated headers, no placeholder scaffolding); repeated logic is written once and reused; file decomposition happens only where a responsibility boundary is clarified.
- **FR-005**: Only advanced concepts explicitly mandated by Constitution v1.5.0 may remain in `packages/`: Core Principle II concepts (dual surface — root plain Promise/AsyncIterable with zero Effect type leakage and the `@openagent/ai/effect` surface with its `AI` service and `RequestExecutor`, Effect Schema / Standard Schema / JSON Schema contracts, `Provider.make`/`Api.make`/`api.with` composition, normalized structured errors, redacted credentials, layered option precedence) and Core Principle VIII concepts (explicit public entry points via export maps, internal-vs-public contract separation, single runtime validation at ingress boundaries, pure state transitions, explicit state machines where transitions are non-trivial, dependency-injection ports). All speculative abstractions, redundant wrappers, downstream defensive re-parsing, and decorative complexity present in the current code MUST be removed (Core Principles VI, VII, VIII; the forward-looking prohibition on introducing new speculative abstractions is FR-007), and all retained logic MUST be implemented in plain, idiomatic, hand-written ESM/TypeScript style per Core Principle III.
- **FR-006**: The refactor MUST preserve observable behavior and the deterministic fixture-test oracle (`TestLLM`, `TestAI`, `compileRequest` per Core Principle VI): all existing package fixture suites pass offline without live credentials, and each delivered slice keeps typecheck, lint, and tests green. Public-surface changes are permitted ONLY where required to satisfy Core Principles II, III, and VIII (e.g. eliminating leaked internal types, enforcing explicit export maps, removing deep imports, separating internal from public contracts); affected consumers in `apps/sidecar` MUST be updated in the same effort with identical observable behavior. No speculative breaking redesigns are permitted.
- **FR-007**: No speculative providers, modalities, abstractions, or shared modules MUST be introduced; every new pattern must identify the current requirement it meets and why a simpler change is insufficient (Core Principles VI–VIII).
- **FR-008**: Each canonical contract MUST have exactly one authoritative source, derived from its schema where schema-first is required; deliberate mirrors across the dual surface MUST be identified as such and covered by drift tests (Core Principle VIII, Single Contract Source).
- **FR-009**: The architecture coverage matrix MUST gain this feature's full 33-ID classification (FE01–FE17, AI01–AI16) at specification, and architecture documentation MUST be updated in the same slice as any boundary or contract change it records (Core Principle VII).

### Non-Functional Requirements *(include applicable frontend, accessibility, performance & security constraints)*

- **NFR-001 (Design System & Component Governance)**: Not applicable — this feature changes no user interface. The binding boundary is Core Principle II's UI-agnostic rule: `packages/` must not gain any UI framework, DOM-only, or presentation dependency as a side effect of the refactor.
- **NFR-002 (Accessibility — WCAG 2.2 AA)**: Not applicable — no interactive surface is added, removed, or modified; there is no keyboard, focus, contrast, or scaling behavior in scope.
- **NFR-003 (Performance, Rendering Stability & Runtime Boundaries)**: No performance regression is acceptable, judged by this pass rule: existing deterministic fixture suites and any recorded baselines must pass unchanged against the refactored code, and no new numeric performance budget is introduced by this feature. Stream/tool cleanup must remain deterministic with no leaked subscriptions, timers, or handles, and credential redaction must be re-verified after any request-preparation change. Verification boundary is the package and sidecar test suites, because no frontend or native-shell surface changes.

### Key Entities *(include if feature involves data or UI contracts)*

- **Canonical Contract**: A schema-defined data shape (request, message, media asset, stream event, structured error, usage) with exactly one authoritative source; other surfaces derive from or mirror it under drift-tested control.
- **Public Surface**: The declared entry points consumers may import — the plain `@openagent/ai` root surface and the `@openagent/ai/effect` surface — each with stated guarantees about what must never leak across them.
- **Module**: A responsibility-owned unit under `packages/` with a public entry point, stated non-responsibilities, and permitted dependency direction.
- **Advanced Concept Inventory**: The enumerated list of advanced techniques present under `packages/`, each annotated with the invariant or requirement that justifies it, or marked for removal.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: 100% of source files under `packages/` pass a constitution audit (Core Principles II, III, VIII checklists) at the delivered revision, with zero open violations.
- **SC-002**: All existing deterministic package fixture suites pass offline with zero failures and no live credentials, and typecheck plus lint are green at the delivered revision.
- **SC-003**: The advanced-concept inventory covers 100% of advanced concepts found under `packages/`; every concept either maps to a named invariant/requirement or is removed, with zero unmapped concepts remaining.
- **SC-004**: A hand-written-style review checklist (naming/idiom consistency, comment intent, zero generated markers, zero placeholder scaffolding, no unjustified duplication) passes on 100% of changed files by a reviewer who is not the author of the change under review. Changed files are strictly those added or modified relative to the pre-feature baseline revision and dirty-file list recorded in task T002.
- **SC-005**: Consumer boundary intact: the sidecar test suite passes against the refactored package; any consumer edits are limited to import/public-surface adaptations required by FR-006, with observable behavior identical to the pre-refactor baseline.
- **SC-006**: `docs/architecture-coverage.md` contains this feature's complete 33-ID classification, and every Applicable ID is linked to a measurable criterion above and a planned automated check.

## Scope Boundaries & Assumptions

- **In Scope**: All source under `packages/` (currently the `@openagent/ai` package: core contracts/schemas, runtime, registry, providers, wire-protocol APIs, public type surfaces, entry points, and its internal test-fixture helpers), aligned to constitution v1.5.0 Core Principles I–III, VI–VIII as applicable to a backend SDK package.
- **Explicitly Excluded / Absent**: No new features, providers, modalities, or public capabilities; no UI, desktop, sidecar-*behavior*, or native-shell changes in this feature — `apps/sidecar` edits are limited to import/public-surface adaptations required by FR-006, and consumer suites remain verification oracles; no speculative breaking redesigns; no speculative abstractions or premature module splits; no fabricated placeholder workflows.
- **Assumptions**: The constitution at `.specify/memory/constitution.md` (v1.5.0) is the governing standard named by the user. The existing deterministic fixture suites are the regression oracle and are expected to pass before the refactor begins (any pre-existing failure is recorded as a baseline, not silently fixed or hidden). Delivery proceeds in vertical slices per module area, each slice independently green (Core Principle VI). One authoritative AI execution runtime and the `@openagent/ai` naming boundary (Core Principle I) remain untouched.

## Frontend Architecture Impact *(mandatory for every feature, including backend-only work)*

- **Impact Summary**: Backend-only change with zero frontend impact, established by tracing these boundaries: (1) the package's public entry points are consumed only by the sidecar runtime — the desktop presentation layer imports none of the package and remains forbidden from doing so; (2) no HTTP/SSE wire contract, provider status, or error shape visible to any user changes — observable behavior is preserved per FR-006, while package entry-point imports consumed by the sidecar may be adapted only where FR-006 permits surface correction; (3) no visible state, latency characteristic, or failure behavior changes — stream/tool semantics are pinned by existing fixture suites; (4) no secrets handling crosses a new boundary. RADIO summary — Requirements: FR-001–FR-009 with SC-001–SC-006; Architecture: module responsibilities and dependency direction per Core Principle VIII, one canonical source per contract (FR-008); Data Model: Key Entities above, no persisted data; Interface Design: public surfaces preserved except FR-006-required corrections, failure behavior (fail-fast, structured errors) preserved; Optimizations: none sought — premature optimization is itself a concept-inventory removal candidate unless a measured budget requires it.
- **Coverage Matrix Entry**: [docs/architecture-coverage.md#012-packages-constitution-refactor](../../docs/architecture-coverage.md)
- **Reuse & Exclusions**: Reuses the existing canonical schemas, deterministic fixtures (`TestLLM`/`TestAI`-style fakes), and contract tests as the verification foundation; confirms zero speculative abstractions, zero new shared modules without a second real consumer, and zero dead or placeholder controls (no UI in scope).

### Catalog Classification (FE01–FE17, AI01–AI16)

Applicable IDs carry a measurable criterion (SC-001/SC-002/SC-005 as noted) and a planned automated check (constitution audit, fixture suites, lint/boundary checks, or sidecar suite) recorded in the coverage matrix.

| ID | Classification | Rationale (boundary fact or criterion) |
|---|---|---|
| FE01 | Applicable | Module boundaries inside `packages/` and the consumer-facing entry points are the subject of the refactor; criterion SC-001, check: boundary/lint assertions + audit. |
| FE02 | Not Applicable | No view mounts, hides, or remounts; the package has no presentation lifecycle. |
| FE03 | Not Applicable | No frontend entity subscriptions; package values are immutable records owned by callers. |
| FE04 | Not Applicable | No visible state exists to flow unidirectionally. |
| FE05 | Not Applicable | No rendering or reconciliation in scope. |
| FE06 | Applicable | Provider/stream payload validation at the SDK ingress is core behavior; criterion SC-002, check: schema/fixture suites. |
| FE07 | Already Satisfied | Prompt-caching options and their precedence are existing guaranteed behavior; check: existing cache fixtures re-run under SC-002. |
| FE08 | Applicable | Abort/cancellation coordination of streams is preserved behavior; criterion SC-002, check: cancellation fixtures. |
| FE09 | Not Applicable | No routes, cold-load paths, or long UI lists. |
| FE10 | Not Applicable | The package persists nothing; models are plain serializable records. |
| FE11 | Not Applicable | No optimistic UI mutations exist in this layer. |
| FE12 | Not Applicable | No work is delegated to a worker or WebView; execution stays in the backend runtime by design (Core Principle I). |
| FE13 | Applicable | Stream/resource cleanup determinism is preserved behavior; criterion SC-002, check: open/cancel/close fixture cycles. |
| FE14 | Not Applicable | No accessible UI surface changes; WCAG criteria cannot arise. |
| FE15 | Applicable | Credential redaction and trust-boundary validation are constitution invariants here; criterion SC-001/SC-002, check: redaction fixtures + audit. |
| FE16 | Applicable | Structured, redacted error diagnostics must remain attributable after refactor; criterion SC-002, check: error-mapping fixtures. |
| FE17 | Applicable | The fixture-first suites are the acceptance oracle for every guarantee; criterion SC-002/SC-005. |
| AI01 | Applicable | SSE/delta parsing and typed stream events are preserved SDK behavior; criterion SC-002, check: split-frame stream fixtures. |
| AI02 | Not Applicable | Presentation batching/backpressure queues are consumer-owned (sidecar/desktop); the SDK yields events lazily and owns no render queue. |
| AI03 | Already Satisfied | Stream event ordering/identity shapes are existing schema guarantees; check: existing ordering fixtures under SC-002. |
| AI04 | Applicable | Tool-loop run lifecycle transitions inside the runtime are preserved; criterion SC-002, check: loop/cancellation fixtures. |
| AI05 | Already Satisfied | Conversation/message canonical model is an existing schema guarantee; check: message fixtures under SC-002. |
| AI06 | Not Applicable | Session/context restoration is owned by the sidecar, outside this package boundary. |
| AI07 | Not Applicable | Concurrent-run isolation is a sidecar runtime concern; the package is stateless per request. |
| AI08 | Applicable | Tool definition/argument validation and execution binding are SDK behavior; criterion SC-002, check: tool fixtures. |
| AI09 | Not Applicable | No editor or file synchronization exists in this package. |
| AI10 | Not Applicable | Terminal execution is sidecar-owned; the package defines tool contracts only. |
| AI11 | Not Applicable | No diff or large-document rendering in scope. |
| AI12 | Not Applicable | Checkpointing/persistence is not an SDK-owned concern; nothing is persisted. |
| AI13 | Not Applicable | External tool discovery is sidecar-owned; the package only models tool definitions. |
| AI14 | Not Applicable | Runtime-readiness projection is a sidecar/desktop concern with no SDK surface change. |
| AI15 | Applicable | Untrusted model/tool content is modeled as data (text/media/tool parts), never instructions to execute; criterion SC-002, check: content/schema fixtures. |
| AI16 | Applicable | Run budgets (token limits, loop bounds) and redacted terminal errors are SDK-enforced behavior; criterion SC-002, check: budget/error fixtures. |
