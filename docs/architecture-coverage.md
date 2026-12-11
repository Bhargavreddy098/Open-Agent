# Architecture coverage matrix

The [catalog](frontend-architecture.md) supplies the domain, concept name and applicability conditions keyed by stable concept ID. Together with the feature records below it forms one matrix. Keep IDs stable when refining entries. Add a catalog entry for a concern outside the current inventory.

## Recording a feature

At specification, append a subsection named for the full feature directory. Copy the row set below and replace the feature placeholder in its heading. The heading supplies the feature ID for every row. Classify every concept individually, including for backend-only changes. Link to feature-relative decisions and criteria by repository path and anchor. A single decision or test may cover several rows. Historical features have no classifications in this initial ledger.

- **Applicable** requires a scoped, measurable criterion and a planned automated check at specification. During planning link the decision and test strategy. Before closure link delivered source, the actual test and a passing result.
- **Already Satisfied** requires the existing source and guarantee, the criterion it meets and a passing automated check covering this feature. Reconfirm evidence at verification.
- **Not Applicable** requires a concrete scope or boundary fact. Mark unused evidence fields with a dash.
- **Deferred** requires future scope, a reason, an accountable owner and a review trigger. A current guarantee cannot be deferred.

Track delivery separately (planned, implemented, reused, or a dash) and verification separately (pending, passed, failed, or a dash). Pending references are permitted during drafting. At closure, evidence for each applicable or reused guarantee MUST identify the tested revision, command or CI job, result and scope. A checked task or test filename alone cannot establish a pass.

## Row set for a new feature

### Feature: <full feature directory>

| Concept ID | Classification | Rationale | Decision | Delivery status and implementation reference | Measurable criterion | Automated test | Verification status and evidence | Deferred owner and review trigger |
|---|---|---|---|---|---|---|---|---|
| FE01 | | | | | | | | |
| FE02 | | | | | | | | |
| FE03 | | | | | | | | |
| FE04 | | | | | | | | |
| FE05 | | | | | | | | |
| FE06 | | | | | | | | |
| FE07 | | | | | | | | |
| FE08 | | | | | | | | |
| FE09 | | | | | | | | |
| FE10 | | | | | | | | |
| FE11 | | | | | | | | |
| FE12 | | | | | | | | |
| FE13 | | | | | | | | |
| FE14 | | | | | | | | |
| FE15 | | | | | | | | |
| FE16 | | | | | | | | |
| FE17 | | | | | | | | |
| AI01 | | | | | | | | |
| AI02 | | | | | | | | |
| AI03 | | | | | | | | |
| AI04 | | | | | | | | |
| AI05 | | | | | | | | |
| AI06 | | | | | | | | |
| AI07 | | | | | | | | |
| AI08 | | | | | | | | |
| AI09 | | | | | | | | |
| AI10 | | | | | | | | |
| AI11 | | | | | | | | |
| AI12 | | | | | | | | |
| AI13 | | | | | | | | |
| AI14 | | | | | | | | |
| AI15 | | | | | | | | |
| AI16 | | | | | | | | |

## Feature records

Append feature subsections here during specification.

### 008-desktop-brand-foundation

[Feature specification](../specs/008-desktop-brand-foundation/spec.md) and [implementation plan](../specs/008-desktop-brand-foundation/plan.md) cover the revised visual reference and Q1–Q5 clarifications. The matrix tracks 33 classifications (20 Applicable, 13 Not Applicable). [Setup tasks T001–T003](../specs/008-desktop-brand-foundation/tasks.md) passed. The [native performance baseline](../specs/008-desktop-brand-foundation/baseline.md) is blocked by Windows error `0xc5585011`. The [preview captures and Visual Deviation Register](../specs/008-desktop-brand-foundation/visual-review.md) await explicit approval. Final consistency analysis and production verification remain open.

