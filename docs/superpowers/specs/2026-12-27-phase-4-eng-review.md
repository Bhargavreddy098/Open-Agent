# Phase 4 Engineering Architecture Review — Unified Agent Execution, Tool Execution Safety, Recovery Coordination, Transcript Fidelity, and Bounded UI Event Delivery

> **Reviewer:** `plan-eng-review` (degraded mode — gstack runtime scripts absent on Windows; full read-only review rigor applied with **six independent read-only reviewer tracks A–F**, official provider wire-contract web verification for D4, and direct source cross-checks).  
> **Date:** 2026-12-27  
> **Workspace:** `D:\craft\code-desktop`  
> **Target:** [`2026-12-27-phase-4-unified-agent-execution-investigation.md`](2026-12-27-phase-4-unified-agent-execution-investigation.md) (**54** findings: 11 Critical, 21 Important, 16 Minor, 6 Informational) + approved decisions **D1–D9** + mandatory engineering corrections **A–J**.  
> **Scope discipline:** Strictly read-only. Zero application source, test, dependency, SQLite schema, Docker, Bifrost, credential, or user-data changes. Zero commits, branches, or worktrees created.  
> **Next step:** Stop here. Do **not** invoke `superpowers:brainstorming` or begin implementation until this review and its remaining architectural decisions (§22) are explicitly approved.

---

## 1. Executive Verdict

**Verdict: `APPROVE WITH CHANGES`**

The Phase 4 direction defined by **D1–D9** and **Mandatory Corrections A–J** is architecturally sound, minimal, and properly fenced from Phases 5–8. All **54/54** investigation findings were independently validated against current repository source (**49 CONFIRMED**, **5 REVISED** with sharper scope or exact line numbers, **0 REFUTED**).

**Why `APPROVE WITH CHANGES` (not bare `APPROVE`):** Six independent review passes surfaced **multiple newly discovered Critical and Important defects** — several directly affecting D6 incremental persistence, D4 multimodal/canonical blocks, permission integrity, and MCP/desktop safety — that **must** be incorporated into the Phase 4 design before `superpowers:brainstorming` / implementation planning:

1. **Dual `AttemptState` contradiction** (`storage/db/types.rs:214-263` vs `storage/attempt/record.rs:115-145,214`): `db` allows `Dispatched -> Failed` (and auto-retry of `Dispatched` for `Safe`/`Idempotent`) while forbidding `Prepared -> Failed`; `attempt` does the exact opposite.
2. **D6 ↔ `bash` transcript self-edit data-loss hazards**: pre-batch `transcript.json.bak` revert (`batch.rs:82-84`, `bash.rs:251`) would erase already-committed sibling results under D6, and `validate.rs:155-169` does not protect already-committed sibling results from deletion/forgery by `bash`.
3. **Missing identity on `PermissionResponse`** (`openagent-protocol/src/models/tools.rs:47-59`), **mid-batch `policy_generation_is_current` bypass** (`batch.rs:94`, `bash.rs:372`, `mcp_call.rs:177`), and **prefix-matching allow rules** (`bash:git*` / `cargo test` / `npm test`).
4. **Desktop live-worker hazards**: inactive/stale `Finished` mutates global `data.allow_rules` (`app/events.rs:225-232`), `delete_session` (`app/sessions.rs:197-225`) deletes files/leases while a worker is alive, and `restore_checkpoint` (`app/checkpoints.rs:106-119`) overwrites `transcript.json` while a cancelled worker may still be flushing.
5. **Missing `ContentBlock::Refusal` variant** (`openagent-protocol/src/messages/blocks.rs:558`) blocking lossless `I-17a` `canonical_blocks` persistence.
6. **Subagent billing misclassification** (`subagent/runner.rs:299-339` writes `UsageSource::Provider` for estimated tokens when `usage` object is empty), **`max_extension_events` silent drop** (`anthropic/decode.rs:164-169`, `openai_responses/decode.rs:227-232`), and **MCP HTTP redirect/retry/ID/lock-across-I/O gaps**.
7. **Investigation slice-count mismatch**: investigation §18 defined 6 slices (`4.1–4.6`), whereas this review establishes the revised dependency-safe **12-slice plan (`4.1–4.12`)** in §18.

---

## 2. Independent Validation of All 54 Investigation Findings

*(Legend: **CONFIRMED** = verified verbatim; **REVISED** = confirmed defect with updated line citation or sharpened scope; **REFUTED** = 0.)*

### Critical (11/11 Validated)

| # | Investigation Finding | Verdict | Verified `file:line`, Symbol & Notes |
| --- | --- | --- | --- |
| **C1** | `batch.rs` 9 `BatchOutcome::Stop` arms drop `deferred_results` | **CONFIRMED** | Flush loop: `turn/tool/batch.rs:481-493`. Bypassed by cancel (`117-120`), MCP `Cancelled`/`PolicyRevoked`/`LeaseConflict` (`378-381`, `382-392`, `394-400`), Bash `Cancelled`/`PolicyRevoked`/`LeaseConflict`/`Fatal` (`411-414`, `415-425`, `427-432`, `433-436`), and subagent wave `Err` (`468-479`). |
| **C2** | Direct transcript writes bypass `deferred_results` & swallow errors | **CONFIRMED** | `batch.rs:106-108,383-384,395-396,416-417,428-429` and `turn/tool/extensions.rs:202,204` (ignores its `&mut deferred_results` param). All use `let _ =`. |
| **C3** | Unsafe post-tool HTTP 400/422 `revert_from_backup` | **CONFIRMED** | `turn/stream/http.rs:237-281`. Triggers on *any* 400/422 when `!just_reverted && backup_available && !last_batch_tool_ids.is_empty()` without inspecting error cause, `AttemptRecord`, or `RetryClass`. |
| **C4** | Stdio MCP `write_message` error retried as `PreWriteTransport` | **REVISED** | Confirmed defect; exact line is `mcp/stdio.rs:183-184` (`roundtrip`, starting `:169`), remapping **all** `McpRpcError::Transport` from `write_message` (`:299-319`, incl. `flush()`) to `PreWriteTransport`. `call_stdio_slot` (`mcp/pool.rs:241-249`) respawns and retries. *(150-156 was `initialize`.)* |
| **C5** | Stdio MCP unbounded `Content-Length` OOM + `mcp/http.rs` `resp.text()` | **CONFIRMED** | `mcp/stdio.rs:344-366` (`vec![0u8; len]` at `:360`); `mcp/http.rs:108` (`resp.text()` unbounded before status/parse). |
| **C6** | `GatewayClient` has zero production callers | **CONFIRMED** | `gateway/mod.rs:11-13` (`#[allow(dead_code)] pub(crate) mod client;`). Zero non-test callers across `crates/` and `apps/`. `turn/stream/gateway.rs:81` calls blocking `execute_gateway_stream`. |
| **C7** | Stack B drops 3 of 4 HTTP 400/422 recovery paths | **CONFIRMED** | `gateway/transport/stream.rs:543-551` handles only `is_stream_options_error` (Chat only); omits `reasoning_content`, reactive overflow compaction, and post-tool recovery. |
| **C8** | Subagent completely bypasses `ctx.parent.gateway` | **CONFIRMED** | `subagent/runner.rs:63,84-87,174-181,203-208` hardcodes `POST {normalize_api_base}/chat/completions`, `stream: false`, `build_client(45)`. |
| **C9** | Same-session Turn A clobbers Turn B & cross-session `bump_policy_generation` | **CONFIRMED** | `app/events.rs:271-283` (`Finished` clears active state with zero `run_id` check; `AgentEvent` lacks `run_id`); `events.rs:325-341` (`stop_streaming` sets `streaming = false` without join); `events.rs:298-300` (`bump_policy_generation` lacks `is_active`/`run_id`). |
| **C10** | Unbounded UI channels + sync disk/SQLite/git I/O inside `sync_views(cx)` | **REVISED** | Unbounded channels confirmed (`app/turn.rs:345-346,413-423`). `sync_views` (`app/sync.rs:208-369`) runs sync `read_session_transcript` (`:77,146`), `AGENTS.md` (`:121,138`), `serde_json::to_string` (`:144`), and SQLite `active_write_lease_owner()` (`:304` → `sessions.rs:122-132`). **Refinement:** `read_git_status_full` runs in `events.rs:166`, `workspace.rs:25`, `bootstrap.rs:188`; `store.save()` runs in `events.rs:151,186,205,278,295` (not inside `sync_views`). |
| **C11** | No global `max_total_attempts` across fallback chain | **CONFIRMED** | `gateway/transport/stream.rs:134,202` runs `while attempt <= max_retries` **per target** (`turn/mod.rs:147` caps at 4; 3 targets = up to 15 client requests + uncounted `stream_options` retries at `:543-551`). Bifrost internal multiplier remains `[A]`. |

