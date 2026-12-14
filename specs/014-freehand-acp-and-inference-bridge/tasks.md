---
description: "Freehand ACP and private inference bridge delivery under OpenAgent Constitution 1.6.0"
---

# Tasks: Freehand ACP and private inference bridge

**014-freehand-acp-and-inference-bridge** · `feature/freehand-integration` · Roadmap 5.2–5.4

Use the [spec](spec.md), [plan](plan.md), [research decisions](research.md), [data model](data-model.md), [verification contract](verification.md) and [quickstart](quickstart.md). All three stories are P1. The order follows the dependencies of the integrated exercise.

## Format and path conventions

Paths start at the repository root. Each task has an ID. [P] permits parallel work only within the groups listed below once prerequisites pass. Story labels identify acceptance ownership. Field references use the exact names in the canonical field dictionary of data-model.md. P, A, B and E in the verification guide mean worker, ACP, bridge and integrated runtime respectively.

## Phase 1: Setup & Pre-Edit Governance

- [X] T001 Run read-only /speckit-analyze against `specs/014-freehand-acp-and-inference-bridge/tasks.md`, the design artifacts and `docs/architecture-coverage.md`. Resolve critical findings outside analysis and repeat until clear before coding.
- [X] T002 Read `AGENTS.md`, `.specify/memory/constitution.md`, applicable workspace instructions and the local skills mapped in `specs/014-freehand-acp-and-inference-bridge/plan.md`. Inspect existing sidecar, gateway and pinned upstream sources. Confirm no production, tool, approval, sandbox or Desktop wiring.
- [X] T003 Record the starting revision, dirty files and baseline pre-merge results using `specs/014-freehand-acp-and-inference-bridge/quickstart.md`. Check Windows, Ubuntu NAT WSL2, unprivileged user, clean pin and locked venv with `integrations/freehand/scripts/verify-freehand-env.sh`. Keep unavailable gates open.

## Phase 2: Foundational (Blocking Prerequisites)

- [X] T004 [P] Map the harness index, child ownership, ACP delivery and ledger responsibilities in `docs/architecture/ownership.json`. Preserve the existing orchestration deferral and real-tool restriction. Confirm classified dependency direction against `docs/architecture/layers.json`.
- [X] T005 [P] Build deterministic clock, synthetic credential sentinels and resource tracking fixtures shared by the three suites in `apps/sidecar/test/fixtures/freehand.ts`. Forbid real credentials and external destinations in fixture construction (D1).
- [X] T006 Add boundary regressions in `scripts/architecture/architecture.test.ts` for the allowed sidecar entry point, forbidden deep imports and cycles, and unchanged production execution. Run the architecture suite and baseline lint before extending the module.

**Checkpoint** — Require T001–T006 before story implementation. Write contract tests first and confirm failures exercise the intended behavior.

## Phase 3: User Story 1 - Start and retire a trusted worker (P1, MVP)

**Goal** — Establish exclusive, recoverable worker ownership and verify identity before use (D1–D2, FR-001–003, NFR-001–003).

**Independent test** — With a controlled peer and isolated home, complete ten cycles, recover after a forced exit and reject unsafe starts. Verify a real pinned handshake and shutdown without prompting or inference.

### Automated tests and contract checks

- [X] T007 [P] [US1] Write [worker contract](contracts/worker.md) tests in `apps/sidecar/test/freehand-process.test.ts` for trusted paths, private permissions, competing owners, stale records, reused PIDs, environment sentinels, handshake identity and timeout, split stderr secrets, startup cancellation, crashes, stuck descendants and idempotent stop. Assert single settlement and zero residual resources. Test wrong commit/version, swapped executable at the same path, worker and lock drift, untrusted manifest replacement and missing bridge mode.
- [X] T008 [P] [US1] Build a controllable child peer in `apps/sidecar/test/fixtures/freehand-worker.ts` supporting malformed identity, silent startup, stdout and stderr separation, diagnostic floods, early exit and ignored EOF. Use the shared fixture interface from T005.
- [X] T009 [US1] Add an opt-in Windows/WSL lifecycle test to `apps/sidecar/test/freehand-process.test.ts` with private temporary data, a harmless descendant and a separate unrelated process. Check lease contention, launcher loss, stale sweep, full tree cleanup and a clean restart. Use handshakeOnly and the exact P selector in quickstart.

