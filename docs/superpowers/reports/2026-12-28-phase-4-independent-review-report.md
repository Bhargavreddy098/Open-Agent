# Phase 4 — Comprehensive Independent Hostile Implementation Review Report

- **Date:** 2026-12-28
- **Workspace:** `D:\craft\code-desktop` (branch `main`, HEAD `a9b38db`, single worktree, pre-existing dirty tree preserved)
- **Mode:** Strictly READ-ONLY independent hostile review (zero source, test, formatting, dependency, migration, credential, Docker/Bifrost, or git-state changes)
- **Review Coverage:** 8 fresh independent hostile review subagents (Tracks A–H) + direct coordinator cross-verification against live source + fresh read-only verification runs (`cargo check`, `cargo test` parallel & serialized, `cargo clippy -D warnings`, `cargo fmt --check`, all 7 guardrails, `backend/` Node tests, 10× repeated `cancel_flag_aborts_bash_promptly`)
- **Review Tooling Disclosure:** Read `/review` (`C:\Users\bharg\.agents\skills\review\SKILL.md`), `rust-code-review`, and `code-review-and-quality` skills. `gstack` runtime helper scripts (`gstack-skill-start`, `gstack-review-log`, `gstack-gate-diff`, Aside) remain unavailable on Windows (degraded mode — executed full multi-track independent hostile review directly). `cua-driver` desktop UI launch and live authenticated Bifrost/vendor-native BYOK calls were **not** executed during this read-only review.
- **Note on Prior Report Errata:** [`2026-12-27-phase-4-implementation-report.md`](2026-12-27-phase-4-implementation-report.md) contained three factual inaccuracies caught by this review: (1) it described the 5 `cargo fmt`-failing `features/*` files as "pre-existing dirty", whereas all 5 are **clean/committed in HEAD `a9b38db`**; (2) it reported "259 entries" and "zero deleted files", whereas `git status --porcelain` shows **260 entries** (`203` modified, `54` untracked, **`3` deleted**: `.spannercg/.gitignore`, `crates/openagent-runtime/src/gateway/schema.rs` [moved to `gateway/schema/`], `spannercg.json`); (3) it listed `EXCERPT_HEAD_BYTES`/`EXCERPT_TAIL_BYTES` as `16 KiB` head / `16 KiB` tail, whereas `artifacts/types.rs:19-21` defines **`8 KiB` head / `8 KiB` tail** (`16 KiB` total).

---

## 1. Executive Verdict

# **Final Verdict: `CHANGES REQUIRED`**

**Production cutover (`ExecutionMode::default()` → `Unified`) is NOT APPROVED.** Keep `ExecutionMode::default() == ExecutionMode::Legacy` until the Critical and Important remediation batches in §24 are implemented, regression-tested, and independently re-reviewed.

Phase 4's core architecture is substantially sound and genuinely wired: `GatewayRuntimeHandle` isolates Tokio/`reqwest` cleanly with zero leaked `Arc<AtomicBool>` or `unsafe` outside `openagent-sandbox-windows`; both main-agent and subagent `Unified` modes truly invoke `GatewayClient`; Migration v4 table-rebuild preserves `MIGRATION_1..3_SQL` byte-identically; `SqliteWriter` eliminates all `Arc<Mutex<SqliteStore>>` occurrences with `PRAGMA synchronous = FULL`; all 11/11 `DecoderLimits` have exact-limit and over-limit behavioral fixtures; `openagent-sandbox-windows` `unsafe` blocks passed full audit; and all 1,038 workspace tests + 3 backend tests pass cleanly.

However, **8 independent hostile tracks surfaced 4 CRITICAL and 33 IMPORTANT verified findings** (after deduplication and direct source cross-checks) affecting mandatory correctness, durability, secret isolation, budget accounting, permission revocation, and desktop crash safety — including:
- **4 CRITICAL:**
  1. `CRIT-1`: Subagent reactive compaction is a silent no-op burning budget; main-agent reactive compaction swallows `Err` and resends uncompacted payloads.
  2. `CRIT-2`: `BudgetReservation::mark_dispatched()` fires pre-admission and the `dispatched` heuristic permanently leaks pre-wire failures into `outstanding_uncertain_tokens`.
  3. `CRIT-3`: `delete_session` and `restore_checkpoint` discard timed-out worker `Receiver<()>` handles, allowing a second attempt and shutdown to destroy files/DB underneath a live hung worker.
  4. `CRIT-4`: `protect_outbound_text` computes `redacted_count` via `[REDACTED]` marker-count delta, allowing raw PEM/secret material containing `[REDACTED]` to bypass the final outbound wire gate (`runner/mod.rs:254-268`).
- Key **IMPORTANT** blockers include `READ_ARTIFACT_LIVE_ENABLED = false` violating Tasks `4.7.4`/`4.8.1`/`V5`, `compatibility.rs` failing open on `model_id == None`, `turn.rs:105-112` falling back `connection_id` to `provider.id`, unwired `PolicyEpochHandle::register_if_current`, post-T2 bash and `read_artifact` cancels downgraded to `CancelledBeforeDispatch`, missing pre-`PostToolUse`/`OnTurnEnd`/`PlanUpdate` policy-generation re-checks, MCP T2 committed before `call_tool_typed`, WAL-present corrupt DB mutating PRAGMAs before integrity check, `strip_reasoning_content_from_transcript` leaving `output_blocks` reasoning intact, `strict: true` forwarded unverified, `source_kind` pinned to `target_specs[0]` across fallbacks, `http.rs:146-155` unbounded truncate-before-scrub, `retry_after_raw` unredacted `Debug`, telemetry symlink/prefix/truncate-before-redact defects, `accumulate.rs` `split_off` before limit check (+826L), and incomplete `legacy_safety_invariants_gate`.

---

## 2. Eight Independent Review Track Results

| Track | Scope | Verdict | Counts (C / I / M / Info) | Key Highlight |
| --- | --- | --- | --- | --- |
| **A** | Runtime architecture & provider integration | **CHANGES REQUIRED** | 0 / 7 / 4 / 4 | `complete.rs` drops `bytes_received`/`omitted_blocks`; `compatibility.rs` fails open on `model_id == None`; `turn.rs:105` falls back `connection_id` to `provider.id`; `PolicyEpochHandle::register_if_current` unwired. |
| **B** | Durable execution, SQLite & crash consistency | **CHANGES REQUIRED** | 0 / 6 / 5 / 5 | `batch.rs` swallows `commit_remaining_skipped` & downgrades post-T2 bash cancel; `read_artifact` cancel drops `AttemptClaim`; subagent T2 runs before policy/lease; `startup.rs:70` passes `&[]` `artifact_refs`; WAL-present corrupt DB runs PRAGMAs before integrity check. |
| **C** | Tool execution, permissions, MCP & Windows safety | **CHANGES REQUIRED** | 0 / 4 / 6 / 3 | All `openagent-sandbox-windows` `unsafe` blocks **PASS**; MCP T2 committed before `call_tool_typed`; missing pre-`PostToolUse`/`OnTurnEnd`/`PlanUpdate` re-checks; `git.rs`/`probe_stdio_server`/`hooks.rs` hardcode trusted/host. |
| **D** | Canonical transcript, multimodal, schemas & artifacts | **CHANGES REQUIRED** | 0 / 5 / 5 / 4 | `READ_ARTIFACT_LIVE_ENABLED = false` violates Tasks 4.7.4/4.8.1/V5; `strip_reasoning_content_from_transcript` leaves `output_blocks` reasoning; `ArtifactStore` passes `extra_secrets = &[]`; `strict: true` passed through; `convert.rs` array parity gaps. |
| **E** | Recovery, budgets & context engineering | **CHANGES REQUIRED** | 2 / 4 / 5 / 0 | Subagent reactive compaction no-op / main swallows `Err`; `mark_dispatched()` fires pre-admission leaking uncertain tokens; `source_kind` pinned to `target_specs[0]`; `new_budget_ledger` bypasses SQLite `billed_usage` floor; `DEFAULT_MAX_FALLBACKS = 4`. |
| **F** | Secrets, transport security & bounded resources | **CHANGES REQUIRED** | 1* / 7 / 5 / 0 | *Coordinator elevated `protect.rs` `redacted_count` marker-delta bypass to **CRITICAL** (`CRIT-4`). `http.rs` unbounded truncate-before-scrub; global-registry bypasses; `retry_after_raw` `Debug`; `accumulate.rs` `split_off` + 826L; telemetry symlink/prefix/truncate-before-redact. |
| **G** | Desktop event bridge, concurrency & lifecycle | **CHANGES REQUIRED** | 1 / 5 / 5 / 3 | `delete_session`/`restore_checkpoint` drop hung worker `Receiver<()>` on timeout; panic misses `cancel_no_unwind()` + oversized control item breaks relay loop; `done_tx` before `drop(lease_guard)`; UI-thread I/O + `set_messages` rollback; `StoreWriter::flush` ignores timeout; uncancellable managed sync. |
| **H** | Integration evidence, test quality & release gates | **CHANGES REQUIRED** | 0 / 5 / 3 / 4 | `legacy_safety_invariants_gate` covers 6/8 invariants; V5 `read_artifact` uses `#[cfg(test)]` backdoor; `cancel_flag_aborts_bash_promptly` sleep-only timing race; stale `docs/known-gaps.md`; 5 committed `features/*` files fail `cargo fmt`. |

*(Raw track counts sum to 4C/43I before deduplication; §7 records exact cross-track merges resulting in **4 CRITICAL, 33 IMPORTANT** unique actionable findings.)*

---

## 3. Critical Findings (4)

### `CRIT-1` — Subagent reactive compaction is a silent no-op; main-agent reactive compaction silently swallows `Err` and resends uncompacted payloads
- **Severity:** CRITICAL
- **Source:** `crates/openagent-runtime/src/session/freehand/subagent/unified_call.rs:140-156`, `crates/openagent-runtime/src/session/freehand/turn/stream/unified_helpers.rs:247-255`
- **Verbatim code:**
  - `unified_helpers.rs:247-255`:
    ```rust
    if attempt_ctx.compacted
        && let Ok((compacted, _, _)) = crate::context::compact_preserving_protected(
            &working,
            EMERGENCY_COMPACT_KEEP_RECENT,
            ctx.secret_values_owned,
        )
    {
        working = compacted;
    }
    ```
  - `unified_call.rs:140-155`: `compile_subagent_attempt` never reads `attempt_ctx.compacted`.
- **Root cause:** `RecoveryCoordinator` selects `CompactAndResend` and consumes `run_budget.compactions`, `run_budget.total_sends`, and `request_budget.attempts_used` before calling `compile`. Subagents ignore `attempt_ctx.compacted` entirely; main-agent ignores `Err(_)` and skips `cancel`, `validate_transcript`, and `guard_compacted_transcript`.
- **Failure scenario:** HTTP 400/422 `context_length_exceeded` triggers up to 3 wasted identical resends burning both `compactions` and `total_sends` with zero payload reduction.
- **Violated contract:** `G1`, `G5`, reactive compaction recovery, `RunRecoveryBudget.compactions` integrity.
- **Proposed correction:** Implement `attempt_ctx.compacted` in `compile_subagent_attempt` using `build_compacted_projection` (with `cancel`, `validate_transcript`, and `guard_compaction_candidate`). In `compile_attempt_request`, fail closed (`Err(AttemptError::Compile(...))` or non-compactable signal before consuming budget) when compaction fails or does not shrink the request.
- **Required regression test:** Mock HTTP 400 `context_length_exceeded` on (a) subagent Unified call verifying the 2nd request body is smaller/summarized, and (b) uncompactable transcript verifying zero duplicate resend and unspent compaction budget.

### `CRIT-2` — `BudgetReservation::mark_dispatched()` fires pre-admission; `dispatched` heuristic leaks pre-wire failures into `outstanding_uncertain_tokens`
- **Severity:** CRITICAL
- **Source:** `crates/openagent-runtime/src/session/freehand/turn/stream/unified.rs:395-403`, `crates/openagent-runtime/src/session/freehand/subagent/unified_call.rs:254-258, 365-369`, `crates/openagent-runtime/src/session/freehand/turn/stream/attempt_dispatch.rs:322-326`, `crates/openagent-runtime/src/gateway/client/runner/mod.rs:235-305`
- **Verbatim code:**
  - `unified.rs:400-402`:
    ```rust
    if let Some(compiled) = sc.compiled.as_mut() {
        compiled.reservation.mark_dispatched();
    }
    ```
  - `attempt_dispatch.rs:322-325` (duplicated at `unified_call.rs:254-258`):
    ```rust
    let dispatched = !matches!(
        failure.error,
        GatewayError::Endpoint(_) | GatewayError::Credential(_) | GatewayError::SecretBlocked(_)
    );
    ```