### Important (21/21 Validated)

| # | Investigation Finding | Verdict | Verified `file:line`, Symbol & Notes |
| --- | --- | --- | --- |
| **I1** | `CancelToken` raw `AtomicBool::store` wakeup trap | **CONFIRMED** | `gateway/client/cancel.rs:36-53`; raw `store(true)` at `app/events.rs:326`, `app/mod.rs:117`. |
| **I2** | Stale approval `policy_generation: None` bypass + uncleared `permission_tx` | **REVISED** | Confirmed `bash.rs:384-386` and `ext_tools/mcp_call.rs:190-192` use `.is_some_and(...)` (so `None` bypasses!). **Design nuance:** `app/events.rs:348-349` cannot merely `.take()` turn-scoped `permission_tx` without breaking approval #2; must replace with per-request single-use `oneshot` slot. |
| **I3** | `repair.rs:19-26` + `validate.rs:121-125` session wipe on orphan/dup | **CONFIRMED** | `transcript/repair.rs:19-26,39-48`; `validate.rs:121-125`; `init.rs:50-53,131-137,160`. |
| **I4** | Partial output, reasoning, opaque blocks & usage discarded | **CONFIRMED** | `turn/stream/gateway.rs:116-118`; `transport/stream.rs:429-436,438-473,488-496,568-576,610-618`; `client/runner/mod.rs:437-460`; `turn/mod.rs:254-264,274-284,312-329`; `subagent/runner.rs:251-288`. (`Blocked` bills usage at `turn/mod.rs:304` but still drops text/reasoning/blocks.) |
| **I5** | Missing `source_kind`/`connection_id`; `continuation` omits `connection_id` | **CONFIRMED** | `gateway/mod.rs:43-59`, `transport/mod.rs:26-33,45-76`, `freehand/config.rs:20-90`, `transport/stream.rs:159-171`. |
| **I6** | `GatewayClient` drops `Retry-After` on `GatewayError::Status` | **CONFIRMED** | `client/error.rs:106-111` (no `retry_after` field); `client/runner/emit.rs:16-58` (never reads header). |
| **I7** | `run_with_cancel_relay` panic deadlock | **CONFIRMED** | `process_service/sandbox.rs:222-244` (`done.store(true)` at `:239` without drop guard). |
| **I8** | `PipedProcess` lacks Windows Job Object & handle-list isolation | **CONFIRMED** | `host.rs:38-100,318-331` (`taskkill` at `321-329`), `process_service/mod.rs:252-279`, `mcp/stdio.rs:289` (`spawn_piped`). |
| **I9** | `M-12`: `finish_without_tool_calls` drops `accum.reasoning` | **CONFIRMED** | `turn/usage_billing.rs:157-189`, `turn/mod.rs:334-341`. (`accum.refusal` also not persisted flat.) |
| **I10** | `I-17a`: split persistence + `convert.rs:212` drops `Refusal` | **CONFIRMED** | `accumulate.rs:41-59` vs `blocks.rs:558` (no `Refusal` variant!); `convert.rs:212,220-269`. |
| **I11** | `M-14`: `OmittedBlock` count-only notice | **CONFIRMED** | `turn/stream/gateway.rs:124-137`. |
| **I12** | `I-16`: `ManagedBackend` `/v1/health` auth mismatch | **CONFIRMED** | Latent today (`providers.rs:449` probes `SelfHostedGateway` only); `backend/server.mjs:443-446` (`/healthz`) vs `:459-475` (`/v1/health` Bearer); `discovery.rs:49-53,73-77`; `client/mod.rs:124`; `runner/mod.rs:105-106`. |
| **I13** | Unbounded `response.json()` in `managed.rs` | **REVISED** | Confirmed; exact lines are **`gateway/managed.rs:161`** (`enroll_device`) and **`gateway/managed.rs:266`** (`health`) (not `167,264`). `sync_catalog` uses `read_bounded_managed_bytes` (`:204,212`). |
| **I14** | `AuthHeaderMode::Bearer \| _` wildcard on `#[non_exhaustive]` | **CONFIRMED** | **`config/agent/http.rs:203`** (`auth_header`), called by both blocking `apply_auth` and async `try_apply_auth_async`. |
| **I15** | Blocking error-body timeout missing & stalled reader thread leak | **CONFIRMED** | `transport/stream.rs:25-40`, `transport/events.rs:26-71`. |
| **I16** | Subagent billing bugs (`session_id` fallback, skipped `Estimated`, `attempt: 0`, dropped `child.estimated`) | **CONFIRMED** | `subagent/runner.rs:320-324,331,340-349`; `usage.rs:208-221`; `models/usage.rs:68-84`. *(See New Finding `ER-I1` for worse `UsageSource::Provider` mislabel.)* |
| **I17** | Subagent `shared_budget` race, `wave.rs` cancel/panic, revoke loop, bash cap, 45 s HTTP | **CONFIRMED** | `runner.rs:127-131,172-177,212,514-545`; `subagent/bash.rs:50-52,105-124`; `wave.rs:40-70,74-174,240-255,260-289`. |
| **I18** | In-flight MCP/hooks/subagent HTTP ignore cancel; `batch.rs` no dedup; no `UNIQUE`; fail-open `attempt.rs` | **CONFIRMED** | `mcp_call.rs:311-316`; `hooks.rs:88`; `runner.rs:212`; `batch.rs:87-89`; `migrations.rs:41-51`; `attempt.rs:37-50`. |
| **I19** | `batch.rs:54-56` stops persisting `reasoning_content` after strip flag | **CONFIRMED** | Contradicts outbound-only comment at `turn/stream/http.rs:204-206`. |
| **I20** | `DecoderLimits` 0/11 paired exact+over-limit fixtures; 6/11 zero overrides | **CONFIRMED** | `gateway/limits.rs:82-123`. Zero runtime overrides for `max_reasoning_buffer_bytes`, `max_metadata_bytes`, `max_opaque_blocks`, `max_extension_events`, `max_temp_json_bytes`, `max_event_vec_len`. |
| **I21** | `policy.rs:185` hardcodes `host_process()`; `bash.rs:93-95` heuristic write lease | **CONFIRMED** | Verified directly. |

### Minor (16/16 Validated)

| # | Investigation Finding | Verdict | Verified `file:line` & Notes |
| --- | --- | --- | --- |
| **M1** | `host.rs:122` / `sandbox.rs:262` flatten spawn errors to `ProcessError::Io` | **CONFIRMED** | Verified directly. |
| **M2** | `openagent-sandbox-windows/src/process.rs:492` missing NUL check on `cmd.cwd` | **CONFIRMED** | Verified directly. |
| **M3** | Dead `#[cfg(target_os = "windows")]` at `host.rs:143-146` | **CONFIRMED** | Inside `#[cfg(not(target_os = "windows"))]`. |
| **M4** | `append_tool_message` drops `toolName` & `is_error` | **CONFIRMED** | `transcript/init.rs:169-182`. |
| **M5** | `backup_corrupt_transcript` non-atomic `fs::copy`; no parent-dir fsync | **CONFIRMED** | `transcript/io.rs:39-44`; `storage/store/files.rs:66-100`. |
| **M6** | `guard_stop` mislabels skipped calls as `INTERRUPTED_TOOL_RESULT` | **CONFIRMED** | `batch.rs:484` (note `tests/loop_limits_and_repair.rs:171` asserts this). |
| **M7** | `bash.rs:221-226` repairs untrusted system messages only in memory | **CONFIRMED** | `bash.rs:214-233`. |
| **M8** | `turn/stream/gateway.rs` drops `RefusalDelta`, spams `StateChange`, drops `res.response_id` | **CONFIRMED** | `gateway.rs:91-114`; `AgentEvent` lacks refusal variant. |
| **M9** | `app/turn.rs:193-199` `active_model_cfg` falls back across providers | **CONFIRMED** | Same bug in `sync.rs:310-313` and `router.rs:116-118`. |
| **M10** | `app/turn.rs:265-271` conflates `stream_reasoning` with wire `reasoning_effort` | **CONFIRMED** | Verified directly. |
| **M11** | `discovery.rs` `supported_parameters` overwrite & `DiscoveryRequest` gaps | **REVISED** | Confirmed; exact line range **`discovery.rs:304-320`** (not `321-334`); `runner/mod.rs:150-151,228-236`. |
| **M12** | `permissions.rs` `ls`/`dir` prefix; `allowed_tools` unenforced; `mcp/http.rs` `last_obj` | **CONFIRMED** | `permissions.rs:189-209`, `config/skills/discovery.rs:320`, `mcp/http.rs:129-148`. |
| **M13** | `http.rs:151` raw warn pre-scrub; `subagent/bash.rs:128` omits `api_key` | **CONFIRMED** | Also `subagent/bash.rs:105-124` does not scrub `Ok` output; `runner.rs:186-190` omits `secret_snapshot`. |
| **M14** | `build_stream_client()` wasted; `turn_timeout_secs` not enforced during stream | **CONFIRMED** | `turn/mod.rs:96,332,347`; `turn/state.rs:191-196`. |
| **M15** | `streaming_presentation.rs` 800/801 lines + substring heuristic; `arch-check.mjs` dev-deps | **CONFIRMED** | `streaming_presentation.rs:128-144`; `arch-check.mjs:39`; `file-size.mjs:16`. |
| **M16** | `historical_pre_phase3_messages.json` no `OpaqueBlock`; `r7_q1` compile-only; missing `finish_reason` | **CONFIRMED** | `r7_regressions.rs:419-469`; `transcript_and_subagents.rs:215-221` (upgraded to `ER-I9` below). |

