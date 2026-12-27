# Phase 4 Implementation Plan — Unified Agent Execution, Tool Execution Safety, Recovery Coordination, Canonical Transcript Durability, and Bounded Desktop Event Delivery

> **For agentic workers:** REQUIRED SUB-SKILL: Use `superpowers:subagent-driven-development` and `superpowers:test-driven-development` to execute this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.
>
> **Status:** **APPROVED FOR IMPLEMENTATION (Active)** — 12 slices, **29 tasks**; all 5 targeted hostile gap-closure re-reviews completed and resolved.  
> **Date:** 2026-12-27  
> **Workspace:** `D:\craft\code-desktop` (HEAD `0c849f0` on `main`; preserve existing dirty working tree; **zero commits, branches, or worktrees**).  
> **Skill disclosure:** `C:\Users\bharg\.gemini\config\plugins\superpowers\skills\writing-plans\SKILL.md` was read cleanly; `gstack` runtime helper scripts remain unavailable on Windows (degraded mode — structured planning and 6-track independent hostile review workflow executed directly).

**Goal:** Migrate OpenAgent's production main-agent and subagent execution onto the async `GatewayClient` behind `ExecutionMode::{Legacy, Unified}` while closing every confirmed safety, attempt-ledger, permission, MCP, Windows process, transcript durability, recovery, multimodal, and bounded GPUI event-delivery defect — preserving the Phase 3 baseline (`823 passed; 0 failed; 1 ignored`) and all Phase 1–3 contracts.

**Architecture:** Runtime-owned execution services (`GatewayRuntimeHandle`, internal `GatewayClient` + Tokio runtime, `RecoveryCoordinator`, `RunBudgetLedger`) shared by separate main-agent (`session/freehand/turn/`) and subagent (`session/freehand/subagent/`) orchestration loops. One authoritative table-rebuilt SQLite `attempt_records` ledger (Migration v4, `APP_SCHEMA_VERSION = 4`) with exclusive atomic execution claims, per-tool incremental T0–T5 transcript commits carrying explicit `outcome` + `attempt_id` fields, linearizable policy-revocation gating (`PolicyEpochGate`), and a count/byte-bounded `RunEventBridge` with dedicated approval and terminal slots.

**Tech Stack:** Rust Edition 2024 (`msrv = "1.85"`), `gpui-kit = "1.0.0"`, `tokio`, `reqwest`, `rusqlite`, `ring`, `serde`/`serde_json`, `openagent-sandbox-windows` (audited Win32 FFI leaf crate), Node.js guardrails (`scripts/guardrails/`). **Zero new Cargo dependencies.**

**Spec:** [`docs/superpowers/specs/2026-12-27-phase-4-unified-agent-execution-design.md`](../specs/2026-12-27-phase-4-unified-agent-execution-design.md) (incorporating [`investigation`](../specs/2026-12-27-phase-4-unified-agent-execution-investigation.md), [`eng-review`](../specs/2026-12-27-phase-4-eng-review.md), [`phase-3-final-closure-report`](../reports/2026-12-27-phase-3-final-closure-report.md), and [`known-gaps.md`](../../known-gaps.md)).

---

## Global Constraints

- **No `unsafe` outside `crates/openagent-sandbox-windows`** (`unsafe_code = "forbid"` workspace-wide; `#![deny(unsafe_op_in_unsafe_fn)]` inside the leaf crate).
- **Strict Clippy & fmt:** `cargo clippy -j 1 --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check` (Edition 2024, `max_width = 100`, `unwrap_used`/`expect_used`/`panic = "warn"`).
- **Single UI dependency:** `gpui-kit = "1.0.0"`. Zero new dependencies in `Cargo.toml`/`Cargo.lock`.
- **Tokens in `openagent-theme` only; zero cross-feature deps; zero direct feature I/O.**
- **All 7 guardrails must pass:** `arch-check`, `file-size` (`<= 800` lines; trim `streaming_presentation.rs` by ≥1 line in 4.10), `folder-shape`, `doc-check`, `feature-io-check`, `typography-check`, `motion-check`.
- **Windows build discipline:** Always pass `-j 1` to `cargo check` / `cargo test` / `cargo clippy` / `cargo build` to avoid `os error 1455` paging-file exhaustion.
- **No Phase 5/6/7/8 bleed:** Zero `billed_usage` schema changes; zero premature legacy retirement; zero Phase 7 managed-backend security changes; zero Phase 8 certification claims.
- **No destructive history edits:** Never mutate `MIGRATION_1_SQL..MIGRATION_3_SQL` (breaks `migration_checksum`), never overwrite historical `continuation.json`, never erase committed tool results, never touch real user data.
- **Execution mode rule:** `ExecutionMode::Legacy` stays default through Slices `4.1–4.11`. Flip to `Unified` **only** at Slice `4.12` exit after every mandatory gate passes. Never auto-switch mid-run.
- **Preserve Phase 3 baseline:** `823 passed; 0 failed; 1 ignored` (`OPENAGENT_LIVE_GATEWAY=1`). No weakened assertions, widened tolerances, ignored regressions, or serialized-away races.
- **No git mutations during planning or unapproved execution:** Preserve existing dirty working tree; zero commits, branches, or worktrees.
- **Behavioral TDD discipline (Audit D):** Distinguish compile-time contract tests from behavioral RED tests — introduce compile-safe stubs returning legacy/wrong behavior first where feasible so RED proves the *behavior* fails, not just an unresolved symbol.

---

## Review Focus (Top 5 Uncovered Failure Modes Pinned to Task Tests)

1. **Historical `None`/`None` `connection_id` replay leak (`P1`):** User opens a session created before Phase 4 and switches providers with the same `provider_id` — test `p1_none_connection_id_fails_closed_for_sensitive_metadata` in **Task 4.5.1**.
2. **Two workers racing to claim the same `prepared`/`failed_pre_dispatch` execution key (`P2`):** Deterministic barrier forces simultaneous `INSERT`/`UPDATE` claim — test `p2_concurrent_claim_and_retry_allows_exactly_one_owner` in **Task 4.3.2**.
3. **Policy revocation firing in the nanosecond window between SQLite T2 `dispatched` and `CreateProcessW`/`pipe_write` (`P5`):** Deterministic barrier pauses right before `PolicyEpochGate` check while `bump_policy_generation` executes — test `p5_revocation_linearization_blocks_exec_after_bump_returns` in **Task 4.4.2**.
4. **Server returns `Retry-After: 25` when exponential backoff is `500ms`, or `Retry-After: 60` when cap is `30s` (`P4`):** Deterministic `Clock` + `JitterSource` assert we never retry early and decline retries above cap/deadline — test `p4_retry_after_is_minimum_delay_and_declines_over_cap` in **Task 4.7.2**.
5. **Post-dispatch panic/cancel drops `BudgetReservation` while upstream already billed tokens (`P6`):** Test asserts `PostDispatch` drop moves tokens into `outstanding_uncertain_tokens` (blocking concurrent subagent overspend), whereas `PreDispatch` drop refunds 100% — test `p6_budget_reservation_preserves_post_dispatch_uncertainty` in **Task 4.7.3**.

---

## Mandatory Planning Corrections (`P1–P8`) & Final Confirmations

- **P1 (Connection provenance):** Sensitive reasoning/encrypted/signature replay requires `(Some(a), Some(b))` with `a == b` plus matching `provider_id`, `api_kind`, and `model_id` compatibility. `(None, None)` fails closed with `OmittedBlock` diagnostic (plain text/refusal/tool calls/results still replay; historical files untouched).
- **P2 (Atomic execution ownership):** `attempt_records` gains `agent_scope`, `logical_turn_id`, `attempt_seq`, `is_latest`, `claim_owner`, `claimed_at`, `dispatch_count`, `idempotency_key`, `outcome_status`. Partial unique index `(run_id, agent_scope, logical_turn_id, tool_call_id) WHERE logical_turn_id IS NOT NULL AND tool_call_id IS NOT NULL AND is_latest = 1`. Fresh claim = `INSERT prepared (claim_owner, is_latest=1)`. Sequential retry = **atomic single `Immediate` txn** archiving old `failed_pre_dispatch` row (`is_latest=0`, preserving audit evidence) and inserting `attempt_seq + 1`. Dispatch claim = CAS `prepared -> dispatched` checking `claim_owner` + `dispatch_count = 0` + `is_latest = 1`. Verified preflight: 0 FKs, 0 triggers, 1 index (`attempt_records_run_idx`, recreated), 8 legacy columns (`migrations.rs:25-100`).
- **P3 (Cancellation API safety):** No public `Arc<AtomicBool>`. Public `CancelHandle::{cancel, cancel_no_unwind, is_cancelled, observer() -> CancelObserver}` where `CancelObserver` has read-only `is_cancelled(&self) -> bool`. Crate-private `pub(crate) fn legacy_flag_ref(&self) -> &AtomicBool` strictly inside `openagent-runtime` for legacy `ProcessService::run` until Phase 6. Zero direct `.store(...)` outside `CancelToken`.
- **P4 (Retry-After minimum delay):** Valid server `Retry-After` is a **minimum requested delay**. If `d > max_retry_after (30s)` or `d >= remaining_deadline`, **decline retry** (fallback or `HardStopPartial`, zero sleep — never wake at `0ms` left! `GRD-7`). Else sleep `d.max(local_delay.min(30s))`. Overflow-safe parsing; injectable `Clock` + `JitterSource` (prod: `ring::rand::SystemRandom`). Every outbound send (initial, transport retry, schema strip, compaction, fallback) decrements `RunRecoveryBudget.total_sends` and counts inside `LogicalRequestBudget` (`4`/cap `6`).
- **P5 (Revocation linearization & Audit A):** Leaf `PolicyEpochGate` (`Arc<Mutex<PolicyEpochState>>`, pure memory, zero I/O under lock). `bump_policy_generation()` increments `live_generation`, drains registered call tokens, releases lock, calls `cancel_no_unwind()`. Worker acquires `policy_gate` immediately before external `exec`/`spawn`/`pipe_write` (after permission, `PreToolUse`, approval consumption, and T2 claim), verifies `live_generation == pinned && !cancelled`, registers token, releases lock. **Honest guarantee (`Audit A`, `GRE-5`):** zero new *authorization tickets* are issued after `bump_policy_generation()` returns, and registered tickets are immediately cancelled; an OS-preempted worker between lock release and syscall can still enter the syscall (tested honestly with a post-release deterministic barrier!). Post-T2/pre-exec rejection records `outcome: "revoked"` (`is_error: true`, non-retryable). Remote cancellation is explicitly not guaranteed.
- **P6 (Conservative usage reservation):** `BudgetReservation` carries `DispatchPhase::{PreDispatch, PostDispatch}`. `PreDispatch` drop refunds 100%; `PostDispatch` drop moves `reserved_tokens` to `outstanding_uncertain_tokens` (counted against budget cap). Distinct methods: `reconcile_observed`, `reconcile_partial`, `reconcile_estimated`. Zero Phase 5 billing schema changes.
- **P7 (Cross-store durability T4 vs T5):** If T4 (`transcript.json`) succeeds and T5 (`attempt_records`) fails: preserve confirmed transcript outcome; never repeat external execution; record bounded `PendingReconciliation` + emit `HarnessNotice`; distinct sibling keys may proceed only if SQLite accepts their T2 claim (if SQLite dead/readonly, fail closed). Reconciliation requires **all three**: matching `attempt_id`, matching full `ToolExecutionKey`, and valid explicit Phase-4 `outcome` (mismatch → critical warning + leave `OutcomeUnknown`). `repair.rs`, compaction, checkpoint restore, and `bash` self-edit checks never fabricate/overwrite committed `outcome`+`attempt_id` messages.
- **P8 (Multimodal unsupported-content handling):** Never silently turn unsupported image tool results into successful text-only results. Add `ToolResultRepresentation::{Complete, PartialUnsupportedMedia { omitted_images, reason }}` and `CompileOptions.require_lossless_tool_results: bool` (returning typed `CompileError::UnsupportedMultimodalToolResult` when `true`). Compatibility downgrade retains all `Text` parts, inserts placeholder text naming omitted image count, emits `ConversionDiagnostic::UnsupportedMultimodalToolResult` + `PartialUnsupportedMedia`, and surfaces a user-visible `HarnessNotice`. Original `ToolResultContent::Blocks` stays preserved in `transcript.json`.
- **Final confirmations:** (1) Historical outcome-less tool messages stay readable via optional `#[serde(default)] outcome` as `legacy_unknown_outcome`, never auto-retryable. (2) Deferred skill `allowed_tools` emits a **user-visible `HarnessNotice`** (not merely a log warning), cannot expand permissions, leaves sandbox/trust/lease/permission authoritative, and carries forward to **Phase 7**.

---

## Dependency Graph & Critical Path

```text
Slice 4.1 (Identity, CancelHandle/Observer, GatewayRuntimeHandle, ExecutionMode, Lock Order)
   ├──> Slice 4.2 (Windows PipedProcess Job Object, armed Drop, cancel relay, NUL, sandbox fail-closed)
   │       └──> Slice 4.4 (Batch validation, ApprovalIdentity, PolicyEpochGate, Hooks, Skills, MCP safety)
   └──> Slice 4.3 (AttemptState v4 table-rebuild, atomic claims, T0-T5, per-child sink, repair.rs, NTFS)
           └──> Slice 4.4 (depends on 4.2 Job Object kill handles AND 4.3 AttemptState/ToolExecutionKey!)
                   ├──> Slice 4.5 (GatewayClient prereqs, P1 provenance, PartialStreamSnapshot, limits)
                   │       └──> Slice 4.6 (Canonical RefusalBlock, ToolResultContent Option A, P8 diag)
                   │               └──> Slice 4.7 (RecoveryCoordinator, P4 Retry-After, P6 BudgetReservation)
                   │                       └──> Slice 4.8 (Main-agent Unified migration, V1-V5, remove dead_code)
                   │                               └──> Slice 4.9 (Subagent Unified migration, V6-V8 — sequential, Audit E!)
                   │                                       └──> Slice 4.10 (RunEventBridge, fencing, ER-C7/C8, UI I/O — V9a)
                   │                                               └──> Slice 4.11 (D7 health, discovery, shutdown — V9b)
                   │                                                       └──> Slice 4.12 (E2E, Bifrost, Cutover + Audit F!)
```

**Critical path:** `4.1 → 4.3 → 4.4 → 4.5 → 4.6 → 4.7 → 4.8 → 4.9 → 4.10 → 4.11 → 4.12` (parallel pairs on disjoint files only: `4.2 ∥ 4.3` after `4.1`. **Audit E:** `4.8` and `4.9` now run **sequentially** `4.8 → 4.9` because both share `HarnessNotice`, `read_artifact`, `SqliteWriter`, and G6 redaction hooks!).

---

## Proposed File Structure (All New Files `<= 500` Lines Target, Hard Cap `800`)

| Status | Path | Responsibility |
| --- | --- | --- |
| **Create** | `crates/openagent-runtime/src/gateway/handle.rs` | Public opaque `ExecutionMode`, `GatewayRuntimeHandle`, `GatewayRuntimeLimits`, `GatewayPublicError`, `CancelHandle`, `CancelObserver`, `ProbeStatus`, D7 request structs |
| **Create** | `crates/openagent-runtime/src/gateway/target.rs` | `pub(crate)` `TargetSpec`, `OutboundRequestProfile`, `OutboundRequestProfileKey`, `P1` provenance matching |
| **Create** | `crates/openagent-runtime/src/gateway/recovery_types.rs` | `pub(crate)` `LogicalRequestPolicy`, `LogicalRequestBudget`, `Clock`/`JitterSource`, `RetryAfter` parser (int + IMF-fixdate), `ring` jitter |
| **Create** | `crates/openagent-runtime/src/session/freehand/recovery/mod.rs` | `pub(crate)` `RecoveryCoordinator`, `classify_http_400`, `replay_unsafe_boundary_crossed` |
| **Create** | `crates/openagent-runtime/src/session/freehand/recovery/budgets.rs` | `pub(crate)` `RunRecoveryBudget`, `RunBudgetLedger`, `BudgetReservation`, `DispatchPhase` |
| **Create** | `crates/openagent-runtime/src/session/freehand/persistence.rs` | `pub(crate)` `IncrementalToolCommitter` (T0–T5), `pre_bash_node_snapshot`, per-child wave sink, `TurnState` rev cache, `PendingReconciliation` |
| **Create** | `crates/openagent-runtime/src/session/freehand/bridge.rs` | `pub(crate)` `RunEventBridge`, `RunEnvelope`, `BridgeItem`, `OnceTerminalSlot`, dedicated `approval` slot, byte accounting |
| **Create** | `crates/openagent-runtime/src/storage/db/writer.rs` | Single bounded shared `SqliteWriter` actor (`MAX_SQLITE_WRITER_QUEUE = 128`, sync durable ACK, `WriterStopped`) |
| **Create** | `crates/openagent-runtime/src/session/freehand/artifacts.rs` | Content-addressed artifact store (`sha2`, `WorkspaceFs`, ownership index, quotas `4/16/64/256 MiB`, GC, `read_artifact`) |
| **Create** | `crates/openagent-runtime/src/session/freehand/turn/stream/unified.rs` | Unified `GatewayClient` streaming/non-streaming main-agent turn execution (`V1–V5`) |
| **Create** | `crates/openagent-runtime/src/session/freehand/policy_gate.rs` | `pub(crate)` `PolicyEpochGate` linearization lock, `PendingApprovalSlot`, `ApprovalIdentity` |
| **Create** | `crates/openagent-runtime/src/mcp/limits.rs` | `pub(super)` MCP byte/line/header/depth/aggregate `ByteBudget` constants + `McpRpcError` |
| **Create** | `crates/openagent-runtime/tests/phase4_integration.rs` + submodules | Tier (b1) runtime integration binary (no `apps/desktop` deps) |
| **Convert** | `apps/desktop/src/app/tests.rs` → `apps/desktop/src/app/tests/{mod.rs, phase4_lifecycle.rs}` | Tier (b2) desktop `OpenAgentShell` integration tests (`ER-C7`, `ER-C8`, `HookExecuted`, shutdown gate) |
| **Modify** | `crates/openagent-protocol/src/{models/{auth,tools}.rs, messages/{blocks,compatibility,continuation}.rs}` | Additive `connection_id`, `PermissionRequest`/`Response` identity, `P1` `compatibility.rs`, `RefusalBlock`, `ToolResultContent` Option A (`AgentEvent::{Refusal, HarnessNotice}` live in `openagent-runtime/src/config/agent/mod.rs:48`!) |
| **Modify** | `crates/openagent-sandbox-windows/src/{handles,lib,process}.rs` | `PipePair::new_stdin`, armed `ChildProcess::Drop`, `HostPipedCommand`/`spawn_host_in_job`, unconditional `job.terminate(1)`, `cwd` NUL check |
| **Modify** | `crates/openagent-runtime/src/{lib.rs, gateway/*, permission/*, process/*, config/{agent/{mod,hooks}.rs,skills/discovery.rs,openai_plugins.rs,plugins/staging.rs}, project/git.rs, mcp/*, storage/{attempt/*,db/*,store/files.rs}, session/freehand/*}` | Per-task surgical edits listed below |
| **Modify** | `apps/desktop/src/app/{mod,turn,events,sessions,checkpoints,workspace,automations,sync,providers,startup}.rs` | Handle ownership, fencing, `pending-delete`/`pending-restore`, background I/O, `StoreWriter`, ordered shutdown |
| **Modify** | `features/chat/src/chat_view/streaming_presentation.rs` | Trim ≥1 line to clear the sole pre-existing 801-line `file-size.mjs` warning |

---

## Implementation Execution Strategy

1. **Workflow:** Execute tasks sequentially along the dependency graph using `superpowers:test-driven-development` (strict RED → verify fail → minimal GREEN → verify pass) and `superpowers:subagent-driven-development` (fresh implementer per task, independent spec-compliance reviewer, independent code-quality/safety reviewer, post-remediation re-review on any finding!).
2. **Parallelism rule:** Never overlap writes to shared Rust interfaces, `migrations.rs`, `blocks.rs`, `lib.rs`, or `batch.rs`. **Safe parallel pair only:** `4.2 ∥ 4.3` (after `4.1`). Slices `4.8 → 4.9` run **sequentially** (`Audit E`, `GRD-1`, `GRE-1`!).
3. **Windows build/memory discipline:** One Cargo build/test command at a time (`-j 1`). Never run parallel `cargo test` invocations (prevents `os error 1455` and target-dir lock contention).
4. **No new deps / dirty tree preserved:** Zero edits to `Cargo.toml`/`Cargo.lock` beyond what already exists; zero commits/branches/worktrees; run `git diff --stat` mentally per task to ensure strict scope.

---

## Slice 4.1 — Execution Identity, Cancellation & Runtime Ownership

**Slice exit gates:** `cargo check -j 1 --workspace`, `cargo test -j 1 -p openagent-runtime --lib -- gateway::handle:: session::freehand::tests::`, `cargo clippy -j 1 --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`, zero public `Arc<AtomicBool>` exposure, zero `AtomicBool::store` outside `CancelToken`.

### Task 4.1.1: `GatewayRuntimeHandle`, `ExecutionMode`, `CancelHandle`, `CancelObserver`, `PolicyEpochHandle`, `HarnessNotice` & `runtime.rs` `cancel_no_unwind` (`P3`, `HPA-2`, `HPE-1`, `HPE-2`, `HR1-1`, `HR1-4`, `HR1-5`)

1. **Objective & scope:** Add the minimal public opaque facade `gateway/handle.rs`, expose it from `openagent-runtime/src/lib.rs`, define `PolicyEpochHandle` (`PolicyEpochGate` pure-memory leaf lock) and `HarnessNotice` + `AgentEvent::HarnessNotice` (`config/agent/mod.rs:48` + exhaustive match in `apps/desktop/src/app/events.rs:21`!), add `CancelToken::cancel_no_unwind()` and switch `gateway/client/runtime.rs:144,259` from `.cancel()` to `.cancel_no_unwind()`, and keep zero `reqwest`/`tokio`/`Arc<AtomicBool>` types in the public surface.
2. **Files & symbols:**
   - Create: `crates/openagent-runtime/src/gateway/handle.rs` (`ExecutionMode`, `GatewayRuntimeLimits`, `GatewayPublicError`, `GatewayRuntimeConfig`, `GatewayRuntimeHandle`, `CancelHandle`, `CancelObserver`, `PolicyEpochHandle`)
   - Modify: `crates/openagent-runtime/src/gateway/client/cancel.rs` (`cancel_no_unwind`, `observer_flag`, `raw_flag_ref`), `crates/openagent-runtime/src/gateway/client/runtime.rs:144,259` (use `cancel_no_unwind()` — fixes `HPE-2`!)
   - Modify: `crates/openagent-runtime/src/config/agent/mod.rs:48` (define `HarnessNotice`, `HarnessNoticeKind`, `AgentEvent::HarnessNotice` — fixes `HPA-2`!)
   - Modify: `apps/desktop/src/app/events.rs:21` (handle `AgentEvent::HarnessNotice` exhaustively)
   - Modify: `crates/openagent-runtime/src/gateway/mod.rs` (`pub mod handle;`), `crates/openagent-runtime/src/lib.rs` (re-export facade + `PolicyEpochHandle` + `HarnessNotice` only)
   - Test: inline `#[cfg(test)] mod tests` in `gateway/handle.rs` and `gateway/client/cancel.rs`
