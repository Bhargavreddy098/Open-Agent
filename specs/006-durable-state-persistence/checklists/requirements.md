# Feature 006 Requirements Checklist

**Feature**: 006-durable-state-persistence
**Date**: 2026-12-10

---

## FR-001: Durable Persistence Scope

Persist conversation history, messages, drafts, session metadata, workspace associations, model/provider selections, token usage, run history, sanitized tool execution records, approval requests, approval decisions, lifecycle events, and versioned checkpoints.

| Criterion | Test | Status | Evidence |
|-----------|------|--------|----------|
| FR-001.A | Session records persist across restarts | fixture test | |
| FR-001.B | Run records persist across restarts | fixture test | |
| FR-001.C | Approval records persist | fixture test | |
| FR-001.D | Checkpoint records persist | fixture test | |
| FR-001.E | Events persist | fixture test | |
| FR-001.F | Raw credentials NOT persisted | security scan | |
| FR-001.G | Process handles NOT persisted | code review | |

---

## FR-002: Session and Run Lifecycle

Define explicit lifecycle states, permitted transitions, terminal states, cancellation semantics, interruption handling, and recovery behavior. Keep session and run state logically separate. Use stable identifiers. Reject invalid state transitions. Isolate concurrent runs.

| Criterion | Test | Status | Evidence |
|-----------|------|--------|----------|
| FR-002.A | Session has defined states | type test | |
| FR-002.B | Run has defined states | type test | |
| FR-002.C | Invalid transitions rejected | state machine test | |
| FR-002.D | Concurrent runs isolated | concurrency test | |
| FR-002.E | Session/run identifiers stable | fixture test | |
| FR-002.F | State transitions logged | event test | |

---

## FR-003: Checkpoint and Recovery Semantics

Implement durable, versioned checkpoint storage with save, load, list, validation, and deletion interfaces. After unexpected restart, reconcile unfinished runs and mark them as interrupted. Expose checkpoint and recovery metadata for the future harness. Do not automatically replay tool calls.

| Criterion | Test | Status | Evidence |
|-----------|------|--------|----------|
| FR-003.A | Checkpoint save works | fixture test | |
| FR-003.B | Checkpoint load works | fixture test | |
| FR-003.C | Checkpoint validation works | fixture test | |
| FR-003.D | Checkpoint deletion works | fixture test | |
| FR-003.E | Runs marked interrupted on crash | recovery test | |
| FR-003.F | Validated context leaves run interrupted and starts no execution | integration test | |

---

## FR-004: Approval Infrastructure

Implement durable approval request and decision contracts with unique approval IDs, session IDs, run IDs, tool call IDs, workspace IDs, sanitized tool inputs, input hashes, risk classifications, reasons, timestamps, expiration, and resolution metadata. Support pending, approved, denied, expired, and cancelled statuses. Match the full approval binding and defer atomic consumption to future dispatch.

| Criterion | Test | Status | Evidence |
|-----------|------|--------|----------|
| FR-004.A | Approval request stored | fixture test | |
| FR-004.B | Grant decision recorded | fixture test | |
| FR-004.C | Deny decision recorded | fixture test | |
| FR-004.D | Expiration handled | fixture test | |
| FR-004.E | Full binding, idempotent retry and competing decisions | fixture test | |
| FR-004.F | Input hash verification | fixture test | |

---

## FR-005: Event Contracts

Extend existing HTTP/SSE contracts with typed session, run, approval, interruption, and checkpoint lifecycle events. Use stable event identifiers, ordering guarantees within each run, versioned contracts, durable event storage, and reconnection/reconciliation support. Maintain compatibility with existing desktop and sidecar communication patterns.

| Criterion | Test | Status | Evidence |
|-----------|------|--------|----------|
| FR-005.A | Event types defined | type test | |
| FR-005.B | Event IDs are stable/uuid | fixture test | |
| FR-005.C | Ordering within run | fixture test | |
| FR-005.D | SSE streaming events | integration test | |
| FR-005.E | HTTP API for events | integration test | |
| FR-005.F | Reconnection handling | integration test | |

---

## FR-006: HTTP API Extensions

New routes for session, run, approval, and checkpoint operations must be documented and tested.

| Criterion | Test | Status | Evidence |
|-----------|------|--------|----------|
| FR-006.A | GET /v1/sessions documented | API spec | |
| FR-006.B | POST /v1/sessions documented | API spec | |
| FR-006.C | GET /v1/runs documented | API spec | |
| FR-006.D | Approval routes documented | API spec | |
| FR-006.E | Checkpoint routes documented | API spec | |

---

## NFR-001: Security

| Criterion | Test | Status | Evidence |
|-----------|------|--------|----------|
| NFR-001.A | Input sanitization before storage | security test | |
| NFR-001.B | Credentials never persisted | security scan | |
| NFR-001.C | Database file permissions restricted | OS check | |

---

## NFR-002: Reliability

| Criterion | Test | Status | Evidence |
|-----------|------|--------|----------|
| NFR-002.A | ACID transactions | integration test | |
| NFR-002.B | Idempotent operations | fixture test | |
| NFR-002.C | Schema migrations | migration test | |
| NFR-002.D | Crash-safe writes | integration test | |
| NFR-002.E | Foreign key integrity | database test | |

---

## NFR-003: Performance

| Criterion | Test | Status | Evidence |
|-----------|------|--------|----------|
| NFR-003.A | Session query < 10ms | perf test | |
| NFR-003.B | Event insert < 5ms | perf test | |
| NFR-003.C | Checkpoint save < 100ms | perf test | |
| NFR-003.D | Approval decision < 5ms | perf test | |

---

## NFR-004: Retention

| Criterion | Test | Status | Evidence |
|-----------|------|--------|----------|
| NFR-004.A | Sessions retained until delete | fixture test | |
| NFR-004.B | Cascading delete works | fixture test | |
| NFR-004.C | Configurability supported | fixture test | |

---

## Verification Checklist Summary

| Gate | Required Before Closure |
|------|------------------------|
| Typecheck | ✅ TypeScript strict mode |
| Lint | ✅ No ESLint errors |
| Unit Tests | ✅ All fixture tests pass |
| Integration Tests | ✅ Restart persistence verified |
| Architecture | ✅ Dependency edge checks pass |
| Security | ✅ No raw credentials in storage |
| Performance | ✅ Benchmarks meet targets |

---

## Non-Goals (Verified Not Applicable)

| Non-goal | Verification |
|----------|--------------|
| Full agent harness implementation | Code review of implementation scope |
| Automatic tool replay on recovery | Code review verifies no tool replay |
| Multi-user approval workflows | Code review verifies single-tenant design |
| External database (PostgreSQL/MySQL) | Dependency audit shows no new external DB |
| Desktop UI changes | Desktop lint check shows no @openagent/ai imports |