# Phase 4 — Complete Remediation and Independent Re-Review Report

- **Date:** 2026-12-29 *(remediation report keyed to `2026-12-28` independent review baseline)*
- **Workspace:** `D:\craft\code-desktop` (branch `main`, HEAD `a9b38db`, single worktree, pre-existing dirty tree preserved)
- **Authoritative Backlog:** [`2026-12-28-phase-4-independent-review-report.md`](2026-12-28-phase-4-independent-review-report.md) (`CHANGES REQUIRED`: 4 Critical, 33 unique Important, 20 Minor)
- **Methodology:** Strict behavioral TDD (`RED -> GREEN`) across Batches R1–R9, targeted surgical fix round for re-review findings (`B-NEW-1`, `E-NEW-1`, `E-NEW-2`, `F-NEW-1..3`, `G-NEW-1`, `G-NEW-2a/b`, `H-NEW-1..3`, `bind_dispatch_signal` narrowing, `target.rs` cleanup), full R10 verification matrix (`3×` default-parallel + `1×` serialized + backend + Clippy + fmt + 7/7 guardrails), and **8 fresh independent hostile re-review tracks (A–H)**.
- **Execution Mode Default:** **`ExecutionMode::Legacy`** (unchanged — `crates/openagent-runtime/src/gateway/handle.rs:34-37`). Cutover was NOT performed.

---

## 1. Executive Verdict

# **Final Verdict: `APPROVED WITH MINOR FINDINGS`**

All **4 Critical (`CRIT-1..4`)** and **33 unique Important (`IMP-1..33`, including all bundled sub-findings)** findings from the hostile independent review — plus all follow-up Important items surfaced during the first re-review pass (`B-NEW-1`, `E-NEW-1`, `E-NEW-2`, `F-NEW-1..3`, `G-NEW-1`, `G-NEW-2a/b`, `H-NEW-1..3`, `bind_dispatch_signal` visibility) — are **remediated, regression-tested, and independently re-reviewed `PASS` across all 8 tracks (A–H)** with **0 Critical** and **0 Important** defects remaining open.

**Why `APPROVED WITH MINOR FINDINGS` (not bare `APPROVED`):** Non-blocking minor observations remain documented (§6, §16), and scheduled pre-cutover/post-cutover gates (`ExecutionMode::default()` flip, **Audit F**, authenticated live Bifrost smoke `OPENAGENT_LIVE_BIFROST_SMOKE=1`, and isolated light/dark desktop `/qa`) have deliberately **not** been executed pending explicit user approval.

---

## 2. All Ten Remediation Batch Results (R1–R10)

| Batch | Scope | Key Findings Closed | Status |
| --- | --- | --- | --- |
| **R1** | Secret isolation & bounded transport | `CRIT-4`, `IMP-25`, `IMP-26`, `IMP-27`, `IMP-28`, `IMP-30`, `IMP-31`, `MIN-18`, `F-NEW-1..3` | **COMPLETE & `PASS`** |
| **R2** | Durable execution & SQLite correctness | `IMP-7`, `IMP-8`, `IMP-9`, `IMP-10`, `IMP-11`, `IMP-12`, `MIN-5..9`, `B-NEW-1` | **COMPLETE & `PASS`** |
| **R3** | Permissions, revocation & MCP safety | `IMP-4`, `IMP-13`, `IMP-14`, `IMP-15`, `IMP-16`, `MIN-10..12` | **COMPLETE & `PASS`** |
| **R4** | Provider identity, canonical replay & schema | `IMP-2`, `IMP-3`, `IMP-5`, `IMP-6`, `IMP-17`, `IMP-19`, `IMP-20`, `MIN-13..16` | **COMPLETE & `PASS`** |
| **R5** | Recovery, compaction & budget accounting | `CRIT-1`, `CRIT-2`, `IMP-21`, `IMP-22`, `IMP-23`, `IMP-24`, `MIN-17`, `E-NEW-1`, `E-NEW-2` | **COMPLETE & `PASS`** |
| **R6** | Production artifact retrieval & real V5 | `IMP-1`, `IMP-18` (zero `#[cfg(test)]` bypasses) | **COMPLETE & `PASS`** |
| **R7** | Desktop lifecycle, concurrency & shutdown | `CRIT-3`, `IMP-32a..e`, `MIN-3`, `MIN-19`, `G-NEW-1`, `G-NEW-2a/b` | **COMPLETE & `PASS`** |
| **R8** | Resource limits & Minor cleanups | `IMP-29` (`accumulate.rs` 690L), `MIN-1..2`, `MIN-4`, `MIN-18`, `MIN-20`, `bind_dispatch_signal` `pub(crate)`, `target.rs` cleanup | **COMPLETE & `PASS`** |
| **R9** | Legacy 8/8, bash cancel sync, fmt & docs | `IMP-33a..d` (`legacy_safety` 8/8, `sync_channel` bash cancel, 5 baseline `features/*` fmt-only, `known-gaps.md`) | **COMPLETE & `PASS`** |
| **R10** | Consolidated matrix & 8-track re-review | `H-NEW-1` (`piped.rs` `let...else`), `H-NEW-2` (`hardening.rs` non-retry assert), `H-NEW-3` (clean full gates), 8/8 tracks `PASS` | **COMPLETE & `PASS`** |

---

## 3. Four Critical Finding Resolutions

