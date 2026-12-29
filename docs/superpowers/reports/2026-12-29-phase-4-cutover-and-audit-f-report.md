# Phase 4 — Controlled `Unified` Default Cutover and Audit F Report

- **Date:** 2026-12-29
- **Workspace:** `D:\craft\code-desktop` (branch `main`, HEAD `a9b38db`, single worktree, pre-existing dirty tree preserved)
- **Prior Baseline:** [`2026-12-28-phase-4-remediation-and-independent-rereview-report.md`](2026-12-28-phase-4-remediation-and-independent-rereview-report.md) (`APPROVED WITH MINOR FINDINGS`, 1,107 passed, 0 failed, 2 ignored, `ExecutionMode::default() == Legacy`)
- **Final Execution Mode Default:** **`ExecutionMode::Unified`** (`crates/openagent-runtime/src/gateway/handle.rs:33-41`)
- **Explicit Rollback:** `OPENAGENT_EXECUTION_MODE=legacy` (trimmed, ASCII case-insensitive)

---

## 1. Executive Verdict

# **Final Verdict: `CUTOVER PASS WITH MINOR FINDINGS`**

Controlled cutover from `ExecutionMode::Legacy` to **`ExecutionMode::Unified`** succeeded cleanly with **0 Critical** and **0 Important** findings open across all **4 fresh independent cutover review tracks (A, B, C v2, D)**. Audit F executed with `OPENAGENT_EXECUTION_MODE` genuinely unset (`OUTER_ENV_IS_NULL=True`), proving default-selected `Unified` execution across streaming, non-streaming, fail-closed missing-handle, approval denial, SQLite durability, `read_artifact` advertising, subagent execution, and clean runtime shutdown — alongside separately verified explicit `OPENAGENT_EXECUTION_MODE=legacy` rollback and all 8/8 Legacy safety invariants.

---

## 2. Pre-Cutover Safety Findings and Dispositions

| Observation | Disposition | Evidence |
| --- | --- | --- |
| Legacy blocking `scrub_with_key` (`gateway/discovery.rs:88-93`, `gateway/transport/stream.rs:48-53`) | **FIXED (narrow)** — both now delegate to `scrub_text_with_registry` | Verified by Cutover Track B (`PASS`). |
| Short registered credentials & JSON protocol-enum preservation (`config/secrets/protect.rs`) | **SAFE (Minor note)** — `>= 6` char secrets, pattern detectors, and crypto-meta checks (`1..=5` chars -> `BlockOutbound`) remain enforced; `SkipForEnumKey` affects only `4..=5` char values under the 12 protocol-enum keys (noted for future scalar-leaf tightening). | Verified by Cutover Track B (`PASS`). |
| `LocalStore::add_checkpoint` persistence failure rollback (`storage/store/sessions.rs:167-185`) | **FIXED (TDD)** — snapshots `prev = self.data.checkpoints.clone()` and restores on `save()` error | RED (`[cp-bad, cp-orig]` vs `[cp-orig]`) -> GREEN (`STORE_GREEN_EXIT=0`). |
| Checkpoint & session mutations bypassing `StoreWriter` | **FIXED (narrow)** — both `add_checkpoint_with_snapshot` sites (`checkpoints.rs:76-86,413-431`) and all 4 session mutations (`sessions.rs:117-127,135-147,155-190,356-390`) now gate through `store_writer.write_with(...)`. | Verified by Cutover Tracks B & C v2 (`PASS`). |
| `store_writer.flush()` return value ignored (`apps/desktop/src/app/shutdown.rs:325-336`) | **FIXED (Track C catch + TDD)** — `!flush()` now calls `gate_on_timeout()`, sets `store_writer_gated = true`, retains `sqlite_writer`, and skips `sqlite_joined`. | New test `shutdown_gates_and_retains_sqlite_when_store_writer_flush_times_out` GREEN; Track C v2 `PASS`. |
| `ToolCallComplete` accumulator mutation before limit validation (`gateway/accumulate.rs:413-462`) | **SAFE (Minor note)** — stream decoders abort on `Err(DecodeError::Protocol)` and block tool execution; `slot.*` and `blocks` remain untouched on identity mismatch. | Verified by Cutover Track B (`PASS`). |
| Worker timeout & shutdown tracking (`run_state.rs`, `sessions.rs`, `checkpoints.rs`) | **SAFE (fail-closed)** — `WaitStatus`/`WorkerWaitSignal` fails closed on `TimedOut` and panic `Disconnected`. | Verified by Cutover Track C (`PASS`). |
| Migration rollback secondary errors (`migrations.rs:518-555`, `storage/db/mod.rs:144-156`) | **SAFE (Minor note)** — returns `Err(SqliteError::BackupFailed)` preserving both errors; pre-migration backup stays intact; app fails closed. | Verified by Cutover Track B (`PASS`). |