### Implementation

- [X] T010 [US1] Parse trusted configuration, derive canonical types and define lifecycle failures in `apps/sidecar/src/harness/freehand/process-contracts.ts`. Apply [data-model.md](data-model.md) fields `WorkerConfig.manifest`, `WorkerConfig.distro`, `WorkerConfig.user`, `WorkerConfig.dataRoot`, `WorkerConfig.homeId`, `WorkerConfig.cwd`, `WorkerConfig.connectionId`, `WorkerConfig.pinnedModel`, `WorkerConfig.timeouts`, `WorkerConfig.handshakeOnly`. Validate the closed InstallationManifest v1 schema and explicit handshakeOnly selection.
- [X] T011 [US1] Implement exclusive handle lifetime through control-pipe EOF in `integrations/freehand/worker_lease.ps1` and atomic recovery records plus identity-checked sweep in `apps/sidecar/src/harness/freehand/process.ts`. Block ambiguous takeovers. Apply [data-model.md](data-model.md) fields `Lease.schemaVersion`, `Lease.homeId`, `Lease.generation`, `Lease.owner.pid`, `Lease.owner.birthTime`, `Lease.children[].platform`, `Lease.children[].pid`, `Lease.children[].birthTime`, `Lease.children[].wslBootId`, `Lease.children[].processGroup`. Verify host-pinned manifest provenance, ACLs and helper identity before lease acquisition.
- [X] T012 [US1] Verify absolute installation identities, root confinement, ACLs, Linux ownership and clean profiles in `apps/sidecar/src/harness/freehand/process.ts`. Launch hidden shell-free dedicated pipes with explicit distro and user. Implement isolated environment reconstruction, private bootstrap record, process group identity and guarded in-process entry in `integrations/freehand/worker.py` per worker contract. Use handshakeOnly for P and A. Check SHA-256 and canonical identities against the trusted manifest before launch. Require OPENAGENT_BRIDGE_MODE=1. Stub Agent.tool_bash before Popen, deny alternate api_base at every send and implement the guarded in-process ACP entry and self-check.
- [X] T013 [US1] Implement the shared bounded JSON-RPC line reader and strict initialize exchange in `apps/sidecar/src/harness/freehand/acp-client.ts`, `apps/sidecar/src/harness/freehand/acp-schemas.ts` and `apps/sidecar/src/harness/freehand/acp-contracts.ts`. Derive result types, enforce startup deadline and reject wrong identity before readiness.
- [X] T014 [US1] Implement pure supervisor transitions, allowlisted diagnostic ring, delegated initialize, abort, graceful EOF, verified WSL group cleanup, Windows taskkill escalation and final lease release in `apps/sidecar/src/harness/freehand/process.ts`. Expose startWorker, stop and closed via `apps/sidecar/src/harness/freehand/index.ts`. Apply [data-model.md](data-model.md) fields `Worker.generation`, `Worker.state`, `Worker.handles`, `Worker.stderrRing`, `Worker.outcome`. Enforce handshakeOnly with no relay, endpoint, grant or inference. Reject prompts locally.
- [X] T015 [US1] Run `apps/sidecar/test/freehand-process.test.ts` offline and with OPENAGENT_TEST_FREEHAND_WSL=1 on the verified host. Require T009 to execute. Measure startup, ring peak, forced cleanup and residual processes. Run the per-slice gates in `specs/014-freehand-acp-and-inference-bridge/quickstart.md`.
- [X] T016 [US1] Document launch and recovery in `integrations/freehand/README.md`, reconcile `docs/architecture/ownership.json` and record P results in `docs/architecture-coverage.md` and `docs/freehand/feature-parity.md`. Leave full inference checks open.

**Checkpoint** — P proves isolated lifecycle and safe restart. The MVP ends here.