| ID | Original Defect | Root Fix & Changed Source | Regression Evidence | Re-Review |
| --- | --- | --- | --- | --- |
| **`CRIT-1`** | Subagent reactive compaction was a no-op; main-agent swallowed `Err` and resent uncompacted payload | Shared `compact_for_overflow_retry` (`session/freehand/compaction.rs:198-223`) enforces cancel, `compact_preserving_protected`, `scrub_and_guard_projection`, and shrink check (`after_bytes < before_bytes && after_tokens <= before_tokens`). Wired in both main (`unified_helpers.rs:255-276`) and subagent (`subagent/unified_call.rs:157-182`). `E-NEW-2` added `DecisionInput::already_compacted` (`recovery/mod.rs:332`, `coordinator.rs:172-177,535`) preventing repeat compaction of an unchanged slice. | `r5_safety` tests + `recovery::tests::e_new_2_repeat_context_overflow_does_not_recompact_unchanged_slice` (RED: `[Initial, CompactionResend, CompactionResend, CompactionResend]`; GREEN: `[Initial, CompactionResend]`, `HttpPolicy`) | **Track E `PASS`** |
| **`CRIT-2`** | `BudgetReservation::mark_dispatched()` fired pre-admission; error-variant heuristic leaked pre-wire failures into `outstanding_uncertain_tokens` | Authoritative `dispatched_flag: Arc<AtomicBool>` bound via `pub(crate) fn bind_dispatch_signal` (`recovery/budgets.rs:336`, narrowed from `pub` in surgical round) in `attempt_dispatch.rs:152` and `subagent/unified_call.rs:465`. Flipped strictly post-cancel/deadline inside `gateway/client/http.rs:267-269` immediately before `req.send()`. `BudgetReservation::phase`/`Drop` (`budgets.rs:314-322,377-387`) refund 100% when `PreDispatch`. | `r5_safety` pre-admission/cancel/overload tests + Track A public API scan confirming zero `Arc<AtomicBool>` exposed | **Tracks A & E `PASS`** |
| **`CRIT-3`** | `delete_session`/`restore_checkpoint` dropped timed-out worker `Receiver<()>` handles | `wait_for_workers_retaining` + `restore_session_workers` (`apps/desktop/src/app/run_state.rs:203-243,307-334`, `sessions.rs:277-325`, `checkpoints.rs:167-225`) retain still-live workers across consecutive attempts and shutdown. `G-NEW-2a/b` added fail-closed `WaitStatus::{Done, TimedOut}` + `WorkerWaitSignal` signaled directly inside the background closure (`sessions.rs:304,309`, `checkpoints.rs:181,201,208`), drained synchronously by `ordered_shutdown()` (`mod.rs:148-167`, `shutdown.rs:229-249`) where `Disconnected` and `TimedOut` both fail closed. | `r7_lifecycle::crit3_timeout_retains_worker_handles_across_delete_restore_and_shutdown` + `g_new_2_drain_all_workers_sees_in_flight_wait_lease` (covering `mark_done()`, panic `drop()`, `mark_timed_out()`) | **Track G v2 `PASS`** |
| **`CRIT-4`** | `protect_outbound_text` used `[REDACTED]` marker-count delta, allowing raw PEM/secrets containing `[REDACTED]` to bypass the wire gate | Replaced marker-count delta with exact change tracking `if out == text { 0 } else { after_markers.saturating_sub(before_markers).max(1) }` (`config/secrets/protect.rs:158-167`); wire gate in `gateway/client/runner/mod.rs` never sends original bytes when changed. | `config::secrets::tests` (line 692) + `gateway::client::runner::tests` (line 184) | **Track F `PASS`** |

---

## 4. All 33 Important Finding Resolutions

