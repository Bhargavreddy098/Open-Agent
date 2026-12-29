# Phase 4 Implementation Report — Unified Agent Execution

- **Status:** **ALL 29/29 IMPLEMENTATION TASKS COMPLETE — Independent Review Pending for Tasks 4.6.1–4.12.2**
- **Workspace:** `D:\craft\code-desktop` (branch `main`, HEAD `a9b38db`, single worktree, dirty working tree preserved)
- **Production default:** `ExecutionMode::Legacy` (cutover switch to `ExecutionMode::Unified` intentionally **deferred** pending independent review approval; `OPENAGENT_EXECUTION_MODE=unified` selects `Unified` for isolated testing)
- **Phase boundary:** Phase 4 implementation only. Separate final `/review`, `/qa`, official Phase 4 closure, and Phase 5 have **NOT** been started.

---

## 1. Executive Summary

All 12 slices (**4.1–4.12**) and all 29 tasks (**4.1.1–4.12.2**) of the amended Phase 4 plan (`docs/superpowers/plans/2026-12-27-phase-4-unified-agent-execution.md`) are implemented and verified GREEN under Windows `-j 1` builds with zero new Cargo dependencies, zero `unsafe` outside `crates/openagent-sandbox-windows`, zero git commits/branches/worktrees, and zero modifications to real user databases, credentials, Docker, or Bifrost configs.

- **Slices 4.1–4.5 (14 tasks):** Implemented with strict TDD **and** completed independent Spec + Quality/Safety reviews & remediation before review deferral took effect.
- **Slices 4.6–4.12 (15 tasks):** Implemented with strict behavioral TDD (`RED -> GREEN`), targeted tests, strict Clippy, `rustfmt` verification on touched files, and full-workspace boundary gates at every slice boundary. Per explicit instruction, independent reviews for tasks **4.6.1–4.12.2** are deferred and marked **`Implemented & Tested — Independent Review Pending`**.
- **Final workspace test total:** **1,038 passed; 0 failed; 2 ignored** (up from Phase 3 baseline **823 passed; 0 failed; 1 ignored** — **+215 net tests**, verified both default-parallel and serialized `--test-threads=1`).

---

## 2. All 12 Slice Statuses

| Slice | Title | Tasks | Status |
| --- | --- | --- | --- |
| 4.1 | Execution identity, cancellation & runtime ownership | 4.1.1–4.1.2 (2) | COMPLETE (reviewed & remediated) |
| 4.2 | Windows process & MCP lifecycle safety | 4.2.1–4.2.2 (2) | COMPLETE (reviewed & remediated) |
| 4.3 | Attempt ledger v4, incremental durability & `SqliteWriter` | 4.3.1–4.3.5 (5) | COMPLETE (reviewed & remediated) |
| 4.4 | Permission, MCP & tool-dispatch safety | 4.4.1–4.4.3 (3) | COMPLETE (reviewed & remediated) |
| 4.5 | `GatewayClient` production prerequisites | 4.5.1–4.5.2 (2) | COMPLETE (reviewed & remediated) |
| 4.6 | Canonical transcript, multimodal tool results, `G2` schema & `G3` artifacts | 4.6.1–4.6.4 (4) | Implemented & Tested — Independent Review Pending |
| 4.7 | `RecoveryCoordinator`, shared budgets, `G1` compaction, `G6` privacy & tracing | 4.7.1–4.7.4 (4) | Implemented & Tested — Independent Review Pending |
| 4.8 | Main-agent migration onto `Unified` (`V1–V5`) | 4.8.1 (1) | Implemented & Tested — Independent Review Pending |
| 4.9 | Subagent migration onto `Unified` (`V6–V8`, strictly after 4.8) | 4.9.1 (1) | Implemented & Tested — Independent Review Pending |
| 4.10 | Bounded GPUI `RunEventBridge` & lifecycle fencing (`V9a`) | 4.10.1–4.10.2 (2) | Implemented & Tested — Independent Review Pending |
| 4.11 | Discovery, D7 health & ordered 8-step shutdown (`V9b`) | 4.11.1 (1) | Implemented & Tested — Independent Review Pending |
| 4.12 | Integration binary, 11/11 `DecoderLimits`, probes & cutover prep | 4.12.1–4.12.2 (2) | Implemented & Tested — Independent Review Pending (`Legacy` default retained) |

---

## 3. All 29 Task Statuses

