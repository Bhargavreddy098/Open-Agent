# Phase 4 Engineering Investigation — Unified Agent Execution, Tool Execution, Recovery Coordination, Transcript Fidelity, and Bounded UI Event Delivery

> **Status:** Complete read-only engineering investigation (no application source, dependencies, tests, Docker config, SQLite schemas, credentials, or user data modified; zero commits, branches, or worktrees created).  
> **Date:** 2026-12-27  
> **Workspace:** `D:\craft\code-desktop` (Phase 3 closure approved with documented limitations)  
> **Method:** Read all binding Phase 1–3 specifications, engineering reviews, plans, closure report, and `docs/known-gaps.md`; executed **eight independent read-only investigation subagents (Tracks A–H)**; cross-checked conflicting line numbers and claims directly against current repository source.  
> **Next step:** Stop here for engineering review. Do **not** invoke `/plan-eng-review` or begin implementation until explicitly approved.

---

## 1. Executive Summary

Phase 3 closed with a contract-verified canonical IR, shared stateful `StreamDecoder` / `EventAccumulator`, `ToolAliasMap`, replay provenance, Windows host Job Object termination (`run_host_in_job`), and an isolated async `GatewayClient` (125 tests). **However, production execution remains fragmented across four incompatible stacks:**

1. **Stack A (Legacy OpenAI Chat SSE):** `turn/stream/{http,sse}.rs` — handles default OpenAI Chat turns with no fallback targets; owns 3 of 4 HTTP 400/422 recovery paths (`reasoning_content`, context overflow, post-tool rollback), uses unbounded `read_line`/channels, ignores `Retry-After`, never uses `ToolAliasMap`, and cannot cancel blocking I/O mid-flight.
2. **Stack B (Blocking Gateway Transport):** `turn/stream/gateway.rs` + `gateway/transport/*` — handles non-OpenAI-Chat or fallback chains; uses the Phase 3 `StreamDecoder`/`EventAccumulator`, **silently drops 3 of 4 HTTP 400/422 recovery paths**, rebuilds a fresh `reqwest::blocking::Client` per turn, lacks an error-body read timeout, leaks stalled reader threads on hung sockets, drops `RefusalDelta` and `res.response_id`, and synthesizes `provider_id` as `connection_id` on fallback.
3. **Subagent Blocking JSON Path:** `subagent/runner.rs` — completely bypasses `ctx.parent.gateway`, hardcodes `POST {base_url}/chat/completions` with `stream: false`, ignores `api_kind`, `source_kind`, capabilities, pricing, fallbacks, and hooks; has a `billed_usage` `run_id` mismatch bug, skips `UsageSource::Estimated` rows, drops `child.estimated`, and cannot cancel mid-request.
4. **Unused Async `GatewayClient`:** `gateway/client/*` (`#[allow(dead_code)] pub(crate) mod client;` at `gateway/mod.rs:11`) — **zero production callers**. All 125 `GatewayClient` tests exercise an unintegrated transport, while all 111 `freehand` tests bypass it.

Beyond transport unification, this investigation confirmed **several critical correctness and safety defects that must be solved in Phase 4** (some previously unreported):

- **Transcript & batch durability (`N-05` + newly spotted):** 9 early-exit `BatchOutcome::Stop` branches in `turn/tool/batch.rs` drop already-completed/denied `deferred_results` so next-turn repair overwrites them with `INTERRUPTED_TOOL_RESULT`; direct transcript writes in `batch.rs` and `turn/tool/extensions.rs:186-206` bypass `deferred_results` and swallow errors; duplicate `call.id`s collide in `BTreeMap<String, String>`; `repair.rs` lets orphan/duplicate tool results trigger a full session wipe.
- **Unsafe post-tool rollback:** `turn/stream/http.rs:237-281` calls `revert_from_backup` after side-effecting `bash`/MCP tools already executed without checking `AttemptRecord` or `RetryClass`, hiding completed side effects from the model.
- **Stdio MCP duplicate-execution & OOM defects (newly spotted):** `mcp/stdio.rs:150-156,299-319` misclassifies post-write/flush `Transport` errors as retryable `PreWriteTransport` (respawning and re-executing side-effecting tools), and `mcp/stdio.rs:349-364` allocates `vec![0u8; len]` from an unbounded peer-supplied `Content-Length`.
- **UI concurrency, stale-approval bypass & I/O blocking (newly spotted):** `stop_streaming` clears `self.streaming` immediately while `AgentEvent` lacks `run_id` (same-session Turn A clobbers Turn B); background `Finished` with `new_permanent_rules` calls `bump_policy_generation` unconditionally (cancels an unrelated active session); `resolve_permission` never clears `permission_tx`, and `bash.rs:384-386`/`mcp_call.rs:190-192` use `.is_some_and(...)` so `policy_generation: None` **bypasses** the stale-generation check; `sync_views(cx)` runs sync disk/SQLite/git I/O every 16 ms on the UI thread over unbounded channels.
- **Windows process safety:** `run_with_cancel_relay` (`sandbox.rs:222-244`) deadlocks on panic (no drop guard to set `done = true`), and `PipedProcess` (`host.rs:323-334`, `mcp/stdio.rs:289`) still lacks Job Object + handle-list isolation.
- **Missing Phase 4 plumbing in `GatewayClient`:** `source_kind` is missing on `ProviderTarget`/`GatewayExecutionConfig`/`FreehandTurnConfig`; `GatewayClient` drops `Retry-After` on `GatewayError::Status`; `CancelToken::from(&Arc<AtomicBool>)` will silently fail to wake waiters if callers keep writing raw `AtomicBool::store`; `ManagedBackend` `/v1/health` fails with HTTP 401 under `GatewayClient::probe` (`I-16`).

### Cross-Check Corrections Applied (Tracks A–H & Phase 3 Closure Report)

| Prior Claim | Verified Current Source Truth |
| --- | --- |
| `extensions.rs:170-189` direct transcript writes (Phase 3 report & prompt) | File is `crates/openagent-runtime/src/session/freehand/turn/tool/extensions.rs`. `execute_subagent_wave_batch` starts at line `174`; lease-error block spans **`186-206`**; direct writes are at lines **`202`** (`append_tool_message`) and **`204`** (`atomic_write_json`). |
| `openai_responses/decode.rs` has no `InlineError` emitter (Track D) | **Corrected:** `openai_responses/decode.rs:222-226` **does** emit `InlineError` by calling `parse_responses_error(payload)` (defined in `completion.rs:216`). |
| `bash.rs` / `mcp_call.rs` reject `policy_generation != pinned` (Track C) | **Corrected:** Both `bash.rs:384-386` and `mcp_call.rs:190-192` use `response.policy_generation.is_some_and(\|g\| g != pinned)`. `None` **bypasses** the check! |
| `host.rs:117`, `host.rs:135-139`, `sandbox.rs:226-240` (Phase 3 §10) | Current lines: **`host.rs:122`** (`ProcessError::Io`), **`host.rs:143-146`** (dead `#[cfg(target_os = "windows")]`), **`sandbox.rs:222-244`** (`run_with_cancel_relay`), **`sandbox.rs:262`** (`ProcessError::Io`). |
| `streaming_presentation.rs` is 801 lines (Phase 3 report / `file-size.mjs`) vs 800 (Track F) | **Reconciled:** 800 content lines (`Get-Content` / `read_file`); `file-size.mjs` uses `split(/\r?\n/).length` which counts the trailing newline as line `801`. |
| `batch.rs` line offsets across Tracks A/C/D vs Track E | Verified directly against `turn/tool/batch.rs`: `batch_ids` **87**, `deferred_results` **89**, pre-loop policy write **106-108**, cancel **117-120**, MCP stop arms **378-400**, Bash stop arms **411-436**, wave error **468-479**, flush loop **481-493** (`atomic_write_json` **490**). |
| `r7_q1_preseeded_continuation_json_file_is_preserved` verifies runtime | Narrower than named: `r7_regressions.rs:419` writes a temp file and only calls pure in-memory `ProviderAdapter::compile_checked` (does not execute `freehand`). |

---

## 2. Current Execution Architecture

```text
OpenAgentShell (apps/desktop/src/app/)
  ├─ send_prompt (turn.rs:20) ── unbounded mpsc (turn.rs:345-346) ── std::thread::spawn (turn.rs:403)
  │    └─ 16ms GPUI poll loop (turn.rs:408) -> unbounded drain -> sync_views(cx) (sync I/O on UI thread)
  ├─ providers.rs:451,460 ── blocking discovery::{probe_gateway_health, discover_provider_models}
  └─ providers.rs:172     ── ManagedGatewayClient (dev-only; unbounded response.json() in 2 methods)

run_freehand_turn (session/freehand/turn/mod.rs:21)
  ├─ build_stream_client() UNCONDITIONALLY (turn/mod.rs:96)
  ├─ Dispatch predicate (turn/mod.rs:249-252):
  │    api_kind != OpenAiChatCompletions || !fallback_targets.is_empty()
  │
  ├─ [FALSE] Stack A: turn/stream/{http,sse}.rs
  │    • Blocking reqwest, linear 600ms backoff, no jitter, no Retry-After, no fallback
  │    • Has 4 HTTP 400/422 recoveries (stream_options, reasoning_content, overflow, UNSAFE rollback)
  │    • Unbounded read_line + mpsc; no ToolAliasMap; no mid-flight cancel
  │
  ├─ [TRUE]  Stack B: turn/stream/gateway.rs -> gateway/transport/{stream,events,convert}.rs
  │    • New blocking reqwest::Client per turn (no pooling)
  │    • Uses Phase 3 StreamDecoder + EventAccumulator + ToolAliasMap + Provenance
  │    • Has ONLY stream_options recovery (drops 3/4 HTTP 400/422 recoveries!)
  │    • No error-body timeout; stalled reader thread leak; drops RefusalDelta & response_id
  │
  ├─ Tool Execution: turn/tool/{batch,bash,extensions}.rs + ext_tools/{mcp_call,skill_call}.rs
  │    • Sequential bash / update_plan / load_skill / MCP; parallel subagent wave via thread::scope
  │    • Deferred results in BTreeMap<String, String> dropped on 9 BatchOutcome::Stop branches
  │
  └─ Subagent Path: subagent/{wave,runner,bash,request}.rs
       • Hardcoded POST /chat/completions, stream: false, ignores ctx.parent.gateway completely
       • Blocking reqwest (build_client(45)), 3 attempts, linear backoff, no mid-flight cancel
       • Two-pass batch validation & R-C4/R-C6 guards present; billing run_id & estimated bugs

Isolated (ZERO production callers):
  └─ Stack C: gateway/client/* (#[allow(dead_code)] pub(crate) mod client; at gateway/mod.rs:11)
       • Dedicated "openagent-gateway-rt" current-thread Tokio runtime
       • Pooled async reqwest::Client (redirect::none, retry::never, exact origin, header denylist)
       • Two-stage Semaphore admission (8 concurrent / 32 queued / 30s)
       • Byte-bounded channels (256 slots, 8 MiB/stream, 32 MiB aggregate) + CompositeEventTicket
       • Multi-waiter CancelToken + poll_fn (Cancelled > Shutdown > SinkClosed > Overall)
       • Missing: Retry-After on Status, source_kind on ProviderTarget, ManagedBackend probe auth
```

---

## 3. Main-Agent Call Graph

