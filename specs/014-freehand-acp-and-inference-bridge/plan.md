# Implementation Plan: Freehand ACP and private inference bridge

**Branch** `feature/freehand-integration` · **Date** 2026-12-14 · [Spec](spec.md) · [Verification requirements](verification.md)

> **Amended 2026-12-17 (agent-only).** The statements that later work keeps the production entry point unchanged and never registers production routes described the 014 slice boundary only. Freehand is the target sole internal production agent harness and is wired through the internal agent execution contract (015A) once rollout gates pass. There is no Chat mode, mode selector or user-facing Freehand feature. Current paths: `apps/sidecar/src/agent/model.ts`, `apps/sidecar/test/harness/`. See [the revised plan](../../docs/freehand/audit/05-implementation-plan.md).

## Summary

Deliver phases 5.2–5.4 through an isolated sidecar harness. Establish verified worker ownership first, exercise ordered ACP sessions next, then stream through a private inference bridge and supervised NAT relay. Prove the chain with a text-only mock. Keep LegacySdkEngine, AgentRunManager, the production entry point and all Desktop contracts unchanged.

## Technical Context

| Area | Choice |
| --- | --- |
| Language and dependencies | Strict TypeScript 5.9, ES2022 ESM, Bun, node:child_process and node:crypto, Bun.serve, existing Secret wrapper and connection service. CPython 3.12 standard library helpers and pinned Freehand 0.1.5. |
| Platform and scope | Windows host with NAT WSL2 Ubuntu, ACP v1, mock Bifrost. One private worker per home and one active inference run per worker. No new SDK, Rust, Desktop, tool, sandbox or approval surface. |
| Storage | Private sidecar lease records and isolated Freehand session home. Keep grant and ledger in memory. Rust SecretStore remains credential authority. |
| Performance | 15 s startup, 2 s graceful exit plus 3 s forced cleanup, 4 s stall cutoff, 16 MiB ACP limit, 128 notifications or 32 MiB, 64 KiB diagnostic ring. Test 1,000 updates across two sessions and upstream cancellation within 2 s. |
| Testing | Bun fixture suites P/A/B, opt-in real worker E, architecture lint and [pre-merge recipe](quickstart.md). No external keys. |

## Constitution Check

[Constitution 1.6.0](../../.specify/memory/constitution.md) governs both reviews. Pass here means the design satisfies the planning gate. Delivery evidence remains open.

| Principle group | Pre-research assessment | Post-design review |
| --- | --- | --- |
| Core I–II | Pass. Sidecar owns execution, SDK stays UI-agnostic. | Pass. The host adapter injects the Rust-issued X-OpenAgent-Session on every bridge call. The listener independently checks that secret and the worker Grant bearer. Management interfaces stay isolated. |
| Core III and V | Pass. Strict typed errors and no Rust changes. | Pass. Runtime parsers, explicit outcomes, async cleanup in finally. No new IPC or unsafe Rust. |
| Core IV and Frontend I–III | Pass. No UI consumers. | Pass. Astryx theme authority, controls and shared icons untouched. |
| Frontend IV–VI | Pass. No visible state, focus or layout changes. | Pass. Bounded streaming and cleanup, no visual deviations. |
| Core VI–VII and Frontend VII–X | Pass. Three fixture-first slices and real target exercise required. | Pass. All 33 classifications retained, RADIO and revision-scoped checks below. |
| Core VIII | Pass. Reuse credential authority, isolate transport. | Pass. Explicit index, ingress validation, pure state transitions and injected effects. No new framework, dependency cycle or speculative shared service. |

**Workspace skill mapping** — Planning uses speckit-plan. Before coding apply repository-local api-design-principles for method and error contracts, error-handling-patterns for exhaustive failures and cleanup, auth-implementation-patterns for scoped authorization, migration for compatibility with the existing resolver, and verify-openagent for delivered-revision checks. No public OpenAPI change. For WSL process control use the pinned integration verifier and existing child supervision conventions because no dedicated local skill covers it.

## Project Structure

### Documentation (this feature)

[Research and alternatives](research.md) · [Data model](data-model.md) · [Worker](contracts/worker.md) · [ACP](contracts/acp.md) · [Bridge and relay](contracts/bridge.md) · [Quickstart](quickstart.md). Task generation follows planning.

### Source Code (repository root)