| Task | Scope | Status |
| --- | --- | --- |
| 4.1.1 | `GatewayRuntimeHandle`, `ExecutionMode`, `CancelHandle`/`CancelObserver`, `PolicyEpochHandle`, `HarnessNotice`, `cancel_no_unwind` | COMPLETE (reviewed) |
| 4.1.2 | `ToolExecutionKey` (`agent_scope`), turn handle wiring, `automations`/`events`/`bootstrap`, provider scoping | COMPLETE (reviewed) |
| 4.2.1 | Windows `PipePair::new_stdin`, armed `ChildProcess::Drop`, `spawn_host_in_job`, cwd NUL validation | COMPLETE (reviewed) |
| 4.2.2 | `ProcessService` `PipedProcess` migration, panic-safe `SetDoneGuard` cancel relay, `parse_win32_io_error` | COMPLETE (reviewed) |
| 4.3.1 | Reconciled `AttemptState` (incl. `FailedPreDispatch` & post-dispatch `Failed`), table-rebuild SQLite Migration v4 | COMPLETE (reviewed) |
| 4.3.2 | Exclusive atomic execution claims (`claim_and_dispatch_fresh_attempt`), audit-preserving retry, fail-closed `attempt.rs` | COMPLETE (reviewed) |
| 4.3.3 | Explicit tool fields, `IncrementalToolCommitter` T0–T5, per-child wave sink, `P7` reconciliation, non-destructive repair | COMPLETE (reviewed) |
| 4.3.4 | Windows NTFS atomic rename retry (`5|32|33`), streaming corrupt-backup copy, compact JSON persistence & benchmark | COMPLETE (reviewed) |
| 4.3.5 | Shared bounded `SqliteWriter` actor (`MAX=128`), 0 remaining `Mutex<SqliteStore>`, `synchronous=FULL`, corrupt-DB fail-closed | COMPLETE (reviewed) |
| 4.4.1 | Two-pass atomic batch validation (`validate_tool_batch`), collision-free synthetic IDs, slot-indexed commits | COMPLETE (reviewed) |
| 4.4.2 | `ApprovalIdentity`, `PendingApprovalSlot`, `PolicyEpochGate`, scoped wildcards, literal bash grants, plan-mode & sandbox fail-closed | COMPLETE (reviewed) |
| 4.4.3 | 9-variant `McpRpcError`, bounded framing/depth/memory, HTTP redirect/retry hardening, pool retry removal, scoped secrets, kill handles | COMPLETE (reviewed) |
| 4.5.1 | `TargetSpec`, `P1` connection provenance, `auth_header` fail-closed (`try_apply_auth`), `ContinuationState.connection_id` | COMPLETE (reviewed) |
| 4.5.2 | `PartialStreamSnapshot`, `Retry-After` raw capture, `TimeoutStage::Overall`, `max_extension_events` error, `CompletionResult` dedup | COMPLETE (reviewed) |
| 4.6.1 | `ContentBlock::Refusal`, additive `canonical_blocks` precedence + all 5 production writers + `served_connection_id` + 3I/2M remediation | Implemented & Tested — Independent Review Pending |
| 4.6.2 | `ToolResultContent` Option A (`tool_result.rs`), verified Anthropic/Responses/Gemini 3+ compilers, `P8` Chat handling, 4×1/6/8 MiB caps | Implemented & Tested — Independent Review Pending |
| 4.6.3 | `G2` provider-aware MCP JSON Schema normalization (`gateway/schema/{mod,expand,validate}.rs`) & pre-approval arg validation | Implemented & Tested — Independent Review Pending |
| 4.6.4 | `G3`/`G1`/Audit C content-addressed `ArtifactStore` (`artifacts/{mod,types,gc}.rs`), ownership index, 5-root GC, lossless JSON cap | Implemented & Tested — Independent Review Pending |
| 4.7.1 | Strict context-overflow & reasoning classifiers, retired automatic post-tool `revert_from_backup`, pre-scrub `http.rs` warn | Implemented & Tested — Independent Review Pending |
| 4.7.2 | `gateway/recovery_types.rs`: `LogicalRequestPolicy` (4/cap 6), RFC 9110 `Retry-After` minimum-delay parser, `RingJitterSource` | Implemented & Tested — Independent Review Pending |
| 4.7.3 | `recovery/{mod,budgets,coordinator}.rs`: `RecoveryCoordinator`, `RunRecoveryBudget` (48 sends), `RunBudgetLedger`, `P6` `BudgetReservation` | Implemented & Tested — Independent Review Pending |
| 4.7.4 | `G1` 0.82 projected-view compaction, `G6` zero-regex PEM/AWS/JWT + `BlockOutbound` across all 11 sites, 12-field `TraceEvent` + 14d/64 MiB prune | Implemented & Tested — Independent Review Pending |
| 4.8.1 | `AgentEvent::Refusal`, edge-triggered `StateChange`, `turn/stream/{unified,attempt_dispatch,unified_helpers}.rs` (`V1–V5`), removed `gateway::client` `#[allow(dead_code)]` | Implemented & Tested — Independent Review Pending |
| 4.9.1 | Subagent `unified_call.rs` + `legacy_call.rs`, `PolicyRevoked` abort, wave panic `sub_id` & cancel-before-worktree, `Estimated` empty usage (`V6–V8`) | Implemented & Tested — Independent Review Pending |
| 4.10.1 | `RunEventBridge` (`bridge.rs` + `bridge/{types,display,tests}.rs`): 128 items / 4 MiB / 16 MiB app cap, approval & once-terminal slots | Implemented & Tested — Independent Review Pending |
| 4.10.2 | Desktop `run_state/{mod,apply}.rs`, `run_id` fencing, `applied_run_ids` (200), `catch_unwind` worker, 5 off-thread `exec()` sites, `streaming_presentation.rs` 798L | Implemented & Tested — Independent Review Pending |
| 4.11.1 | D7 `liveness_endpoint`/`readiness_endpoint`, `probe_*`/`discover_models`, bounded 64 KiB `managed.rs`, Option A startup reconcile, Option B 8-step `shutdown.rs` (`V9b`) | Implemented & Tested — Independent Review Pending |
| 4.12.1 | `phase4_integration.rs` (7 submodules, 11 `b1_*` tests), 11/11 `DecoderLimits` exact/over-limit fixtures, fixed `ER-I9` subagent test | Implemented & Tested — Independent Review Pending |
| 4.12.2 | `phase4_lifecycle.rs` (Tier b2), `http_probes.rs` (Tier c), `legacy_safety.rs`, `#[ignore]` live Bifrost test (Tier d), `docs/known-gaps.md` (`Legacy` default kept) | Implemented & Tested — Independent Review Pending |