### Informational (6/6 Validated)

| # | Investigation Finding | Verdict | Verified Evidence |
| --- | --- | --- | --- |
| **N1** | Zero `unsafe` outside `openagent-sandbox-windows`; zero `TODO`/`FIXME`/`HACK` | **CONFIRMED** | Verified across `gateway/`, `freehand/`, `storage/`. |
| **N2** | 6 `allow(dead_code)` annotations in `gateway/` | **CONFIRMED** | `mod.rs:11`, `limits.rs:33`, `alias.rs:174`, `anthropic.rs:492`, `openai_chat.rs:342`, `openai_responses.rs:321`. |
| **N3** | No parent↔subagent LLM admission-permit deadlock | **CONFIRMED** | `runner/mod.rs:106,146,288,463` drop `_permit` per HTTP request. |
| **N4** | Eligibility before empty-tools, single `MessageEnd`, `continuation.json` untouched | **CONFIRMED** | `turn/mod.rs:312-352`. |
| **N5** | `subagent/runner.rs` R-C4/R-C6 & 3-layer recursion guard | **CONFIRMED** | `runner.rs:354-452`, `request.rs:13-18`, `subagent/bash.rs:41-49`. |
| **N6** | External vendor docs / Bifrost multipliers `[A]` | **CONFIRMED** | D4 wire shapes now web-verified (§5); live vendor/Bifrost behavior remains `[A]` until Phase 8. |

---

## 3. Newly Discovered Findings (Engineering Review Tracks A–F)

### Critical (`ER-C1..ER-C8` — 8 New)
- **`ER-C1` Dual `AttemptState` contradiction** (`storage/db/types.rs:214-223,254-263` vs `storage/attempt/record.rs:115-145,214`): `db` forbids `Prepared -> Failed` and allows `Dispatched -> Failed` (+ auto-retry of `Dispatched`); `attempt` does the reverse.
- **`ER-C2` D6 `transcript.json.bak` revert erases committed sibling results** (`batch.rs:82-84`, `bash.rs:251`): reverting to pre-batch `.bak` on invalid `bash` edit wipes already-persisted `c1` outcomes.
- **`ER-C3` `bash` self-edit validation doesn't protect committed sibling results** (`transcript/validate.rs:155-169`, `bash.rs:215`): under D6, `c2` (`bash`) can delete or forge `c1`'s already-persisted result on disk.
- **`ER-C4` `EventAccumulator::finalize` synthetic ID collision** (`gateway/accumulate.rs:466-470`): generates `format!("call_{idx}")` without checking explicit slot IDs for collisions.
- **`ER-C5` `PermissionResponse` lacks request/session/run identity** (`openagent-protocol/src/models/tools.rs:47-59`): carries only `{ decision, policy_generation, confirmed }`.
- **`ER-C6` Mid-batch `policy_generation_is_current` bypass** (`batch.rs:94`, `bash.rs:372`, `mcp_call.rs:177`): checked once pre-loop and inside `Ask` only; revoking during tool #1 lets `Allow` tools #2/#3 run.
- **`ER-C7` Inactive/stale `Finished` mutates global `data.allow_rules`** (`app/events.rs:225-232`) before checking `exists`/`run_id`/`policy_generation`.
- **`ER-C8` `delete_session` & `restore_checkpoint` race with live workers** (`app/sessions.rs:197-225`, `app/checkpoints.rs:106-119`): release leases, delete `session_dir`, or overwrite `transcript.json` immediately after `stop_streaming` without waiting for worker exit.

### Important (`ER-I1..ER-I19` — 19 New)
- **`ER-I1`** Subagent mislabels empty-`usage`-object estimated tokens as `UsageSource::Provider` (`subagent/runner.rs:299-339`).
- **`ER-I2`** `is_context_overflow_error` misses `"context_length_exceeded"` (underscore) and false-positives on `"output token limit"` (`config/agent/http.rs:157-167`).
- **`ER-I3`** `is_reasoning_content_error` false-positives on `"reasoning_effort ... unsupported"` (`compaction.rs:17-29`).
- **`ER-I4`** `try_emergency_compact` ignores cancellation (`compaction.rs:101-178`).
- **`ER-I5`** Duplicate `MessageEnd` & uncounted schema retries (`http.rs:195-236,274-278`, `transport/stream.rs:543-551`).
- **`ER-I6`** `router.rs:33-41` silently promotes `fallbacks[0]` when `primary` disabled; `resolve_context_limit` (`:111-118`) matches across providers; trailing non-streaming fallback masks target 0's error (`transport/stream.rs:138-157`).
- **`ER-I7`** `CompileOptions::stateless_responses` defaults `false` and `transport/stream.rs:172-183` omits setting it (conflict guard inactive, though `openai_responses.rs:190-202` already emits `store: false` when `active_cont.is_none()`).
- **`ER-I8`** `GatewayClient` `InlineError` short-circuits before outcome folding (`client/runner/emit.rs:124-138`), dropping accumulated `usage`/`response_id`/`bytes_received`.
- **`ER-I9`** `subagent_isolation_rollup_and_retry` silently masks failed subagent as passing (`transcript_and_subagents.rs:203-238`).
- **`ER-I10`** `max_extension_events` silently drops unknown SSE frames in Anthropic (`anthropic/decode.rs:164-169`) & Responses (`openai_responses/decode.rs:227-232`), making `EventAccumulator`'s `LimitExceeded` unreachable.
- **`ER-I11`** MCP HTTP gaps (`mcp/http.rs:9-14,116-124`, `mcp/pool.rs:122,272,297`): default redirect/retry policy, no `id` validation on JSON response, hardcoded `"id": 2`, fresh client per call, wildcard `McpTransportKind::Http | _`.
- **`ER-I12`** MCP stdio gaps (`mcp/stdio.rs:84-108,191-200,265-272,325,338-348`, `mcp/pool.rs:124-127,171-201`): unbounded `read_line`/headers/depth/aggregate memory, case-sensitive `Content-Length`, silent mismatched-ID discard, hardcoded `HostExecution::Allowed`, and `Mutex<ServerSlot>` held up to 5 min across I/O blocking shutdown.
- **`ER-I13`** Prefix-matching allow rules (`bash:git*`, `bash:ls*`) & `cargo test`/`npm test` auto-approve execute arbitrary code (`permissions.rs:18-20,189-209`, `matching.rs:27-31`, `freehand/policy.rs:43-47`); `readonly_guard.rs:16-148` misses `python`/`ruby`/`php`/`go run`/`eval`/`tar -xf`/`powershell -EncodedCommand`.
- **`ER-I14`** Hooks hardcode `HostExecution::Allowed`, pass `cancel: None`, and match by substring `contains(matcher)` (`config/agent/hooks.rs:37-40,61-69,88`); skills have TOCTOU, unbounded reads (`read_skill_instructions` has zero containment check), and uncontained `list_skill_resources` (`config/skills/discovery.rs:91-174`).
- **`ER-I15`** `attempt_records` has zero startup reconciliation (no production callers for `attempts_for_run` / `attempt_by_id`).
- **`ER-I16`** `read_transcript_revision` re-reads full `transcript.json` + `instruction-bundle.json` per write with no lock and drifts from `state.transcript_revision` (`transcript/io.rs:68-93,119-125`); `atomic_write_file` lacks Windows sharing/AV rename retry (`storage/store/files.rs:90-98`); `subagent/runner.rs` swallows all 5 `atomic_write_json` errors (`:105,380,469,478,536`).
- **`ER-I17`** `convert.rs:299` ignores camelCase `isError`, `:294` drops empty `tool_call_id`, `:514-521` blanks oversized structured JSON; `ContentBlock` (`blocks.rs:558`) lacks `Refusal`.
- **`ER-I18`** `GatewayRuntime::drop` doesn't join `"openagent-gateway-rt"` (`runtime.rs:249-262`); `compile_checked` bypasses history when external `aliases: Some(map)` supplied (`gateway/mod.rs:614-621`); `lib.rs:14` `pub mod gateway;` leaks internal transport & silent-swallow `compile_request` shims; `ContinuationState` lacks `connection_id` (`continuation.rs:18-41,94-110`).
- **`ER-I19`** Worker panic leaves stuck `execution_state`/tools (`app/turn.rs:403-442`); zero quit hooks & un-cancellable `automations.rs:191`; dead `ApprovalCardState` timeout (`chat_view/api.rs:111`); sync I/O outside `sync_views` (`turn.rs:37-67,97,128,318-325`, `workspace.rs:25,34`, `bootstrap.rs:59,65,188,200`).

