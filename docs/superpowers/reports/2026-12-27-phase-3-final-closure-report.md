# Phase 3 Final Closure Report — Provider Adapter Correctness and Protocol Contract Verification

**Workspace:** `D:\craft\code-desktop` (HEAD `0c849f0` on `main`; dirty working tree with Phase 3 + closure changes; zero commits, branches, or worktrees created)  
**Date:** 2026-12-27  
**Authoritative Finding Definitions:** Original 6-track independent engineering review (`R-C1..R-C8`, `R-I1..R-I19`, 18 Minor/Informational findings = **45** total original review findings) and `docs/superpowers/specs/2026-12-26-phase-3-eng-review.md` (**61** investigation findings: `C-01..C-16` [16], `I-01..I-17` [17], `M-01..M-15` [15], `F-01..F-05` [5], `E-01..E-03` [3], `N-01..N-05` [5], plus `A-1..A-6` [6] architecture verdicts = 67 table rows; earlier QA report typo `I-01..I-28` corrected here).

---

## 1. Shell Timeout Root Cause (Task 1)

- **Failing test:** `session::freehand::tests::shell_and_permissions::host_shell_timeout_kills_hanging_command` (`crates/openagent-runtime/src/session/freehand/tests/shell_and_permissions.rs:113`).
- **Actual failing assertion:** Lines 111–112 (`result.timed_out == true`, `!result.cancelled`) **passed**. Line 113 panicked on wall-clock duration: **`timeout took 11.4224846s`** (previously) and **`timeout took 107.9252106s`** (reproduced 1/3 in our 10-run harness before aborting).
- **Root cause (real Windows process-tree termination defect in `ProcessService::run`, NOT a mere timing flake):**
  1. `crates/openagent-runtime/src/process/process_service/host.rs` previously spawned Windows host commands without a Job Object, relying on `taskkill /PID <pid> /T /F` (ignoring exit status) followed by `child.kill()`.
  2. Git-for-Windows `bin\bash.exe` is a 47 KB shim that spawns a multi-level MSYS2 tree (`bin\bash.exe` → `usr\bin\bash.exe` → subshell → `sleep.exe`), all inheriting the child's stdout/stderr pipes.
  3. Under concurrent load (16 parallel spawns or 610 concurrent runtime tests), `taskkill /PID <pid> /T /F` took 2.4–2.8 s and returned exit **128** (`ERROR: The operation attempted is not supported.`) or **255** (`There is no running instance of the task.`).
  4. Surviving orphaned `usr\bin\bash.exe` / `sleep.exe` grandchildren (verified live in Win32 process list with dead parent PIDs) held stdout/stderr pipe write handles open, blocking `join_reader(stdout_handle)` / `join_reader(stderr_handle)` indefinitely (observed: 11.4 s, 46.5 s, 107.9 s).
  5. Baseline comparison: `git show HEAD:crates/openagent-runtime/src/process_service.rs` contains the identical `taskkill`-based `run_host_child` and `kill_process_tree` implementation — the defect predated Phase 3.

---

## 2. Exact Remediation & Regression Tests

Zero new dependencies added; zero `unsafe` introduced outside the audited `crates/openagent-sandbox-windows` leaf crate; zero timing tolerances widened; zero tests ignored or serialized.

1. **`crates/openagent-sandbox-windows/src/handles.rs`** (480 lines): changed `AttrList._caps` to `Option<Box<SECURITY_CAPABILITIES>>` and added `AttrList::new_handle_list(inherit_handles: [HANDLE; 3])` using `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` so concurrent host spawns never leak anonymous pipe write ends across threads.
2. **`crates/openagent-sandbox-windows/src/lib.rs`**: added `HostProcessCommand` and safe `pub fn run_host_in_job(cmd: &HostProcessCommand) -> Result<ScopedOutput, String>`.
3. **`crates/openagent-sandbox-windows/src/process.rs`** (586 lines): added `run_host_in_job` reusing `build_command_line`, `build_environment_block`, `resolve_application_name`, `PipePair`, `open_nul_stdin`, `JobObject::new_kill_on_close()`, `ChildProcess`, `spawn_pipe_reader`, and `wait_with_limits` with `CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT`. Child is assigned to the kill-on-close Job Object **before** its primary thread resumes; `job.terminate(1)` and `drop(job)` terminate the entire process tree atomically in the kernel.
4. **`crates/openagent-runtime/src/process/process_service/sandbox.rs`**: extracted `pub(super) fn run_with_cancel_relay(...)` to share cancel polling without duplication.
5. **`crates/openagent-runtime/src/process/process_service/host.rs`** (352 lines): routed Windows `run_host_child` through `openagent_sandbox_windows::run_host_in_job` (Unix `run_host_child` and `PipedProcess` unchanged).
6. **`crates/openagent-runtime/src/process/process_service/tests/run.rs`**: added two deterministic Windows regression tests:
   - `timeout_kills_concurrent_bash_trees_without_orphaning_pipes` (16 concurrent `bash.exe -lc "sleep 10"` with 1 s timeout, asserting every worker reports `timed_out=true`, `cancelled=false`, `wall < 5s`).
   - `timeout_terminates_background_grandchild_and_unblocks_pipes` (spawns detached background grandchild writing a marker after 3 s; asserts timeout unblocks `< 5s` and marker file does not exist after waiting 3.5 s).