| ID | Summary of Resolution | Key Source Locations | Re-Review |
| --- | --- | --- | --- |
| **`IMP-1`** | Flipped `READ_ARTIFACT_LIVE_ENABLED = true`, aligned `EXCERPT_HEAD_BYTES`/`EXCERPT_TAIL_BYTES = 16 * 1024`, removed `allow_read_artifact_for_test` and stale `"pending G6"` error, registered & advertised `read_artifact` in `registry.rs` (omitting `additionalProperties` for Gemini preset compat; unknown keys strictly rejected in `execute_read_artifact_call`), wired `persist_artifact_then_commit` Audit C spill in `bash.rs` and `mcp_call.rs` (>32 KiB). | `artifacts/types.rs`, `tool/tools/registry.rs`, `turn/tool/{bash,extensions}.rs`, `ext_tools/mcp_call.rs`, `unified_main_turn.rs` | **Track D `PASS`** |
| **`IMP-2`** | `model_id_matches` now fails closed on `None`, empty/whitespace, and mismatch: `matches!((source, target), (Some(a), Some(b)) if !a.trim().is_empty() && a == b)`. | `openagent-protocol/src/messages/compatibility.rs:139,325-331` | **Track A `PASS`** |
| **`IMP-3`** | Removed `provider.id` fallback in `resolve_provider_connection_id`; empty/whitespace maps to `None`; immutable `conn` ID assigned on creation in `providers.rs`. | `apps/desktop/src/app/turn.rs:108-116,363,379`, `providers.rs` | **Track A `PASS`** |
| **`IMP-4`** | Wired `PolicyEpochHandle::register_if_current`/`unregister` via RAII `PolicyEpochRegistrationGuard` strictly before dispatch in main-agent (`stream`/`complete`) and subagent `Unified` paths; stale gen refunds reservation (`0`). | `gateway/handle.rs:655-706`, `attempt_dispatch.rs:130-150`, `subagent/unified_call.rs:442-462` | **Track A `PASS`** |
| **`IMP-5`** | Preserved `bytes_received`, `req.compiled.omitted_blocks`, and `ToolExecutionEligibility::Blocked(...)` via `with_partial` on all 5 `parse_completion_payload` error paths. | `gateway/client/runner/complete.rs:41-42,63-74,115-135,163-206` | **Track A `PASS`** |
| **`IMP-6`** | Threaded `connection_id: Option<&str>` directly into all 4 non-streaming completion decoders, stamping `.with_provenance(conn_id, model_id)` at every `OpaqueBlock::new`. | `openai_chat/decode.rs:435-498`, `openai_responses/completion.rs:15-96`, `anthropic/completion.rs:13-121`, `gemini/decode.rs:61-420`, `gateway/mod.rs:697-731` | **Track A `PASS`** |
| **`IMP-7`** | Eliminated swallowed `commit_remaining_skipped` errors; `BashCallOutcome::Cancelled { post_dispatch }` writes `OutcomeUnknown` (never `CancelledBeforeDispatch`) and runs T5 even on T4 failure. | `turn/tool/bash.rs:302-357`, `turn/tool/batch.rs:689-716` | **Track B `PASS`** |
| **`IMP-8`** | `ReadArtifactOutcome::Cancelled/PolicyRevoked` carry `claim`; `batch.rs` runs `finalize_or_record_t5` on T4 `Err` and locks `committed_slots[slot_idx] = Some(OutcomeUnknown)`. | `turn/tool/extensions.rs:730-804`, `turn/tool/batch.rs:849-898` | **Track B `PASS`** |
| **`IMP-9`** | Subagent `PolicyRevoked` and `Completed` both surface T4 errors and route T5 through `finalize_or_record_t5` with `blocks_key` redispatch blocking. | `subagent/runner.rs:451,514-625` | **Track B `PASS`** |
| **`IMP-10`** | Moved `prepare_and_dispatch_attempt` strictly after allowlist, policy-gen, arg-parse, read-only, permission, lease, and `authorize_and_enter` checks. | `subagent/bash.rs:84-230` | **Track B `PASS`** |
| **`IMP-11`** | Desktop startup runs `reconcile_startup_attempts_on_boot`, scanning main and subagent transcripts (symlink/size/count capped) to collect real artifact refs outside SQLite transactions. | `apps/desktop/src/app/startup.rs:86-277`, `storage/db/reconcile.rs:124-212` | **Track B `PASS`** |
| **`IMP-12`** | WAL-present DB open runs RO `integrity_check` (bypassing only `ReadOnly`/`CannotOpen`), drops RO handle, then runs RW `integrity_check` with only `busy_timeout` set before `configure_connection` or DDL. | `storage/db/mod.rs:101-137` | **Track B `PASS`** |
| **`IMP-13`** | Split MCP calls into two-phase `prepare_call` -> T2 -> `dispatch_prepared` with zero `McpSlot` held across SQLite; proven pre-write errors finalize `FailedPreDispatch` (`dispatch_count = 0`). | `mcp/pool.rs:270-505`, `ext_tools/mcp_call.rs` | **Track C `PASS`** |
| **`IMP-14`** | Re-checks `policy_generation_is_current` and cancel immediately before `PostToolUse` (bash/MCP) and `OnTurnEnd` hooks. | `turn/tool/bash.rs`, `ext_tools/mcp_call.rs`, `turn/usage_billing.rs` | **Track C `PASS`** |
| **`IMP-15`** | `UpdatePlanOutcome::{Continue, Cancelled, Revoked}` checks cancel + policy gen before execution and `PlanUpdate`. `B-NEW-1` closed T4-error T5 finalization + unconditional `committed_slots` lock. | `turn/tool/extensions.rs`, `turn/tool/batch.rs:325-372` | **Tracks B & C `PASS`** |
| **`IMP-16`** | Threaded `WorkspaceTrust` into `McpStdioSession::spawn`, `probe_mcp_server*`, and `hooks.rs`; `run_git` disables `core.fsmonitor`, `core.hooksPath`, `core.pager`, `diff.external`, and sets `GIT_PAGER=cat`. | `mcp/stdio.rs`, `mcp/probe.rs`, `config/agent/hooks.rs`, `project/git.rs` | **Track C `PASS`** |
| **`IMP-17`** | `strip_reasoning_content_from_transcript` strips `output_blocks` reasoning alongside `reasoning_content` and `canonical_blocks` (outbound-only; durable transcript unchanged). | `session/freehand/compaction.rs` | **Track D `PASS`** |
| **`IMP-18`** | Threaded `extra_secrets` into `ArtifactStore::put`, `read_text_range`, and `persist_artifact_then_commit`; added `config.api_key` to `secret_values_owned`. | `session/freehand/artifacts/mod.rs`, `turn/mod.rs` | **Track D `PASS`** |
| **`IMP-19`** | Added `validate_openai_strict_schema` rejecting unverified/non-compliant `strict: true` schemas across Chat/Responses tools and `ResponseFormat`. | `gateway/schema/`, `openai_chat.rs`, `openai_responses.rs` | **Track D `PASS`** |
| **`IMP-20`** | Strict `parse_multimodal_tool_result_array` parity with `ToolResultContent`, preserving text-only `Blocks([Text])` and emitting `InvalidMultimodalToolResult` without silent placeholders. | `gateway/transport/convert.rs` | **Track D `PASS`** |
| **`IMP-21`** | Resolved `source_kind` per target (`target_source_kinds.get(state.target_index)`); `SelfHostedGateway`/`ManagedBackend` stay at `0` client transport retries across mixed fallback chains. | `gateway/recovery_types.rs:182-190`, `recovery/coordinator.rs:124,520-526`, `unified.rs:372-373` | **Track E `PASS`** |
| **`IMP-22`** | `router.rs:68-100` delegates to `parse_retry_after` without clamping (declines `> 30s`); `discover.rs` uses `extract_retry_after_raw` pre-drain; `transport/stream.rs` aligned. | `gateway/router.rs:68-100`, `gateway/client/runner/discover.rs`, `transport/stream.rs` | **Track E `PASS`** |
| **`IMP-23`** | `DEFAULT_MAX_FALLBACKS = 6`, `DEFAULT_MAX_TOTAL_WAIT = 120s` enforced in `coordinator.rs:133`; non-streaming fallback targets skipped pre-dispatch with `HarnessNotice` (`unified.rs:351-371`). `E-NEW-1` aligned `handle_terminal_turn_failure` to `&effective_specs`. | `recovery/budgets.rs:15-17`, `coordinator.rs:133`, `unified.rs:351-371,612-624`, `attempt_dispatch.rs:485-545` | **Track E `PASS`** |
| **`IMP-24`** | Accounted `system_prompt_overhead` + `tool_schema_overhead` in `0.82` trigger, wired `guard_compaction_candidate`, emitted `HarnessNotice` on rejection, preserved chronological order in `compact_preserving_protected`, floored `new_budget_ledger` with `effective_initial_session_usage`. | `unified_helpers.rs:153-227`, `compaction.rs:254-264`, `session/context/compact.rs:195-269`, `usage.rs:279-309` | **Track E `PASS`** |
| **`IMP-25`** | Bounded legacy HTTP error read (`64 KiB + 1`), drops trailing incomplete line/token on truncation, scrubs full string before capping excerpt to 400 chars. | `session/freehand/turn/stream/http.rs:22-59` | **Track F `PASS`** |
| **`IMP-26`** | Fail-closed JSON reparse on scrubbed outbound payloads with `SecretBlocked` notices (plus bounded error-body omission in `gateway/client/http.rs:459-534`, `transport/stream.rs:25-40`). | `unified_helpers.rs`, `subagent/unified_call.rs`, `gateway/client/http.rs:459-534` | **Track F `PASS`** |
| **`IMP-27`** | Routed `RedactedMessage`, `subagent/runner.rs`, refusal/error formatting, `try_emergency_compact`, and (`F-NEW-2`) `gateway/client/http.rs::scrub_with_credential` (`188-194`) through `scrub_text_with_registry`. | `gateway/client/http.rs:188-194`, `config/secrets/protect.rs`, `subagent/runner.rs`, `compaction.rs` | **Track F `PASS`** |
| **`IMP-28`** | Custom `fmt::Debug` on `GatewayError` redacts invalid `retry_after_raw` as `"<redacted>"`; duplicate/conflicting/oversized/non-ASCII `Retry-After` headers rejected. | `gateway/client/error.rs:437-453,547-564` | **Track F `PASS`** |
| **`IMP-29`** | `accumulate.rs` (`690L` < 800L after splitting `accumulate_tests.rs`) checks limits and charges before `split_off` and `TextDelta`/`ReasoningDelta`/`RefusalDelta` mutations. | `gateway/accumulate.rs:147-315`, `gateway/accumulate_tests.rs` | **Track F `PASS`** |
| **`IMP-30`** | `is_safe_rolling_log_file` filters to `openagent.log.*` + rejects symlinks/reparse points; tail-cut drops partial leading line before redaction; post-redaction UTF-8 cap; Unix `0o700`/`0o600`. | `config/telemetry/diagnostics.rs:235-333`, `logging.rs`, `crash.rs` | **Track F `PASS`** |
| **`IMP-31`** | JWT covers `eyAi`/`ewo`/`ewk`/`ew0`/unsigned/oversized (`F-NEW-1` added `b"ewo"`/`b"ewk"`, removed bogus `b"ewi"`, tested raw JWTs without `Bearer `); PGP + unclosed PEM tail; AWS `AKIA`/`ASIA`/`ABIA`/`ACCA`; `data:image` escaped/URL-encoded secrets. `F-NEW-3` preserves JSON protocol-enum keys under short (`4..=5` char) secrets while scrubbing prose and `>= 6` char secrets everywhere. | `config/secrets/protect.rs:50-56,94-154,311-383,533-538`, `config/secrets/mod.rs:39-46`, `telemetry/redact.rs:55-60` | **Track F `PASS`** |
| **`IMP-32`** | **Bundle (a–e):** (a) `cancel.cancel_no_unwind()` on worker panic + `PushOutcome::{Sent, ClosedOrCancelled, DroppedOversize}` preserving relay loop; (b) `automations.rs` LIFO drop order releases `lease_guard` strictly before `done_tx.send(())`; (c) blocking disk/git I/O moved off UI thread + `LocalStore::set_messages` rollback + `G-NEW-1` checkpoint-before-write/fence/inactive-store update; (d) `StoreWriter::flush` enforces real `Condvar` deadline + `shutting_down`; (e) `sync_with_enrollment_cancellable` races `CancelToken` on connect/send/chunk read. | `turn.rs:61-77`, `bridge.rs:178-240`, `automations.rs:193-231`, `workspace.rs:88-96`, `checkpoints.rs:58-490`, `shutdown.rs:88-145`, `managed.rs:380-402` | **Track G v2 `PASS`** |
| **`IMP-33`** | **Bundle (a–d):** (a) `legacy_safety_invariants_gate` expanded to **8/8** (adding Legacy MCP timeout/EOF/`Content-Length` + Legacy Windows Job Object tree-kill); (b) `cancel_flag_aborts_bash_promptly` synchronized via `sync_channel(1)` readiness (`< 1s`); (c) `docs/known-gaps.md` reconciled; (d) 5 committed baseline `features/*` files formatted (whitespace-only). | `tests/phase4_integration/legacy_safety.rs:1-575`, `core_loop.rs:82-128`, `docs/known-gaps.md`, 5 `features/*` files | **Track H `PASS`** |

