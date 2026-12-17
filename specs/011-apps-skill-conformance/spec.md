> **Historical record.** This specification documents work completed before the Phase 9 desktop cutover (2026-12-15). Any React/Astryx/Vite/Tauri desktop presentation it describes was removed from the repository; current governance lives in [AGENTS.md](../AGENTS.md), [docs/frontend-architecture.md](../docs/frontend-architecture.md), and `docs/architecture/*.json`. See [specs/README.md](../README.md) for what remains live.

# Feature Specification: Apps Skill Conformance

**Feature Branch**: No branch created

**Created**: 2026-12-11

**Status**: Draft

**Input**: Review all files under `apps/` against the applicable workspace skills and correct verified gaps.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Find verified skill gaps (Priority: P1)

As a maintainer, I can see which files were reviewed, which rules apply, and where code needs attention.

**Why this priority**: A complete inventory makes it possible to distinguish proven gaps from differences in personal style.

**Independent Test**: Compare the inventory with the files under `apps/` at the review baseline, then reproduce one recorded finding using its referenced rule and evidence. If the audit finds zero verified gaps, reconcile 100% of the `apps/` inventory against the baseline and re-verify a sampled conforming file against its cited rule and evidence.

**Acceptance Scenarios**:

1. **Given** the files present at the review baseline, **When** the review finishes, **Then** each file has a recorded classification and each in-scope file has a review outcome.
2. **Given** a reported gap, **When** a reviewer opens it, **Then** they can locate the file and code, identify the applicable rule, and repeat the check that demonstrated the gap.

### User Story 2 - Correct verified gaps while preserving workflows (Priority: P2)

As a contributor, I can correct verified gaps in small changes while preserving supported behavior, data, and contracts.

**Why this priority**: A conformance change should leave supported user workflows usable and predictable.

**Independent Test**: Correct one verified finding in one layer, repeat its check, and run the relevant passing baseline workflows and failure cases.

**Acceptance Scenarios**:

1. **Given** a verified gap, **When** it is corrected, **Then** its conformance check passes and the affected contracts and regression checks still pass.
2. **Given** a file that conforms, **When** its review closes, **Then** there is evidence of the review and no conformance edit to that file.

### User Story 3 - Verify affected Desktop behavior (Priority: P3)

As a Desktop user, I can still complete affected chat and settings workflows after the cleanup, including when an operation fails. Existing approval decisions retain their supported behavior at the sidecar boundary.

**Why this priority**: Local UI fixtures cover part of the experience. Native process and accessibility behavior also need verification.

**Independent Test**: Run the affected workflow in the supported Desktop runtime with the authenticated sidecar and exercise its success, cancellation, and relevant failure paths.

**Acceptance Scenarios**:

1. **Given** an affected workflow, **When** I complete it by keyboard in the supported Desktop runtime, **Then** its outcome, focus, and status feedback meet the documented contract.
2. **Given** a required runtime check cannot run, **When** the slice is reviewed, **Then** the record shows the blocker and the required check remains open.

### Edge Cases

- Generated files, lockfiles, assets, and historical output receive an inventory entry. A generated-code gap traces back to the owning source or generator.
- Where no local skill covers a topic, document the gap and cite the established repository pattern used for assessment.
- A failed baseline check is recorded before remediation so existing failures and regressions can be evaluated independently.
- Interrupted streams, late events after cancellation, rejected credentials, denied approvals, and failed shutdown must preserve the documented terminal state and cleanup behavior where those flows are affected.
- Affected surfaces are checked at 200% text scale, with reduced motion, and at the configured startup window and documented reference sizes. Record the tested sizes because the shell configuration declares no minimum.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The review MUST inventory every file present under `apps/` at the baseline, classifying it as first-party code, code-bearing configuration or support, generated or vendored output, dependency or transient build output, or non-code. Bulk output directories MAY be classified by path rule with the covered paths retained in the inventory.
- **FR-002**: Every first-party code and code-bearing configuration or support file MUST have an outcome of conforming, verified gap, or blocked. The review MUST cite the applicable local skill and repository rule, or record the absence of a matching skill and cite the established pattern. A verified gap MUST include a file location, observable evidence, and verification method. A blocked item MUST include a reason and closure condition.
- **FR-003**: Each correction MUST trace to a verified finding and use the existing owner and contracts. Supported workflows, public interfaces, data formats, and authorization outcomes MUST be preserved except where an existing binding rule establishes the expected correction.
- **FR-004**: Each slice MUST capture relevant baseline behavior, rerun its finding checks and affected regression checks, and record the revision, method, scope, and result. Existing fixture coverage MUST be reused where it proves the guarantee.
- **FR-005**: Review results MUST record unresolved findings, blocked files, and failing or unavailable mandatory checks as open. They MUST NOT count those items as passing.
- **FR-006**: The feature MUST document the applied workspace skills per layer in its Constitution Check and review record.

### Non-Functional Requirements *(include applicable frontend, accessibility, performance & security constraints)*