---

## 4. Actual Files Created and Modified

`git status --porcelain` reports **259 entries** (**203 modified**, **53 untracked** new files/directories, zero deleted files, preserving all pre-existing dirty tree changes).

**Key new files/directories created in Phase 4:**
- `crates/openagent-sandbox-windows/src/piped.rs`
- `crates/openagent-protocol/src/messages/{refusal.rs, tool_result.rs, tests/tool_result.rs}`
- `crates/openagent-runtime/src/config/secrets/protect.rs`
- `crates/openagent-runtime/src/gateway/{target.rs, recovery_types.rs, discovery_tests.rs, schema/, client/runner/complete.rs, client/runner/discover.rs, transport/canonical.rs}`
- `crates/openagent-runtime/src/gateway/tests/{refusal_and_convert.rs, tool_result_multimodal.rs, g2_schema_normalization.rs, decoder_limits_11.rs, schema_fixtures/, client/partial_and_retry_after.rs}`
- `crates/openagent-runtime/src/mcp/{limits.rs, tests/hardening.rs}`
- `crates/openagent-runtime/src/storage/db/{writer.rs, reconcile.rs, tests/migration_v4.rs, tests/attempt_claims.rs, tests/writer_and_reconcile.rs}`
- `crates/openagent-runtime/src/session/freehand/{policy_gate.rs, persistence.rs, artifacts/, bridge.rs, bridge/, recovery/, subagent/unified_call.rs, subagent/legacy_call.rs, turn/tool/commit.rs, turn/stream/unified.rs, turn/stream/unified_helpers.rs, turn/stream/attempt_dispatch.rs}`
- `crates/openagent-runtime/src/session/freehand/tests/{durability_t0_t5.rs, durability_t0_t5_guards.rs, policy_gate.rs, canonical_blocks.rs, g2_pre_approval_validation.rs, artifacts.rs, recovery_471.rs, g1_g6_compaction_privacy.rs, unified_main_turn.rs, unified_subagent.rs}`
- `crates/openagent-runtime/tests/phase4_integration.rs` + `phase4_integration/{support, gateway_loops, replay_and_multimodal, subagent_cas, recovery_and_migrations, mcp_and_budgets, bridge_and_process, http_probes, legacy_safety}.rs`
- `apps/desktop/src/app/{run_state.rs, run_state/apply.rs, shutdown.rs, tests/run_state.rs, tests/phase4_lifecycle.rs}`

---

## 5. Per-Task Behavioral RED/GREEN Evidence (4.6.1–4.12.2; earlier 4.1.1–4.5.2 in `phase4-progress.md`)