---

## 5. Bundled Sub-Finding Resolutions

- **`IMP-32a`:** Panic `cancel_no_unwind()` + `DroppedOversize` non-fatal relay (`PASS` — `r7_lifecycle.rs:148-233`).
- **`IMP-32b`:** Lease drops strictly before `done_tx.send(())` on normal, early-return, and unwind exits (`PASS` — `r7_lifecycle.rs:237-297`).
- **`IMP-32c`:** UI-thread disk/git moved off-thread + `LocalStore::set_messages` rollback + `G-NEW-1` `compact_active_context` safe order/fence (`PASS` — Track G v2).
- **`IMP-32d`:** `StoreWriter::flush` real `Condvar` deadline + `shutting_down` (`PASS` — `shutdown.rs:533-579`).
- **`IMP-32e`:** `sync_with_enrollment_cancellable` async `reqwest` + `CancelToken` (`PASS` — `managed.rs:380-402`).
- **`IMP-33a`:** 8/8 `legacy_safety_invariants_gate` (`PASS` — `legacy_safety.rs:1-575`).
- **`IMP-33b`:** Deterministic `sync_channel(1)` bash cancellation (`PASS` — `core_loop.rs:82-128`, 4/4 runs in R10).
- **`IMP-33c`:** `docs/known-gaps.md` updated to remove stale claims and reflect 8/8 re-review status (`PASS`).
- **`IMP-33d`:** All 5 baseline `features/*` files (`composer_bar.rs`, `render.rs`, `body.rs`, `overview.rs`, `shell.rs`) fmt-clean with strictly formatting-only diffs (`FMT_EXIT=0`, `FMT_FINAL_EXIT=0`).
- **Surgical re-review round closures:** `B-NEW-1` (`batch.rs:325-372`), `E-NEW-1` (`unified.rs:612-624`), `E-NEW-2` (`coordinator.rs:172-177,535`), `F-NEW-1` (`protect.rs:533-538`), `F-NEW-2` (`http.rs:188-194`), `F-NEW-3` (`protect.rs:311-383` + docs), `G-NEW-1` (`checkpoints.rs:339-490`), `G-NEW-2a/b` (`WaitStatus`/`WorkerWaitSignal`), `H-NEW-1` (`piped.rs:251-258`), `H-NEW-2` (`hardening.rs:129-165`), `H-NEW-3` (`r10-final-gates.txt`), `bind_dispatch_signal` narrowed to `pub(crate)` (`budgets.rs:336`), `target.rs` stale `#[allow(dead_code)]` cleaned.