- **NFR-001 (Design System & Component Governance)**: Affected views MUST use Astryx components from their dedicated imports, the canonical theme and icon sources, and existing shared component contracts. Tailwind use MUST stay within the constitutional layout and spacing limits.
- **NFR-002 (Accessibility — WCAG 2.2 AA)**: Affected interactions MUST be operable by keyboard with accessible names, visible focus, focus restoration where applicable, and bounded status announcements. Verify 200% text scaling, reduced motion, and the repository targets of at least 4.5:1 for normal text and 3:1 for applicable UI boundaries and focus indicators.
- **NFR-003 (Performance, Rendering Stability & Runtime Boundaries)**: Affected streaming controls MUST have zero avoidable layout jumps across equivalent state transitions and release subscriptions on cancel or teardown. Affected trust boundaries MUST preserve authenticated loopback, typed validation, credential redaction, and least privilege. Required native checks MUST run in the supported Desktop runtime with its authenticated sidecar.

### Key Entities *(include if feature involves data or UI contracts)*

- **Review entry**: File path, layer, classification, applicable local guidance, outcome, and evidence reference. The feature review owns this record.
- **Finding**: Source location, violated rule, reproducible observation, affected contract, and resolution status. The owning application layer is responsible for the correction.
- **Verification record**: Revision, workflow or guarantee, check scope, method, result, and blocker if any.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: 100% of the baseline inventory has a classification, and 100% of first-party code and code-bearing support files have a recorded outcome. Every gap cites a rule, location, and reproducible observation.
- **SC-002**: 100% of affected Desktop workflows pass keyboard-only operation, applicable focus and contrast checks, 200% text scale, and reduced-motion review.
- **SC-003**: On an affected chat workflow, replay a fixed response stream, cancel mid-response, and repeat across 10 runs. Observe zero late visible updates after cancellation, zero retained subscriptions after teardown, and zero avoidable control or scroll jumps. For other affected performance-sensitive flows, compare the same workload before and after against the baseline and documented budgets.
- **SC-004**: Every affected Desktop UI, IPC, or runtime path has recorded native results from the authenticated Desktop/sidecar pair. Any missing required result keeps the gate open.
- **SC-005**: Every corrected finding passes its reproduction check. All affected supported workflows and required pre-merge checks pass, with zero new regressions in supported contracts, data compatibility, or permission boundaries.
- **SC-006**: Fixtures for affected failure paths report the documented outcome, with zero unauthorized effects, credential disclosures, or resource leaks.

## Scope Boundaries & Assumptions

- **In Scope**: All files under `apps/` for inventory. The review covers first-party desktop presentation, transport, shell, sidecar, tests, scripts, and code-bearing configuration. Apply corrections only to verified gaps.
- **Explicitly Excluded / Absent**: Independent changes to `packages/ai`, new product features, redesigns, dependency upgrades unrelated to verified gaps, and formatting-only churn. Generated output, lockfiles, binary assets, and historical output are accounted for in the inventory. If a correction crosses the approved scope, record the dependency and reopen the affected architecture gates.
- **Assumptions**: The source baseline is captured before review. The local constitution and contracts govern how local skill examples apply. This specification records requirements for conformance work. Current file-level compliance remains to be measured.

## Frontend Architecture Impact *(mandatory for every feature, including backend-only work)*