### Minor & Informational (10 New)
- **`ER-M1`** `subagent/bash.rs:76` passes `tool_call_id: None` (breaks `GrantScope::ToolCall`); `mcp/config.rs:73-98` falls back to unscoped `std::env::var`.
- **`ER-M2`** `is_transcript_storage_path` (`transcript/io.rs:50-54`) over-matches `transcript.pre-compact.*.json`; `validate_content` (`validate.rs:17-34`) doesn't bound multimodal arrays.
- **`ER-M3`** `storage/store/files.rs:125-134` `backup_corrupt_store` uses non-atomic `std::fs::copy`.
- **`ER-M4`** `Retry-After` HTTP-date parsing absent (`router.rs:64-68`); `subagent/runner.rs:210-217` drops non-2xx error body & `Retry-After`; `sleep_with_cancel` ignores remaining deadline (`config/agent/http.rs:177-189`).
- **`ER-M5`** `run_discover` double-cap mismatch (`8 MiB` vs `4 MiB`, `runner/mod.rs:147-151,212`); duplicated `execution_eligibility` on `CompletionResult` (`client/mod.rs:360,383`).
- **`ER-M6`** `sync.rs:310-313` duplicates cross-provider `model.id` fallback; `workspace.rs:17-43` mutates `active_workspace_id` before `bump_policy_generation`; `HookExecuted` bleeds globally (`events.rs:53-57`); `bootstrap.rs:249` double-calls `sync_views`.
- **`ER-M7`** `GatewayExecutionConfig` omits `source_kind`, `max_output_tokens`, `reasoning_mode`, `stateless_responses`, `tool_choice`, `response_format`, `anthropic_beta`.
- **`ER-M8`** `batch.rs:138-158` lacks two-pass atomic pre-validation; zero `crates/*/tests/` integration test directories exist yet.
- **`ER-N1`** `ring = "0.17"` is already a direct dependency of `openagent-runtime` — zero new deps needed for retry jitter (`ring::rand::SystemRandom`).
- **`ER-N2`** `openai_responses.rs:190-202` already emits `store: false` when `active_cont.is_none()`.

---

## 4. Exact Source Paths, Symbols & Line Numbers

All primary citations are recorded inline in §§2–3 and cross-checked directly against `D:\craft\code-desktop` (including reconciled `managed.rs:161,266`, `mcp/stdio.rs:169,183-184,289`, `config/agent/http.rs:203`, `blocks.rs:558`, `gateway/discovery.rs:304`, `config/skills/discovery.rs:320`, `storage/db/types.rs:214,254`, `storage/attempt/record.rs:214`).

---

## 5. Approved D1–D9 Decisions & Necessary Amendments

| Decision | Status | Amendments Required by Source Review |
| --- | --- | --- |
| **D1** Runtime ownership (`GatewayRuntimeHandle`, separate loops) | **Approved + Amend** | Expose opaque `GatewayRuntimeHandle` + `CancelHandle` + `ExecutionMode`; keep `GatewayClient`, Tokio, transport, adapters `pub(crate)`; **amend:** plan to stop leaking `pub mod gateway` internals (`lib.rs:14`) in Phase 6 and enforce ordered shutdown because `GatewayRuntime::drop` doesn't join (`runtime.rs:249-262`). |
| **D2** Global retry budget (`4`, cap `6`, Bifrost `0`, BYOK `≤2`, `Retry-After ≤30s`) | **Approved + Amend** | Count schema strip, compaction, transport retry, and fallback against `LogicalRequestBudget` + add `RunRecoveryBudget`; fix `ER-I2`/`ER-I3`/`ER-I4`/`ER-I5`/`ER-I6`, attach `retry_after` to `GatewayError::Status`, use `ring::rand::SystemRandom` jitter. |
| **D3** Subagents hook-free by default | **Approved + Amend** | Enforce `PolicyRevoked` abort in `subagent/runner.rs` (not tool-error only), pass `tool_call_id` (`ER-M1`), scrub `api_key` + `secret_snapshot` on `Ok` and `Err`, cap inner `bash` chars. |
| **D4** Native multimodal `ToolResultContent` Option A | **Approved + Web-Verified** | **Verified official provider contracts:** (1) **Anthropic Messages:** `tool_result.content` accepts `text`+`image` array (`source.type="base64"`, raw base64 w/o data-URI prefix, `image/{png,jpeg,gif,webp}`; `tool_result` precedes user text). (2) **OpenAI Responses:** `function_call_output.output` accepts `input_text`+`input_image` array (`image_url` accepts data URI or URL; `detail`). (3) **Gemini `generateContent`:** `functionResponse.parts` accepts nested `inlineData: { mimeType, data }` (or `fileData`). (4) **OpenAI Chat Completions:** `role:"tool"` **rejects** `image_url` with HTTP 400 (*only allowed on `role:"user"`*) — MUST emit explicit `ConversionDiagnostic::UnsupportedMultimodalToolResult` (or typed error), **never** silently synthesize a reordered `user` message! Bounds: max 16 parts, 4 images/result, 2 MiB decoded/image, 8 MiB/turn, reject `image/svg+xml`, zero URL auto-fetch. |
| **D5** Single-active-turn composer UX + `run_id` fencing | **Approved + Amend** | Fix `ER-C7` (`allow_rules` inactive mutation) and `ER-C8` (`delete_session`/`restore_checkpoint` live-worker races) alongside `run_id` fencing. |
| **D6** Per-tool incremental durable persistence | **Approved + Amend** | **Mandatory prerequisites:** fix `ER-C1` (dual `AttemptState`), `ER-C2` (`pre_bash_bytes` snapshot), `ER-C3` (sibling immutability check in `validate.rs`), `ER-I15` (startup reconciliation), `ER-I16` (cached `(revision, bundle_id)`, compact JSON, Windows `5`/`32` rename retry). |
| **D7** Separate `/healthz` liveness vs `/v1/health` readiness | **Approved** | `liveness_endpoint` unauth (`SelfHostedGateway`: `{root}/health`; `ManagedBackend`: `{origin}/healthz`); `readiness_endpoint` auth strictly for `ManagedBackend` `/v1/health`. Bounded `16 KiB` probe / `64 KiB` `enroll_device`+`health` (`managed.rs:161,266`), `validate_matching_origin`, `redirect::Policy::none()`. |
| **D8** Stateless Responses (`store: false`), no SQLite `ContinuationState` | **Approved** | Set `stateless_responses: true` explicitly (`ER-I7`), filter continuation by `connection_id` (`ER-I18`), never touch existing `continuation.json` files. |
| **D9** Fail-closed sandbox & permission fixes; separate AppContainer rollout | **Approved + Amend** | Fix `ER-C5`/`ER-C6`/`ER-I13`/`ER-I14` first; replace hardcoded `host_process()` behind explicit capability gate only after `PipedProcess` Job Object & `NetworkPolicy::AllowDomains` fail-closed checks are in place. Explicitly document: **Windows Job Object ≠ security sandbox**. |

---

## 6. Shared Execution Architecture & Dependency Graph

```text
Tier 4: apps/desktop (OpenAgentShell)
   │  uses ONLY: GatewayRuntimeHandle, CancelHandle, ExecutionMode,
   │             probe_provider_liveness/readiness, discover_models, run_freehand_turn
   ▼
Tier 3: openagent-runtime
   ├─ session/freehand/turn/      (main orchestrator: full tools, Ask, hooks, compaction)
   ├─ session/freehand/subagent/  (subagent orchestrator: hook-free, bash-only, fail-closed Ask)
   │     │
   │     ▼
   ├─ session/freehand/recovery/  (pub(crate) RecoveryCoordinator + RunBudgetLedger + RunRecoveryBudget)
   │     │  (compaction callback injected; zero gateway -> session|storage edges!)
   │     ▼
   ├─ gateway/handle.rs           (thin public facade over pub(crate) client)
   ├─ gateway/client/             (pub(crate) GatewayRuntime, GatewayClient, CancelToken, Admission)
   ├─ gateway/{anthropic,openai_chat,openai_responses,gemini,decoder,accumulate,alias,limits,router,url}
   ├─ gateway/transport/          (legacy Stack B — retained until Phase 6)
   └─ tool/, mcp/, process/, project/, permission/, storage/, config/
   ▼
Tier 3 leaf: openagent-protocol, openagent-sandbox-windows (Windows only)
```