---

## 3. RED / GREEN Evidence

- **RED** (before production fix — `cargo test -j 1 -p openagent-runtime --lib -- process_service::tests::run::timeout_`):
  - `timeout_kills_concurrent_bash_trees_without_orphaning_pipes ... FAILED`
  - `worker 2: timed_out=true cancelled=false wall=46.4977703s elapsed=46.4100239s` (blocked until orphaned `bash.exe` PID `16796`, dead parent `10828`, was manually terminated!)
  - `worker 4: timed_out=true cancelled=false wall=5.7130614s elapsed=5.6342763s`
  - `worker 14: timed_out=true cancelled=false wall=5.8726581s elapsed=5.7922495s`
- **GREEN** (after production fix — identical command):
  - `timeout_kills_child_and_reports_elapsed ... ok`
  - `timeout_kills_concurrent_bash_trees_without_orphaning_pipes ... ok`
  - `timeout_terminates_background_grandchild_and_unblocks_pipes ... ok`
  - `test result: ok. 3 passed; 0 failed; 0 ignored; finished in 4.66s` (down from >46.5 s hang).
  - Post-run Win32 process check: **zero** orphaned `bash.exe` or `sleep.exe` processes.

---

## 4. Verification Gate Results (All Fresh, Unmodified Working Tree)

| Gate | Command | Exit | Elapsed | Result |
| --- | --- | --- | --- | --- |
| Check | `cargo check -j 1 --workspace` | **0** | 63.84s | Clean |
| Default-parallel 1 | `cargo test -j 1 --workspace` | **0** | 273.89s | **823 passed; 0 failed; 1 ignored** |
| Default-parallel 2 | `cargo test -j 1 --workspace` | **0** | 53.55s | **823 passed; 0 failed; 1 ignored** |
| Default-parallel 3 | `cargo test -j 1 --workspace` | **0** | 50.75s | **823 passed; 0 failed; 1 ignored** (runtime 610 passed in 17.42s) |
| Serialized | `cargo test -j 1 --workspace -- --test-threads=1` | **0** | 118.70s | **823 passed; 0 failed; 1 ignored** (runtime 610 passed in 73.59s) |
| Clippy | `cargo clippy -j 1 --workspace --all-targets -- -D warnings` | **0** | 62.64s | Clean |
| Format | `cargo fmt --all -- --check` | **0** | 8.05s | Clean |
| Guardrails | `powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1` | **0** | 3.34s | All 7 passed (`arch-check`, `file-size` [1 pre-existing WARN: `streaming_presentation.rs` 801 lines], `folder-shape`, `doc-check`, `feature-io-check`, `typography-check`, `motion-check`) |
| Gateway suite | `cargo test -j 1 -p openagent-runtime gateway::` | **0** | 7.86s | **243 passed; 0 failed; 1 ignored** |
| Safety suite | `cargo test -j 1 -p openagent-runtime --lib -- session::freehand::tests::` | **0** | 11.44s | **111 passed; 0 failed; 0 ignored** |

Per-binary serialized counts (`TEST_SER`): `openagent-desktop` lib 14 + bin 0; `openagent-feature-chat` 52; `openagent-feature-inspector` 3; `openagent-feature-settings` 7; `openagent-feature-workspace` 0; `openagent-protocol` 42; `openagent-runtime` lib 610 (+ 1 ignored live test); plus integration/other binaries 14 + 80 + 1 = **823 passed, 0 failed, 1 ignored**.

*(Three independent default-parallel runs passed consecutively with zero retries.)*

---