3. **Prerequisites:** None (start of Phase 4).
4. **Existing → intended behavior:** Today `gateway::client` is `pub(crate)` with zero public handle, `CancelToken::cancel()` calls `resume_unwind` (`cancel.rs:88-96`), `runtime.rs:144,259` calls `.cancel()` inside `shutdown`/`Drop`, and no `HarnessNotice`/`PolicyEpochHandle` type exists. Intended: complete foundational public handles, zero `resume_unwind` in `Drop`/shutdown, exhaustive `AgentEvent::HarnessNotice`.
5. **Behavioral RED tests:**
   - `handle_start_and_idempotent_shutdown_join_runtime_cleanly`: starts handle with `ExecutionMode::Legacy`, asserts `execution_mode() == Legacy`, calls `shutdown(Duration::from_secs(3))` twice, asserts both return `true` without panic or hang.
   - `cancel_no_unwind_swallows_panicking_waker_and_wakes_all_waiters`: registers 2 wakers (first panics on `wake()`), calls `cancel_no_unwind()`, asserts no unwind, `observer.is_cancelled() == true`, and second waker fired.
   - `runtime_drop_does_not_unwind_when_waker_panics`: registers panicking waker on `GatewayRuntime`, drops it cleanly without abort.
   - `cancel_observer_has_no_mutation_and_reflects_cancel`: asserts `!obs.is_cancelled()`, calls `handle.cancel()`, asserts `obs.is_cancelled()`.
   - `invalid_runtime_limits_return_typed_invalid_config`: sets `max_concurrent_requests = 0`, asserts `Err(GatewayPublicError::InvalidConfig { .. })`.
   - `policy_epoch_handle_bump_cancels_registered_tokens_without_holding_lock`: panicking test waker verifies lock is released before `cancel_no_unwind()`.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- gateway::handle::tests:: gateway::client::cancel::tests:: gateway::client::runtime::`
7. **Expected RED failure:** Unresolved `gateway::handle`, missing `cancel_no_unwind`, `observer`, `PolicyEpochHandle`, `HarnessNotice`.
8. **Implementation steps:**
   - [ ] Write failing tests above.
   - [ ] Run test command and confirm RED.
   - [ ] Add `cancel_no_unwind`, `observer_flag`, `raw_flag_ref` in `cancel.rs`; switch `runtime.rs:144,259` to `cancel_no_unwind()`.
   - [ ] Add `HarnessNotice`, `HarnessNoticeKind`, and `AgentEvent::HarnessNotice` in `config/agent/mod.rs` and handle exhaustively in `apps/desktop/src/app/events.rs`.
   - [ ] Create `gateway/handle.rs` with Spec §3 structs (incl. `PolicyEpochHandle`; D7 `probe_*`/`discover_models` deferred to `4.11.1`).
   - [ ] Re-export facade types from `crates/openagent-runtime/src/lib.rs`.
   - [ ] Run test command and verify GREEN.
9. **Expected GREEN behavior:** All 6 new tests + existing `cancel.rs`/`runtime.rs` tests pass; zero `reqwest`/`tokio`/`Arc<AtomicBool>` in public signatures.
10. **Invariants:** Total lock order documented in `gateway/handle.rs` **including `PolicyEpochGate` immediately above `CancelToken::waiters`** (`HR1-9`, `HPC-3`, `HPE-1`). Zero `Arc` cycles.
11. **Spec review:** Confirm `D1`, `P3`, `HPA-2`, `HPE-1`, `HPE-2`, `HR1-4`, `HR1-5`, `HR1-9`.
12. **Code-quality/safety review:** Verify `missing_docs`, Clippy pedantic, no `unwrap`/`expect`/`panic`, `handle.rs <= 350` lines.
13. **Post-remediation re-review:** Re-verify if any public signature or `cancel_no_unwind` contract changes.
14. **Traceability:** `I1`, `N1`, `N2`, `N3`, `ER-I18` (facade), `HR1-1`, `HR1-4`, `HR1-5`, `HR1-9`, `HPA-2`, `HPE-1`, `HPE-2`, `P3`.

### Task 4.1.2: `ToolExecutionKey` (`agent_scope`), Turn Handle Wiring, `automations.rs`, `events.rs`, `bootstrap.rs` & Provider-Scoping Fixes (`HR1-1`, `HR2-1`, `HPA-1`, `HPA-10`, `HPD-2`, `HPE-4`, `HPE-5`, `HPF-8`)

1. **Objective & scope:** Define collision-safe `ToolExecutionKey`; add **`pub gateway_handle: Option<GatewayRuntimeHandle>`** (preserving existing legacy `pub gateway: Option<GatewayExecutionConfig>` at `config.rs:84-88` until Phase 6 — fixes `HPA-1`/`HPD-2`!), `pub policy_epoch: Option<PolicyEpochHandle>`, `execution_mode: ExecutionMode`, and `cancel: CancelHandle` to `FreehandTurnConfig` / `run_freehand_turn` (updating ALL 10 caller files listed below!); add `ProcessService::run_with_cancel_handle`; track `CancelHandle` + exit acks for `automations.rs:188-196` and `fire_session_start_hooks` (`sessions.rs:248`, `config/agent/hooks.rs:18-33,91`); fix `events.rs:327` (`stop_streaming`) and `bootstrap.rs:160` (`cancel_flag: None`); fix cross-provider model fallback (`active_model_cfg`, `sync.rs`, `router.rs`), decouple `stream_reasoning`, and fix `workspace.rs:17-43` ordering.
2. **Files & symbols:**
   - Modify: `crates/openagent-runtime/src/session/freehand/config.rs:20-90` (`gateway_handle`, `policy_epoch`, `execution_mode`, `ToolExecutionKey`)
   - Modify: `crates/openagent-runtime/src/session/freehand/turn/mod.rs:21-27` (`cancel: &CancelHandle`) + all 9 test caller files (`HPA-10`): `session/freehand/tests/{support/sse.rs:135, core_loop.rs:103, leases_and_billing.rs:43, loop_limits_and_repair.rs:37, policy_modes_and_mcp.rs:314,345,394, shell_and_permissions.rs:306,340, skills_and_policy_requests.rs:45,107,201,244,282, streams_and_grant_safety.rs:168,243,293,329, subagents_and_streams.rs:448}`
   - Modify: `crates/openagent-runtime/src/process/process_service/mod.rs:223-227` (`run_with_cancel_handle`)
   - Modify: `crates/openagent-runtime/src/config/agent/hooks.rs:18-33,91` (thread `&CancelHandle` through `run_session_start_hooks` / `execute_hooks_with_timeout`)
   - Modify: `crates/openagent-runtime/src/gateway/router.rs:111-118` (strict `(provider_id, model_id)`)
   - Modify: `apps/desktop/src/app/{mod, turn, events, bootstrap, sync, automations, sessions, workspace}.rs` (incl. `events.rs:327` `stop_streaming`, `bootstrap.rs:160`, tracked `CancelHandle` + exit acks for automations/hooks!)
   - Test: `apps/desktop/src/app/tests.rs`, `crates/openagent-runtime/src/gateway/router.rs` tests
3. **Prerequisites:** Task `4.1.1`.
4. **Existing → intended behavior:** Existing `config.rs:84` owns `pub gateway`; `events.rs:327` calls `flag.store(true)`; `bootstrap.rs:160` sets `cancel_flag: None`; `automations.rs:188-196` & `sessions.rs:248` spawn untracked tasks; `active_model_cfg`/`sync.rs`/`router.rs` cross-match providers. Intended: zero collision (`gateway_handle`), zero raw `.store(true)` outside `CancelToken` (allowlisting only `process_service/sandbox.rs:235` relay mirror + test mocks), tracked handles for hooks/automations, strict `(provider_id, model_id)`.
5. **Behavioral RED tests:**
   - `router_does_not_cross_match_same_model_id_across_providers`
   - `tool_execution_key_distinguishes_parallel_subagent_scopes`
   - `desktop_active_model_cfg_never_matches_wrong_provider`
   - `workspace_change_updates_fields_before_bumping_policy_generation` (`HPF-8`)
   - `stream_reasoning_toggle_preserves_wire_signatures_and_reasoning_mode` (`HPF-8`)
   - `legacy_run_observes_cancel_handle_without_direct_atomic_store`
   - Executable grep gate command (in Step 6): `rg -n "\.store\(true" apps/ crates/ features/ -g '*.rs' -g '!*tests*' -g '!crates/openagent-runtime/src/gateway/client/cancel.rs' -g '!crates/openagent-runtime/src/process/process_service/sandbox.rs'` returns **0 matches** (`HPF-8`, `HPE-4`)!
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- gateway::router:: process_service::tests::run::; cargo test -j 1 -p openagent-desktop --lib`
7. **Expected RED failure:** Missing `ToolExecutionKey`, `gateway_handle`, `run_with_cancel_handle`, cross-provider match.
8. **Implementation steps:**
   - [ ] Write failing tests above.
   - [ ] Verify RED.
   - [ ] Implement `ToolExecutionKey`, `gateway_handle`/`policy_epoch`/`execution_mode`, update all 10 `run_freehand_turn` call sites, add `run_with_cancel_handle`, thread `&CancelHandle` through `hooks.rs:18-33,91` and `sessions.rs:248`, track handles for automations/hooks, fix `events.rs:327`/`bootstrap.rs:160`/`app/mod.rs:117`, strict `(provider_id, model_id)`, `stream_reasoning`, and `workspace.rs`.
   - [ ] Run tests + grep gate + clippy + fmt and verify GREEN.
9. **Expected GREEN behavior:** All 4 new tests + existing runtime & desktop tests pass; `ExecutionMode::Legacy` remains default.
10. **Invariants:** `execution_mode` snapshotted once per run; `CancelHandle` is the sole cancellation mutation API (`P3`).
11. **Spec review:** Check `HR1-1`, `HR2-1`, `M9`, `M10`, `ER-M6`, `ER-M7`, `P3`.
12. **Code-quality/safety review:** Check no unintended behavior change in `Legacy` runs, no `allow(dead_code)` added.
13. **Post-remediation re-review:** Re-run targeted checks if any caller signature shifts.
14. **Traceability:** `I1`, `M9`, `M10`, `ER-M6`, `ER-M7`, `HR1-1`, `HR2-1`, `P3`.

---

## Slice 4.2 — Windows Process & MCP Lifecycle Safety (`R3`, `I7`, `I8`, `M1–M3`)

*(Can run in parallel with Slice 4.3 after `4.1` because files are completely disjoint!)*

**Slice exit gates:** `cargo test -j 1 -p openagent-sandbox-windows`, `cargo test -j 1 -p openagent-runtime --lib -- process::process_service::`, `cargo clippy -j 1 --workspace --all-targets -- -D warnings`, zero orphaned `bash.exe`/`sleep.exe` in Win32 process list post-test.

### Task 4.2.1: Windows `PipePair::new_stdin`, Armed `ChildProcess::Drop`, `spawn_host_in_job` & `cwd` NUL Checks (`R3`, `HR2-6`, `HR5-6`)

1. **Objective & scope:** Extend `crates/openagent-sandbox-windows` with safe `HostPipedCommand` / `HostPipedChild` / `PipedStdin` / `PipedStdout` / `PipedStderr`, `PipePair::new_stdin()` clearing `HANDLE_FLAG_INHERIT` on the write end, armed `Drop` terminate on `ChildProcess`, unconditional `job.terminate(1)`, structured `HostSpawnError` (`Spawn` vs `Job` vs `Io`), and embedded-`\0` checks on `program`, `args`, AND `cwd`.
2. **Files & symbols:**
   - Modify: `crates/openagent-sandbox-windows/src/handles.rs:155-190,424-480` (`PipePair::new_stdin`, armed `ChildProcess::drop_terminate`)
   - Modify: `crates/openagent-sandbox-windows/src/process.rs:480-586` (`HostPipedCommand`, `HostPipedChild`, `HostSpawnError`, `spawn_host_in_job`, `cwd` `\0` check in both `run_host_in_job` and `run_scoped`)
   - Modify: `crates/openagent-sandbox-windows/src/lib.rs` (export safe wrappers; zero `unsafe` leaks out)
   - Test: `crates/openagent-sandbox-windows/src/tests/` (or inline tests in `process.rs`)
3. **Prerequisites:** Task `4.1.1`.
4. **Existing → intended behavior:** Only `run_host_in_job` (non-piped) uses Job Objects; `ChildProcess` has no armed `Drop` terminate; `cmd.cwd` goes straight to `to_wide` (`process.rs:492`), silently truncating embedded `\0`. Intended: full safe piped Job Object API with handle-list isolation `[stdin_r, stdout_w, stderr_w]`, unconditional `job.terminate(1)` on `kill_tree()` and `Drop`, armed `ChildProcess::Drop`, and strict `\0` rejection across `program`/`args`/`cwd`.
5. **Behavioral RED tests:**
   - `cwd_with_embedded_nul_rejected_in_run_and_spawn_piped`: passes `PathBuf::from("C:\\temp\\a\0b")`, asserts `Err(HostSpawnError::InvalidInput { .. })`.
   - `spawn_host_in_job_kills_grandchild_holding_stdout_on_drop`: spawns cmd → child → detached grandchild sleeping 10s holding stdout open; drops `HostPipedChild` (and separately calls `kill_tree()`); asserts reader hits EOF `< 2s` and grandchild marker file is never written.
   - `child_process_armed_drop_terminates_suspended_child`: creates suspended child, drops before disarming, asserts child exits (no leaked suspended PID).
   - `spawn_host_in_job_reports_spawn_error_distinct_from_io`: invokes nonexistent executable, asserts `HostSpawnError::Spawn`.
6. **Exact test command:** `cargo test -j 1 -p openagent-sandbox-windows`
7. **Expected RED failure:** Missing `spawn_host_in_job`, `PipePair::new_stdin`, `HostSpawnError`.
8. **Implementation steps:**
   - [ ] Write failing tests (Win32-gated `#[cfg(target_os = "windows")]` where OS-specific).
   - [ ] Verify RED.
   - [ ] Implement `PipePair::new_stdin()` clearing `HANDLE_FLAG_INHERIT` immediately on write end; add armed `bool` + `terminate()` in `ChildProcess::drop` (disarmed only after normal exit or Job transfer); validate `program`, `args`, `cwd` for `\0` in `run_host_in_job`, `run_scoped`, and `spawn_host_in_job`; call `job.terminate(1)` unconditionally in `kill_tree()`, `HostPipedChild::drop`, **and `run_scoped:461` (`HPE-9`)**; expose safe `PipedStdin`/`PipedStdout`/`PipedStderr` implementing `Read`/`Write`.
   - [ ] Verify `unsafe` audit: every `unsafe` block has `// SAFETY:` and stays inside `openagent-sandbox-windows`.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** Zero suspended or grandchild leaks; clean `HostSpawnError` classification.
10. **Invariants:** `JOB_OBJECT_LIMIT_BREAKAWAY_OK` stays unset; Job Object documented as lifetime termination only, **not** a security sandbox (`D9`, `R3`).
11. **Spec review:** Check `R3`, `I7`, `I8`, `HR2-6`, `HR5-6`.
12. **Code-quality/safety review:** Independent unsafe-FFI review of handle ownership, `SetHandleInformation`, `Drop` ordering (close child pipe ends before waiting; terminate job before joining readers).
13. **Post-remediation re-review:** Re-audit any modified `unsafe` block.
14. **Traceability:** `I7`, `I8`, `M1`, `M2`, `M3`, `HR2-6`, `HR5-6`.

### Task 4.2.2: `ProcessService` `PipedProcess` Migration, Panic-Safe Cancel Relay & `validate_request` Hardening (`R3`, `HR2-6`, `HR2-8`)

1. **Objective & scope:** Route Windows `ProcessService::spawn_piped` through `spawn_host_in_job` (retiring `taskkill` on Windows), add RAII `SetDoneGuard` to `run_with_cancel_relay`, add `ProcessError::Spawn`, add `\0` validation in `process_service/env.rs:58-97`, bound `wait_millis` on `PipedProcess::shutdown`, and delete dead `#[cfg(target_os = "windows")]` at `host.rs:143-147`.
2. **Files & symbols:**
   - Modify: `crates/openagent-runtime/src/process/process_service/sandbox.rs:220-245` (`SetDoneGuard`)
   - Modify: `crates/openagent-runtime/src/process/process_service/env.rs:58-97` (`validate_request` `\0` checks on `program`, `args`, `cwd`)
   - Modify: `crates/openagent-runtime/src/process/process_service/host.rs:38-100,122,143-147,318-331` (Windows `PipedProcess` → `HostPipedChild`, `ProcessError::Spawn`, bounded `wait_millis(POST_KILL_WAIT_MS)`, remove dead `#[cfg]`)
   - Modify: `crates/openagent-runtime/src/process/process_service/mod.rs` (`ProcessError::Spawn`, `admit_piped` fail-closed check preserved)
   - Test: `crates/openagent-runtime/src/process/process_service/tests/run.rs`
3. **Prerequisites:** Task `4.2.1`.
4. **Existing → intended behavior:** Panic inside `run_with_cancel_relay`'s `thread::scope` skips `done.store(true)` and deadlocks `relay.join()`; `PipedProcess` uses `taskkill`; `run_host_child` flattens spawn errors into `ProcessError::Io`; `validate_request` omits `\0` checks. Intended: panic-safe unwind `< 1s`, Job Object `PipedProcess` with bounded shutdown wait, distinct `ProcessError::Spawn`, fail-closed `Unavailable` on mandatory sandbox.
5. **Behavioral RED tests:**
   - `cancel_relay_unwinds_cleanly_on_panic_under_one_second`: panics inside `run_with_cancel_relay` closure, catches unwind, asserts completion `< 1s` (deterministic proof of no deadlock).
   - `piped_process_kill_terminates_concurrent_bash_trees_under_two_seconds`: spawns 8 concurrent piped `bash.exe` trees spawning `sleep 10`, kills/shuts down with bounded wait, asserts every tree terminates `< 2s` and zero orphans remain.
   - `validate_request_rejects_embedded_nul_in_program_arg_and_cwd`: 3 sub-cases, all return `Err(ProcessError::InvalidRequest { .. })`.
   - `mandatory_sandbox_piped_fails_closed_without_host_downgrade`: `SandboxRequirement::Required` → `Err(ProcessError::Unavailable)`.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- process::process_service::tests::`
7. **Expected RED failure:** Panic test hangs (caught by test timeout harness in dev verification — wrap test inside helper thread with `recv_timeout(2s)` so RED fails deterministically in 2s instead of hanging Cargo!); `ProcessError::Spawn` missing.
8. **Implementation steps:**
   - [ ] Write failing tests (using helper thread + `recv_timeout(2s)` for the panic relay test so RED exits cleanly!).
   - [ ] Verify RED.
   - [ ] Add `SetDoneGuard` RAII drop in `sandbox.rs`, `\0` checks in `env.rs`, `ProcessError::Spawn` in `mod.rs`/`host.rs`, Windows `PipedProcess` backed by `HostPipedChild` with bounded `wait_millis`, delete dead `#[cfg]` block at `host.rs:143-147`.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** All 4 new tests + existing Phase 3 `timeout_kills_concurrent_bash_trees_without_orphaning_pipes` pass.
10. **Invariants:** Zero `unsafe` in `openagent-runtime`; zero silent downgrade of `SandboxRequirement::Required`.
11. **Spec review:** Check `R3`, `D9`, `HR2-6`, `HR2-8`, `HR5-6`.
12. **Code-quality/safety review:** Verify `host.rs` and `sandbox.rs` remain well under 800 lines; no swallowed errors.
13. **Post-remediation re-review:** Required if handle drop order changes.
14. **Traceability:** `I7`, `I8`, `M1`, `M2`, `M3`, `HR2-6`, `HR2-8`, `HR5-6`.

---

## Slice 4.3 — Attempt Ledger v4 & Incremental Transcript Durability (`R1`, `R4`, `D6`, `P2`, `P7`)

**Slice exit gates:** `cargo test -j 1 -p openagent-runtime --lib -- storage::db:: storage::attempt:: session::freehand::transcript:: session::freehand::tests::`, verified v3→v4 migration fixture + rollback/interrupted recovery tests, NTFS durability benchmark logged, zero direct `let _ =` transcript writes in `batch.rs`/`extensions.rs`/`subagent/runner.rs`.

### Task 4.3.1: Reconciled `AttemptState` (incl. post-dispatch `Failed`) & Table-Rebuild SQLite Migration v4 (`R1`, `P2`, `HPB-1`, `HPB-4`, `HPB-10`, `HPF-4`, `HR3R-B1`, `HR3R-M4`, `HR5-1`, `HR5-8`)

1. **Objective & scope:** Reconcile `storage/attempt` and `storage/db` onto one authoritative `AttemptState` adding `FailedPreDispatch` (`dispatch_count == 0`) while **retaining `Dispatched -> Failed`** strictly for executed tools returning a confirmed failure (`CHECK (state != 'failed' OR dispatch_count >= 1)`, `allows_automatic_retry == false` — `HPB-1`!); restore `class CHECK (...)` constraint (`HPB-4`/`HPF-4`); bump `APP_SCHEMA_VERSION` 3 → 4; add table-rebuild Migration v4 (leaving `MIGRATION_1_SQL..3_SQL` untouched!); recreate `attempt_records_run_idx`, add `attempt_records_exec_key_active_uniq` + `attempt_records_run_turn_idx`; make `backup_before_migration` (`migrations.rs:312`) & `restore_backup` (`migrations.rs:346`) atomic with post-restore `integrity_check_conn`; update all existing test files broken by `APP_SCHEMA_VERSION = 4` / new `AttemptRecord` fields (`HPB-10`).
2. **Files & symbols:**
   - Modify: `crates/openagent-runtime/src/storage/db/mod.rs:25` (`APP_SCHEMA_VERSION = 4`)
   - Modify: `crates/openagent-runtime/src/storage/db/types.rs:214-263` (`AttemptState::FailedPreDispatch`, `can_transition_to`, `allows_automatic_retry`, `AttemptRecord` fields)
   - Modify: `crates/openagent-runtime/src/storage/db/migrations.rs` (`MIGRATION_4_SQL` table rebuild incl. `class CHECK` & `failed` CHECK; `checkpoint.0 == 0` check + `sync_all()` in `backup_before_migration` `migrations.rs:304-318` — `GRB-2`!; atomic `restore_backup` via `crate::store::atomic_write_file` w/ `-wal`/`-shm` unlink strictly *after* staging verified replacement + `integrity_check_conn` — `GRB-5`!)
   - Modify: `crates/openagent-runtime/src/storage/db/attempts.rs:161`, `session/freehand/attempt.rs:91`, `turn/tool/bash.rs:146`, `turn/tool/extensions.rs:58,247` (keep post-dispatch `Failed` aligned with `FailedPreDispatch`!)
   - Modify: `crates/openagent-runtime/src/storage/attempt/types.rs` & `record.rs:115-145` (rename pre-dispatch `Failed` → `FailedPreDispatch`, retain post-dispatch `Failed`)
   - Test: `storage/db/tests/{schema_and_leases.rs:94-112, attempts_billing_recovery.rs:24-27,44-47,87-89, mod.rs:83-94}` (`HPB-10`!) + `storage/attempt/tests.rs`