- **4.6.1** (`scratch/test-461-fix.txt`, `scratch/test-461-remed.txt`): RED 0/3 missing `canonical_blocks` + 1/1 `reasoning_strip` (`left: 1, right: 2`); GREEN protocol 44/44, runtime `gateway::`+`freehand::tests::` 401/401 (+1 ignored), desktop 19/19, fmt 0, clippy 0.
- **4.6.2** (`scratch/test-462.txt`): RED protocol 2 failed (empty array, 5 images), runtime 4 failed (Gemini 2.5 gating, 4×1 MiB, P8 `PartialUnsupportedMedia`, `validate.rs`); GREEN protocol 46/46, runtime 271/271 (+1 ignored), fmt 0, clippy 0.
- **4.6.3** (`scratch/test-463.txt`): RED 0/4 `g2_*` failed (`$defs` unstripped, `strict` lost, malformed args hit `PermissionNeeded`); GREEN runtime 260/260 (+1 ignored), fmt 0, clippy 0.
- **4.6.4** (`scratch/test-464.txt`): RED 0/7 failed (stub/truncation); GREEN 8/8, fmt 0, clippy 0, `folder-shape` clean.
- **4.7.1** (`scratch/test-471.txt`): RED 0/5 failed (`max_tokens`, cancel, secret canary in warn log, HTTP 400 rollback, `reasoning_content is required`); GREEN 149/149 + `config::agent::tests::` 11/11, fmt 0, clippy 0.
- **4.7.2** (`scratch/test-472.txt`): RED 0/4 failed; GREEN 4/4 deterministic tests, fmt 0, clippy 0.
- **4.7.3** (`scratch/test-473.txt`): RED 2/10 passed, 8 failed; GREEN 10/10 deterministic tests, fmt 0, clippy 0.
- **4.7.4** (`scratch/test-474.txt`): RED 0/4 failed (image count, `BlockOutbound`, canary leak, missing `session_id:`); GREEN 39/39, fmt 0, clippy 0.
- **4.8.1** (`scratch/test-481.txt`): RED 4+ failed against stub `unified.rs`; GREEN 162/162 `freehand::tests::` (10/10 `unified_main_turn`), 19/19 desktop, clippy 0, 7/7 guardrails.
- **4.9.1** (`4708371a.../scratch/test-491.txt`): RED 0/9 failed; GREEN 173/173 runtime + 9/9 protocol, clippy 0, rustfmt touched 0, 7/7 guardrails.
- **4.10.1** (`11d5a955.../scratch/test-4101.txt`): RED 0/4 failed; GREEN 4/4 bridge, clippy 0, rustfmt touched 0, `folder-shape` clean.
- **4.10.2** (`59515564.../scratch/test-4102.txt`): RED 19 passed / 9 failed; GREEN 28/28 desktop, 52/52 chat, 4/4 bridge, clippy 0, rustfmt touched 0, 7/7 guardrails, `streaming_presentation.rs` 798L.
- **4.11.1** (`99b40347.../scratch/test-4111.txt`): RED runtime 5 failed / desktop 1 failed; GREEN 20/20 runtime, 30/30 desktop, clippy 0, rustfmt touched 0, 7/7 guardrails.
- **4.12.1** (`scratch/test-4121.txt`): RED confirmed on `ER-I9` prior to `finish_reason: "stop"`; GREEN 12/12 (`decoder_limits_11` + `ER-I9`), 11/11 `phase4_integration`, clippy 0, rustfmt touched 0, 7/7 guardrails, 0 orphan sleeps.
- **4.12.2** (`scratch/test-4122.txt`): GREEN 34/34 desktop, 17/17 `phase4_integration`, 1/1 live non-ignored (+2 ignored), clippy 0, rustfmt touched 0, 7/7 guardrails, 0 orphan sleeps.

---

## 6. Independent Review Results & Remediation Evidence

- **Slices 4.1–4.5:** Every task passed independent Spec + Quality/Safety reviews with all confirmed Critical/Important findings remediated and re-reviewed (see `scratch/phase4-progress.md`).
- **Task 4.6.1:** Spec review `PASS` (0C/0I/0M); initial Quality/Safety review `CHANGES_REQUIRED` (0C/3I/2M). All 5 items were remediated with TDD (`canonical.rs` checked conversion returning `None` on invalid non-empty `OpaqueBlock`/`ToolCall`, Q4 `reasoning_content_stripped` consistency + `compaction.rs` stripping `canonical_blocks`, `apps/desktop/src/app/turn.rs` primary `connection_id` fix, `serde_json::to_value` `tracing::warn!`, and 4 targeted tests). Re-review of the remediation diff is queued in Section 24.
- **Tasks 4.6.2–4.12.2:** Independent Spec, Quality/Safety, and hostile reviews **explicitly deferred** per user instruction until after implementation completes.

---

## 7. Original Finding Traceability

All approved contracts remain mapped per `docs/superpowers/plans/2026-12-27-phase-4-unified-agent-execution.md`:
- **D1–D9:** Runtime-owned handle (`4.1/4.8/4.9`), global retry budgets (`4.7`), hook-free subagents (`4.9`), Option A multimodal tool results (`4.6`), single-active-turn UX (`4.10`), per-tool durable outcomes (`4.3`), D7 health split (`4.11`), stateless Responses (`4.5/4.6`), fail-closed sandbox (`4.2/4.4`).
- **R1–R6:** `FailedPreDispatch` + Migration v4 (`4.3`), post-tool rollback retirement (`4.7.1`), AppContainer gated (`4.2/4.4.2`), individual tool persistence (`4.3.3`), `Legacy` default retained pending review approval (`4.1/4.8/4.12.2`), `max_extension_events` explicit `LimitExceeded` (`4.5.2/4.12.1`).
- **A–J & P1–P8:** Preserved across Slices `4.1–4.12` (see plan traceability matrix).

