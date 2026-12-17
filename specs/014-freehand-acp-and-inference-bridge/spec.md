> **Historical record.** This specification documents work completed before the Phase 9 desktop cutover (2026-12-15). Any React/Astryx/Vite/Tauri desktop presentation it describes was removed from the repository; current governance lives in [AGENTS.md](../AGENTS.md), [docs/frontend-architecture.md](../docs/frontend-architecture.md), and `docs/architecture/*.json`. See [specs/README.md](../README.md) for what remains live.
>
> **Amended 2026-12-17 (agent-only).** OpenAgent has no Chat mode, no Agent mode selector and no user-facing Freehand feature. Freehand is the target sole internal production harness. The harness is disconnected from production only until the 015 engine boundary and rollout gates land. Test paths moved to `apps/sidecar/test/harness/` and `agent/model.ts`. See [the parity matrix](../../docs/freehand/feature-parity.md) and [the revised plan](../../docs/freehand/audit/05-implementation-plan.md).

# Feature Specification: Freehand ACP and private inference bridge

**Feature Branch**: `feature/freehand-integration`

**Created**: 2026-12-14

**Status**: Draft for planning

**Input**: Feature 014-freehand-acp-and-inference-bridge, [roadmap phases 5.2–5.4](../../docs/freehand/implementation-roadmap.md).

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Start and retire a trusted worker (Priority: P1)

An operator needs to know that exactly one compatible worker owns a private home and that a failed start leaves the next attempt safe.

**Why this priority** — Every session depends on establishing the worker's identity and isolating its data.

**Independent Test** — Start controlled workers with a temporary home and fake secrets. Inspect child settings, diagnostics, descendants and ownership after each exit.

**Acceptance Scenarios**

1. **Given** a trusted installation and private home, **when** the worker confirms its identity, **then** it becomes ready once and a competing start cannot disturb it.
2. **Given** a substituted executable, unsafe home, silent startup or incompatible identity, **when** startup is attempted, **then** readiness is denied and the operator receives a specific sanitized reason.
3. **Given** active work, **when** the worker crashes or ignores shutdown, **then** callers learn the outcome once, descendants stop and a restart can reclaim only verified abandoned resources.

### User Story 2 - Follow and interrupt a session (Priority: P1)

An integration tester can create or reopen a session, follow its progress and interrupt a prompt without corrupting another session.

**Why this priority** — Lost updates and misdirected answers would make subsequent integration unreliable.

**Independent Test** — Replay recorded exchanges through a controlled peer with fragmented messages, delayed replies and a slow reader.

**Acceptance Scenarios**

1. **Given** overlapping requests, **when** replies arrive in reverse order alongside session history and live updates, **then** each caller receives its own result and each session retains the original update order.
2. **Given** an interrupted or expired prompt, **when** a late answer arrives, **then** it cannot complete a newer prompt or reverse cancellation.
3. **Given** a malformed message followed by a valid one, **when** both arrive together, **then** the valid one remains usable. Sustained overload ends explicitly before memory grows beyond the configured limit.

### User Story 3 - Use the selected connection privately (Priority: P1)

A connection owner needs a worker to stream answers through the chosen model without learning provider credentials or spending beyond the run allowance.

**Why this priority** — The feature cannot accept live traffic safely without route isolation and enforceable limits.

**Independent Test** — Use a simulated gateway and synthetic credentials for OpenAI, Anthropic, Gemini and custom connections. Inspect both sides of the exchange.

**Acceptance Scenarios**

1. **Given** a valid worker grant, **when** the gateway pauses after its first fragment, **then** the worker receives that fragment before completion and later receives the remaining content and exact usage.
2. **Given** an invalid grant, route override or exhausted allowance, **when** the worker requests inference, **then** the gateway receives no request for that attempt.
3. **Given** a credential change between turns, **when** the next request arrives, **then** rotation uses the replacement and revocation denies access. Disconnect invalidates the grant and interrupts active forwarding.
4. **Given** a worker behind network address translation, **when** a prompt is cancelled, **then** the simulated gateway observes cancellation and neither machine exposes a network listener beyond its own loopback interface.

### Edge Cases