- **Root cause:** `mark_dispatched()` runs inside `RecoveryCoordinator`'s `pre_send` closure *before* admission semaphore wait, JSON serialization, `MAX_OUTBOUND_REQUEST_BYTES` rejection, or socket write. `Overloaded`, `Timeout(Admission)`, `SinkClosed`, pre-wire `Cancelled`/`Shutdown`, and pre-wire `Protocol` all evaluate `dispatched == true`.
- **Failure scenario:** Repeated admission overload or pre-wire cancellations permanently shift `estimated_tokens` into `outstanding_uncertain_tokens` until `RunBudgetLedger::reserve` rejects every subsequent request with `BudgetExceeded`, and pre-wire cancels are misclassified as `CancelledPostDispatch`.
- **Violated contract:** `P6` (`PreDispatch` drop must refund 100%; `mark_dispatched()` strictly before wire send inside `send_inference_request`), `G5` rows 9a/9b.
- **Proposed correction:** Thread a pre-send callback/flag into `send_inference_request` invoked immediately prior to `send_with_deadlines`, and drive both `reservation.mark_dispatched()` and `AttemptResult::Failure { dispatched, .. }` strictly from that boolean.
- **Required regression test:** Inject `Overloaded`, `Timeout(Admission)`, pre-admission `Cancelled`, and `MAX_OUTBOUND_REQUEST_BYTES` `Protocol` error; assert `outstanding_uncertain_tokens == 0`, `reserved_tokens == 0`, and `CancelledPreDispatch` for pre-admission cancel.

### `CRIT-3` — `delete_session` and `restore_checkpoint` discard timed-out worker `Receiver<()>` handles, allowing a second attempt and shutdown to run under a live hung worker
- **Severity:** CRITICAL
- **Source:** `apps/desktop/src/app/sessions.rs:297-328`, `apps/desktop/src/app/checkpoints.rs:146-196`
- **Verbatim code:**
  - `sessions.rs:297, 312-320`:
    ```rust
    let workers = self.run_coord.take_session_workers(sid);
    ...
    match bg_res {
        Err(timeout_msg) => {
            this.report_notice(format!("Cannot delete session `{}`: {timeout_msg}", sid_owned.as_str()), cx);
        }
    ```
  - `checkpoints.rs:146, 185-194`: identical pattern dropping `workers` on `Err`.
- **Root cause:** `take_session_workers` removes `Receiver<()>` handles from `RunCoordinator::session_workers` and moves them into the background closure; on `WORKER_DONE_TIMEOUT` error, the closure drops `workers` instead of returning them to `session_workers`.
- **Failure scenario:** User clicks Delete or Restore while a worker is hung >5s. Attempt 1 refuses cleanly — **but drops the handle**. Attempt 2 sees an empty `Vec`, passes `wait_for_workers(&[], 5s) -> Ok(())`, and **wipes the session directory or overwrites `transcript.json` underneath the live worker**. On app quit, `ordered_shutdown()` sees 0 live workers and tears down `StoreWriter` + `SqliteWriter` beneath the hung worker.
- **Violated contract:** `ER-C8`, `HPE-8`, Shutdown Steps 4–6.
- **Proposed correction:** Keep receivers registered in `session_workers` (or return still-empty `Vec<Receiver<()>>` in the `Err` payload and re-insert via `register_worker_done`) until they receive `()` or disconnect.
- **Required regression test:** Block a worker past timeout, invoke `delete_session` (and separately `restore_checkpoint`), assert attempt 1 refuses, invoke attempt 2 while worker remains blocked, assert attempt 2 also refuses and `ordered_shutdown()` reports `timed_out_workers == 1`, `store_writer_gated == true`, `sqlite_kept_alive == true`.

### `CRIT-4` — `protect_outbound_text` computes `redacted_count` via `[REDACTED]` marker-count delta, allowing raw PEM/secret material containing `[REDACTED]` to bypass the outbound wire gate
- **Severity:** CRITICAL *(elevated from Track F Important during cross-review after verifying `runner/mod.rs:254-268`)*
- **Source:** `crates/openagent-runtime/src/config/secrets/protect.rs:99-105`, consumed at `crates/openagent-runtime/src/gateway/client/runner/mod.rs:254-268`, `turn/stream/unified_helpers.rs:345-348`, `subagent/unified_call.rs:201-205`
- **Verbatim code:**
  - `protect.rs:99-105`:
    ```rust
    let before_markers = text.matches(REDACTED_MARKER).count();
    let out = redact_with_values(text, &secret_refs);
    let after_markers = out.matches(REDACTED_MARKER).count();
    SecretProtectionOutcome::Scrubbed {
        text: out,
        redacted_count: after_markers.saturating_sub(before_markers),
    }
    ```
  - `runner/mod.rs:259-266`:
    ```rust
    SecretProtectionOutcome::Scrubbed { text, redacted_count } => {
        if redacted_count > 0 { text.into_bytes() } else { body_bytes }
    }
    ```
- **Root cause:** Uses marker-count delta instead of `out != text`.
- **Failure scenario:** Any PEM private key block (or secret payload) that happens to contain a literal `[REDACTED]` token collapses to a single `[REDACTED]`, producing `after_markers <= before_markers` → `redacted_count == 0` → `runner/mod.rs` sends the **original unscrubbed `body_bytes` containing the raw PEM key** straight onto the wire.
- **Violated contract:** `G6` final outbound wire gate.
- **Proposed correction:** Track `changed = out != text` (returning `redacted_count: usize::from(out != text)` at minimum, or counting exact replacements).
- **Required regression test:** Pass a PEM private key block containing literal `[REDACTED]` inside its body through `protect_outbound_text(..., false)` and through `send_inference_request`; assert `redacted_count >= 1` and neither PEM headers nor key material reach the wire.

---

## 4. Important Findings (33 Unique, Deduplicated)