---

## 8. G1–G8 & Audits A–F Verification

- **G1:** Projected-view proactive compaction at `0.82` (durable `transcript.json` untouched), base64 image exclusion, signed-reasoning & active-batch preservation, `16 KiB` head/tail excerpts, lossless-JSON cap (`4.6.4`, `4.7.4`).
- **G2:** `gateway/schema/{mod,expand,validate}.rs` bounded local `$ref`/`$defs` expansion, cycle/depth/node/byte caps, all 4 adapters wired, pre-approval validation in `mcp_call.rs`, zero `jsonschema`/`regex` deps (`4.6.3`).
- **G3:** Shared `SqliteWriter` (`MAX=128`), `PRAGMA synchronous=FULL`, zero `Mutex<SqliteStore>`, content-addressed `ArtifactStore` (`4/16/64/256 MiB`, 5-root GC, zero extra DB migration) (`4.3.5`, `4.6.4`).
- **G4:** Startup `reconcile_startup_attempts` wired via Option A in `apps/desktop/src/app/startup.rs`, idempotent `P7` triple-match, `OutcomeUnknown` preserved (`4.3.3`, `4.3.5`, `4.11.1`).
- **G5:** 10-row `RecoveryOutcome`, `max_total_attempts = 4`/cap `6`, `total_sends = 48`, Bifrost default `0` transport retries, `P4` minimum-delay `Retry-After`, `P6` `BudgetReservation`; circuit breaker deferred to Phase 8 (`4.7.2`, `4.7.3`).
- **G6:** Zero-regex PEM/AWS/JWT + exact-registry scrubbing across all 11 sites, `BlockOutbound` non-retryable stop, 12-field redacted `TraceEvent`, 14d/`64 MiB` disk prune (`4.7.4`).
- **G7:** Existing origin binding, redirect rejection & credential binding preserved; managed-backend SSRF infrastructure documented in `docs/known-gaps.md` for Phase 7.
- **G8:** Vertical integration checkpoints `V1–V9` verified in `4.8.1`, `4.9.1`, `4.10.2`, `4.11.1`.
- **Audits A–F:** `PolicyEpochGate` lock-released `cancel_no_unwind()` (`A`), `4.3` durability + `SqliteWriter` (`B`), artifact-before-T4-before-T5 order (`C`), compile-safe behavioral RED (`D`), `4.8 → 4.9` sequential execution (`E`), post-cutover unset-env verification (`F` — **deferred** until independent review approves the `Legacy -> Unified` default flip).

---

## 9. Migration v4 & Crash-Consistency Results

- Table-rebuild `MIGRATION_4_SQL` (`APP_SCHEMA_VERSION = 4`), `MIGRATION_1..3_SQL` byte-identical, `class CHECK` restored, `CHECK (dispatch_count >= 0)`, `attempt_records_exec_key_active_uniq` w/ `agent_scope` + `is_latest = 1`.
- Verified via `storage/db/tests/migration_v4.rs`, `attempt_claims.rs`, `writer_and_reconcile.rs`, and `phase4_integration::recovery_and_migrations::b1_v3_to_v4_migration_upgrade_and_rollback` + `b1_crash_injection_t0_through_t5_and_p7_reconciliation` (synthetic temp DBs only; zero real user DB touched).

---

## 10. SQLite Contention & Writer Lifecycle Results

- **0 remaining `Mutex<SqliteStore>`** across workspace; **0 remaining UI-thread `SqliteWriterHandle::exec()`** sites in `apps/desktop` (all 5 moved to background executor in `4.10.2`).
- Unified `Mutex<QueueState>+Condvar` queue (`MAX_SQLITE_WRITER_QUEUE = 128`), `state.stopped = true` under lock, non-blocking `try_release_lease` w/ bounded `pending_releases`, `synchronous = FULL`, Option A startup reconcile before `SqliteWriter::start`, gated teardown keeping SQLite alive when a worker times out past 2s.

---

## 11. Tool Execution & Permission Safety Results

- Two-pass collision-free synthetic IDs, shared `validate_tool_batch`, slot-indexed `committed_slots`, `commit_remaining_skipped` on mid-loop exits.
- Exact 6-field `ApprovalIdentity` + `args_digest`, single-use `PendingApprovalSlot`, `PolicyEpochGate` linearization, literal `bash:{cmd}` grants, `TRUSTED_APPCONTAINER_ENABLED = false`, `AllowDomains` fail-closed, `mcp_call.rs` pre-approval schema validation, T2 outside `McpSlot` lock.
- Verified by `policy_gate.rs`, `g2_pre_approval_validation.rs`, `mcp/tests/hardening.rs`, and `b1_approval_deny_revoke_none_args_digest_and_p5_linearization`.