```text
OpenAgentShell::send_prompt (apps/desktop/src/app/turn.rs:20)
  ├─ resolve_provider_for_model (turn.rs:145)
  ├─ validate_gateway_endpoint (turn.rs:166) [HTTPS enforced for remote SelfHostedGateway]
  ├─ secrets.get_key_for_target (turn.rs:175) [Keychain > SessionMemory > env_fallback_for_target]
  ├─ active_model_cfg (turn.rs:193-199) [BUG: falls back across providers on matching model.id]
  ├─ gateway::router::resolve_route_chain (turn.rs:202) -> fallback_targets (turn.rs:208-257)
  ├─ GatewayExecutionConfig (turn.rs:275-289) [continuation: None, connection_id: provider.id, NO source_kind]
  ├─ Unbounded mpsc::channel() event_tx/rx & perm_tx/rx (turn.rs:345-346)
  ├─ cancel = Arc<AtomicBool> (turn.rs:347) [raw store(true) at app/events.rs:326 & app/mod.rs:117]
  ├─ std::thread::spawn -> run_freehand_turn (turn.rs:403-405) [no JoinHandle, no catch_unwind]
  └─ GPUI cx.spawn 16ms poll loop (turn.rs:408-456) -> apply_agent_event -> sync_views(cx)

run_freehand_turn (crates/openagent-runtime/src/session/freehand/turn/mod.rs:21)
  ├─ resolve_policy -> pinned_generation (turn/mod.rs:42-47)
  ├─ effective_initial_session_usage (turn/mod.rs:48; usage.rs:226) [SQLite billed_usage floor]
  ├─ initial_transcript + persist_run_instruction_bundle -> instruction-bundle.json (turn/mod.rs:64-91)
  ├─ build_stream_client() (turn/mod.rs:96) [wasted on Stack B]
  ├─ build_extension_tool_definitions | freehand_tool_definitions (turn/mod.rs:112-121)
  └─ Loop (turn/mod.rs:179-369):
       ├─ run_lease.heartbeat() + cancel.load(Relaxed) + max_agent_turns + check_host_budget
       ├─ maybe_emergency_compact (turn/mod.rs:204; state.rs:133)
       ├─ AgentEvent::MessageStart (turn/mod.rs:209)
       ├─ prepare_compile_inputs + compile_with_context_cache (turn/mod.rs:226-245; instructions.rs:78-137)
       ├─ Dispatch (turn/mod.rs:249-252):
       │    ├─ Stack B: run_gateway_stream (turn/stream/gateway.rs:8)
       │    │    ├─ try_openai_messages_to_canonical_for_provider(msgs, None) (gateway.rs:17)
       │    │    ├─ emit_harness_notice for ConversionDiagnostic (gateway.rs:22-62)
       │    │    └─ execute_gateway_stream (transport/stream.rs:113) -> build_gateway_client()
       │    │         -> compile() -> apply_auth() -> req.send() -> spawn_line_reader (sync_channel(64))
       │    │         -> BoundedSseDecoder -> StreamDecoder (aliases+provenance) -> EventAccumulator
       │    │         -> non-2xx: read_bounded_error_body (no timeout) -> stream_options only -> decide_after_failure
       │    └─ Stack A: open_openai_stream (http.rs:16) + read_openai_sse_stream (sse.rs:9)
       │         ├─ handle_schema_reject (http.rs:173): stream_options | reasoning_content | overflow | rollback
       │         └─ unbounded read_line -> parse_openai_sse_data (R-C6 guards active)
       ├─ Normalize empty call.id & empty args -> "{}" when raw_arguments.is_none() (turn/mod.rs:293-301)
       ├─ account_turn_usage (turn/mod.rs:304; usage_billing.rs:12) -> SQLite billed_usage
       ├─ post-turn check_host_budget (turn/mod.rs:307)
       ├─ execution_eligibility check BEFORE tool_calls.is_empty() (turn/mod.rs:312-329) [R-C4]
       ├─ if tool_calls.is_empty(): MessageEnd + finish_without_tool_calls (usage_billing.rs:145) [drops reasoning (M-12)]
       ├─ check_turn_guards (turn/mod.rs:345; state.rs:180) [only checked post-stream when tools exist]
       ├─ MessageEnd (turn/mod.rs:349) [single emission, R-I12]
       └─ batch::execute_tool_batch (turn/mod.rs:354; turn/tool/batch.rs:20)
            ├─ write assistant msg + snapshot backup (batch.rs:78-84)
            ├─ pre-loop policy_generation_is_current (batch.rs:94-116)
            ├─ sequential loop: update_plan | queue spawn_subagent | load_skill | mcp__* | bash | unsupported
            ├─ execute_subagent_wave_batch (batch.rs:468; extensions.rs:174)
            └─ flush deferred_results (batch.rs:481-493) [bypassed on all 9 BatchOutcome::Stop arms!]
```

### Workspace-Wide Production Call-Site Migration Inventory

| Caller | Path & Line | Current Stack | Target Phase 4 Interface | Coexistence Strategy |
| --- | --- | --- | --- | --- |
| Main desktop turn launcher | `apps/desktop/src/app/turn.rs:404` | `std::thread::spawn` → `run_freehand_turn`, unbounded `mpsc`, `Arc<AtomicBool>` | Shared `Arc<GatewayClient>` + `CancelToken` + bounded coalescing UI bridge | Keep `FreehandTurnConfig` ergonomic; pass runtime handle from `OpenAgentShell` |
| Main-agent Stack B | `turn/stream/gateway.rs:81` | `gateway::transport::execute_gateway_stream` | `RecoveryCoordinator` driving `GatewayClient::stream` | Coexist behind runtime selector until recovery parity passes; retire in Phase 6 |
| Main-agent Stack A | `turn/mod.rs:96,266,281` | `build_stream_client()` + `turn/stream/{http,sse}.rs` | Unified `RecoveryCoordinator` + `GatewayClient::stream` | Remove `use_gateway_transport` branch post-parity; delete files in Phase 6 |
| Blocking transport compiler | `gateway/transport/stream.rs:139,184` | `ProviderAdapter::compile(...)` | `compile_checked` → `GatewayRequest` | Keep for legacy tests/fallback until Phase 6 |
| Subagent runner | `subagent/runner.rs:63,84,181` | Raw blocking `POST /chat/completions`, `stream: false` | `GatewayClient::complete` (or silent `stream`) via shared runner | Keep subagent orchestration separate; migrate HTTP/decode/billing first |
| Provider health probe | `apps/desktop/src/app/providers.rs:451` | `discovery::probe_gateway_health` (`build_client(10)`) | `GatewayClient::probe` (after `I-16` fix) | Migrate on background worker with `CancelToken` |
| Provider model discovery | `apps/desktop/src/app/providers.rs:460` | `discovery::discover_provider_models` (`build_client(25)`) | `GatewayClient::discover` (with `provider_id`/`name` + tracing span) | Keep `config/agent/mod.rs:36` thin wrapper until Phase 6 |
| Managed backend client | `apps/desktop/src/app/providers.rs:172` | `ManagedGatewayClient` (`gateway/managed.rs:136,184,245`) | Keep isolated dev-only; bound `enroll_device`/`health` reads | Full security hardening deferred to Phase 7 |
| Public SSE helper | `lib.rs:31`, `config/agent/mod.rs:110` | `parse_openai_sse_data` | Replaced by `BoundedSseDecoder` + `StreamDecoder` | Retain until Phase 6 retirement |

---

## 4. Subagent Call Graph & Main-Agent Divergence Matrix

```text
batch.rs:198 -> queue_subagent_call (extensions.rs:89) -> strict parse, default ReadOnly, push wave Vec
batch.rs:468 -> execute_subagent_wave_batch (extensions.rs:174)
  ├─ if Write && !Plan -> ensure_run_lease (extensions.rs:182-187) [direct write bug on Err: lines 202,204]
  ├─ prepare_and_dispatch_attempt("spawn_subagent") (extensions.rs:210)
  ├─ shared_budget = Mutex::new(initial_session_usage.combined_with(&state.run_usage)) (extensions.rs:218)
  └─ execute_subagent_wave (subagent/wave.rs:14)
       ├─ ReadOnly: chunks(MAX_CONCURRENT_SUBAGENTS=4) -> thread::scope -> run_bounded_subagent (wave.rs:40-41)
       ├─ Write (git): chunks(4) -> add_worktree -> thread::scope -> read_git_status_full conflict check (wave.rs:74-235)
       ├─ Write (non-git): strictly serialized loop (wave.rs:240-255)
       └─ Panicked worker: mints new synthetic SubagentId, no SubagentUpdate (wave.rs:260-285)

run_bounded_subagent (subagent/runner.rs:14)
  ├─ build_client(45) -> POST {normalize_api_base}/chat/completions, stream: false (runner.rs:63,84,181)
  ├─ tools = [bash] (read-only description rewrite in request.rs:10-27)
  ├─ fresh 2-msg transcript [system, user] -> child subagents/<id>/transcript.json
  └─ for sub_turn in 0..SUBAGENT_MAX_TURNS (10):
       ├─ cancel, 90s wall, token_ceiling=min(max_session_tokens, 50_000), shared_budget check
       ├─ 0..SUBAGENT_MAX_RETRIES (3) blocking HTTP send (no Retry-After, no jitter, no mid-flight cancel)
       ├─ HTTP-200 inline error check + scrub(api_key) (runner.rs:277) -> parse_subagent_message (request.rs:37)
       ├─ usage: billed_usage row if provider usage (BUG: run_id=session_id if parent.run_id None, attempt=0);
       │         NO row if estimated; child.estimated dropped by RunUsage::add_child_usage
       ├─ R-C4 refusal/finish_reason gate; 1,200-char summary cap (runner.rs:354-385)
       ├─ R-C6 two-pass atomic batch validation (dup IDs & non-string args fail; malformed JSON string skips)
       └─ run_subagent_bash (subagent/bash.rs:28): blocks spawn_subagent, checks policy_gen (tool err only),
            ReadOnly heuristic guard, Ask fails closed, timeout.min(90), NO attempt record, NO char cap
```

### Main-Agent vs Subagent Divergence Matrix (Must Share vs Keep Separate)

| Dimension | Main Agent | Subagent | Phase 4 Action |
| --- | --- | --- | --- |
| Transport / `api_kind` / `source_kind` / `connection_id` | Stack A/B (4 APIs + fallback) | Hardcoded `/chat/completions`, `stream: false`; ignores `parent.gateway` | **Must share** `GatewayClient` + `TargetProvenance` |
| Capabilities / gen params / pricing | Full capability gating & gateway pricing | Ignores all flags, gen params, `reasoning_effort`, gateway pricing | **Must share** |
| Fallback & retry classifier | `router.rs` + Stack A/B split | 3 attempts, linear 600 ms, no `Retry-After`, no fallback | **Must share** classifier via `RecoveryCoordinator` (tighter subagent budget) |
| Cancel during HTTP & waves | SSE slice polling (still blocking socket) | Blocking 45 s HTTP; `wave.rs` ignores cancel between chunks & before `add_worktree` | **Must share** `CancelToken`; fix `wave.rs` |
| Tool surface & recursion guard | `bash`, `update_plan`, `spawn_subagent`, MCP, `load_skill` | Only `bash` (read-only desc); 3-layer recursion block | **Keep separate** (bounded scope) |
| Permission `Ask` & write lease | Prompts UI; lazy `ensure_run_lease` | `Ask` fails closed; inherits parent lease | **Keep separate** (subagents cannot prompt) |
| Policy revocation | Stops batch/run immediately | Returns tool error only; model keeps looping (`runner.rs` never checks) | **Must align** (abort immediately on revoke) |
| Lifecycle hooks | `PreToolUse` / `PostToolUse` / `OnTurnEnd` | **Zero** hooks run | **Decide intentionally** (document or share) |
| Attempt records | Per tool call | Parent records `spawn_subagent`; child `bash` unrecorded | **Keep separate** (document granularity) |
| Context & history | `InstructionBundle`, `AGENTS.md`, memory, editable v2 | Isolated 2-msg transcript; no compaction | **Keep separate** (intentional isolation) |
| Output caps & origin wrap | `max_tool_result_chars`; `ContentOrigin` wrapping | Byte cap only inside `bash` (can blow 50k ceiling); no inner origin wrap; 1,200-char summary | **Must align** inner char cap; consider origin wrap |
| Billing (`run_id`, `estimated`, `attempt`) | Uses `ctx.run_id`, writes `Estimated`, passes `accepted_attempt` | Falls back to `session_id`; skips `Estimated`; hardcodes `attempt: 0`; parent drops `child.estimated` | **Must fix behavioral bugs** (schema = Phase 5) |
| Secret scrubbing | `redact_with_values` with `api_key` | Omits `extensions.secret_snapshot`; `subagent/bash.rs:128` omits `api_key` | **Must share** full redaction helper |
| `shared_budget` updates | Single thread per turn | Updated only on exit (`finish!`), allowing 4× concurrent overspend | **Fix** (update per subagent turn or reserve) |