| ID | Track(s) | Exact Location | Root Cause & Failure Scenario | Violated Contract | Proposed Fix & Regression Test |
| --- | --- | --- | --- | --- | --- |
| **`IMP-1`** | D, H, Coord | `artifacts/types.rs:19-21,27`, `extensions.rs:600-602`, `unified_helpers.rs:706-736`, `registry.rs:7-112`, `unified_main_turn.rs:456,474` | `READ_ARTIFACT_LIVE_ENABLED = false` leaves `read_artifact` unadvertised with stale `"pending G6 redaction wiring (Task 4.7.4)"` error; `persist_artifact_then_commit`/`build_head_tail_excerpt` have **zero production callers**; V5 uses `#[cfg(test)]` `allow_read_artifact_for_test = true` + manual `ArtifactStore::put`. Also `EXCERPT_HEAD_BYTES`/`EXCERPT_TAIL_BYTES` are **`8 KiB` each** (16 KiB total) vs spec `16 KiB` head + `16 KiB` tail. | Tasks `4.7.4` (`GRE-3`), `4.8.1`, `V5`, `G1`, `G3`, Audit C | Flip flag & register `read_artifact` in `registry.rs`, wire `persist_artifact_then_commit` + `build_head_tail_excerpt` into oversized text tool results, align `16 KiB` head/tail constants (or amend spec explicitly). Test non-override live spill + advertised read. |
| **`IMP-2`** | A | `openagent-protocol/src/messages/compatibility.rs:138-141, 338-341` | `if let Some(block_model) = block.model_id.as_deref()` skips check when `None`, failing **open** for `(None, None)` and `(None, Some("m2"))` (contradicts `target.rs:250-252` `is_sensitive_replay_compatible`). | `P1` | Require `matches!((source_model, target.model_id), (Some(a), Some(b)) if !a.trim().is_empty() && a == b)` (or document & align both helpers). Test all 5 `model_id` combos. |
| **`IMP-3`** | A, D | `apps/desktop/src/app/turn.rs:105-112` | `resolve_provider_connection_id` falls back `provider.connection_id.clone().or_else(\|\| Some(provider.id.as_str().to_owned()))`, synthesizing `connection_id` from mutable/reusable `provider.id` (and not trimming empty strings). Recreating a connection with same `id` defeats `P1` isolation. | `P1` | Return `normalize_connection_id(provider.connection_id.as_deref())` (or assign immutable UUID on connection creation). Test legacy `connection_id: None` resolves to `None`. |
| **`IMP-4`** | A | `gateway/handle.rs:656, 672` | `PolicyEpochHandle::register_if_current` / `unregister` are unwired (`#[allow(dead_code)]`); Unified HTTP streams never register tokens, so `bump_and_cancel_all()` drains an empty map. | `P5`, `Audit A` | Register `ctx.cancel_handle.token()` before dispatch in `unified.rs`/`unified_call.rs` with drop-guard unregister. Test mid-stream bump cancels registered token immediately. |
| **`IMP-5`** | A | `gateway/client/runner/complete.rs:41-42, 163-205` | All 5 error paths in `parse_completion_payload` return `GatewayCallFailure::without_partial`, losing `bytes_received` and `omitted_blocks` on invalid UTF-8/JSON/`[DONE]`/array/oversized responses. | `PartialStreamSnapshot`, `M9`, `ER-M5` | Preserve `bytes_received` and `req.compiled.omitted_blocks` via `with_partial` on all 5 error paths. Test HTTP 200 malformed bodies assert `bytes_received == body.len()`. |
| **`IMP-6`** | A | `openai_chat/decode.rs:483`, `openai_responses/completion.rs:91`, `anthropic/completion.rs:90,114`, `gemini/decode.rs:423` | All 4 non-streaming `decode_completion_json` functions pass `connection_id: None`, relying solely on caller post-patching in `gateway/mod.rs:733-743`. | `P1` defense-in-depth | Thread `connection_id: Option<&str>` directly into each completion decoder. Test direct adapter decode preserves `connection_id`. |
| **`IMP-7`** | B, C | `turn/tool/batch.rs:454,475,502,544,565,592,604,654,675` | All 9 early-exit arms swallow `commit_remaining_skipped` errors via `let _ =`. On `BashCallOutcome::Cancelled { already_committed: false }`, `slot_idx` stays `None` and gets written as `CancelledBeforeDispatch` for an **already-dispatched** command! | T4 fail-closed, accurate outcomes | Surface/propagate `commit_remaining_skipped` errors; mark `slot_idx` as `OutcomeUnknown` on post-T2 bash cancel before closing remaining slots. Test T4 fault injection on post-T2 bash cancel. |
| **`IMP-8`** | B | `turn/tool/extensions.rs:639-650, 701`; `turn/tool/batch.rs:653-661` | `read_artifact` commits T2 `Dispatched` at `:639`, then `Err(ArtifactError::Cancelled)` returns unit variant dropping `AttemptClaim`, leaving SQLite row stranded in `dispatched` and writing `CancelledBeforeDispatch` to `transcript.json`. | T0–T5, claim finalization | Carry `claim: Option<AttemptClaim>` on `ReadArtifactOutcome::Cancelled`, commit `OutcomeUnknown` for `slot_idx`, finalize T5 `OutcomeUnknown`. Test cancel post-T2. |
| **`IMP-9`** | B | `subagent/runner.rs:516-533, 570-574` | `SubagentBashOutcome::PolicyRevoked` swallows T4 write via `let _ =`; subagent T5 uses `finalize_attempt` (warn-only), skipping `PendingReconciliation`, `CrossStoreReconciliationPending`, and redispatch blocking. | `P7`, T4/T5 parity | Surface T4 write error on `PolicyRevoked`; route subagent T5 through `finalize_or_record_t5`. Test T5 failure emits notice & blocks redispatch. |
| **`IMP-10`** | B | `subagent/runner.rs:437-444`; `subagent/bash.rs:107-157` | Subagent commits `Dispatched` (`dispatch_count = 1`) **before** policy/lease checks in `subagent/bash.rs`; denied or lease-conflicted calls leave misleading `dispatched -> failed` rows. | `R1`, `AttemptState` semantics | Move `prepare_and_dispatch_attempt` immediately before exec (matching main `bash.rs`) or use `FailedPreDispatch`. Test denied/lease-conflicted subagent bash creates no `dispatch_count >= 1` row. |
| **`IMP-11`** | B | `apps/desktop/src/app/startup.rs:70` | Calls `db.reconcile_startup_attempts(&[], artifacts, now_unix_secs())` with empty `&[]` — `ArtifactMissing` can never fire during real desktop startup. | `G4`, `GRE-2`, `GRB-6` | Collect referenced `(attempt_id, artifact_id)` pairs before calling `reconcile_startup_attempts`. Test seeded missing artifact surfaces `ArtifactMissing`. |
| **`IMP-12`** | B | `crates/openagent-runtime/src/storage/db/mod.rs:106-135` | When `-wal` exists and RO open hits `SQLITE_READONLY`, execution falls through to `configure_connection(&conn, true)?` running `PRAGMA journal_mode = WAL` and `secure_delete = ON` **before** `integrity_check_conn(&conn)?`. | `G4`, `GRB-4` corrupt-DB fail-closed | Run `integrity_check_conn` (after `busy_timeout` only) before `journal_mode = WAL`/`secure_delete = ON`/DDL. Test corrupt DB + `-wal` sidecar. |
| **`IMP-13`** | C | `ext_tools/mcp_call.rs:396-489, 540-555` | Commits T2 `Dispatched` before `pool.call_tool_typed`, passing dead `\|\| Ok(())` as `on_before_dispatch`. Proven pre-write failures (`PreWriteConnect`, `PreWriteSerialize`, pre-write `Cancelled`) get misclassified as `OutcomeUnknown` (also acquires `_policy_ticket` twice). | `C4`, `HR2-5`, `ER-I11` | Separate `Prepared` from `mark_dispatched` or abort pre-write on proven `PreWrite*`/`Cancelled` when no bytes left process. Test unspawnable stdio / invalid HTTP URL with SQLite attached. |
| **`IMP-14`** | C | `turn/tool/bash.rs:269-283`, `ext_tools/mcp_call.rs:494-504`, `turn/usage_billing.rs:192-206` | `PostToolUse` (bash & MCP) and `OnTurnEnd` hooks check `hooks_active_for_trust` (stale run config) but never re-check `policy_generation_is_current` (`usage_billing.rs` skips `cancel` too). Revoked repo hooks can still execute. | `HPC-3`, `Audit A`, `P5` | Gate `PostToolUse` and `OnTurnEnd` on `!cancel && policy_generation_is_current`. Test mid-tool policy bump blocks `PostToolUse` marker. |
| **`IMP-15`** | C | `turn/tool/extensions.rs:95-110` | `execute_update_plan_call` never checks `ctx.cancel` or `policy_generation_is_current` before executing `update_plan` or emitting `AgentEvent::PlanUpdate`. | `HPC-3`, `P5` | Check cancel + `policy_generation_is_current` before exec and before `PlanUpdate`. Test mid-batch revocation suppresses `PlanUpdate`. |
| **`IMP-16`** | C | `project/git.rs:37-45`, `mcp/stdio.rs:55-68` (`mcp/probe.rs:58`), `config/agent/hooks.rs:76-80` | Hardcode `HostExecution::Allowed` / `WorkspaceTrust::trusted(0)`. Untrusted repo `.git/config` (`core.fsmonitor`/filters) or `probe_mcp_server_with_secrets` can spawn host processes on untrusted workspaces. | `D9`, `R3`, `ER-C4`/`ER-C5` | Thread `WorkspaceTrust` into `probe_mcp_server_with_secrets`/`McpStdioSession::spawn`/`run_single_hook`; disable `core.fsmonitor`/hooks on untrusted git calls. Test `Untrusted` blocks stdio probe spawn. |
| **`IMP-17`** | D | `session/freehand/compaction.rs:266-297` | `strip_reasoning_content_from_transcript` removes `reasoning_content` and `canonical_blocks` reasoning, deleting empty `canonical_blocks`, **but leaves `output_blocks` reasoning intact**. Fallback reader (`convert.rs:179`) resurrects stripped reasoning. | `Q4`, Task `4.6.1` | Strip reasoning entries from `output_blocks` (removing if empty) inside `strip_reasoning_content_from_transcript`. Test reasoning-only assistant msg yields 0 `Reasoning` blocks. |
| **`IMP-18`** | D, F | `session/freehand/artifacts/mod.rs:437, 549` | `ArtifactStore::put` and `read_text_range` pass empty `extra_secrets = &[]`, missing unregistered session/API keys (`config.api_key`, `ext.secret_snapshot`) when persisting blobs on disk. | `G6` | Thread `extra_secrets: &[String]` into `put` and `read_text_range`. Test unregistered secret passed via `extra_secrets` is redacted on disk. |
| **`IMP-19`** | D | `gateway/openai_chat.rs:312-314,368`, `openai_responses.rs:341-343,386`, `gateway/schema/mod.rs:96-113` | Both OpenAI adapters forward `"strict": true` verbatim without checking `additionalProperties: false` or full `required` compliance (OpenAI returns HTTP 400). | `G2`, Task `4.6.3` | Reject `strict: true` with `CompileError::UnsupportedSchema` when schema cannot be verified strict-compliant (or outright). Test both OpenAI adapters. |
| **`IMP-20`** | D | `gateway/transport/convert.rs:425-512` | `try_parse_multimodal_tool_result_array` drops unknown fields silently, JSON-stringifies `Blocks([Text])` (`if image_count == 0 { return None; }`), and swallows malformed multimodal arrays into placeholders. | `D4`, Option A parity | Match `ToolResultPart::deserialize` strict field checks, handle text-only `Blocks`, emit distinct diagnostic on invalid multimodal array. Test strict parity. |
| **`IMP-21`** | E | `recovery/coordinator.rs:413-520`, `unified.rs:355-363`, `unified_call.rs:314-332` | `execute_logical_request` accepts scalar `source_kind` pinned to `target_specs[0]`. `Byok -> SelfHostedGateway` grants the gateway 2 illegal transport retries; reverse denies BYOK retries. | `D2` | Pass per-target `source_kind` slice/closure keyed by `target_index`. Test mixed `Byok -> SelfHostedGateway` asserts gateway gets 1 send (0 transport retries). |
| **`IMP-22`** | E, F | `gateway/router.rs:66-70,92-95`, `gateway/client/runner/discover.rs:79-83` | `discover.rs::run_probe` reads `RETRY_AFTER` via `.get()` *after* draining body (no 128B cap, no duplicate-conflict check). Legacy `router.rs`/`handle.rs:522`/`transport/stream.rs:559` still clamp `Retry-After: 120` down to 30s instead of declining. | `P4` | Reuse `extract_retry_after_raw` before draining in `run_probe`; migrate/deprecate clamping sites. Test conflicting duplicate `Retry-After` on probe returns `None`. |
| **`IMP-23`** | E | `recovery/budgets.rs:13`, `recovery/coordinator.rs:394-403`, `turn/stream/attempt_dispatch.rs:95-99` | `DEFAULT_MAX_FALLBACKS = 4` (spec/prompt states 6); `state.total_wait` never enforced against 120s cap; non-streaming fallback targets are dispatched via `DecodeMode::Complete` instead of skipped pre-dispatch with 0 attempts. | `G5`, Track E budgets | Align `DEFAULT_MAX_FALLBACKS` with spec (`6` or amend), enforce 120s `max_total_wait`, explicitly decide/test non-streaming fallback skip. |
| **`IMP-24`** | E | `compaction.rs:221-224`, `unified_helpers.rs:150-158, 176-217`, `session/context/compact.rs:205-232` | `build_compacted_projection` skips `guard_compacted_transcript`; system prompt excluded from `0.82` trigger; `InvalidRatio`/`GuardRejected` silently swallowed; `preserved_older` appended *after* `summary_msg`; `new_budget_ledger` reads raw `initial_session_usage.total_tokens` bypassing SQLite `billed_usage` floor. | `G1`, budget floor consistency | Call `guard_compaction_candidate`, add `system_prompt_overhead`, emit `HarnessNotice` on rejection, preserve chronological order, pass `effective_initial_session_usage(config)` to `new_budget_ledger`. |
| **`IMP-25`** | F | `session/freehand/turn/stream/http.rs:146-155` | Calls unbounded `resp.text()` and truncates via `.chars().take(400)` **before** `scrub_stream_error`. Secret spanning char 400 leaks prefix; huge error body allocates unboundedly. | `G6`, `M13`, `HR1-5` | Bound read at 64 KiB, scrub full string, then cap display excerpt to 400 chars. Test secret spanning offset 395..420 & >64 KiB body. |
| **`IMP-26`** | F | `unified_helpers.rs:345-348`, `subagent/unified_call.rs:201-205` | If `redacted_count > 0` and `serde_json::from_str` fails, silently keeps unscrubbed `compiled.body` in memory instead of failing closed. | `G6` | Return `AttemptError::Compile` + `SecretBlocked` notice on reparse failure. Test fail-closed path. |
| **`IMP-27`** | F | `subagent/runner.rs:205-209,458`, `unified_helpers.rs:519-526`, `unified.rs:528`, `attempt_dispatch.rs:146,239,403,413`, `bash.rs:206,405`, `mcp_call.rs:95,457`, `extensions.rs:80,359,675`, `compaction.rs:329-472`, `gateway/client/error.rs:25-49`, `discover.rs:401` | Multiple secondary/error/refusal/emergency-compaction paths use `redact_secrets`/`redact_with_values` without consulting the global `redaction_registry` (leaking custom/unprefixed registered tokens). `try_emergency_compact` runs no secret protection. | `G6` (11 call sites) | Route `RedactedMessage`, `subagent/runner.rs::scrub`, refusal/error formatting, and `try_emergency_compact` through `scrub_text_with_registry`. Test unprefixed 16-char registry secret across those paths. |
| **`IMP-28`** | F | `gateway/client/error.rs:97,117` | `#[derive(Debug)]` on `GatewayError` prints `retry_after_raw: Option<String>` verbatim with no redaction or HTTP-date/integer syntax validation (`attempt_dispatch.rs:401` logs `{e:?}`). | `G6`, secret hygiene | Implement custom `Debug` redacting `retry_after_raw` (or wrap in `RedactedMessage`) + validate delta-seconds/IMF-fixdate syntax. Test `format!("{err:?}")` never leaks token in `retry_after_raw`. |
| **`IMP-29`** | F | `gateway/accumulate.rs:155-166, 191-196, 226-233, 243-250` (825/826L) | `text.split_off(split_at)` runs **before** `self.accounting.charge_content_block(&self.limits)?` (truncating previous block & dropping `tail` on `LimitExceeded`); lines 155/226/243 also mutate before limit check. File exceeds 800L warning threshold (826L per `file-size.mjs`). | Check-before-mutate, file-size | Charge limit *before* `split_off` / mutation; split `#[cfg(test)] mod tests` (~230L) into `accumulate_tests.rs`. Test `LimitExceeded` leaves prior block intact. |
| **`IMP-30`** | F | `config/telemetry/logging.rs:153-199`, `diagnostics.rs:219-263`, `crash.rs:182` | `prune_log_dir`, `copy_redacted_logs`, and `newest_log_file` do **not** filter to `openagent.log.*` (can delete/export arbitrary files); `copy_redacted_logs` & `newest_log_file` follow symlinks (`path.is_file()`); `copy_redacted_logs` truncates via `read_log_tail` **before** `redact_for_log`; bundle dir/files omit Unix `0o700`/`0o600`. | `GRC-5`, scrub-before-truncate, symlink safety | Filter to `openagent.log.*`, use `symlink_metadata` + `!is_symlink()`, drop partial leading line or cap post-redaction, set `0o700`/`0o600` on Unix. Test non-log file, symlink, and boundary-split secret. |
| **`IMP-31`** | F | `config/secrets/protect.rs:142-159, 185-194, 217-363` | JWT detector misses `{ "alg":` whitespace (`eyAi`), skips payloads >4 KiB, skips `alg: none` (<8B sig); PEM detector misses `PRIVATE KEY BLOCK-----` (PGP) and leaks tail past `body_limit` on unclosed marker; `scrub_json_non_crypto` skips JSON-escaped/URL-encoded secrets inside `data:image/...;base64,...`. | `G6` pattern protection | Relax JWT prefix & redact oversized tokens conservatively, cover `PRIVATE KEY BLOCK-----`, check escaped/URL-encoded variants in image data URLs. Test each bypass case. |
| **`IMP-32`** | G | `apps/desktop/src/app/turn.rs:32-77, 518-527`, `bridge.rs:299-302`, `automations.rs:191-194`, `workspace.rs:61-62`, `checkpoints.rs:27-31,248-270,311,358`, `turn.rs:140,149,416`, `mcp.rs:132`, `storage/store/mod.rs:196-202`, `shutdown.rs:94-101`, `providers.rs:160-191` | **Desktop lifecycle & concurrency bundle (all 5 Track G Importants):** (a) `run_worker_with_catch_unwind` omits `cancel.cancel_no_unwind()` on panic; single oversized `HarnessNotice`/`ToolUpdate` returning `false` from `push_control` breaks relay loop into `WORKER_DISCONNECT_ERROR`; (b) `automations.rs:193` calls `done_tx.send(())` *before* `drop(lease_guard)`; (c) UI-thread sync disk/git I/O remains in `workspace.rs`/`checkpoints.rs`/`turn.rs`/`mcp.rs`, plus `LocalStore::set_messages` lacks rollback on `save()` error; (d) `StoreWriter::flush(_timeout)` ignores `_timeout` and omits `shutting_down` on clean shutdown; (e) `sync_managed_catalog` cannot interrupt blocking `reqwest` (25s). *(0 `SqliteWriterHandle::exec()` remain on UI thread!)* | `ER-I19`, `C10`, Shutdown ordering, UI non-blocking | Pass `cancel` into `run_worker_with_catch_unwind` (`cancel_no_unwind()` on panic); distinct `PushOutcome` / truncate oversized display fields; drop `lease_guard` before `done_tx`; move sync disk/git off UI thread + rollback `set_messages`; enforce flush deadline & `shutting_down`; route managed sync through cancellable client. |
| **`IMP-33`** | H | `tests/phase4_integration/legacy_safety.rs:91-312`, `session/freehand/tests/core_loop.rs:79-115`, `docs/known-gaps.md:15,20,31`, 5 committed `features/*` files | **Verification & gate accuracy bundle:** (a) `legacy_safety_invariants_gate` covers 6/8 invariants (omits Legacy MCP safety & Legacy Windows Job Object); (b) `cancel_flag_aborts_bash_promptly` uses sleep-only `80ms` + `<1s` bound (10/10 passed here in 0.60–0.64s warm / 3.38s cold, flake is a test race); (c) `docs/known-gaps.md` has stale claims (`PipedProcess`/`taskkill`, `auth_header`, `pub(crate) mod client; allow(dead_code)`); (d) `cargo fmt --all -- --check` exits 1 on 5 **committed** `features/*` files in HEAD `a9b38db`. | `R5`, CI fmt gate, doc accuracy | Add Legacy MCP & Job Object sub-checks; synchronize `cancel_flag_aborts_bash_promptly` via channel/barrier; update `docs/known-gaps.md`; run `cargo fmt` on the 5 baseline `features/*` files in a dedicated formatting commit. |