---

## 12. Main-Agent & Subagent Integration Evidence

- Main-agent (`4.8.1`): `turn/stream/{unified, attempt_dispatch, unified_helpers}.rs`, 10/10 `unified_main_turn` tests (`V1–V5`), `gateway::client` `#[allow(dead_code)]` removed.
- Subagent (`4.9.1`): `subagent/{unified_call, legacy_call}.rs`, 9/9 `unified_subagent` tests (`V6–V8`), `PolicyRevoked` abort, wave panic `sub_id` retention, cancel/revoke before worktree creation, empty `usage: {}` → `UsageSource::Estimated`, `RunUsage::add_child_usage` propagates `estimated`, zero permits held during `bash` or child waves.

---

## 13. V1–V9 Checkpoint Results

| Checkpoint | Test / Verification | Result |
| --- | --- | --- |
| V1 | `unified_main_turn_v1_plain_streaming_and_non_streaming_without_tools` | PASS |
| V2 | `unified_main_turn_v2_single_harmless_tool_t0_through_t5` | PASS |
| V3 | `unified_main_turn_v3_multi_tool_approval_deny_and_revoke` | PASS |
| V4 | `unified_main_turn_v4_cancel_pre_dispatch_mid_stream_and_mid_tool` | PASS |
| V5 | `unified_main_turn_v5_multi_turn_canonical_replay_proactive_compaction_and_read_artifact` | PASS |
| V6 | `unified_subagent_v6_single_completes_across_all_four_apikinds_with_isolated_context` | PASS |
| V7 | `unified_subagent_v7_parallel_wave_shares_budget_ledger_and_isolates_artifacts` | PASS |
| V8 | `unified_subagent_v8_child_cancel_mid_tool_panic_outcome_unknown_and_reconciliation` | PASS |
| V9a | `RunEventBridge` + `run_state` + `phase4_lifecycle` (`4.10.1–4.10.2`, `4.12.2`) | PASS |
| V9b | D7 health, `discover_models`, bounded `managed.rs`, 8-step `shutdown.rs` (`4.11.1`) | PASS |

---

## 14. Canonical Transcript & Multimodal Verification

- `RefusalBlock` (`messages/refusal.rs`) handled explicitly across all 4 adapters + `conversation.rs` + `compatibility.rs` (zero silent `_ => {}`).
- `canonical_blocks` reader precedence (`canonical_blocks` → `output_blocks` → flat) and additive persistence across all 5 production assistant writers with `served_connection_id` provenance (`P1`).
- `ToolResultContent` Option A (`messages/tool_result.rs`): legacy bare-string compat, Gemini 3+ gating, `P8` OpenAI Chat partial/typed error, reconciled caps (`256 KiB` text, `≤ 16` parts, `≤ 4` images, `≤ 1 MiB` decoded, `≤ 6 MiB` wire/turn, `8 MiB` outbound body), `validate.rs` multimodal checks.

---

## 15. Context Compaction & Artifact Verification

- Projected-view proactive compaction at `0.82` (`0.50..=0.95`) leaves `transcript.json` byte-identical, excludes base64 images from `chars.div_ceil(4)`, subtracts overheads, protects active tool batches & signed reasoning, honors `CancelObserver`, and charges `RunRecoveryBudget.compactions` (`max=3`).
- `ArtifactStore` (`4/16/64/256 MiB`, `cap_std::fs::Dir`, symlink/reparse rejection, `sha256` verification, `OwnershipIndex`, 5-root ref-aware GC, `16 KiB` head/tail excerpts, lossless-JSON cap). `READ_ARTIFACT_LIVE_ENABLED` remains `false` for default live advertising while G6 scrubbing is wired on `put`/`read_text_range`.

---

## 16. Recovery, Cancellation & Retry-Budget Verification

- Strict context-overflow & reasoning classifiers; zero automatic post-tool `revert_from_backup` callers in `turn/`.
- `LogicalRequestPolicy` (`max_total_attempts = 4`, hard cap `6`, `SelfHostedGateway` transport retries `0`, BYOK `≤ 2`, `max_retry_after = 30s`).
- `Retry-After` integer + RFC 9110 IMF-fixdate minimum-delay enforcement (`P4`), deterministic `FakeClock`/`FixedJitter`, `RunRecoveryBudget` (`total_sends = 48`), `RunBudgetLedger` + RAII `BudgetReservation` (`P6` preserving `PostDispatch` uncertainty).
- All 11/11 `DecoderLimits` exact-at-cap `Ok` and cap+1 `LimitExceeded` fixtures pass (`decoder_limits_11.rs`, incl. `R6` `max_extension_events`).

---

## 17. Secret-Canary & Tracing Verification