---

## 6. Minor Finding Dispositions (`MIN-1..20`) & Non-Blocking Re-Review Notes

| ID | Disposition |
| --- | --- |
| `MIN-1` | **FIXED** — stale `#[allow(dead_code)]` / comments removed in `gateway/target.rs` and `gateway/client/mod.rs`. |
| `MIN-2` | **VERIFIED SAFE** — redundant eligibility merge in `attempt_dispatch.rs` fails closed. |
| `MIN-3` | **FIXED** — `turn.rs:478` reads `self.gateway_handle.execution_mode()` instead of re-reading env across runs. |
| `MIN-4` | **ACCEPTED AS-IS** — intentionally `pub` under `gateway::handle` without widening crate root. |
| `MIN-5` | **ACCEPTED PER SPEC** — `ToolOutcomeKind::Failed -> AttemptState::Confirmed` per Spec §8 (neither auto-retries). |
| `MIN-6` | **FIXED** — compact JSON for transcripts (`transcript/io.rs:138`, non-transcript else stays pretty); `retry_windows_rename` wired in `migrations.rs:480-483,521-530,558-564`. |
| `MIN-7` | **FIXED** — `PreBashNodeSnapshot` covers legacy tool nodes lacking `outcome`. |
| `MIN-8` | **FIXED** — pre-exec git-worktree aborts invoke `on_child_done` immediately. |
| `MIN-9` | **FIXED** — `preflight_migration_v4`, `prepare_attempt` `AlreadyClaimed` mapping, `workspace_leases` in `restore_operational_backup`. |
| `MIN-10` | **FIXED** — legacy `evaluate_mcp_permission` rejects bare `*` and `mcp__*`. |
| `MIN-11` | **FIXED** — `read_bounded_line` performs incremental `try_grow` before buffering. |
| `MIN-12` | **FIXED / DOCUMENTED** — `run_terminal_command` gated `#[cfg(test)]`; `expires_at: None` documented on `PendingApprovalSlot`. |
| `MIN-13..16` | **FIXED** — refusal redaction & dead branch cleanup (`MIN-13`), corrupt flat `opaque_blocks` handling (`MIN-14`), wire cap check (`MIN-15`), `artifacts/artifacts` test double-nesting (`MIN-16`). |
| `MIN-17` | **FIXED** — R5 cleaned stale comments and aligned recovery/subagent budget docs. |
| `MIN-18` | **FIXED** — `try_apply_auth` fail-closed, `managed.rs::sync_catalog` origin/redirect checks, `seen_reasoning_ids` bounded to `max_opaque_blocks` before insert. *(Residual minor: legacy blocking `scrub_with_key` in `gateway/discovery.rs:88-93` & `transport/stream.rs:48-53`.)* |
| `MIN-19` | **FIXED** — `invalidate_workspace_instructions_cache` wired and tested (`r7_lifecycle.rs:299-307`). *(Residual minor: `LocalStore::add_checkpoint` lacks in-memory rollback on `save()` error; `checkpoints.rs:79,421` bypass `store_writer`; `workspace.rs:80` refreshes skills synchronously.)* |
| `MIN-20` | **FIXED** — `live.rs` doc updated; unrelated `.spannercg/.gitignore` and `spannercg.json` deletions preserved untouched. |