All pre-cutover gates confirmed: Unified main/subagent paths wired, no mandatory feature disabled (`READ_ARTIFACT_LIVE_ENABLED = true`), V1–V9 passing, 8/8 Legacy safety invariants passing, managed backend restricted to dev scope, no expansion of deferrals.

---

## 3. Exact Default-Selection Changes

1. **`crates/openagent-runtime/src/gateway/handle.rs:30-63`:**
   - Flipped `#[default]` from `Legacy` to **`Unified`**.
   - Updated `ExecutionMode::from_env_value(raw)` to explicitly return `Self::Legacy` for trimmed ASCII case-insensitive `"legacy"`, `Self::Unified` for `"unified"`, and `Self::default()` (`Unified`) for `None`, empty, whitespace, or unrecognized values.
   - Updated doc comments on `EXECUTION_MODE_ENV`, `ExecutionMode`, and `from_env_value`.
2. **`apps/desktop/src/app/turn.rs:480-483`:**
   - Replaced `.map_or(ExecutionMode::Legacy, GatewayRuntimeHandle::execution_mode)` with `.map_or_else(ExecutionMode::default, GatewayRuntimeHandle::execution_mode)`, eliminating the hidden `Legacy` fallback when `gateway_handle` is `None`.
3. **`crates/openagent-runtime/src/session/freehand/config.rs:110`:**
   - Updated doc comment to `(defaults to unified)`.
4. **Updated 4 obsolete pre-cutover test assertions (zero safety assertions weakened):**
   - `crates/openagent-runtime/tests/phase4_integration/legacy_safety.rs:133-157`
   - `crates/openagent-runtime/tests/phase4_integration/gateway_loops.rs:105`
   - `crates/openagent-runtime/src/session/freehand/tests/unified_main_turn.rs:126`
   - `crates/openagent-runtime/src/session/freehand/tests/unified_subagent.rs:15`
5. **Added Audit F integration module:**
   - `crates/openagent-runtime/tests/phase4_integration/audit_f.rs` (wired in `crates/openagent-runtime/tests/phase4_integration.rs`).

---

## 4. Execution-Mode Resolution Matrix

| Path / Input | Resolved Mode | Behavior |
| --- | --- | --- |
| `ExecutionMode::default()` | **`Unified`** | Default across runtime & config structs |
| `OPENAGENT_EXECUTION_MODE` unset (`None`) | **`Unified`** | Default production startup |
| `OPENAGENT_EXECUTION_MODE=""` / `"   "` / `"unexpected"` | **`Unified`** | Safe default (`Self::default()`) |
| `OPENAGENT_EXECUTION_MODE="unified"` / `" UNIFIED "` | **`Unified`** | Explicit Unified |
| `OPENAGENT_EXECUTION_MODE="legacy"` / `" LEGACY "` | **`Legacy`** | Explicit rollback only (until Phase 6) |
| `apps/desktop/src/app/bootstrap.rs:47-57` | `from_env()` | Read once at startup; stored immutably in `GatewayRuntimeHandle` |
| `apps/desktop/src/app/turn.rs:480-483,514-518` | `handle.execution_mode()` or `default()` | Zero hidden `Legacy` fallback; fails closed if handle missing |
| `session/freehand/turn/mod.rs:127-131` | Snapshotted `config.execution_mode` | Dispatches immediately to `run_unified_turn`; legacy branch unreachable |
| `session/freehand/subagent/runner.rs:79-97,284-318` | Snapshotted `ctx.parent.execution_mode` | Dispatches strictly to `execute_unified_subagent_turn`; fails closed if handle missing |
| Mid-run env/config change | Unchanged | Active run keeps its immutable snapshot; zero fallback to `Legacy` |