*Cycle check verified:* `gateway/` has zero imports from `session/`, `storage/`, `mcp/`, `process/`, `project/`, or `permission/`.

---

## 7. Runtime Ownership & Lifecycle Contracts

- **Single owner:** `OpenAgentShell` owns `Option<GatewayRuntimeHandle>` (fallible `GatewayRuntimeHandle::start(cfg)`) — app degrades gracefully on init failure.
- **No internal leaks:** `GatewayRuntimeHandle` exposes `start`, `execution_mode`, `shutdown(timeout) -> bool`, `new_cancel_handle() -> CancelHandle` (opaque wrapper around single `CancelToken`).
- **Thread rule:** Blocking facades (`probe_*`, `discover_models`, `run_freehand_turn`) must run on dedicated worker threads — never GPUI UI thread or Tokio worker (`ReentrantCall`).
- **Ordered shutdown (GPUI quit hook + idempotent `Drop` fallback):**
  1. Set `shutting_down = true`; mark every `RunEventBridge` `closed = true` + `cv.notify_all()`.
  2. Call `.cancel()` on every active `CancelHandle` (turns, discovery, automations, hooks).
  3. Take & drop every `PendingApprovalSlot` (unblocks pending waits with `Deny`).
  4. `gateway_handle.shutdown(3s)` (cancels runtime token, joins `"openagent-gateway-rt"` with self-thread guard).
  5. Bounded join on turn/automation/hook handles (`2s` total cap).
  6. `mcp_pool.shutdown_all()`.
  7. Flush `StoreWriter` (bounded wait), then drop `LocalStore` and `SqliteStore`.

---

## 8. `RecoveryCoordinator` Contract

- **Layering:** Single-attempt `GatewayClient` below; `RecoveryCoordinator` above (in `session/freehand/recovery/`).
- **TargetSpec:** Consolidates `source_kind`, explicit `connection_id` (never synthesized from `provider_id`), `ProviderTarget`, `max_output_tokens`, `ModelPricingMeta`, and `Credential`.
- **OutboundRequestProfileKey:** `(connection_id, provider_id, api_kind, model_id)` — outbound `stream_options_disabled` and `reasoning_content_stripped` never mutate transcript or bleed across fallback targets.
- **Replay-unsafe boundary:** Earliest of first semantic event (`TextDelta`, `ReasoningDelta`, `RefusalDelta`, `TextSignature`, `OpaqueBlockComplete`, `ToolCallDelta`/`Complete`), any `Finish`, any `AttemptState::Dispatched`, or cancel/shutdown/sink-closed. Once crossed → `HardStopPartial(PartialStreamSnapshot, err_or_cancel)`.
- **PartialStreamSnapshot:** Preserves `text`, `reasoning`, `refusal`, `blocks`, `opaque_blocks`, `tool_calls` (always `ToolExecutionEligibility::Blocked(...)`), `usage: NormalizedUsage` (unknown stays `None`, never `0`), `response_id`, `omitted_blocks`, `bytes_received`. Fix `ER-I8` so `InlineError` folds accumulated state before returning failure.
- **Safe post-tool 400/422 recovery (replaces `http.rs:237-281`):** Check `attempt_records` for `(run_id, logical_turn_id)`. If **any** tool has `dispatch_count > 0` (`Dispatched`/`Confirmed`/`OutcomeUnknown`) or DB unreadable → **forbid rollback**, preserve actual history, return typed recoverable failure `PostToolPayloadRejected { preserve_history: true }`.
- **Retry-After & jitter:** Parse integer seconds & RFC 9110 HTTP-date, clamp `<= 30s`, add small positive jitter via `ring::rand::SystemRandom` (zero new deps), cap wait to `remaining_deadline`, race against `CancelToken::cancelled()`.
- **Bifrost honesty:** `SelfHostedGateway` defaults to `0` client retries; explicitly document no control over Bifrost internal retries and no upstream deduplication.
- **Single `MessageStart`/`MessageEnd`:** Run all pre-output retries inside one logical message envelope (`ER-I5`).

---

## 9. Tool Execution & Permission State Machines

- **Collision-safe identity (Correction A):** `ToolExecutionKey { run_id: RunId, logical_turn_id: u64, tool_call_id: ToolCallId }`. In `EventAccumulator::finalize` (`ER-C4`), collect explicit IDs into a `BTreeSet<&str>` first and generate non-colliding `synth_{logical_turn_id}_{idx}` (+ deterministic suffix on clash).
- **Two-pass atomic batch pre-validation:** Pass 1 assigns/validates unique IDs (reject batch on dup/empty/over-cap). Pass 2 validates `raw_arguments.is_none()`, JSON object shape, and schema before dispatching **any** tool. Store results in `Vec<Option<ToolResultEntry>>`.
- **Exact approval identity & single-use slot (Correction D):**
  - `PermissionResponse` adds `request_id`, `session_id`, `run_id` (additive `#[serde(default)]` for compat) and requires non-`None` `policy_generation` matching pinned generation (`== Some(pinned)`).
  - Replace turn-scoped `mpsc::Sender` with per-request `PendingApprovalSlot { identity, reply_tx: oneshot::Sender<PermissionResponse> }`.
  - Race `reply_rx` against `CancelToken`, live `policy_generation` watcher, timeout (`expires_in`), and disconnect.
  - Check `policy_generation_is_current` before **every** tool dispatch (`ER-C6`), including `Allow` calls, `update_plan`, `load_skill`, `spawn_subagent` wave launch, and MCP.
- **D9 fail-closed capability matrix:** Replace hardcoded `host_process()` / `HostExecution::Allowed` (`policy.rs:185`, `hooks.rs:61-69`, `mcp/stdio.rs:265-272`) after Windows prerequisites land. Never treat shell prefixes (`bash:git*`, `ls*`), `cargo test`/`npm test`, or `readonly_guard.rs` as a security boundary; acquire `RunLeaseGuard` unconditionally for `bash` and MCP when `!Plan`.

---

## 10. Durable Attempt & Transcript State Machines

### Reconciled `AttemptState` (fixes `ER-C1`)
```text
Prepared ──(committed BEFORE bytes/exec; dispatch_count = 1)──► Dispatched
Prepared ──(proven pre-dispatch failure; dispatch_count == 0)──► Failed (pre-dispatch only)
Dispatched ──(explicit target completion)──────────────────────► Confirmed
Dispatched ──(timeout/EOF/cancel/flush err/post-write I/O/crash)► OutcomeUnknown (NO auto-retry)
```

### Proposed Non-Billing SQLite Migration v4 (DO NOT implement in review)
```sql
ALTER TABLE attempt_records ADD COLUMN logical_turn_id INTEGER;
ALTER TABLE attempt_records ADD COLUMN dispatch_count INTEGER NOT NULL DEFAULT 0;
ALTER TABLE attempt_records ADD COLUMN idempotency_key TEXT;

UPDATE attempt_records
SET dispatch_count = 1
WHERE state IN ('dispatched', 'confirmed', 'outcome_unknown', 'failed');

CREATE UNIQUE INDEX attempt_records_exec_key_uniq
    ON attempt_records(run_id, logical_turn_id, tool_call_id)
    WHERE logical_turn_id IS NOT NULL AND tool_call_id IS NOT NULL;

CREATE INDEX attempt_records_run_turn_idx
    ON attempt_records(run_id, logical_turn_id);
```
*Zero changes to `billed_usage` (Phase 5 boundary intact).* Partial unique index preserves all legacy pre-v4 rows (`logical_turn_id IS NULL`). `prepare_and_dispatch_attempt` becomes **fail-closed**: returns `Result<AttemptId, AttemptDispatchError>` and **aborts dispatch** on SQLite lock/insert/unique violation.

### D6 Per-Tool Incremental Persistence Protocol (T0–T5)
- **T0:** Persist assistant msg (`canonical_blocks`, `reasoning_content`, `refusal`, `tool_calls`, `opaque_blocks`). Error → stop (0 tools dispatched).
- **T1:** Pre-dispatch denial/revoke/lease/cancel/guard skip → no `Dispatched` row; commit accurate outcome into `slot[i]` and persist `transcript.json` immediately (no `INTERRUPTED_TOOL_RESULT`).
- **T2 (Step A):** Commit `Prepared -> Dispatched` (`dispatch_count = 1`) in SQLite **before** side effect. Fail closed on error.
- **T3:** Execute tool. For `bash`, capture `pre_bash_bytes` *after* `slot[0..i]` are already committed (`ER-C2`).
- **T4 (Step B):** For `bash`, verify `slot[0..i]` remain byte-identical (`ER-C3`); revert only to `pre_bash_bytes` on tamper; immediately persist any `repair_untrusted_system_messages` change. Commit `slot[i]` (`toolName`, `is_error`, accurate status) and atomically persist `transcript.json` **before** dispatching `slot[i+1]`. Write error halts batch.
- **T5 (Step C):** Finalize `attempt_records` (`Confirmed` / `OutcomeUnknown`). Transient SQLite error never erases Step B's transcript outcome.