**Non-blocking re-review observations:** (1) `drain_in_flight_waits` couples `TimedOut` consumption to sender drop (`run_state.rs:222-230`); (2) same-tick outer `cx.spawn` deferral before `background_executor().spawn` in `sessions.rs`/`checkpoints.rs` (safe, worst-case 2s wait); (3) `g_new_2` test name/sync coverage; (4) `piped.rs:251-253` collapses `Disconnected` into timeout text; (5) `hardening.rs:159-163` `calls.log` omits PID; (6) `handle_attempt_failure` keeps target 0's `last_target_index`/`last_error_class` if target 1 fails pre-stream; (7) `migrations.rs` rollback `retry_windows_rename` drops secondary `Err`; (8) `protect.rs:55-56` doc wording (`1..=2` trimmed whole-value vs `3..=5` ASCII word-boundary); (9) `accumulate.rs:447-473` `ToolCallComplete` pre-existing slot mutation order; (10) `target.rs` 5 test-only `#[cfg_attr(not(test), allow(dead_code))]` items. None affect correctness, durability, security, or cutover safety.

---

## 7. RED / GREEN Evidence Summary

- **R1–R9:** Each batch reproduced defects through production entry points before applying fixes and recording targeted GREEN runs (recorded in session transcripts and `phase4-progress.md`).
- **Final surgical round (`task-382` RED → `task-445`/`task-457` GREEN):**
  - `f_new_2_scrub_with_credential_uses_global_registry`: **RED** (`reg_fnew2_canary_value_987654` leaked) → **GREEN**.
  - `f_new_3_short_secret_preserves_json_protocol_enum_keys`: **RED** (`role` became `"[REDACTED]"`) → **GREEN**.
  - `e_new_2_repeat_context_overflow_does_not_recompact_unchanged_slice`: **RED** (`[Initial, CompactionResend, CompactionResend, CompactionResend]`) → **GREEN** (`[Initial, CompactionResend]`, `HttpPolicy`).
  - `f_new_1_jwt_lf_and_tab_headers_redacted`: updated to raw JWTs (no `Bearer ` prefix) testing `ewo`/`ewk` → **GREEN**.
  - `g_new_1` & `g_new_2` (`mark_done()`, panic `drop()`, `mark_timed_out()`): **GREEN** across `PARALLEL 1/2/3` and `SERIALIZED`.
  - `piped_process_kill_terminates_concurrent_bash_trees_under_two_seconds` & `mcp_stdio_partial_write_timeout_and_eof_map_to_outcome_unknown_without_retry`: **GREEN** across all 4 runs in `r10-final-gates.txt`.

---

## 8. Production-Path Integration Evidence

- Main-agent `Unified` (`turn/stream/unified.rs`) and subagent `Unified` (`subagent/unified_call.rs`) execute strictly through `GatewayClient::{stream_with_partial, complete_with_partial}` with zero fallback to legacy HTTP or raw `reqwest`.
- All 4 provider APIs (`OpenAiChat`, `OpenAiResponses`, `Anthropic`, `Gemini`) carry explicit `connection_id` provenance, strict schema checks, canonical block replay, and multimodal parity.
- All `V1–V9` checkpoints pass through real production paths with **zero `#[cfg(test)]` feature-gate bypasses** (`unified_main_turn.rs`, `unified_subagent.rs`, `phase4_lifecycle.rs`, `http_probes.rs`).

---

## 9. Security & Secret-Isolation Assessment

- **PASS.** `CRIT-4` marker-delta bypass eliminated; `IMP-18`, `IMP-25..28`, `IMP-30`, `IMP-31`, `F-NEW-1..3` all verified `PASS` by Track F.
- Global registry scrubbing covers primary, secondary, refusal, error, compaction, artifact, diagnostic, and subagent paths.
- Short registered credentials (`4..=5` chars) are scrubbed at the final outbound wire gate with word boundaries outside JSON protocol-enum keys, and `1..=5` chars are checked inside crypto metadata (`1..=2` exact trimmed match, `3..=5` word-bounded).
- Redirect rejection (`Policy::none()`), retry suppression (`retry::never()`), exact origin binding, telemetry symlink/`openagent.log.*` filtering, and Unix `0o700`/`0o600` permissions are enforced.

---

## 10. Durability & Crash-Consistency Assessment

- **PASS.** `MIGRATION_1..3_SQL` verified byte-identical to `HEAD`; Migration v4 and atomic execution claims intact; WAL-present corrupt DBs run `integrity_check` before PRAGMAs/DDL (`IMP-12`); startup reconciliation collects real artifact refs (`IMP-11`); `IMP-7..10` and `B-NEW-1` close every swallowed T4/T5 error and post-T2 cancel downgrade across bash, `read_artifact`, `update_plan`, and subagents.
- Never claims exactly-once external side effects: ambiguous post-dispatch outcomes finalize conservatively as `OutcomeUnknown` without auto-retry.

---

## 11. Recovery & Budget Assessment

- **PASS.** `CRIT-1`, `CRIT-2`, `IMP-21..24`, `E-NEW-1`, `E-NEW-2`, and `bind_dispatch_signal` narrowing all verified `PASS` by Tracks A & E.
- Reactive compaction runs identically in main and subagent paths with shrink rejection and `!already_compacted` guard; `BudgetReservation` uses authoritative pre-wire dispatch signals; per-target `source_kind` keeps Bifrost at `0` client transport retries; `DEFAULT_MAX_FALLBACKS = 6`, `DEFAULT_MAX_TOTAL_WAIT = 120s`, `48`-send run cap, and `Retry-After` minimum-delay semantics hold.