- A reused process identifier or unverifiable lock must never authorize killing an unrelated process. Report unresolved ownership and refuse takeover.
- Split multibyte characters, adjacent frames, oversized unterminated input, duplicate replies and partial final messages must never mix sessions or produce false success.
- Slow consumers, relay loss, a gateway error after partial output and missing usage must leave a known terminal outcome. The bridge never replays a billed request. Worker retries must pass admission again.
- A second concurrent request cannot spend the first request's reserved allowance. A stale grant cannot become valid when a new worker reuses a home.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001** — Accept only a trusted, explicitly resolved worker and launcher. Require a private owner-restricted home under sidecar data, outside the workspace and personal Freehand profile. Reject unsafe permissions, substituted binaries or drift from the host-pinned installation manifest before launch. In handshakeOnly mode support local lifecycle and session checks without inference or a relay.
- **FR-002** — Allow one owner per home. On startup reconcile stale ownership and verified orphans. Require immediate initialization confirming protocol 1 and Freehand 0.1.5 within the startup deadline before accepting sessions.
- **FR-003** — On stop, request graceful exit then terminate the entire owned tree after the grace period. On failure, settle all pending work once, close pipes and listeners, revoke access and release ownership after cleanup. Report incomplete cleanup.
- **FR-004** — Support initialization, session creation, loading, prompting and cancellation. Preserve replay and live user messages, assistant messages, thought fragments, tool announcements and subsequent changes with session and tool identities. These events grant no authority to execute tools.
- **FR-005** — Assign increasing request identifiers per worker, correlate replies exactly once and enforce individual deadlines and caller cancellation. Suppress pre-cancelled sends, signal cancellation for active prompts without waiting for an acknowledgement, and discard unknown or settled replies.
- **FR-006** — Validate complete messages at ingress. Accept up to 16 MiB per message excluding the delimiter. Recover at the next delimiter after malformed input, fail oversized or stalled streams explicitly and reject unfinished requests on disconnect.
- **FR-007** — Provide a dedicated inference-only service and supervised private relay. Both ends must use ephemeral loopback listeners. Management, approval, external destinations, redirects and alternative routes must be unreachable. Restrict the real worker to the owned text fixture and deny Bash before process creation.
- **FR-008** — Issue a fresh temporary grant per worker bound to one connection and model. Require both the Rust-issued host session secret and the scoped grant on each bridge request. Only the trusted host adapter may inject the former. Reject conflicting selectors, construct the provider-qualified model from trusted state and resolve the current authorized credential for every request. Deny absent, stale or revoked connections without fallback.
- **FR-009** — Stream text, tool fragments, reasoning and detailed usage in order. Preserve retry guidance only on retryable sanitized failures, distinguish interrupted output from completion and propagate cancellation through the relay to the gateway.
- **FR-010** — Enforce run-wide request, token and cost ceilings including retries. Reserve capacity before admission, reconcile reported usage once and deny further work when remaining capacity cannot be established. Neither reload nor credential rotation resets the allowance. Freeze verified limits and pricing per run. Reject unknown USD pricing. Abort on the first terminal denial or the earlier of three retryable failures and ten seconds after the first failure.

### Non-Functional Requirements *(include applicable frontend, accessibility, performance & security constraints)*

- **NFR-001** — Inherit only explicitly permitted settings. Exclude provider, gateway and container credentials. Keep diagnostics separate, bounded and redacted even for split secrets. No durable grants or provider secrets in worker state, arguments, session messages, errors or logs.
- **NFR-002** — Bound message assembly, outstanding requests, notification backlog and diagnostic storage. Declare finite limits and deadlines in the plan. Under overload, drain or terminate explicitly before the upstream five-second stall threshold. Never silently drop accepted updates.
- **NFR-003** — Keep production execution and Desktop behavior unchanged. Record sanitized failure category, elapsed time and usage totals without prompt content. Verify with synthetic secrets only.

### Key Entities