---

## 11. Crash Consistency & Unknown-Outcome Semantics

| Crash Point | `attempt_records` | `transcript.json` | Startup / Next-Turn Reconciliation | Auto-Retry? |
| --- | --- | --- | --- | --- |
| Before T0 | absent | no assistant `tool_calls` | Normal resume | N/A |
| T0 → T2 | absent | unanswered | Insert `"Interrupted before dispatch (no attempt recorded)."` | No (user may retry) |
| T2 → T3 | `dispatched` (`count=1`) | unanswered | Mark `OutcomeUnknown`; insert `"Outcome unknown: interrupted after intent recorded."` | **PROHIBITED** |
| T3 → T4 | `dispatched` | unanswered | Same (`OutcomeUnknown`; never pretend unexecuted) | **PROHIBITED** |
| T4 → T5 | `dispatched` | **has real result** | **Transcript wins!** Reconcile `attempt_records` from recorded outcome; never overwrite `transcript.json` | **PROHIBITED** |
| After T5 | terminal | has real result | Consistent | Policy + user only |

**Windows NTFS & Performance (D6):**
- Cache `(revision, bundle_id)` in `TurnState` (`ER-I16`) — removes 100% of redundant per-tool disk re-reads.
- Switch active transcript writes to compact JSON (`serde_json::to_vec`).
- Add bounded jittered retry (5 attempts: 5/15/30/60/120 ms) on `rename` for transient Windows `ERROR_ACCESS_DENIED (5)` / `ERROR_SHARING_VIOLATION (32)` in `storage/store/files.rs:90-98`.
- `#[cfg(unix)]` parent-dir `sync_all()`; document NTFS `FlushFileBuffers` temp-file guarantee (no fake directory fsync claim).
- Replace non-atomic `std::fs::copy` in `backup_corrupt_transcript` (`transcript/io.rs:42`) and `backup_corrupt_store` (`storage/store/files.rs:125-134`).
- Add `reconcile_attempts_on_startup(sqlite, store)` (`ER-I15`).

---

## 12. Canonical Transcript Compatibility

- Add `ContentBlock::Refusal(RefusalBlock)` in `openagent-protocol/src/messages/blocks.rs:558` (`ER-I17`).
- Persist additive `canonical_blocks: Option<Vec<ContentBlock>>` alongside v2 flat fields (`content`, `reasoning_content` always persisted fixing `I19` & `M-12`, `refusal`, `tool_calls`, `opaque_blocks`). Reader precedence: `canonical_blocks` → legacy `output_blocks` (converting `Refusal`, not dropping) → flat fields (accepting both `is_error` and `isError`, fixing `ER-I17`).
- Emit bounded per-block `OmittedBlock` notices (`M-14`).
- **Safe `repair.rs`:** Quarantine orphan/duplicate `role:"tool"` messages into `transcript.quarantine.<ts>.json` instead of failing `validate_transcript` and wiping the session! Keep first real (non-synthetic) outcome on duplicate; quarantine dup `assistant.tool_calls[].id`; fill dangling calls with truthful `toolName`/`is_error`/attempt-aware status; cap diagnostics at 32 entries.
- **`ToolResultContent` Option A (D4):** `#[serde(untagged)] enum ToolResultContent { Text(String), Blocks(Vec<ToolResultPart>) }` with **custom strict `Deserialize`** (dup-key & actionable error messages), MIME allowlist (`png`/`jpeg`/`webp`/`gif`; reject `svg+xml`), zero remote URL fetch, explicit `supports_multimodal_tool_result` capability gate (default `false`; OpenAI Chat rejects `role:"tool"` images cleanly with diagnostic), and bounded byte/count caps. Zero blast radius in `features/` or `apps/`.

---

## 13. MCP Transport Safety

- **9-variant `McpRpcError`:** `PreWriteConnect`, `PreWriteSerialize`, `WritePartialOrFlush`, `PostWriteTimeout`, `PostWriteTransportClosed`, `PostWriteProtocolError`, `RemoteError`, `Cancelled`, `ResourceLimitExceeded { post_write }`. **Auto-retry only `PreWrite*` (when not yet `Dispatched`).** Everything post-write/flush → `OutcomeUnknown`.
- **Hard caps:** `Content-Length` `4 MiB` (ASCII case-insensitive, chunked `take(max+1)`, no blind `vec![0u8; len]`), `MAX_LINE_BYTES` `4 MiB`, `MAX_HEADER_COUNT` `32`, `MAX_HEADER_LINE_BYTES` `8 KiB`, `MAX_HTTP_BODY_BYTES` `4 MiB`, `MAX_JSON_DEPTH` `64`, `MCP_AGGREGATE_RESPONSE_BYTES` `16 MiB` shared `ByteBudget`.
- **HTTP hardening (`mcp/http.rs`, `mcp/pool.rs`):** `.redirect(Policy::none())`, `.retry(retry::never())`, pooled client, monotonic `next_http_id` (not hardcoded `2`), strict `id == expected_id` for both JSON and SSE (drop `last_obj`), explicit `McpTransportKind` match (no wildcard).
- **Shutdown/cancel without 5-min mutex hang:** Store `Arc<CancelToken>` + `Arc<Mutex<Option<ChildKillHandle>>>` per active call outside `Mutex<ServerSlot>`; kill child tree via Job Object on cancel/timeout/post-write error. Scope `mcp/config.rs` `${VAR}` expansion away from arbitrary parent env (`ER-M1`).

---

## 14. GPUI Bounded Event Bridge Architecture

- **`RunEventBridge`** (`Arc<Mutex<BridgeState> + Condvar>`): worker thread consumes `spawn_stream_raw`, **drops `CompositeEventTicket` immediately**, updates lossless worker accumulator, and appends `BridgeItem::{Delta, Control}` into one FIFO `VecDeque` (`MAX_BRIDGE_BYTES = 4 MiB`, `MAX_CONTROL_ITEMS = 128`, coalescing adjacent same-`(message_id, kind)` deltas only). Dedicated **`terminal: Option<TerminalEvent>` once-slot** bypasses capacity limits.
- **Full-`ControlQueue` deadlock proof:** Tokio task never touches `RunEventBridge`. UI pump never blocks on worker thread. Approval reply uses a **separate single-use `oneshot`** independent of `ControlQueue`. On `stop_streaming`, `closed` stays `false` so durable tool outcomes & `Finished` flush cleanly; on `delete_session`/`quit`/UI-drop, `closed = true` + `cv.notify_all()` + `cancel_token.cancel()` unblocks immediately.
- **Fencing (`ER-C7`, `ER-C8`):** Every event carries `RunEnvelope { session_id, run_id, policy_generation, seq }`. Only `active_run_match` updates UI state; `allow_rules` mutation and `bump_policy_generation` on `Finished` require matching `policy_generation`, `!cancelled`, and existing session. `delete_session`/`restore_checkpoint` wait on bounded `worker_done` off-UI-thread (or transition state) before touching leases/`session_dir`/`transcript.json`.
- **De-blocking UI thread:** Cache `AGENTS.md`/transcript size/`tool_schemas`/`write_lease_owner` instead of reading every 16 ms in `sync_views`; debounce `read_git_status_full` off UI thread; serialize `store.save()` on `StoreWriter` worker. Keep existing UI layout unchanged (D5); trim `streaming_presentation.rs` ≥1 line to clear the sole `file-size.mjs` warning.

---

## 15. Cancellation & Concurrency Model

- **One `CancelToken` per run** (wrapped in public `CancelHandle`), cloned into `GatewayClient`, `RecoveryCoordinator`, `wave.rs`, MCP kill handles, hooks, `try_emergency_compact`, and approval waits. Never raw `AtomicBool::store`; never double-wrap `Arc<AtomicBool>`.
- **Worker panic safety:** Wrap turn worker in `std::panic::catch_unwind` so panics still deliver one `TerminalEvent::Failed` into the once-slot and finalize `execution_state` + lingering tools (`ER-I19`).
- **Windows `PipedProcess` Job Object:** Add `PipePair::new_stdin()` (non-inheritable write end), `AttrList::new_handle_list([stdin_r, stdout_w, stderr_w])`, `spawn_host_in_job`, safe `PipedStdin`/`PipedStdout` wrappers (zero `unsafe` in `openagent-runtime`), `job.terminate(1)` on drop if still running, RAII drop guard in `run_with_cancel_relay` (`sandbox.rs:222-244`), structured `ProcessError::Spawn` vs `Io`, and `cmd.cwd` NUL validation (`process.rs:492`).

---

## 16. Resource & Retry Budget Model