## Phase 4: User Story 2 - Follow and interrupt a session (P1)

**Goal** — Deliver ordered session updates and settle each caller once during replay, cancellation and transport faults (D3, FR-004–006, NFR-001–003).

**Independent test** — Drive two sessions with a controlled byte stream, reverse replies and interleave 1,000 updates. Verify exact byte limits, safe recovery, bounded overload and cancellation without requiring the bridge.

### Automated tests and contract checks

- [X] T017 [P] [US2] Write [ACP contract](contracts/acp.md) tests in `apps/sidecar/test/freehand-acp.test.ts` for every method and update variant, pre-reply replay, cumulative snapshots, invalid saved routes, concurrent sessions, unknown or duplicate IDs, RPC errors, pre-abort, timeout, quarantine, disconnect and listener disposal. Assert inert tool content. Assert priority cancellation bypasses a blocked notification reader and rejects prompt sends in handshakeOnly.
- [X] T018 [P] [US2] Add sanitized ACP wire vectors in `apps/sidecar/test/fixtures/freehand-acp.ts` from `third_party/freehand/tests/test_acp.py`. Generate split UTF-8, adjacent lines, invalid middle frames, truncated EOF, exact and excess byte boundaries, unterminated excess input and ordered replay with a slow reader.
- [X] T019 [US2] Exercise T018 in `apps/sidecar/test/freehand-acp.test.ts`. Assert byte and count high-water marks, controlled stall termination and cancellation during pressure. Add an opt-in real-worker create and reload case in handshakeOnly without an endpoint and assert local prompt rejection. Use the exact A selector from quickstart and verify zero provider calls.

### Implementation

- [X] T020 [US2] Extend ingress parsers and derive typed results, errors and inert notification variants in `apps/sidecar/src/harness/freehand/acp-schemas.ts` and `apps/sidecar/src/harness/freehand/acp-contracts.ts`. Apply [data-model.md](data-model.md) fields `Update.sessionKey`, `Update.epoch`, `Update.ordinal`, `Update.sessionUpdate`, `Update.content`, `Update.toolCallId`, `Update.snapshot`.
- [X] T021 [US2] Extend T013 in `apps/sidecar/src/harness/freehand/acp-client.ts` with strict decode and delimiter recovery, serialized bounded writes, response matching, per-method timers, AbortSignal disposal and terminal disconnect handling. Implement pure transitions for [data-model.md](data-model.md) fields `Request.generation`, `Request.id`, `Request.method`, `Request.sessionId`, `Request.deadline`, `Request.completion`. Wire session/cancel and run AbortSignal to a synchronous out-of-band abort callback before any queue wait.
- [X] T022 [US2] Implement session/new and session/load in `apps/sidecar/src/harness/freehand/acp-client.ts`. Inject leased saved-route checks from `apps/sidecar/src/harness/freehand/process.ts`, register replay before load and invalidate ambiguous epochs. Apply [data-model.md](data-model.md) fields `Session.generation`, `Session.sessionId`, `Session.cwd`, `Session.phase`, `Session.currentPromptId`, `Session.replayEpoch`, `Session.deliveryOrdinal`.
- [X] T023 [US2] Implement prompt, cancel notification, bounded ordered update subscription, snapshot replacement and drain-or-retire behavior in `apps/sidecar/src/harness/freehand/acp-client.ts`. Connect cancellation to an injected run abort callback. Expose typed session operations via `apps/sidecar/src/harness/freehand/index.ts`.
- [X] T024 [US2] Run `apps/sidecar/test/freehand-acp.test.ts` offline and with OPENAGENT_TEST_FREEHAND_WSL=1. Require real create/load and rerun P plus the per-slice gates in `specs/014-freehand-acp-and-inference-bridge/quickstart.md`. Record ordered counts, buffer peaks and settlement timing.
- [X] T025 [US2] Document replay, overload and cancellation semantics in `integrations/freehand/README.md`. Reconcile `docs/architecture/ownership.json` and record A evidence in `docs/architecture-coverage.md` and `docs/freehand/feature-parity.md`.