*(Minor Track A observation: if `OPENAGENT_EXECUTION_MODE=legacy` is set and `GatewayRuntimeHandle::start` itself fails, `gateway_handle` is `None` so `turn.rs:483` fails closed as `Unified` rather than silently spawning `Legacy`.)*

---

## 5. Audit F Requirement-by-Requirement Evidence (`OPENAGENT_EXECUTION_MODE` Unset)

Executed in `crates/openagent-runtime/tests/phase4_integration/audit_f.rs` with `OUTER_ENV_IS_NULL=True` (`default_env_handle()` asserts `var_os(EXECUTION_MODE_ENV).is_none()` and never manually sets `ExecutionMode::Unified`):

| Requirement | Proof | Status |
| --- | --- | --- |
| Env unset defaults to `Unified` | `audit_f_unset_env_defaults_to_unified_and_allows_explicit_legacy_rollback` | **PASS** |
| Explicit `"legacy"` / `" LEGACY "` rollback | Same test + separate `OPENAGENT_EXECUTION_MODE=legacy` `legacy_safety_invariants_gate` run (`LEGACY_ENV_EXIT=0`) | **PASS** |
| Zero fallback to legacy HTTP on missing handle | `reqs.is_empty()`, `!ok`, error `"requires a GatewayRuntimeHandle"` | **PASS** |
| Main-agent streaming (`Unified`, Responses `store: false`) | `reqs.len() == 2`, `reqs[0]["store"] == false`, `ok == true` | **PASS** |
| Main-agent non-streaming (`complete_with_partial`) | `reqs.len() == 1`, `reqs[0]["stream"] == false`, `ok == true` | **PASS** |
| Subagent execution (`spawn_subagent` `read_only`) | `reqs.len() == 3`, `reqs[1]["stream"] == false`, `ok == true` | **PASS** |
| `read_artifact` advertised on wire | Present in `reqs[0]["tools"]` | **PASS** |
| Approval denial | `PermissionDecision::Deny` in `PermissionMode::Ask`; `!ran`, `ok == true` | **PASS** |
| Durable SQLite attempt ledger & transcript | `attempts.len() == 1`, `AttemptState::Confirmed`, `role: "tool"` in `transcript.json` | **PASS** |
| Clean runtime handle shutdown | `handle.shutdown(5s) == true` | **PASS** |
| Additional cross-cutting suites (V1–V9, bash, MCP, revocation, cancel, canonical replay, compaction, retry/fallback budgets, artifact spill/`read_artifact`, session/checkpoint fencing, `RunEventBridge`, ordered shutdown, `DecoderLimits` 11/11) | Verified across `PARALLEL 1/2/3` and `SERIALIZED` (`1,111/0/2` each) | **PASS** |

---

## 6. Main-Agent and Subagent Production-Path Verification

Both main-agent (`turn/stream/unified.rs`) and subagent (`subagent/unified_call.rs`) execute exclusively through `GatewayRuntimeHandle` / `GatewayClient` (`stream_with_partial` / `complete_with_partial`). Non-test grep confirms zero references to `execute_legacy_subagent_turn`, `open_openai_stream`, `run_gateway_stream`, or `reqwest::blocking` inside `Unified` paths.

---

## 7. Explicit Legacy Rollback Verification