---

## 5. Tool Execution and Permission Lifecycle

**No dedicated file read/edit/write or search tools exist in `tool/tools/registry.rs`.** Model-driven file and search operations run through `bash`. Inspector UI file edits route through `WorkspaceFs` (`inspector_wiring.rs:152-153` → `shell_exec/mod.rs:257,268`).

| Category | Name | Dispatch (`file:line`) | Permission / Revocation | Lease | Attempt Record | Cancel Support | Sandbox / Job Object |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Terminal / Shell (agent) | `bash` | `batch.rs:386` → `bash.rs:28` → `HostShellExecutor` (`tools.rs:201`) → `ProcessService::run` | `resolve_bash_permission`, `auto_mode_gate`, `PolicyGeneration` (**`None` bypass bug** at `bash.rs:384-386`) | **Only if** `is_likely_mutating_bash_command` (`bash.rs:93-95` — misses `python`/`ruby`!) | Yes (`NonIdempotent`; **fail-open** on DB err at `attempt.rs:41-50`) | Yes (Job Object / SIGTERM+SIGKILL); `decisions.recv()` blocks until Deny | Win host: `run_host_in_job`; `build_policy_request` hardcodes `host_process()` (`policy.rs:180-185`) |
| Inspector Terminal / Automations | *(UI only)* | `shell_exec/mod.rs:59`, `automations.rs:134` | Host `EffectivePolicy` | `TerminalLeaseGuard` | None | `None` passed (`shell_exec/mod.rs:119`) | Win host: `run_host_in_job` |
| MCP (stdio & HTTP) | `mcp__<srv>__<tool>` | `batch.rs:328` → `mcp_call.rs:36` → `McpConnectionPool::call_tool_with_secrets` (`mcp/pool.rs:95`) | `mcp_policy_request` + plugin policy + `PolicyGeneration` (**`None` bypass bug** at `mcp_call.rs:190-192`) | **Always** unless `Plan` (even read-only!) | Yes (`NonIdempotent`; **bug:** stdio write/flush err retried as `PreWriteTransport`!) | **No** (`mcp_call.rs:321-326`) | Stdio uses **`PipedProcess` without Job Object** (`mcp/stdio.rs:289`); unbounded `Content-Length` OOM (`stdio.rs:349-364`) |
| Hooks / Extensions | *(lifecycle)* | `bash.rs:117,162`, `mcp_call.rs:283,336`, `usage_billing.rs:190`, `hooks.rs:26` | `hooks_active_for_trust` (disabled if `Untrusted`) | None | None | **No** (30 s timeout; `hooks.rs:92`) | Win host: `run_host_in_job`; exit status ignored |
| Skills | `load_skill` | `batch.rs:254` → `skill_call.rs:14` → `discovery.rs:105` | `enabled`, `!Disabled`, `skill_usable_for_trust`; **`allowed_tools` unenforced** (`discovery.rs:320`) | None | None | Not checked | `canonicalize` + `starts_with` (not `WorkspaceFs`) |
| Planning | `update_plan` | `batch.rs:180` → `extensions.rs:9` → `execute.rs:58` | Auto-allowed (read-only) | None | Yes (`RetryClass::Safe`) | No (in-memory) | In-process |
| Subagent | `spawn_subagent` | `batch.rs:194,468` → `extensions.rs:89,174` → `wave.rs:14` → `runner.rs:14` | Queued; child `Ask` fails closed | Acquired iff any `Write` & `!Plan` | Parent attempt only | Partial (no HTTP/worktree cancel) | `Write` uses git worktrees (or serializes) |

### Additional Confirmed Tool & Permission Gaps
- **`ToolAliasMap` gaps:** Absent on legacy Stack A SSE (`turn/stream/sse.rs`); `build_extension_tool_definitions` (`registry.rs:150-155`) only hashes *currently connected* MCP servers, ignoring disconnected historical tool names.
- **Non-atomic main `batch.rs` validation:** `batch.rs:138-158` validates `raw_arguments` per-call inside the loop instead of two-pass pre-dispatch (mitigated on gateway path by `ToolExecutionEligibility::Eligible`, unmitigated on malformed batches reaching `batch.rs` directly).
- **Attempt-ledger gaps:** `attempt_records` (`migrations.rs:41-52`) has **no `UNIQUE(run_id, tool_call_id)` constraint**, and `attempt.rs:41-50` logs a warning and **still executes** if SQLite `prepare`/`dispatch` fails (fail-open).
- **`is_safe_auto_bash_command` word-boundary bug (`permissions.rs:189-208`):** `.starts_with("ls")` / `.starts_with("dir")` matches `lsof`, `dirname`, etc.
- **Hardcoded `CapabilitySet::host_process()` (`policy.rs:180-185`):** Even on Windows where `WindowsAppContainer` is admitted, policy resolution never requests mandatory OS sandboxing.
- **Parallelism:** `batch.rs` executes `bash`, `update_plan`, `load_skill`, and MCP calls **strictly sequentially**; only `spawn_subagent` runs in parallel waves (`MAX_CONCURRENT_SUBAGENTS = 4`). MCP enforces `DEFAULT_MAX_IN_FLIGHT = 1` per server (`mcp/mod.rs:22`).

---

## 6. Existing Recovery and Fallback Matrix

| # | Behavior | Stack A (`turn/stream/{http,sse}.rs`) | Stack B (`transport/stream.rs`) | Subagent (`subagent/runner.rs`) | `GatewayClient` (`gateway/client/`) | Key Gap |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | Unsupported `stream_options` | Sticky run flag (`http.rs:195-202`); emits dup `MessageStart`/`MessageEnd` | Per-target uncounted `continue` (`stream.rs:543-551`), Chat only | N/A (`stream: false`) | None (returns `Status`) | Stack B re-sends on every turn; Stack A emits dup message bounds |
| 2 | Unsupported `reasoning_content` | Outbound-only clone strip (`http.rs:22-28,203-212`) | **Missing** | **Missing** | None | `batch.rs:54-56` stops persisting `reasoning_content` on later turns once flag is set! |
| 3 | Context-overflow compaction | Proactive (`turn/state.rs:133`) + reactive 400/422 (`http.rs:213-236`) | Proactive only; **reactive missing** | **Missing** | None | `try_emergency_compact` does not check `cancel` |
| 4 | Invalid post-tool payload | **`revert_from_backup` (`http.rs:237-281`)** | **Missing** | **Missing** | None | **CRITICAL:** Reverts even after non-idempotent tools ran; hides real side effects |
| 5 | Inline errors & `retryable_hint` | `sse.rs:92-99` fails immediately; ignores hint | Pre-delta uses hint via `decide_after_failure`; drops `code`/`kind` (`stream.rs:459-464`) | Fails immediately (`runner.rs:277`) | `GatewayError::Inline` with `retryable_hint` (honored iff `!emitted`); all 4 APIs emit (Responses via `completion.rs:216` called from `decode.rs:223`) | Stack A never retries pre-delta inline errors; Stack B drops `code`/`kind` |
| 6 | Rate-limit (`429`, `Retry-After`) | Ignores `Retry-After`; linear `600ms * attempt`; no jitter | Parses int-sec `Retry-After` (cap `30s`, `router.rs:8,65`); exp `500ms << a.min(4)`; no jitter | Ignores `Retry-After`; linear `600ms * attempt`; no jitter | **Drops `Retry-After` header** before constructing `GatewayError::Status` | 3 formulas, zero jitter, no HTTP-date parsing, `GatewayClient` drops header |
| 7 | Auth (`401`/`403`) & availability (`404`/`410`) | `StopNonRetryable`; no fallback | Skips retry, advances to next fallback (`router.rs:58-59,97-99`) | `StopNonRetryable` | `is_retryable() == false` | `auth_header` wildcard `_ => Bearer` (`config/agent/http.rs:204`) |
| 8 | Retry & fallback budgets | `0..=max_retries` (default `2`, cap `4`) | **Per-target** (`while attempt <= max_retries`); **no global cap** | `0..3` total attempts | Zero retries (`retry::never()`) | 3 targets × 3 retries = 9+ client attempts × Bifrost retries (unbounded multiplication!) |
| 9 | Cancellation hard-stop | 50 ms backoff / 200 ms SSE slices; **blocking I/O stuck** | 50 ms slices; **blocking I/O stuck** | 50 ms slices; **blocking 45 s HTTP stuck** | **Immediate async `poll_fn` abort** (`Cancelled > Shutdown > SinkClosed > Overall`) | Mid-batch cancel in `batch.rs:117-120` drops `deferred_results` |
| 10 | Partial-output preservation | `fail_run` discards `content`, `reasoning`, `turn_usage` (except EOF w/o tools bills usage) | Cancel returns `empty_stream_result`; error discards `EventAccumulator` | None on error | Returns `Result<GatewayOutcome, GatewayError>` — error/cancel drops `outcome` | Zero stacks persist partial text/reasoning/opaque/usage on error/cancel/EOF |

*Additional confirmed facts:* All 4 HTTP builders set `.redirect(Policy::none())` and `.retry(retry::never())`. `storage/recovery/` (`RecoveryEngine`) and `storage/attempt/` (`allows_automatic_retry`, `begin_retry`) are **unwired** from LLM turn recovery. `ProviderFallbackTarget` (`transport/mod.rs:26-33`) lacks `connection_id`, so `transport/stream.rs:167-170` synthesizes `provider_id` as `connection_id` and `stream.rs:159-161` omits `connection_id` from the `continuation` filter.

---

## 7. Transcript Persistence and Repair Analysis

### Verified Transcript Write Sites

| Site (`file:line`) | Caller | Durability / Error Handling | Bypasses `deferred_results`? |
| --- | --- | --- | --- |
| `transcript/init.rs:48,69,117,164` | Init / v1→v2 backup / resume | `atomic_write_json` / `atomic_write_bytes` (`?` / notice) | N/A |
| `transcript/io.rs:42` | `backup_corrupt_transcript` | **`std::fs::copy` (non-atomic)** | N/A |
| `transcript/io.rs:165` | `revert_from_backup` | `atomic_write_bytes` (propagated) | N/A |
| `compaction.rs:161-162` | `try_emergency_compact` | `atomic_write_json` (`?`) | N/A |
| `turn/usage_billing.rs:185` | `finish_without_tool_calls` | `atomic_write_json` (`fail_run`); **drops `reasoning` (`M-12`)** | N/A |
| `turn/tool/batch.rs:78,82` | Assistant msg + `.bak` snapshot | `atomic_write_json` / `bytes` (`emit_batch_failure`) | N/A |
| `turn/tool/batch.rs:106-108` | Pre-loop policy revoked | `atomic_write_json`; **`let _ =` swallowed** | Yes (empty before loop) |
| `turn/tool/batch.rs:383-384,395-396,416-417,428-429` | MCP/Bash `PolicyRevoked` & `LeaseConflict` | `atomic_write_json`; **`let _ =` swallowed** | **YES — drops prior results** |
| `turn/tool/batch.rs:490` | End-of-batch canonical flush | `atomic_write_json` (`emit_batch_failure`) | No |
| `turn/tool/extensions.rs:202,204` | Subagent wave `ensure_run_lease` error | `atomic_write_json`; **`let _ =` swallowed** | **YES — drops prior results** |
| `turn/stream/http.rs:259` | Post-tool HTTP 400/422 rollback | `atomic_write_json` (unsafe after side effects) | N/A |
| `subagent/runner.rs:105,380,469,478,536` | Child `subagents/<id>/transcript.json` | `atomic_write_json`; **`let _ =` swallowed** | N/A |