| Budget Layer | Default | Hard Cap | Shared Scope | Enforcement |
| --- | --- | --- | --- | --- |
| `LogicalRequestPolicy.max_total_attempts` | `4` | `6` | One logical model request | Counts initial + retry + schema strip + compaction + fallback |
| `max_transport_retries_per_target` | `0` (`SelfHostedGateway`) / `2` (BYOK) | `≤ max_total - 1` | One target | `SelfHostedGateway` never multiplies client × Bifrost retries |
| `max_retry_after` | `30s` | `30s` | Per wait | Clamped to `remaining_deadline`; cancelled immediately via `CancelToken` |
| `RunRecoveryBudget` | `24` attempts / `3` compactions / `6` fallbacks / `120s` backoff | Configurable | Main + all subagents in run | Atomic decrement before every recovery send |
| `RunBudgetLedger` (Correction I) | `max_session_tokens` / `min(max, 50_000)` per subagent | Configured host budget | Main + concurrent subagents | `reserve` before request, `reconcile` on completion, `release` on error/cancel (fixes 4× race!) |
| `GatewayClient` admission | `8` concurrent / `32` queued / `30s` wait | Configured | App-wide runtime | Permits drop per HTTP call — never held across tools/children |

---

## 17. Production Migration & Rollback Strategy

- Explicit `ExecutionMode::{Legacy, Unified}` enum (default `Legacy` until Slice 4.12 passes, then flip default in Phase 4 closure review; env override `OPENAGENT_EXECUTION_MODE=legacy` for instant rollback).
- **Captured once at run start:** Live mode flips affect *new* runs only. **Never auto-switch execution stacks mid-run after partial output or `AttemptState::Dispatched`.**
- **Mandatory invariants on retained `Legacy` path:** Safety fixes from Slices `4.1–4.4` (Windows Job Object, panic drop guard, MCP safety, `PermissionResponse` identity, `None` bypass fix, `attempt_records` v4, D6 incremental persistence, `run_id` fencing, bounded bridge) apply equally to `Legacy` until Phase 6 deletes legacy code!

---

## 18. Revised 12-Slice Implementation Sequence & Dependency DAG