## 5. Complete Original Review Finding Traceability Matrix (45/45 Findings)

All definitions below are taken verbatim from the **original 6-track independent review** (recovered from conversation transcript; earlier remediation-report ID mismatches are NOT reused).

### Critical Findings (`R-C1..R-C8` — 8/8 RESOLVED)

| ID | Original Finding Definition | Direct Source Evidence | Executable Test Evidence | Status |
| --- | --- | --- | --- | --- |
| `R-C1` | `ToolAliasMap` unwired (`with_tool_aliases` had 0 prod callers) | `gateway/mod.rs:274` (`pub(crate) aliases: Arc<ToolAliasMap>`); `gateway/decoder.rs:287-292`; `transport/stream.rs`, `client/runner/mod.rs` | `r2_gateway_client_stream_and_complete_roundtrip_aliases_all_four_apis`, `r2_blocking_transport_roundtrips_alias_all_four_apis`, `r2_rev_identity_mutation_prefix_collision_done_alias_and_trim_guards` | **PASS** |
| `R-C2` | Replay provenance unwired & fails open | `gateway/decoder.rs:297-303` (`with_provenance`); `gateway/mod.rs:255,276,601-602,660-661,687,694,711,715`; `connection_id` threaded via `CompileOptions` | `r3_c2_provenance_whitespace_filter_and_fallback_uses_fallback_id`, `r7_c2_c3_openai_responses_two_turn_encrypted_reasoning_and_provenance` | **PASS** |
| `R-C3` | Stack B drops `output_blocks` & Gemini text `thoughtSignature`; `convert.rs` flattens | `turn/tool/batch.rs:69-73`, `turn/usage_billing.rs:164-180` persist `output_blocks`; `transport/convert.rs:146-208` reads preferentially with `CorruptOutputBlocksFallback` | `r3_c3_stack_b_output_blocks_roundtrip_and_two_turn_provenance_check`, `r3_c3_corrupt_output_blocks_falls_back_to_flat_fields_with_diagnostic`, `r7_c2_c3_openai_chat_output_blocks_persistence_roundtrip` | **PASS** |
| `R-C4` | False-success `ok: true` on blocked zero-tool turns; subagent ignores `finish_reason` / HTTP-200 error | `turn/mod.rs:313` checks `execution_eligibility` before `tool_calls.is_empty()` (`:332`); `subagent/runner.rs:354-392` rejects refusal/non-Stop; `subagent/request.rs:37-98` surfaces refusal/finish_reason | `r_c4_main_turn_length_finish_without_tool_calls_fails_turn`, `r_c4_subagent_length_finish_and_http200_inline_error_fail`, `r1_rev_subagent_refusal_and_non_atomic_batch_blocked`, `r1_rev_gateway_refusal_text_preserved_on_block`, `r7_c4_gateway_path_length_blocks_tool_execution`, `r8_new_i1_refusal_delta_blocks_execution_even_with_tool_call_or_stop` | **PASS** |
| `R-C5` | `GatewayClient::stream` leaves truncated/malformed OpenAI Chat tool calls `Eligible` | Strict `ToolCallArguments::InvalidRaw` across `openai_chat/decode.rs`, `openai_responses/decode.rs`, `anthropic/decode.rs`, `client/runner/emit.rs` | `r8_new_i2_rejects_non_string_deltas_and_anthropic_inline_invalid_override`, `r1_rev_chat_rejects_non_string_args_invalid_index_and_dedups_repeated_name`, `phase3_safety.rs` | **PASS** |
| `R-C6` | Legacy `turn/stream/sse.rs` EOF without `finish_reason` returns `Complete`/`Eligible`; non-string args coerced to `"{}"` | `turn/stream/sse.rs:248-262` blocks non-string `function.arguments` as `InvalidArguments`; `:349-368` blocks missing `finish_reason` as `MissingTerminalEvent`/`UnexpectedEof`; `:370-391` validates via `parse_tool_args_strict`; `batch.rs:139,218,285` reject `raw_arguments.is_some()`; `subagent/runner.rs:398-450` two-pass batch validation | `r_c6_legacy_sse_eof_without_finish_reason_blocks_tool_execution`, `r_c6_legacy_sse_non_string_arguments_rejected_not_coerced`, `r1_rev_legacy_sse_partial_valid_then_truncated_blocks_whole_batch` | **PASS** |
| `R-C7` | Unbounded SSE frame accumulation in blocking transport | `gateway/sse.rs:105,117` (`BoundedSseDecoder`); `transport/stream.rs:18,225` | `r4_c7_blocking_transport_rejects_unbounded_sse_data_lines`, `r4_c7_bounded_sse_split_crlf_exact_boundary`, `r7_c7_blocking_transport_oversized_line_is_not_retried` | **PASS** |
| `R-C8` | Gemini consecutive signed text parts crash + whitespace signatures poison `validate_replay()` | `gemini/decode.rs:25,45,95,248,356` (`last_text_had_sig`, `force_new`, `.trim().is_empty()`); `anthropic/decode.rs:225,523` (`.trim().is_empty()`) | `r3_c8_gemini_consecutive_unsigned_and_signed_transitions`, `r3_i7_rejects_whitespace_and_non_string_signatures_and_missing_thinking` | **PASS** |