*(Also: `atomic_write_file` at `storage/store/files.rs:66-100` does `create_new` → `write_all` → `sync_all` → `rename`, without parent-directory fsync. `bash.rs:221-226` repairs tampered `system` messages only in memory until end-of-batch flush.)*

### Root-Cause Verification of All 8 Mandatory Phase 4 Defects

1. **`batch.rs` `deferred_results` loss on `BatchOutcome::Stop` (Critical):** All 9 early-exit arms bypass the flush loop at `batch.rs:481-493`: cancel (`117-120`), MCP `Cancelled`/`PolicyRevoked`/`LeaseConflict` (`378-381`, `382-392`, `394-400`), Bash `Cancelled`/`PolicyRevoked`/`LeaseConflict`/`Fatal` (`411-414`, `415-425`, `427-432`, `433-436`), and subagent wave error (`468-479`). *(By contrast, `guard_stop` breaks reach `481-493`, though line `484` mislabels guard-skipped calls as `INTERRUPTED_TOOL_RESULT`.)*
2. **Completed/denied results replaced with `INTERRUPTED_TOOL_RESULT` (Critical):** Because Defect 1 leaves `assistant.tool_calls` unanswered on disk, next-turn `initial_transcript` → `resume_loaded_transcript` → `repair_dangling_tool_calls` (`repair.rs:10-65`) inserts `INTERRUPTED_TOOL_RESULT` (`freehand/mod.rs:108`) for completed/denied tools, erasing evidence of real side effects and denials.
3. **Duplicate `call.id` collisions in `deferred_results` (Important):** `batch_ids` (`batch.rs:87`) is a `Vec<String>`, while `deferred_results` (`batch.rs:89`) is a `BTreeMap<String, String>`. Duplicates overwrite the first result and emit `INTERRUPTED_TOOL_RESULT` for the second. All 4 streaming decoders and legacy `sse.rs:228` reject duplicate explicit IDs, **but** `EventAccumulator::finalize` (`gateway/accumulate.rs:467`) synthesizes `format!("call_{idx}")` without checking explicit-ID collisions, and `batch.rs` has no entry uniqueness check.
4. **`PolicyRevoked` & `LeaseConflict` direct writes (Critical):** `batch.rs:383-384,395-396,416-417,428-429` write only the failing `call.id`, swallow I/O errors, drop prior `deferred_results`, and scramble tool-result ordering relative to `assistant.tool_calls`.
5. **`turn/tool/extensions.rs:186-206` direct writes (Critical):** On `ensure_run_lease` failure, lines `202,204` write only `subagent_invocations` directly (ignoring its own `&mut deferred_results` parameter!) and return `Err`, causing `batch.rs:477-478` to drop all earlier completed tools.
6. **`M-12` `accum.reasoning` dropped in `finish_without_tool_calls` (Important):** `turn/usage_billing.rs:157-189` and `turn/mod.rs:334-341` do not pass or persist `accum.reasoning` / `reasoning_content_stripped` (unlike `batch.rs:55-63`). 100% loss on legacy SSE final text turns, and loss on gateway path if `output_blocks` fails deserialization.
7. **`M-14` `OmittedBlock` collapse & `repair.rs` session-wipe bug (Critical/Important):** `turn/stream/gateway.rs:124-137` collapses `Vec<OmittedBlock>` to a count-only notice. Worse, `repair.rs:19-26` unconditionally pushes orphan and duplicate `role: "tool"` messages, causing `validate_transcript` (`validate.rs:121-125`) to fail with `"unexpected tool_call_id"` and **reset the entire session transcript** (`init.rs:50-53`). `repair.rs` also doesn't check duplicate `assistant.tool_calls[].id`, and `append_tool_message` (`init.rs:169-182`) drops `toolName` and `is_error`.
8. **`I-17a` split persistence vs interleaved `canonical_blocks` (Important):** Transcripts persist both flat OpenAI fields and crate-internal `output_blocks: Vec<OutputBlock>` (`gateway/accumulate.rs:41-59`, serde `camelCase` tagged differently from protocol `ContentBlock` `snake_case`). `convert.rs:212` drops `OutputBlock::Refusal`; fallback (`convert.rs:220-269`) reconstructs a fixed order (`opaque` → `reasoning` → `content` → `tool_calls`), destroying true interleaving.

### Crash Recovery & Historical Compatibility Notes
- `apps/desktop/src/app/startup.rs:33-38` intentionally skips `RecoveryEngine::recover_on_startup` (workspace-file scoped, not `transcript.json`). `check_session_transcript_on_startup` (`startup.rs:69-145`) validates read-only without mutating files. `LocalStore::reconcile_on_startup` marks interrupted sessions/subagents without touching `transcript.json`.
- `continuation.json` is never written by `run_gateway_stream` and existing files remain untouched.
- v1 bare arrays back up to `transcript.json.v1.bak` (`init.rs:65-75`) before `migrate_transcript_v1`.

### Native Multimodal `ToolResultBlock` Design Investigation (`R4`)
- **Current state:** `ToolResultBlock.content` (`openagent-protocol/src/messages/blocks.rs:412-436`) is `String` only. `convert.rs:16,469-592` enforces D2 (`256 KiB` JSON cap, depth `64`, redacts base64 image payloads with `UnsupportedMultimodalToolResult`, errors rather than truncates oversized JSON). All 4 adapters emit plain string content/output.
- **External wire shapes (verify against official vendor docs before implementation):** Anthropic `tool_result.content` accepts text/image arrays; OpenAI Responses `function_call_output.output` accepts `input_text`/`input_image` arrays (version/model dependent); Gemini `functionResponse.parts` (newer APIs) accepts `inlineData`; OpenAI Chat Completions `role: "tool"` historically rejects inline image parts (requires diagnostic downgrade, never silent synthetic `user` reordering).
- **Recommended option:** **Option A** — additive `#[serde(untagged)] enum ToolResultContent { Text(String), Blocks(Vec<ToolResultPart>) }` on `ToolResultBlock::content` (`ToolResultPart::{Text, Image}`). Preserves exact JSON compatibility with legacy `content: String` transcripts and preserves interleaving order (unlike separate `attachments: Vec`). Internal monorepo callers update cleanly via `as_text()`.
- **Mandatory bounds & security:** Explicit caps on attachment count, decoded bytes/image, total multimodal bytes/turn; MIME allowlist (reject `image/svg+xml`); zero URL SSRF auto-fetching; D2 no-truncation rule intact; explicit `supports_multimodal_tool_result` capability gate (default `false`) with diagnostic notice on downgrade; never regex-redact base64 blobs, always scrub base64 from telemetry/crash reports.

---

## 8. GPUI Event-Delivery Architecture

### Channel & Thread Inventory

| Channel / Thread | Location | Bounded? | Backpressure / Defect |
| --- | --- | --- | --- |
| Turn events (`event_tx/rx`) | `apps/desktop/src/app/turn.rs:345` | **Unbounded `mpsc`** | Fast producer / slow UI spikes memory unboundedly; drained with no cap at `turn.rs:413-423` |
| Permission replies (`perm_tx/rx`) | `apps/desktop/src/app/turn.rs:346` | **Unbounded `mpsc`** | `resolve_permission` (`events.rs:344-356`) never clears `permission_tx`, enabling stale `policy_generation: None` bypass |
| Legacy SSE lines | `turn/stream/sse.rs:36` | **Unbounded `mpsc`** | Uncapped `read_line`; detached reader thread |
| Blocking gateway SSE lines | `gateway/transport/events.rs:32` | Bounded `sync_channel(64)` | 1 MiB line cap; stalled socket leaks reader thread |
| `GatewayClient` events | `gateway/client/mod.rs:47,250` | **Bounded (256 + 8/32 MiB)** | Async `reserve().await` + `CompositeEventTicket`; `drop(event_tx)` strictly before `terminal_tx.send` |
| `GatewayClient` terminal | `gateway/client/mod.rs:49,251` | Bounded `oneshot` (1) | Exactly-once send; `map_lost_terminal()` on runtime drop |
| `GatewayRuntime` control | `gateway/client/runtime.rs:58-59` | Bounded (1 each) | 3-state machine (`RUNNING -> SHUTTING_DOWN -> STOPPED`) with self-join guard |

### Confirmed Desktop Concurrency, Stale-Event & Shutdown Defects
1. **Same-session Turn A clobbers Turn B (`app/events.rs:271-283,325-341`):** `stop_streaming` sets `self.streaming = false` without waiting for Worker A to exit, and `AgentEvent` has no `run_id`. Worker A's late `Finished` clears Turn B's `streaming`, `cancel_flag`, `permission_tx`, `pending_permission_generation`, and approval card.
2. **Cross-session cancel via `new_permanent_rules` (`app/events.rs:298-300`):** `if added_rules { self.bump_policy_generation(cx); }` executes **without checking `is_active`**, cancelling an active turn in a different session!
3. **Sync I/O & full-app clones on UI thread (`app/sync.rs:72-75,115-129,208-369`, `events.rs:150,164-175`):** Every 16 ms tick with ≥1 event clones the entire store/messages/settings/models/providers, reads `AGENTS.md` and `transcript.json` synchronously, locks `Mutex<SqliteStore>`, runs `read_git_status_full` (`WorkspaceMutated`), and writes `store.json` synchronously.
4. **Worker panic leaves stuck UI state (`app/turn.rs:403-405,432-442`):** No `JoinHandle` or `catch_unwind`; panic leaves `execution_state` active, tools stuck `Running`/`PendingApproval`, no error message, and background turns never finalize.
5. **Refusal deltas dropped (`turn/stream/gateway.rs:88-112`, `config/agent/mod.rs:48-107`):** `AgentEvent` has no refusal variant.
6. **Non-active `PermissionNeeded` silently dropped (`events.rs:155-163`):** Any future concurrent background turn hangs forever in `decisions.recv()`.
7. **Unbounded shutdown (`app/mod.rs:115-128`, `lib.rs`):** No quit hook; `Drop` does not join turn/hook threads or cancel automations (`automations.rs:191` passes `None`).
8. **Minor:** `Escape` only closes palette (`lib.rs:48`); `HookExecuted` bleeds into global `self.recent_hooks` (`events.rs:53-57`); `ApprovalCardState` expiration is always `None` (`chat_view/api.rs:111`); `streaming_presentation.rs` classifies interrupted vs failed via error substrings (`:118-137`); `delete_session` continues pumping remaining events from deleted worker.

---

## 9. `GatewayClient` Integration Gap Analysis