Executed separately with `OPENAGENT_EXECUTION_MODE=legacy` (`cutover-audit-f-gates.txt`, `LEGACY_ENV_EXIT=0`):
- `legacy_safety_invariants_gate`: **1/1 passed** verifying all **8/8** safety invariants (mode matrix, fail-closed `auth_header`, post-tool `revert_from_backup` retired, 6-field approval identity, `PolicyEpochGate` revocation, `AttemptRecord` v4 + T0–T5 across reopen, Legacy MCP timeout/EOF/`Content-Length` safety, Legacy Windows Job Object tree-kill).

---

## 8. Complete RED / GREEN Evidence

- **`add_checkpoint_rolls_back_in_memory_state_on_save_error`:**
  - **RED** (`task-574`): `assertion left == right failed` (`left: [cp-bad, cp-orig], right: [cp-orig]`).
  - **GREEN** (`cutover-audit-f-gates.txt`): `STORE_GREEN_EXIT=0`.
- **`audit_f_unset_env_defaults_to_unified_and_allows_explicit_legacy_rollback`:**
  - **RED** (`task-586`, pre-cutover): `assertion left == right failed (left: Legacy, right: Unified)`.
  - **GREEN** (`cutover-final-gates.txt`): `AUDITF_EXIT=0`.
- **`audit_f_default_unified_streaming_non_streaming_fail_closed_and_subagent`:**
  - **RED** (`task-586`, pre-cutover): `left: Legacy, right: Unified`.
  - **Mid-run fixture fix** (`cutover-audit-f-gates.txt`): `reqs.len()` was `1` instead of `2` because the Responses SSE fixture omitted `response.function_call_arguments.done` (safety guard correctly blocked the incomplete tool call).
  - **GREEN** (`cutover-final-gates.txt`): `AUDITF_EXIT=0` (2/2 passed).
- **`shutdown_gates_and_retains_sqlite_when_store_writer_flush_times_out`:**
  - **GREEN** (`cutover-final-gates.txt`): `DESKTOP_EXIT=0` (43/43 passed).

---

## 9. Full Verification Results

| Gate | Log | Exit | Exact Result |
| --- | --- | --- | --- |
| `cargo check -j 1 --workspace` | `cutover-audit-f-gates.txt` | **0** | Clean compile |
| `cargo fmt --all -- --check` | `cutover-final-gates.txt` | **0** | Clean (`FMT_EXIT=0`) |
| `cargo clippy -j 1 --workspace --all-targets -- -D warnings` | `cutover-final-gates.txt` | **0** | Zero warnings/errors |
| `scripts/guardrails.ps1` | `cutover-audit-f-gates.txt` | **0** | **7/7 PASS** *(re-run after report writes below)* |
| `backend/`: `node --test test/*.test.mjs` | `cutover-audit-f-gates.txt` | **0** | **3 passed, 0 failed, 0 skipped** |
| `OPENAGENT_EXECUTION_MODE=legacy` `legacy_safety_invariants_gate` | `cutover-audit-f-gates.txt` | **0** | **1/1 PASS (8/8 invariants)** |
| `audit_f_` (env unset) | `cutover-final-gates.txt` | **0** | **2/2 PASS** |
| `openagent-desktop --lib` | `cutover-final-gates.txt` | **0** | **43/43 PASS** |
| `cargo test -j 1 --workspace` (PARALLEL 1) | `cutover-final-gates.txt` | **0** | **1,111 passed; 0 failed; 2 ignored** (`1m 17.95s`) |
| `cargo test -j 1 --workspace` (PARALLEL 2) | `cutover-final-gates.txt` | **0** | **1,111 passed; 0 failed; 2 ignored** (`1m 02.89s`) |
| `cargo test -j 1 --workspace` (PARALLEL 3) | `cutover-final-gates.txt` | **0** | **1,111 passed; 0 failed; 2 ignored** (`1m 04.30s`) |
| `cargo test -j 1 --workspace -- --test-threads=1` (SERIALIZED) | `cutover-final-gates.txt` | **0** | **1,111 passed; 0 failed; 2 ignored** (`3m 21.49s`) |
| Per-binary counts (all 4 runs) | `cutover-final-gates.txt` | — | `desktop` 43, `chat` 52, `inspector` 3, `settings` 7, `workspace` 0, `protocol` 47, `runtime` lib 841+2ign, `phase4_integration` 19, `sandbox-windows` 18, `theme` 80, doc-test 1 |
| Orphan processes (`bash`/`sleep`) | `cutover-final-gates.txt` | **0** | `ORPHANS=0` |
| `git diff --stat -- "*Cargo.toml" "*Cargo.lock"` | `cutover-audit-f-gates.txt` | **0** | Empty diff |