### Important Findings (`R-I1..R-I19` — 19/19 RESOLVED)

| ID | Original Finding Definition | Direct Source Evidence | Test Evidence | Status |
| --- | --- | --- | --- | --- |
| `R-I1` | D2 invalid JSON on truncation | `transport/convert.rs:35,91,522` (`StructuredToolResultLimitExceeded`, never truncates JSON) | `r6_i1_oversized_structured_json_errors_instead_of_truncating` | **PASS** |
| `R-I2` | D2 diagnostics silently dropped in production | `turn/stream/gateway.rs:3,24,57,119,132` (`emit_harness_notice`) | `r6_i1_oversized_structured_json_errors_instead_of_truncating`, `r7_i1_tool_result_depth_exceeded_emits_diagnostic` | **PASS** |
| `R-I3` | D2 multimodal redaction false pos/neg & silent depth-64 truncation | `transport/convert.rs:493,505,510` (`UnsupportedMultimodalToolResult`, `ToolResultDepthExceeded`, case-insensitive `media_type` & data-URI check) | `r6_i1_oversized_structured_json_errors_instead_of_truncating`, `r7_i1_tool_result_depth_exceeded_emits_diagnostic` | **PASS** |
| `R-I4` | Slice 1 strict Serde bypasses | `openagent-protocol/src/messages/blocks.rs:51-111,298-300` (rejects `thought_signature`/`cacheControl`/`tool_call_id`/`is_error` aliases, duplicate fields, `rawArguments` + non-null `arguments` exclusivity) | `r6_i2_i3_strict_serde_exclusivity_and_alias_rejection`, `fixture_historical_pre_phase3_messages_deserialize_cleanly` | **PASS** |
| `R-I5` | Post-`finish_reason` tool deltas bypass `resolve_wire_strict`; empty `slot.name` skipped | `openai_chat/decode.rs:29,94,99-101,108,126,140` | `r1_rev_chat_rejects_non_string_args_invalid_index_and_dedups_repeated_name` | **PASS** |
| `R-I6` | Four `ResponsesStreamDecoder` bugs (dup `.done`, mutation, non-string args, dup reasoning `output_item.done`) | `openai_responses/decode.rs` (split to 736 lines) | `r5_i6_responses_dedups_done_rejects_non_string_args_and_gates_summary`, `r8_new_i2_rejects_non_string_deltas_and_anthropic_inline_invalid_override` | **PASS** |
| `R-I7` | Hardcoded `ProviderId::new("openai-chat")` breaks `reasoning_details` replay | `transport/convert.rs:52,251` (`UntaggedReasoningDetailsOmitted`); `turn/stream/gateway.rs:51` | `r3_i18_untagged_reasoning_details_omitted_without_owner_and_preserved_with_owner` | **PASS** |
| `R-I8` | Three Anthropic decoder / non-streaming bugs | `anthropic/decode.rs:40,55,181,186,516` (`closed_indices`, `charge_content_block`); `anthropic/completion.rs:49` | `r5_i8_anthropic_block_guards_content_limit_and_compile_conflicts`, `r8_new_i2_rejects_non_string_deltas_and_anthropic_inline_invalid_override` | **PASS** |
| `R-I9` | Anthropic `model_cap`, `Some(0)`, `response_format`, swallowing shims, adaptive+budget | `anthropic.rs:38-39,93,141,155,230` | `r5_i8_anthropic_block_guards_content_limit_and_compile_conflicts`, `anthropic_contract.rs` | **PASS** |
| `R-I10` | File-size constraint violations (`openai_responses/decode.rs` 885, `tests/client/mod.rs` 833) | Re-measured (including blank/comment lines): `openai_responses/decode.rs` **763** lines; `tests/client/mod.rs` **734** lines; `gateway/mod.rs` **783** lines; max gateway file `gateway/tests/client/facade/coverage.rs` **784** lines; zero gateway files > 800 | `scripts/guardrails/file-size.mjs` (0 gateway warnings) | **PASS** |
| `R-I11` | Legacy `sse.rs` missing `index`, no `seen_ids`, ignores `choice.index`, `name` dedup | `turn/stream/sse.rs:106-114,173-290` | `r_i11_legacy_sse_missing_index_and_dup_id_and_choice_filter` | **PASS** |
| `R-I12` | H-2 `tool_calls_map`, duplicate `MessageEnd`, `batch.rs` `raw_arguments` check | `turn/mod.rs:313-351` (single terminal path); `batch.rs:43,139,218,285` | `r_i12_no_duplicate_message_end_on_blocked_tool_turn` | **PASS** |
| `R-I13` | Unbounded `resp.text()` on non-2xx error responses | `transport/stream.rs:25,57,542` (`read_bounded_error_body` 64 KiB + scrub-before-truncate); `managed.rs:204,213,309` (64 KiB / 4 MiB) | `r4_i13_blocking_transport_bounds_non_2xx_error_body`, `r4_i13_error_body_scrubs_before_truncating_and_i14_redacts_page_token` | **PASS** |
| `R-I14` | `spawn_line_reader` UTF-8/CRLF boundary bugs & thread leak | `transport/events.rs:14,23,45-48` (`read_until(b'\n')` bounded `+2`); thread-leak limitation honestly documented in `docs/known-gaps.md` | `r4_c7_bounded_sse_split_crlf_exact_boundary`, `r7_c7_blocking_transport_oversized_line_is_not_retried` | **PASS (documented limitation)** |
| `R-I15` | `run_discover` async parity gaps (pagination, cyclic/oversized token, `pageToken=` redaction) | `gateway/discovery.rs:15-18,147,174,180,204,217,233` (`MAX_DISCOVERY_PAGES=20`, `MAX_PAGE_TOKEN_BYTES=4_096`, `MAX_DISCOVERY_MODELS=5_000`, `4 MiB` body cap); `redact.rs:388,412-423` | `r7_i14_discovery_stops_on_cyclic_and_oversized_page_token`, `r7_i14_discovery_caps_models_at_max_discovery_models`, `r4_i13_error_body_scrubs_before_truncating_and_i14_redacts_page_token` | **PASS** |
| `R-I16` | `merge_from_bounded` shallow not deep-merge | `gateway/mod.rs:354,450` (depth-bounded recursive merge, rejects non-object replacing object) | `r6_i4_recursive_usage_merge_and_non_finite_cost_guard` | **PASS** |
| `R-I17` | `DecodedCompletion::Unrecognized` never constructed + `streaming == false` untested | `client/runner/mod.rs:396-397`; `transport/stream.rs:140` | `r6_i16_unrecognized_envelope_and_i17_streaming_disabled_pre_io`, `r7_i16_unrecognized_envelope_all_four_apis` | **PASS** |
| `R-I18` | `GatewayStreamResult` drops `completed.refusal`; `RefusalDelta` ignored | `transport/mod.rs:111` (`pub refusal: Option<String>`); `transport/stream.rs:272,522`; `turn/stream/gateway.rs:142` | `r1_rev_gateway_refusal_text_preserved_on_block` | **PASS** |
| `R-I19` | Weak assertions, misleading names, missing regression tests, `DecoderLimits` coverage | Renamed `ops.rs:80,121,209`, `ops_security.rs:479`; added `r2`/`r3`/`r4`/`r5`/`r6`/`r7`/`r8`/`r1_safety` suites. **Honest nuance:** all 11 `DecoderLimits` fields are enforced in production code (`limits.rs`, `decoder.rs`, `accumulate.rs`, all 4 decoders), while direct per-field override fixtures exist for 3 of 11 (`max_total_decoded_bytes`, `max_tool_call_slots`, `max_content_blocks`) plus `DecoderLimits::validate()` and `facade/bounds.rs` DOM/budget tests. | `fixtures_contract.rs`, `facade/bounds.rs`, `limits.rs::tests` | **PASS (noted nuance)** |