| Component | Current State | Missing for Production | Phase 4 Change vs Phase 6 |
| --- | --- | --- | --- |
| Visibility & exports | `#[allow(dead_code)] pub(crate) mod client;` (`gateway/mod.rs:11`) | `apps/desktop` cannot hold/shutdown `GatewayRuntime` | **Ph4:** Expose minimal public handle; remove `#[allow(dead_code)]` on `mod client` |
| `ProviderTarget` / `GatewayExecutionConfig` | Lack `source_kind`; `transport/stream.rs:172-182` omits `max_output_tokens` | Required for endpoint/HTTPS validation & Anthropic headroom | **Ph4:** Thread `source_kind` per target (primary + fallbacks) & `max_output_tokens` |
| `CancelToken` vs `Arc<AtomicBool>` | Callers write raw `AtomicBool::store(true)` | Raw store does **not** wake `CancelToken` waiters (`cancel.rs:36-50`) | **Ph4:** Single `CancelToken` per turn/op; all cancels call `.cancel()` |
| `Retry-After` on `GatewayError::Status` | **Dropped** in `gateway/client/` | Required for unified `429` recovery | **Ph4:** Parse int-sec & HTTP-date `Retry-After`, attach to `GatewayError::Status` |
| `DiscoveryRequest` / `run_discover` | Hardcodes `ProviderId("discovered")`; drops `provider_discovery` span; `8 MiB` vs `4 MiB` cap | Loses provider identity/tracing | **Ph4:** Pass/map `provider_id` & `provider_name`, restore tracing span, align cap |
| `streaming == false` gate | `stream()` rejects pre-admission (`client/mod.rs:312-316`) | No automatic fallback to `complete()` | **Ph4:** Caller explicitly chooses `complete()` or skips to streaming fallback |
| `CompletionResult` | Duplicates `execution_eligibility` (`client/mod.rs:360,383`) | Minor single-source-of-truth drift risk | **Ph4:** Deduplicate or keep synced |
| `discovery.rs:321-334` | `supported_parameters` presence overwrites 7 capability flags (incl. `reasoning`) to `false` | Drops reasoning on custom/proxy catalogs | **Ph4:** Fix conservative merge heuristic |
| `I-16` `ManagedBackend` `/health` | `backend/server.mjs:443` `/healthz` unauth vs `:465-471` `/v1/health` requires Bearer; `discovery.rs:73-77` sends auth; `GatewayClient::probe` sends `Credential::None` | **Deterministic HTTP 401** when migrating `probe` | **Ph4:** Attach auth strictly for `ManagedBackend` (parity with `discovery.rs`) or hit `/healthz` |
| `managed.rs:167,264` | `enroll_device` & `health` call unbounded `response.json()` | Memory DoS vs `sync_catalog`'s `read_bounded_managed_bytes` | **Ph4:** Reuse `read_bounded_managed_bytes` (`64 KiB` cap) |
| `config/agent/http.rs:204` | `AuthHeaderMode::Bearer \| _ => ...` wildcard on `#[non_exhaustive]` | Future auth mode silently downgrades to `Authorization: Bearer` | **Ph4:** Match `Bearer` explicitly; fail closed on unknown variant |
| Legacy blocking transport | `read_bounded_error_body` (`transport/stream.rs:25-40`) has no timeout; `spawn_line_reader` (`transport/events.rs:26-71`) leaks stalled threads | Still active on Stack B | **Ph4:** Bypass via `GatewayClient`; **Ph6:** Delete files |
| Other `gateway/` `allow(dead_code)` | 5 remaining: `limits.rs:33` (`DecodeError::Inline`), `alias.rs:174`, `anthropic.rs:492`, `openai_chat.rs:342`, `openai_responses.rs:321` | `compile_request` shims & test helper | **Ph6:** Retire legacy shims (`limits.rs:33` when wired/removed) |

*Confirmed non-deadlock fact:* Neither `run_freehand_turn` nor `run_bounded_subagent` holds an LLM admission permit across tool execution or subagent waves (`runner/mod.rs:288,463` drop `_permit` when each HTTP call completes). Two concurrent turns × 4 subagents can saturate `max_concurrent_requests = 8` (queueing/overload up to 30 s), **not** deadlock.

---

## 10. Windows Process Execution Analysis

### Verified Phase 3 Job Object Path (`openagent-sandbox-windows`)
- `handles.rs:223,230-275`: `AttrList::new_handle_list([HANDLE; 3])` uses `PROC_THREAD_ATTRIBUTE_HANDLE_LIST` to prevent cross-thread pipe write-end leakage.
- `process.rs:484-572`: `run_host_in_job` spawns with `EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT`, assigns the suspended child to `JobObject::new_kill_on_close()`, resumes afterward, and terminates the tree atomically in the kernel.

### Confirmed Defects & Remaining Limitations
1. **Panic deadlock in `run_with_cancel_relay` (`process_service/sandbox.rs:222-244`) — Important:** No RAII drop guard sets `done = true` if `run(...)` panics inside `thread::scope`, deadlocking `relay.join()` forever during unwind.
2. **`PipedProcess` lacks Windows Job Object & handle-list isolation (`host.rs:323-334`, `process_service/mod.rs:260-277`, `mcp/stdio.rs:289`) — Important:** Only production caller is stdio MCP. Still uses `std::process::Command::spawn()` + best-effort `taskkill /PID <pid> /T /F`, exposing MCP server shutdown/drop to the exact Phase 3 `taskkill` exit-128/255 orphan defect.
3. **Error classification flattened (`host.rs:122`, `sandbox.rs:262`) — Minor:** Maps all `openagent_sandbox_windows` errors to `ProcessError::Io` rather than preserving `ProcessError::Spawn`.
4. **Missing NUL check on `cmd.cwd` (`openagent-sandbox-windows/src/process.rs:492`) — Minor:** `to_wide` silently truncates embedded `\0` (unlike `program`/`args`).
5. **Dead `#[cfg(target_os = "windows")]` block (`host.rs:143-146`) — Minor:** Inside `#[cfg(not(target_os = "windows"))]`.
6. **Unconditional `job.terminate(1)` after normal exit (`process.rs:558`) — Informational:** Prevents lingering pipe-holding grandchildren; differs slightly from `run_scoped` (`process.rs:417-419`).

---

## 11. Security and Concurrency Assessment

**Preserved invariants (confirmed):** `redirect::Policy::none()`, `retry::never()`, exact `origin()` match, credential/framing header denylists, `set_sensitive(true)`, scrub-before-truncate in `GatewayClient`, loopback-only `BIFROST_VIRTUAL_KEY` (`config/secrets/env.rs:46-51`), `guard_compacted_transcript` rejecting smuggled system roles, 3-layer subagent recursion guard, `unsafe_code = "forbid"` outside `openagent-sandbox-windows`, and empty feature-IO/typography/motion grandfather lists.

**Active security & concurrency gaps requiring Phase 4 action:**
1. **Stale approval bypass (`bash.rs:384-386`, `mcp_call.rs:190-192`, `events.rs:344-356`):** `policy_generation: None` bypasses `.is_some_and(...)` checks, and `resolve_permission` never drops `permission_tx`.
2. **Stdio MCP unbounded `Content-Length` OOM (`mcp/stdio.rs:349-364`)** and **unbounded `resp.text()` in `mcp/http.rs:108`**.
3. **Stdio MCP retry of post-write/flush errors (`mcp/stdio.rs:150-156,299-319`, `mcp/pool.rs:241-249`)** can re-execute side-effecting `tools/call`.
4. **`AuthHeaderMode::Bearer | _` wildcard (`config/agent/http.rs:204`)** risks secret leakage in wrong header on future enum additions.
5. **Unbounded `managed.rs:167,264` `response.json()`** and **unbounded `app/turn.rs:345-346` / `sse.rs:36` channels**.
6. **Heuristic sandbox/lease gaps:** `policy.rs:180-185` hardcodes `CapabilitySet::host_process()`, `bash.rs:93-95` gates write leases on `is_likely_mutating_bash_command` (misses `python`/`ruby`), `permissions.rs:189-208` lacks word boundaries for `ls`/`dir`, and `skill.allowed_tools` is unenforced (`discovery.rs:320`).
7. **Secret scrubbing gaps:** `turn/stream/http.rs:151` logs raw error pre-scrub; `subagent/runner.rs:186` omits `extensions.secret_snapshot`; `subagent/bash.rs:128` omits `api_key` and `secret_snapshot`.
8. **Upstream side-effect honesty:** OpenAgent cannot claim upstream request deduplication or exactly-once external side effects; pre-output retries and `OutcomeUnknown` tool timeouts can still incur upstream cost or external mutation.

---

## 12. Consolidated Findings (Critical / Important / Minor / Informational)

*(Evidence tag: **[C]** = Confirmed source evidence; **[A]** = Assumption/unverified external behavior.)*

### Critical (11)
1. **[C] `batch.rs` `deferred_results` lost on all 9 `BatchOutcome::Stop` arms** (`turn/tool/batch.rs:117-120,378-400,411-436,468-479`). Completed/denied results become `INTERRUPTED_TOOL_RESULT` on next turn.
2. **[C] Direct transcript writes bypass `deferred_results` and swallow errors** (`batch.rs:106-108,383-384,395-396,416-417,428-429`; `turn/tool/extensions.rs:202,204`). Scrambles ordering and drops prior results.
3. **[C] Unsafe post-tool HTTP 400/422 rollback** (`turn/stream/http.rs:237-281`, `batch.rs:82-86`). `revert_from_backup` destroys executed non-idempotent tool outputs without checking `AttemptRecord`.
4. **[C] Stdio MCP `write_message` failure retried as `PreWriteTransport`** (`mcp/stdio.rs:150-156,299-319`, `mcp/pool.rs:241-249`). Re-executes potentially side-effecting `tools/call`.
5. **[C] Stdio MCP unbounded `Content-Length` allocation** (`mcp/stdio.rs:349-364`) + unbounded `mcp/http.rs:108` `resp.text()`.
6. **[C] `GatewayClient` has zero production callers** (`gateway/mod.rs:11`, `turn/stream/gateway.rs:81`). All 125 async client tests validate an unintegrated layer.
7. **[C] Stack B silently drops 3 of 4 HTTP 400/422 recovery paths** (`turn/mod.rs:249-252`, `transport/stream.rs:543-551`).
8. **[C] Subagent completely bypasses `ctx.parent.gateway`** (`subagent/runner.rs:84,181,315`), breaking non-OpenAI-Chat providers and ignoring capabilities/pricing/fallbacks.
9. **[C] Same-session Turn A clobbers Turn B & cross-session `bump_policy_generation`** (`app/events.rs:271-283,298-300,325-341`). Missing `run_id` fencing and missing `is_active` guard.
10. **[C] Unbounded UI channels + sync disk/SQLite/git I/O every 16 ms on UI thread** (`app/turn.rs:345-346,413-423`, `app/sync.rs:72-75,115-129,208-369`, `app/events.rs:164-175`).
11. **[C] No global `max_total_attempts` across fallback chain** (`transport/stream.rs:202`, `turn/mod.rs:147`) — **[A]** multiplies further with Bifrost server-side retries/fallbacks.

### Important (21)
1. **[C]** `CancelToken` / raw `AtomicBool::store` wakeup trap (`client/cancel.rs:36-50`, `app/events.rs:326`, `app/mod.rs:117`).
2. **[C]** Stale approval `policy_generation: None` bypass + uncleared `permission_tx` (`bash.rs:384-386`, `mcp_call.rs:190-192`, `app/events.rs:344-356`).
3. **[C]** `repair.rs:19-26` + `validate.rs:121-125` lets orphan/duplicate `tool` messages trigger full session wipe (`init.rs:50-53`).
4. **[C]** Partial output, reasoning, opaque blocks & usage discarded on cancel/error/EOF across all stacks (`transport/stream.rs:437-470`, `turn/mod.rs:288-291`).
5. **[C]** `ProviderTarget` / `GatewayExecutionConfig` lack `source_kind`; `ProviderFallbackTarget` synthesizes `provider_id` as `connection_id` and omits `connection_id` from `continuation` filter (`transport/stream.rs:159-171`).
6. **[C]** `GatewayClient` drops `Retry-After` before constructing `GatewayError::Status`.
7. **[C]** `run_with_cancel_relay` panic deadlock (`process_service/sandbox.rs:222-244`).
8. **[C]** `PipedProcess` lacks Windows Job Object & handle-list isolation (`host.rs:323-334`, `mcp/stdio.rs:289`).
9. **[C]** `M-12`: `finish_without_tool_calls` drops `accum.reasoning` (`turn/usage_billing.rs:157-189`).
10. **[C]** `I-17a`: split persistence with crate-internal `OutputBlock`; `convert.rs:212` drops `Refusal` (`batch.rs:49-74`).
11. **[C]** `M-14`: `OmittedBlock` diagnostics collapsed to count (`turn/stream/gateway.rs:124-137`).
12. **[C]** `I-16`: `ManagedBackend` `/v1/health` auth mismatch causes deterministic 401 under `GatewayClient::probe`.
13. **[C]** Unbounded `response.json()` in `gateway/managed.rs:167,264`.
14. **[C]** `AuthHeaderMode::Bearer | _` wildcard on `#[non_exhaustive]` (`config/agent/http.rs:204`).
15. **[C]** Blocking error-body read timeout missing (`transport/stream.rs:25-40`) & stalled reader thread leak (`transport/events.rs:26-71`).
16. **[C]** Subagent billing bugs: `run_id` falls back to `session_id` (`runner.rs:320`), `Estimated` rows skipped (`runner.rs:307,347-349`), `attempt: 0` hardcoded (`runner.rs:331`), `RunUsage::add_child_usage` drops `child.estimated` (`models/usage.rs:68-82`).
17. **[C]** Subagent `shared_budget` race (updated only in `finish!`), `wave.rs` ignores cancel between chunks/before `add_worktree`, panic mints new `SubagentId`, policy revocation doesn't abort loop, missing inner bash char cap, uninterruptible 45 s HTTP.
18. **[C]** In-flight MCP calls, hooks, and subagent HTTP ignore `cancel`; `batch.rs` lacks `call.id` dedup & `attempt_records` lacks `UNIQUE(run_id, tool_call_id)` and is fail-open (`attempt.rs:41-50`).
19. **[C]** `batch.rs:54-56` suppresses persisting `reasoning_content` on future turns after `state.reasoning_content_stripped` flips.
20. **[C]** `DecoderLimits` has **0/11** fields with paired exact+over-limit boundary fixtures (6/11 have zero overrides).
21. **[C]** `policy.rs:180-185` hardcodes `CapabilitySet::host_process()`; `bash.rs:93-95` gates write leases on incomplete mutating-bash heuristic.