**Checkpoint** — A passes independently. Prompting a real worker waits for the controlled mock in US3.

## Phase 5: User Story 3 - Use the selected connection privately (P1)

**Goal** — Enforce scoped access, admission and streaming through the private NAT relay (D1, D4–D5, FR-007–010, NFR-001–003).

**Independent test** — Use a synthetic connection service and an inert HTTP client against a mock gateway. Inspect both directions for all four connection families, race the final allowance and interrupt streams. Then run E with the real worker and controlled text only.

### Automated tests and contract checks

- [X] T026 [P] [US3] Write [bridge contract](contracts/bridge.md) tests in `apps/sidecar/test/freehand-inference-bridge.test.ts` for OpenAI, Anthropic, Gemini and custom fixtures. Cover malformed and expired grants, management isolation, route and model overrides, headers, redirects, poisoned global key, credential rotation and revocation during lookup, disconnect and secret leakage. Require both X-OpenAgent-Session and the Grant bearer. Reject either alone, forged, swapped or duplicate, and assert zero host-secret exposure in WSL, logs and upstream requests.
- [X] T027 [P] [US3] Build a loopback mock in `apps/sidecar/test/fixtures/freehand-bifrost.ts` with gated first delta, fragmented text, reasoning, tool and usage streams, Retry-After, corruption, truncated EOF and observed abort. Keep the real-worker path restricted to fixed text and reject tool output before forwarding. Add the pinned worker.py guard probe and local canary fixture. Verify Bash denial before subprocess.Popen, zero marker or alternate connections and rejection of a tampered saved route and arbitrary fixture destination.
- [X] T028 [P] [US3] Define shared relay v1 golden frames in `apps/sidecar/test/fixtures/freehand-relay.json` and Python conformance tests in `integrations/freehand/test_loopback_relay.py` for split lengths, bad IDs, invalid transitions, busy rejection, disconnect after end, stall and EOF.
- [X] T029 [US3] Consume T027–T028 in `apps/sidecar/test/freehand-inference-bridge.test.ts`. Assert relay drift detection, first-fragment timing, detailed usage, safe SSE errors, cancellation and no implicit retry. Race final request, token and cost allowances separately. Cover missing pricing, inconsistent usage, duplicate settlement, interrupted spend, worker replacement and independent runs. Race dual-authenticated InferenceBridge HTTP requests directly and test RunLedger atomicity separately. Test two serialized relay turns and overlap rejection. Saturate notification and relay queues together for both abort paths. Test PRICING_UNKNOWN, invalid limits, frozen versions, verified zero and terminal response codes.
- [X] T030 [US3] Add the opt-in “NAT WSL2 real Freehand” exercise from `specs/014-freehand-acp-and-inference-bridge/quickstart.md` to `apps/sidecar/test/freehand-inference-bridge.test.ts`. Require positive execution when enabled. Assert both listener addresses, management denial, complete prompt, live reload, cancel, relay death, grant invalidation, restart cleanup and no synthetic leaks. Use the three exact E selectors from quickstart, including the pinned negative tests even when external services are absent. Execute T027 guard probes, two back-to-back turns, combined pressure cancellation within two seconds, and pinned persistent failure and budget exhaustion cases. Assert the retry ceiling, one terminal outcome and no later dispatch.

### Implementation