| Concept ID | Classification | Rationale | Decision | Delivery and implementation | Criterion | Automated check | Verification evidence | Deferred owner and trigger |
|---|---|---|---|---|---|---|---|---|
| FE01 | Applicable | Theme dependency direction changes. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-001 | Check token authority and forbidden imports | Pending | — |
| FE02 | Applicable | Shared controls change appearance. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-002 | Mount and dismiss menu and assert restored focus | Pending | — |
| FE03 | Applicable | Theme and session have distinct owners. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Navigate and assert stable draft | Pending | — |
| FE04 | Applicable | Changing presentation cannot dispatch run actions. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-004 | Spy on execution commands during theme change | Pending | — |
| FE05 | Applicable | Frequent transcript updates affect paint cost. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-004 | Replay measured delta fixture | Pending | — |
| FE06 | Applicable | Existing consumers must retain typed event behavior. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Replay existing transport fixtures | Pending | — |
| FE07 | Not Applicable | No mutable cached reads are introduced or changed. | — | — | — | — | — | — |
| FE08 | Applicable | Stop remains reachable during active work. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Cancel during resize and check terminal state | Pending | — |
| FE09 | Not Applicable | No new cold routes or long-list delivery requirements. | — | — | — | — | — | — |
| FE10 | Not Applicable | No stored format or hydration behavior changes. | — | — | — | — | — | — |
| FE11 | Not Applicable | No optimistic mutation changes. | — | — | — | — | — | — |
| FE12 | Not Applicable | No background computation added. | — | — | — | — | — | — |
| FE13 | Applicable | Surface lifecycle can leak listeners. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Count subscriptions after ten cycles | Pending | — |
| FE14 | Applicable | All interactive surfaces are affected. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-002 | Keyboard, contrast and reduced-motion fixtures | Pending | — |
| FE15 | Applicable | Restyled diagnostics remain redacted. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-004 | Scan fixture outputs for secrets and dependency violations | Pending | — |
| FE16 | Applicable | Stream update latency must be measured. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-004 | Compare same-device percentile and redacted failure diagnostics | Pending | — |
| FE17 | Applicable | Presentation spans process and UI boundaries. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-005 | Run offline fixtures and mandatory gates | Open. Fixture contract, desktop typecheck, lint, frontend build, and unmodified Tauri release build passed during setup. Existing chat-streaming and provider UI tests reproduced failures when run without the new fixture test. | — |
| AI01 | Applicable | Streaming text and interrupted states are restyled. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Assert exact ordered text and terminal reason | Pending | — |
| AI02 | Applicable | Fast deltas stress presentation throughput. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-004 | Replay 1000 deltas and compare latency | Pending | — |
| AI03 | Applicable | Presentation must retain event order. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Compare ordered transcript to fixture | Pending | — |
| AI04 | Applicable | Running and terminal indicators change. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Exercise success, abort and interruption | Pending | — |
| AI05 | Applicable | Message and technical content styling changes. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Compare message identities, order and usage | Pending | — |
| AI06 | Applicable | Navigation must preserve active context. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Leave and return during generation | Pending | — |
| AI07 | Not Applicable | No multi-agent concurrency or scheduling changes. | — | — | — | — | — | — |
| AI08 | Applicable | Permission and tool states must retain meaning. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-003 | Compare allowed and denied fixture outcomes on existing surfaces | Pending | — |
| AI09 | Not Applicable | File synchronization and editor writes outside scope. | — | — | — | — | — | — |
| AI10 | Not Applicable | No terminal transport, execution or buffer changes. | — | — | — | — | — | — |
| AI11 | Not Applicable | Only existing diff appearance in scope; no large-document handling changes. | — | — | — | — | — | — |
| AI12 | Not Applicable | No checkpoint or recovery semantics change. | — | — | — | — | — | — |
| AI13 | Not Applicable | No capability discovery changes. | — | — | — | — | — | — |
| AI14 | Not Applicable | No sandbox lifecycle contract or synchronization changes. | — | — | — | — | — | — |
| AI15 | Applicable | Generated content must remain inert through restyling. | [RADIO design](../specs/008-desktop-brand-foundation/plan.md#frontend-system-design-and-decisions) | Planned | SC-004 | Render inert markup and assert zero execution commands | Pending | — |
| AI16 | Not Applicable | No runtime quota, accounting or telemetry changes. | — | — | — | — | — | — |

### Feature: 009-frontend-design-foundation

[Feature specification](../specs/009-frontend-design-foundation/spec.md) establishes the canonical frontend design system, component contracts, UI/UX standards, state/data-flow boundaries, WCAG 2.2 AA accessibility, responsive desktop layout, motion/performance budgets, testing strategy, and modular `docs/frontend/` documentation architecture (26 Applicable, 7 Not Applicable; Q1–Q3 clarified).

| Concept ID | Classification | Rationale | Decision | Delivery status and implementation reference | Measurable criterion | Automated test | Verification status and evidence | Deferred owner and review trigger |
|---|---|---|---|---|---|---|---|---|
| FE01 | Applicable | Defines unidirectional module and package boundaries across `apps/desktop` and modular docs. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#6-frontend-architecture-state--data-flow)) | Planned | SC-001, SC-002 | AST dependency & forbidden-import lint checks | Pending | — |
| FE02 | Applicable | Standardizes mount/remount lifecycles and prevents view-switch state loss (`Chat` <-> `Settings`). | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#3-application-shell--navigation)) | Planned | SC-004 | Mount/navigate cycle tests preserving subscriptions and scroll | Pending | — |
| FE03 | Applicable | Assigns single authoritative owners for local UI, shared UI, server, persistent, session, and execution state. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#6-frontend-architecture-state--data-flow)) | Planned | SC-001, SC-004 | Multi-reader state consistency & selector isolation tests | Pending | — |
| FE04 | Applicable | Enforces unidirectional intent dispatch from views to state owners and typed projections back. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#6-frontend-architecture-state--data-flow)) | Planned | SC-004 | Action replay snapshot tests across shell and session | Pending | — |
| FE05 | Applicable | Introduces delta batching, stable keys, and zero layout shift during streaming and navigation. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#7-accessibility-responsive-design-motion--performance)) | Planned | SC-004 | High-frequency delta commit & key-stability tests | Pending | — |
| FE06 | Applicable | Preserves typed HTTP/SSE (`sidecar-client.ts`) and Tauri IPC (`tauri-ipc.ts`) validation boundaries without altering backend/sandbox contracts. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#6-frontend-architecture-state--data-flow)) | Planned | SC-002, SC-005 | Valid, malformed, and unknown-variant transport fixture tests | Pending | — |
| FE07 | Applicable | Documents catalog cache keying (`useModelCatalogs`), refresh invalidation, and credential-scope reset. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#6-frontend-architecture-state--data-flow)) | Planned | SC-001, SC-004 | Concurrent catalog fetch coalescing & invalidation on disconnect/restart tests | Pending | — |
| FE08 | Applicable | Enforces `AbortSignal` propagation, stale-result guards, idempotent cancellation, and client-side Retry over existing endpoints. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#4-agent--conversation-ui)) | Planned | SC-004 | Out-of-order response, abort, and Retry recovery tests | Pending | — |
| FE09 | Applicable | Establishes content skeleton contracts and bounded/virtualized rendering for long transcripts and outputs. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#7-accessibility-responsive-design-motion--performance)) | Planned | SC-004 | Long-list/output mounted-node budget & keyboard traversal tests | Pending | — |
| FE10 | Applicable | Standardizes versioned local UI preferences (`provider-aliases.ts` v1+), corrupt recovery, and secret exclusion. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#6-frontend-architecture-state--data-flow)) | Planned | SC-001, SC-004 | Legacy, corrupt, and current local-preference fixture tests | Pending | — |
| FE11 | Not Applicable | Foundation introduces no new optimistic-mutation rollback workflows; multi-session mutations deferred per Q2. | — | — | — | — | — | — |
| FE12 | Not Applicable | Heavy CPU/agent/tool execution stays exclusively in `apps/sidecar`; no Web Workers added. | — | — | — | — | — | — |
| FE13 | Applicable | Requires deterministic cleanup of `AbortController`s, listeners, timers, and bounded technical buffers. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#7-accessibility-responsive-design-motion--performance)) | Planned | SC-004 | 10-cycle open/cancel/navigation leak & buffer bound tests | Pending | — |
| FE14 | Applicable | Core scope: single theme authority (light shipped + dark-ready token contract per Q1), component contracts, WCAG 2.2 AA, `200%` scaling, and reduced motion. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#1-design-system--token-authority)) | Planned | SC-001, SC-002, SC-003 | Keyboard completion, contrast, focus-restoration, scaling & reduced-motion checks | Pending | — |
| FE15 | Applicable | Preserves Feature `007` sandbox/sidecar boundaries, zero `@openagent/ai` imports, zero raw secrets in WebView, HTTPS link checks, and loopback auth. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#6-frontend-architecture-state--data-flow)) | Planned | SC-002, SC-005 | AST boundary lint, link-protocol validation, and secret-redaction scans | Pending | — |
| FE16 | Applicable | Defines streaming/input latency budgets, zero console/page errors, and redacted diagnostic standards. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#7-accessibility-responsive-design-motion--performance)) | Planned | SC-004, SC-005 | Deterministic streaming + keystroke latency benchmark & error-log assertions | Pending | — |
| FE17 | Applicable | Requires unit, integration, visual, accessibility, and Actual Desktop Runtime Verification in Tauri WebView2. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#8-testing-runtime-verification--canonical-documentation)) | Planned | SC-005 | Full workspace gates + Tauri WebView2 runtime verification suite | Pending | — |
| AI01 | Applicable | Standardizes SSE delta parsing, split-frame handling, interrupted EOF, and frame-batched updates. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#4-agent--conversation-ui)) | Planned | SC-004 | Split-frame & interrupted-EOF streaming fixture tests | Pending | — |
| AI02 | Applicable | Bounds presentation delta commits without dropping control or terminal events under fast streams. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#7-accessibility-responsive-design-motion--performance)) | Planned | SC-004 | High-frequency 1,000-delta burst & terminal flush tests | Pending | — |
| AI03 | Applicable | Enforces deterministic run/turn/message ordering and idempotent cancellation/Retry state transitions. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#4-agent--conversation-ui)) | Planned | SC-004 | Interleaved turn/tool event ordering & duplicate-cancel fixture tests | Pending | — |
| AI04 | Applicable | Preserves sidecar-owned agent lifecycle transitions and consistent running/terminal status indicators. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#4-agent--conversation-ui)) | Planned | SC-004, SC-005 | Agent start, cancel-race, timeout, and error terminal transition tests | Pending | — |
| AI05 | Applicable | Maintains stable conversation, turn, message, tool-call, and usage identities without cross-turn leaks. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#4-agent--conversation-ui)) | Planned | SC-004 | Multi-turn transcript & usage attribution fixture tests | Pending | — |
| AI06 | Applicable | Implements `Chat` <-> `Settings` active-session, draft, and scroll continuity; documents multi-session contract (implementation deferred per Q2). | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#4-agent--conversation-ui)) | Planned | SC-004 | `Chat` <-> `Settings` navigation continuity & scroll restoration tests | Pending | — |
| AI07 | Not Applicable | Desktop UI permits one active stream per session and guards concurrent sends; concurrent multi-session runs deferred per Q2. | — | — | — | — | — | — |
| AI08 | Applicable | Verifies existing tool-call status/denial rendering and documents interactive approval contract without fake controls or backend changes (deferred per Q2). | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#4-agent--conversation-ui)) | Planned | SC-004 | Existing tool status/denial & zero-fake-approval boundary tests | Pending | — |
| AI09 | Not Applicable | No in-app code editor buffer or external file-sync editor surface in `apps/desktop`. | — | — | — | — | — | — |
| AI10 | Not Applicable | No embedded interactive terminal stream view in `apps/desktop`. | — | — | — | — | — | — |
| AI11 | Applicable | Bounds rendering of large code blocks and markdown outputs on existing surfaces; dedicated artifact/diff drawer deferred per Q2 (contract documented). | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#7-accessibility-responsive-design-motion--performance)) | Planned | SC-004 | Large code/markdown fixture DOM-count & overflow tests | Pending | — |
| AI12 | Not Applicable | No mid-run checkpoint resume across sidecar process restarts is added; explicit recovery banners + Retry apply. | — | — | — | — | — | — |
| AI13 | Not Applicable | Sidecar owns MCP discovery; no new MCP capability discovery UI changes in `009`. | — | — | — | — | — | — |
| AI14 | Applicable | Sidecar readiness/preview state gates composer submission and displays truthful status (`deriveWorkbenchStatus`). | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#6-frontend-architecture-state--data-flow)) | Planned | SC-004, SC-005 | Sidecar starting/restarting/error/preview submission guard tests | Pending | — |
| AI15 | Applicable | Renders markdown, code, and tool outputs inertly and restricts external links to `https://` IPC. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#6-frontend-architecture-state--data-flow)) | Planned | SC-002, SC-005 | Inert markup & non-HTTPS link rejection tests | Pending | — |
| AI16 | Applicable | Preserves redacted usage and turn/duration telemetry display without fabricating missing values. | Planned ([009 spec](../specs/009-frontend-design-foundation/spec.md#4-agent--conversation-ui)) | Planned | SC-004 | Missing-usage & turn-duration display fixture tests | Pending | — |

### 010-architecture-boundaries

[Feature specification](../specs/010-architecture-boundaries/spec.md) establishes the Foundation 01 architectural baseline: a four-layer map, explicit permitted/prohibited dependency rules (`DEP-ALLOW-*`, `DEP-DENY-*`), an ownership registry for every responsibility and state category, a public/internal contract inventory, a client-agnostic sidecar contract, and evidence-backed decisions to defer `apps/cli`, `packages/tools`, and `packages/sandbox`. This feature has zero UI impact; 33 concepts are classified (9 Applicable, 2 Already Satisfied, 22 Not Applicable) and the 12 ARCH concepts are recorded in the cross-layer table below. Baseline at specification: `lint` pass, `typecheck` pass, `packages/ai` 59/59, `apps/sidecar` 63/63, `apps/desktop` 22 pass / 15 fail (pre-existing, open), root aggregate `bun test` OOM. No hosted CI exists.

| Concept ID | Classification | Rationale | Decision | Delivery status and implementation reference | Measurable criterion | Automated test | Verification status and evidence | Deferred owner and review trigger |
|---|---|---|---|---|---|---|---|---|
| FE01 | Applicable | Core scope: layer map and permitted dependency direction. | [§1.5](../specs/010-architecture-boundaries/spec.md#15-allowed-and-prohibited-dependency-relationships) | Planned | SC-001 | Dependency-edge fixture suite (clean tree + prohibited cases) | Pending | - |
| FE02 | Not Applicable | No view mount/remount or lifecycle change; run lifecycle stays in `AgentRunManager` and is unchanged. | - | - | - | - | - | - |
| FE03 | Applicable | Introduces one machine-checkable owner per state category. | [§1.6](../specs/010-architecture-boundaries/spec.md#16-responsibility-and-ownership-matrix) | Planned | SC-005 | Ownership registry uniqueness/existence test | Pending | - |
| FE04 | Applicable | Unidirectional flow: presentation dispatches only through the single transport boundary. | [§1.5](../specs/010-architecture-boundaries/spec.md#15-allowed-and-prohibited-dependency-relationships) | Planned | SC-004 | Off-transport fetch/IPC bypass fixture | Pending | - |
| FE05 | Not Applicable | No rendering, reconciliation, or list behavior changes. | - | - | - | - | - | - |
| FE06 | Applicable | Fixes the sidecar HTTP/SSE contract as the client boundary and tests shape drift. | [§4.1 FR-012](../specs/010-architecture-boundaries/spec.md#41-functional-requirements) | Planned | SC-004, SC-010 | Route/event contract fixture against mirrored desktop types | Pending | - |
| FE07 | Not Applicable | No cache keying, coalescing, or invalidation changes. | - | - | - | - | - | - |
| FE08 | Not Applicable | No abort/retry/late-result behavior changes. | - | - | - | - | - | - |
| FE09 | Not Applicable | No cold-start or long-list work. | - | - | - | - | - | - |
| FE10 | Already Satisfied | Persistence ownership unchanged: `SidecarDataStore` (non-secret, sensitive keys stripped) and `SecretStore`/vault hold all persisted state; no format change. | [§1.6](../specs/010-architecture-boundaries/spec.md#16-responsibility-and-ownership-matrix) | Reused | SC-005 | Existing `apps/sidecar/test/providers.test.ts` storage assertions; ownership check covers no new location | Pending reconfirmation | - |
| FE11 | Not Applicable | No optimistic mutation or rollback workflow. | - | - | - | - | - | - |
| FE12 | Applicable | Privileged execution stays in the sidecar; the check rejects new WebView CPU/IO authority. | [§1.5 DEP-DENY-05](../specs/010-architecture-boundaries/spec.md#15-allowed-and-prohibited-dependency-relationships) | Planned | SC-004 | Forbidden filesystem/shell/process import fixture | Pending | - |
| FE13 | Already Satisfied | Existing resource owners (`AgentRunManager` cleanup/abort, transport `AbortController`/reader release) are unchanged; no new long-lived resources. | [§1.6](../specs/010-architecture-boundaries/spec.md#16-responsibility-and-ownership-matrix) | Reused | SC-007 | Existing `apps/sidecar/test/agent.test.ts` cleanup/cancellation cases | Pending reconfirmation | - |
| FE14 | Not Applicable | No visible or interactive surface changes (NFR-007). | - | - | - | - | - | - |
| FE15 | Applicable | Security and execution boundaries are declared and enforced (loopback auth, sandbox sole authority, IPC-only platform access). | [§1.5](../specs/010-architecture-boundaries/spec.md#15-allowed-and-prohibited-dependency-relationships) | Planned | SC-004, SC-012 | Auth/origin tests plus sandbox-authority and IPC-inventory checks | Pending | - |
| FE16 | Not Applicable | No application latency or telemetry change; check runtime is governed by NFR-002/SC-009. | - | - | - | - | - | - |
| FE17 | Applicable | New checks and fixtures must integrate into the existing gates without weakening them. | [§4.3 NFR-001](../specs/010-architecture-boundaries/spec.md#43-non-functional-requirements) | Planned | SC-002, SC-007 | Full gate run plus fixture suite on clean and mutated trees | Pending | - |
| AI01 | Not Applicable | No SSE parsing or incremental rendering change. | - | - | - | - | - | - |
| AI02 | Not Applicable | No batching or backpressure change. | - | - | - | - | - | - |
| AI03 | Not Applicable | No ordering, idempotency, or replay change. | - | - | - | - | - | - |
| AI04 | Applicable | Agent lifecycle ownership is fixed in `AgentRunManager`; no other layer may derive or emit terminal state. | [§1.6](../specs/010-architecture-boundaries/spec.md#16-responsibility-and-ownership-matrix) | Planned | SC-005, SC-010 | Ownership registry plus single-emitter dependency check | Pending | - |
| AI05 | Not Applicable | No conversation identity, finalization, or usage-attribution change. | - | - | - | - | - | - |
| AI06 | Not Applicable | No context or session restoration change; session persistence stays deferred. | - | - | - | - | - | - |
| AI07 | Not Applicable | Single-active-run behavior is unchanged. | - | - | - | - | - | - |
| AI08 | Applicable | Tool definition, dispatch, authorization, and sandbox enforcement must become distinct responsibilities. | [§4.1 FR-010](../specs/010-architecture-boundaries/spec.md#41-functional-requirements) | Planned | SC-005, SC-010 | Responsibility seam check (single authorized dispatch entry) | Pending | - |
| AI09 | Not Applicable | No editor or file-synchronization surface. | - | - | - | - | - | - |
| AI10 | Not Applicable | No terminal stream surface or buffer change. | - | - | - | - | - | - |
| AI11 | Not Applicable | No diff or large-document rendering change. | - | - | - | - | - | - |
| AI12 | Not Applicable | No checkpoint or recovery semantics; capability remains absent and deferred. | - | - | - | - | - | - |
| AI13 | Not Applicable | MCP is absent and stays deferred; no discovery change. | - | - | - | - | - | - |
| AI14 | Not Applicable | No UI depends on sandbox readiness; sandbox ownership is covered under FE15 and remains unwired. | - | - | - | - | - | - |
| AI15 | Not Applicable | No generated-content rendering change. | - | - | - | - | - | - |
| AI16 | Not Applicable | No run budget or telemetry surface change. | - | - | - | - | - | - |

#### Cross-layer architecture concepts (Foundation 01 extension)

These IDs extend, and do not replace, the FE/AI catalog. Each maps to existing concepts; definitions are in [§1.7](../specs/010-architecture-boundaries/spec.md#17-arch01arch12-concept-mapping).

| ARCH ID | Concept | Classification | Mapped FE/AI IDs | Measurable criterion | Planned automated check | Verification status |
|---|---|---|---|---|---|---|
| ARCH01 | Separation of Concerns | Applicable | FE01, FE12, AI04 | SC-001, SC-005 | Layer/owner classification check | Pending |
| ARCH02 | Dependency Direction and Dependency Graph | Applicable | FE01, FE04 | SC-001, SC-002, SC-006 | Edge fixture suite and cycle detector | Pending |
| ARCH03 | Module Boundaries and Encapsulation | Applicable | FE01, AI08 | SC-002, SC-010 | Cross-layer source-import rejection | Pending |
| ARCH04 | Public Interfaces and Internal Contracts | Applicable | FE06, FE17 | SC-003, SC-010 | Contract inventory and internal-entry import rejection | Pending |
| ARCH05 | Runtime Ownership and Lifecycle | Applicable | AI04, AI07, FE13 | SC-005 | Ownership registry and single-emitter check | Pending |
| ARCH06 | Transport and Client Boundaries | Applicable | FE06, AI01, AI04 | SC-004, SC-010 | Transport-origin and contract-shape fixtures | Pending |
| ARCH07 | UI and Platform Independence | Applicable | FE12, FE15, AI15 | SC-003, SC-004 | SDK/Tauri isolation and IPC-only platform checks | Pending |
| ARCH08 | Security and Execution Boundaries | Applicable | FE15, AI08, AI14 | SC-004, SC-005, SC-012 | Sandbox-authority, dispatch-seam, and auth preservation checks | Pending |
| ARCH09 | State Ownership and Persistence Boundaries | Applicable | FE03, FE10, AI05, AI06, AI12 | SC-005 | Ownership registry and persistence-location check | Pending |
| ARCH10 | Automated Architectural Enforcement | Applicable | FE17, FE01 | SC-002, SC-008, SC-009 | Fixture suite, message-quality sampling, runtime budget | Pending |
| ARCH11 | Extensibility and Future Harness Integration | Applicable | AI07, AI08, AI13, FE01 | SC-010 | Single-implementation-site and client-contract review | Pending |
| ARCH12 | Backward Compatibility and Migration Safety | Applicable | FE10, FE17 | SC-007, SC-012 | Baseline comparison and additive-only diff review | Pending |

### Foundation 006 durable state persistence

[Foundation 006 coverage](006-architecture-coverage-append.md) links the sidecar implementation and Windows restart, checkpoint, approval and replay evidence. The [verification report](../specs/006-durable-state-persistence/verification-report.md) records the existing architecture gate blocker and open runtime checks.