### Minor (16)
1. **[C]** `host.rs:122` / `sandbox.rs:262` flatten spawn errors to `ProcessError::Io`.
2. **[C]** `openagent-sandbox-windows/src/process.rs:492` lacks NUL check on `cmd.cwd`.
3. **[C]** Dead `#[cfg(target_os = "windows")]` block at `host.rs:143-146`.
4. **[C]** `append_tool_message` (`transcript/init.rs:169-182`) drops `toolName` and `is_error`.
5. **[C]** `backup_corrupt_transcript` (`transcript/io.rs:42`) uses non-atomic `std::fs::copy`; `atomic_write_file` omits parent-dir fsync.
6. **[C]** `guard_stop` mislabels guard-skipped calls as `INTERRUPTED_TOOL_RESULT` (`batch.rs:484`).
7. **[C]** `bash.rs:221-226` repairs untrusted system messages only in memory.
8. **[C]** `turn/stream/gateway.rs:88-112` drops `RefusalDelta` and spams `StateChange` per delta; ignores `res.response_id`.
9. **[C]** `app/turn.rs:193-199` `active_model_cfg` falls back across providers on matching `model.id`.
10. **[C]** `app/turn.rs:265-271` conflates `stream_reasoning` UI flag with wire `reasoning_effort`.
11. **[C]** `discovery.rs:321-334` `supported_parameters` overwrites 7 capability flags (incl. `reasoning`) to `false`; `DiscoveryRequest` drops `provider_id`/`name` & tracing span.
12. **[C]** `permissions.rs:189-208` `ls`/`dir` missing word boundary; `skill.allowed_tools` unenforced (`discovery.rs:320`); `mcp/http.rs:129-148` falls back to `last_obj`.
13. **[C]** `turn/stream/http.rs:151` logs raw error pre-scrub; `subagent/bash.rs:128` omits `api_key` scrub.
14. **[C]** `turn/mod.rs:96` wastes `build_stream_client()` on Stack B; `turn_timeout_secs` not enforced during streaming.
15. **[C]** `streaming_presentation.rs` is 800 content lines / 801 in `file-size.mjs` (sole guardrail warning) and classifies interruption by substring; `arch-check.mjs` skips dev-deps.
16. **[C]** `historical_pre_phase3_messages.json` lacks an `OpaqueBlock`; `r7_q1_preseeded_continuation_json_file_is_preserved` is compile-only; `transcript_and_subagents.rs:203-233` omits `finish_reason` in mock.

### Informational (6)
1. **[C]** Zero `unsafe` outside `openagent-sandbox-windows`; zero `TODO`/`FIXME`/`HACK` across `gateway/`, `freehand/`, `storage/`.
2. **[C]** All 6 `allow(dead_code)` annotations in `gateway/` mapped (`mod.rs:11`, `limits.rs:33`, `alias.rs:174`, `anthropic.rs:492`, `openai_chat.rs:342`, `openai_responses.rs:321`).
3. **[C]** No parent↔subagent LLM admission-permit deadlock (permits drop per HTTP call).
4. **[C]** `run_freehand_turn` checks `execution_eligibility` before `tool_calls.is_empty()`, emits single `MessageEnd`, and keeps `continuation.json` untouched.
5. **[C]** `subagent/runner.rs` preserves R-C4/R-C6 guards and 3-layer recursion prevention.
6. **[A]** Exact vendor-native multimodal `tool_result` wire formats and live Bifrost server retry/fallback multipliers must be verified against official vendor docs / pinned Bifrost config prior to implementation.

---

## 13. Exact File Paths, Line Numbers, and Symbols

All primary file paths, line ranges, and symbols are cited inline across §§1–12. Key anchor files inspected by Tracks A–H:
- Desktop: `apps/desktop/src/app/{mod,bootstrap,turn,events,sessions,providers,sync,startup,automations,checkpoints,chat_wiring,inspector_wiring,catalog,workspace,render}.rs`, `apps/desktop/src/lib.rs`, `features/chat/src/chat_view/{mod,api,streaming_presentation,composer_bar,overlays}.rs`
- Freehand: `crates/openagent-runtime/src/session/freehand/{mod,config,instructions,policy,lease,attempt,usage,args,compaction,tools}.rs`, `turn/{mod,state,usage_billing}.rs`, `turn/stream/{gateway,http,sse}.rs`, `turn/tool/{batch,bash,extensions}.rs`, `ext_tools/{mcp_call,skill_call}.rs`, `transcript/{init,io,repair,validate}.rs`, `subagent/{mod,request,runner,wave,bash}.rs`
- Gateway: `crates/openagent-runtime/src/gateway/{mod,router,decoder,accumulate,discovery,managed,sse,alias,url,limits}.rs`, `client/{mod,runtime,request,error,cancel,limits,admission,http,decode}.rs`, `client/runner/{mod,emit}.rs`, `transport/{mod,stream,events,convert}.rs`, `{anthropic,gemini,openai_chat,openai_responses}/decode.rs`, `openai_responses/completion.rs`
- Tool / MCP / Process / Storage / Protocol: `tool/tools/{registry,execute,permissions,readonly_guard}.rs`, `mcp/{mod,stdio,http,pool}.rs`, `process/process_service/{mod,host,sandbox}.rs`, `crates/openagent-sandbox-windows/src/{lib,handles,process}.rs`, `config/agent/{mod,http,hooks}.rs`, `config/secrets/{store,env}.rs`, `config/skills/discovery.rs`, `storage/db/{migrations,billing,attempts}.rs`, `storage/{attempt,recovery,store}/*`, `crates/openagent-protocol/src/messages/{blocks,opaque,conversation,compatibility,continuation}.rs`, `backend/server.mjs`

---

## 14. Reproduction Evidence Available

- **Verified by Track H (live read-only run):** `node scripts/guardrails/run.mjs` exited `0` (all 7 passed; sole warning: `streaming_presentation.rs` 801 lines > 800).
- **Verified by Phase 3 closure report (baseline green before Phase 4):** `cargo test -j 1 --workspace` (`823 passed; 0 failed; 1 ignored` × 3 parallel + 1 serialized), Clippy `-D warnings`, `cargo fmt --check`, `cua-driver` desktop smoke test, and `run_host_in_job` RED/GREEN (`46.5s+` orphan hang → `4.66s` clean kill).
- **Not yet reproduced (read-only investigation):** `cargo doc` (writes `target/doc`), new Phase 4 defect repro tests (e.g., `batch.rs` `deferred_results` drop, `bash.rs` `policy_generation: None`, `mcp/stdio.rs` post-write retry, `run_with_cancel_relay` panic deadlock). Exact source paths proving each defect are cited above; every fix must start with a RED test in Phase 4.

---

## 15. Recommended Architecture Alternatives

| Decision | Recommended Default | Alternative Considered | Trade-off |
| --- | --- | --- | --- |
| Agent loop shape (Q2) | **Shared execution services** (`GatewayClient` + `RecoveryCoordinator` + `ToolExecutionPipeline` + `TurnPersistence`) driven by **separate main-agent & subagent orchestrators** | Single monolithic `AgentExecutionEngine` with mode flags | Monolith risks accidentally leaking `spawn_subagent`, MCP, interactive approvals, compaction, or editable transcripts into subagents; shared services eliminate duplication while keeping strict safety boundaries |
| Recovery boundary (Q4) | **Layered:** single-attempt `GatewayClient` below + `RecoveryCoordinator` above owning global budget, fallbacks, outbound-only schema transforms, compaction, and partial-output capture | Retry/fallback embedded inside `GatewayClient` | `GatewayClient` lacks transcript/instruction-bundle/compaction/UI-notice access; embedding violates tier boundaries |
| Batch durability (Q6) | **Slot-indexed `Vec<Option<ToolResultEntry>>` + single `flush_batch_results`** across all `execute_tool_batch` exits | Incremental disk write after every single tool call | Incremental writes incur N fsyncs and still need slot dedup; single exit flush + slot-index eliminates all 9 early-exit bugs with minimal diff *(note: true mid-process crash recovery still falls back to `repair_dangling_tool_calls`; incremental write can be evaluated if power-loss durability for long batches is required)* |
| Canonical persistence (Q7) | **Additive `canonical_blocks: Option<Vec<ContentBlock>>`** alongside flat OpenAI fields + `M-12` `reasoning_content` fix | Replace flat fields outright | Replacing flat fields breaks `FREEHAND_SYSTEM_PROMPT`'s editable OpenAI-shaped transcript contract and historical readers |
| Multimodal `ToolResultBlock` (Q7) | **Option A:** `#[serde(untagged)] ToolResultContent { Text(String), Blocks(Vec<ToolResultPart>) }` | Option B: separate `attachments: Vec` | Option A preserves interleaving order and stays JSON-compatible with `content: String` |
| GPUI bridge (Q8) | **Worker drains `spawn_stream_raw`, drops `CompositeEventTicket` immediately → bounded coalescing delta buffer + bounded control queue + once-slot terminal** | Direct GPUI `cx.spawn` draining `event_rx.try_recv()` | Direct UI draining risks holding `CompositeEventTicket`s during slow renders/tab switches, starving `event_byte_budget` and `aggregate_event_byte_budget` |

---

## 16. Answers to Mandatory Architecture Questions (Q1–Q15)