| Planned path | Responsibility |
| --- | --- |
| apps/sidecar/src/harness/freehand/index.ts | Only consumer entry. Compose supervisor, ACP and private bridge. Never register production routes. |
| Same module, process.ts and process-contracts.ts | Validated configuration, exclusive ownership, launch and cleanup. Consume the initialize operation without duplicating protocol parsing. |
| Same module, acp-client.ts, acp-contracts.ts and acp-schemas.ts | Byte framing, method schemas, correlation, notifications and deadlines. No credential access. |
| Same module, inference-bridge.ts | Private HTTP/SSE, grant checks, admission, upstream cancellation and relay supervision. Pure reservation and settlement rules depend only on typed inputs. |
| apps/sidecar/src/agent/model.ts | Expose the existing URL validator for its second consumer. Preserve current resolution. Inject the bound connection service method from composition. |
| integrations/freehand/loopback_relay.py, integrations/freehand/worker.py and integrations/freehand/worker_lease.ps1 | WSL-local stream transport and direct launch. No upstream fork, gateway selection or credential lookup. |
| apps/sidecar/test/harness/ | Three feature suites plus opt-in NAT exercise in the bridge suite. |

**Structure decision** — Harness commands flow through transport adapters to pure rules and schema-derived contracts. The composition edge supplies effects. Events return to the local caller only. Use plain functions and discriminated unions for the transitions in the data model. Update [ownership](../../docs/architecture/ownership.json) and architecture checks for new state owners without claiming delivery of future harness orchestration.

## Frontend System Design and Decisions

The [spec assessment](spec.md#frontend-architecture-impact-mandatory-for-every-feature-including-backend-only-work) traces the boundary through production SSE, Tauri and React. The [catalog](../../docs/frontend-architecture.md) and [014 matrix](../../docs/architecture-coverage.md#014-freehand-acp-and-inference-bridge) retain 33 decisions. The following mappings expand the applicable rows.

### RADIO Design Evidence

| Dimension | Evidence |
| --- | --- |
| Requirements | Stories 1–3, FR-001–010, NFR-001–003 and SC-001–007 cover start, replay, failure, cancellation and private streaming. |
| Architecture | Supervisor owns children. Client owns session delivery. Bridge owns grants and reservations. Existing connection service owns authorization. See D1–D5 in research. |
| Data model | Versioned leases, worker generations, session epochs, request IDs and per-run ledgers in the data model. No new durable conversation authority. |
| Interface design | Three contracts below define allowed operations, terminal events and recovery. No management, UI or IPC additions. |
| Optimizations | Measure elapsed time, queue high-water marks, first delta ordering and residual handles under the quickstart workloads. No credential caching or speculative retries. |

### Slice ownership and evidence

| Slice and owner | Concepts | Decision and contract | Automated and runtime evidence |
| --- | --- | --- | --- |
| P · supervisor | FE10, FE16, AI04, AI08 | D1–D2 [worker](contracts/worker.md) | SC-001/003/004. Guard probes in E, fake child, dual-owner race, stale recovery and real WSL handshake. |
| A · ACP client | FE06, FE08, FE13, AI02, AI03, AI05, AI06, AI07, AI15 | D3 [ACP](contracts/acp.md) | SC-002/003. Byte fixtures, pressure, ordering, replay, disconnect and real session round trip. |
| B · bridge | FE15, AI01, AI16 | D4–D5 [bridge](contracts/bridge.md) | SC-004/005/006. Four connection families, relay drift, interrupted SSE, rotation and ceiling races. |
| E · harness composition | FE01, FE17 | D1–D5 [runtime recipe](quickstart.md) | SC-007. Legacy regressions, architecture lint and real NAT chain. |

P and A use handshakeOnly with no inference endpoint. The host verifies InstallationManifest v1 before launch. The module index accepts only a harness-owned mock for real-worker prompts. Require OPENAGENT_BRIDGE_MODE=1, guarded in-process ACP, tool_bash denial before process creation and exact api_base pinning. Fail closed when any guard is unavailable. AI08 covers denial only. No approval or execution integration is introduced.

Inject a versioned ModelPricingAndLimitsSnapshot at run creation. Test the atomic ledger and HTTP races separately from serialized relay turns. Prioritize host abort over queue progress. The bridge contract defines terminal denials and a failure watchdog independent of upstream retries. B adds authenticated streaming and E completes its cross-process verification. Each slice updates [parity](../../docs/freehand/feature-parity.md), architecture coverage, integration README and relevant ownership evidence before advancing. Run read-only analysis after task generation and resolve critical findings before coding.

### Design System, Component Contracts & Visual Deviation Register

No new components, themes, icons, states or visual deviations. No accessibility or design-system waiver. A change reaching a view or Desktop transport reopens the specification, design, matrix and runtime checks.

### Actual Desktop Runtime Verification Plan

The current scope has no Desktop runtime entry change. Run the real Windows Bun and WSL2 exercise in [quickstart](quickstart.md). If scope reaches Desktop, require the authenticated Tauri v2 WebView2 runtime, keyboard and focus checks, contrast, 200% scaling, reduced motion, narrow layout and zero console errors. Browser preview cannot close that gate. Record unavailable checks as open.

## Complexity Tracking

No constitutional exception requested. Phase 0 and Phase 1 design reviews pass. Functional acceptance, pre-merge checks, boundary verification, actual runtime and revision-specific matrix evidence remain open for implementation.