3. **Prerequisites:** Task `4.1.2`.
4. **Existing → intended behavior:** `db/types.rs` auto-retries `Dispatched|Failed` for `Safe` tools (`types.rs:254-263`); `migrations.rs:47` CHECK rejects `'failed_pre_dispatch'`; `restore_backup` uses non-atomic `fs::copy`. Intended: one single authoritative state machine distinguishing `FailedPreDispatch` (`count == 0`) from post-dispatch `Failed` (`count >= 1`, non-retryable); `class CHECK` preserved; atomic backup/restore.
5. **Behavioral RED tests:**
   - `migration_v3_to_v4_rebuilds_preserves_rows_checksums_and_enforces_checks`: opens real v3 DB, asserts backup created, `PRAGMA integrity_check == ok`, `MIGRATION_1..3` checksums unchanged, legacy `'failed'` has `dispatch_count == 1`, `agent_scope == "main"`, `logical_turn_id IS NULL`, `is_latest == 1`, `attempt_records_run_idx` exists, invalid `class` rejected (`HPF-4`!), `'failed_pre_dispatch'` w/ `dispatch_count = 1` rejected, `'dispatched'`/`'failed'` w/ `dispatch_count = 0` rejected!
   - `migration_v4_rollback_and_interrupted_recovery_preserve_v3_backup`: injects failure using a `#[cfg(test)]` SQLite `BEFORE INSERT` trigger (`HPF-10`!), asserts `Immediate` transaction rolls back leaving DB at v3 intact; verifies atomic `restore_backup` + `integrity_check_conn` recovers corrupted file.
   - `attempt_state_never_auto_retries_dispatched_or_legacy_failed`: asserts `allows_automatic_retry(true) == false` for `Dispatched`, `Confirmed`, `OutcomeUnknown`, and `Failed { dispatch_count: 1 }` even when `RetryClass::Safe`.
   - `migration_v4_preflight_confirms_zero_unexpected_fks_or_triggers`: inspects `PRAGMA foreign_key_list('attempt_records')`, `PRAGMA index_list('attempt_records')`, `sqlite_master` triggers.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- storage::db:: storage::attempt::`
7. **Expected RED failure:** Missing `FailedPreDispatch`, `APP_SCHEMA_VERSION == 3`, `SQLITE_CONSTRAINT_CHECK` rejects `'failed_pre_dispatch'`.
8. **Implementation steps:**
   - [ ] Write failing tests above.
   - [ ] Verify RED.
   - [ ] Implement `AttemptState::FailedPreDispatch` + updated `can_transition_to` / `allows_automatic_retry` across both `storage/db/types.rs` and `storage/attempt/*`.
   - [ ] Bump `APP_SCHEMA_VERSION = 4` and append `MIGRATION_4_SQL` exactly as specified in Spec §8 (`P2`), recreating `attempt_records_run_idx`, `attempt_records_exec_key_active_uniq`, and `attempt_records_run_turn_idx`.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** Fresh DBs and v3 upgrades both pass integrity check, CHECK constraints, checksum verification, and rollback recovery.
10. **Invariants:** Zero `billed_usage` edits (Phase 5 boundary); zero edits to `MIGRATION_1_SQL..3_SQL`; `logical_turn_id IS NULL` legacy rows never collide.
11. **Spec review:** Check `R1`, `P2`, `HR3R-B1`, `HR3R-M4`, `HR5-1`, `HR5-8`.
12. **Code-quality/safety review:** Verify SQLite syntax, transaction atomicity, rollback behavior, and `migrations.rs` line count (`<= 600`).
13. **Post-remediation re-review:** Mandatory if SQL DDL changes.
14. **Traceability:** `ER-C1`, `I18`, `HR3R-B1`, `HR3R-M4`, `HR5-1`, `HR5-8`, `R1`, `P2`.

### Task 4.3.2: Exclusive Atomic Execution Claims & Audit-Preserving Retry (`P2`, `HR3R-B2`, `HR2-1`)

1. **Objective & scope:** Replace fail-open `Option<String>` attempt helpers with `Result<AttemptClaim, AttemptDispatchError>` enforcing exclusive atomic `claim_owner` claims, CAS `prepared -> dispatched` transition, audit-preserving sequential retry (`is_latest = 0` archive + `attempt_seq + 1` insert), and fail-closed abort on duplicate/contention/DB error.
2. **Files & symbols:**
   - Modify: `crates/openagent-runtime/src/storage/db/attempts.rs:95-160` (`claim_fresh_attempt`, `fail_pre_dispatch`, `retry_failed_pre_dispatch`, `claim_dispatch_owner`, `finalize_attempt`)
   - Modify: `crates/openagent-runtime/src/session/freehand/attempt.rs` (`AttemptClaim`, `AttemptDispatchError`, `prepare_and_dispatch_attempt -> Result<AttemptClaim, AttemptDispatchError>`)
   - Test: `crates/openagent-runtime/src/storage/db/tests.rs` & `session/freehand/tests/`
3. **Prerequisites:** Task `4.3.1`.
4. **Existing → intended behavior:** `attempts.rs:98-124` only ever `INSERT`s a fresh `attempt_id`, and `freehand/attempt.rs` silently swallows SQLite errors into `None`. Intended: exclusive `claim_owner` ownership, exactly 1 worker wins `claim_dispatch_owner`, sequential retries preserve old `failed_pre_dispatch` audit rows (`is_latest = 0`), and any DB/lock/UNIQUE failure aborts non-idempotent dispatch.
5. **Behavioral RED tests:**
   - `p2_concurrent_claim_and_retry_allows_exactly_one_owner`: two threads synchronized on a `std::sync::Barrier` race `claim_fresh_attempt` on the same `ToolExecutionKey` (and separately race `retry_failed_pre_dispatch` after `failed_pre_dispatch`). Asserts **exact 1 `Ok` and 1 `Err(AlreadyClaimed)`** across 50 iterations, and audit row count == 2 (`is_latest = 0` on seq 1, `is_latest = 1` on seq 2) after retry!
   - `dispatch_claim_rejects_wrong_owner_and_double_dispatch`: verifies `claim_dispatch_owner` fails with `0` rows affected on mismatched `claim_owner` or after `dispatch_count == 1`.
   - `db_lock_or_error_fails_closed_for_non_idempotent_tool`: read-only/locked SQLite returns `Err(AttemptDispatchError::Storage { .. })`, never `Ok(None)`.
   - `post_dispatch_uncertainty_cannot_be_retried_sequentially`: `retry_failed_pre_dispatch` on `dispatched`/`outcome_unknown`/`confirmed`/`failed` returns `Err(NotRetryable)`.
   - `stranded_prepared_row_reclaimed_to_failed_pre_dispatch_on_startup` (`HPB-5`): inserts orphaned `prepared` row with dead `claim_owner` and `dispatch_count = 0`, runs startup reclaim, asserts transitioned to `failed_pre_dispatch` (`outcome_status = 'stranded_prepared'`) freeing unique index for retry.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- storage::db:: p2_concurrent_claim`
7. **Expected RED failure:** Missing claim/retry functions; fail-open `Option<String>`.
8. **Implementation steps:**
   - [ ] Write failing tests using `std::sync::Barrier` (no sleep-only synchronization).
   - [ ] Verify RED.
   - [ ] Implement the 5 atomic SQL operations inside `with_immediate_transaction` matching Spec §8 (`P2`) verbatim.
   - [ ] Update `freehand/attempt.rs` returning `Result<AttemptClaim, AttemptDispatchError>`.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** Zero duplicate claims under contention; complete audit trail preserved on retries.
10. **Invariants:** Exactly one durable dispatch owner before external execution (`P2`).
11. **Spec review:** Check all 6 `P2` cases (fresh, concurrent dup, pre-dispatch fail, sequential retry, post-dispatch uncertainty, crash recovery).
12. **Code-quality/safety review:** Verify no SQLite transaction held across external I/O.
13. **Post-remediation re-review:** Required if SQL predicates change.
14. **Traceability:** `I18`, `HR3R-B2`, `HR2-1`, `R1`, `P2`.

### Task 4.3.3: Explicit Tool-Message Fields (`run_id`/`agent_scope`/`logical_turn_id`/`outcome`/`attempt_id`), T0–T5 Incremental Committer, Per-Child Wave Sink & `P7` Reconciliation (`R4`, `D6`, `P7`, `HPB-2`, `HPB-3`, `HPB-6..HPB-8`, `HPB-10`, `HR3R-B3`, `HR3R-H1`, `HR3R-H2`, `HR3R-M1..M3`, `HPF-5`)

1. **Objective & scope:** Persist explicit `name`, `is_error`, `outcome` (incl. `"lease_conflict"` — `HPB-8`!), `attempt_id`, **`run_id`, `agent_scope`, `logical_turn_id`** (`HPB-2`, optional `#[serde(default)]` for historical rows → `legacy_unknown_outcome`); create `session/freehand/persistence.rs` (`IncrementalToolCommitter` T0–T5, **`pre_bash_node_snapshot`** — `HPB-6`, per-child wave sink, `PendingReconciliation`, cached `(revision, bundle_id)`); eliminate **all** direct `let _ =` writes across `batch.rs`, `extensions.rs`, `subagent/runner.rs`, **`turn/usage_billing.rs:185` (`M-12`), `turn/stream/http.rs:238,252,259`, `compaction.rs:161-162`, and `transcript/init.rs:46,117,164` (`HPB-3`)**; keep pure `repair_dangling_tool_calls(&mut Value)` intact as fallback and add `repair_transcript_with_store(transcript, session_dir, store)` (`HPB-3`) for `transcript.quarantine.<ts>.json` + `dispatch_count >= 1` checks; add `M-14` per-block `OmittedBlock` notices in `turn/stream/gateway.rs:124-137` (`HPF-5`!), `M4`, `M6`, `M7`; explicitly define that parent `spawn_subagent` calls create `attempt_records` while `SubagentExecCtx` gains optional `SqliteStore` for `agent_scope = sub_id` child claims (`HPB-7`).
2. **Files & symbols:**
   - Create: `crates/openagent-runtime/src/session/freehand/persistence.rs`
   - Modify: `crates/openagent-runtime/src/session/freehand/transcript/init.rs:46,117,164,168-182` (`append_tool_message_with_outcome`)
   - Modify: `crates/openagent-runtime/src/session/freehand/transcript/validate.rs:17-38,99-113` (accept optional `outcome`/`attempt_id`/`run_id`/`agent_scope`/`logical_turn_id`; validate all 9 `outcome` strings incl. `"lease_conflict"`)
   - Modify: `crates/openagent-runtime/src/session/freehand/transcript/repair.rs:10` (keep pure fallback + add `repair_transcript_with_store` using `atomic_write_bytes`, capped 32 diagnostics, real = `outcome ∈ {"confirmed","failed"}` + `dispatch_count >= 1`, never overwrite explicit committed `outcome`+`attempt_id`!)
   - Modify: `crates/openagent-runtime/src/session/freehand/turn/tool/batch.rs:71-83,106-108,155-464,487-497` (commit inside loop; delete trailing coalesced write)
   - Modify: `crates/openagent-runtime/src/session/freehand/turn/tool/bash.rs:115,217-224` (`pre_bash_node_snapshot` + whitelisted `repair_untrusted_system_messages` persisted immediately to disk!)
   - Modify: `crates/openagent-runtime/src/session/freehand/turn/tool/extensions.rs:202-278` (per-child wave sink; remove `let _ =`)
   - Modify: `crates/openagent-runtime/src/session/freehand/turn/usage_billing.rs:157-189` (`M-12` `accum.reasoning` persistence — fixes `HPB-3`/`HPF-5`!)
   - Modify: `crates/openagent-runtime/src/session/freehand/turn/stream/gateway.rs:124-137` (`M14` per-block `OmittedBlock` notices, cap 20 + remainder — fixes `HPF-5`!)
   - Modify: `crates/openagent-runtime/src/session/freehand/turn/stream/http.rs:238,252,259` (update `append_tool_message` call signature in 4.3.3 so slice compiles cleanly!)
   - Modify: `crates/openagent-runtime/src/session/freehand/compaction.rs:161-162` (wrap `pre-compact` backup via `transcript_envelope_for_disk` — `HPB-9`)
   - Modify: `crates/openagent-runtime/src/session/freehand/subagent/runner.rs:105,380,469,478,536` (checked writes + `outcome`/`attempt_id`/`name`/`is_error` + `SubagentExecCtx` `SqliteStore`)
   - Test: `session/freehand/tests/{loop_limits_and_repair.rs:171, subagents_and_streams.rs:346,354}` (`HPB-10`!) + new durability tests (incl. `m14_omitted_block_emits_bounded_per_block_notices`!)
3. **Prerequisites:** Task `4.3.2`.
4. **Existing → intended behavior:** `batch.rs` buffers all tool outputs in `deferred_results` and flushes once at end (losing completed tools on `BatchOutcome::Stop` or crash); `append_tool_message` writes only `{role, tool_call_id, content}`; `repair.rs` relies on spoofable `INTERRUPTED_TOOL_RESULT` text; `extensions.rs` writes directly with `let _ =`. Intended: every tool (including `Safe`) commits individually at T4 before `slot[i+1]` dispatches; each subagent child commits individually before wave join; T4-ok/T5-fail preserves transcript + records `PendingReconciliation` (`P7`); `repair.rs` quarantines non-destructively.
5. **Behavioral RED tests:**
   - `batch_stop_preserves_earlier_completed_tool_results_on_disk`: 3-tool batch where tool #1 succeeds, tool #2 triggers `Stop`/error; asserts `transcript.json` contains tool #1 with `outcome: "confirmed"` and tool #2 with exact stop `outcome`, zero `INTERRUPTED_TOOL_RESULT`.
   - `subagent_wave_commits_each_child_before_wave_join`: barrier holds child #2 while child #1 finishes; reads `transcript.json` from disk while child #2 is blocked and asserts child #1's `outcome` is already durable!
   - `t4_ok_t5_sqlite_fail_preserves_transcript_and_blocks_redispatch`: fault-injects SQLite failure at T5, asserts transcript outcome preserved, `PendingReconciliation` recorded, `HarnessNotice` emitted, re-dispatch of same `ToolExecutionKey` blocked, and startup reconciliation succeeds ONLY when `(attempt_id, ToolExecutionKey, outcome)` all match (mismatch test leaves `OutcomeUnknown`!).
   - `bash_self_edit_tamper_reverts_while_whitelisted_system_repair_succeeds`: tests both (a) bash mutating committed `slot[0]` reverts to pre-bash bytes and (b) `repair_untrusted_system_messages` succeeds without false tamper revert.
   - `legacy_outcome_less_tool_message_reads_as_legacy_unknown_outcome`: loads pre-Phase-4 JSON without `outcome`, asserts readable and non-retryable.
   - `repair_quarantines_orphan_and_spoofed_interrupted_duplicate_non_destructively`: verifies `transcript.quarantine.*.json` created and spoofed text never preempts real `confirmed`+`attempt_id` result.
   - `m12_finish_without_tool_calls_persists_reasoning`: asserts `reasoning_content` preserved on disk.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- session::freehand::transcript:: session::freehand::tests::`
7. **Expected RED failure:** Tool #1 missing on `BatchOutcome::Stop`; missing `outcome`/`attempt_id` fields; child #1 absent mid-wave.
8. **Implementation steps:**
   - [ ] Write failing tests above.
   - [ ] Verify RED.
   - [ ] Implement `persistence.rs` (`IncrementalToolCommitter`, `pre_bash_node_snapshot`, per-child sink, `PendingReconciliation`, cached `(revision, bundle_id)`).
   - [ ] Update `init.rs`, `validate.rs`, `repair.rs`, `batch.rs`, `bash.rs`, `extensions.rs`, `subagent/runner.rs`, `turn/usage_billing.rs:185` (`M-12`), `turn/stream/gateway.rs:124-137` (`M14`), `turn/stream/http.rs:238,252,259`, and `compaction.rs:161-162`.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** Zero lost completed tool outcomes; zero `let _ =` swallowed writes; historical transcripts readable.
10. **Invariants:** T0–T5 ordering; committed `outcome`+`attempt_id` immutable against `repair.rs`/compaction/restore/bash (`P7`).
11. **Spec review:** Check `C1`, `C2`, `I3`, `I9`, `I11`, `I19`, `ER-C2`, `ER-C3`, `ER-I15`, `M4`, `M6`, `M7`, `M-12`, `M-14`, `R4`, `P7`.
12. **Code-quality/safety review:** Keep `batch.rs` and `persistence.rs` `<= 650` lines; zero unchecked writes.
13. **Post-remediation re-review:** Required if any T0–T5 branch changes.
14. **Traceability:** `C1`, `C2`, `I3`, `I9`, `I11`, `I19`, `ER-C2`, `ER-C3`, `ER-I15`, `M4`, `M6`, `M7`, `HR3R-B3`, `HR3R-H1`, `HR3R-H2`, `HR3R-M1..M3`, `R4`, `D6`, `P7`.

### Task 4.3.4: Windows NTFS Atomic Writes, Corrupt Backup Atomicity, Path Narrowing & Persistence Benchmark (`ER-I16`, `M5`, `ER-M2`, `ER-M3`, `HR3R-L1`, `HR5-5`, `HR5-9`)

1. **Objective & scope:** Wrap `std::fs::rename` *before* `remove_file(&tmp_path)` with bounded jittered retry (5 attempts: `5/15/30/60/120 ms`) for Windows `raw_os_error() == Some(5 | 32 | 33)`, switch to compact JSON for active transcripts, replace non-atomic `fs::copy` in `backup_corrupt_transcript` / `backup_corrupt_store` with `atomic_write_bytes`, narrow `is_transcript_storage_path` to exact `transcript.json` (+ `transcript.json.bak` only), add `#[cfg(unix)]` parent-dir `sync_all()`, and benchmark N-tool persistence latency + `MAX_PATH`.
2. **Files & symbols:**
   - Modify: `crates/openagent-runtime/src/storage/store/files.rs:90-98,125-134`
   - Modify: `crates/openagent-runtime/src/session/freehand/transcript/io.rs:39-54`
   - Test: `crates/openagent-runtime/src/storage/store/tests.rs` & `transcript/io.rs` tests
3. **Prerequisites:** Task `4.3.3`.
4. **Existing → intended behavior:** First transient rename failure unlinks `tmp_path`; corrupt backups use non-atomic `fs::copy`; `is_transcript_storage_path` matches `transcript.corrupt.*.json` and `transcript.pre-compact.*.json`. Intended: retry-before-unlink handles `5|32|33`; atomic corrupt backups; exact path match; compact JSON.
5. **Behavioral RED tests:**
   - `atomic_write_retries_transient_sharing_violation_without_unlinking_tmp`: injectable rename fn fails twice with OS error `32` (`5`, `33` also tested), succeeds on attempt 3; asserts temp file preserved across retries and final bytes intact.
   - `is_transcript_storage_path_excludes_backup_and_quarantine_files`: asserts `true` for `transcript.json` (and `.bak`), `false` for `transcript.pre-compact.1.json`, `transcript.corrupt.1.json`, `transcript.quarantine.1.json`.
   - `corrupt_backup_uses_atomic_temp_and_rename`: verifies zero partial/truncated backup file left on injected write error.
   - `persistence_benchmark_10_tool_batch_and_long_path`: measures 10-tool incremental commit p50/p95 latency on NTFS (records numbers in closure log; no brittle wall-clock flake) and succeeds on a path > 220 chars.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- storage::store:: session::freehand::transcript::io::`
7. **Expected RED failure:** Missing retry-before-unlink; `is_transcript_storage_path` returns `true` for `quarantine`/`corrupt`/`pre-compact`.
8. **Implementation steps:**
   - [ ] Write failing tests.
   - [ ] Verify RED.
   - [ ] Implement retry-before-unlink (`5|32|33`), `atomic_write_bytes` for corrupt backups, exact `is_transcript_storage_path`, compact JSON serialization for active transcripts, and `#[cfg(unix)]` dir `sync_all()` (honestly documenting NTFS `FlushFileBuffers` temp-file guarantee).
   - Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** All 4 tests pass cleanly; no truncated backups possible.
10. **Invariants:** Zero per-token streaming fsync; NTFS durability documented honestly.
11. **Spec review:** Check `ER-I16`, `M5`, `ER-M2`, `ER-M3`, `HR3R-L1`, `HR5-5`, `HR5-9`.
12. **Code-quality/safety review:** Verify retry strictly skips non-transient errors (e.g. `PermissionDenied` on readonly dir fails immediately without waiting 230ms).
13. **Post-remediation re-review:** Re-run on any rename-loop change.
14. **Traceability:** `M5`, `ER-I16`, `ER-M2`, `ER-M3`, `HR3R-L1`, `HR5-5`, `HR5-9`.

### Task 4.3.5: Shared Bounded `SqliteWriter` Actor, Caller Migration, `PRAGMA synchronous = FULL`, Corrupt-DB Fail-Closed & `G4` Extended Crash Reconciliation (`G3`, `G4`, `GRB-1..GRB-7`, `GRE-2`, `GRE-4`, Audit B)

1. **Objective & scope:** Add explicit `PRAGMA synchronous = FULL` for `file_backed` DBs (`migrations.rs:260-273`; assert `== 2` in `schema_and_leases.rs:24` — `GRB-7`!); run `integrity_check_conn` on existing non-empty DBs *before* mutating pragmas/bootstrapping tables (`storage/db/mod.rs:85-90`) and block mutating runs in `bootstrap.rs:42-54,185` on integrity/open error (`GRB-4`!); create **one** bounded shared `SqliteWriter` actor (`MAX_SQLITE_WRITER_QUEUE = 128`, sync durable ACK required before T2 dispatch, actor panic → `WriterStopped`, zero blocking SQLite on GPUI/Tokio threads); **migrate ALL `Arc<Mutex<SqliteStore>>` callers** (`config.rs:83`, `lease.rs:40,65,92,100`, `attempt.rs:36,80`, `usage.rs:189,235`, `turn.rs:399`, desktop `sessions.rs:126,153`, `checkpoints.rs:142`, `workspace.rs:293`, `automations.rs:107`, `catalog.rs:9` — `GRB-1`!) and make `RunLeaseGuard::drop` (`lease.rs:98-103`) non-blocking `try_send` (`GRB-3`!); add an injectable **`ArtifactExists` trait seam** (`GRE-2`/`GRB-6` — bound to `ArtifactStore` in `4.6.4`, zero forward ref!) for `G4` reconciliation (`ArtifactMissing`, Windows reboot, idempotency, **Audit B** pre-migration vs operational rollback).
2. **Files & symbols:**
   - Create: `crates/openagent-runtime/src/storage/db/writer.rs` (`SqliteWriter`, `SqliteWriterHandle`, `ArtifactExists`, `SqliteError::WriterStopped`, `MAX_SQLITE_WRITER_QUEUE = 128`)
   - Modify: `crates/openagent-runtime/src/storage/db/{mod.rs:85-90, migrations.rs:260-273,304-318,335-347}`, `session/freehand/{config.rs:83, lease.rs:40-103, attempt.rs:36,80, usage.rs:189,235}`
   - Modify: `apps/desktop/src/app/{bootstrap.rs:42-54,185, turn.rs:399, sessions.rs:126,153, checkpoints.rs:142, workspace.rs:293, automations.rs:107, catalog.rs:9}`
   - Test: `storage/db/tests/{schema_and_leases.rs:24, ...}`
3. **Prerequisites:** Task `4.3.4`.
4. **Behavioral RED tests (compile-safe no-op stubs first per Audit D — `GRE-4`!):**
   - `g3_sqlite_writer_serializes_concurrent_main_and_subagent_writes_without_busy` (asserts zero `SQLITE_BUSY`, `PRAGMA synchronous == 2`, zero direct `Mutex<SqliteStore>` bypasses).
   - `g3_queued_write_does_not_authorize_t2_dispatch_without_durable_ack` (stub drops ACK/ignores `WriterStopped` in RED!).
   - `g3_run_lease_guard_drop_never_deadlocks_when_writer_queue_full` (`GRB-3`!).
   - `g4_corrupt_db_fails_closed_before_pragma_mutation_and_blocks_desktop_mutating_runs` (`GRB-4`!).
   - `g4_startup_reconciliation_handles_reboot_artifact_missing_via_trait_seam_and_idempotency` (uses fake `ArtifactExists` returning `false`!).
   - `audit_b_operational_rollback_never_restores_stale_pre_migration_backup`.
   - `grb2_wal_checkpoint_busy_fails_backup_closed`.
5. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- storage::db:: g3_ g4_ audit_b_ grb2_; cargo test -j 1 -p openagent-desktop --lib`
6. **Expected RED failure:** Behavioral failures from compile-safe stubs (`PRAGMA synchronous != 2`, `WAL` mutated before integrity check, busy checkpoint silently ignored, `Drop` blocks when queue full, fake `ArtifactExists` not surfaced as `ArtifactMissing`).
7. **Implementation steps:**
   - [ ] Land compile-safe stubs + write failing behavioral tests.
   - [ ] Verify RED.
   - [ ] Implement `writer.rs`, `PRAGMA synchronous = FULL`, integrity-first open, `checkpoint.0 == 0` guard, non-blocking `RunLeaseGuard::drop`, `ArtifactExists` seam, and migrate all runtime/desktop `SqliteStore` callers.
   - [ ] Run tests + clippy and verify GREEN (post-`4.3` foundation checkpoint per **G8** — zero new external dispatch paths enabled yet!).
8. **Expected GREEN behavior:** Zero `SQLITE_BUSY`; zero GPUI/Tokio SQLite blocking; zero Phase 5 `billed_usage` edits.
9. **Invariants:** `G3`, `G4`, `GRB-1..7`, Audit B, Audit D.
10. **Reviews & gates:** Independent spec + concurrency/safety review.
11. **Traceability:** `G3`, `G4`, `GRB-1..7`, `GRE-2`, `GRE-4`, Audit B, Audit D.

---

## Slice 4.4 — Permission, MCP & Tool-Dispatch Safety (`R3`, `D9`, `P5`)

**Slice exit gates:** `cargo test -j 1 -p openagent-runtime --lib -- mcp:: permission:: config::agent::hooks:: config::skills:: gateway::accumulate::`, `cargo test -j 1 -p openagent-protocol`, zero hidden post-dispatch retries, zero `None` bypasses, zero heuristic security boundaries.

### Task 4.4.1: Two-Pass Atomic Batch Validation & Collision-Free `EventAccumulator` Synthetic IDs (`ER-C4`, `ER-M8`)

1. **Objective & scope:** Fix `EventAccumulator::finalize` synthetic ID generation to collect explicit IDs first (`synth_{turn}_{idx}` with collision suffix), enforce two-pass pre-dispatch validation across the entire tool batch (rejecting empty/whitespace/duplicate IDs, slot overflow, `raw_arguments.is_some()`, invalid JSON object/schema before dispatching **any** tool), and replace `BTreeMap<String, String>` result accumulator with slot-indexed `Vec<Option<ToolResultEntry>>`.
2. **Files & symbols:**
   - Modify: `crates/openagent-runtime/src/gateway/accumulate.rs:466-470` (`finalize` explicit-ID `BTreeSet` pass)
   - Modify: `crates/openagent-runtime/src/session/freehand/turn/tool/batch.rs` (Pass 1 & Pass 2 before loop, `Vec<Option<ToolResultEntry>>`)
   - Test: `crates/openagent-runtime/src/gateway/tests/` & `session/freehand/tests/`
3. **Prerequisites:** Tasks `4.3.3`, `4.1.2`.
4. **Existing → intended behavior:** Explicit ID `"synth_0"` can collide with generated synthetic ID; duplicate IDs silently overwrite in `BTreeMap`. Intended: zero collision, entire batch rejected before tool #0 dispatches if any slot is malformed or duplicated.
5. **Behavioral RED tests:**
   - `accumulator_synth_id_never_collides_with_explicit_id`: explicit slot `"synth_1_1"` + missing-ID slot produces two distinct IDs.
   - `batch_two_pass_rejects_duplicate_and_malformed_before_any_dispatch`: tool #0 is valid `bash` writing a marker file; tool #1 has duplicate ID (sub-case 2: empty ID; sub-case 3: non-object args); asserts entire batch rejected and **marker file does not exist**.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- gateway::accumulate:: batch_two_pass`
7. **Expected RED failure:** ID collision / tool #0 executes before tool #1 validation fails.
8. **Implementation steps:**
   - [ ] Write failing tests.
   - [ ] Verify RED.
   - [ ] Update `accumulate.rs` and `batch.rs` two-pass pre-validation + slot-indexed `Vec`.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** Zero partial execution on malformed batch; zero ID collision.
10. **Invariants:** Correction `A`; atomic pre-dispatch validation.
11. **Spec review:** Check `ER-C4`, `ER-M8`, Correction `A`.
12. **Code-quality/safety review:** Verify no duplicate validation bypass in `subagent/runner.rs` (reuse shared validator).
13. **Post-remediation re-review:** If validator signature changes.
14. **Traceability:** `ER-C4`, `ER-M8`, `HR2-1`.

### Task 4.4.2: `ApprovalIdentity`, `PendingApprovalSlot`, `PolicyEpochGate` Linearization, Scoped Wildcards, `Plan`-Mode & All Sandbox Sites (`D9`, `P5`, `HPC-1..HPC-3`, `HPC-5`, `HPC-6`, `HPC-8`, `HPE-1`, `HPF-5`, `HR2-2..HR2-4`, `HR2-7`)

1. **Objective & scope:** Add **`tool_call_id` and `args_digest` only** to `PermissionRequest` (`id`/`session_id`/`policy_generation`/`run_id` already exist at `tools.rs:197-229` — `HPA-9`!) and additive `Option<...>` identity fields to `PermissionResponse` (keeping existing `const fn` constructors defaulting to `None` — `HPA-9`!); specify `compute_args_digest` as length-prefixed UTF-8 `tool_name` + canonical sorted-key JSON (`HPC-7`!); implement `policy_gate.rs` (`PolicyEpochGate` wired to `OpenAgentShell` via `PolicyEpochHandle` at `apps/desktop/src/app/events.rs:312-313` — `HPE-1`!, single-use `PendingApprovalSlot`, cancel/revoke/timeout/disconnect unblock); check `PolicyEpochGate` immediately before exec/spawn/write across **`bash.rs`, `subagent/bash.rs:51-53,95`, `hooks.rs:43,88`, `wave.rs:80,107`, `mcp/stdio.rs`, and `mcp/http.rs` (`HPC-3`)**; fix `.is_some_and` `None` bypasses (`== Some(pinned)`) and `live_policy_generation: None` fail-closed (`policy.rs:201-203` — `HPC-6`); **keep scoped `mcp__<id>:*` wildcards solely for non-bash server policies while rejecting bare `*`/`tool:*`/empty prefix for bash & user grants (`HPC-1`)**; replace `bash:{first}*` (`permissions.rs:19`) with literal `bash:{command}` and deprecate/tighten `evaluate_*` (`HPC-6`); fix `ls`/`dir` word-boundary bug (`permissions.rs:189-208`, `M12` — `HPF-5`!); acquire `RunLeaseGuard` unconditionally for non-`Plan` `bash` **and subagent `bash`** (`subagent/bash.rs:59` — `HPC-5`); hard-deny `SubagentMode::Write` in `Plan` mode; thread `&CancelHandle` into `hooks.rs:88` + exact hook matchers; route **all 4 skill functions** (`read_skill_instructions`, `read_skill_resource`, `list_skill_resources`, AND `scan_dir:287` — `HPC-8`) through bounded `WorkspaceFs` + return/emit user-visible `HarnessNotice` on `allowed_tools` in **both** `ext_tools/skill_call.rs` and `build_active_skills_prompt:178` (`HPA-2`, `HPC-8`!) + `load_skill` `Safe` `AttemptRecord`; split `trusted_appcontainer_enabled` in `resolver.rs` and route **`mcp/stdio.rs`, `hooks.rs`, `automations.rs:154-155`, `process/shell_exec/mod.rs:76-77`, and `session/freehand/tools.rs:175-176`** through `resolve_policy`, documenting/gating `openai_plugins.rs:289-290`, `plugins/staging.rs:72-73`, and `project/git.rs:43-44` (`HPC-2`!); map `AllowDomains` at `sandbox.rs:205` to `Err(Unavailable)` (`HPC-9`).
2. **Files & symbols:**
   - Create: `crates/openagent-runtime/src/session/freehand/policy_gate.rs` (`PolicyEpochGate`, `ApprovalIdentity`, `PendingApprovalSlot`, `compute_args_digest`)
   - Modify: `crates/openagent-protocol/src/models/tools.rs:47-90,197-229` (`tool_call_id` + `args_digest` on `PermissionRequest`; `Option<...>` identity on `PermissionResponse` keeping `const fn` constructors!)
   - Modify: `crates/openagent-runtime/src/permission/policy/{resolver.rs:86-90, matching.rs:16,22,28-30}`
   - Modify: `crates/openagent-runtime/src/tool/tools/{permissions.rs:19,52-235, readonly_guard.rs}` (replace `bash:{first}*`, fix `ls`/`dir` word boundary `M12`, deprecate/tighten `evaluate_*`)
   - Modify: `crates/openagent-runtime/src/session/freehand/{policy.rs:43-47,185-186,201-203,330-355, tools.rs:175-176}`
   - Modify: `crates/openagent-runtime/src/session/freehand/turn/tool/{bash.rs, extensions.rs}`, `ext_tools/{mcp_call.rs, skill_call.rs}`, `subagent/{bash.rs:51-59,95, wave.rs:80,107}`
   - Modify: `crates/openagent-runtime/src/config/{agent/hooks.rs:38-39,62-70,88, skills/discovery.rs:90-178,287, openai_plugins.rs:289-290, plugins/staging.rs:72-73}`, `project/git.rs:43-44`, `process/shell_exec/mod.rs:76-77`, `process/process_service/sandbox.rs:205`
   - Modify: `apps/desktop/src/app/{events.rs:312-313, mod.rs:106, automations.rs:154-155}` (wire `PolicyEpochHandle` + `resolve_policy`!)
   - Test: `permission/`, `session/freehand/tests/`, `config/skills/`, `config/agent/`
   - *(New tests added: `mcp_server_deny_default_still_blocks_with_scoped_wildcard`, `bash_ls_and_dir_word_boundary_no_false_allow`, `pinned_skill_allowed_tools_emits_harness_notice`, `automations_and_shell_exec_enforce_untrusted_workspace_ceiling`!)*
3. **Prerequisites:** Tasks `4.2.2`, `4.3.3`, `4.4.1`.
4. **Existing → intended behavior:** Missing `policy_generation` bypasses checks via `.is_some_and`; `AllowSession` on `echo *` creates prefix wildcard; 30s `PreToolUse` hooks lack cancel & post-hook revoke check; `Plan`-mode `spawn_subagent(mode:"write")` creates worktrees without lease; `hooks.rs`/`mcp/stdio.rs` hand-build `HostExecution::Allowed`; `AllowDomains` silently drops network; `list_skill_resources` skips canonicalization. Intended: strict 6-field single-use approval, linearizable `PolicyEpochGate`, fail-closed mandatory sandbox + `AllowDomains`, `Plan` hard-deny, literal grants, bounded `WorkspaceFs` skills, user-visible `allowed_tools` `HarnessNotice`.
5. **Behavioral RED tests:**
   - `approval_rejects_none_mismatched_args_digest_and_double_use`: tests all 6 fields mismatched, `None` generation, and replay of consumed slot → all `RejectedStale`.
   - `p5_revocation_linearization_blocks_exec_after_bump_returns`: barrier pauses worker immediately before `policy_gate` check (after T2 claim), main thread calls `bump_policy_generation()` and returns, barrier releases worker → asserts **external marker command never runs** and transcript persists `outcome: "revoked"`.
   - `audit_a_post_release_preemption_window_cancels_registered_token` (`GRC-6`, `Audit A`!): second deterministic barrier pauses *after* `policy_gate` releases and *before* syscall/spawn, main thread calls `bump_policy_generation()`; asserts the registered `CancelToken` is cancelled immediately and the attempt resolves honestly to terminated/`OutcomeUnknown`.
   - `plan_mode_hard_denies_write_subagent_before_create_dir_all`: runs `spawn_subagent(mode:"write")` in `PermissionMode::Plan`, asserts denied and zero worktree directory/branch created.
   - `bash_grant_ending_in_star_matches_literally_not_prefix`: approves `echo foo*`, invokes `echo foobar`, asserts `Ask` (not auto-allowed).
   - `pre_tool_use_hook_observes_cancel_and_post_hook_revocation_blocks_dispatch`: bumps policy gen mid-hook, asserts tool never dispatches.
   - `allow_domains_with_required_sandbox_returns_unavailable`: asserts `Err(ProcessError::Unavailable)`.
   - `skill_with_allowed_tools_emits_user_visible_harness_notice_and_cannot_expand_permissions`: asserts `HarnessNotice` emitted and `Plan`/deny rules still block.
   - `skill_symlink_escape_and_oversized_instructions_rejected`: asserts `WorkspaceFs` rejects symlink escape & caps size across all 3 functions.
   - `hook_matcher_uses_exact_match_not_substring`: matcher `"sh"` does not fire on `"dashboard_tool"`.
6. **Exact test command:** `cargo test -j 1 -p openagent-protocol; cargo test -j 1 -p openagent-runtime --lib -- permission:: config::skills:: config::agent:: p5_revocation plan_mode_hard_denies`
7. **Expected RED failure:** Missing `PolicyEpochGate`/`args_digest`, `Plan` creates worktree, `echo *` matches `echo foobar`, `None` bypasses generation check.
8. **Implementation steps:**
   - [ ] Write failing tests (using `Barrier` for `P5`).
   - [ ] Verify RED.
   - [ ] Implement `policy_gate.rs`, additive `PermissionRequest`/`Response` fields, `resolver.rs` split, literal grants, `Plan` hard-deny, `PreToolUse`/`PostToolUse`/`PlanUpdate` checks, `hooks.rs` `&CancelToken` + exact matcher + `resolve_policy`, `WorkspaceFs` skills + `HarnessNotice` for `allowed_tools` (plus `load_skill` `Safe` `AttemptRecord`), `AllowDomains` `Err(Unavailable)`.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** All 9 new tests + existing permission/policy/skill/hook tests pass.
10. **Invariants:** Zero lock across SQLite or external I/O (`PolicyEpochGate` is ~50ns memory only); R3 AppContainer deferral preserved (`trusted_appcontainer_enabled = false`); `allowed_tools` deferral emits user-visible `HarnessNotice`.
11. **Spec review:** Check `D9`, `R3`, `P5`, `HR2-2`, `HR2-3`, `HR2-4`, `HR2-7`, `I2`, `I21`, `ER-C5`, `ER-C6`, `ER-I13`, `ER-I14`, `M12`.
12. **Code-quality/safety review:** Security-focused review of every `resolve_policy` call site and grant matcher.
13. **Post-remediation re-review:** Mandatory for any permission/revocation edit.
14. **Traceability:** `I2`, `I21`, `M12`, `ER-C5`, `ER-C6`, `ER-I13`, `ER-I14`, `HR2-2..4`, `HR2-7`, `D9`, `P5`.

### Task 4.4.3: 9-Variant `McpRpcError`, Bounds, HTTP Hardening, Pool Retry Removal, Scoped Secrets & Job Object Kill Handles (`C4`, `C5`, `ER-I11`, `ER-I12`, `ER-M1`, `HPC-4`, `HPC-7`, `HPC-9`, `HPE-3`, `HR2-5`)

1. **Objective & scope:** Add `mcp/limits.rs` with 9-variant `McpRpcError` and hard caps (`4 MiB` line/`Content-Length`/HTTP body, `32` headers, `8 KiB` header line, `64` JSON depth, `16 MiB` aggregate `ByteBudget`); replace unbounded `reader.read_line` (`stdio.rs:330`) with bounded chunk reader (`HPC-7`!); remove hidden `mcp/pool.rs:241-249` retry after `Dispatched`; move `ChildKillHandle` + `CancelToken` outside `Mutex<ServerSlot>` using `4.2`'s Job Object kill; **use `try_lock()` in `shutdown_all`/`shutdown_server` (`pool.rs:177,194`) so busy blocking HTTP slots never hang shutdown 300s (`HPE-3`!)**; cache pooled `reqwest::blocking::Client` and monotonic `next_http_id` (starting at `2`) on `ServerSlot` (`HPC-7`!); enforce `.redirect(Policy::none())`, `.retry(retry::never())`, strict `id == expected_id` on **both JSON and SSE** (reject mismatched/`null` immediately), explicit `reqwest` error mapping, and arbitrary ASCII case-insensitive `Content-Length`; **restrict `resolve_secret_var` (`mcp/config.rs:73-98`) to scoped `plugin:<id>:<ENV>`/`mcp:<id>:<ENV>` only, removing unscoped `secrets.get(name)` at `:91-93` and `std::env::var` at `:94-97` (`HPC-4`!)**; preserve MCP `image` blocks or emit explicit placeholder + `HarnessNotice` in `pool.rs:342-358` (`HPC-9`!); bound `mcp/stdio.rs:236-237` `wait_millis`; thread `WorkspaceTrust`/`PolicyGeneration` into `spawn_stdio` (`resolve_policy`); check `PolicyEpochGate` immediately before `pipe_write`/`req.send()` (`HPC-3`).
2. **Files & symbols:**
   - Create: `crates/openagent-runtime/src/mcp/limits.rs` (`McpRpcError`, byte/depth/header caps, `McpResponseBudget`)
   - Modify: `crates/openagent-runtime/src/mcp/{config,http,pool,stdio}.rs`
   - Modify: `crates/openagent-runtime/src/session/freehand/ext_tools/mcp_call.rs:304-316` (T2 `Dispatched` strictly right before pipe/socket write, after connect/serialize; `WritePartialOrFlush`/`PostWrite*` → `OutcomeUnknown`, never retried!)
   - Test: `crates/openagent-runtime/src/mcp/tests/`
3. **Prerequisites:** Tasks `4.2.2`, `4.3.3`, `4.4.2`.
4. **Existing → intended behavior:** `stdio.rs` maps write/flush errors to `PreWriteTransport` and allocates `vec![0u8; len]`; `http.rs` calls unbounded `resp.text()`, hardcodes `"id": 1`/`2`, uses `last_obj` fallback; `pool.rs` retries internally after T2 committed `Dispatched`; `mcp/config.rs` falls back to arbitrary `std::env::var`. Intended: strict pre-write vs post-write separation, zero hidden post-dispatch retries, bounded streaming reads + depth 64 + aggregate `16 MiB`, Job Object kill outside mutex, scoped env.
5. **Behavioral RED tests:**
   - `mcp_stdio_partial_write_timeout_and_eof_map_to_outcome_unknown_without_retry`: mock stdio server counts `tools/call` deliveries; asserts **exactly 1** delivery on timeout/EOF/mid-write error and DB state `OutcomeUnknown`.
   - `mcp_stdio_rejects_oversized_and_mixed_case_content_length_without_oom`: sends `CONTENT-LENGTH: 1000000000`, asserts `ResourceLimitExceeded` with zero huge alloc.
   - `mcp_http_rejects_redirect_mismatched_id_null_id_and_oversized_body`: 4 sub-cases against local TCP mock server, asserts monotonic IDs starting at `2`, immediate `PostWriteProtocolError` on wrong/`null` ID, no redirect follow, body capped at `4 MiB`.
   - `mcp_cancel_kills_hung_stdio_tree_without_blocking_other_servers`: hangs server A under `tools/call`, cancels A, asserts server B completes immediately (`< 1s`) while A's Job Object tree dies (`< 2s`).
   - `mcp_config_blocks_unscoped_parent_env_secret_expansion`: asserts `${RANDOM_PARENT_SECRET}` does not leak into MCP child env.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- mcp::tests::`
7. **Expected RED failure:** `vec![0u8; len]` / `resp.text()` / hidden retry sends 2 calls / wrong ID hangs to timeout / secret env leaks.
8. **Implementation steps:**
   - [ ] Write failing tests.
   - [ ] Verify RED.
   - [ ] Create `mcp/limits.rs`, update `config.rs`, `stdio.rs`, `http.rs`, `pool.rs`, and `mcp_call.rs` (documenting blocking HTTP MCP cancel limit until Phase 6 in `mcp/http.rs` module doc).
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** All 5 new tests + existing MCP tests pass; zero 5-min mutex hang.
10. **Invariants:** Correction `C`; never hold `McpSlot` lock across kill/shutdown I/O.
11. **Spec review:** Check `C4`, `C5`, `ER-I11`, `ER-I12`, `ER-M1`, `HR2-5`, `HR2-8`.
12. **Code-quality/safety review:** Check `stdio.rs` / `pool.rs` `<= 650` lines; verify `reqwest` error mapping (`is_connect` / `is_timeout` / `is_body`).
13. **Post-remediation re-review:** Required if retry/error variant changes.
14. **Traceability:** `C4`, `C5`, `I18` (MCP), `ER-I11`, `ER-I12`, `ER-M1`, `HR2-5`, `HR2-8`.

---

## Slice 4.5 — `GatewayClient` Production Prerequisites (`R6`, `P1`, `HR1-2`, `HR1-7`, `HR1-8`)

**Slice exit gates:** `cargo test -j 1 -p openagent-protocol`, `cargo test -j 1 -p openagent-runtime --lib -- gateway::`, zero silent extension-event drops, `PartialStreamSnapshot` populated on both `stream()` and `complete()` `InlineError`.

### Task 4.5.1: `TargetSpec`, `P1` Connection Provenance, `auth_header` Fail-Closed & `ContinuationState.connection_id` (`P1`, `HR1-2`, `I5`, `I14`, `ER-I7`, `ER-I18`, `ER-M7`)

1. **Objective & scope:** Add additive `connection_id: Option<String>` to `ProviderConnection` and `ContinuationState`; add `source_kind` + `connection_id: Option<String>` to `ProviderFallbackTarget`; create `gateway/target.rs` implementing strict **`P1`** provenance check (failing closed on `(None, None)` for sensitive reasoning/encrypted/signature replay!); make `config/agent/http.rs:203` `auth_header` fail closed on unknown `#[non_exhaustive]` variants; set `stateless_responses: true` for `ApiKind::OpenAiResponses`; update `compile_checked` to clone/extend immutable `&ToolAliasMap` with `options.tools ∪ history` (`CompileError::AliasCollision` on conflict).
2. **Files & symbols:**
   - Create: `crates/openagent-runtime/src/gateway/target.rs` (`TargetSpec`, `OutboundRequestProfile`, `OutboundRequestProfileKey`, `is_sensitive_replay_compatible`)
   - Modify: `crates/openagent-protocol/src/models/auth.rs:117-150` (`connection_id: Option<String>`)
   - Modify: `crates/openagent-protocol/src/messages/{compatibility.rs:131-151, continuation.rs:18-41,93-109, blocks.rs, opaque.rs}` (**enforce `P1` `(Some(a), Some(b)) && a == b` directly in `is_block_compatible_with_provenance` and `ensure_compatible`!** — `HPA-4`, `HPD-1`!)
   - Modify: `crates/openagent-runtime/src/config/agent/http.rs:203` (explicit `AuthHeaderMode::Bearer` match, reject unknown variants)
   - Modify: `crates/openagent-runtime/src/gateway/mod.rs:584-629,711-716` (delegate helpers into `gateway/target.rs` so `gateway/mod.rs` stays `<= 800` lines — `HPA-8`!; update `ensure_compatible` call at `:614`; thread `connection_id` onto sensitive signatures too — `HPD-1`!)
   - Test: `openagent-protocol/src/messages/tests/validation.rs` + `gateway/tests/{r3_replay_and_provenance.rs, client/*}` (`HPA-4`!)
3. **Prerequisites:** Task `4.4.3`.
4. **Existing → intended behavior:** `ProviderConnection` and `ContinuationState` lack `connection_id`; `auth_header` wildcard silently emits `Authorization: Bearer`; `compile_checked` skips history merge when `Some(&map)` is passed. Intended: `P1` fail-closed provenance (`(Some(a), Some(b)) && a == b` required for sensitive replay; historical rows untouched), fail-closed `auth_header`, `stateless_responses: true`, immutable-safe cloned alias merge.
5. **Behavioral RED tests:**
   - `p1_none_connection_id_fails_closed_for_sensitive_metadata`: tests `(None, None)`, `(Some("a"), None)`, `(None, Some("a"))`, `(Some("a"), Some("b"))` all omit `ThinkingBlock.signature`/encrypted `OpaqueBlock`/`thoughtSignature` with `OmittedBlock` diagnostic while keeping plain text/tool calls/results intact; `(Some("a"), Some("a"))` with matching `provider_id` + `api_kind` + `model_id` replays cleanly!
   - `auth_header_rejects_unknown_mode_instead_of_sending_bearer`: asserts `Err(UnsupportedAuthMode)`.
   - `compile_checked_external_alias_map_merges_disconnected_mcp_history`: passes `Some(&small_map)` with history referencing a disconnected MCP tool, asserts no `UnresolvedToolName` and original `small_map` unchanged.
   - `responses_compile_sets_stateless_store_false`: asserts compiled JSON has `"store": false`.
6. **Exact test command:** `cargo test -j 1 -p openagent-protocol; cargo test -j 1 -p openagent-runtime --lib -- gateway:: p1_none_connection_id`
7. **Expected RED failure:** `(None, None)` replays sensitive metadata or missing `connection_id`; `compile_checked` fails with `UnresolvedToolName`.
8. **Implementation steps:**
   - [ ] Write failing tests.
   - [ ] Verify RED.
   - [ ] Add additive fields in `openagent-protocol` (keeping historical JSON round-trip clean!), create `gateway/target.rs`, update `auth_header` and `compile_checked`.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** All 4 tests + all Phase 3 replay/provenance tests pass (update any fixture relying on missing `connection_id` ONLY by giving it explicit matching `Some("test-conn")` — never weaken `P1`!).
10. **Invariants:** `D8`, `P1`, no credential leakage across origins.
11. **Spec review:** Check `P1`, `HR1-2`, `HR1-8`, `I5`, `I14`, `ER-I7`, `ER-I18`, `ER-M7`.
12. **Code-quality/safety review:** Verify `gateway/mod.rs` remains `<= 800` lines (currently 783 — move new helpers into `gateway/target.rs`!).
13. **Post-remediation re-review:** If `ContinuationState` serde changes.
14. **Traceability:** `I5`, `I14`, `ER-I7`, `ER-I18`, `ER-M7`, `HR1-2`, `HR1-8`, `P1`.

### Task 4.5.2: `PartialStreamSnapshot` (`stream()` & `complete()`), `Retry-After` Capture, `TimeoutStage::Overall`, `max_extension_events` Error & `CompletionResult` Dedup (`R6`, `I4`, `I6`, `ER-I8`, `ER-I10`, `ER-M5`, `HPA-5`, `HPD-6`, `HPD-9`, `HPD-10`, `HPF-12`, `HR1-7`, `HR4-5`, `HR4-10`)

1. **Objective & scope:** Add `PartialStreamSnapshot` + `GatewayCallFailure` (folding events & latching `replay_unsafe_boundary_crossed` on sink emission even on `InlineError` in **both** `runner/emit.rs:124-156` and `runner/mod.rs:414-435` — `HPD-9`!); extract **all** `RETRY_AFTER` headers via `get_all(RETRY_AFTER)` in `runner/emit.rs:16-58` *before* draining error body; update `gateway/client/error.rs:273` so `TimeoutStage::Admission | TimeoutStage::Overall` both return `false` from `is_retryable()` (`HPD-6`!); change `DecoderAccounting::charge_extension` to `Result<(), DecodeError>` and update **`gateway/accumulate.rs:443`** (`HPA-5`!), Anthropic (`anthropic/decode.rs:164-169`), and Responses (`openai_responses/decode.rs:227-232`); remove duplicate `CompletionResult.execution_eligibility` (`client/mod.rs:389`, keeping `GatewayOutcome` at `:367/:368` — `HPD-10`/`HPF-12`!).
2. **Files & symbols:**
   - Modify: `crates/openagent-runtime/src/gateway/{decoder.rs:185, accumulate.rs:443}` (`charge_extension -> Result<(), DecodeError>`)
   - Modify: `crates/openagent-runtime/src/gateway/anthropic/decode.rs:164-169`, `openai_responses/decode.rs:227-232`
   - Modify: `crates/openagent-runtime/src/gateway/client/{error.rs, mod.rs, runner/emit.rs, runner/mod.rs}`
   - Test: `crates/openagent-runtime/src/gateway/tests/client/` & decoder tests
3. **Prerequisites:** Task `4.5.1`.
4. **Existing → intended behavior:** Excess extension events silently fall into `_ => {}`; `InlineError` returns `Err` before folding `usage`/`response_id`/`bytes_received` in both `emit.rs` and `run_complete`; `retry-after` header is discarded before error body drain. Intended: explicit `LimitExceeded`, complete `PartialStreamSnapshot` (with `refusal: Option<String>`, partial tool calls always `Blocked`), `retry_after_raw` captured before drain, single `outcome.execution_eligibility`.
5. **Behavioral RED tests:**
   - `anthropic_and_responses_return_limit_exceeded_on_max_extension_events`: sends `max_extension_events + 1` custom events, asserts `Err(DecodeError::LimitExceeded { limit: "max_extension_events", .. })` (and exact limit succeeds).
   - `stream_and_complete_inline_error_preserve_partial_snapshot`: HTTP 200 inline error after text + reasoning + usage preserves `text`, `reasoning`, `usage`, `response_id`, `bytes_received`, and `execution_eligibility == Blocked` in both `stream()` and `complete()`.
   - `status_error_captures_retry_after_header_before_draining_body`: returns HTTP 429 with `Retry-After: 7` and slow body, asserts `GatewayError::Status { retry_after_raw: Some("7"), .. }`.
   - `completion_result_has_single_execution_eligibility_source`: asserts API exposes `outcome.execution_eligibility` only.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- gateway::tests::`
7. **Expected RED failure:** Silent extension drop; `InlineError` drops partial fields; `retry_after_raw` missing.
8. **Implementation steps:**
   - [ ] Write failing tests.
   - [ ] Verify RED.
   - [ ] Update `charge_extension`, both decoders, `error.rs`, `mod.rs`, `runner/emit.rs`, `runner/mod.rs`.
   - [ ] Run tests + clippy and verify GREEN (post-`4.5` isolated `GatewayClient` transport checkpoint per **G8**!).
9. **Expected GREEN behavior:** All 4 new tests + all existing Phase 2/3 gateway tests pass.
10. **Invariants:** `R6`, Correction `H`, bounded error-body reads preserved (`MAX_ERROR_BODY_TIMEOUT = 5s`).
11. **Spec review:** Check `R6`, `I4`, `I6`, `ER-I8`, `ER-I10`, `ER-M5`, `HR1-7`, `HR4-5`, `HR4-10`.
12. **Code-quality/safety review:** Verify `PartialStreamSnapshot` never retains unbounded data; `emit.rs` scrubs secrets before returning errors.
13. **Post-remediation re-review:** If decoder limit semantics change.
14. **Traceability:** `C6` (prereqs), `I4`, `I6`, `ER-I8`, `ER-I10`, `ER-M5`, `HR1-7`, `HR4-5`, `HR4-10`, `R6`.

---

## Slice 4.6 — Canonical Transcript & Native Multimodal Tool Results (`D4`, `D8`, `P8`, `I10`, `ER-I17`, `HR3R-H3`, `HR4-3`, `HR4-7`, `HR4-8`)

**Slice exit gates:** `cargo test -j 1 -p openagent-protocol`, `cargo test -j 1 -p openagent-runtime --lib -- gateway::transport::convert:: gateway::anthropic:: gateway::openai_responses:: gateway::gemini:: gateway::openai_chat:: session::freehand::transcript::validate::`.

### Task 4.6.1: `ContentBlock::Refusal(RefusalBlock)` & Additive `canonical_blocks` Precedence (`ER-I17`, `HR4-7`)

1. **Objective & scope:** Add `ContentBlock::Refusal(RefusalBlock)` to `openagent-protocol/src/messages/blocks.rs:558`, update **all 5** match sites explicitly (`conversation.rs:266-269`, `anthropic.rs`, `openai_chat.rs`, `openai_responses.rs`, `gemini.rs` — zero silent `_ => {}`!), add additive `canonical_blocks: Option<Vec<ContentBlock>>` persistence & reader precedence (`canonical_blocks` → legacy `output_blocks` incl. `Refusal` → flat fields accepting `is_error`/`isError`, never dropping empty `tool_call_id` or blanking oversized structured JSON).
2. **Files & symbols:**
   - Modify: `crates/openagent-protocol/src/messages/blocks.rs:558` (`RefusalBlock`, `ContentBlock::Refusal`), `conversation.rs:266-269`
   - Modify: `crates/openagent-runtime/src/gateway/{anthropic.rs, openai_chat.rs, openai_responses.rs, gemini.rs}`
   - Modify: `crates/openagent-runtime/src/gateway/transport/convert.rs` (reader precedence + `isError` + empty-id fix)
   - Test: `crates/openagent-protocol/src/messages/tests.rs` & `gateway/tests/`
3. **Prerequisites:** Task `4.5.2`.
4. **Existing → intended behavior:** No `Refusal` variant in `ContentBlock`; 4 provider compilers use `_ => {}` catch-alls that would silently drop `Refusal`; `convert.rs` ignores `isError`. Intended: explicit handling across all 5 match sites (emit wire refusal where supported or record `OmittedBlock` diagnostic), full `canonical_blocks` precedence, `Refusal` preserved across replay.
5. **Behavioral RED tests:**
   - `refusal_block_roundtrips_and_never_silently_dropped_by_any_api_compiler`: tests all 4 `ApiKind`s emit wire refusal or explicit `OmittedBlock` diagnostic.
   - `convert_precedence_prefers_canonical_then_output_then_flat_with_is_error`: verifies `isError: true` and `OutputBlock::Refusal` preserved.
6. **Exact test command:** `cargo test -j 1 -p openagent-protocol; cargo test -j 1 -p openagent-runtime --lib -- gateway::transport::convert::`
7. **Expected RED failure:** Missing `ContentBlock::Refusal`, `isError` dropped.
8. **Implementation steps:**
   - [ ] Write failing tests.
   - [ ] Verify RED.
   - [ ] Implement `RefusalBlock` + 5 match sites + `convert.rs` precedence fixes.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** Historical transcripts load cleanly; zero silent refusal drops.
10. **Invariants:** D8 stateless Responses & untouched `continuation.json`; `P1` provenance enforced on `canonical_blocks`.
11. **Spec review:** Check `ER-I17`, `HR4-7`, `I10`, `D8`.
12. **Code-quality/safety review:** Verify exhaustive matching (no `_ => {}` swallowing new variants).
13. **Post-remediation re-review:** If wire mapping changes.
14. **Traceability:** `I10`, `ER-I17`, `HR4-7`.

### Task 4.6.2: `ToolResultContent` Option A, Verified Wire Compilers, Reconciled Wire-Byte Caps & `P8` Unsupported Handling (`D4`, `P8`, `HR3R-H3`, `HR4-3`, `HR4-7`, `HR4-8`)

1. **Objective & scope:** Replace `ToolResultBlock.content: String` (`blocks.rs:412`) with `ToolResultContent::{Text(String), Blocks(Vec<ToolResultPart>)}` + custom strict `Deserialize` (rejects empty `Blocks([])`, dup-key errors, `as_text()` compat helper); wire native compilers for Anthropic (`tool_result.content`), Responses (`function_call_output.output`), and **Gemini 3+-gated** (`functionResponse.parts` keeping sibling `response` object); implement **`P8`** on OpenAI Chat (`ToolResultRepresentation::{Complete, PartialUnsupportedMedia}`, typed `CompileError::UnsupportedMultimodalToolResult` when `require_lossless_tool_results == true`, else retain `Text` parts + placeholder + diagnostic + user-visible `HarnessNotice`); enforce reconciled caps (`256 KiB` text/metadata only; `≤ 16` parts/result, `≤ 4` images/result, `≤ 1 MiB` decoded, **`≤ 6 MiB` aggregate base64 wire/turn**, MIME `image/{png,jpeg,webp,gif}`, zero remote URL fetch, depth `64`, no base64 telemetry leakage); add strict multimodal array & `source` validation to `transcript/validate.rs:17-38`.
2. **Files & symbols:**
   - Modify: `crates/openagent-protocol/src/messages/blocks.rs:412` (`ToolResultContent`, `ToolResultPart`, `as_text()`, `impl From<String>`)
   - Modify: `crates/openagent-runtime/src/gateway/{anthropic.rs, openai_responses.rs, gemini.rs, openai_chat.rs:95-100, transport/convert.rs, target.rs}` (`ToolResultRepresentation` on `CompiledProviderRequest` in `target.rs` to keep `gateway/mod.rs <= 800` — `HPA-8`, `HPD-5`!)
   - Modify: `crates/openagent-runtime/src/gateway/client/runner/mod.rs:584` (enforce `MAX_OUTBOUND_REQUEST_BYTES = 8 MiB` on `serde_json::to_vec(&req.compiled.body)` before `req.send()` — `HPD-5`!)
   - Modify: `crates/openagent-runtime/src/session/freehand/transcript/validate.rs:17-38`
   - Test: `crates/openagent-protocol/src/messages/tests.rs` & `gateway/tests/{anthropic_contract.rs:62,76, gemini_contract.rs:46, mod.rs:89, streaming.rs:552-561}` (`HPA-6`!) & `transcript/validate.rs`
3. **Prerequisites:** Task `4.6.1`.
4. **Existing → intended behavior:** Only string tool results exist; `convert.rs:16` 256 KiB ceiling blanks valid images; OpenAI Chat silently omits image payload. Intended: additive string-compatible `ToolResultContent`, verified wire formats, Gemini 3+ gating, `P8` explicit partial vs typed error, reconciled `6 MiB` base64 wire cap inside `8 MiB` decoder/body limits.
5. **Behavioral RED tests:**
   - `tool_result_content_strict_serde_accepts_legacy_string_and_rejects_empty_array`: verifies string round-trip, valid `[Text, Image]` round-trip, `[]` rejected, `image/svg+xml` rejected, remote URL rejected.
   - `multimodal_caps_allow_4x1mib_decoded_within_6mib_wire_and_reject_over_cap`: verifies 4 × 1 MiB decoded succeeds (text 256 KiB separate!) and 5th image or > 6 MiB base64 wire returns `LimitExceeded`.
   - `gemini_multimodal_tool_result_gated_to_gemini_3_plus_and_keeps_response`: Gemini 2.5 downgrades with `P8` diagnostic; Gemini 3 emits `functionResponse.parts` + sibling `response`.
   - `p8_openai_chat_mixed_tool_result_preserves_text_and_emits_partial_or_typed_error`: with `require_lossless_tool_results == true` → typed `CompileError::UnsupportedMultimodalToolResult`; with `false` → keeps all `Text` parts, emits `PartialUnsupportedMedia { omitted_images: 1, .. }`, diagnostic, and `HarnessNotice` (never silent success!).
   - `validate_transcript_rejects_invalid_multimodal_source_and_oversized_parts`.
6. **Exact test command:** `cargo test -j 1 -p openagent-protocol; cargo test -j 1 -p openagent-runtime --lib -- gateway:: multimodal p8_openai_chat transcript::validate::`
7. **Expected RED failure:** Missing `ToolResultContent`, 256 KiB blanks images, Gemini 2.5 emits `parts`, Chat silently succeeds.
8. **Implementation steps:**
   - [ ] Write failing tests.
   - [ ] Verify RED.
   - [ ] Implement `ToolResultContent` Option A + `as_text()` helper + update all Rust callers.
   - [ ] Implement verified compilers (incl. Gemini 3+ gate), `P8` `ToolResultRepresentation`, `256 KiB` text-only / `6 MiB` wire caps, `validate.rs` multimodal checks, and base64 telemetry scrubbing.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** All 5 new tests + all existing protocol/gateway tests pass.
10. **Invariants:** `D4`, `P8`, zero SSRF (no remote URL fetch), zero base64 in logs/crash reports, canonical history never mutated on outbound downgrade.
11. **Spec review:** Check `D4`, `P8`, `HR3R-H3`, `HR4-3`, `HR4-7`, `HR4-8`, `ER-M2`.
12. **Code-quality/safety review:** Check no `unwrap` in custom `Deserialize`; strict MIME & base64 validation before allocation.
13. **Post-remediation re-review:** Mandatory if wire schema changes.
14. **Traceability:** `I10`, `N6`, `ER-M2`, `HR3R-H3`, `HR4-3`, `HR4-7`, `HR4-8`, `D4`, `P8`.

### Task 4.6.3: Provider-Aware MCP JSON Schema Normalization & Pre-Approval Validation (`G2`, `GRA-1`, `GRA-5`, `GRA-7`)

1. **Objective & scope:** **Extend `gateway/schema.rs` (zero competing sanitizer!)** with exact pipeline (`GRA-1`): (1) check `MAX_SCHEMA_DEPTH = 32` (0-indexed `0..=32`, rejecting `33`), `MAX_SCHEMA_NODES = 512`, `MAX_SCHEMA_SERIALIZED_BYTES = 64 KiB` *during and after* expansion (`GRA-7`), reject remote `$ref`/cycles → (2) expand local `#/$defs/...` & `#/definitions/...` and strip resolved definition maps → (3) **then** invoke `translate_schema_for_gemini` / per-API rules across **ALL 4 adapters (`gemini.rs:268,271,333`, `anthropic.rs:402`, `openai_chat.rs:206`, `openai_responses.rs:207`)**; validate canonical (pre-alias) tool arguments against the **original supported schema** *before* approval and dispatch; explicitly reject `pattern` (**no `regex` crate!**), boolean schemas, `strict: true` rewrites, and unsupported keywords rather than weakening validation or adding a dep (`jsonschema` + `regex` gap documented!).
2. **Files & symbols:**
   - Modify: `crates/openagent-runtime/src/gateway/schema.rs` (`normalize_schema_for_api`, `validate_args_against_schema`, `MAX_SCHEMA_NODES = 512`, `MAX_SCHEMA_SERIALIZED_BYTES = 64 * 1024`)
   - Modify: `crates/openagent-runtime/src/gateway/{gemini.rs:268,271,333, anthropic.rs:402, openai_chat.rs:206, openai_responses.rs:207}` (`GRA-1`!)
   - Modify: `crates/openagent-runtime/src/session/freehand/turn/tool/batch.rs` & `ext_tools/mcp_call.rs` (call pre-approval `validate_args_against_schema`!)
   - Test: `crates/openagent-runtime/src/gateway/tests/schema_fixtures/` (4 `ApiKind` fixtures: GitHub/filesystem/SQL/search-style MCP schemas)
3. **Prerequisites:** Task `4.6.2`.
4. **Behavioral RED tests:**
   - `g2_schema_expands_local_defs_and_rejects_cycles_remote_refs_and_oversized_schemas`.
   - `g2_schema_never_silently_strips_unsupported_keywords_across_all_four_apikinds`.
   - `g2_pre_approval_validation_rejects_malformed_mcp_args_before_prompt_or_dispatch`.
   - `g2_alias_map_identity_preserved_across_normalization_and_dispatch`.
5. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- gateway::schema:: g2_`
6. **Expected RED failure:** `$ref`/`$defs` unexpanded; cycle/node/byte caps missing; malformed args reach approval prompt.
7. **Implementation steps:**
   - [ ] Add compile-safe stubs & write failing behavioral tests + 3rd-party MCP fixtures.
   - [ ] Verify RED.
   - [ ] Extend `gateway/schema.rs` (splitting helper submodule `gateway/schema/validate.rs` if `schema.rs` approaches 600 lines!).
   - [ ] Wire pre-approval `validate_args_against_schema` in `batch.rs` and `mcp_call.rs`.
   - [ ] Run tests + clippy and verify GREEN.
8. **Expected GREEN behavior:** All 4 tests + all existing `gateway/schema.rs` tests pass; zero new deps.
9. **Invariants:** `G2`; zero remote fetch; zero weakened constraints; Phase 8 carries authenticated 3rd-party MCP interop.
10. **Reviews & gates:** Spec + security review; verify `gateway/schema.rs <= 650` lines.
11. **Traceability:** `G2`.

### Task 4.6.4: Content-Addressed Artifact Store, Ownership Binding, Head/Tail Excerpts & Authorized `read_artifact` (`G1`, `G3`, `GRB-6`, `GRC-3`, `GRC-7`, `GRA-6`, `GRE-2..4`, Audit C)

1. **Objective & scope:** Create `session/freehand/artifacts.rs` implementing content-addressed storage (`<data_dir>/artifacts/<sha2[0..2]>/<sha2>`, existing `sha2`, temp → `sync_all` → atomic rename w/ `5|32|33` retry in `project/workspace_fs/ops.rs:146-149`, `cap-std`/`WorkspaceFs`, Unix `0o700`/`0o600` & Windows profile ACL, **zero extra DB migration!**), **per-`(session_id, agent_scope)` ownership index** binding `(workspace, session_id, agent_scope, sha256)` (`GRC-3` — strict 64 lowercase hex `artifact_id`, workspace from `TurnRunContext`, scrub `<data_dir>` from errors), bind `ArtifactStore` to `4.3.5`'s `ArtifactExists` trait seam (`GRE-2`!), enforce quotas (`4/16/64/256 MiB`), **Audit C** publication order (artifact+index → T4 → T5), ref-aware GC scanning **all 5 roots** (`freehand/*/transcript.json`, `subagents/*/transcript.json`, `.bak`, `pre-compact.*`, `quarantine.*` — `GRB-6`!), `16 KiB` head/tail excerpts, lossless-JSON bypass in `tool/tools/registry.rs` & `formatting.rs::cap_tool_result_content` (`GRA-6`!), and authorized `read_artifact { artifact_id, offset, max_bytes }` (`64 KiB`/read, checks `CancelToken` + `PolicyEpochGate`, rejects binary reads, G6 redaction hooked in `4.7.4` before enabling live emission — `GRC-7`, `GRE-3`!).
2. **Files & symbols:**
   - Create: `crates/openagent-runtime/src/session/freehand/artifacts.rs` (`ArtifactStore`, `ArtifactRef`, `OwnershipIndex`, `build_head_tail_excerpt`, `gc_unreferenced_artifacts`)
   - Modify: `crates/openagent-runtime/src/project/workspace_fs/ops.rs:146-149` (`5|32|33` rename retry — `GRB-6`!)
   - Modify: `crates/openagent-runtime/src/tool/tools/registry.rs`, `session/freehand/formatting.rs` (`cap_tool_result_content` lossless-JSON bypass — `GRA-6`!), `session/freehand/turn/tool/batch.rs` (register `read_artifact` `Safe` attempt; behind test/internal flag until `4.7.4` wires G6 redaction — `GRE-3`!)
   - Test: inline tests in `artifacts.rs` + `session/freehand/tests/`
3. **Prerequisites:** Tasks `4.3.5`, `4.6.3`.
4. **Behavioral RED tests (compile-safe no-op stubs first per Audit D — `GRE-4`!):**
   - `g3_artifact_store_dedups_verifies_sha256_enforces_quotas_and_rejects_traversal_and_symlinks`.
   - `g3_artifact_gc_never_deletes_artifact_referenced_by_any_scan_root_and_cleans_orphans`.
   - `audit_c_crash_between_artifact_publish_and_t4_leaves_safe_orphan_not_dangling_ref`.
   - `g1_large_cargo_output_produces_16k_head_tail_excerpt_and_authorized_read_artifact_retrieves_range`.
   - `g1_artifact_access_denied_for_wrong_session_agent_scope_or_binary_text_read` (`GRC-3`!).
   - `g1_structured_json_never_silently_truncated_into_invalid_json`.
   - `grc7_read_artifact_checks_cancel_and_policy_epoch_gate`.
5. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- session::freehand::artifacts:: g3_artifact audit_c_ g1_ grc7_`
6. **Expected RED failure:** Compile-safe stubs fail behavioral assertions (no dedup, GC deletes referenced file, wrong-session read allowed, structured JSON truncated).
7. **Implementation steps:**
   - [ ] Add compile-safe stubs & write failing behavioral tests.
   - [ ] Verify RED.
   - [ ] Implement `artifacts.rs` (`<= 500` lines), integrate Audit C publication order into `persistence.rs` / `batch.rs`, and wire `read_artifact` through existing authorization.
   - [ ] Run tests + clippy and verify GREEN.
8. **Expected GREEN behavior:** All 6 tests pass; D4 wire limits unchanged; zero extra SQLite migration.
9. **Invariants:** `G1`, `G3`, Audit C; zero absolute paths leaked to model.
10. **Reviews & gates:** Security + durability review (verify symlink/traversal rejection & ref-aware GC).
11. **Traceability:** `G1`, `G3`, Audit C.

---

## Slice 4.7 — `RecoveryCoordinator` & Shared Budgets (`R2`, `D2`, `P4`, `P6`)

**Slice exit gates:** `cargo test -j 1 -p openagent-runtime --lib -- gateway::recovery_types:: session::freehand::recovery::`, zero `revert_from_backup` callers on post-tool paths, deterministic `Clock`/`JitterSource` tests passing.

### Task 4.7.1: Strict Recovery Classifiers, Post-Tool Rollback Retirement & Pre-Scrub Logging (`R2`, `ER-I2..I4`, `M13`, `HR4-9`)

1. **Objective & scope:** Implement strict `is_context_overflow_error` and narrowed `is_reasoning_content_error` (rejecting bare `"invalid"`, `"reasoning_effort"`, `"reasoning budget"`, `"thinking"`, `"summary"`); make `try_emergency_compact` cancel-aware and preserve the active unanswered/just-committed tool batch; **fully retire** automatic post-tool `revert_from_backup` (even for `Safe` tools — returning typed `PostToolPayloadRejected { status, redacted_error, preserve_history: true }`); scrub errors with `redact_with_values` **before** `tracing::warn!` in `turn/stream/http.rs:151`.
2. **Files & symbols:**
   - Modify: `crates/openagent-runtime/src/session/freehand/compaction.rs:17-29` (`try_emergency_compact` `cancel: &CancelToken` + `preserve_active_batch`)
   - Modify: `crates/openagent-runtime/src/session/freehand/turn/stream/http.rs:151,195-281` (retire `revert_from_backup`, pre-scrub warn)
   - Create: `crates/openagent-runtime/src/session/freehand/recovery/mod.rs` (classifiers + `PostToolPayloadRejected` + `replay_unsafe_boundary_crossed`)
   - Test: `crates/openagent-runtime/src/session/freehand/tests/` & `recovery/` tests
3. **Prerequisites:** Task `4.6.2`.
4. **Existing → intended behavior:** `compaction.rs:17-29` matches `"reasoning_content"` unconditionally; `turn/stream/http.rs:237-281` calls `revert_from_backup` on post-tool 400/422; `:151` logs unredacted error text. Intended: exact strict classifiers, active-batch-preserving cancel-aware compaction, zero automatic post-tool rollback, pre-scrubbed logs.
5. **Behavioral RED tests:**
   - `reasoning_classifier_rejects_required_and_bare_invalid_and_thinking`: tests negative phrases (`"reasoning_content is required"`, `"invalid reasoning_content format"`, `"reasoning_effort"`, `"thinking"`) → `false`, positive (`"unknown field reasoning_content"`, `"invalid parameter reasoning_content"`) → `true`.
   - `context_overflow_classifier_rejects_max_tokens_errors`: tests `"max_tokens too large"` / `"output token limit"` → `false`; `"context_length_exceeded"` → `true`.
   - `post_tool_400_preserves_committed_tool_results_without_revert_from_backup`: commits a `Safe` tool result, simulates HTTP 400, asserts `transcript.json` still holds the committed result and returns `PostToolPayloadRejected { preserve_history: true }`.
   - `emergency_compact_respects_cancel_and_preserves_active_tool_batch`.
   - `http_warn_scrubs_secret_before_tracing_emit`: captures tracing output, asserts secret absent.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- session::freehand::recovery:: compaction`
7. **Expected RED failure:** Classifier false positives; `revert_from_backup` erases `Safe` tool result; secret appears in warn log.
8. **Implementation steps:**
   - [ ] Write failing tests.
   - [ ] Verify RED.
   - [ ] Implement strict classifiers, cancel-aware compaction preserving active batch, retire automatic post-tool `revert_from_backup` (retaining explicit user checkpoint restore untouched!), and pre-scrub `http.rs:151`.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** All 5 tests pass; zero automatic rollback path remains.
10. **Invariants:** `R2`, `P7` (compaction never overwrites committed active batch), secret hygiene.
11. **Spec review:** Check `R2`, `ER-I2`, `ER-I3`, `ER-I4`, `M13`, `HR4-9`.
12. **Code-quality/safety review:** Grep confirms zero automatic `revert_from_backup` callers in `turn/stream/`.
13. **Post-remediation re-review:** If classifier token sets change.
14. **Traceability:** `C3`, `M13`, `ER-I2`, `ER-I3`, `ER-I4`, `HR4-9`, `R2`.

### Task 4.7.2: `LogicalRequestPolicy`, `Retry-After` Minimum-Delay Parser & Deterministic Jitter (`P4`, `HR4-5`, `ER-M4`, `ER-N1`)

1. **Objective & scope:** Create `gateway/recovery_types.rs` defining `LogicalRequestPolicy` (`max_total_attempts = 4`, hard cap `6`, `SelfHostedGateway` default transport retries `0`, BYOK `≤ 2`, `max_retry_after = 30s`), `LogicalRequestBudget`, injectable `Clock` + `JitterSource` (prod: `ring::rand::SystemRandom`), overflow-safe integer + RFC 9110 IMF-fixdate `Retry-After` parser, and **`P4`** minimum-delay scheduling.
2. **Files & symbols:**
   - Create: `crates/openagent-runtime/src/gateway/recovery_types.rs` (`LogicalRequestPolicy`, `LogicalRequestBudget`, `Clock`, `JitterSource`, `RetryDelayDecision`, `parse_retry_after`, `compute_retry_delay`)
   - Test: inline `#[cfg(test)] mod tests` in `recovery_types.rs`
3. **Prerequisites:** Task `4.7.1`.
4. **Existing → intended behavior:** `router.rs:64-68` parses integer `u64` only, ignores HTTP-dates, and does not enforce minimum-delay semantics. Intended: server `Retry-After` is a strict **minimum** requested delay; if `d > 30s || d >= remaining_deadline`, decline retry (never clamp down and retry early!); overflow-safe math; past HTTP-dates → `Duration::ZERO`; unparseable/non-ASCII/RFC 850/asctime → `None`; injectable `Clock`/`JitterSource`.
5. **Behavioral RED tests:**
   - `p4_retry_after_is_minimum_delay_and_declines_over_cap`: (a) `Retry-After: 25` with `local_delay = 500ms` returns `Wait(25s)` (never `500ms`!); (b) `Retry-After: 60` with cap `30s` returns `DeclineRetry`; (c) `Retry-After: 20` with `remaining_deadline = 20s` (`d >= remaining_deadline` — `GRD-7`!) returns `DeclineRetry`.
   - `retry_after_parses_imf_fixdate_past_date_and_rejects_overflow_or_garbage`: checks valid IMF-fixdate, past date → `Duration::ZERO`, backwards `SystemTime` jump via `saturating_duration_since`, multiple conflicting `Retry-After` headers → `None`, `u64::MAX` / non-ASCII / RFC 850 → `None` (`HPD-3`).
   - `local_backoff_declines_when_delay_ge_remaining_deadline_and_clamps_to_cap` (`HPD-3`).
   - `logical_request_policy_rejects_max_total_attempts_above_six`.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- gateway::recovery_types::`
7. **Expected RED failure:** Missing `gateway::recovery_types`.
8. **Implementation steps:**
   - [ ] Write failing tests using deterministic `FakeClock` & `FixedJitter`.
   - [ ] Verify RED.
   - [ ] Implement `recovery_types.rs` with zero-dep UTC IMF-fixdate parser, overflow-safe `checked_add`/`saturating_mul`, `ring::rand::SystemRandom` default `JitterSource`, and `P4` `RetryDelayDecision::{Wait(Duration), DeclineRetry}`.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** All 4 tests pass deterministically with zero sleeps.
10. **Invariants:** `D2`, `P4`, hard cap `6` enforced at config validation time.
11. **Spec review:** Check `P4`, `HR4-5`, `ER-M4`, `ER-N1`.
12. **Code-quality/safety review:** Verify zero `unwrap` in date parser, exact RFC 9110 day/month/leap-year handling.
13. **Post-remediation re-review:** If date parser or decision logic changes.
14. **Traceability:** `C7`, `C11`, `ER-M4`, `ER-N1`, `HR4-5`, `D2`, `P4`.

### Task 4.7.3: `RecoveryCoordinator`, `RunRecoveryBudget`, `RunBudgetLedger` & `P6` `BudgetReservation` (`P4`, `P6`, `HR4-1`, `HR4-2`, `HR4-4`, `HR4-6`)

1. **Objective & scope:** Implement `recovery/budgets.rs` (`RunRecoveryBudget`, `RunBudgetLedger`, `DispatchPhase`, RAII `BudgetReservation`) and wire `RecoveryCoordinator` in `recovery/mod.rs` with: single `MessageStart`/`MessageEnd` envelope, Coordinator-level `overall_deadline`, `compile_checked` **before** incrementing budget counters, `SelfHostedGateway` transport stop decoupled from schema/compaction recovery, formal `replay_unsafe_boundary_crossed`, exclusion of `Timeout(Admission | Overall)` from same-target retries, and **`P6`** uncertainty preservation.
2. **Files & symbols:**
   - Create: `crates/openagent-runtime/src/session/freehand/recovery/budgets.rs`
   - Modify: `crates/openagent-runtime/src/session/freehand/recovery/mod.rs`
   - Test: inline tests in `recovery/budgets.rs` and `recovery/mod.rs`
3. **Prerequisites:** Task `4.7.2`.
4. **Existing → intended behavior:** No shared coordinator or reservation ledger; `subagent/runner.rs` updates budget post-run (allowing 4× overshoot). Intended: every outbound send (initial, transport retry, schema strip, compaction resend, fallback) counts in `LogicalRequestBudget` (`4`/cap `6`) and `RunRecoveryBudget.total_sends`; `PreDispatch` drop refunds 100%, `PostDispatch` drop moves tokens into `outstanding_uncertain_tokens`; single-target Bifrost executes schema/compaction recovery cleanly while keeping `0` transport retries; zero replay after `replay_unsafe_boundary_crossed`.
5. **Behavioral RED tests:**
   - `p6_budget_reservation_preserves_post_dispatch_uncertainty`: `PostDispatch` reservation (triggered strictly via pre-send callback in `send_inference_request` at `runner/mod.rs:579-620` — `HPD-4`!) dropped without reconcile moves tokens to `outstanding_uncertain_tokens` (overflow-safe `checked_add`/`saturating_add`; `max_session_tokens == 0` = unlimited!) and causes a subsequent concurrent subagent reservation past `max_session_tokens` to fail; `PreDispatch` drop refunds 100%; HTTP 400/422/404 calls `reconcile_observed(0)` explicitly.
   - `single_target_bifrost_runs_schema_and_compaction_recovery_despite_zero_transport_retries`: verifies 400 `stream_options` strips & resends once (attempt 2 of 4), while 503 hard-stops (0 transport retries).
   - `compile_error_does_not_burn_attempt_or_recovery_budget`.
   - `replay_unsafe_boundary_crossed_hard_stops_on_mid_stream_error_or_cancel`.
   - `overloaded_and_timeout_overall_skip_same_target_retry` (`HPD-6`!).
   - `run_recovery_budget_exhaustion_blocks_shared_main_and_subagent_sends` (`HPF-9`! Updated default `total_sends = 48` per `G5`!).
   - `coordinator_respects_retry_after_minimum_delay_end_to_end` (`HPF-9`!).
   - `g5_sse_keepalive_only_does_not_latch_unsafe_boundary_while_continuation_update_does` (`GRD-3`, `GRD-5`!).
   - `all_sends_including_fallback_and_compaction_count_against_global_cap`: asserts request stops at exact cap `4` (and rejects `> 6`).
   - `budget_reservation_reconcile_partial_uses_max_observed_and_floor`.
   - *(10-row `G5` mapping in `recovery/mod.rs`: (1) `CompileError`/`PreWriteConnect`, (2) `Timeout(FirstByte|Idle)|5xx`, (3) `400/422` vs `401/403/404/410` vs `429`, (4) `KeepaliveOnly`, (5) `UnsafeBoundaryHardStop`, (6) `BlockedIncompleteTools`, (7) `Succeeded`, (8) `DisconnectPartial`, (9) `CancelledPre|PostDispatch`, (10) `OutcomeUnknown`.)*
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- session::freehand::recovery::`
7. **Expected RED failure:** Missing `BudgetReservation`/`RecoveryCoordinator`.
8. **Implementation steps:**
   - [ ] Write failing tests.
   - [ ] Verify RED.
   - [ ] Implement `budgets.rs` (`RunRecoveryBudget`, `RunBudgetLedger`, `BudgetReservation` with `mark_dispatched`/`reconcile_observed`/`reconcile_partial`/`reconcile_estimated`/`Drop`).
   - [ ] Implement `RecoveryCoordinator` state machine matching Spec §6 verbatim.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** All 10 tests pass deterministically (`GRD-8`).
10. **Invariants:** `D2`, `P4`, `P6`, zero Phase 5 billing schema changes, zero admission permit held across backoff/compaction/tools.
11. **Spec review:** Check `HR4-1`, `HR4-2`, `HR4-4`, `HR4-6`, `ER-I5`, `ER-I6`, `ER-N2`, `P4`, `P6`.
12. **Code-quality/safety review:** Verify `recovery/mod.rs` and `budgets.rs` each `<= 500` lines; zero sleep calls bypassing `CancelToken::cancelled()`.
13. **Post-remediation re-review:** If state machine transitions change.
14. **Traceability:** `C3`, `C7`, `C11`, `N4`, `ER-I5`, `ER-I6`, `ER-N2`, `HR4-1`, `HR4-2`, `HR4-4`, `HR4-6`, `P4`, `P6`, `G5`.

### Task 4.7.4: Proactive Context Compaction (Projected View), 6-Layer Secret Protection (All 11 Sites) & Structured Tracing (`G1`, `G6`, `GRA-2..4`, `GRA-6`, `GRC-1`, `GRC-2`, `GRC-4`, `GRC-5`, `GRC-8`, `GRE-3`, `GRE-7`)

1. **Objective & scope:** Separate durable `transcript.json` from a **model-facing compacted projection** (proactive/reactive compaction **never** overwrites `transcript.json` — `GRA-2`!); update `session/context/{compact.rs, metrics.rs}` (exclude raw base64 images from `chars.div_ceil(4)` and subtract output/schema/image/reasoning overhead — `GRA-4`!; `cancel: &CancelToken`, `protected_tail_start`, signed-reasoning/`opaque_blocks`/`outcome`+`attempt_id` guard, ID-less calls — `GRA-3`!); add `proactive_compact_ratio = 0.82` (`0.50..=0.95`) + thread `&mut RunRecoveryBudget` (`compactions = 3` — `GRA-6`!); wire **ALL 11 G6 redaction call sites** through one shared `redaction_registry`-backed helper adding PEM/AWS `AKIA`/JWT patterns (`MIN_EXACT_SCRUB_LEN = 6` documented — `GRC-1`, `GRC-8`!) and exact non-retryable `BlockOutbound { reason }` rules (`GRC-2`!); retrofit **`artifacts.rs` & `persistence.rs`** (`GRE-3`!, un-gating live artifact emission!); add typed `TraceEvent` helper emitted from `unified.rs`, `gateway/client/runner/`, `turn/tool/`, `attempt.rs`, `mcp/pool.rs` with 14d age prune + `64 MiB` disk cap / `16 MiB` `MAX_DIAGNOSTICS_LOG_TOTAL_BYTES` export cap + Unix `0700`/`0600` & Windows profile ACL (`GRC-4`, `GRC-5`!).
2. **Files & symbols:**
   - Modify: `crates/openagent-runtime/src/session/context/{compact.rs, metrics.rs}`, `session/freehand/compaction.rs` (`build_compacted_projection`, `proactive_compact_ratio = 0.82`)
   - Modify: `crates/openagent-runtime/src/config/secrets/{mod.rs:39-61, redact.rs}` (PEM/AWS/JWT, `SecretProtectionOutcome::{Scrubbed, BlockOutbound}`)
   - Modify: ALL 11 G6 call sites (`GRC-1`, `GRE-3`): `turn/tool/bash.rs:189` (`Ok`), `subagent/bash.rs:112` (`Ok`), `ext_tools/mcp_call.rs:351,369`, `ext_tools/skill_call.rs:51-85`, `config/agent/hooks.rs:97-105`, `turn/tool/extensions.rs:66,256`, `session/freehand/{artifacts.rs, persistence.rs, compaction.rs}`, `turn/stream/http.rs:151`, `gateway/client/runner/`
   - Modify: `crates/openagent-runtime/src/config/telemetry/logging.rs:178-247` (`TraceEvent`, 14d / `64 MiB` pruning, ACL/mode)
   - Test: `config/telemetry/tests.rs`, `config/secrets/tests.rs`, `session/context/tests.rs`, `session/freehand/tests/`
3. **Prerequisites:** Tasks `4.6.4`, `4.7.3`.
4. **Behavioral RED tests (unit-level compiler/formatter helpers here; full E2E re-asserted in `4.12.1` — `GRE-7`!):**
   - `g1_proactive_compaction_triggers_at_82_percent_leaves_transcript_untouched_and_preserves_signed_reasoning`: verifies base64 image exclusion (`GRA-4`), overhead subtraction, durable `transcript.json` **byte-identical** after proactive compaction (`GRA-2`), signed reasoning & >4-msg active batch preserved (`GRA-3`), stops on `CancelToken`.
   - `g6_secret_canary_absent_from_compiler_output_artifacts_logs_and_errors`: tests PEM/AWS/JWT + registered secret canaries across all 11 helpers (`bash Ok`, `mcp`, `skill`, `hook`, `subagent`, `artifact`, `read_artifact`, `compaction`, `http warn`, `outbound compiler`, `log`).
   - `g6_block_outbound_stops_non_retryably_with_harness_notice_without_mutating_crypto_blocks` (`GRC-2`).
   - `g6_structured_trace_emits_12_fields_without_raw_prompt_or_base64_and_prunes_14d_64mib`.
5. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- config::telemetry:: config::secrets:: g1_proactive g6_`
6. **Expected RED failure:** No proactive 82% threshold; canary leaks into artifact/log/compaction; missing structured correlation fields.
7. **Implementation steps:**
   - [ ] Add compile-safe stubs & write failing behavioral tests.
   - [ ] Verify RED.
   - [ ] Implement proactive compaction, 6-layer redaction outcome + `HarnessNotice` block, and structured tracing/retention.
   - [ ] Run tests + clippy and verify GREEN (post-`4.7` foundation checkpoint: context, recovery, budgets, artifacts, and secret protection verified per **G8**!).
8. **Expected GREEN behavior:** All 4 tests + existing telemetry redaction canary tests pass.
9. **Invariants:** `G1`, `G6`; never claim arbitrary secret detection is complete; preserve original user files; Phase 8 carries full certification.
10. **Reviews & gates:** Security/privacy review verifying zero raw prompts/secrets/base64 in default logs.
11. **Traceability:** `G1`, `G6`.

---

## Slice 4.8 — Main-Agent Migration onto `Unified` Mode (`R5`, `C6`, `M8`, `M14`)

*(**Audit E:** Runs **before** Slice `4.9` sequentially — NOT in parallel — and includes explicit opt-in vertical integration checkpoints **V1–V5** per `G8`!)*

**Slice exit gates:** `cargo test -j 1 -p openagent-runtime --lib -- session::freehand::tests::`, `#[allow(dead_code)]` removed from `gateway/mod.rs:11`, `ExecutionMode::Legacy` remains default, vertical checkpoints **V1–V5** passing (`V1` plain stream/non-stream; `V2` single harmless tool w/ T0–T5; `V3` multi-tool, approval, deny, revoke; `V4` cancel pre-dispatch, mid-stream, mid-tool; `V5` multi-turn canonical replay, proactive compaction, `read_artifact`)!

### Task 4.8.1: `AgentEvent::Refusal`, Edge-Triggered `StateChange` & `Unified` Main-Agent Turn Execution (`HPA-3`, `HPF-2`, `HPF-10`)

1. **Objective & scope:** Add `AgentEvent::Refusal` to **`crates/openagent-runtime/src/config/agent/mod.rs:48`** (NOT `openagent-protocol/src/stream.rs` — fixes `HPA-3`/`HPF-2`!) and handle it exhaustively in `apps/desktop/src/app/events.rs:21`; create **`crates/openagent-runtime/src/session/freehand/turn/stream/unified.rs`** (`HPF-10` — definite file, keeping `turn/mod.rs <= 500` lines!) branching on snapshotted `execution_mode`: `Legacy` keeps existing hardened path (`4.2–4.4` mandatory invariants enforced; `I15` blocking reader-thread leak waived on `Legacy`-only until Phase 6 per `R5`!), `Unified` executes model calls through `gateway_handle` (`GatewayClient::stream` + `RecoveryCoordinator` + `TargetSpec` + `P1` provenance + `P8` `HarnessNotice` + `turn_timeout_secs → overall_deadline` + `IncrementalToolCommitter` T0–T5 + `PartialStreamSnapshot` persistence + `ToolExecutionEligibility` gate + edge-triggered `StateChange`); remove `#[allow(dead_code)]` at `gateway/mod.rs:11`.
2. **Files & symbols:**
   - Create: `crates/openagent-runtime/src/session/freehand/turn/stream/unified.rs`
   - Modify: `crates/openagent-runtime/src/config/agent/mod.rs:48` (`AgentEvent::Refusal`), `apps/desktop/src/app/events.rs:21` (exhaustive match)
   - Modify: `crates/openagent-runtime/src/session/freehand/turn/mod.rs` (branch on `execution_mode`, wire `Unified` loop)
   - Modify: `crates/openagent-runtime/src/gateway/mod.rs:11` (delete `#[allow(dead_code)]`)
   - Test: `crates/openagent-runtime/src/session/freehand/tests/`
3. **Prerequisites:** Task `4.7.4` (includes `4.6.4` artifact store & `4.7.3` `RecoveryCoordinator` — `GRD-1`, `GRE-1`!).
4. **Existing → intended behavior:** Main-agent runs Stack A/B blocking HTTP; `gateway::client` has zero production callers (`#[allow(dead_code)]`). Intended: `Unified` executes real production turns via `GatewayClient` + `RecoveryCoordinator` preserving all existing tools, permissions, transcripts, and `Legacy` rollback option (never switching mid-run).
5. **Behavioral RED tests (1:1 `V1–V5` checkpoint mapping — `GRD-2`!):**
   - **`V1`:** `unified_main_turn_v1_plain_streaming_and_non_streaming_without_tools`.
   - **`V2`:** `unified_main_turn_v2_single_harmless_tool_t0_through_t5`.
   - **`V3`:** `unified_main_turn_v3_multi_tool_approval_deny_and_revoke`.
   - **`V4`:** `unified_main_turn_v4_cancel_pre_dispatch_mid_stream_and_mid_tool`.
   - **`V5`:** `unified_main_turn_v5_multi_turn_canonical_replay_proactive_compaction_and_read_artifact`.
   - Plus: `unified_main_turn_executes_streaming_tool_loop_all_four_apikinds`, `unified_main_turn_emits_refusal_event_and_blocks_tools`, `unified_main_turn_persists_partial_output_on_mid_stream_cancel`, `unified_main_turn_never_switches_to_legacy_mid_run`, `unified_main_turn_missing_handle_fails_closed`.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- session::freehand::tests:: unified_main_turn`
7. **Expected RED failure:** `Unified` unimplemented / falls through to `Legacy`; `AgentEvent::Refusal` missing.
8. **Implementation steps:**
   - [ ] Write failing tests.
   - [ ] Verify RED.
   - [ ] Add `AgentEvent::Refusal` in `crates/openagent-runtime/src/config/agent/mod.rs:48` and handle exhaustively in `apps/desktop/src/app/events.rs:21`.
   - [ ] Create `crates/openagent-runtime/src/session/freehand/turn/stream/unified.rs` and wire `Unified` branch in `turn/mod.rs`.
   - [ ] Remove `#[allow(dead_code)]` at `gateway/mod.rs:11`.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** All 5 new tests + all 111 existing `session::freehand::tests::` pass with `Legacy` still default.
10. **Invariants:** Zero mid-run mode switch; `Unified` with `None` handle fails closed; `P1`–`P8` preserved end-to-end.
11. **Spec review:** Check `R5`, `C6`, `M8`, `M14`, `N2` (`mod.rs:11`).
12. **Code-quality/safety review:** Verify `turn/mod.rs` doesn't exceed 800 lines; `gateway/mod.rs:11` clean under `-D warnings`.
13. **Post-remediation re-review:** If `turn/mod.rs` orchestration logic changes.
14. **Traceability:** `C6`, `M8`, `M14`, `N2`, `R5`.

---

## Slice 4.9 — Subagent Migration onto `Unified` Mode (`D3`, `C8`, `I16`, `I17`, `ER-I1`, `HR1-10`, `HR2-2`)

*(**Audit E:** Runs **sequentially after Slice 4.8** — NOT in parallel — because both share `HarnessNotice`, `read_artifact`, `SqliteWriter`, and G6 redaction integration hooks!)*

**Slice exit gates:** `cargo test -j 1 -p openagent-runtime --lib -- session::freehand::subagent:: session::freehand::tests::`, zero admission permits held during `bash` or child waves, zero swallowed errors in `wave.rs` or `runner.rs`, vertical checkpoints **V6–V8** passing!

### Task 4.9.1: Shared `GatewayClient::complete()` + `RecoveryCoordinator`, Hook-Free Revocation Abort, `wave.rs` Panic/Cancel & Billing Hygiene

1. **Objective & scope:** Migrate `subagent/runner.rs` (in `Unified` mode) onto shared `GatewayClient::complete()` + `RecoveryCoordinator` + `RunBudgetLedger` (`BudgetReservation`) across all 4 `ApiKind`s; preserve `D3` (hook-free, `bash`-only, 3-layer recursion guard, isolated 2-message transcript, fail-closed `Ask` passing `Some(tool_call_id)` fixing `ER-M1`); add immediate `SubagentBashOutcome::PolicyRevoked` abort; fix **both `wave.rs:65` AND `wave.rs:170` (`HPB-7`!)** (`filter_map(|h| h.join().ok())`) so panicked workers (both read-only and git-write!) retain pre-allocated `sub_id` (`wave.rs:46`) and emit failed `SubagentUpdate`; check `cancel` + `PolicyEpochGate` between chunks and immediately before `create_dir_all`/`add_worktree` (`wave.rs:80,107` — `HPC-3`!); enforce `max_tool_result_chars` in `subagent/bash.rs`; scrub `parent.api_key` + `extensions.secret_snapshot` on `Ok` & `Err`; fix `policy_run_id`, `attempt`, `ER-I1` (empty usage → `UsageSource::Estimated`), `self.estimated |= child.estimated`, and `ModelPricingMeta` reuse (no Phase 5 schema change!).
2. **Files & symbols:**
   - Modify: `crates/openagent-runtime/src/session/freehand/subagent/{runner, request, wave, bash}.rs`
   - Modify: `crates/openagent-runtime/src/session/freehand/usage.rs` (`self.estimated |= child.estimated`)
   - Test: `crates/openagent-runtime/src/session/freehand/tests/` (`subagents_and_streams.rs`, `transcript_and_subagents.rs`)
3. **Prerequisites:** Task `4.8.1` (sequential per **Audit E** — `GRD-1`, `GRE-1`!).
4. **Existing → intended behavior:** Subagents hardcode blocking `/chat/completions`, pass `attempt: 0`, ignore `PolicyRevoked` mid-turn, drop panicked worker `sub_id` silently in `wave.rs:65,170`, mark empty `usage: {}` as `UsageSource::Provider`, and check `shared_budget` only post-run. Intended: shared `GatewayClient::complete()` + `RecoveryCoordinator` + `BudgetReservation`, immediate `PolicyRevoked` abort, stable panic `SubagentId`, honest `Estimated` usage attribution, zero permits held during `bash`/wave waits.
5. **Behavioral RED tests (1:1 `V6–V8` checkpoint mapping — `GRD-2`!):**
   - **`V6`:** `unified_subagent_v6_single_completes_across_all_four_apikinds_with_isolated_context`.
   - **`V7`:** `unified_subagent_v7_parallel_wave_shares_budget_ledger_and_isolates_artifacts`.
   - **`V8`:** `unified_subagent_v8_child_cancel_mid_tool_panic_outcome_unknown_and_reconciliation`.
   - `subagent_policy_revocation_aborts_immediately_without_next_model_turn`: revokes policy during `bash`, asserts model call count == 1.
   - `wave_worker_panic_preserves_sub_id_and_emits_failed_update`: injects panic in child worker, asserts `SubagentUpdate` carries original `sub_id` with failed status.
   - `wave_checks_cancel_and_revocation_before_worktree_creation`: asserts no `wt_base` directory created after cancel/revoke.
   - `subagent_empty_usage_object_records_estimated_not_provider_and_propagates_flag`.
   - `subagent_concurrent_wave_shares_budget_ledger_without_overspend`: 4 concurrent children under tight `max_session_tokens` via barrier; asserts combined usage/reservations never exceed cap and zero LLM permit held during `bash`.
   - `subagent_ask_passes_tool_call_id_and_scrubs_secrets_on_ok_and_err`.
   - *(V6–V8 checkpoint coverage: `V6` single subagent, `V7` parallel subagents w/ shared budgets & isolated artifacts, `V8` child cancel, panic, `OutcomeUnknown`, reconciliation!)*
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- session::freehand::tests:: subagent`
7. **Expected RED failure:** Missing `Unified` path, `sub_id` dropped on panic, empty usage marked `Provider`, `PolicyRevoked` continues loop.
8. **Implementation steps:**
   - [ ] Write failing tests.
   - [ ] Verify RED.
   - [ ] Update `subagent/{runner, request, wave, bash}.rs` and `usage.rs`.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** All 7 tests + existing subagent tests pass.
10. **Invariants:** `D3`, `P2`, `P5`, `P6`; zero hook inheritance; zero permits held during tools or child waits.
11. **Spec review:** Check `C8`, `I16`, `I17`, `N5`, `ER-I1`, `ER-M1`, `ER-M4`, `HR1-10`, `HR2-2`.
12. **Code-quality/safety review:** Verify `subagent/runner.rs` `<= 700` lines; zero swallowed `atomic_write_json`.
13. **Post-remediation re-review:** If wave cancel/sink logic changes.
14. **Traceability:** `C8`, `I16`, `I17`, `N5`, `ER-I1`, `ER-M1`, `ER-M4`, `HR1-10`, `HR2-2`, `D3`.

---

## Slice 4.10 — Bounded GPUI Event Bridge & Lifecycle Fencing (`D5`, `C9`, `C10`, `ER-C7`, `ER-C8`, `ER-I19`, `HR5-2`, `HR5-3`, `HR5-7`)

**Slice exit gates:** `cargo test -j 1 -p openagent-runtime --lib -- session::freehand::bridge::`, `cargo test -j 1 -p openagent-desktop --lib`, `scripts/guardrails/file-size.mjs` reports **zero** warnings on `streaming_presentation.rs` (`<= 800` lines), vertical checkpoint **V9** part 1 (bounded GPUI delivery, approval identity, stale-event fencing) passing!

### Task 4.10.1: `RunEventBridge` (Bounded Count + Bytes + Aggregate Cap + Dedicated Approval & Terminal Slots)

1. **Objective & scope:** Create `session/freehand/bridge.rs` with single FIFO `VecDeque<BridgeItem>`, tail-only coalescing for adjacent same-`(message_id, kind)` deltas (`<= 64 KiB`), `MAX_CONTROL_ITEMS = 128`, `MAX_BRIDGE_BYTES = 4 MiB`/run, `AGGREGATE_UI_BRIDGE_BYTES = 16 MiB` app-wide (`UTF-8 len` + bounded record cap), display-only `ToolUpdate` truncation (keeping `transcript.json` lossless), `preview_truncated` reconciled on `MessageEnd`, **dedicated `approval: Option<PermissionNeeded>` slot** bypassing `ControlQueue`, and **dedicated `terminal: Option<TerminalEvent>` once-slot** drained strictly after `timeline`. Drop `CompositeEventTicket` immediately upon receipt in worker thread.
2. **Files & symbols:**
   - Create: `crates/openagent-runtime/src/session/freehand/bridge.rs` (`RunEnvelope`, `BridgeItem`, `ControlEvent`, `TerminalEvent`, `RunEventBridge`, `AggregateBridgeBudget`)
   - Modify: `crates/openagent-runtime/src/lib.rs` (export narrow bridge types needed by `apps/desktop`)
   - Test: inline tests in `bridge.rs`
3. **Prerequisites:** Task `4.9.1`.
4. **Existing → intended behavior:** `app/turn.rs:345-346` uses unbounded `mpsc::channel`. Intended: count + byte + aggregate-bounded FIFO with guaranteed approval/terminal delivery and zero reordering of tool updates vs text.
5. **Behavioral RED tests:**
   - `bridge_coalesces_adjacent_deltas_without_reordering_tool_updates`: pushes `Text("a")`, `Text("b")`, `ToolUpdate`, `Text("c")`; asserts drained order is `[Delta("ab"), Control(ToolUpdate), Delta("c")]`.
   - `bridge_enforces_4mib_run_and_16mib_aggregate_caps_and_sets_preview_truncated`: floods deltas + oversized `ToolUpdate`, asserts cap never exceeded, `preview_truncated == true`, `MessageEnd` signals reconcile.
   - `approval_slot_and_once_terminal_bypass_full_control_queue`: fills all 128 control slots, asserts `PermissionNeeded` and `TerminalEvent` deliver immediately and exactly once (second terminal rejected/ignored).
   - `bridge_close_unblocks_waiting_worker_without_deadlock`: fills queue, blocks producer on `Condvar`, sets `closed = true`, asserts producer returns `< 500ms`.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- session::freehand::bridge::`
7. **Expected RED failure:** Missing `session::freehand::bridge`.
8. **Implementation steps:**
   - [ ] Write failing tests.
   - [ ] Verify RED.
   - [ ] Implement `bridge.rs` (`<= 450` lines) and narrow re-exports in `lib.rs`.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** All 4 tests pass cleanly; zero unbounded allocations.
10. **Invariants:** Correction `G`, never drop permission/tool/durable/terminal events; honest note documenting permit hold during stalled/minimized UI until cancel/stall timeout (`HR5-7`).
11. **Spec review:** Check `C9`, `C10`, `HR5-3`, `HR5-7`.
12. **Code-quality/safety review:** Verify lock scope (`RunEventBridge` never held while calling UI callbacks).
13. **Post-remediation re-review:** If queue overflow policy changes.
14. **Traceability:** `C9`, `C10`, `HR5-3`, `HR5-7`.

### Task 4.10.2: Desktop `RunEnvelope` + `run_id` Fencing, `ER-C7`/`ER-C8`, `catch_unwind` Worker, UI-Thread I/O Removal & `streaming_presentation.rs` Trim (`D5`, `ER-C7`, `ER-C8`, `ER-I19`, `HR5-2`, `HR5-3`, `M15`)

1. **Objective & scope:** Wire `RunEventBridge` + `PendingApprovalSlot` into `apps/desktop/src/app/{turn, events, sessions, checkpoints, mod, settings_wiring}.rs`; fence `Finished` `allow_rules`/`bump_policy_generation` by **both `env.run_id == active_run.run_id` and `env.policy_generation == live_gen`** + `!cancelled` + session exists (`HR5-2`); **always finalize `Interrupted` + `sess.last_state` + lingering tools on `stop_streaming` or matching-`run_id` `Finished` even when `cancelled == true` (`HPE-6`!)**; **reuse `Session::applied_run_ids` (`MAX_APPLIED_RUN_IDS = 200`, `openagent-protocol/src/models/usage.rs:9`) instead of a duplicate `BoundedSet(1,024)` (`HPE-7`!)**; scope `HookExecuted` by `(session_id, run_id)`; handle `bridge.closed` without `TerminalEvent` defensively; wrap turn worker in `std::panic::catch_unwind`; enforce `pending-delete`/`pending-restore` across `send_prompt`, **`compact_active_context` (`checkpoints.rs:199-296`), `create_new_session`, `toggle_archive_session`, and `select_session` (`sessions.rs:16-54,87-118,280-308` — `HPE-8`!)** and refuse delete/restore on `worker_done` timeout (`HR5-3`); move `AGENTS.md`/transcript size/`tool_schemas`/`write_lease_owner`/`turn.rs:37-65,320`/`workspace.rs:25,34`/`checkpoints.rs:199-296` sync I/O off UI thread; run `MessageEnd` `preview_truncated` reconcile off UI thread (`HPE-9`!); specify `StoreWriter` sync-return/rollback contract for `checkpoints.rs:170` & `settings_wiring.rs:171` (`HPE-8`!); release `AggregateBridgeBudget` on `drain()`/`Drop` (`HPE-9`!); trim `features/chat/src/chat_view/streaming_presentation.rs` ≥1 line (`M15`, no visual redesign!).
   - *(New tests added: `hook_executed_scoped_to_session_and_run_in_desktop`, `applied_run_ids_reuses_max_200_and_documents_eviction`, `stop_streaming_finalizes_interrupted_and_lingering_tools`, `session_actions_blocked_during_pending_delete_or_restore`!)*
2. **Files & symbols:**
   - Modify: `apps/desktop/src/app/{mod, turn, events, sessions, checkpoints}.rs`
   - Modify: `features/chat/src/chat_view/streaming_presentation.rs` (trim ≥1 line; zero visual change)
   - Test: `apps/desktop/src/app/tests.rs` (full `OpenAgentShell` tests expanded in `4.12`)
3. **Prerequisites:** Task `4.10.1`.
4. **Existing → intended behavior:** Unbounded channel; `Finished` mutates `allow_rules` before fencing (`events.rs:225-235`); `HookExecuted` leaks globally; `delete_session`/`restore_checkpoint` race live workers; UI thread reads disk/git every 16ms; `streaming_presentation.rs` is 800/801 lines. Intended: full fencing, `catch_unwind` terminal guarantee, safe `pending-delete`/`pending-restore`, background I/O, zero `file-size.mjs` warning.
5. **Behavioral RED tests:**
   - `stale_run_a_finished_cannot_mutate_allow_rules_or_cancel_run_b`: cancels Run A, starts Run B (same `policy_generation`), delivers Run A `Finished { new_permanent_rules }`; asserts `allow_rules` unchanged, Run B still running, `policy_generation` unchanged.
   - `applied_run_ids_applies_usage_exactly_once_for_duplicate_run_id`.
   - `delete_and_restore_reject_send_prompt_and_refuse_on_worker_timeout`.
   - `disconnect_without_terminal_sets_error_and_finalizes_lingering_tools`.
   - `worker_panic_delivers_single_terminal_failed_event`.
6. **Exact test command:** `cargo test -j 1 -p openagent-desktop --lib; node scripts/guardrails/file-size.mjs`
7. **Expected RED failure:** Run A mutates `allow_rules` / cancels Run B; `send_prompt` allowed during delete; `streaming_presentation.rs` warns `> 800`.
8. **Implementation steps:**
   - [ ] Write failing tests (runtime-side worker panic test + desktop event/session tests).
   - [ ] Verify RED.
   - [ ] Implement `RunEventBridge` pump, `RunEnvelope` + `run_id` fencing, `applied_run_ids`, `HookExecuted` scoping, `pending-delete`/`pending-restore` + timeout refusal, disconnect fallback, `catch_unwind`, `ViewCaches`, debounced git status, `StoreWriter`, and ≥1-line trim in `streaming_presentation.rs`.
   - [ ] Run tests + `file-size.mjs` + clippy and verify GREEN.
9. **Expected GREEN behavior:** Zero warnings in `file-size.mjs`; single-active-turn composer UX preserved (`D5`).
10. **Invariants:** `D5`, `P3`, `ER-C7`, `ER-C8`, `ER-I19`, `HR5-2`, `HR5-3`, `HR5-7`.
11. **Spec review:** Check no visual redesign or parallel-session UI introduced.
12. **Code-quality/safety review:** Verify zero blocking disk/SQLite/git I/O remains on GPUI thread during 16ms tick.
13. **Post-remediation re-review:** If `OpenAgentShell` lock ordering changes.
14. **Traceability:** `C9`, `C10`, `I2` (UI slot), `M15`, `ER-C7`, `ER-C8`, `ER-I19`, `HR5-2`, `HR5-3`, `HR5-7`, `D5`.

---

## Slice 4.11 — Discovery, D7 Health & Ordered Shutdown (`D7`, `I12`, `I13`, `I15`, `M11`, `HR1-4`, `HR1-5`, `HR1-10`)

**Slice exit gates:** `cargo test -j 1 -p openagent-runtime --lib -- gateway::discovery:: gateway::managed:: gateway::handle::`, `cargo test -j 1 -p openagent-desktop --lib`, ordered shutdown tested with slow/timed-out worker, vertical checkpoint **V9** complete (discovery, D7 health, ordered shutdown)!

### Task 4.11.1: D7 `liveness_endpoint` / `readiness_endpoint`, `probe_*`, `discover_models`, Bounded `managed.rs` & Ordered Shutdown

1. **Objective & scope:** Split `discovery::health_endpoint` (`discovery.rs:40-54,84`) into `liveness_endpoint` (`SelfHostedGateway` `{root}/health`, `ManagedBackend` `{origin}/healthz`, `Credential::None`, `16 KiB` cap) and `readiness_endpoint` (`ManagedBackend` `{origin}/v1/health`, optional Bearer — rejected on `SelfHostedGateway`); wire `probe_provider_liveness`, `probe_provider_readiness`, and `discover_models` (`Option<BearerToken>` for keyless Ollama/LM Studio!) in `gateway/handle.rs`; replace unbounded `response.json()` at `managed.rs:161,266` with `read_bounded_managed_bytes(resp, 64 * 1024)`; stop `discovery.rs:304-320` overwriting 7 capability flags to `false` when `supported_parameters` omits OpenRouter names; thread `provider_id`/`provider_name`/`provider_discovery` span; align discovery body cap to `min(4 MiB, max_complete_body_bytes)`; wire GPUI quit hook with exact 8-step ordered shutdown (Spec §4, gating `StoreWriter` teardown on timed-out workers and keeping `Arc<Mutex<SqliteStore>>` alive if a worker exceeds 2s!).
2. **Files & symbols:**
   - Modify: `crates/openagent-runtime/src/gateway/{handle, discovery, managed}.rs` (explicitly route `managed.rs:248` through `probe_provider_readiness` or harden origin/redirect checks — `HPD-8`!)
   - Modify: `crates/openagent-runtime/src/gateway/client/request.rs:169-181` (add `provider_id`/`provider_name` — `HPD-8`!)
   - Modify: `crates/openagent-runtime/src/gateway/client/runner/mod.rs:147-151,212,228-236` (extract discovery helper so `runner/mod.rs` stays `<= 800` lines — `HPA-8`!)
   - Modify: `crates/openagent-runtime/src/lib.rs` (export `probe_provider_liveness`, `probe_provider_readiness`, `discover_models`, `ProbeStatus`, request structs)
   - Modify: `apps/desktop/src/lib.rs` (register `on_app_quit` — `HPE-8`!), `apps/desktop/src/app/{mod, header:304, providers, startup}.rs` (close-window path + track `CancelHandle` on `sync_managed_catalog` at `providers.rs:171-180` — `HPE-5`! + 8-step ordered shutdown; document `I15` blocking reader-thread leak as `Legacy`-only waived limitation!)
   - Test: `gateway/tests/` & `apps/desktop/src/app/tests.rs`
3. **Prerequisites:** Task `4.10.2`.
4. **Existing → intended behavior:** `/health` conflates liveness and readiness; `managed.rs:161,266` uses unbounded `response.json()`; `discovery.rs:304-320` zeroes 7 caps; `runner/mod.rs` hardcodes `ProviderId::new("discovered")`; shutdown lacks gated `StoreWriter` teardown. Intended: strict D7 split, bounded `64 KiB` managed reads, conservative capability merge, keyless discovery via `Option<BearerToken>`, safe 8-step ordered shutdown.
5. **Behavioral RED tests:**
   - `d7_liveness_sends_no_auth_and_readiness_rejects_self_hosted_gateway`.
   - `managed_enroll_and_health_reject_response_over_64kib`.
   - `discovery_preserves_existing_caps_when_supported_parameters_omits_openrouter_keys`.
   - `discovery_accepts_none_bearer_token_for_keyless_local_provider`.
   - `discovery_threads_provider_id_and_name_not_discovered_literal`.
   - `shutdown_gates_store_writer_and_keeps_sqlite_alive_on_timed_out_worker`: blocks worker past 2s wait via barrier, asserts `StoreWriter` skips timed-out run write and no UAF/panic on teardown.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --lib -- gateway::discovery:: gateway::managed:: gateway::handle::; cargo test -j 1 -p openagent-desktop --lib`
7. **Expected RED failure:** Missing D7 functions, unbounded `managed.rs` parse, capability overwrite, `"discovered"` literal.
8. **Implementation steps:**
   - [ ] Write failing tests.
   - [ ] Verify RED.
   - [ ] Implement D7 split, `handle.rs` probe/discover, bounded `managed.rs`, conservative `discovery.rs`, `runner/mod.rs` provenance, desktop wiring + 8-step quit hook.
   - [ ] Run tests + clippy and verify GREEN.
9. **Expected GREEN behavior:** All 6 new tests + existing discovery/managed/desktop tests pass.
10. **Invariants:** `D7`, `HR1-4`, `HR1-5`, `HR1-10`, exact origin binding, `redirect::Policy::none()`.
11. **Spec review:** Check `I12`, `I13`, `I15`, `M11`, `ER-I18` (`Drop`), `ER-I19` (quit), `ER-M5` (`run_discover`).
12. **Code-quality/safety review:** Confirm zero `unwrap` and zero leaked credentials on redirects/probes.
13. **Post-remediation re-review:** If shutdown step order changes.
14. **Traceability:** `I12`, `I13`, `I15`, `M11`, `ER-I18` (`Drop`), `ER-I19` (quit), `ER-M5`, `HR1-4`, `HR1-5`, `HR1-10`, `D7`.

---

## Slice 4.12 — Integration, Regression Verification & Controlled Cutover (`R5`, `R6`, `I20`, `M16`, `ER-I9`, `HR5-4`, `HR5-8`)

**Slice exit gates (mandatory before flipping `ExecutionMode::default()` from `Legacy` to `Unified`!):**
- All **Tier (a), (b1), (b2), (c)** pass with `0` failures and `0` ignored regressions.
- `823+` workspace tests pass (`-j 1` default-parallel **and** `-- --test-threads=1`).
- All **11/11** `DecoderLimits` exact-limit and over-limit fixtures pass.
- **Tier (d)** authenticated live Bifrost smoke passes through **actual unified main-agent and subagent runtime paths** + isolated desktop smoke passes (`APPDATA` temp dir; real user data untouched).
- **Zero** mandatory safety invariant failures on selectable `Legacy` mode (if any fails, disable `Legacy` production selection rather than leaving an unsafe rollback path!).
- All 7 guardrails + `cargo clippy --all-targets -- -D warnings` + `cargo fmt --all -- --check` pass.

### Task 4.12.1: Consolidated Runtime Integration Binary (`Tier b1`), All 11/11 `DecoderLimits`, Fixed `ER-I9` Subagent Test & Historical Compatibility

1. **Objective & scope:** Create `crates/openagent-runtime/tests/phase4_integration.rs` (with focused submodules `<= 500` lines each) covering end-to-end runtime execution across all 4 `ApiKind`s, multi-turn canonical replay, approval/deny/revoke/`None`/`args_digest`/linearization, `agent_scope` concurrency & duplicate-dispatch prevention, crash injection at every T0–T5 boundary + `pre_bash_node_snapshot` + per-child wave sink, v3→v4 migration fixture + rollback, historical `OpaqueBlock` + real `freehand` `continuation.json` + v1→v2 backup, MCP `OutcomeUnknown`, D4 multimodal + Chat `P8` downgrade, retry/fallback/run budgets + `P4` + `P6`, `RunEventBridge` slow consumer, Windows `PipedProcess` grandchild kill + cancel-relay panic unwind; add exact-limit & over-limit fixtures for **all 11/11** `DecoderLimits` fields; fix `ER-I9` (`transcript_and_subagents.rs:203-238`) so it genuinely asserts `SubagentStatus::Completed`.
2. **Files & symbols:**
   - Create: `crates/openagent-runtime/tests/phase4_integration.rs` + submodule files under `crates/openagent-runtime/tests/phase4_integration/`
   - Modify: `crates/openagent-runtime/src/session/freehand/tests/transcript_and_subagents.rs:203-238` (assert `SubagentStatus::Completed`!)
   - Modify: `crates/openagent-runtime/src/gateway/tests/` (add remaining 8 of 11 `DecoderLimits` exact/over-limit paired fixtures!)
3. **Prerequisites:** Task `4.11.1`.
4. **Existing → intended behavior:** Only 3 of 11 `DecoderLimits` have direct per-field override fixtures; `subagent_isolation_rollup_and_retry` lacks a `Completed` assertion (passes even when subagent fails!); no single runtime integration binary exercises `GatewayClient` + T0–T5 + `PolicyEpochGate` + `RecoveryCoordinator` together. Intended: real end-to-end proof across all 4 `ApiKind`s and all 11/11 `DecoderLimits`.
5. **Behavioral RED tests:**
   - `er_i9_subagent_test_fails_when_subagent_errors` (asserts `SubagentStatus::Completed` + mock `finish_reason` at `transcript_and_subagents.rs:215-221` — `HPF-6`!).
   - All **11/11** exact `DecoderLimits` paired tests (`exact_at_cap_ok` + `cap_plus_one_err`, verbatim from `crates/openagent-runtime/src/gateway/limits.rs:82-108` — `HPA-7`/`HPD-7`/`HPF-1`!): `max_total_decoded_bytes`, `max_tool_call_slots`, `max_tool_args_bytes_per_call`, `max_tool_args_bytes_total`, `max_reasoning_buffer_bytes`, `max_metadata_bytes`, `max_opaque_blocks`, `max_content_blocks`, `max_extension_events`, `max_temp_json_bytes`, `max_event_vec_len`. (JSON nesting depth `64` tested separately in `mcp::limits` / `convert.rs`!)
   - Named Tier (b1) runtime integration tests (`HPF-6`!): `b1_all_four_apikinds_unified_multi_turn_tool_loop`, `b1_approval_deny_revoke_none_args_digest_and_p5_linearization`, `b1_agent_scope_parallel_subagent_unique_and_cas_retry`, `b1_crash_injection_t0_through_t5_and_p7_reconciliation`, `b1_v3_to_v4_migration_upgrade_and_rollback`, `b1_historical_opaque_block_real_continuation_json_and_v1_v2_backup` (`M16`, `gateway/tests/fixtures/historical_pre_phase3_messages.json` + `r7_q1`!), `b1_mcp_outcome_unknown_and_bounded_framing`, `b1_d4_multimodal_and_p8_chat_downgrade`, `b1_budgets_p4_retry_after_and_p6_uncertainty`, `b1_bridge_slow_consumer_bounds`, `b1_windows_piped_tree_kill_and_cancel_relay_panic`.
6. **Exact test command:** `cargo test -j 1 -p openagent-runtime --test phase4_integration -- --test-threads=1`
7. **Expected RED failure:** Missing integration binary; 8 missing `DecoderLimits` fixtures; `ER-I9` missing assertion.
8. **Implementation steps:**
   - [ ] Fix `ER-I9` assertion first and confirm it passes against working subagent and fails if mock returns 500.
   - [ ] Add all missing `DecoderLimits` paired fixtures (exact-cap + cap+1) after reading `limits.rs:82-123` verbatim.
   - [ ] Write `phase4_integration.rs` + focused submodules covering every Tier (b1) item from Spec §15.
   - [ ] Run integration binary + full runtime suite and verify GREEN.
9. **Expected GREEN behavior:** Zero failures, zero flakiness, zero orphaned Windows processes.
10. **Invariants:** Every test exercises real runtime paths (not isolated helpers claiming E2E proof!).
11. **Spec review:** Check `I20`, `M16`, `ER-I9`, `ER-M8`, `HR5-4`, `HR5-8`, `R6`.
12. **Code-quality/safety review:** Zero sleep-only race tests; every submodule `<= 500` lines.
13. **Post-remediation re-review:** If any test weakens an assertion.
14. **Traceability:** `I20`, `M16`, `ER-I9`, `ER-M8`, `HR5-8`, `R6`.

### Task 4.12.2: Desktop Lifecycle Tests (`Tier b2`), Direct HTTP Probes (`Tier c`), Live Bifrost (`Tier d`), Desktop Smoke & Controlled Cutover (`R5`, `HR5-4`)

1. **Objective & scope:** Convert `apps/desktop/src/app/tests.rs` → `apps/desktop/src/app/tests/{mod.rs, phase4_lifecycle.rs}` (preserving `folder-shape.mjs`!) testing real `OpenAgentShell` `ER-C7` (`Finished` Run A vs Run B + `applied_run_ids`), `ER-C8` (`pending-delete`/`pending-restore` + timeout refusal), `HookExecuted` scoping, and ordered shutdown; add Tier (c) local TCP HTTP probes (slow-drip error body, stalled SSE zero thread leak, `Retry-After` header before drain, redirect rejection, header denylist, D7 `/healthz` vs `/v1/health`); add `#[ignore]` Tier (d) `OPENAGENT_LIVE_BIFROST_SMOKE=1` executing **real unified `run_freehand_turn` + subagent `complete()`** against loopback Bifrost; run isolated `cua-driver` desktop smoke (temp `APPDATA`, dark & light themes); update `docs/known-gaps.md` and `scripts/guardrails/doc-symbols.json`; **only after ALL gates pass**, flip `#[default]` on `ExecutionMode` from `Legacy` to `Unified` (keeping `OPENAGENT_EXECUTION_MODE=legacy` rollback iff `Legacy` passes mandatory safety invariants!).
2. **Files & symbols:**
   - Convert: `apps/desktop/src/app/tests.rs` → `apps/desktop/src/app/tests/mod.rs` + `apps/desktop/src/app/tests/phase4_lifecycle.rs`
   - Modify: `crates/openagent-runtime/src/gateway/tests/client/live.rs` (add unified main-agent + subagent live Bifrost smoke `#[ignore]`)
   - Modify: `crates/openagent-runtime/src/gateway/handle.rs` (**final step only:** flip `#[default]` to `Unified` after all gates pass!)
   - Modify: `docs/known-gaps.md`, `scripts/guardrails/doc-symbols.json`
3. **Prerequisites:** Task `4.12.1`.
4. **Existing → intended behavior:** `apps/desktop/src/app/tests.rs` lacks `ER-C7`/`ER-C8`/shutdown tests; live smoke tests only `probe`/`discover`/`cancel_stream`; `ExecutionMode::Legacy` is default. Intended: full Tier (b2)/(c)/(d) coverage, verified isolated desktop smoke, controlled cutover to `ExecutionMode::Unified`.
5. **Behavioral RED tests:**
   - Desktop `phase4_lifecycle.rs`: `er_c7_stale_finished_fenced_by_run_id`, `er_c8_pending_delete_and_restore_block_send_prompt_and_refuse_timeout`, `hook_executed_scoped_to_session_and_run`, `ordered_shutdown_preserves_sqlite_on_timeout`.
   - Tier (c) HTTP probes: slow-drip 429 body timeout `< 6s`, stalled SSE cancel zero thread leak, redirect 302 rejected, header denylist enforced, D7 `/healthz` vs `/v1/health`.
   - `legacy_safety_invariants_gate` (`HPF-6`, `HR1-6`): verifies `Legacy` mode enforces `4.2–4.4` mandatory invariants (`auth_header` fail-closed, post-tool rollback retired, 6-field approval, `PolicyEpochGate`, AttemptRecord v4 + T0–T5, `run_id` fencing) before keeping `OPENAGENT_EXECUTION_MODE=legacy` selectable post-cutover.
   - Tier (d) `OPENAGENT_LIVE_BIFROST_SMOKE=1` (`#[ignore]`): real `Unified` main turn + tool call + subagent `complete()`, zero secret leakage, clean cancel.
6. **Exact test command:**
   - `cargo test -j 1 -p openagent-desktop --lib`
   - `cargo test -j 1 -p openagent-runtime --test phase4_integration -- --test-threads=1`
   - `cargo test -j 1 --workspace`
   - `cargo test -j 1 --workspace -- --test-threads=1`
   - `OPENAGENT_LIVE_BIFROST_SMOKE=1 cargo test -j 1 -p openagent-runtime --lib -- live_unified_bifrost --ignored --nocapture` *(when local Bifrost is up)*
7. **Expected RED failure:** Missing desktop lifecycle tests; `ExecutionMode::default() == Legacy` prior to flip step.
8. **Implementation steps:**
   - [ ] Convert `apps/desktop/src/app/tests.rs` → `tests/{mod.rs, phase4_lifecycle.rs}` cleanly.
   - [ ] Write Tier (b2), (c), and `#[ignore]` Tier (d) tests and verify GREEN.
   - [ ] Run isolated desktop smoke (temp `APPDATA`, light + dark themes).
   - [ ] Run full verification gate matrix (§Verification Strategy below) and record exact evidence.
   - [ ] Verify `Legacy` satisfies all mandatory safety invariants (or disable its production selection).
   - [ ] Flip `#[default]` on `ExecutionMode` from `Legacy` to `Unified` and **re-run ALL final gates (`Audit F`: `cargo check`, `cargo test -j 1 --workspace`, `-- --test-threads=1`, `clippy -D warnings`, `fmt --check`, `scripts/guardrails.ps1`, unified runtime integration, and isolated desktop smoke) against the actual post-cutover `Unified` default working tree!**
   - [ ] Update `docs/known-gaps.md` and `scripts/guardrails/doc-symbols.json` (no rotting counts!).
9. **Expected GREEN behavior:** `ExecutionMode::Unified` is default, `823+` workspace tests pass, zero warnings across clippy/fmt/guardrails, live Bifrost smoke recorded honestly (**never** claiming vendor-native BYOK proof from Bifrost compat routes!).
10. **Invariants:** `R5`, Phase 5/6/7/8 boundaries intact, legacy code retained for Phase 6.
11. **Spec review:** Final check against every `D1–D9`, `R1–R6`, `A–J`, `P1–P8`.
12. **Code-quality/safety review:** Full-branch safety review prior to declaring Phase 4 closed.
13. **Post-remediation re-review:** Mandatory before flipping `#[default]` if any gate required fixes.
14. **Traceability:** `R5`, `R6`, `I20`, `M16`, `ER-I9`, `HR5-4`, `HR5-8`.

---

## Verification Strategy & Acceptance Evidence

*(**Audit F / `GRD-6`:** Final cutover evidence in every row below MUST be captured **after** flipping `#[default]` to `Unified` with **`OPENAGENT_EXECUTION_MODE` unset** — not forced to `unified`!)*

| Gate | Command | Required Evidence |
| --- | --- | --- |
| Compile | `cargo check -j 1 --workspace` | Exit 0, zero errors |
| Default-parallel tests | `cargo test -j 1 --workspace` | Exit 0, **≥ 823 passed**, `0` failed, `1` ignored (or `2` w/ new live smoke — document exact count!) |
| Serialized tests | `cargo test -j 1 --workspace -- --test-threads=1` | Exit 0, identical pass count |
| Runtime integration | `cargo test -j 1 -p openagent-runtime --test phase4_integration -- --test-threads=1` | Exit 0, all Tier (b1) + 11/11 `DecoderLimits` |
| Protocol & sandbox | `cargo test -j 1 -p openagent-protocol; cargo test -j 1 -p openagent-sandbox-windows` | Exit 0 |
| Desktop lib & lifecycle | `cargo test -j 1 -p openagent-desktop --lib` | Exit 0, Tier (b2) green |
| Clippy | `cargo clippy -j 1 --workspace --all-targets -- -D warnings` | Exit 0, zero warnings |
| Format | `cargo fmt --all -- --check` | Exit 0 |
| All 7 guardrails | `powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1` | Exit 0; `file-size.mjs` **0 warnings** (`streaming_presentation.rs <= 800`) |
| Dep/feature tree check | `cargo tree -p openagent-runtime --edges normal` (compare vs baseline) | Zero new dependencies, zero unintended feature enablement |
| Windows orphan check | Post-test `Get-Process bash,sleep -ErrorAction SilentlyContinue` | Zero orphaned test processes |
| Benchmarks | NTFS 10-tool persistence latency + `RunEventBridge` byte-cap memory check | Recorded p50/p95 in closure report; no brittle wall-clock CI flake |
| Authenticated Bifrost | `OPENAGENT_LIVE_BIFROST_SMOKE=1 cargo test -j 1 -p openagent-runtime --lib -- live_unified_bifrost --ignored` | Passes against loopback Bifrost; vendor-native BYOK explicitly marked **NOT VERIFIED (Phase 8)** |
| Isolated desktop smoke | Launch `openagent` with temp `APPDATA` via `cua-driver` | Clean light/dark render, tool approval, cancel, zero errors, real user data untouched |

**Evidence tier discipline:** Never conflate (a) unit/decoder fixtures, (b) mock transport tests, (c) direct HTTP probes, (d) runtime/desktop integration tests, and (e) live Bifrost/desktop E2E. Direct vendor-native BYOK remains a **Phase 8** gate wherever authorized credentials are absent.

---

## Migration, Rollback & Production Cutover Strategy

1. **Database migration (v3 → v4):** Table rebuild inside `apply_pending_migrations`'s `Immediate` transaction after `PRAGMA wal_checkpoint(TRUNCATE)` + integrity-verified backup (`backup_before_migration`). `MIGRATION_1_SQL..3_SQL` untouched. On any failure: transaction rolls back automatically to v3; `restore_backup` recovers corrupt files.
2. **Execution cutover (`R5`):** `ExecutionMode::Legacy` stays default through `4.1–4.11`. Opt-in `OPENAGENT_EXECUTION_MODE=unified` exercises `Unified` during development/testing. Flip `#[default]` to `Unified` only at `4.12` exit after every gate passes.
3. **Rollback:** `OPENAGENT_EXECUTION_MODE=legacy` applies to **new runs only** (never mid-run!) and remains enabled **only** if `Legacy` satisfies all mandatory `4.2–4.4` safety invariants (otherwise disable `Legacy` production selection).
4. **Resource & performance criteria:** `GatewayClient` admission `8/32/30s`; `RunEventBridge` `128` control / `4 MiB` per run / `16 MiB` aggregate; `MCP` `4 MiB` frame / `64` depth / `16 MiB` aggregate; `D4` `256 KiB` text + `4` images / `1 MiB` decoded / `6 MiB` base64 wire; `LogicalRequestBudget` `4`/cap `6` (`0` Bifrost transport retries, `≤ 2` BYOK); `Retry-After ≤ 30s` minimum delay; no per-token fsync.

---

## Complete Traceability Matrix

### 91 Baseline + Engineering Review Findings
- **Slice 4.1:** `I1`, `M9`, `M10`, `N1`, `N2`, `N3`, `ER-I18` (facade), `ER-M6`, `ER-M7`
- **Slice 4.2:** `I7`, `I8`, `M1`, `M2`, `M3`
- **Slice 4.3:** `C1`, `C2`, `I3`, `I9`, `I11`, `I18` (`UNIQUE`/claims), `I19`, `M4`, `M5`, `M6`, `M7`, `ER-C1`, `ER-C2`, `ER-C3`, `ER-I15`, `ER-I16`, `ER-M2` (path), `ER-M3`
- **Slice 4.4:** `C4`, `C5`, `I2` (core + slot), `I18` (MCP/batch), `I21`, `M12`, `M13` (`subagent/bash`), `ER-C4`, `ER-C5`, `ER-C6`, `ER-I11`, `ER-I12`, `ER-I13`, `ER-I14`, `ER-M1`, `ER-M8` (`batch.rs`)
- **Slice 4.5:** `C6`, `I4`, `I5`, `I6`, `I14`, `ER-I7`, `ER-I8`, `ER-I10`, `ER-I18` (`aliases`/`conn`), `ER-M5` (`CompletionResult`)
- **Slice 4.6:** `I10`, `N6`, `ER-I17`, `ER-M2` (`validate_content`)
- **Slice 4.7:** `C3`, `C7`, `C11`, `M13` (`http.rs:151`), `N4`, `ER-I2`, `ER-I3`, `ER-I4`, `ER-I5`, `ER-I6`, `ER-M4` (`Retry-After`/sleep), `ER-N1`, `ER-N2`
- **Slice 4.8:** `C6` (wired), `M8`, `M14`, `N2` (`mod.rs:11`)
- **Slice 4.9:** `C8`, `I16`, `I17`, `N5`, `ER-I1`, `ER-M4` (subagent body)
- **Slice 4.10:** `C9`, `C10`, `I2` (UI wiring), `M15`, `ER-C7`, `ER-C8`, `ER-I19` (`catch_unwind`/sync I/O/timeout)
- **Slice 4.11:** `I12`, `I13`, `I15`, `M11`, `ER-I18` (`Drop`), `ER-I19` (quit), `ER-M5` (`run_discover`)
- **Slice 4.12:** `I20` (11/11 `DecoderLimits`), `M16`, `ER-I9`, `ER-M8` (integration binary)
*(Total: 54 baseline + 37 eng-review = **91/91**.)*

### 48 Hostile Design Review Findings
- **HR1R (10):** `HR1-1` → 4.1.1/4.1.2; `HR1-2` → 4.5.1; `HR1-3` → Slice DAG (`4.2→4.3→4.4` + `4.11`); `HR1-4` → 4.1.1/4.11.1; `HR1-5` → 4.1.1/4.11.1; `HR1-6` → `R5` invariants + 4.12.2 (`legacy_safety_invariants_gate`); `HR1-7` → 4.5.2; `HR1-8` → 4.5.1; `HR1-9` → 4.1.1 lock order; `HR1-10` → 4.9.1/4.11.1.
- **HR2R (8):** `HR2-1` → 4.1.2/4.3.2; `HR2-2` → 4.4.2/4.9.1; `HR2-3` → 4.4.2; `HR2-4` → 4.4.2; `HR2-5` → 4.4.3; `HR2-6` → 4.2.1/4.2.2; `HR2-7` → 4.4.2; `HR2-8` → 4.2.2/4.4.3.
- **HR3R (11):** `HR3R-B1` → 4.3.1; `HR3R-B2` → 4.3.2; `HR3R-B3` → 4.3.3; `HR3R-H1` → 4.3.3; `HR3R-H2` → 4.3.3; `HR3R-H3` → 4.6.2; `HR3R-M1` → 4.3.3; `HR3R-M2` → 4.3.3; `HR3R-M3` → 4.3.3; `HR3R-M4` → 4.3.1; `HR3R-L1` → 4.3.4.
- **HR4R (10):** `HR4-1` → 4.7.3; `HR4-2` → 4.7.3; `HR4-3` → 4.6.2; `HR4-4` → 4.7.3; `HR4-5` → 4.5.2/4.7.2; `HR4-6` → 4.7.3; `HR4-7` → 4.6.1/4.6.2; `HR4-8` → 4.6.2; `HR4-9` → 4.7.1; `HR4-10` → 4.5.2.
- **HR5R (9):** `HR5-1` → 4.3.1; `HR5-2` → 4.10.2; `HR5-3` → 4.10.1/4.10.2; `HR5-4` → 4.12.2; `HR5-5` → 4.3.4; `HR5-6` → 4.2.1; `HR5-7` → 4.10.1/4.10.2; `HR5-8` → 4.3.1/4.12.1; `HR5-9` → 4.3.4.
*(Total: 10+8+11+10+9 = **48/48**.)*

### Decisions & Corrections Coverage
- **D1–D9:** `D1` → 4.1/4.8/4.9; `D2` → 4.7; `D3` → 4.9; `D4` → 4.6; `D5` → 4.10; `D6` → 4.3; `D7` → 4.11; `D8` → 4.5/4.6; `D9` → 4.2/4.4.
- **R1–R6:** `R1` → 4.3.1/4.3.2; `R2` → 4.7.1; `R3` → 4.2/4.4.2; `R4` → 4.3.3; `R5` → 4.1/4.8/4.12.2; `R6` → 4.5.2/4.12.1.
- **A–J:** `A` → 4.4.1; `B` → 4.3.1/4.3.2; `C` → 4.4.3; `D` → 4.4.2; `E` → 4.3.3/4.6; `F` → 4.7.1; `G` → 4.10; `H` → 4.5.2; `I` → 4.7.3/4.9.1; `J` → 4.1/4.8/4.12.2.
- **P1–P8:** `P1` → 4.5.1; `P2` → 4.3.1/4.3.2; `P3` → 4.1.1/4.1.2; `P4` → 4.7.2/4.7.3; `P5` → 4.4.2; `P6` → 4.7.3/4.9.1; `P7` → 4.3.3; `P8` → 4.6.2.

---

## Independent Hostile Plan Review Results & Dispositions

All **6** independent read-only hostile plan review tracks completed (**60 findings: 14 Blockers, 23 High, 19 Medium, 4 Low**). Every confirmed Blocker and High finding is resolved directly in both the design spec and this plan; every Medium/Low finding has an explicit disposition below.

| Track | Counts (B/H/M/L) | Dispositions |
| --- | --- | --- |
| **A — Deps, Interfaces & Sequencing** | 4 / 4 / 2 / 0 | **RESOLVED:** `HPA-1` (`gateway_handle`), `HPA-2` (`HarnessNotice` in 4.1.1 `config/agent/mod.rs` + `events.rs`), `HPA-3` (`AgentEvent::Refusal` in `config/agent/mod.rs:48` + `events.rs`), `HPA-4` (`compatibility.rs:131-151` `P1`), `HPA-5` (`accumulate.rs:443`), `HPA-6` (4 `ToolResultBlock` test callers), `HPA-7` (exact 11 `DecoderLimits` fields), `HPA-8` (`gateway/mod.rs` & `runner/mod.rs` headroom), `HPA-9` (`PermissionRequest`/`Response` existing fields + `const fn`), `HPA-10` (all 9 `run_freehand_turn` test files). |
| **B — Attempt Ledger, Migration v4 & Durability** | 3 / 4 / 3 / 0 | **RESOLVED:** `HPB-1` (retain post-dispatch `Failed` w/ `CHECK dispatch_count >= 1` + update 4 callers), `HPB-2` (persist `run_id`, `agent_scope`, `logical_turn_id` on tool messages for `P7`), `HPB-3` (`usage_billing.rs:185` M-12, `http.rs:238,252,259`, `compaction.rs:161-162`, `init.rs:46,117,164`, `repair_transcript_with_store`), `HPB-4` (restore `class CHECK`, atomic `backup_before_migration`/`restore_backup` + `integrity_check_conn`), `HPB-5` (stranded `prepared` reclaim), `HPB-6` (`pre_bash_node_snapshot`), `HPB-7` (`wave.rs:170` + `SubagentExecCtx` `SqliteStore`), `HPB-8` (`"lease_conflict"`), `HPB-9` (`pre-compact` v2 envelope), `HPB-10` (4 existing test files). |
| **C — Permissions, MCP, Sandbox & Side Effects** | 2 / 3 / 3 / 1 | **RESOLVED:** `HPC-1` (keep scoped `mcp__<id>:*` for server defaults, reject bare `*`/`tool:*`/empty prefix), `HPC-2` (wire `automations.rs`, `shell_exec`, `freehand/tools.rs` + document/gate `openai_plugins`/`staging`/`git.rs`), `HPC-3` (`PolicyEpochGate` in Spec §12 + `subagent/bash.rs`/`hooks.rs`/`wave.rs`/`mcp`), `HPC-4` (remove unscoped `secrets.get(name)` at `mcp/config.rs:91-93`), `HPC-5` (unconditional `!Plan` lease on `subagent/bash.rs:59`), `HPC-6` (replace `bash:{first}*`, deprecate `evaluate_*`, fail-closed `live_policy_generation: None`), `HPC-7` (`args_digest` canon, bounded `read_line`, cached HTTP client + monotonic `id`, JSON+SSE `id` check), `HPC-8` (`scan_dir:287` + pinned-skill notice), `HPC-9` (`pool.rs:342-358` non-text notice + `sandbox.rs:205`). |
| **D — Gateway, Recovery, Wire & Budgets** | 2 / 4 / 3 / 1 | **RESOLVED:** `HPD-1` (`compatibility.rs` + `gateway/mod.rs:614` + signature provenance), `HPD-2` (`gateway_handle`), `HPD-3` (`get_all(RETRY_AFTER)`, `saturating_duration_since`, `local_delay >= remaining`, `total_sends`), `HPD-4` (pre-send `mark_dispatched()` hook, explicit 4xx `reconcile_observed(0)`, `max_session_tokens == 0`, overflow-safe), `HPD-5` (`MAX_OUTBOUND_REQUEST_BYTES = 8 MiB`, `CompiledProviderRequest.tool_result_representation`, `openai_chat.rs:95-100`), `HPD-6` (`Overloaded` + `error.rs:273` `TimeoutStage::Overall`), `HPD-7` (exact 11 `DecoderLimits`), `HPD-8` (`request.rs:169-181`, `managed.rs:248`), `HPD-9` (`replay_unsafe_boundary_crossed` sink latch), `HPD-10` (`client/mod.rs:367,389`). |
| **E — GPUI, Win32, Cancel & Shutdown** | 1 / 4 / 3 / 1 | **RESOLVED:** `HPE-1` (`PolicyEpochHandle` wired at `events.rs:312-313` + Spec §12 lock order), `HPE-2` (`runtime.rs:144,259` `cancel_no_unwind()`), `HPE-3` (`try_lock()` in `shutdown_all`/`shutdown_server`), `HPE-4` (`events.rs:327`, `bootstrap.rs:160`, allowlist `sandbox.rs:235`), `HPE-5` (track `CancelHandle` + acks for hooks/automations/managed sync), `HPE-6` (`stop_streaming` / cancelled `Finished` finalization), `HPE-7` (reuse `Session::applied_run_ids` cap 200), `HPE-8` (gate 4 session actions, UI I/O sites, `StoreWriter` sync return contract, `apps/desktop/src/lib.rs` `on_app_quit` + `header.rs:304`), `HPE-9` (`MessageEnd` bg reconcile, `AggregateBridgeBudget` drop, `run_scoped:461`). |
| **F — TDD, Acceptance, Traceability & Scope** | 2 / 4 / 5 / 1 | **RESOLVED:** `HPF-1` (exact 11 `DecoderLimits`), `HPF-2` (`AgentEvent::Refusal` + `HarnessNotice` target), `HPF-3` (task count corrected `22` → **`25`**), `HPF-4` (`class CHECK` restored + test), `HPF-5` (`M14` `turn/stream/gateway.rs`, `M16` fixtures, `M12` `ls`/`dir` word boundary, `I15` `Legacy` waiver, `M-12` `usage_billing.rs:185`), `HPF-6` (named Tier `(b1)` tests + `legacy_safety_invariants_gate` + `ER-I9` mock `finish_reason`), `HPF-7` (Review Focus #1 → Task `4.5.1`), `HPF-8` (executable `rg` gate + 4 missing RED tests), `HPF-9` (`RunRecoveryBudget` & Coordinator `Retry-After` tests), `HPF-10` (SQLite trigger + definite `turn/stream/unified.rs`), `HPF-11` (expanded `HR3R-*`), `HPF-12` (`client/mod.rs:368,389`). |

- **Post-remediation re-review:** Two independent re-reviewers verified all 6 tracks — **zero** architectural defects or regressions; every stale cross-doc reference (`gateway_handle`, `AgentEvent::{Refusal, HarnessNotice}` file table, `PermissionRequest` wording, `Dispatched -> Failed` in `can_transition_to`, `pre_bash_node_snapshot`, `wave.rs:170`/`scan_dir:287`/`subagent/bash.rs:59`, `MAX_APPLIED_RUN_IDS = 200`, `runtime.rs:144,259`, `error.rs:273`, `client/mod.rs:368,389`) was swept and fixed cleanly.

---

## Remaining Decisions & Status Confirmation

- **Remaining decisions requiring explicit approval:** None — `D1–D9`, `R1–R6`, `P1–P8`, optional legacy `outcome` (`legacy_unknown_outcome`), and user-visible `HarnessNotice` deferral for skill `allowed_tools` (Phase 7 carry-forward) are all resolved.
- **Totals:** **12 slices**, **29 independently verifiable tasks** (`2+2+5+3+2+4+4+1+1+2+1+2`: Task `4.1.1` through Task `4.12.2`, incl. vertical integration checkpoints `V1–V9` across `4.8–4.11` per `G8`).
- **G1–G8 coverage:** `G1` → 4.6.4/4.7.4/4.8 (`V5`); `G2` → 4.6.3; `G3` → 4.3.5/4.6.4; `G4` → 4.3.5/4.12.1; `G5` → 4.7.3 (circuit breaker deferred to Phase 8; `total_sends = 48`); `G6` → 4.7.4; `G7` → `docs/known-gaps.md` + Spec §17 Phase 7; `G8` → `V1–V5` (`4.8`), `V6–V8` (`4.9`, sequential!), `V9` (`4.10–4.11`), post-cutover `Audit F` (`4.12.2`).
- **Audits A–F coverage (`GRE-5`):** `A` (`PolicyEpochGate` preemption honesty + post-release barrier) → Spec §7 + Task `4.4.2`; `B` (pre-migration vs operational rollback) → Spec §19 `G4` + Task `4.3.5`; `C` (artifact → T4 → T5 publication order) → Spec §19 `G3` + Task `4.6.4`; `D` (compile-safe behavioral RED stubs) → Global Constraints + Tasks `4.3.5`/`4.6.3`/`4.6.4`/`4.7.4`; `E` (`4.8 → 4.9` sequential) → DAG + Tasks `4.8.1`/`4.9.1`; `F` (post-cutover unset-env gate re-run) → Task `4.12.2` + Verification Strategy.
- **Application implementation status:** **NOT STARTED.** Zero source files, tests, `Cargo.toml`/`Cargo.lock`, SQLite schemas, Docker/Bifrost configs, credentials, or real user data were modified; zero commits, branches, or worktrees were created.