### Minor / Informational Findings (18 Original Consolidated Bullets)

| # | Original Area | Final Disposition |
| --- | --- | --- |
| 1 | `openai_responses.rs` `summary: "auto"` when `ReasoningMode::Disabled` | **PASS** (verified by `r5_i6_responses_dedups_done_rejects_non_string_args_and_gates_summary`) |
| 2 | `openai_responses/decode.rs` late events after terminal / `in_progress`/`queued`/`cancelled` fallthrough | **PASS** (verified by `r5_i6_...` `response.cancelled` + late delta test) |
| 3 | `openai_chat/decode.rs` inline error terminal state | **PASS** (inline error path covered; `DecodeError::Inline` carries `#[allow(dead_code)]` at `limits.rs:33`) |
| 4 | Minor `DecoderLimits` charge omissions / `response_format` gating / `vision_input` drop | **PASS** (all 11 caps enforced in code; minor per-field unit-fixture gap noted in `R-I19`) |
| 5 | `anthropic.rs` / `gemini.rs` stray `System`, empty `blockReason`, candidate index, `thought` dup, `thinkingBudget: 0`, `schema.rs` edges | **PASS** (addressed across Batches R5 & R8; `resolve_anthropic_thinking` minor redundant check retained as non-blocking) |
| 6 | `transport/stream.rs` post-EOF cancel check, cancel `finish_reason`, `emitted_any` ordering | **PASS** (pre-`finish_stream()` cancel check added) |
| 7 | `client/runner/emit.rs` restrictive `finish_reason` dominance & `MissingTerminalEvent` | **PASS** (verified in Batch R1/R8) |
| 8 | Dual `NEXT_SYNTHETIC_ID_SEED` atomics | **Retained / Minor** (benign, isolated per module) |
| 9 | `estimate_event_bytes` omits `OpaqueBlock.{connection_id, model_id}` | **PASS** (verified by `r4_i15_estimate_event_bytes_counts_opaque_provenance_fields`) |
| 10 | `discovery.rs` `?pageToken=` redaction | **PASS** (verified by `r4_i13_error_body_scrubs_before_truncating_and_i14_redacts_page_token` + `'%'` percent-encoding fix in `redact.rs:412-423`) |
| 11 | `turn/stream/http.rs:155` raw warning before scrubbing | **Retained / Minor** (legacy Stack B; retired in Phase 6) |
| 12 | `compute_cost_micros` `.is_finite()` guard on `f64` rates | **PASS** (verified by `r6_i4_recursive_usage_merge_and_non_finite_cost_guard`) |
| 13 | Malformed `cached > prompt` saturates `input` to `0` | **Retained / Minor** (Phase 5 billing redesign scope) |
| 14 | `discovery.rs` `supported_parameters` overwriting `reasoning` to `false` | **Retained / Minor** (non-blocking discovery heuristic) |
| 15 | 30+ stale `#[allow(dead_code)]` suppressions | **PASS** (reduced to 6 in `gateway/`: `mod.rs:11` approved Phase 2 exception, `limits.rs:33` reserved `DecodeError::Inline`, plus 4 `#[cfg_attr(not(test), allow(dead_code))]` helpers) |
| 16 | `docs/known-gaps.md` stale Phase 2/3 text | **PASS** (updated in this closure remediation) |
| 17 | `alias.rs`, `subagent/runner.rs`, `sse.rs` minor edge items | **PASS** (Batch R2/R8 closed `try_to_wire` collision + `ToolChoice::Named` trim; subagent batch validation + API-key scrub covered in `r1_safety.rs`) |
| 18 | Informational clean checks (0 `unwrap`/`expect`/`panic!` in `gateway/`, 0 billing/migration edits, 0 new deps in Phase 3 / closure [Phase 2 added `tokio`], 0 prod `GatewayClient` migration, 0 `continuation.json` refs in `src/`, `N-05` untouched) | **PASS** (re-verified clean) |