---

## 5. Minor Findings (Consolidated)

1. **`MIN-1` (A):** Stale `#[allow(dead_code)]` comments/attributes on active functions (`gateway/target.rs:52,79`, `gateway/client/mod.rs:25,581`).
2. **`MIN-2` (A):** Redundant eligibility merge in `attempt_dispatch.rs:157-163` (safe fail-closed).
3. **`MIN-3` (A):** `send_prompt` (`turn.rs:478`) re-reads `ExecutionMode::from_env()` across runs instead of `self.gateway_handle.execution_mode()`.
4. **`MIN-4` (A):** `handle.rs:466,476` public helpers (`resolve_auth_header_for_mode`, `validate_compiled_headers`) not re-exported at crate root (`lib.rs`).
5. **`MIN-5` (B):** `ToolOutcomeKind::Failed` reconciles to `AttemptState::Confirmed` (`persistence.rs:82-85`, `reconcile.rs:259-263`) — safe (neither auto-retries), loses post-dispatch distinction.
6. **`MIN-6` (B):** `atomic_write_json` (`transcript/io.rs:138`) & `compaction.rs:451` use pretty-printed JSON; `storage/db/migrations.rs:444,515` use raw `fs::rename` without `retry_windows_rename`.
7. **`MIN-7` (B):** `PreBashNodeSnapshot` (`persistence.rs:211-218,258-262`) skips legacy tool messages lacking `outcome`.
8. **`MIN-8` (B):** Git-worktree write subagents aborted pre-exec defer `on_child_done` until wave return (`wave.rs:259-323,390-405`).
9. **`MIN-9` (B):** `MIGRATION_4_SQL` lacks runtime FK/trigger preflight; `prepare_attempt` doesn't map `UNIQUE` to `AlreadyClaimed`; `restore_operational_backup` omits `workspace_leases`.
10. **`MIN-10` (C):** Legacy exported `evaluate_mcp_permission` (`tool/tools/permissions.rs:89-101`) still accepts bare `"*"` and `"mcp__*"` (Freehand routes through safe `matching.rs`).
11. **`MIN-11` (C, F):** `stdio.rs::read_bounded_line` buffers up to `4 MiB` before reserving `McpResponseBudget` (5 concurrent streams can exceed `16 MiB` temporarily); first header line allows `4 MiB` before `8 KiB` check.
12. **`MIN-12` (C):** `PendingApprovalSlot` uses `expires_at: None` (`bash.rs:513`, `mcp_call.rs:191`); `shell_exec::run_terminal_command` defaults to `trusted(0)` (desktop uses `run_terminal_command_with_trust`).
13. **`MIN-13` (D):** `unified_helpers.rs:527,573-586` uses `redact_secrets` on refusal text & has dead `:581-585` branch that would drop blocks if reached.
14. **`MIN-14` (D):** `convert.rs:219-224` silently skips corrupt elements inside flat `opaque_blocks`.
15. **`MIN-15` (D):** `validate_transcript` (`validate.rs:117-255`) enforces single-message caps but not aggregate per-turn `6 MiB` wire cap (enforced at compile time).
16. **`MIN-16` (D):** `phase4_integration/recovery_and_migrations.rs:207` passes `dir.path.join("artifacts")` to `ArtifactStore::open`, double-nesting `artifacts/artifacts`.
17. **`MIN-17` (E):** Legacy `http.rs:215-252` emits extra `MessageEnd` on `RetryTurn`; `subagent/runner.rs:190-202` silently allocates standalone budgets when `None`; stale `Task 4.8` comments in `recovery/mod.rs`/`coordinator.rs`/`compaction.rs`/`metrics.rs`.
18. **`MIN-18` (F):** Blocking `config/agent/http.rs:256-261` `try_apply_auth` falls back to non-sensitive header on invalid `HeaderValue`; `managed.rs:216-247` `sync_catalog` skips `validate_managed_origin` & explicit `is_redirection()`; `openai_responses/decode.rs:344-365` inserts `seen_reasoning_ids` before `ensure_item_slot`; duplicate `SecretBlocked` notice on main turn, missing on subagent; `accumulate.rs` & decoders serialize via `serde_json::to_string` before `charge_metadata`.
19. **`MIN-19` (G):** `save_memory_files` (`mcp.rs:123-154`) doesn't invalidate `cached_workspace_instructions`; `reconcile_truncated_preview_async` (`events.rs:115`) updates `cached_transcript_raw` for inactive sessions; sync `discovery.rs:186-191` omits `provider_id` in span; `any_truncated_overflow` sticky in `bridge.rs:62,89-97`; `run_command_automation` not gated by `check_session_action_allowed`; `probe_mcp_by_id` untracked in `background_jobs`.
20. **`MIN-20` (H):** `live.rs:6-7,42,286` has stale Phase 2 comment & two different env vars (`OPENAGENT_LIVE_GATEWAY` vs `OPENAGENT_LIVE_BIFROST_SMOKE`). Unrelated deletions `.spannercg/.gitignore` and `spannercg.json` remain in working tree.

---

## 6. Informational Findings

- **`openagent-sandbox-windows` `unsafe` audit (Track C): PASS.** Every `unsafe` block across `handles.rs`, `acl.rs`, `dpapi.rs`, `piped.rs`, and `process.rs` has sound RAII, `#![deny(unsafe_op_in_unsafe_fn)]`, single-close/free invariants, `PipePair::new_stdin` non-inheritable write end, armed `ChildProcess::Drop`, unconditional `job.terminate(1)`, bounded `POST_KILL_WAIT_MS = 2000ms`, `SetDoneGuard`, `ProcessError::Spawn`, and NUL checks on `program`/`args`/`cwd`.
- **`Arc<Mutex<SqliteStore>>` elimination (Track B): PASS.** Zero occurrences remain anywhere in `apps/`, `crates/`, or `features/`.
- **`MIGRATION_1..3_SQL` immutability (Track B): PASS.** `git diff HEAD -- crates/openagent-runtime/src/storage/db/migrations.rs` confirms zero modifications to historical migrations.
- **Zero `revert_from_backup` runtime callers (Track E): PASS.** Only the `#[allow(dead_code)]` definition, doc comment, and test name remain.
- **Zero `SqliteWriterHandle::exec()` on GPUI UI thread & zero `read_git_status_full` on 16ms tick (Track G): PASS.**
- **Zero raw `.store(true)` bypasses of `CancelToken` (Track G): PASS.**
- **11/11 `DecoderLimits` exact-at-cap (`Ok`) and cap+1 (`Err(LimitExceeded)`) fixtures (Track H): PASS.**
- **`streaming_presentation.rs` (Track G): PASS** at **797 lines** (3 lines below 800L warning threshold).
- **Allow-always unconfirmed semantics (`bash.rs:608`, `mcp_call.rs:318`):** `confirmed == false` skips persistence but allows the single call (behaves like `AllowOnce`); verify whether `Deny` is preferred.
- **`backend/` test suite (Track H + Coordinator): PASS** — `3/3` HTTP integration tests pass in 620ms.
- **Raw scratch log audit (Track H):** Only **1** behavioral RED log exists in scratch (`test-461-remed.txt`); `test-4121.txt`..`test-4122.txt` are GREEN-only; `test-491*`/`410*`/`411*` individual logs are absent (covered by slice gates). `test-471.txt`/`test-473.txt`/`test-4122.txt` are UTF-16/null-padded. `slice-4.6-gate.txt` failed `doc-check` (`apply_auth`), resolved in later slices.

---

## 7. Cross-Review & Deduplication Results