---

## 10. Four Independent Review Results

| Track | Scope | Verdict | Counts (C / I / M) |
| --- | --- | --- | --- |
| **A** | Default-mode resolution, runtime integration & absence of hidden `Legacy` fallback | **`PASS`** | 0 / 0 / 2 |
| **B** | Security, permission enforcement, durable execution & reconciliation | **`PASS`** | 0 / 0 / 4 |
| **C v2** | Desktop lifecycle, cancellation, worker fencing & shutdown *(post-fix)* | **`PASS`** | 0 / 0 / 2 |
| **D** | Audit F evidence, regression quality & release gates | **`PASS`** | 0 / 0 / 5 |

*(All Minor items are non-blocking: `legacy` rollback + failed runtime start fails closed to `Unified`; dated `gateway_handle` doc comment; `SkipForEnumKey` recursion on nested objects under the 12 enum keys; `ToolCallComplete` accounting-before-identity; `restore_backup` post-rename check detail; `shutdown_gates_and_retains_sqlite_when_store_writer_flush_times_out` omitting `!is_stopped()` direct assert; silent `Ok(false)` on rename/pin/archive during shutdown; `audit_f.rs` step 4 comment/unused import/text asserts; `legacy_safety.rs` omitting `Some("")` already asserted in `audit_f.rs`; `cutover-audit-f-gates.txt` pre-dating the test-only `audit_f.rs` SSE fix.)*

---

## 11. Remaining Documented Limitations

- **`I15` Legacy blocking reader-thread leak:** Waived on `ExecutionMode::Legacy` rollback only until Phase 6.
- **Blocking `mcp/http.rs` cancellation (`HR2-5`):** Retires with `reqwest::blocking` in Phase 6.
- **Zero `jsonschema`/`regex` dependencies:** Fail-closed deferral (incl. `strict: true` validation/rejection).
- **Live verification boundary:** Direct vendor BYOK credentials remain unavailable (Phase 8); `OPENAGENT_LIVE_BIFROST_SMOKE=1` and isolated light/dark desktop `/qa` remain pending.
- **Phases 5–8 carry-forwards:** Unchanged from [`docs/known-gaps.md`](../../known-gaps.md).

---

## 12. Final Execution-Mode Default

**`ExecutionMode::default()` = `ExecutionMode::Unified`** (`crates/openagent-runtime/src/gateway/handle.rs:33-41`).

---

## 13. Scope Confirmation

- **Phase 5–8 / frontend redesign / new Cargo deps / schema redesign:** **NO**.
- **Real user DB / sessions / artifacts / credentials / keychain / Docker / Bifrost touched:** **NO**.
- **Git commits / branches / worktrees / resets / cleans:** **NO** (HEAD `a9b38db`, single worktree, unrelated `.spannercg/.gitignore` and `spannercg.json` deletions preserved).
- **Final live Bifrost QA / `/qa` / official Phase 4 closure / Phase 5 started:** **NO**.

---

## 14. Readiness Recommendation for Final QA

**READY for final QA.** Next user-approved steps:
1. Run `OPENAGENT_LIVE_BIFROST_SMOKE=1` against live loopback Bifrost.
2. Run isolated light/dark desktop `/qa` smoke (default unset `OPENAGENT_EXECUTION_MODE`).
3. Officially close Phase 4 and begin Phase 5.

*STOPPING cleanly here as requested. Do not start `/qa`, close Phase 4, or start Phase 5 without further approval.*