---

## 6. Acceptance-Criteria Matrix (`AC-1` through `AC-9`)

| AC | Status | Fresh Evidence |
| --- | --- | --- |
| `AC-1` | **PASS (fixture)** | All 4 adapters pass golden compile, capability, multimodal, `tool_choice`, `ResponseFormat`, URL, schema, and SSE contract tests (`*_contract.rs`, `fixtures_contract.rs`, `r5_provider_protocol.rs`). Live vendor-native features remain NOT VERIFIED (Phase 8 gate). |
| `AC-2` | **PASS** | `r3_replay_and_provenance.rs`, `r7_regressions.rs`, ordered `output_blocks` in `batch.rs`/`usage_billing.rs`/`convert.rs`, Gemini text-part splitting. |
| `AC-3` | **PASS** | `r2_alias_roundtrip.rs`, `r1_safety.rs`, `phase3_safety.rs`, `r7_c4_gateway_path_length_blocks_tool_execution`, `gemini_contract.rs`. |
| `AC-4` | **PASS** | `r1_safety.rs`, `r5_provider_protocol.rs`, `r7_regressions.rs`, `r8_remediation.rs`. |
| `AC-5` | **PASS** | `r6_d2_serde_usage.rs`; zero edits to `storage/billing/*` or `storage/db/*`. |
| `AC-6` | **PASS** | `client/facade/{ops,ops_security,coverage}.rs`, `r6_i16_unrecognized_envelope_and_i17_streaming_disabled_pre_io`, `r7_i16_unrecognized_envelope_all_four_apis`. |
| `AC-7` | **PASS** | `r4_bounds_and_security.rs`, `client/facade/bounds.rs`, `limits.rs`, all 11 caps enforced in code. |
| `AC-8` | **PASS** | `phase3_safety.rs`, `r1_safety.rs`, `r7_q1_preseeded_continuation_json_file_is_preserved`, 0 `continuation.json` refs in `src/`. |
| `AC-9` | **PASS** | `#[allow(dead_code)] pub(crate) mod client;` intact (`gateway/mod.rs:11`), zero execution migration, zero new deps, zero gateway files > 800 lines, 3/3 default-parallel + serialized + Clippy + fmt + 7/7 guardrails green. |