- [X] T031 [US3] Implement scoped HMAC issuance, canonical bearer parsing, timingSafeEqual verification and terminal revocation in `apps/sidecar/src/harness/freehand/inference-bridge.ts`. Apply [data-model.md](data-model.md) fields `Grant.generation`, `Grant.nonce`, `Grant.connectionId`, `Grant.pinnedModel`, `Grant.hostSessionBinding`, `Grant.expiresAt`, `Grant.activeRunId`. Keep Rust session authentication independent of Grant validation.
- [X] T032 [US3] Implement pure atomic admission, pricing, reservation and exhaustion transitions in `apps/sidecar/src/harness/freehand/inference-bridge.ts`. Apply [data-model.md](data-model.md) fields `RunLedger.runId`, `RunLedger.snapshot.pricingVersion`, `RunLedger.snapshot.providerId`, `RunLedger.snapshot.pinnedModel`, `RunLedger.snapshot.contextWindow`, `RunLedger.snapshot.maxOutputTokens`, `RunLedger.snapshot.inputRate`, `RunLedger.snapshot.outputRate`, `RunLedger.ceilings.requests`, `RunLedger.ceilings.tokens`, `RunLedger.ceilings.cost`, `RunLedger.spent`, `RunLedger.reserved`, `RunLedger.attemptSequence`, `RunLedger.status`. Inject and freeze ModelPricingAndLimitsSnapshot at run creation. Fail closed on unknown USD prices or limits.
- [X] T033 [US3] Implement pre-dispatch release, dispatch charging, final reconciliation and uncertain-spend handling in `apps/sidecar/src/harness/freehand/inference-bridge.ts` for [data-model.md](data-model.md) fields `Attempt.runId`, `Attempt.attemptNumber`, `Attempt.reservation`, `Attempt.abortController`, `Attempt.finalUsage`, `Attempt.status`. Use exact integer ceiling arithmetic for both directions and register each AbortController before awaiting I/O.
- [X] T034 [P] [US3] Implement the Python side of relay v1 in `integrations/freehand/loopback_relay.py` with ephemeral loopback bind, bounded HTTP and pipe framing, concurrent disconnect detection, flush, cancel and shutdown. Run T028 under the pinned interpreter. Serialize back-to-back exchanges and reject worker-supplied session headers.
- [X] T035 [P] [US3] Expose the existing trusted inference URL validator in `apps/sidecar/src/model-resolver.ts`. Preserve legacy behavior and add regression cases in `apps/sidecar/test/freehand-inference-bridge.test.ts` for disallowed origins and global fallback isolation.
- [X] T036 [US3] Implement the dedicated Bun listener in `apps/sidecar/src/harness/freehand/inference-bridge.ts`. Enforce the bridge contract for path, method, body, headers and authentication. Reserve before lookup, inject the bound resolveCredential method, recheck authority, overwrite model, build fresh x-bf-vk headers and disable redirects. Require both host session secret and worker bearer before admission. Preserve the separate management route policy.
- [X] T037 [US3] Implement bounded incremental SSE parsing in `apps/sidecar/src/harness/freehand/inference-bridge.ts`. Preserve text, tool, reasoning and usage details, validate final accounting and termination, sanitize errors and Retry-After, and propagate peer, deadline and run cancellation to fetch and reader. Abort fetch out of band on turn cancellation. Emit terminal BUDGET_EXCEEDED, GRANT_REVOKED and AUTH_INVALID without retry guidance. Enforce the bridge failure threshold and watchdog even during backoff.
- [X] T038 [US3] Implement host relay framing and correlation in `apps/sidecar/src/harness/freehand/inference-bridge.ts`. Supervise relay startup, verified process identity, CLI pinning and failure cleanup in `apps/sidecar/src/harness/freehand/process.ts`. Connect grant activation, run binding, abort and teardown via `apps/sidecar/src/harness/freehand/index.ts` without registering production routes. Require the owned mock and guarded worker.py for bridge mode. Pin the relay origin and block arbitrary targets. Inject the Rust-issued X-OpenAgent-Session only in the host adapter and bind the active attempt abort path independently of pipe queues.
- [X] T039 [US3] Run B and E using `apps/sidecar/test/freehand-inference-bridge.test.ts` and `specs/014-freehand-acp-and-inference-bridge/quickstart.md`. Verify zero unauthorized forwards, exact deltas and accounting, cancellation within two seconds, no public listeners and clean disposal. Run the per-slice gates.
- [X] T040 [US3] Document private routing, budgets, relay failures and safe exercise boundaries in `integrations/freehand/README.md`. Reconcile `docs/architecture/ownership.json` and record B and E evidence in `docs/architecture-coverage.md` and `docs/freehand/feature-parity.md`.

**Checkpoint** — B verifies tool fragments only with an inert reader. E requires the actual NAT chain with no real keys.