*(Replaces investigation §18's 6-slice sketch; every slice compiles independently, is separately testable, and preserves safety before traffic cutover.)*

```text
4.1 Execution identity, CancelHandle, GatewayRuntimeHandle & ExecutionMode (public facade, zero switch)
 │   + active_model_cfg / resolve_context_limit / sync.rs provider scoping + stream_reasoning decoupling
 ├──► 4.2 Permission, MCP & tool-dispatch safety (PREREQ for cutover)
 │     • PermissionResponse identity + single-use PendingApprovalSlot + == Some(pinned)
 │     • Per-call policy_generation_is_current (ER-C6) + unconditional lease for !Plan bash
 │     • Two-pass batch validation + ToolExecutionKey + EventAccumulator synth ID fix (ER-C4)
 │     • MCP 9-variant McpRpcError, 4 MiB/depth/16 MiB caps, HTTP redirect/retry/id/monotonic id,
 │       mutex-off-I/O kill handles, hook/skill fixes (ER-I13/ER-I14/ER-M1)
 ├──► 4.3 Transcript durability & AttemptState v4 (D6, PREREQ for cutover)
 │     • Reconcile dual AttemptState (ER-C1) + Migration v4 SQL + fail-closed prepare/dispatch
 │     • Startup attempt reconciliation (ER-I15)
 │     • Per-tool incremental persistence T0-T5 (fixes C1, C2, M4, M6, M7, ER-I16)
 │     • pre_bash_bytes (ER-C2) + committed-prefix immutability (ER-C3) + Windows rename retry
 │     • Safe repair.rs quarantine (I3) + M-12 + M-14 + subagent swallowed writes + atomic backups
 ├──► 4.4 Windows process & PipedProcess Job Object safety
 │     • run_with_cancel_relay drop guard (I7)
 │     • PipePair::new_stdin + spawn_host_in_job + PipedProcess Windows migration (I8)
 │     • ProcessError::Spawn (M1), cmd.cwd NUL (M2), dead #[cfg] (M3)
 └──► 4.5 GatewayClient production prerequisites
       • auth_header fail-closed (I14), Retry-After on Status (I6), PartialStreamSnapshot (I4, ER-I8)
       • TargetSpec (source_kind, connection_id, max_output_tokens), ContinuationState connection_id
       • max_extension_events explicit error (ER-I10), compile_checked history alias check (ER-I18)
       • stateless_responses: true (ER-I7), CompletionResult dedup (ER-M5)
            │
            ▼ (after 4.1–4.5 green)
      4.6 Canonical transcript (ContentBlock::Refusal, canonical_blocks, isError) & D4 ToolResultContent
       │   (bounds, MIME allowlist, zero URL fetch, Chat downgrade diagnostic, validate_content bounds)
       ▼
      4.7 RecoveryCoordinator, LogicalRequestBudget, RunRecoveryBudget & RunBudgetLedger
       │   (fixes C3/C7/C11, ER-I2..I6, ring jitter, HTTP-date Retry-After, http.rs:151 redact)
       ▼
      4.8 Main-agent migration onto Unified mode (behind ExecutionMode, turn_timeout_secs, RefusalDelta)
       │   (remove #[allow(dead_code)] on gateway/mod.rs:11!)
       ▼
      4.9 Subagent migration onto Unified mode (GatewayClient::complete, D3 hook-free + revoke abort,
       │   fix I16/ER-I1 billing, inner bash char cap, full scrub, wave.rs cancel/panic, RunBudgetLedger)
       ▼
     4.10 Bounded GPUI event bridge, RunEnvelope fencing, ER-C7/ER-C8 fixes, panic catch_unwind,
       │   sync I/O off UI thread, StoreWriter, trim streaming_presentation.rs ≥1 line
       ▼
     4.11 Discovery, D7 /healthz vs /v1/health, managed.rs:161,266 bounds, supported_parameters,
       │   quit hook + ordered shutdown + automations cancel token
       ▼
     4.12 Consolidated integration binary (crates/openagent-runtime/tests/phase4_integration.rs),
           11/11 DecoderLimits paired fixtures, historical OpaqueBlock & real continuation.json tests,
           fix ER-I9 subagent mock, opt-in live Bifrost e2e smoke
```

*Windows linking note:* Consolidate Tier (b) integration tests into **1–2 binaries** (with submodules) to avoid `os error 1455` paging-file exhaustion; keep `-j 1`.

---

## 19. Complete Investigation Finding Traceability (54/54 + 27 New)

| Slice | Baseline Findings Covered | New Findings Covered |
| --- | --- | --- |
| **4.1** | I1, M9, M10, N1–N3 | ER-M6 (`sync.rs:310`), ER-I18 (facade), ER-M7 |
| **4.2** | C4, C5, I2 (core), I18 (MCP/batch), I21 (lease/gate), M12, M13 (`subagent/bash`) | ER-C4, ER-C5, ER-C6, ER-I11, ER-I12, ER-I13, ER-I14, ER-M1, ER-M8 |
| **4.3** | C1, C2, I3, I9, I11, I18 (`UNIQUE`/fail-open), I19, M4, M5, M6, M7 | ER-C1, ER-C2, ER-C3, ER-I15, ER-I16, ER-M2, ER-M3 |
| **4.4** | I7, I8, M1, M2, M3 | — |
| **4.5** | C6, I4 (`GatewayClient`), I5, I6, I14 | ER-I7, ER-I8, ER-I10, ER-I18 (`aliases`/conn), ER-M5 |
| **4.6** | I10, N6 (D4 wire) | ER-I17 (`ContentBlock::Refusal`, `isError`), ER-M2 |
| **4.7** | C3, C7, C11, M13 (`http.rs:151`), N4 | ER-I2, ER-I3, ER-I4, ER-I5, ER-I6, ER-M4, ER-N1, ER-N2 |
| **4.8** | C6 (prod wired), M8, M14, N2 (`mod.rs:11`) | — |
| **4.9** | C8, I16, I17, N5 | ER-I1, ER-M4 (subagent body/`Retry-After`) |
| **4.10** | C9, C10, I2 (`PendingApprovalSlot`), M15 | ER-C7, ER-C8, ER-I19 (`catch_unwind`/sync I/O/timeout) |
| **4.11** | I12 (`I-16`), I13 (`managed.rs:161,266`), I15 (bypassed), M11 | ER-I18 (`Drop`), ER-I19 (quit hook/`automations`), ER-M5 (`run_discover`) |
| **4.12** | I20 (11/11 `DecoderLimits`), M16 | ER-I9, ER-M8 (integration binary) |

*(Every one of the 54 baseline findings and all new findings is mapped to a concrete slice. Remaining legacy-retirement items stay cleanly in Phase 6.)*

---

## 20. Acceptance Criteria & Integration Test Strategy

### Four-Tier Test Taxonomy (Never Conflate Evidence!)

| Tier | What It Executes | Proves / Does NOT Prove |
| --- | --- | --- |
| **(a) Isolated unit & decoder fixtures** | Pure in-memory functions, **11/11 `DecoderLimits` paired `exact cap` + `cap+1`** (after `ER-I10` fix), D4 bounds/MIME/SSRF, `ToolAliasMap`, `repair.rs`, `auth_header`, `Retry-After` int+HTTP-date, `AttemptState`, `LogicalRequestBudget`. | Proves IR/logic/bounds. Does **NOT** prove transport, cancellation, or wiring. |
| **(b) Runtime integration tests** | Single binary `crates/openagent-runtime/tests/phase4_integration.rs` (submodules; `-j 1`): main + subagent through `GatewayClient` across all 4 `ApiKind`s (streaming & non-streaming multi-turn), approval/deny/revoke/`None`/single-use, dup dispatch & `UNIQUE` fail-closed, MCP post-write `OutcomeUnknown` & bounded `Content-Length`, D6 crash matrix + `pre_bash_bytes` + sibling immutability, provenance replay, partial output, D4 multimodal + Chat downgrade, retry/fallback budgets (`4`/cap `6`, Bifrost `0`), concurrent subagent `RunBudgetLedger` + `8/32` saturation, slow UI consumer + `run_id` fencing + `ER-C7`/`ER-C8`, worker panic + bounded shutdown, `run_with_cancel_relay` panic unwind (`<1s`), `PipedProcess` grandchild tree kill (`<2s`), historical `OpaqueBlock` & real `continuation.json` preservation, `ER-I9` fixed mock. | Proves real integrated runtime behavior against local loopback mocks & OS processes. Does **NOT** prove live vendor/Bifrost behavior. |
| **(c) Direct HTTP probes** | Local TCP mocks: slow-drip non-2xx error body timeout, stalled SSE (no thread leak), `Retry-After`, redirects, header denylist, `I-16` `/healthz` vs `/v1/health`. | Proves HTTP wire handling. Does **NOT** prove external services. |
| **(d) Authenticated live Bifrost e2e runtime smoke** | Opt-in `#[ignore]` (`OPENAGENT_LIVE_BIFROST_SMOKE=1`, loopback `BIFROST_VIRTUAL_KEY`): real `run_freehand_turn` (streaming + tool call + subagent `complete()`), zero secret leakage, clean cancel, observed retry count. | Proves live Bifrost runtime integration for configured routes only. **Does NOT prove direct vendor-native BYOK features** without authorized vendor credentials (Phase 8). |

**Blocking Phase 4 exit gate:** All Phase 1–3 suites + new Tier (a)–(c) suites green; `cargo fmt --all -- --check`; `cargo clippy -j 1 --workspace --all-targets -- -D warnings`; `cargo test -j 1 --workspace`; `node scripts/guardrails/run.mjs` (`0` errors, `0` warnings after trimming `streaming_presentation.rs`).

---

## 21. Phase 5 / 6 / 7 / 8 Carry-Forwards

- **Phase 5 (Billing & Pricing):** SQLite `billed_usage` migration (`cached_read_tokens`, `cache_write_tokens`, `reasoning_tokens`, `cost_basis`, first-class `subagent_id`), `ModelPricing` cache rates, `CostBasis::MissingPricingExplicitZero` (`"Unpriced"` vs `"$0.00"`), integer micro-dollar cleanup, fallback-target estimated attribution (`M-13`), partial/cancelled/stalled ledger accounting (`I-13`, `I-17b`). *(Phase 4 fixes only behavioral bugs `I16`/`ER-I1` without changing `billed_usage` schema.)*
- **Phase 6 (Legacy Retirement):** Delete `turn/stream/{http,sse}.rs`, `gateway/transport/{stream,events}.rs`, `use_gateway_transport`, `build_stream_client()`, blocking `apply_auth`, `parse_openai_sse_data`, legacy `compile_request` shims (`anthropic.rs:492`, `openai_chat.rs:342`, `openai_responses.rs:321`), `limits.rs:33` unused variant, `alias.rs:174`, `pub mod gateway` internal leaks (`lib.rs:14`), blocking `discovery::*`, and `reqwest` `blocking` feature (after `mcp/http.rs` migrates).
- **Phase 7 (Managed Backend Production Security):** Production auth, TLS, token expiry/revocation, tenant isolation, and quotas for `backend/server.mjs`.
- **Phase 8 (Production Certification):** Authenticated direct vendor BYOK compatibility, live vendor-native reasoning/signature/multimodal replay, full load/concurrency/dark-light UI certification.

---

## 22. Remaining Architectural Decisions Requiring Approval

1. **Migration v4 `attempt_records` DB literal (`ER-C1`):** Keep `'failed'` DB literal constrained to `dispatch_count = 0` for v1–v3 reader compatibility, or introduce a distinct `'failed_pre_dispatch'` enum value? *(Recommended: keep `'failed'` with `dispatch_count = 0` check.)*
2. **Post-tool 400/422 recovery default:** Fully retire automatic `revert_from_backup` for post-execution batches (always preserving history and returning typed `PostToolPayloadRejected`), or still allow rollback when all tools in the batch were strictly `Safe` (`update_plan`)? *(Recommended: retire automatic rollback completely — simpler, safer, zero hidden state.)*
3. **D9 `WindowsAppContainer` activation timing:** Switch `freehand/policy.rs:185` off hardcoded `CapabilitySet::host_process()` in Slice 4.2 once `PipedProcess` Job Object & `NetworkPolicy::AllowDomains` fail-closed checks land, or keep host-process default behind a separate AppContainer rollout gate? *(Recommended: separate AppContainer rollout gate per D9, while failing closed immediately for `Untrusted` workspaces and mandatory sandbox requests.)*
4. **D6 incremental persistence granularity for `Safe` tools:** Flush every tool outcome individually (including `update_plan`/`load_skill`) as literally stated by D6, or allow optional coalescing solely for pure read-only metadata? *(Recommended: flush every tool outcome individually for simplicity; measure NTFS latency with cached `(revision, bundle_id)` + compact JSON first.)*
5. **Default `ExecutionMode` on Phase 4 exit:** Keep `ExecutionMode::Legacy` default through Slices 4.1–4.11 and flip default to `Unified` at Slice 4.12 closure, keeping `Legacy` selectable via `OPENAGENT_EXECUTION_MODE=legacy` until Phase 6? *(Recommended: yes.)*
6. **`max_extension_events` contract (`ER-I10`):** Return explicit `Err(DecodeError::LimitExceeded)` from Anthropic & Responses decoders (strict fail-closed, matches `EventAccumulator`), or intentionally drop excess unknown extension events with a warning? *(Recommended: return explicit `LimitExceeded`.)*

---

## GSTACK REVIEW REPORT

| Review | Trigger | Why | Runs | Status | Findings |
| --- | --- | --- | --- | --- | --- |
| **VERDICT** | Phase 4 architecture review (`plan-eng-review`) | Validate 54 investigation findings, D1–D9, Corrections A–J, and 12-slice plan | 1 (6 independent tracks) | **APPROVE WITH CHANGES** | 54/54 validated (49 CONFIRMED, 5 REVISED, 0 REFUTED); **27 new findings** (8 Critical `ER-C1..ER-C8`, 19 Important `ER-I1..ER-I19`) + 8 Minor + 2 Info |
| **OUTSIDE COVERAGE** | Official provider D4 wire contracts | Verify multimodal `tool_result` acceptance across 4 APIs | 4 web searches | DONE | Anthropic, Responses, Gemini support multimodal tool results; OpenAI Chat `role:"tool"` **rejects** `image_url` (HTTP 400) |
| **CROSS-MODEL** | Multi-model / external CLI review | Not configured in this environment | 0 | NOT_RUN | Relied on 6 independent repository review tracks + direct source cross-checks |

**UNRESOLVED DECISIONS:**
- `attempt_records` Migration v4 `'failed'` literal (keep with `dispatch_count = 0` check) vs new `'failed_pre_dispatch'` literal (§22 #1).
- Post-tool 400/422 recovery: fully retire automatic rollback vs allow for strictly `Safe` tools only (§22 #2).
- D9 `WindowsAppContainer` activation timing for trusted Windows dev flows vs fail-closed-only in Phase 4 (§22 #3).
- D6 per-tool flush for all tools (incl. `Safe`) vs optional read-only coalescing after NTFS benchmark (§22 #4).
- Flipping `ExecutionMode` default to `Unified` at Slice 4.12 exit while retaining `Legacy` rollback until Phase 6 (§22 #5).
- `max_extension_events` explicit `LimitExceeded` error vs silent drop (`ER-I10`, §22 #6).