- **Q1. Shared execution boundary between main agents and subagents:** Share `GatewayClient`, `RecoveryCoordinator` (with per-caller budget), `TargetProvenance`, `ToolAliasMap`, `StreamDecoder`/`EventAccumulator`, `ToolExecutionEligibility`, full `redact_with_values`, `PolicyGeneration` revocation semantics, and pricing calculation. Keep **separate**: tool surfaces (`bash`-only + 3-layer recursion block for subagents), interactive approvals (`Ask` fails closed), lease ownership (parent owns `RunLeaseGuard`), isolated 2-msg child transcripts (no `AGENTS.md`/`InstructionBundle`), compaction, and bounded output summary caps.
- **Q2. Unified `AgentExecutionEngine` vs shared services with separate orchestrators:** **Shared execution services** driven by separate main-agent and subagent orchestrators (see §15). Keeps recursion/fail-closed invariants explicit and testable without flag soup.
- **Q3. Ownership of `GatewayRuntime` initialization, admission, and shutdown:** **`OpenAgentShell` (`apps/desktop/src/app/mod.rs`) owns one fallible `Arc<GatewayRuntime>` + `Arc<GatewayClient>`** (lazy or eager init returning `Result`/`Option` so init failure degrades gracefully instead of panicking). Shutdown order (add explicit quit hook + `Drop` fallback): (1) cancel all active `CancelToken`s, (2) resolve/drop pending approval `oneshot`s with `Deny`, (3) `GatewayRuntime::shutdown(shutdown_timeout)`, (4) join/timeout worker handles, (5) `mcp_pool.shutdown_all()`, (6) drop `LocalStore`/`SqliteStore`. Never call blocking facades on the GPUI UI thread or inside Tokio.
- **Q4. Correct `RecoveryCoordinator` contract:** Sits directly above single-attempt `GatewayClient` (see Track D state machine). Owns global `RecoveryBudget { max_total_attempts, max_retries_per_target, max_schema_repairs_per_target, max_retry_after, deadline }`, fallback progression, per-target `OutboundRequestProfile` (keyed by `(connection_id, provider_id, api_kind, model_id)`), `Retry-After` jittered backoff, emergency compaction, and partial-output capture. Hard-stops immediately after the unsafe-replay boundary (first semantic output event, any `Finish`, any `AttemptState::Dispatched`, or cancel). Defaults `SelfHostedGateway` (Bifrost) client retries conservatively (`0–1`) to prevent retry multiplication.
- **Q5. Locally exactly-once tool execution during retries and fallbacks:** Gate dispatch strictly on `ToolExecutionEligibility::Eligible`; validate batches two-pass with duplicate `call.id` rejection; add `UNIQUE(run_id, tool_call_id)` to `attempt_records` and make `prepare`/`dispatch` **fail-closed**; fix `mcp/stdio.rs` so post-write/flush `Transport` errors are `OutcomeUnknown` (never retried); **retire `revert_from_backup` post-tool rollback** for non-idempotent/dispatched tools; never claim upstream external deduplication without server idempotency keys.
- **Q6. Durably persisting tool results before cancellation or interruption:** Replace `BTreeMap<String, String>` with slot-indexed `Vec<Option<ToolResultEntry>>` and route **every** exit path of `execute_tool_batch` (and `extensions.rs:186-206`) through a single `flush_batch_results` helper that propagates I/O errors. Persist all completed/denied results in `batch_ids` order, write explicit accurate status text for unexecuted calls (reserving `INTERRUPTED_TOOL_RESULT` for crashes/unknown mid-flight state), and flush any in-memory `bash.rs:221-226` system-message repair.
- **Q7. Canonical representation for ordered text, reasoning, tool calls, and native multimodal tool results:** Keep editable v2 flat fields for backward compatibility; fix `M-12` (`reasoning_content` in `finish_without_tool_calls`); add additive `canonical_blocks: Option<Vec<ContentBlock>>` (from `openagent-protocol`) to preserve exact interleaving, `Refusal`, `thoughtSignature`, `itemId`, `rawArguments`, and `OpaqueBlock` provenance; represent native multimodal tool results via `#[serde(untagged)] ToolResultContent { Text(String), Blocks(Vec<ToolResultPart>) }` gated by `supports_multimodal_tool_result` (default `false`) and D2 byte/MIME/SSRF bounds.
- **Q8. Delivering bounded `GatewayClient` events to GPUI without blocking its thread:** Worker thread consumes `spawn_stream_raw`, **drops `CompositeEventTicket` immediately** after converting to compact UI deltas, pushes deltas into a bounded coalescing per-turn buffer (byte-capped) + bounded control queue (e.g., 64 items) + dedicated **once-slot terminal outcome**. Single round-robin GPUI pump drains with per-tick caps; split streaming updates from full `sync_views(cx)` and move git/disk/SQLite I/O off the UI thread.
- **Q9. Cancellation propagation across model requests, tools, subagents, and UI:** Single `CancelToken` per turn (never raw `AtomicBool::store`, never double-wrapping `Arc<AtomicBool>`), cloned into `GatewayClient`, `RecoveryCoordinator`, `wave.rs`, and tool executors. Pass `cancel` into MCP calls, hooks, `try_emergency_compact`, `wave.rs` (between chunks/before `add_worktree`), and approval waits. Fence every event/approval with `(session_id, run_id, policy_generation)`, require `response.policy_generation == Some(pinned)` (fix `None` bypass), consume `permission_tx` on first reply, and guard `bump_policy_generation` on `Finished`.
- **Q10. Shared resource budgets across main-agent and subagent concurrency:** Share one `GatewayClient` pool (`8 concurrent / 32 queued / 30s` defaults). Permits drop per HTTP call so no parent↔subagent deadlock exists. Surface `GatewayError::Overloaded` cleanly as transient saturation. Update `shared_budget` **per subagent turn** (or reserve) rather than only in `finish!`, preventing 4× parallel overspend. Use per-stream `ByteBudget` + round-robin UI pump for fairness.
- **Q11. Coexistence with legacy execution until Phase 6:** Keep `turn/stream/{http,sse}.rs`, `transport/*`, `discovery.rs`, and `managed.rs` intact behind an explicit runtime execution selector/config flag while migrating one vertical slice at a time (discovery → subagent → main gateway stream → default OpenAI Chat). Delete zero legacy files until Phase 6 after live parity verification.
- **Q12. Minimum billing interfaces without Phase 5 schema/pricing changes:** Keep `billed_usage` SQLite schema and `ModelPricing` unchanged in Phase 4. Fix behavioral bugs only: pass `ctx.policy_run_id` (not `session_id` fallback) and real `attempt` from subagents, insert `UsageSource::Estimated` rows when subagent usage is absent, propagate `self.estimated |= child.estimated` in `RunUsage::add_child_usage`, reuse gateway pricing helper in subagents, and preserve `UsageInfo.prompt` inclusive (`context_input_tokens()`).
- **Q13. Preserving provider-specific reasoning metadata without cross-target leakage:** Add explicit `connection_id` to `ProviderFallbackTarget` (never synthesize `provider_id`), include `connection_id` in `continuation` compatibility checks, key `OutboundRequestProfile` by `(connection_id, provider_id, api_kind, model_id)`, and re-run `compile_checked` + `prepare_conversation_for_provider_with_provenance` on every fallback switch so foreign opaque blocks are omitted from the outbound clone only (original transcript untouched).
- **Q14. Reusable vs genuinely obsolete architecture components:**
  - **Reuse:** `GatewayClient`, `GatewayRuntime`, `CancelToken`, `ByteBudget`/`Admission`, `StreamDecoder`, `EventAccumulator`, `ToolAliasMap`, `ProviderAdapter::compile_checked`, `guard_compacted_transcript`, `prepare_conversation_for_provider_with_provenance`, `openagent_sandbox_windows::run_host_in_job`, `WorkspaceFs`, `router::{classify_http_failure, decide_after_failure}`.
  - **Obsolete after Phase 4 parity (retire in Phase 6):** `turn/stream/{http,sse}.rs`, `gateway/transport/{stream,events}.rs`, `build_stream_client()`, `use_gateway_transport` branch, blocking `apply_auth`, legacy `compile_request` shims, `parse_openai_sse_data`, blocking `discovery::*` HTTP calls, `reqwest` `blocking` feature (after `mcp/http.rs` migrates).
- **Q15. Remaining Windows process execution limitations to address in Phase 4:** (1) Add RAII drop guard in `run_with_cancel_relay` (`sandbox.rs:222-244`) to fix panic deadlock; (2) migrate `PipedProcess` (`host.rs:323-334`, `mcp/stdio.rs:289`) to Job Object + `PROC_THREAD_ATTRIBUTE_HANDLE_LIST`; (3) preserve `ProcessError::Spawn` vs `ProcessError::Io` (`host.rs:122`, `sandbox.rs:262`); (4) add NUL check on `cmd.cwd` (`process.rs:492`); (5) delete dead `#[cfg(target_os = "windows")]` block (`host.rs:143-146`).

---

## 17. Phase 4 Carry-Forward Coverage Matrix

| Carry-Forward Item (from Phase 3 Closure §9) | Verified Source Location | Phase 4 Track / § | Covered? |
| --- | --- | --- | --- |
| Unified `GatewayClient` main-agent & subagent execution | `turn/mod.rs:249`, `turn/stream/gateway.rs:81`, `subagent/runner.rs:84` | A, B, G (§§3,4,9) | **Yes** |
| Unified `RecoveryCoordinator` | `router.rs`, `http.rs:173`, `transport/stream.rs:543` | D (§6) | **Yes** |
| Bounded GPUI event-pump receiver | `apps/desktop/src/app/turn.rs:345,413` | F (§8) | **Yes** |
| `batch.rs` `deferred_results` transcript fidelity (`N-05`) | `turn/tool/batch.rs:87-89,117-120,378-400,411-436,468-493` | C, E (§7) | **Yes** |
| Duplicate `call.id` collision persistence | `batch.rs:89`, `accumulate.rs:467`, `migrations.rs:41-52` | C, E (§7) | **Yes** |
| `extensions.rs:170-189` direct transcript writes | **Actual:** `turn/tool/extensions.rs:186-206` (writes `202,204`) | C, E (§7) | **Yes** |
| Blocking error-body read timeout | `transport/stream.rs:25-40` | G (§9) | **Yes** |
| Stalled blocking reader-thread cancellation | `transport/events.rs:26-71` | G (§9) | **Yes** |
| `ManagedBackend` `/health` auth parity (`I-16`) | `discovery.rs:73-77`, `client/mod.rs:124`, `backend/server.mjs:443,465` | G (§9) | **Yes** |
| Bounded `enroll_device` / `health` response parsing | `gateway/managed.rs:167,264` | G (§9) | **Yes** |
| Native multimodal `ToolResultBlock` (`R4`) | `blocks.rs:412-436`, `convert.rs:16,469-592` | E (§7) | **Yes** |
| `accum.reasoning` persistence in `finish_without_tool_calls` (`M-12`) | `turn/usage_billing.rs:157-189`, `turn/mod.rs:334-341` | A, E (§7) | **Yes** |
| Per-block `OmittedBlock` detail & `repair.rs` dedupe (`M-14`) | `turn/stream/gateway.rs:124-137`, `transcript/repair.rs:10-65` | E (§7) | **Yes** |
| Interleaved `canonical_blocks` (`I-17a`) | `batch.rs:49-74`, `accumulate.rs:41-59`, `convert.rs:212-269` | E (§7) | **Yes** |
| `#[non_exhaustive]` wildcard in `auth_header` | `config/agent/http.rs:204` | A, D, G (§9) | **Yes** |
| Remove `#[allow(dead_code)] pub(crate) mod client;` | `gateway/mod.rs:11` | G (§9) | **Yes** |
| `PipedProcess` Job Object & Phase 3 §10 Windows notes | `host.rs:122,143,323`, `sandbox.rs:222,262`, `process.rs:492` | C (§10) | **Yes** |
| 11/11 `DecoderLimits` boundary fixtures (`R-I19` nuance) | `gateway/limits.rs:82-123` | H (§19) | **Yes** |

---

## 18. Proposed Migration Sequencing

Execute in thin, independently testable, reversible slices (coexisting with legacy paths until Phase 6):

1. **Slice 4.1 — Critical Safety & Windows Prerequisites (zero execution switch yet):**
   - `run_with_cancel_relay` drop guard, `PipedProcess` Windows Job Object, `ProcessError::Spawn`, `cmd.cwd` NUL check, dead `#[cfg]` removal.
   - `mcp/stdio.rs` `PreWriteTransport` post-write fix + bounded `Content-Length` + `mcp/http.rs` bounded body.
   - `bash.rs:384-386` / `mcp_call.rs:190-192` strict `== Some(pinned)` + clear `permission_tx` on reply.
   - `managed.rs:167,264` bounded reads; `auth_header` fail-closed match; `I-16` `/health` auth parity; `GatewayError::Status` `Retry-After` preservation.