- **Impact Summary**: Potentially affects chat, composer, settings, and provider authentication. Trace visible status, latency, and failures through Desktop HTTP/SSE and typed native IPC. The UI owns presentation and drafts. The sidecar owns runs, provider state, approvals, and durable agent state. Approval behavior is verified through the sidecar API unless the audit identifies a supported Desktop control. The shell owns supervision and native credentials.
- **Coverage Matrix Entry**: [011-apps-skill-conformance](../../docs/architecture-coverage.md#feature-011-apps-skill-conformance)
- **Reuse & Exclusions**: Start with the existing chat session, UI components, transport clients, run manager, storage fixtures, and native supervision tests. Recheck classifications if a verified gap affects a new surface or contract.

### RADIO Design Evidence

| Dimension | Specification evidence |
| --- | --- |
| Requirements | Inventory and verified findings under SC-001. Preserve workflow success, cancellation, denial, and failure under SC-005 and SC-006. |
| Architecture | Keep the existing presentation, transport, and execution owners. Scope each correction and its tests to the affected owner. |
| Data Model | Preserve run and conversation identity, persisted records, and supported state transitions. Compare existing fixtures before and after affected changes. |
| Interface Design | Preserve typed commands, responses, events, and errors. Cover malformed or interrupted requests where boundary handling changes. |
| Optimizations | Use the fixed workload in SC-003 and measure relevant existing budgets before changing execution or rendering patterns. |

### Folder Structure, Connections & Imports

Use this map of the existing workspace as the conformance review baseline. Put a correction in the module that already owns the behavior. A file move requires a verified ownership or dependency finding.

```text
apps/
  desktop/
    src/
      main.tsx, App.tsx       # WebView entry, theme setup, client and view composition
      components/           # Astryx views, controls, and shared icons
      chat-session.ts       # Draft, transcript projection, and client cancellation
      provider-auth-session.ts, model-catalogs.ts, provider-aliases.ts
      transport/           # sidecar-client.ts for HTTP/SSE, tauri-ipc.ts for native IPC
      types/               # Desktop-facing wire and IPC types, including sidecar.ts
      themes/              # Astryx theme source and generated theme output
      assets/              # Desktop branding assets
    test/                  # Desktop fixtures, interaction tests, and performance checks
    src-tauri/
      src/                 # Native startup, commands, supervision, keychain, and vault
      capabilities/        # WebView permission declarations
      tests/               # Native lifecycle and vault integration tests
  sidecar/
    src/
      main.ts, server.ts    # Bun startup, request authentication, and routing
      *-routes.ts          # Agent, provider, and lifecycle request handlers
      agent-*.ts           # Runs, cancellation, tool dispatch, and runtime types
      provider-manager.ts, auth-workflows.ts, model-discovery.ts, model-resolver.ts
      plugin-registry.ts, sandbox-*.ts, docker-sandbox-backend.ts
      storage.ts, lifecycle-store.ts, secret-vault.ts
      validation.ts, sse.ts # Input validation and event streaming
    test/                  # Sidecar contract, lifecycle, provider, and sandbox fixtures
packages/
  ai/                     # Schema-first SDK consumed by the sidecar
```

| Connection | Expected boundary |
| --- | --- |
| Desktop → Tauri native shell | `transport/tauri-ipc.ts` invokes typed commands in `src-tauri/src/commands.rs` for connection info, status, restart, and approved external URL opening. |
| Tauri native shell → sidecar | `supervisor.rs` launches and supervises `apps/sidecar/src/main.ts`. The sidecar binds to `127.0.0.1` on a dynamic port and reports readiness. The shell owns the per-session connection token. |
| Desktop → sidecar → Desktop | `transport/sidecar-client.ts` obtains connection info through the IPC bridge and sends authenticated HTTP requests. It consumes SSE for chat and agent runs. `server.ts` and route handlers validate and process requests, while Desktop renders the resulting state. |
| Sidecar → AI SDK | Sidecar runtime calls the SDK's public exports for model and provider protocols. The sidecar owns orchestration, tool permissions, and authoritative run state. |
| Sidecar → native credential vault | `secret-vault.ts` uses the authenticated vault bridge backed by Rust `vault.rs` and `keychain.rs`. Provider credentials remain outside persisted Desktop state. The connection token is for loopback transport and must not be logged or persisted. |

| Importing code | Use | Flag in review |
| --- | --- | --- |
| Desktop components and state | Local components, state, and types. Use Astryx component subpaths such as `@astryxdesign/core/Stack`. Wire client and IPC adapters through the existing composition points. | AI SDK imports, backend source imports, direct sidecar `fetch` outside `sidecar-client.ts`, direct native `invoke` outside `tauri-ipc.ts`, and a bare Astryx component barrel import. |
| Sidecar | Own modules, Bun/Node built-ins, and public SDK entries such as `@openagent/ai` or `@openagent/ai/providers`. Use `@openagent/ai/testing` for fixtures. | Desktop, React, Astryx, or Tauri imports, SDK source deep imports, and `@openagent/ai/internal`. |
| Rust shell | Local Rust modules and declared crates. Keep IPC commands at `commands.rs` and capabilities in `capabilities/`. | Business logic for providers, agent runs, tool dispatch, or sandbox policy in Rust. |
| AI SDK | Its own modules and declared SDK dependencies. Keep schema and Effect internals behind their documented exports. | Imports from `apps/**`, React, DOM, or Tauri. |
| Tests | Import the owning layer's source and fixtures, and exercise cross-layer behavior through the documented boundary. | Production modules importing test helpers, and cycles across layers. |

For example, a change to chat rendering belongs in `components/`, a stream parsing correction in `sidecar-client.ts`, and a run-state correction in `agent-runtime.ts`. When an affected HTTP/SSE or IPC shape needs a correction, compare the producer, the Desktop transport types, and the existing contract together. Use lint and scoped dependency checks for applicable layer and import rules. See the [architecture rules](../010-architecture-boundaries/contracts/architecture-rules.md), [client transport contract](../010-architecture-boundaries/contracts/client-transport-contract.md), and [native IPC contract](../003-desktop-sidecar-shell/contracts/tauri-ipc-and-capabilities.md) for the full inventories.

### Design System, Component Contracts & Visual Deviation Register

Use the existing theme, shared components, and documented open, busy, disabled, and focus behavior. Preserve approved visuals and record any required accessibility or native adaptation with its rationale and evidence. No visual deviation is proposed in this specification.

### Actual Desktop Runtime Verification Plan

Use the project-local verification workflow to run the delivered revision in Tauri v2 WebView2 with the authenticated sidecar. Exercise affected chat streaming and cancellation, provider settings, and native error or disconnect paths. Verify approval states through the sidecar contract. Capture scope, commands, results, and screenshots or traces where needed for the visual, accessibility, and performance criteria. Keep environmental blockers open in the feature review.
