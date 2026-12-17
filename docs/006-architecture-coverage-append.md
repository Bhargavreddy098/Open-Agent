### 006-durable-state-persistence

[Feature specification](../specs/006-durable-state-persistence/spec.md) establishes durable state persistence, session/run lifecycle management, checkpoint infrastructure, and approval event contracts. This backend-only foundation prepares the workspace for a production-grade coding agent harness.

| Concept ID | Classification | Rationale | Decision | Delivery status and implementation reference | Measurable criterion | Automated test | Verification status and evidence | Deferred owner and review trigger |
|---|---|---|---|---|---|---|---|---|
| FE01 | Already Satisfied | Persistence uses SQLite, no new dependency layer changes. | Sidecar-owned SQLite, Bun native | Reused | SC-005 | Existing architecture tests | Pending | - |
| FE02 | Not Applicable | No UI surface changes; backend-only storage. | - | - | - | - | N/A (backend only) | - |
| FE03 | Applicable | Introduces session, run, approval, checkpoint, event state categories. | [plan.md](../specs/006-durable-state-persistence/plan.md#3-architecture) | Planned | SC-005 | Ownership registry test | Pending | - |
| FE04 | Not Applicable | Unidirectional transport flow unchanged; HTTP/SSE boundary preserved. | - | - | - | - | N/A | - |
| FE05 | Not Applicable | No rendering, layout, or UI changes. | - | - | - | - | N/A | - |
| FE06 | Applicable | Extends HTTP routes and SSE events with typed contracts. | [contracts/sse-events.md](../specs/006-durable-state-persistence/contracts/sse-events.md) | Planned | SC-004 | Event contract fixture tests | Pending | - |
| FE07 | Applicable | Event storage introduces cache lifecycle for event queries. | [data-model.md#5-event-log](../specs/006-durable-state-persistence/data-model.md#5-event-log) | Planned | SC-007 | Event query indexing tests | Pending | - |
| FE08 | Not Applicable | No async coordination changes to existing flows. | - | - | - | - | N/A | - |
| FE09 | Not Applicable | No cold-start or long-list optimizations added. | - | - | - | - | N/A | - |
| FE10 | Applicable | Introduces versioned state persistence with migration support. | [plan.md#3-design-decisions](../specs/006-durable-state-persistence/plan.md#3-design-decisions) | Planned | SC-005 | SQLite migration tests | Pending | - |
| FE11 | Not Applicable | No optimistic update workflows. | - | - | - | - | N/A | - |
| FE12 | Not Applicable | No background CPU work added; SQLite writes are synchronous. | - | - | - | - | N/A | - |
| FE13 | Not Applicable | No long-lived resource changes; SQLite is file-based. | - | - | - | - | N/A | - |
| FE14 | Not Applicable | No visible or interactive surface changes (backend only). | - | - | - | - | N/A | - |
| FE15 | Applicable | New persistence surface requires security sanitization. | [contracts/session-store-api.md#6-security-rules](../specs/006-durable-state-persistence/contracts/session-store-api.md#6-security-rules) | Planned | SC-004, SC-012 | Security scan for credential leakage | Pending | - |
| FE16 | Not Applicable | No application latency change; may improve with indexing. | - | - | - | - | N/A | - |
| FE17 | Applicable | Requires unit, integration, and runtime verification tests. | [checklists/requirements.md](#verification-checklist-summary) | Planned | SC-002, SC-007 | Full gate tests | Pending | - |
| AI01 | Not Applicable | SSE parsing unchanged; only new event types added. | - | - | - | - | N/A | - |
| AI02 | Not Applicable | No backpressure or batching changes. | - | - | - | - | N/A | - |
| AI03 | Applicable | Session stream replays committed lifecycle events. | SSE replay contract | [Lifecycle routes](../apps/sidecar/src/sessions/routes.ts) | SC-004 | [Runtime replay fixture](../apps/sidecar/test/sessions/lifecycle-runtime.test.ts) | Verified on Windows sidecar | Forced restart, cursor scope and replay-to-live |
| AI04 | Applicable | Run lifecycle persists and reconciles unfinished runs. | Run store contract | [Agent runtime](../apps/sidecar/src/agent/runtime.ts) | SC-005 | [Runtime restart fixture](../apps/sidecar/test/sessions/lifecycle-runtime.test.ts) | Verified on Windows sidecar | One interruption event after restart |
| AI05 | Not Applicable | Existing conversation identity patterns unchanged. | - | - | - | - | N/A | - |
| AI06 | Applicable | Implements session persistence (previously deferred). | [spec.md#1-background-and-context](../specs/006-durable-state-persistence/spec.md#1-background-and-context) | Planned | SC-004 | Session persistence restart test | Pending | - |
| AI07 | Not Applicable | Single-active-run behavior preserved; concurrent runs isolated by session. | - | - | - | - | N/A | - |
| AI08 | Applicable | Durable approval lifecycle binds exact arguments and context. | Approval store contract | [Lifecycle store](../apps/sidecar/src/sessions/store.ts) | SC-005 | [Binding fixture](../apps/sidecar/test/sessions/lifecycle-store.test.ts), [decision race](../apps/sidecar/test/sessions/lifecycle-runtime.test.ts) | Durable lifecycle verified | Dispatch consumption deferred |
| AI09 | Not Applicable | No editor or file-synchronization surface added. | - | - | - | - | N/A | - |
| AI10 | Not Applicable | No terminal stream surface or buffer change. | - | - | - | - | N/A | - |
| AI11 | Not Applicable | No diff or large-document rendering change. | - | - | - | - | N/A | - |
| AI12 | Applicable | Validated checkpoint context is returned for interrupted runs. | Recovery contract | [Lifecycle store](../apps/sidecar/src/sessions/store.ts) | SC-004 | [Invalid checkpoints](../apps/sidecar/test/sessions/lifecycle-store.test.ts), [runtime restart](../apps/sidecar/test/sessions/lifecycle-runtime.test.ts) | Context recovery verified | Execution remains interrupted |
| AI13 | Not Applicable | No MCP discovery changes in this foundation. | - | - | - | - | N/A | - |
| AI14 | Not Applicable | No UI depends on sandbox readiness; this is backend storage. | - | - | - | - | N/A | - |
| AI15 | Not Applicable | No generated-content rendering change. | - | - | - | - | N/A | - |
| AI16 | Not Applicable | No run budget or telemetry surface change. | - | - | - | - | N/A | - |

#### Cross-layer architecture concepts (Foundation 006 extension)

| ARCH ID | Concept | Classification | Mapped FE/AI IDs | Measurable criterion | Planned automated check | Verification status |
|---|---|---|---|---|---|---|
| ARCH13 | State ownership | Applicable | FE03, FE10, AI06, AI12, AI16 | SC-005 | [Ownership inventory](architecture/ownership.json) and [Windows runtime](../apps/sidecar/test/sessions/lifecycle-runtime.test.ts) | Runtime verified, architecture gate open |
| ARCH14 | Transport extension | Applicable | FE06, AI03, AI04 | SC-004, SC-010 | [Transport inventory](architecture/contracts.json) and [SSE fixture](../apps/sidecar/test/sessions/lifecycle-runtime.test.ts) | Windows replay verified |
| ARCH15 | Persistence reliability | Applicable | FE10, FE17 | SC-007 | [SQLite fixtures](../apps/sidecar/test/sessions/lifecycle-store.test.ts) and [crash fixture](../apps/sidecar/test/sessions/lifecycle-runtime.test.ts) | Tested restart, cascade and decisions |
| ARCH16 | Security sanitization | Applicable | FE15, AI08 | SC-004, SC-012 | [Lifecycle fixtures](../apps/sidecar/test/sessions/lifecycle-store.test.ts) | Recognized pattern redaction and raw approval argument exclusion tested. General secret detection and cross-platform storage audit open. |