- `config/secrets/protect.rs`: zero-regex PEM private key, AWS `AKIA`/`ASIA`, and JWT detectors + exact-value `redaction_registry` scrubbing + `SecretProtectionOutcome::{Scrubbed, BlockOutbound}` across all 11 G6 sites.
- `http.rs` scrubs before `tracing::warn!`; `GatewayError::secret_blocked` scrubs against registry + patterns.
- `TraceEvent` emits 12 numeric/metadata correlation fields with zero raw prompts, credentials, args, results, or base64; `prune_log_dir` enforces 14d retention and `64 MiB` disk cap (export cap `16 MiB`).
- Documented limitation: `MIN_EXACT_SCRUB_LEN = 6` (shorter credentials are not guaranteed caught by exact-value scrub).

---

## 18. Bounded GPUI Event-Delivery Verification

- `RunEventBridge`: `128` control items, `64 KiB` coalescing cap, `4 MiB` per-run / `16 MiB` app-wide byte caps, display-only `ToolUpdate` truncation, dedicated `approval` and once-delivered `terminal` slots, `Condvar` unblock on `close()`.
- Desktop `run_state/{mod,apply}.rs`: 4-factor `Finished` fence, `Session::apply_run_usage` (`MAX_APPLIED_RUN_IDS = 200`), `(session_id, run_id)`-scoped hooks, `pending_session_op` guarding session/checkpoint actions with 5s timeout refusal, `catch_unwind` worker, `MessageEnd` background reconcile, `streaming_presentation.rs` trimmed to `798L`.

---

## 19. Pre-Cutover & Post-Cutover Results

- **Pre-cutover (current state, `ExecutionMode::Legacy` default):** **GREEN** across all checks (Section 20). `legacy_safety_invariants_gate` passes, proving selectable `Legacy` retains mandatory `4.2–4.4` safety invariants. `OPENAGENT_EXECUTION_MODE=unified` selects `Unified` cleanly for isolated testing.
- **Post-cutover (flipping `#[default]` to `Unified` + unsetting `OPENAGENT_EXECUTION_MODE`):** **DEFERRED** per explicit user instruction until independent review approval.

---

## 20. Full Workspace Test Counts & Timings

Final verification matrix (`C:\Users\bharg\.gemini\antigravity\brain\f1f9b653-2b62-4fc8-9ac7-aad784a4af3b\scratch\final-slice-4.12-gate.txt`, total duration `4m 23s`):

- `cargo check -j 1 --workspace`: **EXIT 0**
- `cargo test -j 1 --workspace` (default-parallel): **EXIT 0** — **1,038 passed; 0 failed; 2 ignored**
  - `openagent-desktop` lib: `34 passed` (0.13s)
  - `openagent-feature-chat` lib: `52 passed` (0.00s)
  - `openagent-feature-inspector` lib: `3 passed` (0.00s)
  - `openagent-feature-settings` lib: `7 passed` (0.00s)
  - `openagent-protocol` lib: `46 passed` (0.21s)
  - `openagent-runtime` lib: `780 passed; 2 ignored` (15.24s)
  - `openagent-runtime` `phase4_integration`: `17 passed` (12.69s)
  - `openagent-sandbox-windows` lib: `18 passed` (3.86s)
  - `openagent-theme` lib: `80 passed` (0.00s)
  - doc-tests (`openagent-runtime` / workspace): `1 passed` (0.01s)
- `cargo test -j 1 --workspace -- --test-threads=1` (serialized): **EXIT 0** — **1,038 passed; 0 failed; 2 ignored** (identical counts; `openagent-runtime` lib 72.37s, `phase4_integration` 49.77s, `openagent-sandbox-windows` 7.93s)

*(Ignored tests: `live_bifrost_probe_discover_and_cancel_stream` and `live_unified_bifrost_main_and_subagent_smoke`.)*

---

## 21. Strict Clippy, Formatting, Guardrail & Backend Results

- `cargo clippy -j 1 --workspace --all-targets -- -D warnings`: **EXIT 0** (zero warnings/errors)
- `powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1`: **EXIT 0** (**All 7 guardrails passed in 509ms**; `typography-check` & `motion-check` checked 119 files)
- `rustfmt --edition 2024 --check` on Phase 4 touched files: **EXIT 0** per task.
- `cargo fmt --all -- --check`: **EXIT 1** solely on **5 pre-existing unrelated dirty `features/*` files**: `features/chat/src/chat_view/composer_bar.rs`, `features/chat/src/composer/render.rs`, `features/chat/src/tool_cards/body.rs`, `features/inspector/src/inspector_view/overview.rs`, `features/settings/src/settings_view/shell.rs` (intentionally left untouched).
- `Get-Process sleep -ErrorAction SilentlyContinue`: **0 orphans**.

---

## 22. Live Bifrost Verification & Limitations