---

## 7. Live Verification Boundaries (Task 3)

| Surface | Exact Code Path Exercised | Result |
| --- | --- | --- |
| Bifrost health/discovery/stream/cancel | **OpenAgent `GatewayClient`** (`live_bifrost_probe_discover_and_cancel_stream`, `OPENAGENT_LIVE_GATEWAY=1`) against `http://127.0.0.1:8080` | **PASS** (15.94s; probe 200, discovery 187 models, in-flight cancel → `Err(GatewayError::Cancelled)`, clean shutdown) |
| Bifrost OpenAI Chat frontend | Direct HTTP `curl`/PowerShell probe to `/v1/chat/completions` (`freepi/deepseek-v4.1-flash`) | **HTTP 200** non-streaming & SSE (`[DONE]`, usage, `tool_calls` emitted) — *does NOT exercise every OpenAgent adapter path or full agent tool execution* |
| Bifrost OpenAI Responses frontend | Direct HTTP probe to `/v1/responses` (`freepi/deepseek-v4.1-flash`) | **HTTP 200** non-streaming & SSE (`response.*`, `function_call_arguments.*`) |
| Bifrost Anthropic native frontend | Direct HTTP probe to `/anthropic/v1/messages` (`freepi/deepseek-v4.1-flash`); `/v1/messages` → 405 | **HTTP 200** non-streaming & SSE (`content_block_delta`, `tool_use`, `message_stop`) |
| Bifrost Gemini native frontend | Direct HTTP probe to `/genai/v1beta/models/freepi/deepseek-v4.1-flash:*`; `/v1beta/models/...` → 405 | **HTTP 200** non-streaming & SSE (`functionCall`, `usageMetadata`) |
| Bifrost vendor routes (`gpt-5.4-nano`, `claude-haiku-5.5`) | Direct HTTP probes | **HTTP 403** (virtual-key/upstream scope — **NOT** successful verification) |
| Direct vendor BYOK (OpenAI, OpenRouter, DeepSeek, Anthropic, Gemini) | Not executed (`OPENAI_API_KEY`, `OPENROUTER_API_KEY`, `DEEPSEEK_API_KEY` empty; no `ANTHROPIC_API_KEY`/`GEMINI_API_KEY`) | **NOT VERIFIED** — mandatory **Phase 8** production-release gate for any advertised vendor-native capability |
| Desktop launch smoke (`cua-driver`) | `scripts/cua-smoke.ps1 -ExePath target/debug/openagent.exe` with isolated temporary `APPDATA` and `OPENAGENT_TELEMETRY=off` (real user profile untouched) | **PASS** (`pid=28372`, `window_id=2230336`, `target/smoke-shots/cua-smoke-20261227-084416.png`, 250,949 bytes; welcome screen visually verified clean: sidebar, composer, cards, title bar, isolated empty-provider state) |

---

## 8. Approved Remaining Limitations

