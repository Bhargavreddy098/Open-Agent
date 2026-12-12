# Implementation Plan: [FEATURE]

**Branch**: `[###-feature-name]` | **Date**: [DATE] | **Spec**: [link]

**Input**: Feature specification from `/specs/[###-feature-name]/spec.md`

**Note**: This template is filled in by the `/speckit-plan` command; its definition describes the execution workflow under Constitution v1.5.0.

## Summary

[Extract from feature spec: primary requirement + technical approach from research + vertical-slice delivery order]

## Technical Context

<!--
  ACTION REQUIRED: Replace the content in this section with the concrete technical details
  for the OpenAgent workspace(s) affected (`packages/ai`, `apps/sidecar`, `apps/desktop`, `apps/desktop/src-tauri`).
-->

**Language/Version**: [e.g., TypeScript 5 (`strict: true`, ESM), React 19, Rust (Tauri v2) or NEEDS CLARIFICATION]

**Primary Dependencies**: [e.g., `@openagent/ai`, `@astryxdesign/core/*`, `@tauri-apps/api`, `Effect` or NEEDS CLARIFICATION]

**Storage**: [if applicable, e.g., OS `SecretStore` keychain, sidecar JSON config, or N/A]

**Testing**: [e.g., `bun run typecheck`, `bun run lint`, `bun test` workspace suites, `cargo fmt/clippy/test`, Tauri WebView2 runtime verification]

**Target Platform**: [e.g., Tauri v2 Windows WebView2 Desktop + Bun sidecar (`127.0.0.1:0`)]

**Project Type**: [e.g., Tauri v2 desktop app (`apps/desktop` + `src-tauri`) + Bun sidecar (`apps/sidecar`) + AI SDK (`packages/ai`)]

**Performance Goals**: [domain-specific measurable budgets, e.g., streaming delta/input latency p95, zero CLS, bounded scroll buffers]

**Constraints**: [e.g., zero `@openagent/ai` in `apps/desktop`, zero raw secrets, exclusive `@astryxdesign/core/*`, WCAG 2.2 AA, offline deterministic CI]

**Scale/Scope**: [affected modules, surfaces, and explicit exclusions]

## Constitution Check

*GATE: Must pass before Phase 0 research and be re-checked post-design. Any violation or justified exception MUST be recorded in Complexity Tracking (and Visual Deviation Register for visual/accessibility variances).*

| Principle Group | Pre-Research Assessment | Post-Design Review |
|---|---|---|
| **Core I–II (Process Topology, Sidecar Authority & `@openagent/ai` Invariants)** | [Verify Bun sidecar execution, localhost auth, and zero-UI/zero-Effect-leak SDK purity] | [Confirm zero forbidden imports or execution boundary shifts] |
| **Core III & V (ES6+/TS Strict, Async Errors, Rust Shell Safety)** | [Verify strict types, `try/catch/finally`, typed IPC `Result`, zero `.unwrap()`/`expect()`/`panic!`] | [Confirm contract & IPC schemas + Rust gate scope] |
| **Core IV & Frontend I–III (Design System First, Reusability, UI/UX Consistency)** | [Verify single Astryx theme authority (`neutralTheme.ts` ejected fork + `astryx-themes.ts`), `@astryxdesign/core/*`, shared `Icons.tsx`, consistent states] | [Confirm documented component contracts, no raw HTML controls/competing libs, no dead UI] |
| **Frontend IV–VI (Architectural Integrity, WCAG 2.2 AA Accessibility, Performance & Stability)** | [Verify single state owners, WCAG 2.2 AA targets, reduced-motion, `200%` scaling, composite-only motion, scroll/stream stability] | [Confirm contrast/focus/scaling checks, Visual Deviation Register (if visual ref exists), and perf budgets] |
| **Core VI–VII & Frontend VII–X (Vertical Slices, RADIO/Matrix, Actual Runtime Verification, Evidence & Docs)** | [Verify vertical slices, 33-concept matrix linkage, planned Tauri runtime verification, canonical doc targets] | [Confirm RADIO completeness, planned Desktop runtime checks (not preview-only), and open-gate tracking] |
| **Core VIII (Modular Architecture & Separation of Concerns)** | [Verify each affected module states its responsibility, owner, public entry point, and non-responsibilities; confirm dependency direction, trust-boundary validation, pure state transitions, and injectable I/O seams] | [Confirm no deep internal imports or cycles, no responsibility duplication, no file-split-only "modularization", and that state machines and contracts are explicitly defined] |