1. **`resolve_provider_connection_id` (`turn.rs:105-112`):** Track A rated **Important** (`P1` violation); Track D rated **Minor** (acknowledged primary fix). **Resolved via direct read:** Track A is right — synthesizing `connection_id` from mutable/reusable `provider.id` violates `P1` when a connection is deleted and recreated with the same ID. Consolidated as **`IMP-3` (IMPORTANT)**.
2. **`protect.rs:99-105` `redacted_count` marker delta:** Track F rated **Important**. **Coordinator verified `runner/mod.rs:254-268`** directly: when `redacted_count == 0`, the wire gate sends the **unscrubbed original `body_bytes`** containing the raw PEM key. Elevated to **`CRIT-4` (CRITICAL)**.
3. **`batch.rs` `commit_remaining_skipped` swallowed errors:** Reported independently by Track B (`B-1`) and Track C (`C-7`). Deduplicated into **`IMP-7`** (retaining Track B's worse post-T2 bash cancel downgrade).
4. **`ArtifactStore` `extra_secrets = &[]`:** Reported by Track D (`D-3`) and Track F (`F-13`). Deduplicated into **`IMP-18`**.
5. **`discover.rs:79-83` `RETRY_AFTER` post-drain `.get()`:** Reported by Track E (`E-IMP-2`) and Track F (`F-5`). Split cleanly: `discover.rs` + legacy clamping in **`IMP-22`**; `GatewayError::Status.retry_after_raw` `Debug` leak in **`IMP-28`**.
6. **`READ_ARTIFACT_LIVE_ENABLED = false`:** Reported independently by Track D (`D-1`) and Track H (`H-2`). Deduplicated into **`IMP-1`**; coordinator also caught `EXCERPT_HEAD_BYTES`/`EXCERPT_TAIL_BYTES = 8 KiB` vs spec `16 KiB` head / `16 KiB` tail (`artifacts/types.rs:19-21`).
7. **Slices 4.1–4.5 regression check:** Previously reviewed Slices 4.1–4.5 remain largely intact, **but later slices introduced/left open integration defects**: `IMP-4` (unwired `PolicyEpochHandle::register_if_current` from 4.1.1 in 4.8/4.9), `IMP-3` (`turn.rs:105` fallback in 4.6.1), `IMP-7`/`IMP-8`/`IMP-9`/`IMP-10` (T2/T4/T5 gaps in 4.3/4.4/4.6.4/4.9), `IMP-12` (WAL-present corrupt DB PRAGMA order in 4.3.5), `IMP-14`/`IMP-15` (missing post-hook/PlanUpdate checks in 4.4.2), `IMP-13` (MCP T2 timing in 4.4.3), `IMP-2` (`model_id == None` in 4.5.1), `IMP-5` (`bytes_received` in 4.5.2), `IMP-29` (`accumulate.rs` in 4.5.2).
8. **Deferred review coverage completed:** All 15 previously unreviewed tasks (`4.6.1` remediation + `4.6.2–4.12.2`) received full independent Spec and Quality/Safety hostile review across Tracks A–H.

---

## 8. All 29 Task Compliance Statuses

| Task | Scope | Status | Blocking Finding(s) |
| --- | --- | --- | --- |
| 4.1.1 | `GatewayRuntimeHandle`, `CancelHandle`, `PolicyEpochHandle`, `HarnessNotice` | **PARTIAL** | `IMP-4` (unwired `register_if_current`) |
| 4.1.2 | `ToolExecutionKey`, turn handle wiring, `automations`, provider scoping | **PARTIAL** | `IMP-32` (`done_tx` before `drop(lease_guard)`) |
| 4.2.1 | Windows `PipePair::new_stdin`, armed Drop, `spawn_host_in_job`, NUL | **PASS** | — |
| 4.2.2 | `ProcessService` `PipedProcess`, `SetDoneGuard`, `ProcessError::Spawn` | **PASS** | — |
| 4.3.1 | `AttemptState` + Migration v4 table rebuild | **PASS (minor)** | `MIN-9` |
| 4.3.2 | Atomic claims & audit-preserving retry | **PASS (minor)** | `MIN-9` |
| 4.3.3 | T0–T5 incremental committer, wave sink, `P7` | **CHANGES REQUIRED** | `IMP-7`, `IMP-8`, `IMP-9`, `IMP-10` |
| 4.3.4 | NTFS rename retry, corrupt backups, compact JSON | **PASS (minor)** | `MIN-6` |
| 4.3.5 | `SqliteWriter`, `synchronous=FULL`, corrupt-DB fail-closed, `G4` | **CHANGES REQUIRED** | `IMP-11`, `IMP-12` |
| 4.4.1 | Two-pass batch validation & `EventAccumulator` synth IDs | **PASS** | — |
| 4.4.2 | `ApprovalIdentity`, `PolicyEpochGate`, grants, Plan-mode, sandbox | **CHANGES REQUIRED** | `IMP-14`, `IMP-15`, `IMP-16` |
| 4.4.3 | 9-variant `McpRpcError`, bounds, HTTP, secrets, kill handles | **CHANGES REQUIRED** | `IMP-13`, `MIN-11` |
| 4.5.1 | `TargetSpec`, `P1` provenance, `auth_header`, `ContinuationState` | **CHANGES REQUIRED** | `IMP-2`, `IMP-3`, `IMP-6` |
| 4.5.2 | `PartialStreamSnapshot`, `Retry-After`, `TimeoutStage::Overall`, `R6` | **CHANGES REQUIRED** | `IMP-5`, `IMP-28`, `IMP-29` |
| 4.6.1 | `ContentBlock::Refusal`, `canonical_blocks`, 3I/2M remediation | **CHANGES REQUIRED** | `IMP-3`, `IMP-17` (`output_blocks` strip leak) |
| 4.6.2 | `ToolResultContent` Option A, 4 compilers, caps, `P8` | **CHANGES REQUIRED** | `IMP-20` (`convert.rs` parity) |
| 4.6.3 | `G2` schema normalization & pre-approval validation | **CHANGES REQUIRED** | `IMP-19` (`strict: true` passthrough) |
| 4.6.4 | `G3`/`G1`/Audit C `ArtifactStore`, GC, excerpts, `read_artifact` | **CHANGES REQUIRED** | `IMP-1` (`READ_ARTIFACT_LIVE_ENABLED=false`, 8 KiB vs 16 KiB), `IMP-18` |
| 4.7.1 | Strict classifiers, rollback retirement, pre-scrub `http.rs` warn | **CHANGES REQUIRED** | `IMP-25` (`resp.text()` + truncate-before-scrub) |
| 4.7.2 | `LogicalRequestPolicy`, `Retry-After` min-delay, `RingJitterSource` | **PASS** | (legacy sites noted in `IMP-22`) |
| 4.7.3 | `RecoveryCoordinator`, `RunRecoveryBudget`, `RunBudgetLedger`, `P6` | **CHANGES REQUIRED** | `CRIT-1`, `CRIT-2`, `IMP-21`, `IMP-23` |
| 4.7.4 | `G1` projected compaction, `G6` 11 sites, `TraceEvent` & retention | **CHANGES REQUIRED** | `CRIT-4`, `IMP-1`, `IMP-24`, `IMP-26`, `IMP-27`, `IMP-30`, `IMP-31` |
| 4.8.1 | `AgentEvent::Refusal`, `Unified` main-agent (`V1–V5`), remove `dead_code` | **CHANGES REQUIRED** | `CRIT-1`, `CRIT-2`, `IMP-1`, `IMP-4`, `IMP-21` |
| 4.9.1 | Subagent `Unified` migration (`V6–V8`) | **CHANGES REQUIRED** | `CRIT-1`, `CRIT-2`, `IMP-9`, `IMP-10` |
| 4.10.1 | `RunEventBridge` caps, approval & once-terminal slots | **CHANGES REQUIRED** | `IMP-32a` (single oversized control breaks relay) |
| 4.10.2 | Desktop `RunEnvelope`, `ER-C7`/`ER-C8`, `catch_unwind`, UI I/O | **CHANGES REQUIRED** | `CRIT-3`, `IMP-32a,c` |
| 4.11.1 | D7 health, `discover_models`, bounded `managed.rs`, shutdown | **CHANGES REQUIRED** | `IMP-22` (`discover.rs`), `IMP-32d,e` |
| 4.12.1 | `phase4_integration`, 11/11 `DecoderLimits`, `ER-I9` | **PASS (minor)** | `MIN-16` (double-nested `artifacts/artifacts`) |
| 4.12.2 | `phase4_lifecycle`, `http_probes`, `legacy_safety`, `live.rs`, docs | **CHANGES REQUIRED** | `IMP-33` (`legacy_safety` 6/8, `known-gaps.md`, 5 fmt files) |

---

## 9. Original Finding Traceability Matrix

*(Preserves original binding ID definitions from investigation [54], engineering review [37], hostile design review [48], hostile plan review [60], gap-closure re-review [37], `D1–D9`, `R1–R6`, `A–J`, `P1–P8`, `G1–G8`, `Audits A–F`, and `V1–V9`. No IDs reused or redefined.)*

### 9.1 Decisions & Contracts (`D1–D9`, `R1–R6`, `A–J`, `P1–P8`)

| ID | Original Requirement | Production Source | Test / Evidence | Status | Remaining Risk |
| --- | --- | --- | --- | --- | --- |
| `D1` | Runtime-owned `GatewayRuntimeHandle`, separate loops | `gateway/handle.rs`, `turn/stream/unified.rs`, `subagent/unified_call.rs` | `unified_main_turn.rs`, `unified_subagent.rs` | **VERIFIED** | `IMP-4` (`register_if_current` unwired) |
| `D2` | Global retry budget (4/cap 6, Bifrost 0, BYOK <=2, Retry-After <=30s) | `gateway/recovery_types.rs`, `recovery/coordinator.rs:413-520` | `recovery_types.rs` tests, `recovery_471.rs` | **PARTIAL** | `IMP-21` (`source_kind` pinned), `IMP-23` (fallbacks=4, no 120s cap) |
| `D3` | Subagents hook-free, `bash`-only, revoke abort, Plan hard-deny Write | `subagent/{runner,wave,bash}.rs`, `extensions.rs:202` | `unified_subagent.rs` V6–V8 | **VERIFIED** | `IMP-9`, `IMP-10` (durability/T2 order) |
| `D4` | Native multimodal `ToolResultContent` Option A, Gemini 3+, Chat diag | `openagent-protocol/src/messages/tool_result.rs`, 4 adapters, `runner/mod.rs:272` | `tool_result_multimodal.rs`, `b1_d4_multimodal_and_p8_chat_downgrade` | **PARTIAL** | `IMP-20` (`convert.rs` array parity), `MIN-15` |
| `D5` | Single-active-turn UX + fencing | `apps/desktop/src/app/run_state/{mod,apply}.rs` | `phase4_lifecycle.rs`, `run_state.rs` | **PARTIAL** | `CRIT-3` (`ER-C8` worker rx dropped) |
| `D6` | Per-tool incremental durability (T0–T5) | `session/freehand/persistence.rs`, `turn/tool/batch.rs` | `durability_t0_t5*.rs`, `b1_crash_injection_*` | **PARTIAL** | `IMP-7`, `IMP-8`, `IMP-9`, `IMP-10` |
| `D7` | Separate unauth `/healthz` liveness vs auth `/v1/health` readiness | `gateway/discovery.rs`, `gateway/client/runner/discover.rs` | `tier_c_d7_healthz_no_auth_vs_v1_health_readiness` | **VERIFIED** | `IMP-22` (`discover.rs` `RETRY_AFTER`), `MIN-19` |
| `D8` | Stateless Responses (`store: false`), untouched `continuation.json` | `gateway/openai_responses.rs:91-101,304`, `unified_helpers.rs:321` | `b1_historical_opaque_block_*` | **VERIFIED** | None |
| `D9` | Fail-closed sandbox/perms; separate AppContainer rollout | `permission/policy/resolver.rs:17,73-96`, `matching.rs`, `policy_gate.rs` | `policy_gate.rs`, `b1_approval_*` | **PARTIAL** | `IMP-14`, `IMP-15`, `IMP-16` |
| `R1` | `AttemptState` w/ `failed_pre_dispatch` + table-rebuild Migration v4 | `storage/db/{migrations,types,attempts}.rs`, `storage/attempt/*` | `migration_v4.rs`, `attempt_claims.rs` | **VERIFIED** | `IMP-10` (subagent T2 timing), `MIN-9` |
| `R2` | Fully retire automatic post-tool `revert_from_backup` | `session/freehand/recovery/mod.rs`, `turn/stream/http.rs` | `recovery_471.rs`, `legacy_safety.rs` | **VERIFIED** | None (0 callers confirmed) |
| `R3` | `TRUSTED_APPCONTAINER_ENABLED=false`, Win32 Job Object + `PipedProcess` | `openagent-sandbox-windows/src/{handles,process,piped}.rs`, `resolver.rs:17` | `sandbox-windows` 18/18, `b1_windows_piped_*` | **VERIFIED** | `IMP-16` (`git.rs`/`probe`/`hooks.rs`) |
| `R4` | Persist every tool outcome individually | `turn/tool/batch.rs`, `persistence.rs` | `durability_t0_t5*.rs` | **PARTIAL** | `IMP-7`, `IMP-8`, `IMP-9` |
| `R5` | Controlled cutover (`Legacy` default -> `Unified` after gates) | `gateway/handle.rs:35`, `tests/phase4_integration/legacy_safety.rs` | `legacy_safety_invariants_gate` | **PARTIAL** | `IMP-33a` (6/8 invariants), cutover deferred |
| `R6` | `charge_extension -> Result`, `max_extension_events` explicit error, 11/11 | `gateway/decoder.rs`, `accumulate.rs`, `anthropic`/`responses` decoders | `decoder_limits_11.rs` (11/11) | **VERIFIED** | `IMP-29` (`split_off` order) |
| `A` | `ToolExecutionKey`, two-pass batch validation, collision-free synth IDs | `gateway/accumulate.rs:425-565`, `turn/tool/batch.rs` | `phase4_integration`, `durability_t0_t5.rs` | **VERIFIED** | None |
| `B` | Reconciled `AttemptState` + Migration v4 + CAS claims | `storage/db/{migrations,attempts}.rs` | `migration_v4.rs`, `attempt_claims.rs` | **VERIFIED** | `MIN-9` |
| `C` | 9-variant `McpRpcError`, bounds, no hidden pool retry, kill handles | `mcp/{limits,stdio,http,pool,config}.rs`, `ext_tools/mcp_call.rs` | `mcp/tests/hardening.rs`, `b1_mcp_*` | **PARTIAL** | `IMP-13`, `MIN-11` |
| `D` | 6-field `ApprovalIdentity`, single-use slot, literal bash grants | `policy_gate.rs`, `permission/policy/matching.rs`, `turn/tool/bash.rs` | `policy_gate.rs`, `b1_approval_*` | **PARTIAL** | `IMP-14`, `IMP-15` |
| `E` | Explicit tool `outcome`/`attempt_id`, quarantine repair, no lost results | `transcript/{init,repair,validate}.rs`, `persistence.rs` | `durability_t0_t5*.rs` | **PARTIAL** | `IMP-7`, `IMP-8`, `IMP-9` |
| `F` | Safe 400/422 recoveries, no post-tool rollback | `recovery/{mod,coordinator}.rs`, `turn/stream/http.rs` | `recovery_471.rs`, `unified_main_turn.rs` | **FAILED** | `CRIT-1` (compaction broken) |
| `G` | Count+byte+app-wide bounded `RunEventBridge`, dedicated slots | `session/freehand/bridge.rs`, `apps/desktop/src/app/run_state/*` | `bridge/tests.rs`, `run_state.rs` | **PARTIAL** | `IMP-32a` (oversized control) |
| `H` | `PartialStreamSnapshot` on `stream()` & `complete()` | `gateway/client/runner/{emit,complete}.rs` | `partial_and_retry_after.rs` | **PARTIAL** | `IMP-5` (`complete.rs` `bytes_received`) |
| `I` | Atomic `RunBudgetLedger` + `BudgetReservation`, no permit retention | `recovery/budgets.rs`, `turn/stream/unified.rs`, `subagent/unified_call.rs` | `recovery_471.rs`, `b1_budgets_*` | **FAILED** | `CRIT-2` (`mark_dispatched` pre-admission) |
| `J` | `ExecutionMode` snapshot per run, rollback new-runs-only | `gateway/handle.rs`, `turn/mod.rs:127`, `subagent/runner.rs:78` | `legacy_safety.rs` | **VERIFIED** | `MIN-3` (cross-run env re-read) |
| `P1` | `(Some(a), Some(b))` `connection_id` fail-closed provenance | `compatibility.rs:138,326-341`, `continuation.rs:120`, `turn.rs:105` | `validation.rs:606`, `target.rs` | **FAILED** | `IMP-2` (`model_id==None`), `IMP-3` (`provider.id` fallback), `IMP-6` |
| `P2` | Atomic execution claim + CAS retry + `is_latest=1` unique index | `storage/db/attempts.rs`, `migrations.rs` | `attempt_claims.rs`, `b1_agent_scope_*` | **VERIFIED** | `MIN-9` |
| `P3` | No public `Arc<AtomicBool>`; `CancelHandle`/`CancelObserver` | `gateway/handle.rs`, `gateway/client/cancel.rs` | `handle_tests.rs`, grep clean | **VERIFIED** | None |
| `P4` | `Retry-After` minimum-delay semantics, RFC 9110, decline over cap | `gateway/recovery_types.rs`, `runner/emit.rs:32` | `recovery_types.rs`, `b1_budgets_*` | **PARTIAL** | `IMP-22` (`discover.rs`, legacy `router.rs`) |
| `P5` | `PolicyEpochGate` linearization lock | `gateway/handle.rs:656`, `policy_gate.rs` | `policy_gate.rs:151`, `b1_approval_*` | **PARTIAL** | `IMP-4`, `IMP-14`, `IMP-15` |
| `P6` | `BudgetReservation` `PreDispatch` refund / `PostDispatch` uncertainty | `recovery/budgets.rs`, `attempt_dispatch.rs:322`, `unified.rs:400` | `recovery_471.rs`, `b1_budgets_*` | **FAILED** | `CRIT-2` |
| `P7` | T4-ok/T5-fail `PendingReconciliation` + triple-match reconcile | `persistence.rs`, `storage/db/reconcile.rs` | `durability_t0_t5*.rs`, `b1_crash_injection_*` | **PARTIAL** | `IMP-9` (subagent skips `PendingReconciliation`) |
| `P8` | No silent multimodal downgrade; `PartialUnsupportedMedia` + notice | `openai_chat.rs:58-70`, `gemini.rs:138-167`, `unified_helpers.rs:425` | `tool_result_multimodal.rs`, `b1_d4_*` | **VERIFIED** | `IMP-20` |

### 9.2 Consolidated Original Batch Traceability (54 Inv + 37 ER + 48 HR + 60 HP + 37 Gap-Closure)

| Source Batch | Count | Mapped Slices / Modules | Status Summary | Remaining Gaps |
| --- | --- | --- | --- | --- |
| **Investigation (`C1–C11`, `I1–I21`, `M1–M16`, `N1–N6`)** | 54 | Slices 4.1–4.12 (per plan §Complete Traceability Matrix) | **38 VERIFIED, 13 PARTIAL, 3 FAILED** | `C1`/`C2` (`IMP-7..9`), `C4`/`C5` (`IMP-13`, `MIN-11`), `C7`/`C11` (`CRIT-1`, `IMP-21`, `IMP-23`), `I4` (`IMP-5`), `I5` (`IMP-2`, `IMP-3`), `I10` (`IMP-20`), `I19` (`IMP-17`), `M13` (`IMP-25`), `I15` (**VALID DEFERRAL** Legacy-only until Phase 6), `I12`/`I13`/`I14` (`IMP-27`, `IMP-28`, `IMP-29`). |
| **Engineering Review (`ER-C1–C8`, `ER-I1–I19`, `ER-M1–M8`, `ER-N1–N2`)** | 37 | Slices 4.1–4.12 | **26 VERIFIED, 9 PARTIAL, 2 FAILED** | `ER-C8` (**FAILED** `CRIT-3`), `ER-C6` (`IMP-14`, `IMP-15`), `ER-I11`/`ER-I12` (`IMP-13`, `MIN-11`), `ER-I13`/`ER-I14` (`IMP-16`), `ER-I19` (`IMP-32`), `ER-M5` (`IMP-5`). `ER-C1..C5`, `ER-C7`, `ER-I1`, `ER-I7..I10`, `ER-I15..I17`, `ER-M1..M4`, `ER-M6..M8`, `ER-N1..N2` verified (with minor notes listed in §5). |
| **Hostile Design Review (`HR1-1..10`, `HR2-1..8`, `HR3R-*`, `HR4-1..10`, `HR5-1..9`)** | 48 | Slices 4.1–4.12 | **34 VERIFIED, 12 PARTIAL, 2 FAILED** | `HR4-1` (`CRIT-2`), `HR5-3` (`CRIT-3`), `HR1-2` (`IMP-2`/`IMP-3`), `HR1-4` (`IMP-32d,e`), `HR2-5` (`IMP-13`), `HR2-3` (`IMP-16`), `HR3R-H2`/`B3` (`IMP-7..9`), `HR4-2`/`HR4-6` (`CRIT-1`, `IMP-21`), `HR4-5` (`IMP-22`), `HR5-4`/`HR5-8` (`IMP-33`). `HR2-6`, `HR2-8`, `HR3R-B1`/`B2`, `HR4-3`/`7`/`8`, `HR5-1`/`5`/`6`/`9` verified. |
| **Hostile Plan Review (`HPA-1..10`, `HPB-1..10`, `HPC-1..9`, `HPD-1..10`, `HPE-1..9`, `HPF-1..12`)** | 60 | Slices 4.1–4.12 | **46 VERIFIED, 12 PARTIAL, 2 FAILED** | `HPD-4` (**FAILED** `CRIT-2`), `HPE-8` (**FAILED** `CRIT-3`), `HPA-4`/`HPD-1` (`IMP-2`, `IMP-3`), `HPB-3`/`HPB-7` (`IMP-7..9`), `HPC-2`/`HPC-3` (`IMP-14..16`), `HPD-3` (`IMP-22`), `HPE-1` (`IMP-4`), `HPF-6` (`IMP-33a`). `HPA-5..10`, `HPB-1`/`2`/`4`/`5`/`6`/`8`/`9`/`10`, `HPC-1`/`4`/`5`/`6`/`7`/`8`/`9`, `HPD-2`/`5`/`6`/`7`/`8`/`9`/`10`, `HPE-2..7`/`9`, `HPF-1..5`/`7..12` verified. |
| **Gap-Closure Re-Review (`GRA-1..7`, `GRB-1..7`, `GRC-1..8`, `GRD-1..8`, `GRE-1..7`)** | 37 | Tasks 4.3.5, 4.6.3, 4.6.4, 4.7.3, 4.7.4, 4.8–4.12 | **22 VERIFIED, 11 PARTIAL, 4 FAILED** | `GRA-2`/`GRA-3`/`GRA-4` (`IMP-24`), `GRA-5` (`IMP-19`), `GRB-4` (`IMP-12`), `GRB-6` (`IMP-11`), `GRC-1`/`GRC-2`/`GRC-8` (`CRIT-4`, `IMP-26`, `IMP-27`, `IMP-31`), `GRC-4`/`GRC-5` (`IMP-30`), `GRE-3` (`IMP-1`), `GRD-6` (`Audit F` **NOT VERIFIED** — cutover pending). `GRB-1`/`2`/`3`/`5`/`7`, `GRC-3`/`6`/`7`, `GRD-1..5`/`7`/`8`, `GRE-1`/`2`/`4`/`5`/`6`/`7` verified. |

---

## 10. `G1–G8` and `Audits A–F` Verification

| Item | Status | Evidence & Gaps |
| --- | --- | --- |
| **G1** (Context engineering & large outputs) | **FAILED** | `0.82` ratio, base64 exclusion, non-destructive projection, `CancelToken`, lossless JSON bypass pass; fails on **`CRIT-1`** (reactive compaction broken), **`IMP-1`** (`READ_ARTIFACT_LIVE_ENABLED = false`, 8 KiB vs 16 KiB excerpts, zero live spill callers), and **`IMP-24`** (no `guard_compacted_transcript`, system prompt excluded, `new_budget_ledger` bypasses SQLite floor). |
| **G2** (Provider-aware MCP schema normalization) | **PARTIAL** | Pipeline order, depth 32, nodes 512, 64 KiB, cycle/bomb rejection, remote `$ref` rejection, pre-approval validation & authorized zero-dep fail-closed (`jsonschema`/`regex`) verified; **`IMP-19`** forwards `strict: true` unverified. |
| **G3** (SQLite contention & content-addressed artifacts) | **PARTIAL** | `SqliteWriter` (`MAX=128`, `synchronous=FULL`, 0 `Mutex<SqliteStore>`), `ArtifactStore` (SHA-256, `cap_std`, symlink/reparse reject, quotas, 5-root GC) verified; **`IMP-1`** (no live emission), **`IMP-18`** (`extra_secrets = &[]`). |
| **G4** (Startup crash reconciliation) | **PARTIAL** | Option A ordering & non-WAL corrupt DB fail-closed verified; **`IMP-11`** (`startup.rs:70` passes `&[]`), **`IMP-12`** (WAL-present corrupt DB mutates PRAGMAs before integrity check). |
| **G5** (10-row recovery taxonomy & 48-send budget) | **PARTIAL** | 48-send cap, no permit hold, circuit breaker deferred to Phase 8 verified; **`CRIT-2`** (pre-wire cancel misclassified), **`IMP-21`** (`source_kind` pinned), **`IMP-23`** (`fallbacks=4`, no 120s cap). |
| **G6** (6-layer secret protection & structured tracing) | **FAILED** | **`CRIT-4`** (`redacted_count` marker-delta bypass), **`IMP-18`**, **`IMP-25`** (`http.rs` truncate-before-scrub), **`IMP-26`**, **`IMP-27`** (registry bypasses), **`IMP-28`** (`retry_after_raw` `Debug`), **`IMP-30`** (telemetry prefix/symlink/truncate-before-redact), **`IMP-31`** (PEM/JWT/image-URL bypasses). |
| **G7** (Managed backend SSRF carry-forward) | **VALID DEFERRAL** | Documented in `docs/known-gaps.md` for Phase 7. |
| **G8** (Vertical checkpoints `V1–V9`) | **PARTIAL** | `V1–V4`, `V6–V8`, `V9` (except `CRIT-3`/`IMP-32`) verified; **`V5` `read_artifact`** fails live check (`IMP-1`). |
| **Audit A** (`PolicyEpochGate` preemption honesty) | **PARTIAL** | Lock released before `cancel_no_unwind()`, honest doc & barrier test pass; **`IMP-4`** (unwired `register_if_current`) and **`IMP-14`/`IMP-15`** (missing post-hook/PlanUpdate checks). |
| **Audit B** (Pre-migration vs operational rollback) | **VERIFIED** | `restore_operational_backup` guards version/counts/ts/digest (`MIN-9`: omits `workspace_leases`). |
| **Audit C** (Artifact → T4 → T5 publication order) | **PARTIAL** | `persist_artifact_then_commit` implements exact order, but has **zero production callers** (`IMP-1`). |
| **Audit D** (Behavioral RED TDD evidence) | **PARTIAL** | Scratch retains only 1 explicit behavioral RED (`test-461-remed.txt`); `test-4121`/`4122` GREEN-only; no compile-error REDs found. |
| **Audit E** (Sequential `4.8 → 4.9`) | **VERIFIED** | Both implemented sequentially and verified separately. |
| **Audit F** (Post-cutover unset-env verification) | **NOT VERIFIED** | Cutover intentionally deferred (`ExecutionMode::default() == Legacy`). |

---

## 11. `V1–V9` Production-Path Verification

| Checkpoint | Test | Real Production Path? | Result |
| --- | --- | --- | --- |
| V1 | `unified_main_turn_v1_plain_streaming_and_non_streaming_without_tools` | YES (`run_freehand_turn` Unified) | PASS |
| V2 | `unified_main_turn_v2_single_harmless_tool_t0_through_t5` | YES (Unified + SQLite) | PASS |
| V3 | `unified_main_turn_v3_multi_tool_approval_deny_and_revoke` | YES (Unified + `PolicyEpochHandle`) | PASS |
| V4 | `unified_main_turn_v4_cancel_pre_dispatch_mid_stream_and_mid_tool` | YES (Unified + paced SSE + SQLite) | PASS |
| V5 | `unified_main_turn_v5_multi_turn_canonical_replay_proactive_compaction_and_read_artifact` | **PARTIAL — test backdoor** | **FAIL (`IMP-1`)**: compaction real; `read_artifact` runs only via `#[cfg(test)] allow_read_artifact_for_test = true` + manual `ArtifactStore::put` while asserting `!READ_ARTIFACT_LIVE_ENABLED`. |
| V6 | `unified_subagent_v6_single_completes_across_all_four_apikinds_with_isolated_context` | YES (Unified + `complete`) | PASS |
| V7 | `unified_subagent_v7_parallel_wave_shares_budget_ledger_and_isolates_artifacts` | YES (Unified + `ArtifactStore`) | PASS |
| V8 | `unified_subagent_v8_child_cancel_mid_tool_panic_outcome_unknown_and_reconciliation` | YES (Unified + SQLite + ledger) | PASS |
| V9a | `phase4_lifecycle.rs` + `run_state.rs` + `bridge/tests.rs` | YES (`RunCoordinator`, `RunEventBridge`) | PASS w/ **`CRIT-3`**, **`IMP-32`** |
| V9b | `discovery_tests.rs` + `http_probes.rs` + `ordered_shutdown_*` | YES (`GatewayRuntimeHandle`, `shutdown.rs`) | PASS w/ **`IMP-22`**, **`IMP-32d,e`** |

---

## 12. Durable Execution & Crash-Safety Assessment

SQLite schema integrity, `MIGRATION_1..3_SQL` immutability, `APP_SCHEMA_VERSION = 4`, table rebuild checks (`class CHECK`, `failed CHECK`, `dispatch_count CHECK`), partial `UNIQUE` index (`is_latest = 1`), single bounded `SqliteWriter` (`MAX=128`, `PRAGMA synchronous = FULL`, zero `Arc<Mutex<SqliteStore>>`), Option A startup reconciliation before writer start, and NTFS `5|32|33` retry-before-unlink all **passed** hostile scrutiny. Remote side effects are never assumed exactly-once. **Remaining blockers:** `IMP-7` (swallowed `commit_remaining_skipped` + post-T2 bash cancel downgrade), `IMP-8` (`read_artifact` cancel drops `AttemptClaim`), `IMP-9` (subagent `PolicyRevoked` T4 swallow + missing `PendingReconciliation`), `IMP-10` (subagent T2 before policy/lease), `IMP-11` (`startup.rs:70` empty `&[]`), and `IMP-12` (WAL-present corrupt DB mutating PRAGMAs before integrity check).

---

## 13. Permission & MCP Safety Assessment

Atomic two-pass batch validation, collision-free `EventAccumulator::finalize` synth IDs, 6-field single-use `ApprovalIdentity`/`PendingApprovalSlot`, literal bash grants, scoped `mcp__<id>:*`, `ls`/`dir` word boundary, `Plan`-mode hard-deny of `SubagentMode::Write`, unconditional `!Plan` lease, `TRUSTED_APPCONTAINER_ENABLED = false`, `AllowDomains -> Err(Unavailable)`, bounded `WorkspaceFs` skill functions + `HarnessNotice`, 9-variant `McpRpcError`, bounded framing/depth/16 MiB pool budget, HTTP `Policy::none()`/`retry::never()`/`id==expected_id`, `shutdown_all` `try_lock()`, scoped secrets, and all `openagent-sandbox-windows` `unsafe` blocks **passed**. **Remaining blockers:** `IMP-4` (`register_if_current` unwired), `IMP-13` (MCP T2 before `call_tool_typed`), `IMP-14` (missing pre-`PostToolUse`/`OnTurnEnd` re-checks), `IMP-15` (missing pre-`PlanUpdate` re-check), `IMP-16` (`git.rs`/`probe_stdio_server`/`hooks.rs` hardcoding trusted/host).

---

## 14. Main-Agent & Subagent Execution Assessment

Both main-agent (`turn/stream/attempt_dispatch.rs:116,208`) and subagent (`subagent/unified_call.rs:404`) `Unified` paths genuinely execute through `GatewayClient::{stream_with_partial, complete_with_partial}` with zero bypass to `execute_gateway_stream` or raw `reqwest`. Subagent billing hygiene (`policy_run_id`, real `attempt`, empty usage → `UsageSource::Estimated`, `add_child_usage` ORs `estimated`, shared `compute_cost_micros`) passes. **Remaining blockers:** `CRIT-1`, `CRIT-2`, `IMP-4`, `IMP-9`, `IMP-10`. Note also that 7 legacy gateway tests (`r2`, `r3`, `r4`, `r7`, `r8`, `refusal_and_convert`, `streaming`) still test blocking `execute_gateway_stream` rather than `GatewayClient`/`run_freehand_turn`.

---

## 15. Provider & Canonical Transcript Assessment

All 4 adapters implement `compile_request_checked`, streaming decoders, non-streaming `decode_completion_json`, `stateless_responses: true` (`store: false`), exhaustive `ContentBlock::Refusal` handling (zero `_ => {}`), `canonical_blocks` additive persistence across all 5 writers, `canonical_blocks -> output_blocks -> flat` precedence, Gemini 3+ gating, and `P8` OpenAI Chat `PartialUnsupportedMedia` + `HarnessNotice`. **Remaining blockers:** `IMP-2` (`compatibility.rs` `model_id == None` fails open), `IMP-3` (`turn.rs:105` falls back `connection_id` to `provider.id`), `IMP-5` (`complete.rs` drops `bytes_received`/`omitted_blocks`), `IMP-6` (completion decoders rely on post-patch), `IMP-17` (`strip_reasoning_content_from_transcript` leaves `output_blocks` reasoning), `IMP-19` (`strict: true` forwarded unverified), `IMP-20` (`convert.rs` multimodal array parity).

---

## 16. Recovery & Context Engineering Assessment

Zero `revert_from_backup` runtime callers exist; `is_context_overflow_error`/`is_reasoning_content_error` are strict; `parse_retry_after` (IMF-fixdate, leap years, past dates, backwards `SystemTime`, conflict rejection) is solid; `TimeoutStage::Admission`/`Overall` are excluded from same-target retries; `replay_unsafe_boundary_crossed` excludes keepalive-only and latches on semantic events incl. `ContinuationUpdate`; base64 images are excluded from char-based estimates. **Remaining blockers:** **`CRIT-1`**, **`CRIT-2`**, **`IMP-21`**, **`IMP-22`**, **`IMP-23`**, **`IMP-24`**.

---

## 17. Secret Protection & Resource-Bound Assessment

`auth_header` fails closed (no wildcard), `validate_matching_origin` enforces exact origin, `redirect::Policy::none()` and `retry::never()` hold on all builders, D7 liveness sends no credential, `TraceEvent` emits 12 clean fields, and all aggregate caps match spec constants (except `EXCERPT_HEAD_BYTES`/`EXCERPT_TAIL_BYTES = 8 KiB` vs `16 KiB`). **Remaining blockers:** **`CRIT-4`** (`protect.rs` `redacted_count` marker-delta bypass), **`IMP-18`**, **`IMP-25`** (`http.rs` unbounded truncate-before-scrub), **`IMP-26`**, **`IMP-27`** (global-registry bypasses), **`IMP-28`** (`retry_after_raw` `Debug`), **`IMP-29`** (`accumulate.rs` `split_off` + 826L), **`IMP-30`** (telemetry prefix/symlink/truncate-before-redact), **`IMP-31`** (JWT/PEM/image-URL bypasses).

---

## 18. Desktop Concurrency & Lifecycle Assessment

`RunEventBridge` FIFO ordering, tail-only coalescing (<=64 KiB), `128`/`4 MiB`/`16 MiB` caps, dedicated approval/once-terminal bypass slots, 4-factor `Finished` fence, `HPE-6` cancelled finalization, `Session::applied_run_ids` (200), `(session_id, run_id)`-scoped `HookExecuted`, zero UI-thread `SqliteWriterHandle::exec()`, zero `read_git_status_full` on 16ms tick, and zero raw `.store(true)` bypasses **passed**. **Remaining blockers:** **`CRIT-3`** (`delete_session`/`restore_checkpoint` dropping hung worker `Receiver<()>` on timeout) and **`IMP-32a–e`**.

---

## 19. Explicit Known-Gap Adjudication (All 16 Items)

| # | Limitation | Classification | Rationale |
| --- | --- | --- | --- |
| 1 | `READ_ARTIFACT_LIVE_ENABLED = false` | **Actual Defect / Spec Violation (Release Blocker)** | Task 4.6.4 gated it only *until 4.7.4 wired G6*; Task 4.7.4 required *un-gating*; G6 is wired, yet flag is still `false`, error text is stale, 0 production callers exist for `persist_artifact_then_commit`/`build_head_tail_excerpt`, and V5 uses a `#[cfg(test)]` backdoor (`IMP-1`). Also `8 KiB` vs `16 KiB` head/tail mismatch. |
| 2 | `MIN_EXACT_SCRUB_LEN = 6` | **Valid Documented Residual Risk (Acceptable w/ Caveat)** | Short (4–5 char) credentials cannot reach unauthorized origins (origin binding, `redirect::Policy::none()`, fail-closed `auth_header`), *but* can appear verbatim in authorized bodies/errors/artifacts/logs/diagnostics if echoed. Acceptable only as documented residual risk. |
| 3 | `retry_after_raw` `Debug` redaction | **Actual Defect (Important)** | `#[derive(Debug)]` on `GatewayError` prints `retry_after_raw` verbatim without redaction or syntax validation, and `discover.rs:79-83` bypasses `extract_retry_after_raw` (`IMP-28`, `IMP-22`). |
| 4 | `bytes_received` lost on completion parse failure | **Actual Defect (Important)** | `parse_completion_payload` (`complete.rs:41-42,163-205`) returns `without_partial`, dropping both `bytes_received` and `omitted_blocks` on all 5 error paths (`IMP-5`). |
| 5 | `compatibility.rs` `model_id == None` behavior | **Actual Defect (Important)** | Fails **open** when `block.model_id`/`source_model` is `None`, contradicting `target.rs:250-252` (`IMP-2`). |
| 6 | `accumulate.rs` allocation before charging limits | **Actual Defect (Important)** | `split_off` mutates/drops `tail` before `charge_content_block` at `:191-196`; lines `:155,226,243` also mutate before check (`IMP-29`). |
| 7 | `accumulate.rs` exceeds 800 lines | **Actual Defect / Monitor Warning (Important hygiene)** | 826 lines in `file-size.mjs` (monitor-only WARN); easily resolved by splitting `#[cfg(test)] mod tests` (~230L) into `accumulate_tests.rs` (`IMP-29`). |
| 8 | Blocking MCP HTTP cancellation | **Valid Approved Deferral (Phase 6)** | Explicitly documented (`HR2-5`); `shutdown_all` uses `try_lock()`, pre-send checks run before `req.send()`. Retires with `reqwest::blocking` in Phase 6. |
| 9 | Legacy stalled reader-thread waiver (`I15`) | **Valid Approved Deferral (Phase 6)** | Strictly `Legacy`-only; mitigated by 2s wait + gated `StoreWriter` teardown + retained `SqliteWriter`. |
| 10 | Missing `jsonschema`/`regex` dependencies | **Valid Authorized Deferral (w/ `IMP-19` exception)** | Task 4.6.3 explicitly forbade adding deps and required failing closed — upheld for `pattern`/boolean/`if`/`then`/`else`/`unevaluatedProperties`, **except** `strict: true` is forwarded unverified (`IMP-19`). |
| 11 | Intermittent `cancel_flag_aborts_bash_promptly` timing failure | **Test Defect (Non-blocking flake)** | Sleep-only `80ms` + `<1s` bound in `core_loop.rs:79-115`; passed **10/10** consecutively in this review (`3.38s` cold, `0.60–0.64s` warm). No production bug found. |
| 12 | Five `features/*` files failing `cargo fmt --all -- --check` | **Actual CI Blocker (Misattributed in Prior Report)** | All 5 files are **clean/committed in HEAD `a9b38db`** (NOT dirty tree!). CI blocks on `cargo fmt --all -- --check`. Fix in a dedicated formatting commit. |
| 13 | Missing explicit backend test results | **Verification Gap (CLOSED by this review)** | Executed `node --test test/*.test.mjs` in `backend/` — **3 passed, 0 failed, 0 skipped (620ms)**. |
| 14 | Authenticated live Unified agent smoke not executed | **Verification Gap (Pre-certification)** | `live_unified_bifrost_main_and_subagent_smoke` compiles cleanly (`#[ignore]`, `OPENAGENT_LIVE_BIFROST_SMOKE=1`). Must execute before Phase 4 closure; vendor-native BYOK remains a **Phase 8** gate. |
| 15 | Isolated desktop UI smoke not executed | **Verification Gap (Scheduled `/qa`)** | Deferred to `/qa` after remediation. Does not block remediation, **must** run light+dark before official closure. |
| 16 | Audit F and default cutover pending | **Correctly Pending (Gated on Remediation)** | Must NOT run until Critical/Important findings are fixed, re-reviewed, and `ExecutionMode::default()` flips to `Unified`. |

---

## 20. Actual Verification Results (Executed Read-Only in This Review)

| Command | Exit | Elapsed | Exact Result |
| --- | --- | --- | --- |
| `cargo check -j 1 --workspace` | **0** | — | Clean compile |
| `cargo test -j 1 --workspace` (default-parallel) | **0** | `55.14s` | **1,038 passed; 0 failed; 2 ignored** (`desktop` 34, `chat` 52, `inspector` 3, `settings` 7, `workspace` 0, `protocol` 46, `runtime` lib 780+2ign, `phase4_integration` 17, `sandbox-windows` 18, `theme` 80, doc-test 1) |
| `cargo test -j 1 --workspace -- --test-threads=1` (serialized) | **0** | `2m 26.39s` | **1,038 passed; 0 failed; 2 ignored** (identical per-binary counts; `runtime` lib 75.02s, `phase4_integration` 52.96s, `sandbox-windows` 7.88s) |
| `cargo clippy -j 1 --workspace --all-targets -- -D warnings` | **0** | `1.84s` | Zero warnings/errors |
| `cargo fmt --all -- --check` | **1** | — | Fails on **5 clean committed HEAD `a9b38db` files**: `features/chat/src/chat_view/composer_bar.rs`, `features/chat/src/composer/render.rs`, `features/chat/src/tool_cards/body.rs`, `features/inspector/src/inspector_view/overview.rs`, `features/settings/src/settings_view/shell.rs` |
| `powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1` | **0** | `~0.5s` | All 7 passed (`arch-check`, `file-size` [1 WARN: `gateway/accumulate.rs` 826L > 800], `folder-shape`, `doc-check`, `feature-io-check`, `typography-check`, `motion-check`) |
| `backend/`: `node --test test/*.test.mjs` | **0** | `620ms` | **3 passed; 0 failed; 0 skipped** |
| 10× `cargo test -j 1 -p openagent-runtime --lib -- cancel_flag_aborts_bash_promptly --exact` | **0** | — | **10/10 passed** (run 1: `3.38s` cold; runs 2–10: `0.60–0.64s`) |
| `Get-Process bash,sleep -ErrorAction SilentlyContinue` | **0** | — | **0 orphan processes** |

*(Raw logs saved to `C:\Users\bharg\.gemini\antigravity\brain\c40eb63c-a3c8-4b7b-873e-1f8e74f4ac4f\scratch\{verify-static,verify-backend-clippy,verify-cargo-tests,verify-bash-cancel}.txt`.)*

---

## 21. Phase 1–3 Regression Assessment

- **Preserved:** All Phase 1–3 baseline contracts remain intact (`823 → 1,038` passed, `+215` net tests, `0` failures); `MIGRATION_1..3_SQL` byte-identical; `active_model_cfg`/`sync.rs`/`router.rs` enforce strict `(provider_id, model_id)`; `stream_reasoning` decoupled from wire `reasoning_effort`; `workspace.rs` updates fields before `bump_policy_generation`; `automations.rs` uses `CancelHandle`; `openagent-sandbox-windows` Job Object + `unsafe` invariants intact.
- **Regressions/gaps to fix:** `IMP-2` (`model_id == None`), `IMP-3` (`connection_id` fallback), `IMP-17` (`output_blocks` reasoning strip), `IMP-25` (`http.rs` unbounded truncate-before-scrub), `IMP-29` (`accumulate.rs` `split_off`), `IMP-33` (5 baseline fmt files & stale `known-gaps.md`).

---

## 22. Legacy Safety Assessment

Selectable `ExecutionMode::Legacy` enforces 6/8 mandatory `R5` safety invariants inside `legacy_safety_invariants_gate` (`auth_header` fail-closed, post-tool rollback retired, 6-field approval identity, `PolicyEpochGate`, AttemptRecord v4 + T0–T5, `run_id` fencing), **but** is weakened by `IMP-7`, `IMP-8`, `IMP-13`, `IMP-14`, `IMP-15`, `IMP-16`, `IMP-25`, and `IMP-33a` (missing Legacy MCP & Job Object assertions in the gate). `I15` (stalled reader-thread leak) and blocking `mcp/http.rs` cancellation remain valid Phase 6 waivers. `Legacy` is **acceptable temporarily as rollback only after** fixing `CRIT-3`/`CRIT-4` and the shared `4.2–4.4` Important defects (`IMP-7..16`, `IMP-25`, `IMP-33a`).

---

## 23. Unified Cutover Readiness

| Cutover Question | Answer |
| --- | --- |
| Is `Unified` execution architecturally complete? | **Nearly — 2 Critical execution defects (`CRIT-1`, `CRIT-2`) and `IMP-1` (`read_artifact` live gating) remain.** |
| Are all mandatory safety invariants enforced? | **No — `CRIT-3` (`ER-C8`), `CRIT-4` (`G6` wire gate), `IMP-2`/`IMP-3` (`P1`), `IMP-4`/`IMP-14`/`IMP-15` (`P5`), and `IMP-7..13` remain open.** |
| Is selectable `Legacy` sufficiently safe? | **No until shared fixes (`IMP-7..16`, `IMP-25`, `IMP-33a`) land.** |
| Are any reported deferrals incompatible with approved Phase 4 design? | **Yes — `READ_ARTIFACT_LIVE_ENABLED = false` (`IMP-1`) violates Tasks `4.7.4`/`4.8.1`/`V5`.** (`MIN_EXACT_SCRUB_LEN=6`, `jsonschema`/`regex` [except `strict: true`], `mcp/http.rs`, and `I15` are compatible w/ noted caveats.) |
| Are the remaining limitations acceptable before cutover? | **No.** |
| Is flipping `ExecutionMode::default()` to `Unified` approved? | **NO — `CHANGES REQUIRED`.** |
| What remediation is required before Audit F and final QA? | Complete Batches 1–5 in §24, re-review fixes, flip `#[default]` to `Unified`, run **Audit F** (unset `OPENAGENT_EXECUTION_MODE`), run live Bifrost `OPENAGENT_LIVE_BIFROST_SMOKE=1`, and run isolated light/dark `/qa`. |

---

## 24. Required Remediation Batches (Dependency-Ordered)

1. **Batch 1 — Security, Secrets & Outbound Wire Gate (Critical/Important, zero schema changes):**
   - `CRIT-4` (`protect.rs` `out != text`), `IMP-18` (`ArtifactStore` `extra_secrets`), `IMP-25` (`http.rs` bounded scrub-before-truncate), `IMP-26` (reparse fail-closed), `IMP-27` (global registry across all secondary/error/`try_emergency_compact` sites), `IMP-28` (`retry_after_raw` custom `Debug` + validation), `IMP-30` (telemetry `openagent.log.*` + symlink + scrub-before-truncate + `0o700`/`0o600`), `IMP-31` (JWT/PEM/image-URL detectors).
2. **Batch 2 — Desktop Worker Safety, Revocation & Provenance (Critical/Important):**
   - `CRIT-3` (retain hung worker `Receiver<()>` in `sessions.rs`/`checkpoints.rs`), `IMP-32a–e` (`cancel_no_unwind` on panic + oversized control handling, `drop(lease_guard)` before `done_tx`, UI-thread I/O + `set_messages` rollback, `StoreWriter::flush` deadline/`shutting_down`, cancellable managed sync), `IMP-2` (`compatibility.rs` `model_id == None`), `IMP-3` (`turn.rs:105` remove `provider.id` fallback), `IMP-6` (thread `connection_id` into completion decoders), `IMP-4` (wire `PolicyEpochHandle::register_if_current`), `IMP-14` (pre-`PostToolUse`/`OnTurnEnd` checks), `IMP-15` (pre-`PlanUpdate` check), `IMP-16` (`git.rs`/`probe_stdio_server`/`hooks.rs` trust threading).
3. **Batch 3 — Recovery, Compaction & Budget Accounting (Critical/Important):**
   - `CRIT-1` (subagent reactive compaction + main fail-closed on compaction error), `CRIT-2` (`mark_dispatched()` strictly pre-wire inside `send_inference_request`), `IMP-21` (per-target `source_kind`), `IMP-22` (`discover.rs` `extract_retry_after_raw` + legacy clamping), `IMP-23` (`DEFAULT_MAX_FALLBACKS`, 120s wait cap, non-streaming fallback decision), `IMP-24` (`guard_compacted_transcript`, system prompt overhead, notice on rejection, `preserved_older` order, SQLite `billed_usage` floor in `new_budget_ledger`), `IMP-5` (`complete.rs` `bytes_received`/`omitted_blocks`), `IMP-17` (`output_blocks` reasoning strip).
4. **Batch 4 — Durability, MCP & Artifact Live Enablement (Important):**
   - `IMP-7` (`batch.rs` propagate `commit_remaining_skipped`, post-T2 bash cancel = `OutcomeUnknown`), `IMP-8` (`read_artifact` cancel retains `AttemptClaim`), `IMP-9` (subagent `PolicyRevoked` T4 + `PendingReconciliation`), `IMP-10` (subagent T2 after policy/lease), `IMP-11` (`startup.rs:70` collect `artifact_refs`), `IMP-12` (WAL-present corrupt DB integrity check before PRAGMAs), `IMP-13` (MCP T2 timing / pre-write abort), `IMP-1` (`READ_ARTIFACT_LIVE_ENABLED = true`, advertise in `registry.rs`, wire `persist_artifact_then_commit` + `build_head_tail_excerpt`, align `16 KiB` head/tail, update V5 test), `IMP-19` (`strict: true` validation/fail-closed), `IMP-20` (`convert.rs` multimodal array parity).
5. **Batch 5 — Bounds, Formatting, Docs & Release Gates (Important/Minor):**
   - `IMP-29` (`accumulate.rs` charge-before-`split_off` + split tests under 600L), `IMP-33a–d` (complete `legacy_safety_invariants_gate` 8/8, barrier-sync `cancel_flag_aborts_bash_promptly`, reconcile `docs/known-gaps.md`, format 5 baseline `features/*` files), plus prioritized Minor cleanups (`MIN-1`..`MIN-20`).
6. **Batch 6 — Re-Review, Cutover, Audit F & Final QA (Only after Batches 1–5 pass):**
   - Narrow independent re-review of Batches 1–5 → flip `ExecutionMode::default()` to `Unified` → run **Audit F** (unset `OPENAGENT_EXECUTION_MODE`) → run `OPENAGENT_LIVE_BIFROST_SMOKE=1` → run isolated light/dark `/qa`.

---

## 25. Valid Phase 5–8 Carry-Forwards

- **Phase 5:** `billed_usage`/pricing/cache-rate schema redesign, `CostBasis::MissingPricingExplicitZero`, integer micro-dollar cleanup, accurate tokenizers, partial/cancelled/subagent attribution (`M-13`, `I-13`, `I-17b`).
- **Phase 6:** Retire `ExecutionMode::Legacy`, `turn/stream/{http,sse}.rs`, `gateway/transport/{stream,events}.rs`, `reqwest::blocking` (incl. `mcp/http.rs` cancellation limit), and `I15` reader-thread waiver.
- **Phase 7:** Full managed-backend SSRF/DNS-rebinding (`G7` 12 requirements), production auth/TLS/quotas/tenant isolation, skill `allowed_tools` enforcement.
- **Phase 8:** Direct vendor-native BYOK live verification, authenticated 3rd-party MCP interop (`jsonschema`/`regex` decision), extended crash/reboot stress tests, circuit breaker tuning, security/secret-leakage certification.

---

## 26. Scope Confirmation

- **Application source modified:** **NO** (0 edits).
- **Tests modified:** **NO** (0 edits).
- **Formatting / dependencies / migrations modified:** **NO** (`git diff --stat -- "*Cargo.toml" "*Cargo.lock"` empty).
- **Real user DB / credentials / keychain / Docker / Bifrost touched:** **NO**.
- **Git commits / branches / worktrees / resets / cleans:** **NO** (HEAD remains `a9b38db`, single worktree, pre-existing dirty tree untouched).
- **Cutover (`ExecutionMode::default()`):** **NOT FLIPPED** (remains `ExecutionMode::Legacy`).
- **Phase 4 closed / `/qa` started / Phase 5 started:** **NO**.
- **Only files created:** This report (`docs/superpowers/reports/2026-12-28-phase-4-independent-review-report.md`) and read-only verification logs under `<appDataDir>\brain\c40eb63c-a3c8-4b7b-873e-1f8e74f4ac4f\scratch\`.

*STOPPING here as requested. Waiting for your review of these findings before any remediation, cutover, `/qa`, closure, or Phase 5 work.*