- **Worker ownership** — The supervisor owns the private home, launch identity, child tree, readiness and cleanup record. Only the ownership evidence needed for restart recovery survives exit.
- **Session and request** — Freehand owns session history. The client owns outstanding request identity, deadline, cancellation and ordered delivery for that worker.
- **Inference grant and run allowance** — The bridge owns grant lifetime and usage reservations. The connection service remains authoritative for provider identity, permitted models and credential validity.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001** — Across ten start/stop cycles plus forced exit and restart cases, zero duplicate owners, surviving owned descendants or unrelated processes terminated. Every invalid start fails within its configured deadline.
- **SC-002** — In a replay of 1,000 interleaved updates across two sessions, all accepted updates arrive in order with zero cross-session deliveries. Every request settles once, including timeout and cancellation cases.
- **SC-003** — At the message limit and one byte above, valid input succeeds and excess input fails within the storage bound. A blocked reader produces a controlled outcome within five seconds. Every fault case yields a distinguishable, redacted reason.
- **SC-004** — Across all four connection families, zero unauthorized forwards and zero synthetic secret leaks. Every allowed request uses the selected model and current credential. Either credential alone fails. Every expired grant fails. Real-worker Bash probes spawn zero processes and alternate targets receive zero connections.
- **SC-005** — All streamed fragments and usage fields match the reference exchange. The first fragment arrives before the final one is released. Cancellation reaches the simulated provider within two seconds on a local test host even with both notification and relay queues full.
- **SC-006** — At each ceiling race two direct InferenceBridge HTTP requests and independently two RunLedger reservations for the last allowance. Exactly one succeeds in each race with zero double accounting. Separately complete two consecutive relay turns in order without deadlock.
- **SC-007** — Two consecutive completed prompts and one interrupted prompt pass on the target host with no external credentials, public listeners or changes to existing Agent Mode behavior. Architecture checks report zero new forbidden dependencies.

## Scope Boundaries & Assumptions

**In scope** — Sidecar supervision, Agent Client Protocol (ACP) sessions and private inference through Bifrost, including the Windows and NAT WSL2 boundary. See the [verification contract](verification.md) for exact compatibility constraints and test locations.

**Explicitly excluded** — No AgentRunManager refactor or change to LegacySdkEngine as production default (015). No Bash bridge, writable Docker copies or permission and approval work (015–016). No Desktop surfaces (020), new durable transcript store or production routing.

**Assumptions** — Use the [013 baseline](../../docs/freehand/baseline-5.0.md). The harness supplies trusted installation settings, run identity, limits and model pricing. Unavailable pricing under a cost cap blocks admission. Rotation applies on the next request. The two-second cancellation target is mandatory.

## Frontend Architecture Impact *(mandatory for every feature, including backend-only work)*

**Impact summary** — The isolated harness calls the worker and bridge directly. Neither publishes into the production run manager, management event stream, Tauri commands or React state. No new loading, latency, error or focus states reach Desktop.

**Coverage matrix entry** — [014-freehand-acp-and-inference-bridge](../../docs/architecture-coverage.md#014-freehand-acp-and-inference-bridge) classifies all 33 concepts and maps applicable checks to outcomes.

**Reuse & exclusions** — Reuse existing connection authorization and vault ownership. Sharing the management listener would expose unrelated routes. The dedicated listener adds cleanup work but confines worker access. A wildcard listener would violate local isolation.

### RADIO and module responsibilities

Requirements and workload are FR-001–010 and SC-001–007. The supervisor owns startup → ready → stopping → stopped or failed. The session client owns pending → completed, failed, timed out or cancelled. The bridge owns active → revoked grants. Terminal states reject further events. Callers recover through fresh ownership or explicit session load, without implicit replay of a settled prompt.

The harness entry point exposes typed lifecycle and session operations. Transport adapters validate worker and gateway input once and pass canonical events to pure transition, correlation and budget rules. Inject clocks, process control, credential resolution and network effects at composition. No dependency flows from these rules to platform adapters. Bounded queues protect sustained streams without caching credentials.

### Design system, component contracts and Visual Deviation Register

No component, theme, accessibility interaction or visual deviation is introduced. Frontend principles I–X remain unchanged. Reopen design and WebView2 verification if any visible state or Desktop contract changes.

### Runtime verification

Require automated fixtures and the real worker exercise in [verification.md](verification.md). Record revision, environment, commands, sanitized outcomes and remaining failures in the matrix and parity document. Functional, pre-merge, boundary, runtime and evidence checks remain open until verified against the delivered revision.