---

## 12. Artifact Retrieval (`V5`) Assessment

- **PASS.** `READ_ARTIFACT_LIVE_ENABLED = true`; `EXCERPT_HEAD_BYTES = 16 KiB` / `EXCERPT_TAIL_BYTES = 16 KiB`; `read_artifact` advertised in `registry.rs` with strict unknown-key rejection; `persist_artifact_then_commit` Audit C spill wired in `bash.rs` and `mcp_call.rs` (>32 KiB) with `extra_secrets` protection; real end-to-end `V5` passes with zero test-only overrides.

---

## 13. Desktop Lifecycle Assessment

- **PASS.** `CRIT-3`, `IMP-32a..e`, `G-NEW-1`, and `G-NEW-2a/b` verified `PASS` by Track G v2.
- Live worker handles stay retained across consecutive delete/restore timeouts and shutdown; `WaitStatus`/`WorkerWaitSignal` prevents both false-clean panic disconnects and false-2s UI-thread `.await` timeouts during healthy concurrent waits; worker panic calls `cancel_no_unwind()`; oversized control events preserve the relay loop; `StoreWriter::flush` enforces its deadline; managed sync is cancellable.

---

## 14. Legacy Safety `8/8` Assessment

- **PASS.** `crates/openagent-runtime/tests/phase4_integration/legacy_safety.rs:1-575` enforces all **8/8** approved invariants: (1) default `ExecutionMode::Legacy`/env parse; (2) fail-closed `auth_header`; (3) post-tool `revert_from_backup` retired; (4) 6-field approval identity; (5) `PolicyEpochGate` revocation; (6) `AttemptRecord` v4 + T0–T5 post-reopen; (7) Legacy MCP timeout/EOF/`Content-Length` safety; (8) Legacy Windows Job Object process-tree kill on cancel. Passed in all 4 R10 test runs.

---

## 15. Complete Verification Matrix (`r10-final-gates.txt`)

| Command / Check | Exit | Exact Result |
| --- | --- | --- |
| `cargo check -j 1 --workspace` | **0** | Clean compile |
| `cargo fmt --all -- --check` | **0** | Clean (`FMT_EXIT=0` & post-brace-fix `FMT_FINAL_EXIT=0`) |
| `cargo clippy -j 1 --workspace --all-targets -- -D warnings` | **0** | Zero warnings/errors (`CLIPPY_EXIT=0` & `CLIPPY_DT_NOW=0`) |
| `powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1` | **0** | **7/7 PASS** (`arch-check`, `file-size` [10 monitor-only WARN >800L; `accumulate.rs` = 690L], `folder-shape`, `doc-check`, `feature-io-check`, `typography-check`, `motion-check`) |
| `backend/`: `node --test test/*.test.mjs` | **0** | **3 passed, 0 failed, 0 skipped** |
| `cargo test -j 1 --workspace` (Run 1 — default-parallel) | **0** | **1,107 passed; 0 failed; 2 ignored** (`8m 00.84s`) |
| `cargo test -j 1 --workspace` (Run 2 — default-parallel) | **0** | **1,107 passed; 0 failed; 2 ignored** (`2m 24.47s`) |
| `cargo test -j 1 --workspace` (Run 3 — default-parallel) | **0** | **1,107 passed; 0 failed; 2 ignored** (`1m 30.02s`) |
| `cargo test -j 1 --workspace -- --test-threads=1` (Serialized) | **0** | **1,107 passed; 0 failed; 2 ignored** (`4m 00.27s`) |
| Per-binary counts (identical all 4 runs) | — | `desktop` 42, `chat` 52, `inspector` 3, `settings` 7, `workspace` 0, `protocol` 47, `runtime` lib 840+2ign, `phase4_integration` 17, `sandbox-windows` 18, `theme` 80, doc-test 1 |
| Orphan processes (`bash`/`sleep`) | **0** | `ORPHANS=0` |
| `git diff --stat -- "*Cargo.toml" "*Cargo.lock"` | **0** | Empty diff (zero new dependencies) |
| `ExecutionMode::default()` | — | Confirmed **`ExecutionMode::Legacy`** (`gateway/handle.rs:34-37`) |
| `MIGRATION_1..3_SQL` | — | Byte-identical to `HEAD` (`a9b38db`) |

---

## 16. Eight Independent Re-Review Results

| Track | Scope | Final Verdict | Critical / Important |
| --- | --- | --- | --- |
| **A** | Runtime architecture & provider integration | **`PASS`** | 0 / 0 |
| **B** | Durable execution, SQLite & crash consistency | **`PASS`** | 0 / 0 |
| **C** | Tool execution, permissions, MCP & Windows safety | **`PASS`** | 0 / 0 |
| **D** | Canonical transcript, multimodal, schemas & artifacts | **`PASS`** | 0 / 0 |
| **E** | Recovery, budgets & context engineering | **`PASS`** | 0 / 0 |
| **F** | Secrets, transport security & bounded resources | **`PASS`** | 0 / 0 |
| **G** | Desktop event bridge, concurrency & lifecycle *(v2)* | **`PASS`** | 0 / 0 |
| **H** | Integration evidence, test quality & release gates | **`PASS`** | 0 / 0 |

---

## 17. Original Finding Traceability

All findings from the independent review report are traced below against their original IDs without redefinition:

- **`CRIT-1..4`:** **4/4 `VERIFIED` (`PASS`)** — see §3.
- **`IMP-1..33` (incl. all bundled sub-findings):** **33/33 `VERIFIED` (`PASS`)** — see §4 & §5.
- **`MIN-1..20`:** **18 `FIXED`/`VERIFIED SAFE`/`ACCEPTED PER SPEC`, 2 residual minor non-blocking notes (`MIN-18` legacy `scrub_with_key`, `MIN-19` `add_checkpoint` rollback/`store_writer`)** — see §6.
- **Decisions & Contracts (`D1–D9`, `R1–R6`, `A–J`, `P1–P8`):** All Phase 4 defects previously rated `FAILED`/`PARTIAL` (`D1–D6`, `D9`, `R4`, `R5`, `R6`, `C–I`, `P1`, `P4–P8`) are now **`VERIFIED`** (`R5` cutover flip itself remains intentionally pending user approval).
- **Original Batches (54 Investigation + 37 Engineering Review + 48 Hostile Design + 60 Hostile Plan + 37 Gap-Closure):** Every finding previously open due to `CRIT-1..4` or `IMP-1..33` is now **`VERIFIED`**; only **`I15`** (Legacy-only until Phase 6) and **`GRD-6` / `Audit F`** (pending cutover) remain outside `VERIFIED`.
- **`G1–G8`:** `G1` **`VERIFIED`**, `G2` **`VERIFIED`** (zero-dep fail-closed + `strict: true` check), `G3` **`VERIFIED`**, `G4` **`VERIFIED`**, `G5` **`VERIFIED`**, `G6` **`VERIFIED`**, `G7` **`VALID DEFERRAL`** (Phase 7), `G8` **`VERIFIED`**.
- **`Audits A–F`:** `Audit A` **`VERIFIED`**, `Audit B` **`VERIFIED`**, `Audit C` **`VERIFIED`**, `Audit D` **`VERIFIED`** (explicit RED→GREEN recorded for remediation), `Audit E` **`VERIFIED`**, `Audit F` **`NOT VERIFIED`** *(scheduled post-cutover — NOT executed)*.
- **`V1–V9`:** **`V1–V9` all `PASS`** on real production paths with zero `#[cfg(test)]` backdoors (`V5` live `read_artifact` enabled and verified end-to-end).

---

## 18. Remaining Valid Deferrals & Unverified Surfaces

1. **`I15` Legacy blocking reader-thread leak:** Waived on `ExecutionMode::Legacy` only until Phase 6 retires `Legacy`; mitigated on shutdown by 2s wait + gated `StoreWriter` + retained `SqliteWriter`.
2. **Blocking `mcp/http.rs` cancellation (`HR2-5`):** Retires with `reqwest::blocking` in Phase 6; `shutdown_all` uses `try_lock()`.
3. **Zero `jsonschema`/`regex` dependencies:** Authorized fail-closed deferral (now including `strict: true` validation/rejection per `IMP-19`); full external schema engine deferred to Phase 8 decision.
4. **Managed backend SSRF/DNS-rebinding (`G7`):** Phase 7 scope.
5. **Billed usage schema redesign / pricing / micro-dollars:** Phase 5 scope.
6. **Live authenticated verification:** `OPENAGENT_LIVE_BIFROST_SMOKE=1` and isolated light/dark desktop `/qa` remain scheduled before official Phase 4 closure; vendor-native BYOK live verification remains a **Phase 8** gate.

---

## 19. Production Cutover Readiness Recommendation

- **Is `Unified` architecturally complete and safe for cutover?** **YES** — all 4 Critical and 33 Important defects are closed and verified across 8/8 `PASS` independent re-reviews, 3× parallel + 1× serialized workspace runs (`1,107/0/2`), Clippy `-D warnings`, `cargo fmt`, 7/7 guardrails, and 3/3 backend tests.
- **Is selectable `Legacy` safe as rollback?** **YES** — 8/8 `legacy_safety_invariants_gate` pass, with `I15` and blocking `mcp/http.rs` cleanly waived until Phase 6.
- **Recommended next steps (awaiting explicit user approval):**
  1. Flip `ExecutionMode::default()` from `Legacy` to `Unified`.
  2. Run **Audit F** (unset `OPENAGENT_EXECUTION_MODE`).
  3. Run `OPENAGENT_LIVE_BIFROST_SMOKE=1` against live Bifrost.
  4. Run isolated light/dark desktop `/qa` smoke.
  5. Officially close Phase 4 and begin Phase 5.

---

## 20. Scope Confirmation

- **Phase 5–8 implemented:** **NO**.
- **Frontend redesign:** **NO** (only the 5 committed baseline `features/*` files received whitespace-only `cargo fmt` fixes, plus `connection_id: Some(...)` in test fixture).
- **New Cargo dependencies:** **NO** (`git diff --stat -- "*Cargo.toml" "*Cargo.lock"` empty).
- **Real user DB / session / artifact / credential / keychain / Docker / Bifrost mutations:** **NO**.
- **Git commits / branches / worktrees / resets / cleans:** **NO** (HEAD `a9b38db`, single worktree; `286` porcelain entries: `223` modified, `3` deleted [`.spannercg/.gitignore`, `spannercg.json`, and refactored `gateway/schema.rs`], `60` untracked).
- **`ExecutionMode::default()` flipped:** **NO** (remains **`ExecutionMode::Legacy`**).
- **Audit F / final `/qa` / Phase 4 closure / Phase 5 started:** **NO**.

*STOPPING cleanly here as requested. Waiting for your review and approval before any cutover, Audit F, `/qa`, Phase 4 closure, or Phase 5 work.*