## Phase 6: Verification, Documentation & Evidence-Based Closeout

- [X] T041 [P] Run typecheck, build:types, lint and all three offline workspace suites from `specs/014-freehand-acp-and-inference-bridge/quickstart.md`. Verify `apps/sidecar/test/agent.test.ts` and `scripts/architecture/architecture.test.ts` preserve LegacySdkEngine, closed real tools and zero new forbidden edges.
- [X] T042 [P] Run cargo fmt --check, cargo clippy -- -D warnings and cargo test against `apps/desktop/src-tauri/Cargo.toml`. Capture individual outcomes for the delivered revision.
- [X] T043 Repeat the P, A and E opt-in exercises on the delivered revision using `specs/014-freehand-acp-and-inference-bridge/quickstart.md`. Check test counts, NAT mode, cleanup, redaction and current evidence. Confirm no changes to Desktop, IPC, accessibility or visual behavior against `specs/014-freehand-acp-and-inference-bridge/plan.md`. Reopen affected gates if the boundary moved.
- [X] T044 Audit functional, pre-merge, visual and accessibility scope, actual runtime and evidence gates against `docs/frontend-architecture.md`. Finalize revision, commands, counts and sanitized results in `docs/architecture-coverage.md` and `docs/freehand/feature-parity.md`. Keep failures, skips and unavailable checks open. Mark delivered only with passing evidence.

## Architecture Traceability and Closeout

[014 matrix](../../docs/architecture-coverage.md#014-freehand-acp-and-inference-bridge) retains the 15 exclusions. Each row below applies to every ID listed. Runtime E complements controlled fault cases. T041–T044 recheck every slice.

| Concept ID | Criterion | Slice | Implementation | Automated checks | Runtime | Documentation |
| --- | --- | --- | --- | --- | --- | --- |
| FE10, AI04 | SC-001 | US1 | T010–T014 | T007–T009 | T015 | T016 |
| FE16 | SC-003 | US1 | T013–T014 | T007–T008 | T015 | T016 |
| FE06, FE08, AI03 | SC-002 | US2 | T020–T023 | T017–T019 | T024, T039 | T025 |
| AI05, AI06, AI07, AI15 | SC-002 | US2 | T020–T023 | T017–T019 | T024, T039 | T025 |
| FE13, AI02 | SC-003 | US2 | T014, T021–T023 | T007, T017–T019 | T015, T024 | T016, T025 |
| AI08 | SC-004 | US1, US3 | T012, T014, T038 | T007, T027, T030 | T039 | T016, T040 |
| FE15 | SC-004 | US1, US3 | T012, T014, T031, T034–T038 | T007, T026–T030 | T015, T039 | T016, T040 |
| AI01 | SC-005 | US3 | T021, T023, T034, T036–T038 | T026–T030 | T039 | T040 |
| AI16 | SC-006 | US3 | T032–T033, T036–T037 | T029–T030 | T039 | T040 |
| FE01, FE17 | SC-007 | Integrated | T004, T014, T023, T038 | T006, T030, T041 | T039, T043 | T040, T044 |

## Dependencies and parallel execution

```text
T001 → T002 → T003 → (T004 + T005) → T006
  → US1 (T007–T016) → US2 (T017–T025) → US3 (T026–T040)
  → (T041 + T042) → T043 → T044
```

Execute sequentially except the following independent groups. Join each group before proceeding.

- Setup and foundation pair T004 with T005 after T003.
- US1 pairs T007 with T008 after T006 using the worker contract.
- US2 pairs T017 with T018 after T016 using the ACP contract.
- US3 runs T026, T027 and T028 together after T025. Pair T034 and T035 after T033.
- Closeout runs T041 and T042 together after T040.

## Implementation strategy

Deliver the US1 supervision MVP first. Extend the same transport for US2 and verify it with a scripted peer. Test US3 independently with synthetic connections before enabling the opt-in NAT exercise. Each slice must pass its own checks and update its evidence. Keep production integration, Bash, writable Docker copies, approvals and Desktop changes outside 014.