- Loopback reachability probe (1s timeout, no credentials printed): `http://127.0.0.1:8080/health` and `http://localhost:8080/health` both returned **UP (HTTP 200)**.
- `live_unified_bifrost_main_and_subagent_smoke` (`#[ignore]`, gated on `OPENAGENT_LIVE_BIFROST_SMOKE=1`) was added in `gateway/tests/client/live.rs` and compiles cleanly, **NOT executed live in this run** (kept `#[ignore]` pending authorized credentials/review).
- Isolated `cua-driver` desktop UI smoke launch was **NOT executed** (no visual redesign performed; deferred to `/qa` after review).
- **Vendor-native BYOK live verification:** **NOT VERIFIED** (Phase 8 release gate).

---

## 23. Resource & Performance Observations

- Task `4.3.4` NTFS 10-tool persistence benchmark: compact JSON **5,888 B** vs **7,805 B** (**24.6% smaller**), `p50 = 6.12 ms`, `p95 = 7.30 ms`, Windows long path `len = 226` OK.
- Bounded caps enforced: `RunEventBridge` (`128` / `4 MiB` / `16 MiB`), `MCP` (`4 MiB` frame / depth `64` / `16 MiB` aggregate), `D4` (`256 KiB` text / `≤ 16` parts / `≤ 4` images / `≤ 1 MiB` decoded / `≤ 6 MiB` wire / `8 MiB` body), `ArtifactStore` (`4/16/64/256 MiB`), `managed.rs` (`64 KiB`), logs (`14d` / `64 MiB` disk / `16 MiB` export), `SqliteWriter` (`128` queue).
- Under default-parallel load in Slice 4.10, `cancel_flag_aborts_bash_promptly` flaked once against its 1s wall-clock bound (passed in `0.14s` serialized and passed both parallel and serialized in Slice 4.12).

---

## 24. Remaining Defects, Waivers & Pending Independent Reviews

1. **Pending independent reviews (deferred per user instruction):**
   - Narrow re-review of Task **4.6.1** remediation (3I+2M fixed).
   - Independent Spec + Quality/Safety reviews for Tasks **4.6.2–4.12.2**.
2. **Deferred production cutover:** `ExecutionMode::default()` remains `Legacy` until independent review approval (then flip `#[default]` to `Unified`, unset `OPENAGENT_EXECUTION_MODE`, and run Audit F post-cutover gates).
3. **Documented pre-existing / technical limits:**
   - `gateway/accumulate.rs` is **825–826 lines** (pre-existing >800L warning; also note `split_off` order at `:192-193` before `charge_content_block`).
   - `gateway/client/error.rs`: redacted `Debug` on `retry_after_raw` & preserving `bytes_received` on `parse_completion_payload` failure (`runner/complete.rs:41-42`).
   - `compatibility.rs` `model_id == None` strictness left unchanged pending update of `round_trip.rs` lines 155–267.
   - `mcp/http.rs` blocking `reqwest::blocking` calls cannot abort mid-flight until Phase 6 (`shutdown_all` uses `try_lock()`).
   - `I15` blocking reader-thread leak waived on `Legacy`-only path until Phase 6.
   - `MIN_EXACT_SCRUB_LEN = 6` in exact-value secret scrubber.
   - `jsonschema`/`regex` crates intentionally absent (`pattern` and unsupported schema keywords fail closed).
   - 5 untouched pre-existing dirty `features/*` files fail `cargo fmt --all -- --check`.
   - `READ_ARTIFACT_LIVE_ENABLED` remains `false` (internal/test path wired & G6-scrubbed).

---

## 25. Phase 5–8 Carry-Forwards

- **Phase 5:** `billed_usage` / pricing / cache-rate schema redesign, advanced tokenizer accuracy & context optimization.
- **Phase 6:** Legacy execution/transport stack retirement (including `reqwest::blocking` MCP HTTP & `I15` waiver).
- **Phase 7:** Full managed-backend SSRF infrastructure (all 12 `G7` requirements in `docs/known-gaps.md`), skill `allowed_tools` enforcement.
- **Phase 8:** Production certification, circuit breaker evaluation, authenticated third-party MCP interop, extended crash/reboot stress tests, direct vendor-native BYOK live verification.

---

## 26. Dependency, Database, Docker, Credential, User-Data & Git Scope Confirmation

- **Cargo dependencies:** `git diff --stat -- "*Cargo.toml" "*Cargo.lock"` is **empty** (zero new dependencies).
- **`unsafe` code:** Zero `unsafe` outside `crates/openagent-sandbox-windows`.
- **Databases & user data:** Migration v4 and crash-recovery tests ran exclusively on isolated temporary synthetic databases; zero real user DB, transcript, keychain, or session data modified.
- **Docker / Bifrost / credentials:** Zero modifications (read-only HTTP `/health` loopback probe only; zero secrets logged or committed).
- **Git:** Branch `main` at `a9b38db`, single worktree `D:/craft/code-desktop`; zero commits, branches, worktrees, resets, cleans, or destructive operations; pre-existing dirty tree preserved.