## Project Structure

### Documentation (this feature)

```text
specs/[###-feature]/
├── plan.md              # This file (/speckit-plan command output)
├── research.md          # Phase 0 output (/speckit-plan command)
├── data-model.md        # Phase 1 output (/speckit-plan command)
├── quickstart.md        # Phase 1 output (/speckit-plan command)
├── contracts/           # Phase 1 output (/speckit-plan command)
└── tasks.md             # Phase 2 output (/speckit-tasks command - NOT created by /speckit-plan)
```

### Source Code (repository root)

<!--
  ACTION REQUIRED: Replace the placeholder tree below with the concrete OpenAgent workspace paths
  affected by this feature (e.g., `packages/ai/src/`, `apps/sidecar/src/`, `apps/desktop/src/`, `apps/desktop/src-tauri/src/`).
-->

```text
packages/ai/             # If affected: schema-first AI SDK & offline fixture tests
apps/sidecar/            # If affected: Bun HTTP/SSE runtime, agent harness, provider lifecycle
apps/desktop/src/        # If affected: React + Astryx presentation layer, themes, components, transport
apps/desktop/test/       # If affected: happy-dom/RTL unit & streaming fixture tests
apps/desktop/src-tauri/  # If affected: Rust Tauri v2 shell, IPC, SecretStore, lifecycle
docs/                    # Architecture catalog, coverage matrix, and canonical design docs
```

**Structure Decision**: [Document selected workspaces, module ownership, and dependency direction]

## Frontend System Design and Decisions

Link the feature's shared matrix rows in `docs/architecture-coverage.md`. For features with frontend impact, complete RADIO, Component & Design-System Contracts, Visual Deviation Register (where applicable), and the Actual Desktop Runtime Verification Plan below. For backend-only changes, cite the spec's boundary assessment confirming zero frontend impact.

### RADIO Design Evidence

| Dimension | Required Design Evidence |
|---|---|
| **Requirements** | Workflows, failure/cancellation states, WCAG 2.2 AA criteria, and measurable `SC-*` outcomes |
| **Architecture** | Module dependencies, authoritative state owners, command and event direction, process/sandbox preservation |
| **Data Model** | Entity identities, state transitions, persistence/vault boundaries, and recovery |
| **Interface Design** | UI states (`default`, `hover`, `focus-visible`, `active`, `selected`, `loading`/`aria-busy`, `empty`, `error`, `disabled`, `success`), Astryx composition, shared contracts, keyboard/focus restoration |
| **Optimizations** | Workload, latency/render/scroll budgets, composite-only motion, measurement plan, and justified optimizations |

### Design System, Component Contracts & Visual Deviation Register *(when frontend-impacting)*

- **Theme & Token Authority**: [Confirm single authority in `apps/desktop/src/astryx-themes.ts` / `apps/desktop/src/themes/neutral/neutralTheme.ts` and shared `Icons.tsx`; list any new semantic tokens]
- **Reusable Component Contracts**: [List shared `@astryxdesign/core/*` and OpenAgent composite components used/updated, plus their visual, behavioral, keyboard/focus, and accessibility contracts]
- **Visual Deviation Register**: [Record any accessibility- or native-adaptation-driven variance from visual references, or state "None"]

### Actual Desktop Runtime Verification Plan *(mandatory when Desktop UI/IPC/runtime is affected)*

- **Supported Runtime Entry Point**: [e.g., Tauri v2 `bun run --cwd apps/desktop tauri dev` or release binary connected to authenticated Bun sidecar + deterministic mock upstream]
- **Browser Preview Boundary**: [Explicitly note that Vite browser preview (`isPreview === true`) is non-authoritative for Desktop completion]
- **Runtime Verification Flows & Blockers**: [List end-to-end flows, target viewport sizes, keyboard/accessibility checks, console/page-error assertions, and any environmental blockers that remain open gates if unavailable]

Record chosen design, alternatives (including reuse), trade-offs, and reasons for rejection in `plan.md` or `research.md`. Link each applicable concept in `docs/architecture-coverage.md` to a decision, owner, contract, and automated verification strategy. Recheck the Constitution Check after design.

## Complexity Tracking

> **Fill ONLY if Constitution Check has violations or justified exceptions that must be approved**

| Violation / Exception | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| [e.g., `astryx swizzle` on Component X] | [specific requirement] | [why props, `defineTheme`, and `className` were insufficient] |
| [e.g., Environmental runtime blocker] | [specific limitation] | [how gate remains open and tracked] |