2. **Slice 4.2 — Transcript Fidelity & Repair (`N-05`, `M-12`, `M-14`, `I-17a`):**
   - Slot-indexed `batch.rs` results + single `flush_batch_results` across all exits (remove direct writes in `batch.rs` and `extensions.rs:202,204`).
   - `attempt_records` `UNIQUE(run_id, tool_call_id)` + fail-closed `prepare`/`dispatch`.
   - `M-12` `reasoning_content` in `finish_without_tool_calls`; `M-14` per-block `OmittedBlock` notices + `repair.rs` dedupe/orphan quarantine; `append_tool_message` `toolName`/`is_error`; `I-17a` additive `canonical_blocks` + `convert.rs` `Refusal` fix; atomic `backup_corrupt_transcript`.
3. **Slice 4.3 — `GatewayRuntime` Ownership, `CancelToken`, Discovery & Bounded UI Bridge:**
   - Expose minimal public `GatewayRuntime` / `GatewayClient` handle; own singleton in `OpenAgentShell` with ordered quit/drop shutdown.
   - Single `CancelToken` per turn; `(session_id, run_id, policy_generation)` fencing on all `AgentEvent`s and approvals; guard `bump_policy_generation` on `Finished`; `catch_unwind` worker wrapper.
   - Bounded coalescing delta buffer + bounded control queue + once-slot terminal; split streaming updates from full `sync_views(cx)`.
   - Migrate `discovery.rs` callers (`probe`/`discover`) with `provider_id`/`name`, tracing span, and `supported_parameters` fix.
4. **Slice 4.4 — `RecoveryCoordinator` & Coexisting Main-Agent Migration:**
   - Thread `source_kind`, `connection_id`, `max_output_tokens` across `ProviderFallbackTarget`/`GatewayExecutionConfig`/`CompileOptions`; fix `active_model_cfg` provider scoping and `stream_reasoning` decoupling.
   - Build `RecoveryCoordinator` (global budget, Bifrost default, outbound-only `reasoning_content`/`stream_options` profiles, emergency compaction w/ cancel, retire unsafe post-tool rollback, partial-output persistence).
   - Wire main-agent loop behind runtime selector; keep Stack A/B intact for rollback until Phase 6. Remove `#[allow(dead_code)] pub(crate) mod client;`.
5. **Slice 4.5 — Subagent Migration & Billing Hygiene (No Phase 5 Schema Change):**
   - Route `subagent/runner.rs` through `GatewayClient` + `RecoveryCoordinator` (preserving recursion guard, fail-closed `Ask`, isolated transcript).
   - Fix `policy_run_id`, `attempt`, `UsageSource::Estimated`, `child.estimated`, inner bash char cap, `wave.rs` cancel/panic `sub_id`, per-turn `shared_budget`, policy-revocation abort, and full secret scrubbing.
6. **Slice 4.6 — Native Multimodal `ToolResultBlock` & Full Verification Suite:**
   - Land Option A `ToolResultContent` (gated by `supports_multimodal_tool_result`, D2 bounds) + all 16 missing integration/boundary test categories (incl. 11/11 `DecoderLimits` paired fixtures).

---

## 19. Required Integration and Regression Tests

*(Zero `crates/*/tests/` directories currently exist; add a real-path integration suite under `crates/openagent-runtime/tests/` plus targeted desktop tests.)*

1. **Multi-turn e2e through `GatewayClient`** (all 4 APIs, opaque/signature replay, zero bypass to `execute_gateway_stream`).
2. **Main-agent & subagent parity matrix** (identical `DecoderLimits`, `ToolExecutionEligibility`, `PolicyGeneration`, `GatewayClient` path).
3. **Parallel tool batch (mixed complete/deny/fail)** verifying exact order, `ToolUpdate`, and persisted outputs.
4. **Approval, denial & mid-batch revocation** (incl. `policy_generation: None` rejection & double-send `resolve_permission`).
5. **Cancellation during tool execution** (bash Job Object, MCP in-flight, hooks, approval wait).
6. **Parent-child wave cancellation** (multi-subagent wave + shared `CancelToken` + no post-cancel `add_worktree`).
7. **Duplicate tool execution prevention** (dup `call.id`, stdio MCP post-write error, fail-closed `attempt_records`, pre-delta disconnect retry counter ≤ 1).
8. **Recovery after partial output** (disconnect Turn 1 → valid Turn 2 resume, preserved text/reasoning/usage).
9. **Fallback suppression after tool execution** (verify no rollback/amnesia after non-idempotent tool ran).
10. **Transcript crash/early-exit recovery** (all 9 `batch.rs` stop arms + `extensions.rs:202,204` + `repair.rs` orphan/dup dedupe without session wipe + `M-12` + `M-14` + `I-17a`).
11. **Concurrent sessions** (2+ active turns sharing `GatewayClient` + `SqliteStore`, no `run_id` clobber, no cross-session `bump_policy_generation`).
12. **Slow UI consumer / backpressure** (coalescing buffer cap, `CompositeEventTicket` release, `SinkClosed`, single terminal event).
13. **Gateway admission saturation** (`8/32` overflow surfaces `Overloaded`, slots return to max after burst).
14. **Long-running streams** (keepalive resets idle timeout; `overall_deadline` cancels cleanly and releases permits).
15. **Native multimodal tool results** (Anthropic/Responses/Gemini round-trip, Chat downgrade diagnostic, D2 MIME/size/SSRF limits).
16. **All 11/11 `DecoderLimits` fields paired `exact cap` + `cap + 1` fixtures** (plus streaming `GatewayClient` smoke; closes `R-I19` gap where 6/11 currently have zero overrides: `max_reasoning_buffer_bytes`, `max_metadata_bytes`, `max_opaque_blocks`, `max_extension_events`, `max_temp_json_bytes`, `max_event_vec_len`).
17. **Historical compat fixes:** Add `OpaqueBlock` without `connection_id`/`model_id` to fixtures; add real `freehand` `continuation.json` preservation & v1→v2 `transcript.json.v1.bak` tests; fix `transcript_and_subagents.rs:203-233` missing `finish_reason`.
18. **Windows process tests:** `run_with_cancel_relay` panic unwind test; `PipedProcess` concurrent tree-kill without orphaned grandchild pipes.

---

## 20. Proposed Acceptance Criteria

- **AC-1:** Zero production `freehand` or subagent LLM calls bypass `GatewayClient` + `RecoveryCoordinator` (when unified mode enabled); `#[allow(dead_code)] pub(crate) mod client;` removed; legacy paths remain intact behind switch until Phase 6.
- **AC-2:** All 9 `batch.rs` early exits, `extensions.rs:186-206`, and duplicate `call.id` cases preserve completed/denied results byte-for-byte with zero spurious `INTERRUPTED_TOOL_RESULT`; `repair.rs` never wipes a session on orphan/duplicate tool results; `M-12`, `M-14`, `I-17a` verified.
- **AC-3:** Post-tool `revert_from_backup` cannot erase non-idempotent/dispatched tool results; `mcp/stdio.rs` never retries post-write errors and enforces bounded `Content-Length`; `attempt_records` enforces uniqueness fail-closed.
- **AC-4:** `CancelToken` cancels in-flight HTTP, `wave.rs`, MCP, hooks, and approval waits promptly; `policy_generation: None` is denied; `run_id` fencing prevents Turn A→B clobber and cross-session `bump_policy_generation`.
- **AC-5:** Bounded GPUI event bridge enforces bounded memory, drops `CompositeEventTicket` immediately, delivers exactly one terminal outcome (incl. panic), and removes sync disk/SQLite/git I/O from 16 ms streaming ticks.
- **AC-6:** `RecoveryCoordinator` enforces global `max_total_attempts` (with conservative Bifrost default), `Retry-After` + jitter, provenance-checked fallback, outbound-only schema strips, and partial-output preservation.
- **AC-7:** `run_with_cancel_relay` unwinds without deadlock; `PipedProcess` uses Windows Job Object + handle list; `I-16`, `managed.rs` bounds, and `auth_header` fail-closed match pass tests.
- **AC-8:** All 16 test categories (incl. 11/11 paired `DecoderLimits` fixtures), `cargo test -j 1 --workspace`, Clippy `-D warnings`, `cargo fmt --check`, and all 7 guardrails pass (optionally trimming `streaming_presentation.rs` by ≥1 line).

---

## 21. Explicit Phase 5 / 6 / 7 / 8 Boundaries

- **Phase 5 (Billing & Pricing — NOT in Phase 4):** SQLite `billed_usage` migration (`cached_read_tokens`, `cache_write_tokens`, `reasoning_tokens`, `cost_basis`, first-class `subagent_id`); `ModelPricing` cache rates; `CostBasis::MissingPricingExplicitZero` (`"Unpriced"` vs `"$0.00"`); removing `f64`→`i64` micro-dollar round-trip; fallback-target estimated attribution (`M-13`); partial/cancelled/stalled ledger accounting (`I-13`, `I-17b`).
- **Phase 6 (Legacy Retirement — NOT in Phase 4):** Removing `turn/stream/{http,sse}.rs`, `gateway/transport/{stream,events}.rs`, `use_gateway_transport`, blocking `apply_auth`, `parse_openai_sse_data`, legacy `compile_request` shims, blocking `discovery::*` HTTP calls, and `reqwest` `blocking` feature (after `mcp/http.rs` migrates).
- **Phase 7 (Managed Backend Production Security — NOT in Phase 4):** Real authentication, TLS, token expiry/revocation, tenant isolation, and quotas for `backend/server.mjs` (currently dev-only behind `OPENAGENT_MANAGED_GATEWAY_URL`).
- **Phase 8 (Production Certification — NOT in Phase 4):** Authenticated direct vendor BYOK compatibility; live vendor-native reasoning/signature/encrypted-content replay for any advertised vendor-native capability; full production load, concurrency, and dark/light UI certification.

---

## 22. Remaining Open Architectural Decisions (For Engineering Review)

1. **Public runtime surface:** Expose a minimal public `GatewayRuntimeHandle` / `GatewayClient` facade to `apps/desktop`, or keep `GatewayClient` `pub(crate)` inside `openagent-runtime` behind a runtime-owned `AgentRuntimeService`?
2. **Global retry budget & Bifrost policy:** Confirm default `max_total_attempts` (proposal: `4`, hard cap `6`) and default client retry count for `SelfHostedGateway` (proposal: `0` or `1` connect/502-only) + whether to expose a user-configurable `delegates_retries` flag.
3. **Subagent lifecycle hooks:** Intentionally keep subagent `bash` hook-free (current behavior), or run `PreToolUse`/`PostToolUse` hooks when workspace is trusted?
4. **Native multimodal `ToolResultBlock` timing:** Ship Option A (`ToolResultContent`) inside Phase 4 Slice 4.6, or defer wire emission to a dedicated follow-up after the core unified execution cutover lands?
5. **Single vs multi-session concurrent UI UX:** Phase 4 fences all events by `run_id` and removes cross-session bugs — should the UI also lift `if self.streaming { return; }` (`app/turn.rs:21`) in Phase 4 to allow parallel sessions in the composer, or keep single-active-turn UX initially and enable multi-session UI later?
6. **Incremental vs end-of-batch transcript durability:** Is single `flush_batch_results` on all exit paths sufficient for Phase 4, or should every individual completed tool call fsync immediately to survive hard process kills (`SIGKILL`/power loss) mid-batch?
7. **`ManagedBackend` `/health` endpoint choice (`I-16`):** Keep probing `/v1/health` with auth (parity with `discovery.rs:73-77`), or switch unauthenticated liveness probes to `/healthz` (`backend/server.mjs:443`)?
8. **OpenAI Responses `continuation.json` / `response_id`:** Confirm staying strictly stateless (`store: false`, `continuation: None`) permanently, or persist `ContinuationState` inside SQLite in a future phase.
9. **OS sandbox activation on Windows (`policy.rs:180-185`):** Should Phase 4 replace hardcoded `CapabilitySet::host_process()` with `current_sandbox_admission()`, or gate `WindowsAppContainer` activation separately after auditing `NetworkPolicy::AllowDomains` and `spawn_piped` fail-closed UX?