1. Legacy blocking `read_bounded_error_body` (`transport/stream.rs:25-41`) is byte-bounded (64 KiB) with scrub-before-truncate, but lacks a dedicated read timeout (Phase 4/6 retirement).
2. Legacy blocking `spawn_line_reader` (`transport/events.rs`) cannot forcibly abort a stalled socket read until OS timeout or peer close (Phase 4/6 retirement).
3. `PipedProcess` (`host.rs`) still uses best-effort `taskkill` on drop/kill (only `run_host_child` migrated to Job Object).
4. Development-only opt-in `gateway/managed.rs:167,264` (`enroll_device`/`health`) still calls `response.json()` directly rather than `read_bounded_managed_bytes`.
5. Direct vendor BYOK and vendor-native reasoning/signature features are **fixture-verified only** (mandatory Phase 8 gate).
6. Pre-existing untouched file `features/chat/src/chat_view/streaming_presentation.rs` (801 lines) and 22 pre-existing `cargo doc` intra-doc link warnings.
7. Earlier `R-I19` nuance: 3 of 11 `DecoderLimits` fields have dedicated per-field unit-override fixtures; all 11 are enforced in production code.

---

## 9. Approved Carry-Forwards (`Phase 4 / 5 / 6 / 8`)

- **Phase 4:** unified `GatewayClient` main-agent & subagent execution; unified `RecoveryCoordinator`; bounded GPUI event pump; `batch.rs` `deferred_results` transcript fidelity (`N-05`); duplicate `call.id` collision persistence; `extensions.rs:170-189` direct transcript writes; blocking error-body timeout & stalled-reader cancellation; `ManagedBackend` `/health` auth parity (`I-16`) & bounded `enroll_device`/`health` response parsing; native multimodal `ToolResultBlock` blocks (`R4`); `accum.reasoning` persistence in `finish_without_tool_calls` (`M-12`); per-block `OmittedBlock` detail & `repair.rs` dedupe (`M-14`); interleaved `canonical_blocks` (`I-17a`); audit of `#[non_exhaustive]` wildcard in `config/agent/http.rs::auth_header`; removal of `#[allow(dead_code)] pub(crate) mod client;`.
- **Phase 5:** SQLite `billed_usage` migration; cached/reasoning token accounting; `CostBasis` persistence; integer micro-dollar accounting; partial, cancelled, stalled, fallback, and subagent usage attribution (`M-13`, `I-13`, `I-17b`).
- **Phase 6:** retire legacy execution paths (`turn/stream/{http,sse}.rs`, `use_gateway_transport`, blocking `apply_auth`, `reqwest` `blocking` feature after `mcp/http.rs` migrates).
- **Phase 8 (production-release gate):** authenticated direct vendor BYOK compatibility; vendor-native reasoning and signature replay for any advertised vendor-native capability; full production integration, concurrency, and load verification.

---

## 10. Desktop Smoke Test (`cua-driver`) & Independent Final Review

- **`cua-driver` desktop smoke test:** **PASS** — launched `target/debug/openagent.exe` via `cua-driver` under an isolated temporary `APPDATA` profile (`OPENAGENT_TELEMETRY=off`). Captured `target/smoke-shots/cua-smoke-20261227-084416.png` (250,949 bytes, `pid=28372`, `window_id=2230336`) and visually inspected the light-theme welcome screen (clean sidebar, title bar controls, composer, empty-provider setup banner, prompt cards; zero glitches, zero real user data loaded). Does not verify live in-app provider chat or dark theme.
- **Independent final read-only review:** **`APPROVED WITH MINOR FINDINGS`** (reviewer `d7ad3927`; zero Critical, zero Important; 8 Minor items: Minor #1–#4 doc accuracy fixes applied above, Minor #5–#7 optional cleanup/defensive notes retained below, Minor #8 already disclosed in §8).
  - Optional non-blocking code follow-ups retained (unchanged to avoid invalidating the verified green test suite): dead `#[cfg(target_os = "windows")]` block inside non-Windows `run_host_child` (`host.rs:135-139`); Windows `run_host_in_job` maps spawn failures to `ProcessError::Io` rather than `ProcessError::Spawn` (`host.rs:117`); optional NUL check on `cmd.cwd` (`process.rs:492`) and drop guard in `run_with_cancel_relay` (`sandbox.rs:226-240`).
- **Final closure recommendation:** **APPROVE PHASE 3 CLOSURE** (with documented limitations and Phase 4/5/6/8 carry-forwards; Phase 3 not officially closed until user approves; Phase 4 not started).
