# Phase 3 Engineering Architecture Review — Provider Adapter Correctness and Protocol Contract Verification

> **Reviewer:** `plan-eng-review` (degraded mode — gstack runtime scripts absent on Windows; full review rigor applied read-only with three independent source-verification passes)
> **Date:** 2026-12-26
> **Target:** [`2026-12-26-phase-3-provider-adapters-investigation.md`](2026-12-26-phase-3-provider-adapters-investigation.md)
> **Approved inputs:** Q1–Q8 from user review request (validated in §2), Phase 1 & 2 approved specs ([`2026-12-25-openagent-llm-gateway-design.md`](2026-12-25-openagent-llm-gateway-design.md), [`2026-12-26-phase-2-async-gateway-foundations-design.md`](2026-12-26-phase-2-async-gateway-foundations-design.md)), [`2026-12-26-phase-2-eng-review.md`](2026-12-26-phase-2-eng-review.md).
> **Scope:** Strictly read-only. Zero application source, `Cargo.toml`, `Cargo.lock`, Docker, Bifrost database, credential, or user-data changes. Zero commits, branches, or worktrees created.
> **Next step:** Stop here. Await approval (and decisions on §15 R1–R4) before `superpowers:brainstorming`. Do not begin implementation.

---

## 1. Architecture Verdict

**Verdict: APPROVE WITH CHANGES — Architecture ready for `superpowers:brainstorming` after resolving 4 small design choices (R1–R4 in §15).**

### Independent Validation Outcome (All 53 ID'd Findings + 5 Footnote Sub-Findings + 3 Newly Spotted Edge Cases)

- **Validated verbatim:** 44 findings (with exact source confirmation).
- **Revised (minor ±1–4 line shifts or nuance sharpening):** 9 findings (`C-03`, `C-05`, `C-08`, `C-10`, `C-12`, `C-16.1/.4/.5`, `I-12`, `I-15`, `M-04`, `M-06`, `N-05`, plus footnote `transport/stream.rs:248-254`). **Zero findings disputed.**
- **3 newly spotted edge cases added to remediation (§3.5):**
  - **E-01:** `gemini.rs:165-172` shares the exact same `"error": null` → `Error("null")` bug as `openai_chat.rs:179-186` (**M-01**).
  - **E-02:** `openai_chat.rs:101-108` emits `{"role": "assistant", "content": ""}` when an assistant turn held only dropped `Reasoning`/`Opaque` blocks (instead of omitting the empty message).
  - **E-03:** `transport/convert.rs:26-27` emits `ContentBlock::Text("")` for empty user content (unlike assistant at line `53`, which guards `&& !text.is_empty()`), leaking empty text blocks into Anthropic HTTP 400s.
- **Note on finding count:** 16 Critical (`C-01..C-16`) + 17 Important (`I-01..I-17`) + 15 Minor (`M-01..M-15`) + 5 Informational (`N-01..N-05`) = **53 ID'd findings**, plus **5 un-ID'd footnote sub-findings** (tracked here as `F-01..F-05`) and **3 newly spotted edge cases** (`E-01..E-03`). Total tracked = **61 items**.

### Why the Proposed Phase 3 Architecture Is Sound

1. **Right-sized foundation:** Replacing stateless `decode_sse_frame` with a closed 4-variant `StreamDecoder` enum + dedicated `decode_completion_json` + shared pure `EventAccumulator` fixes the *root cause* of multi-chunk Anthropic thinking signatures, OpenAI Responses incremental tool args, Gemini turn-scoped tool call IDs, `[DONE]` clobbering, and non-streaming `complete()` without introducing trait objects, new crates, or Phase 4 execution migrations.
2. **Strict Phase 2 preservation:** Zero edits to `GatewayClient`'s admission, cancellation, deadline, redirect, or redaction machinery; decoder/accumulator limits plug cleanly into `GatewayLimits`; `#[allow(dead_code)] pub(crate) mod client;` (`gateway/mod.rs:9-11`) stays untouched until Phase 4.
3. **Clear Phase 3 vs 4 vs 5 fence:** Q3 cleanly separates *in-memory usage normalization* (Phase 3) from *SQLite `billed_usage` schema migration, pricing redesign, and cost attribution* (Phase 5). Q4 cleanly allows two minimal safety fixes in legacy `turn/stream/{http,sse}.rs` without refactoring Stack A.

### Key Architectural Corrections Applied During Review

| # | Area | Correction vs Investigation Report |
| --- | --- | --- |
| **A-1** | `blocks.rs` serde contract (Q2 & Q8) | `ToolCallBlock` / `TextBlock` / `ToolResultBlock` all use `#[serde(rename_all = "camelCase")]` with `#[serde(flatten, default)] extra: BTreeMap<String, Value>` (`blocks.rs:11-26, 137-155, 172-192`). New optional fields (`thought_signature`, `tool_name`, `raw_arguments`) serialize `camelCase` unless explicitly renamed, and must carry `#[serde(default, skip_serializing_if = "Option::is_none")]`. |
| **A-2** | Tool-call `arguments` validation (C-12, Q5) | Verified `bash`/`update_plan` (`args.rs:27-55`) already reject invalid JSON; **MCP calls (`batch.rs:201-202`) and `subagent/runner.rs:363-366` execute coerced `{}`**. Also `turn/mod.rs:289-295` already normalizes empty `arguments` to `"{}"` for main turns, while direct `execute_gateway_stream` callers still receive `""`. Adding `raw_arguments: Option<String>` / `ToolCallParseStatus` lets every caller distinguish valid zero-arg `{}` from malformed/truncated JSON. |
| **A-3** | Bounded decoder & accumulator budgets | Investigation proposed `EventAccumulator` without explicit buffer caps. Phase 3 must add explicit per-request byte/slot caps to `GatewayLimits` (§10) so a rogue stream cannot exhaust memory inside `StreamDecoder` or `EventAccumulator`. |
| **A-4** | `continuation.json` safety (Q1) | Delete **only** the dead read-append-rewrite code in `turn/stream/gateway.rs:95-115`. Never delete existing user `continuation.json` files on disk. |
| **A-5** | Legacy `turn/stream/{http,sse}.rs` (Q4) | Narrowly scoped fixes permitted in Phase 3: (a) inline `{"error": ...}` + `finish_reason` detection in `sse.rs`, (b) non-mutating outbound-only `reasoning_content` strip in `http.rs` (keeping `atomic_write_json` out of the retry path). Zero structural refactor of Stack A. |
| **A-6** | MCP/subagent deterministic tool aliases | Design a reversible, collision-safe `ToolAliasMap` (`<= 64` chars, `^[a-zA-Z0-9_-]{1,64}$`, Gemini leading-letter safe) shared by `registry.rs` and `compile()` (§7.3). |

---

## 2. Validated Q1–Q8 Decisions

| Decision | Approved Policy | Review Validation & Concrete Implications |
| --- | --- | --- |
| **Q1** | Stateless OpenAI Responses (`store: false`, `include: ["reasoning.encrypted_content"]` where supported, no `previous_response_id` with full replay, retire dead `continuation.json` write without deleting user files) | **Validated.** Confirmed `turn/stream/gateway.rs:95` is the sole reference to `continuation.json` and `apps/desktop/src/app/turn.rs:287` hardcodes `continuation: None`. Emit `store: false` and capability-gated `include: ["reasoning.encrypted_content"]`; fail loudly with `CompileError` if a caller supplies `continuation` alongside non-empty full replay without delta mode. Do **not** delete user files on disk. |
| **Q2** | Attach `thoughtSignature` to owning canonical content/tool-call block; single authoritative ownership; preserve exact ordering; prevent duplicate replay parts; fix camelCase/`bool` validation; backward-compatible serde | **Validated.** Confirmed `opaque.rs:176-183` mismatches `gemini.rs:179-192`. Adding `thought_signature: Option<String>` (with `#[serde(default, skip_serializing_if = "Option::is_none")]`, keeping `raw_json` verbatim in `OpaqueBlock` only for pure `thought: true` / detached signatures) eliminates duplicate replay parts *by construction* while remaining backward-compatible with legacy `OpaqueBlock` entries during deserialization (§9). |
| **Q3** | Normalize provider-specific usage in Phase 3; **defer SQLite schema migration, pricing calculations, cost attribution, and ledger redesign to Phase 5**; mutually exclusive billable buckets + separate context/reasoning metadata; preserve unknown as `None`/unknown; no double counting or lossy merge | **Validated — tightens scope vs investigation.** Investigation §10 listed `compute_cost_micros` cache-rate changes in Phase 3; under Q3, Phase 3 fixes **only** `NormalizedUsage` (mutually exclusive buckets + `context_input_tokens()` + `raw_json` object merge + `UsageInfo` non-lossy pass-through + unknown-as-`None` preservation). SQLite `billed_usage` columns, `ModelPricing` cache-rate fields, `CostBasis` persistence, and `f64` round-trip removal **all move cleanly to Phase 5**. |
| **Q4** | Preserve legacy execution architecture until Phase 4; permit narrowly scoped protocol correctness/safety fixes (inline errors, finish reasons, non-destructive reasoning strip) | **Validated.** Confined to `turn/stream/sse.rs` (inline `{"error": ...}` + `finish_reason` + `id: ""` / `name` hygiene) and `turn/stream/http.rs` (strip `reasoning_content` on outbound JSON copy only; stop calling `atomic_write_json` on retry). Zero refactor of `turn/mod.rs` dispatch. |
| **Q5** | `GatewayError::Protocol` for malformed recognized payloads; distinguish unknown extension events from corrupt known events; never coerce malformed tool args to `{}`; distinguish zero-arg tools from incomplete streams; never execute incomplete/malformed/truncated/cancelled tool calls; preserve delivered events & Phase 2 retry safety | **Validated.** Requires explicit `ToolCallArguments` state (`Parsed(Value)` vs `InvalidRaw { raw: String, error: String }`) and `StreamTermination` tracking (`Finish(FinishReason)`, `Done`, `Incomplete`/`PrematureEof`) plus strict JSON validation in `complete()` and known SSE event types in `stream()`. |
| **Q6** | Capability-aware Gemini schema encoding; `parametersJsonSchema` only where verified supported; never silently weaken schema constraints; explicit unsupported-schema error | **Validated.** Confirmed `gemini.rs:112-151` sends raw JSON Schema in `parameters`. Add explicit capability flag `supports_parameters_json_schema` (default `false` — conservative, never assumed without verification/config). When `false`, run strict OpenAPI-subset validator/translator that **rejects** unrepresentable lossy constraints (e.g., `oneOf`/`patternProperties`/`if`/`then`/`else` or conflicting `additionalProperties` semantics) with typed `CompileError::UnsupportedSchema` instead of silently stripping them. |
| **Q7** | Preserve `GatewayOutcome` for streaming; introduce `CompletionResult` for full non-streaming normalization; shared primitives without unbounded streaming accumulation; preserve text, reasoning, tools, opaque metadata, refusals, usage, response IDs, finish reasons | **Validated.** `stream()` keeps returning `GatewayOutcome` (zero unbounded accumulation on the streaming transport!). `complete()` returns `CompletionOutcome { decoded: DecodedCompletion::Normalized(CompletionResult) \| Unrecognized { detail }, raw_body }`. Both share `EventAccumulator` / `normalize_*` primitives, with `stream()` opting into metadata-only folding while `complete()` accumulates the full bounded payload. |
| **Q8** | Optional `tool_name` on `ToolResultBlock` (if validated by canonical contract); resolve missing names from original tool call; reject mismatches and unresolved names explicitly; never substitute `tool_call_id` for function name | **Validated.** Confirmed `ToolResultBlock` (`blocks.rs:172-192`) uses `camelCase` (`toolCallId`, `isError`, `extra`). Add `#[serde(default, skip_serializing_if = "Option::is_none")] pub tool_name: Option<String>` (serializes as `toolName` or explicit `#[serde(rename = "tool_name")]` — see §15 R2). Validate in `validate_replay`: if `tool_name` is `Some(n)` and differs from matching `ToolCall.name`, reject with `ReplayValidationError::ToolNameMismatch`. In `gemini::compile_request`, resolve `tool_name` → prior `ToolCall.name` → explicit `CompileError::UnresolvedToolName`; **never** fall back to `tool_call_id`. |

---

## 3. Finding-to-Remediation Matrix (All 61 Tracked Items)

Legend: **V** = Validated · **R** = Revised line/nuance · **Ph3** = Fixed in Phase 3 · **Ph4** = Deferred to Phase 4 · **Ph5** = Deferred to Phase 5 · **Ph6** = Legacy retirement

### 3.1 Critical Findings (C-01 through C-16)

| ID | Status & Verified Evidence | Root Cause | Architecture-Level Remediation | Affected Modules / Interfaces | Required Tests | Deps / Order | Compat & Security Risks | Phase |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **C-01** | **V** `gemini.rs:182-192`, `opaque.rs:180-183`, `gateway/mod.rs:235` | Validator expects snake_case `thought_signature`; Gemini wire & capture store camelCase `thoughtSignature` | Update `opaque.rs` to validate camelCase `thoughtSignature` (and accept legacy snake_case only if migration needed — §9); pair with Q2 block ownership | `protocol/messages/opaque.rs`, `gateway/gemini.rs` | Decode `thoughtSignature` → Turn 2 `compile()` `Ok`; negative test missing/empty | Slice 3.1 | Low; preserves verbatim wire JSON | **Ph3** |
| **C-02** | **V** `gemini.rs:55-65`, `blocks.rs:174-192` | `ToolResultBlock` lacks `tool_name`; `gemini.rs` emits `tr.tool_call_id` as `functionResponse.name` | Add optional `tool_name` on `ToolResultBlock` (Q8); build `id -> name` map in `validate_replay` & `gemini.rs`; error on mismatch/unresolved; pair `id` when present | `protocol/messages/{blocks,conversation}.rs`, `gateway/gemini.rs` | ToolCall `{id:"call_abc", name:"bash"}` + ToolResult → `name == "bash"`; mismatch & unresolved error | Slice 3.1 → 3.3 | Legacy transcripts without `toolName` resolve via map | **Ph3** |
| **C-03** | **R** `gemini.rs:174, 202-218`, `events.rs:125` (not 124), `conversation.rs:172-177` | Stateless per-frame `fc_index = 0` + ignored `fc.id` + synthetic `gemini-fc-0-<name>` | Stateful `GeminiStreamDecoder` keeps monotonic turn-scoped `fc_index`, uses `fc.id` when non-empty, else generates turn/session-unique ID (e.g., UUID/counter passed via `StreamDecoder` seed) | `gateway/gemini.rs`, `gateway/decoder.rs`, `gateway/accumulate.rs` | Multi-chunk parallel FCs; 2 turns calling `bash` (no `DuplicateToolCallId`); real `fc.id` preserved | Slice 3.2 → 3.3 | Must stay deterministic in tests (injectable ID counter) | **Ph3** |
| **C-04** | **V** `gemini.rs:76-98, 182-218` | `decode_sse_json` emits both `OpaqueBlockComplete(part)` and `Text`/`ToolCall` for same part; `compile_request` emits both | Q2: attach `thought_signature` directly to owning `TextBlock`/`ToolCallBlock`; keep `OpaqueBlock` only for pure `thought: true` / detached signatures; legacy `OpaqueBlock` deduplication fallback on replay | `protocol/messages/blocks.rs`, `gateway/gemini.rs`, `gateway/accumulate.rs` | Single part `functionCall`+`thoughtSignature` → replay `parts.len() == 1` with both fields | Slice 3.1 → 3.3 | Preserves legacy serialized transcripts | **Ph3** |
| **C-05** | **R** `anthropic.rs:220-288, 314` (`_ => {}`), `gateway/mod.rs:265-290`, `events.rs:70-146` | Stateless per-frame decoder drops `thinking` start, `signature_delta`, `content_block_stop` | `AnthropicStreamDecoder` buffers active `thinking` blocks by `index` (bounded by `max_reasoning_buffer_bytes`), concatenates `thinking_delta` & `signature_delta`, emits `OpaqueBlockComplete` on `content_block_stop` | `gateway/anthropic.rs`, `gateway/decoder.rs`, `gateway/client/limits.rs` | Multi-chunk `thinking` + `signature_delta` + `content_block_stop` round-trip into Turn 2 `compile()` | Slice 3.2 → 3.3 | Bounded buffer cap prevents DoS | **Ph3** |
| **C-06** | **V** `anthropic.rs:13, 136, 166-176`, `gateway/mod.rs:307-313`, `appearance.rs:116-117` | `DEFAULT_MAX_TOKENS = 4_096` + `EffortLevel::Medium` (`4_096`) clamps `budget_tokens = 4_095` (1 output token) | Reserve explicit output headroom (`MIN_OUTPUT_HEADROOM`, e.g., `4_096` default when thinking enabled with larger default `max_tokens`, e.g., `8_192`/`16_384` capped by model limit); omit thinking only if `max_tokens <= 1_024 + headroom` with notice | `gateway/anthropic.rs`, `gateway/mod.rs` | `Low`/`Medium`/`High` × `None`/`1024`/`2048`/`32768` checking `budget >= 1024` and headroom | Slice 3.3 | Verify model `max_output_tokens` upper bound | **Ph3** |
| **C-07** | **V** `anthropic.rs:25-130`, `gemini.rs:39-70`, `convert.rs:100-126` | Separate `user` messages pushed per `Tool`/`User` turn; Anthropic doesn't order `tool_result` before `text`/`image` or enforce leading `user` | Shared helper `coalesce_consecutive_role` in adapters; Anthropic partitions `user` content so `tool_result` always precedes `text`/`image` and rejects/guards leading `assistant` after empty-message pruning | `gateway/anthropic.rs`, `gateway/gemini.rs` | 2-/3-way parallel tools, `Tool`+`User`, `User([Text,Image,ToolResult])`, empty-omitted middle turn, leading `Assistant` | Slice 3.3 | Zero impact on OpenAI Chat | **Ph3** |
| **C-08** | **R** `anthropic.rs:228-240, 273-281`, `events.rs:48-65`, `turn/stream/gateway.rs:133-145` (nuance: `turn/mod.rs:289-295` normalizes `""`→`"{}"` only for main loop) | `tool_use.input` in `content_block_start` ignored; zero-arg tools finalize to `""` | `AnthropicStreamDecoder` stores non-empty inline `input` as fallback if zero `input_json_delta`s arrive; `EventAccumulator::finalize` turns genuinely empty complete tool calls into `"{}"` (valid zero-arg), distinct from incomplete/malformed | `gateway/anthropic.rs`, `gateway/accumulate.rs` | Zero-arg w/ no deltas → `"{}"`; inline `{"a":1}` w/ no deltas; `input:{}` + deltas | Slice 3.2 → 3.3 | Preserves legitimate zero-arg tools | **Ph3** |
| **C-09** | **V** `gateway/mod.rs:271-273`, `events.rs:136-139`, `client/runner.rs:699-708` | `"[DONE]"` emits `Finish(FinishReason::Stop)` and overwrites prior `ToolCalls`/`Length`/`ContentFilter` | Replace with `NormalizedStreamEvent::StreamDone`; track `finish_reason: Option<FinishReason>` + `saw_done: bool`; never let `StreamDone` overwrite an explicit `FinishReason` | `gateway/mod.rs`, `gateway/accumulate.rs`, `transport/events.rs`, `client/runner.rs` | SSE `tool_calls`/`length`/`content_filter` → `usage` → `[DONE]` preserves real reason | Slice 3.1 → 3.2 | Internal enum update; check all matches | **Ph3** |
| **C-10** | **R** `openai_responses.rs:203-297` (`output_index` default `257`, hardcoded `Stop` at `284`, `failed`/`error` `286-294`, `_ => {}` `295`), `transport/stream.rs:149` | Only 5 events decoded; `response.incomplete` dropped; `Stop` hardcoded; missing `output_index` defaults to `0` | Stateful `ResponsesStreamDecoder` tracking `output_item.added`, `function_call_arguments.delta`/`.done`, `output_item.done`, `output_text.delta`/`.done`, `refusal.delta`/`.done`, `reasoning_text.delta`/`.done`, `reasoning_summary_part.*`, `created`/`in_progress`, `incomplete`, `completed`, `failed`, `error`; emit `ToolCalls` when FC emitted; never duplicate `.delta`+`.done` | `gateway/openai_responses.rs`, `gateway/decoder.rs` | Full realistic Responses SSE fixture, parallel FCs, `response.incomplete` (`max_output_tokens`, `content_filter`), repeated `.done` | Slice 3.2 → 3.3 | Missing `output_index` on known delta → `Protocol` error | **Ph3** |
| **C-11** | **V** `openai_responses.rs:116-129, 164-182`, `turn/stream/gateway.rs:94-115`, `apps/desktop/src/app/turn.rs:287` | Missing `store: false` / `include: ["reasoning.encrypted_content"]`; dead `continuation.json` write; `compile_request` combines full history + `previous_response_id` | Q1: emit `store: false` & capability-gated `include: ["reasoning.encrypted_content"]`; reject `options.continuation.is_some()` when full history is compiled; delete dead `continuation.json` write code (leave existing user files untouched); validate non-empty `item.id` | `gateway/openai_responses.rs`, `turn/stream/gateway.rs` | Compile asserts `store: false` + `include`; rejects full replay + `previous_response_id`; encrypted reasoning round-trip | Slice 3.3 | Does not touch user `continuation.json` files | **Ph3** |
| **C-12** | **R** `openai_responses.rs:247`, `gemini.rs:87, 206`, `anthropic.rs:92`, `convert.rs:74`, `batch.rs:80-81, 121-122, 175-176, 201-202`, `subagent/runner.rs:363-366` | Invalid/truncated JSON coerced to `{}`; MCP (`batch.rs:201-202`) & subagent (`runner.rs:363-366`) execute `{}`; `args.rs:27-55` properly rejects for `bash`/`update_plan` | Q5: introduce `NormalizedStreamEvent::ToolCallInvalidArgs` / `ToolCallArguments::{Parsed(Value), Invalid { raw, error }}` (bounded); preserve raw string in `convert.rs` & adapters; **never** substitute `{}` or execute invalid/truncated/`Length`-stopped calls; minimal guard in `batch.rs:201-202` and `subagent/runner.rs:363-366` | `gateway/{mod,accumulate,openai_responses,gemini,anthropic}.rs`, `transport/convert.rs`, `turn/tool/batch.rs`, `subagent/runner.rs` | Truncated JSON, non-object JSON (`"[]"`), `Length` + partial FC, MCP & subagent invalid args rejected | Slice 3.1 → 3.3 | Avoids executing dangerous empty-arg calls | **Ph3** |
| **C-13** | **V** `transport/convert.rs:28-34, 44-99, 105-110` | `openai_messages_to_canonical` drops images, `reasoning_content`/`reasoning_details`, non-string tool content, malformed `opaque_blocks`, tool calls missing `id`/`name` | Parse `image_url`/`image`/`input_image` (data URI → `Base64`, remote → `Url`, preserve `detail` in `extra`), `reasoning_content`/`reasoning` → `Reasoning`, `reasoning_details` → provider-scoped `OpaqueBlock`; return `ConversionResult { messages, diagnostics }` instead of silent drops | `gateway/transport/convert.rs` | Round-trip `convert.rs` → all 4 adapters for images (base64/URL/`detail`), reasoning, malformed opaque, non-string tool content | Slice 3.3 | Eliminates Stack A vs B vision divergence | **Ph3** |
| **C-14** | **V** `turn/stream/sse.rs:67-132`, `turn/mod.rs:255-260` | Legacy single-provider OpenAI Chat SSE ignores inline `{"error": ...}`, `finish_reason`, `refusal` | Q4 narrow safety fix: detect non-null inline `chunk["error"]` → `SseOutcome::Failed(redact_secrets(...))`; capture `finish_reason` (esp. `length`/`content_filter`); surface `refusal`; keep legacy architecture intact | `session/freehand/turn/stream/sse.rs` | Direct `run_freehand_turn` with pre-/post-delta inline error & `length` cutoff | Slice 3.4 | Minimal surgical diff; full retirement in Ph4/Ph6 | **Ph3** (narrow fix); retire **Ph6** |
| **C-15** | **V** `client/mod.rs:342-353`, `client/runner.rs:212-274, 699-708, 728-769`, `gateway/mod.rs:271-276` | `complete()` reuses streaming decoder, drops content, swallows invalid JSON, accepts literal `"[DONE]"` as `Stop` | Q5/Q7: strict JSON parse in `run_complete` (`GatewayError::Protocol` on invalid JSON / non-object / `"[DONE]"`), inline errors across all 4 shapes, `ProviderAdapter::decode_completion_json` → `CompletionResult` wrapping `GatewayOutcome` | `gateway/{mod,accumulate}.rs`, `gateway/client/{mod,runner}.rs`, all 4 adapters | Real non-streaming fixtures for all 4 providers; malformed JSON; `"[DONE]"`; truly unknown JSON → `Unrecognized` | Slice 3.2 → 3.4 | Preserves `GatewayOutcome` for `stream()` | **Ph3** |
| **C-16** | **R** (1) `openai_chat.rs:243-270`, `openai_responses.rs:301-322`, `anthropic.rs:322-343`, `gemini.rs:232-256`; (2) `convert.rs:141-171`; (3) `usage.rs:11-15`, `gateway.rs:148-156`, `usage_billing.rs:27-34`; (4) `usage_billing.rs:59-60`; (5) `usage_billing.rs:35, 44-50`, `migrations.rs:55-68`; (6) `gateway/mod.rs:110-129` | Mixed inclusive/exclusive provider usage; `merge_from` clobbers `raw_json`; lossy `UsageInfo`; Anthropic context window undercount; `total_tokens() > 0` drops 100% cache hits; `compute_cost_micros` ignores cache rates & `CostBasis` discarded; `billed_usage` lacks columns | **Per Q3 split cleanly:** **Ph3:** fix (1) mutually exclusive `NormalizedUsage` buckets + `Option<u64>` unknown-vs-zero semantics (§8), (3) non-lossy `UsageInfo` / direct `NormalizedUsage` carry-through, (4) Anthropic `context_input_tokens()` + `has_any_tokens()` gate, (6) `raw_json` deep-merge in `merge_from`. **Ph5:** fix (2) cache-rate pricing in `ModelPricing`/`compute_cost_micros` & (5) `billed_usage` schema (`cost_basis`, cache/reasoning cols, remove `f64` round-trip) | **Ph3:** `gateway/mod.rs`, all 4 adapters, `session/freehand/usage.rs`, `turn/stream/gateway.rs`, `turn/usage_billing.rs`. **Ph5:** `storage/billing/*`, `storage/db/migrations.rs` | Table-driven 4-provider normalization, `merge_from` `raw_json` preservation, 100% cache hit, unknown usage preserved as `None` | Slice 3.1 → 3.3 | Strict Q3 compliance: no DB migration in Ph3 | **Ph3** (norm) + **Ph5** (DB/pricing) |

### 3.2 Important Findings (I-01 through I-17)

| ID | Status & Verified Evidence | Root Cause | Remediation | Affected Modules | Tests | Order | Risk / Phase |
| --- | --- | --- | --- | --- | --- | --- | --- |
| **I-01** | **V** `openai_chat.rs:191`, `transport/stream.rs:165-221`, `client/runner.rs:733-748` | `delta.unwrap_or(choice)` misses `message`; `transport/stream.rs` ignores `application/json`; hybrid `message`+`delta` gap | Separate `decode_completion_json` (reads `choices[0].message`) from `decode_sse_json` (reads `choices[0].delta` strictly); remove `unwrap_or(choice)` & Phase 2 guard | `gateway/openai_chat.rs`, `client/runner.rs` | Non-streaming `chat.completion` + hybrid `message`+`delta` fixture | Slice 3.3 → 3.4 | **Ph3** |
| **I-02** | **V** `openai_responses.rs:192-299`, `client/runner.rs:240-248` | Inline error check ran only through `decode_sse_frame` which requires `type` | `openai_responses::decode_completion_json` checks `status == "failed"` and top-level non-null `error` even when `type` is absent | `gateway/openai_responses.rs`, `client/runner.rs` | Non-streaming `{id, status:"failed", error:{message}}` w/o `type` → `GatewayError::Inline` | Slice 3.3 → 3.4 | **Ph3** |
| **I-03** | **V** `openai_chat.rs:153-155`, `turn/stream/http.rs:56-59` | Hardcoded `"max_tokens"` | Add `#[serde(default)] max_tokens_field` / `uses_max_completion_tokens: bool` (conservative for OpenAI `o1`/`o3`/`o4`/`gpt-5`; keep `max_tokens` for generic/local compat) | `protocol/models/provider.rs`, `gateway/openai_chat.rs`, `turn/stream/http.rs` | `o3-mini`/`gpt-5` → `max_completion_tokens`; `gpt-4o`/custom → `max_tokens` | Slice 3.1 → 3.3 | **Ph3** (risk: verify proxy override) |
| **I-04** | **V** `provider.rs:14, 68-89, 104-114`, `discovery.rs:216-225` | `streaming` never read; `is_reasoning`/`is_o_series` miss `gpt-5`/`gemini-3`/`claude-4-*`/`claude-haiku-4`; `discovery.rs` skips `parallel_tool_calls`/`stream_usage` | Update `conservative_for`; derive `parallel_tool_calls` & `stream_usage` when `supported_parameters` explicitly enumerates them; gate `streaming` capability in `GatewayClient::stream` | `protocol/models/provider.rs`, `gateway/discovery.rs`, `gateway/client/mod.rs` | Unit matrix for `gpt-5`, `gemini-3`, `claude-haiku-4`, `streaming: false`, OpenRouter discovery params | Slice 3.1 | **Ph3** (avoid unverified claims — conservative defaults) |
| **I-05** | **V** `openai_chat.rs:159-167`, `turn/stream/http.rs:29-36, 64-74` | `openai_chat.rs` ignores `stream_reasoning`; `http.rs` ignores `stream_usage` & sends `reasoning_effort` when `gateway` is `None` | Align `stream_reasoning` gating in `openai_chat.rs` (decouple `thinking_enabled` vs UI `stream_reasoning` cleanly per §15 R3); gate `http.rs` `stream_options` on `capabilities.stream_usage` | `gateway/openai_chat.rs`, `turn/stream/http.rs` | `stream_reasoning: false` test; `capabilities.stream_usage: false` on `http.rs` | Slice 3.3 | **Ph3** |
| **I-06** | **V** `openai_chat.rs:76-112, 192-199` | Drops `Reasoning`/`Opaque` on replay; ignores OpenRouter `reasoning_details` | Capture `reasoning_details` as provider-scoped `OpaqueBlock`; replay `reasoning_content` when capability/provider requires it (`supports_reasoning_content_replay`) | `gateway/openai_chat.rs`, `protocol/models/provider.rs` | DeepSeek tool-loop replay; OpenRouter `reasoning_details` same-provider replay & cross-provider omission | Slice 3.3 | **Ph3** (never leak to incompatible provider) |
| **I-07** | **V** `turn/stream/http.rs:177-191`, `compaction.rs:31-45` | Strips `reasoning_content` from `state.transcript` and persists via `atomic_write_json` on disk | Q4 narrow safety fix: strip `reasoning_content` on the outbound JSON request copy for retry only; never mutate/write `transcript.json` on disk | `turn/stream/http.rs` | Retry strips wire payload while `transcript.json` retains `reasoning_content` byte-for-byte | Slice 3.4 | **Ph3** (protects active users now) |
| **I-08** | **V** `opaque.rs:176-179` | Validates Gemini `"thought"` as non-empty string instead of boolean `true` | Validate `payload.get("thought") == Some(&Value::Bool(true))` + string `"text"` | `protocol/messages/opaque.rs` | Valid/invalid Gemini `thought` opaque block unit tests | Slice 3.1 | **Ph3** |
| **I-09** | **V** `gateway/mod.rs:51-69`, `anthropic.rs:166-190` | No `ToolChoice` or `ResponseFormat` on `CompileOptions`; Anthropic thinking conflict unguarded | Add `Option<ToolChoice>` & `Option<ResponseFormat>` to `CompileOptions`; compile per provider; reject/error forced `tool_choice` (`any`/`tool`) when Anthropic `thinking` is enabled | `gateway/mod.rs`, all 4 adapters | Compile tests for all 4 providers + Anthropic forced `tool_choice` + `thinking` rejection | Slice 3.1 → 3.3 | **Ph3** |
| **I-10** | **V** `gemini.rs:112-151`, `gateway/mod.rs:293-303` | Raw JSON Schema sent in `parameters`; no `thinkingConfig` | Q6: add `supports_parameters_json_schema` (default `false`); otherwise strict OpenAPI-subset translator rejecting lossy/unsupported keywords with `CompileError::UnsupportedSchema`; emit `thinkingConfig` when reasoning enabled | `gateway/gemini.rs`, `protocol/models/provider.rs` | Schema with `$schema`/`additionalProperties`/`oneOf` (reject vs translate); `parametersJsonSchema` opt-in; `thinkingConfig` | Slice 3.1 → 3.3 | **Ph3** |
| **I-11** | **V** `openai_chat.rs:205-228`, `events.rs:48-66, 95-115`, `sse.rs:116-132` | Missing `index`→`0`; `events.rs` overwrites vs `sse.rs` appends `name`; `sse.rs` accepts `id: ""`; no duplicate-`id` guard | Position-based fallback within chunk when `index` absent; ignore empty `id`/`name`; deduplicate repeated identical `name`; reject duplicate `id` across distinct slots; align `sse.rs` hygiene | `gateway/{openai_chat,accumulate}.rs`, `turn/stream/sse.rs` | Parallel chunk w/ missing `index`, repeated `name`, trailing `id: ""`, duplicate `id` across indices | Slice 3.2 → 3.4 | **Ph3** |
| **I-12** | **R** `registry.rs:152-160, 212-222`, `subagent/request.rs:5-16`, `subagent/runner.rs:88-100` | No 64-char cap on MCP tool names; read-only subagent reuses host `bash` tool description | Implement deterministic collision-safe `ToolAliasMap` (`<= 64` chars, short hash suffix, Gemini leading-letter safe, reversible mapping, §7.3); dedicated read-only subagent `bash` description | `tool/tools/registry.rs`, `subagent/request.rs` | Long `>64` char MCP names, prefix collisions, leading-digit names, reverse-lookup round-trip, read-only desc | Slice 3.1 | **Ph3** |
| **I-13** | **V** `subagent/runner.rs:83-86, 178-184, 274-337`, `models/usage.rs:68-84`, `usage.rs:199-216` | Hardcodes `/chat/completions`, ignores per-model pricing, skips SQLite on absent usage, mislabels missing-count as `Provider`, drops `child.estimated` | Fix `UsageSource::Estimated` mislabel + `RunUsage::add_child_usage` `estimated` propagation now if trivial, OR carry full subagent migration + billing to Ph4/Ph5 (no subagent execution migration in Ph3 per scope!) | `subagent/runner.rs`, `models/usage.rs`, `usage.rs` | Subagent mock Anthropic/Gemini/Responses & billing tests in Ph4/Ph5 | Ph4 / Ph5 | **Ph4** (exec) + **Ph5** (billing) |
| **I-14** | **V** `openai_chat.rs:188-239`, `openai_responses.rs:203-297`, `anthropic.rs:302-310`, `gemini.rs:175-228` | Refusals & `promptFeedback.blockReason` ignored; `MALFORMED_FUNCTION_CALL`/`BLOCKLIST`/`PROHIBITED_CONTENT`/`SPII` → `Other` | Add `FinishReason::{Refusal, Incomplete, PauseTurn}` & `RefusalDelta(String)`; decode `delta.refusal`/`message.refusal`/`response.refusal.*`, Anthropic `"refusal"`/`"model_context_window_exceeded"`, Gemini `promptFeedback.blockReason` & full `finishReason` enum | `gateway/mod.rs`, all 4 adapters | Refusal & safety-block fixtures across all 4 providers (streaming + non-streaming) | Slice 3.1 → 3.3 | **Ph3** |
| **I-15** | **R** `transport/stream.rs:149, 200-217, 288-289`, `turn/stream/gateway.rs:68-159` | Clean EOF w/o terminal event returns `Ok(Stop)`; `run_gateway_stream` ignores `res.finish_reason` | Track `saw_finish`/`saw_done` in `StreamDecoder` + `EventAccumulator`; return `GatewayError::Stream` (premature EOF) / `Incomplete` on unexpected EOF; propagate `finish_reason` in `turn/stream/gateway.rs` (block tool execution on `Length`/`Incomplete`) | `gateway/{accumulate,decoder}.rs`, `transport/stream.rs`, `client/runner.rs`, `turn/stream/gateway.rs` | Stream closing after delta w/o terminal event → error/incomplete; `Length` stops tool exec | Slice 3.2 → 3.4 | **Ph3** |
| **I-16** | **V** `discovery.rs:51-57`, `client/mod.rs:118-137`, `client/runner.rs:94-112` | `discovery.rs` sends auth on `ManagedBackend` `/health`; `GatewayClient::probe` sends `Credential::None` | Document and reconcile before Ph4 migrates discovery (`backend/server.mjs` `/health` behavior check). Keep `GatewayClient::probe` unauthenticated in Ph3 | `gateway/discovery.rs`, `gateway/client/mod.rs` | Parity test once contract confirmed in Ph4 | Ph4 | **Ph4** (discovery migration) |
| **I-17** | **V** `turn/tool/batch.rs:53-58`, `turn/usage_billing.rs:162-167`, `convert.rs:45-93`, `turn/stream/gateway.rs:69-71`, `turn/mod.rs:255-263`, `transport/stream.rs:226-231` | (a) `transcript.json` separates `opaque_blocks` from `content`/`tool_calls`, losing interleaved block order; (b) cancelled/stalled streams drop partial usage | (a) Add optional ordered `canonical_blocks` (or preserve order in `CanonicalMessage` + `convert.rs` — §9); (b) ensure `transport/stream.rs` & `GatewayClient` surface partial usage on cancel/mid-stream error (billing persistence wiring in Ph4/Ph5) | **Ph3:** `gateway/client/runner.rs`, `transport/stream.rs`, `protocol/messages/` (partial-order field). **Ph4/Ph5:** `turn/mod.rs`, `usage_billing.rs` | Interleaved `[thinking1, text1, thinking2, tool_use]` order test; cancel-after-usage-frame test | Slice 3.3 / Ph4 | **Ph3** (decoder/IR) + **Ph4/Ph5** (persistence) |

### 3.3 Minor Findings (M-01..M-15), Footnote Sub-Findings (F-01..F-05) & New Edge Cases (E-01..E-03)

| ID | Status & Evidence | Remediation Summary | Phase |
| --- | --- | --- | --- |
| **M-01** | **V** `openai_chat.rs:179-186` | Guard `if let Some(err) = payload.get("error") && !err.is_null()` | **Ph3** |
| **M-02** | **V** `openai_chat.rs:188-239`, `gemini.rs:173-229` | Filter to `index == 0` (never merge multiple choices/candidates into one assistant turn) | **Ph3** |
| **M-03** | **V** `openai_responses.rs:197-200`, `anthropic.rs:209-211` | Prefer `payload.get("type")` over generic `event_name == Some("message")`; cross-check mismatched specific names | **Ph3** |
| **M-04** | **R** `config/agent/http.rs:85-102`, `gemini.rs:21-35`, `discovery.rs:17-29, 86-98` | Shared case-insensitive query/fragment-stripping URL normalizer (also handle `/v1alpha`, `/v1beta/openai`, `/responses`, `/anthropic` on `health_endpoint` & `discovery_endpoint`) | **Ph3** |
| **M-05** | **V** `gateway/mod.rs:297-300` | Filter `parameters` with `.filter(Value::is_object)` so explicit `null` never produces `input_schema: null` / `parameters: null` | **Ph3** |
| **M-06** | **R** `settings/freehand.rs:229`, `anthropic.rs:178-183` | Clamp Anthropic `temperature` to `0.0..=1.0` inside `anthropic::compile_request` | **Ph3** |
| **M-07** | **V** `provider.rs:98`, `anthropic.rs:38-39, 146-148` | Gate `cache_control` conservatively (configurable for Bifrost/proxies); omit `cache_control` if serialization fails instead of `Value::Null` | **Ph3** |
| **M-08** | **V** `openai_chat.rs:36-49` | Forward `detail` from `img.extra` onto `image_url.detail` | **Ph3** |
| **M-09** | **V** `openai_chat.rs:19-24` | Capability/host-scoped `developer` role (`api.openai.com` o-series/`gpt-5`), keeping `system` for compatible proxies | **Ph3** |
| **M-10** | **V** `anthropic.rs:197`, `blocks.rs:179` | Optional `anthropic-beta` header list on `CompileOptions`/target; structured `ToolResultBlock` content deferred unless needed (check R4) | **Ph3** (`beta`) / **Ph4+** (`content` blocks) |
| **M-11** | **V** `discovery.rs:115-156, 248-330` | Follow Gemini `nextPageToken` (bounded max pages) during discovery; pricing remains `None` (honest unknown) | **Ph3** (or **Ph4**) |
| **M-12** | **V** `turn/usage_billing.rs:152-171` | Persist `accum.reasoning` in `finish_without_tool_calls` matching `batch.rs:45-52` | **Ph4** |
| **M-13** | **V** `turn/usage_billing.rs:117-128` | Pass `served_provider_override` / `served_model_override` on estimated-usage fallback | **Ph5** (cost attribution) |
| **M-14** | **V** `turn/stream/gateway.rs:72-84`, `transcript/repair.rs:20-27` | Surface per-block `OmittedBlock` detail; deduplicate/drop orphan tool results in `repair.rs` | **Ph4** |
| **M-15** | **V** `anthropic.rs:28`, `gemini.rs:39`, `openai_responses.rs:24, 28-54`, `openai_chat.rs:31-74` | Document `options.system_prompt` boundary (reject or warn on stray `CanonicalRole::System` in `messages`); flush buffered text/image before `ToolResult` in `User` | **Ph3** |
| **F-01** | **V** `anthropic.rs:32-41, 86-88` | Skip empty text blocks in `anthropic::compile_request` (prevents HTTP 400) | **Ph3** |
| **F-02** | **V** `gemini.rs:45-54` | Explicit omission/error for unsupported `ImageSource::Url` (never silently drop) | **Ph3** |
| **F-03** | **V** `conversation.rs:163-194` | Strengthen `validate_replay`: check `ToolResultBlock.tool_name` mismatch (Q8), duplicate `ToolResult`, orphaned `ToolCall` (flag for final vs mid-flight), role checks where provider-strict | **Ph3** |
| **F-04** | **R** `transport/stream.rs:248-254` | Preserve `error.type`/`code`/`status` on inline error events; classify transient pre-delta inline `overloaded_error`/`rate_limit_error`/`RESOURCE_EXHAUSTED`/`UNAVAILABLE` as retryable | **Ph3** |
| **F-05** | **V** `compatibility.rs:197-202` | Prune `CanonicalMessage` entries whose `blocks` become empty after foreign opaque-block omission (prevents empty turns / broken alternation) | **Ph3** |
| **E-01** | **New** `gemini.rs:165-172` | Guard `if let Some(err) = payload.get("error") && !err.is_null()` (same bug as **M-01**) | **Ph3** |
| **E-02** | **New** `openai_chat.rs:101-108` | Omit assistant message when `text.is_empty() && tool_calls.is_empty()` and no replayable reasoning/opaque blocks remain | **Ph3** |
| **E-03** | **New** `transport/convert.rs:26-27` | Guard `if !text.is_empty()` on user string content (matches assistant at line `53`) | **Ph3** |

### 3.4 Informational Findings (N-01 through N-05)

| ID | Status & Evidence | Disposition |
| --- | --- | --- |
| **N-01** | **V** `turn/stream/gateway.rs:95-115`, `apps/desktop/src/app/turn.rs:287` | Delete dead `continuation.json` read-append-rewrite code in **Ph3** (per Q1); do **not** delete user files |
| **N-02** | **V** `gateway/mod.rs:9-11` | Preserve `#[allow(dead_code)] pub(crate) mod client;` until **Ph4** production wiring |
| **N-03** | **V** `client/runner.rs:699-707`, `transport/events.rs:70-145` | Resolved automatically by shared `gateway/accumulate.rs` in **Ph3** |
| **N-04** | **V** `config/agent/http.rs:253`, `client/http.rs:176`, `anthropic.rs:80, 180-197, 240-248`, `stream.rs:302-310` | Existing security/header/retry strengths — preserve unchanged and guard with regression tests |
| **N-05** | **R** `batch.rs:30-60, 73, 104-107, 241-244, 246-263, 273-276, 277-293, 344-351`, `extensions.rs:170-189`, `repair.rs:10-65`, `freehand/mod.rs:110` | **Mandatory Phase 4 carry-forward** (plus newly spotted duplicate `call.id` collision in `deferred_results: BTreeMap` and `extensions.rs:170-189` direct writes bypassing `deferred_results`). Do **not** fix in Ph3 |

---

## 4. Proposed Canonical IR and Provider Adapter Interfaces

### 4.1 Canonical Protocol Types (`crates/openagent-protocol/src/`)

```rust
// messages/blocks.rs — all structs keep #[serde(rename_all = "camelCase")] and #[serde(flatten, default)] extra
pub struct TextBlock {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,     // Q2: single owner for signed Gemini text parts (serde: "thoughtSignature" or explicit rename — see R2)
    #[serde(rename = "cache_control", default, skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<CacheControl>,
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

pub struct ToolCallBlock {
    pub id: ToolCallId,
    pub name: String,
    pub arguments: Value,                      // valid object for Parsed calls; Value::Null when Invalid
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_arguments: Option<String>,         // Q5: preserved verbatim when malformed/truncated (never coerced to {})
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thought_signature: Option<String>,     // Q2: single owner for signed Gemini functionCall parts
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,               // OpenAI Responses fc_... item id (distinct from call_id)
    #[serde(rename = "cache_control", default, skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<CacheControl>,
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}

pub struct ToolResultBlock {
    pub tool_call_id: ToolCallId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,             // Q8: optional declared function name (validate against matching ToolCall.name)
    pub content: String,
    #[serde(default)]
    pub is_error: bool,
    #[serde(rename = "cache_control", default, skip_serializing_if = "Option::is_none")]
    pub cache_control: Option<CacheControl>,
    #[serde(flatten, default)]
    pub extra: BTreeMap<String, Value>,
}
```

### 4.2 Provider Capability Flags (`models/provider.rs`)

Add with `#[serde(default)]` (conservative `false` for unverified flags — never assume support!):

```rust
pub struct ModelCapabilities {
    // existing 10 fields unchanged...
    #[serde(default)]
    pub uses_max_completion_tokens: bool,        // I-03: true only for verified OpenAI o1/o3/o4/gpt-5
    #[serde(default)]
    pub uses_developer_role: bool,               // M-09: true only for verified OpenAI o-series/gpt-5 on api.openai.com
    #[serde(default)]
    pub supports_reasoning_content_replay: bool, // I-06: true only for DeepSeek/explicitly-marked routes
    #[serde(default)]
    pub supports_parameters_json_schema: bool,   // Q6: false by default; opt-in only when verified supported
    #[serde(default)]
    pub structured_outputs: bool,                // I-09: JSON schema / response_format support
}
```

### 4.3 Gateway Adapter & Stateful Decoder Interfaces (`crates/openagent-runtime/src/gateway/`)

```rust
pub enum FinishReason {
    Stop,
    ToolCalls,
    Length,
    ContentFilter,
    Refusal,      // I-14: OpenAI refusal / Anthropic stop_reason: "refusal"
    Incomplete,   // C-10: OpenAI Responses response.incomplete (when reason unknown)
    PauseTurn,    // I-14: Anthropic stop_reason: "pause_turn"
    Other,
}

pub enum ToolChoice {
    Auto,
    None,
    Required,
    Named(String),
}

pub enum ResponseFormat {
    Text,
    JsonObject,
    JsonSchema { name: String, schema: Value, strict: bool },
}

pub struct CompileOptions {
    // existing fields +
    pub tool_choice: Option<ToolChoice>,
    pub response_format: Option<ResponseFormat>,
    pub anthropic_beta: Vec<String>,
    pub stateless_responses: bool, // defaults true per Q1
}

/// Errors produced strictly during request compilation (before any I/O).
pub enum CompileError {
    Replay(ReplayValidationError),
    UnresolvedToolName { tool_call_id: String },
    ToolNameMismatch { tool_call_id: String, expected: String, actual: String },
    UnsupportedSchema { tool_name: String, keyword: String, detail: String },
    ConflictingOptions(String), // e.g., Anthropic thinking + forced tool_choice, or full replay + previous_response_id
    InvalidToolDefinition { index: usize, reason: String },
    EmptyConversationAfterOmission,
}

/// Normalized streaming event (transport terminator strictly separated from semantic finish!).
pub enum NormalizedStreamEvent {
    TextDelta(String),
    ReasoningDelta(String),
    RefusalDelta(String),
    TextSignature { signature: String }, // Q2: attaches to active/last text block (Gemini)
    ToolCallDelta {
        index: usize,
        id: Option<String>,
        item_id: Option<String>,
        name: Option<String>,
        arguments_delta: String,
        thought_signature: Option<String>,
    },
    ToolCallComplete {
        index: usize,
        id: String,
        item_id: Option<String>,
        name: String,
        arguments: ToolCallArguments, // Parsed(Value) | InvalidRaw { raw, error }
        thought_signature: Option<String>,
    },
    OpaqueBlockComplete(OpaqueBlock),
    Usage(NormalizedUsage),
    Finish(FinishReason),
    StreamDone, // transport sentinel (e.g. [DONE], message_stop) — NEVER overwrites Finish!
    ContinuationUpdate { response_id: String },
    InlineError { code: Option<String>, kind: Option<String>, message: String, retryable_hint: bool },
    ExtensionEvent { name: String }, // Q5: unknown non-fatal extension event (never causes Protocol error)
}

/// Closed 4-variant stateful per-request stream decoder (zero heap trait objects).
pub(crate) enum StreamDecoder {
    OpenAiChat(openai_chat::ChatStreamDecoder),
    OpenAiResponses(openai_responses::ResponsesStreamDecoder),
    Anthropic(anthropic::AnthropicStreamDecoder),
    Gemini(gemini::GeminiStreamDecoder),
}

impl StreamDecoder {
    pub(crate) fn new(target: ProviderTarget, limits: &DecoderLimits) -> Self;
    pub(crate) fn push_frame(&mut self, event_name: Option<&str>, data: &str)
        -> Result<Vec<NormalizedStreamEvent>, GatewayError>;
    pub(crate) fn finish_stream(&mut self) -> Result<Vec<NormalizedStreamEvent>, GatewayError>;
}

impl ProviderAdapter {
    pub fn compile_checked(self, target: &ProviderTarget, messages: &[CanonicalMessage], options: &CompileOptions)
        -> Result<CompiledProviderRequest, CompileError>;

    pub(crate) fn decode_completion_json(self, target: &ProviderTarget, payload: &Value, limits: &DecoderLimits)
        -> Result<DecodedCompletionBody, GatewayError>;
}
```

> **Note:** Keep existing `decode_sse_frame` as a thin compatibility wrapper calling a fresh `StreamDecoder` only until legacy callers migrate in Phase 4, or switch `transport/stream.rs` straight to `StreamDecoder` inside Phase 3 (recommended — tiny 10-line change inside `gateway/transport/stream.rs` that immediately fixes C-03, C-05, C-08, C-09, C-10 for all Stack B traffic too).

---

## 5. Provider-Specific Decoder State Machines

All four decoders reject malformed JSON for **recognized** event payloads with `GatewayError::Protocol`, ignore unknown extension event types (emitting `ExtensionEvent` or debug log), enforce `DecoderLimits` (§10), and filter to choice/candidate index `0`.

### 5.1 OpenAI Chat Completions (`ChatStreamDecoder`)

```text
Start ──▶ Active ──(choice[0].finish_reason != null)──▶ Finished(reason)
             │                                                │
             ├──(choices: [], usage: {...})───────────────────┘  (usage allowed after finish)
             ├──(data: [DONE])──────────────────────────────────▶ Done (never overwrites Finished!)
             └──(payload.error != null)─────────────────────────▶ InlineError
```

- Tracks `saw_finish: Option<FinishReason>`, `saw_done: bool`, `tool_slots: BTreeMap<usize, SlotMeta>` (`id`, `name`, `seen_ids: HashSet<String>`).
- Choice filter: only `choice.index == 0`.
- Missing `tc.index`: positional `enumerate()` within the chunk; non-empty `id`/`name` updates only; repeated identical `name` is ignored (no `"bashbash"` doubling); duplicate `id` across distinct slots → `GatewayError::Protocol`.
- `payload["error"]`: ignored when `Value::Null`; non-null → `InlineError`.
- `finish_stream()`: if `saw_finish.is_none() && !saw_done` → premature EOF (`GatewayError::Stream`); if `saw_done && saw_finish.is_none()` → emit `Finish(FinishReason::Stop)`? No: emit warning/error if any partial output arrived without `finish_reason`, else `Incomplete`.
- `decode_completion_json`: strictly reads `choices[0].message` (`content`, `reasoning_content`/`reasoning`/`reasoning_details`, `refusal`, `tool_calls`), `id`, `finish_reason`, `usage`. Never uses `delta.unwrap_or(choice)`.

### 5.2 OpenAI Responses (`ResponsesStreamDecoder`)

```text
Start ──(response.created/in_progress)──▶ Active (captures response.id early)
  │
  ├── response.output_item.added(function_call) ─▶ register slot[output_index] = { item_id, call_id, name, args_buf, saw_delta: false }
  ├── response.function_call_arguments.delta    ─▶ append delta (bounded), saw_delta = true, emit ToolCallDelta
  ├── response.function_call_arguments.done     ─▶ reconcile with args_buf; emit ToolCallComplete ONCE (never duplicate!)
  ├── response.output_item.done(function_call)  ─▶ if !already_completed: emit ToolCallComplete; mark completed
  ├── response.output_item.done(reasoning)      ─▶ validate non-empty id; emit OpaqueBlockComplete (verbatim w/ encrypted_content)
  ├── response.output_text.delta / .done        ─▶ .done emits only if no prior .delta for that item/content_index
  ├── response.refusal.delta / .done            ─▶ emit RefusalDelta (same dedup rule)
  ├── response.reasoning_text.delta / .summary_text.delta ─▶ emit ReasoningDelta
  ├── response.completed                        ─▶ usage + id + Finish(if saw_fc { ToolCalls } else { Stop }) [idempotent]
  ├── response.incomplete                       ─▶ usage + id + Finish(mapped incomplete_details.reason) [idempotent]
  ├── response.failed / error                   ─▶ InlineError (with code, type, param)
  └── unknown "response.*" / ext event          ─▶ ExtensionEvent (non-fatal)
```

- Event kind resolution: `payload.get("type").or(event_name)` (ignores generic `"message"` shadowing — **M-03**).
- Missing `output_index` on known item/argument delta → `GatewayError::Protocol`.
- `finish_stream()`: if terminal event (`completed`/`incomplete`/`failed`) was never seen → `GatewayError::Stream` (premature EOF).
- `decode_completion_json`: checks top-level non-null `error` or `status == "failed"` **even without `type`**, parses `output[]` (`message`, `reasoning`, `function_call`), `id`, `status`, `incomplete_details`, `usage`.

### 5.3 Anthropic Messages (`AnthropicStreamDecoder`)

```text
Start ──(message_start)──▶ Active (captures message.id, initial usage [input + cache_read + cache_creation])
  │
  ├── content_block_start(thinking)          ─▶ active[index] = Thinking { text, sig, extra }
  ├── content_block_start(redacted_thinking) ─▶ emit OpaqueBlockComplete verbatim
  ├── content_block_start(text)              ─▶ if non-empty initial text, emit TextDelta
  ├── content_block_start(tool_use)          ─▶ active[index] = ToolUse { id, name, inline_input, saw_delta: false }; emit ToolCallDelta(id, name, "")
  ├── content_block_delta(text_delta)        ─▶ emit TextDelta
  ├── content_block_delta(thinking_delta)    ─▶ append to active[index].text (bounded) + emit ReasoningDelta
  ├── content_block_delta(signature_delta)   ─▶ append to active[index].sig (bounded)
  ├── content_block_delta(input_json_delta)  ─▶ mark saw_delta = true; emit ToolCallDelta(partial_json)
  ├── content_block_stop(index)              ─▶ Thinking: emit OpaqueBlockComplete({type:"thinking", thinking, signature, ...})
  │                                             ToolUse: if !saw_delta && inline_input non-empty => emit ToolCallComplete(inline_input)
  ├── message_delta                          ─▶ merge usage (preserving message_start fields!); map stop_reason → Finish(reason)
  ├── message_stop                           ─▶ emit StreamDone (never overwrites Finish!)
  ├── ping                                   ─▶ ignored (transport keepalive)
  ├── error                                  ─▶ InlineError (with error.type + retryable_hint for overloaded/rate_limit)
  └── unknown event                          ─▶ ExtensionEvent (non-fatal)
```

- Maps all 7 `stop_reason` values: `end_turn` / `stop_sequence` → `Stop`, `tool_use` → `ToolCalls`, `max_tokens` / `model_context_window_exceeded` → `Length`, `refusal` → `Refusal`, `pause_turn` → `PauseTurn`, unknown → `Other`.
- `finish_stream()`: unclosed `Thinking`/`ToolUse` block at EOF → `GatewayError::Stream` (incomplete block; never emit corrupt/unsigned `thinking` block or execute unclosed `tool_use`!).
- `decode_completion_json`: validates `type == "message"`, decodes `content[]` in exact order (`thinking`, `redacted_thinking`, `text`, `tool_use`), `id`, `stop_reason`, `usage`.

### 5.4 Gemini Native (`GeminiStreamDecoder`)

```text
Start ──(candidates[0].content.parts[])──▶ Active
  │  for each part in candidates[0]:
  │    - thought == true              ─▶ ReasoningDelta(text) [+ OpaqueBlock if thoughtSignature present, NO duplicate text!]
  │    - text (non-thought)           ─▶ TextDelta(text) + optional TextSignature(sig) [Q2: single owner, NO duplicate part!]
  │    - functionCall                 ─▶ id = fc.id OR monotonic turn-unique ID; index = next_fc_index++;
  │                                      emit ToolCallComplete { index, id, name, args (validate object!), thought_signature: sig }
  ├── candidates[0].finishReason      ─▶ map STOP (→ ToolCalls if saw_fc else Stop), MAX_TOKENS → Length,
  │                                      SAFETY/RECITATION/BLOCKLIST/PROHIBITED_CONTENT/SPII/IMAGE_SAFETY → ContentFilter,
  │                                      MALFORMED_FUNCTION_CALL/UNEXPECTED_TOOL_CALL → InlineError (or Refusal/Other per policy),
  │                                      FINISH_REASON_UNSPECIFIED → ignore until real reason
  ├── promptFeedback.blockReason      ─▶ (if != BLOCK_REASON_UNSPECIFIED) Finish(ContentFilter) + InlineError diagnostic
  ├── usageMetadata                   ─▶ normalized mutually exclusive buckets (input - cached, output + thoughts!)
  └── payload.error (non-null!)       ─▶ InlineError (with code, status, retryable_hint for UNAVAILABLE/RESOURCE_EXHAUSTED)
```

- `finish_stream()`: if zero `finishReason` and zero `promptFeedback.blockReason` were received → `GatewayError::Stream` (premature EOF).
- `decode_completion_json`: shares the exact same part/finish/promptFeedback/usage logic, rejecting non-object/non-Gemini JSON as `Unrecognized`.

---

## 6. Streaming and Non-Streaming Completion Contracts (Q7)

| Aspect | `GatewayClient::stream()` | `GatewayClient::complete()` |
| --- | --- | --- |
| Return type | `Result<GatewayOutcome, GatewayError>` | `Result<CompletionOutcome, GatewayError>` |
| `DecodedCompletion::Normalized` payload | N/A (events delivered incrementally via bounded channel) | `CompletionResult` (wraps `outcome: GatewayOutcome` + `text`, `reasoning`, `tool_calls`, `opaque_blocks`, `refusal`, `provider_metadata`) |
| `DecodedCompletion::Unrecognized` | N/A | Valid HTTP 2xx JSON that doesn't match any recognized completion shape for `target.api_kind` (never malformed JSON or `"[DONE]"`) |
| Unbounded accumulation? | **No** — `StreamDecoder` holds only active in-progress block(s)/slot metadata; transport folds metadata into `GatewayOutcome` only | **No** — bounded by `max_complete_body_bytes` (8 MiB) AND `DecoderLimits` (§10) |
| Terminal ordering | `event_tx` dropped **before** `terminal_tx.send(...)` (Phase 2 §8.2 preserved) | Single terminal `Result` |
| Shared primitives | `StreamDecoder`, `NormalizedStreamEvent`, `NormalizedUsage::merge_from`, `ToolCallArguments` | `decode_completion_json` → emits `Vec<NormalizedStreamEvent>` → folded by `EventAccumulator` into `CompletionResult` |
| Literal `"[DONE]"` / invalid JSON | `"[DONE]"` emits `StreamDone`; corrupt known frame → `GatewayError::Protocol` | Always `Err(GatewayError::Protocol)` |

```rust
pub(crate) struct CompletedToolCall {
    pub(crate) index: usize,
    pub(crate) id: String,
    pub(crate) item_id: Option<String>,
    pub(crate) name: String,
    pub(crate) arguments: ToolCallArguments, // Parsed(Value) | InvalidRaw { raw: String, error: String }
    pub(crate) thought_signature: Option<String>,
}

pub(crate) struct CompletionResult {
    pub(crate) outcome: GatewayOutcome, // finish_reason, usage, response_id, omitted_blocks, bytes_received
    pub(crate) text: String,
    pub(crate) reasoning: String,
    pub(crate) tool_calls: Vec<CompletedToolCall>,
    pub(crate) opaque_blocks: Vec<OpaqueBlock>,
    pub(crate) refusal: Option<String>,
    pub(crate) provider_metadata: Option<serde_json::Value>,
}
```

---

## 7. Tool-Call and Conversation-Replay Invariants

### 7.1 Tool-Call Identity, Assembly, Validation, and Execution Safety

1. **Unambiguous IDs:** Real provider IDs (`call_...`, `toolu_...`, `fc.id`) preserved verbatim. Synthetic IDs (Gemini when `fc.id` absent) are turn- and conversation-unique via monotonic seed passed to `StreamDecoder`. Duplicate `id`s across distinct slots in one turn → `GatewayError::Protocol`. Duplicate `id`s across turns → `ReplayValidationError::DuplicateToolCallId`.
2. **Legitimate zero-arg vs malformed/incomplete:**
   - Zero-arg tool (`tool_use` with no `input_json_delta` and empty/absent `input`, or `functionCall` with absent `args`, or Chat Completions with `arguments: ""` on a clean `FinishReason::ToolCalls`): normalized to `ToolCallArguments::Parsed(json!({}))`.
   - Invalid JSON, non-object JSON (`"[]"`, `"42"`, `"null"`), unclosed block at EOF, or `FinishReason::{Length, Incomplete}`: `ToolCallArguments::InvalidRaw { raw, error }` — **never** coerced to `{}` and **never** executed.
3. **Result association (Q8):** `validate_replay` checks:
   - Every `ToolResult` matches a preceding `ToolCall`.
   - If `ToolResult.tool_name` is `Some(n)`, it **must** equal `ToolCall.name` (else `ToolNameMismatch`).
   - Duplicate `ToolResult` for the same `tool_call_id` rejected.
   - `gemini::compile_request` uses `tr.tool_name` → lookup map `tc.id -> tc.name` → `CompileError::UnresolvedToolName`. **Never** emits `tool_call_id` as `functionResponse.name`.

### 7.2 Turn Coalescing & Replay Invariants

- **Anthropic:** strict `user`/`assistant` alternation; leading message must be `user`; all consecutive `Tool` (and adjacent `User`) entries merge into one `user` message; inside every `user` message, all `tool_result` blocks **precede** `text`/`image` blocks; empty text blocks stripped; empty messages pruned *before* coalescing; `thinking` + `redacted_thinking` blocks replayed unmodified in exact order.
- **Gemini:** all consecutive `Tool` entries merge into one `user` content entry of `functionResponse` parts; signed `text`/`functionCall` parts emitted **once** with `thoughtSignature` attached to that exact part; `OpaqueBlock` used only for pure `thought: true` / detached signatures.
- **OpenAI Chat:** `assistant` with `tool_calls` and empty text emits `content: null`; `assistant` with zero text/tool_calls/replayable-reasoning omitted (fixes **E-02**); `role: "tool"` messages stay consecutive immediately after `assistant.tool_calls`; `reasoning_content` / `reasoning_details` replayed only when provider/capability allows.
- **OpenAI Responses:** `store: false`, `include: ["reasoning.encrypted_content"]` (when reasoning capable), full canonical `input` replay, never combined with `previous_response_id`; reasoning `OpaqueBlock`s require non-empty `id` and replay verbatim.

### 7.3 Deterministic Collision-Safe MCP & Subagent Tool Alias Map (`I-12`)

```rust
pub(crate) struct ToolAliasMap {
    forward: HashMap<String, String>, // original_name -> wire_name (<= 64 chars, ^[a-zA-Z_][a-zA-Z0-9_-]{0,63}$)
    reverse: HashMap<String, String>, // wire_name -> original_name
}
```

- Core tools (`bash`, `update_plan`, `spawn_subagent`, `load_skill`) pass through unchanged.
- Names violating length (`> 64`), character class, or Gemini leading-letter constraint are deterministically shortened to `<sanitized_prefix>_<8-hex-sha256>`, checking `reverse` for collision and extending hash slice if needed.
- On decode, wire tool names resolve back through `reverse` to the exact canonical/MCP name before persistence or dispatch.
- Read-only subagent `bash` receives a dedicated read-only tool description (no longer claims "current OS user permissions").

---

## 8. Usage Normalization Contract (Q3 — No DB/Pricing Redesign in Phase 3)

### 8.1 Mutually Exclusive Canonical Buckets

```rust
pub struct NormalizedUsage {
    /// Uncached billable input tokens (excludes cached reads & cache writes).
    /// `None` when provider did not report input tokens (preserves unknown ≠ 0!).
    pub input_tokens: Option<u64>,
    /// Tokens served from prompt cache (read).
    pub cached_read_tokens: Option<u64>,
    /// Tokens written into prompt cache (Anthropic cache_creation_input_tokens).
    pub cache_write_tokens: Option<u64>,
    /// Billable output tokens INCLUDING reasoning tokens when billed at output rate.
    pub output_tokens: Option<u64>,
    /// Informational subset: reasoning/thinking tokens (never added twice to billable output!).
    pub reasoning_tokens: Option<u64>,
    /// Provider-reported total tokens if supplied verbatim.
    pub total_tokens_reported: Option<u64>,
    /// Merged raw JSON audit object across all usage frames (e.g. Anthropic message_start + message_delta).
    pub raw_json: serde_json::Value,
}
```

| Provider | Raw Input Includes Cache? | Raw Output Includes Reasoning? | `input_tokens` (uncached) | `cached_read_tokens` | `cache_write_tokens` | `output_tokens` (billable) | `reasoning_tokens` (info subset) | `context_input_tokens()` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **OpenAI Chat** | **Yes** | **Yes** | `prompt.saturating_sub(cached)` | `prompt_tokens_details.cached_tokens` | `None` | `completion` | `completion_tokens_details.reasoning_tokens` | `input + cached_read` |
| **OpenAI Responses** | **Yes** | **Yes** | `input.saturating_sub(cached)` | `input_tokens_details.cached_tokens` | `None` | `output` | `output_tokens_details.reasoning_tokens` | `input + cached_read` |
| **Anthropic Messages** | **No** | N/A | `input_tokens` | `cache_read_input_tokens` | `cache_creation_input_tokens` | `output_tokens` | `None` | `input + cached_read + cache_write` |
| **Gemini `usageMetadata`** | **Yes** | **No** (`thoughtsTokenCount` separate) | `prompt.saturating_sub(cached)` | `cachedContentTokenCount` | `None` | `candidates.saturating_add(thoughts)` | `thoughtsTokenCount` | `input + cached_read` |

### 8.2 Merge & Unknown Semantics

- **`merge_from(&mut self, other: &Self)`:**
  - `Some(v)` updates the field (for Anthropic `message_delta`, `output_tokens` is cumulative so last `Some(v)` wins; absent `input_tokens`/`cache_*` in `message_delta` remain `None` and **do not** overwrite `message_start` values).
  - **`raw_json` deep-merge:** when both `self.raw_json` and `other.raw_json` are JSON objects, insert/overwrite only keys present in `other` — preserving `message_start`'s `input_tokens`, `cache_read_input_tokens`, and `cache_creation_input_tokens` alongside `message_delta`'s `output_tokens`.
- **`has_any_tokens()`:** returns `true` if **any** of `input_tokens`, `cached_read_tokens`, `cache_write_tokens`, `output_tokens`, `reasoning_tokens` is `Some(_)` (fixes dropping 100%-cache-hit Anthropic turns!).
- **`UsageInfo`** (legacy `session/freehand/usage.rs`) extended with `cache_write: Option<u64>`, `reasoning: Option<u64>`, preserving `Option` unknown semantics.
- **Deferred to Phase 5 (strict Q3 boundary):** SQLite `billed_usage` columns, `ModelPricing` cache-read/write rates, `CostBasis::MissingPricingExplicitZero` persistence, `f64`→`i64` micro-dollar cleanup, and fallback-target estimated attribution (**M-13**).

---

## 9. Backward Compatibility Strategy

1. **Existing serialized conversations & `transcript.json`:**
   - Every new field on `TextBlock`, `ToolCallBlock`, and `ToolResultBlock` carries `#[serde(default, skip_serializing_if = "Option::is_none")]`. Existing snapshots deserialize identically with `None`.
   - Legacy Gemini `OpaqueBlock`s stored under `block_type: "thought_signature"` with camelCase `"thoughtSignature"` continue to validate after **C-01**; on replay, if a legacy `OpaqueBlock` duplicates a sibling `Text`/`ToolCall` block, `gemini::compile_request` deduplicates cleanly by payload match while newly decoded responses use direct block ownership (Q2).
   - Legacy `ToolResultBlock`s without `tool_name` resolve via the preceding `ToolCall.id -> name` lookup map (Q8).
2. **Existing `store.json`:**
   - Every new `ModelCapabilities` flag uses `#[serde(default)]` (`false` = conservative safe default; never assumes unverified capability).
3. **Existing user files:**
   - `continuation.json` files already on disk are **never deleted** (Q1). Only the dead writer in `turn/stream/gateway.rs:95-115` is removed.
4. **Legacy execution compatibility:**
   - `turn/stream/http.rs` and `turn/stream/sse.rs` keep their architecture and signatures; only the two Q4 safety fixes land.
   - `GatewayClient` stays `pub(crate)` with `#[allow(dead_code)]` at `gateway/mod.rs:9-11`.
   - Rollback of Phase 3 reverts cleanly without any SQLite, `store.json`, credential, or transcript format migration.

---

## 10. Security, Concurrency, and Bounded-Memory Analysis

### 10.1 Bounded Decoder & Accumulator Limits (Extends `GatewayLimits`)

Add `DecoderLimits` (embedded in `GatewayLimits` and validated in `GatewayLimits::validate()` alongside Phase 2's existing 9 `usize` limits):

| Field | Default | Protects Against | Violation Outcome |
| --- | --- | --- | --- |
| `max_tool_call_slots` | `128` | Unbounded `BTreeMap` growth from fake tool indices | `GatewayError::Protocol` |
| `max_tool_args_bytes_per_call` | `2 * 1024 * 1024` (2 MiB) | Huge fragmented tool-call JSON buffer | `GatewayError::Protocol` |
| `max_tool_args_bytes_total` | `8 * 1024 * 1024` (8 MiB) | Aggregate tool-args amplification across parallel calls | `GatewayError::Protocol` |
| `max_reasoning_buffer_bytes` | `2 * 1024 * 1024` (2 MiB) | Unbounded Anthropic `thinking` + `signature_delta` accumulation | `GatewayError::Protocol` |
| `max_opaque_blocks` | `128` | Unbounded opaque block list in `complete()` / decoder | `GatewayError::Protocol` |
| `max_opaque_metadata_bytes` | `4 * 1024 * 1024` (4 MiB) | Oversized `encrypted_content` / `signature` / `thoughtSignature` | `GatewayError::Protocol` |
| `max_completion_text_bytes` | `8 * 1024 * 1024` (8 MiB) | Oversized assembled text/reasoning/refusal in `complete()` | `GatewayError::Protocol` |

*(All values configurable in tests so cap breaches can be verified with tiny limits in milliseconds.)*

### 10.2 Security & Phase 2 Guarantees Preserved

- **Credential security:** No changes to `apply_auth_async`, `CREDENTIAL_HEADER_DENYLIST`, `Policy::none()`, `retry::never()`, endpoint/origin validation, `BearerToken` / `RedactedMessage`, or `BIFROST_VIRTUAL_KEY` loopback-only fallback.
- **No cross-provider metadata leakage:** `ProviderCompatibility::none()` remains the default; `thought_signature`, `encrypted_content`, `thinking` signatures, and `reasoning_details` are **never** emitted to a different `(provider_id, api_kind)`.
- **No untrusted prompt injection:** `convert.rs` continues stripping `system`/`developer` roles from stored transcripts; `CanonicalRole::System` inside `messages` is never promoted to system instructions.
- **Cancellation, admission, deadlines & backpressure:** `StreamDecoder` is purely synchronous and allocation-bounded inside the existing `run_stream` / `run_complete` task. It performs zero I/O, zero sleeps, and zero locks — so Phase 2's `CancelToken` multi-waiter precedence (`Cancelled > Shutdown > SinkClosed`), `ByteBudget` + `EventTicket`, two-stage `Admission` (8/32), and `first_byte`/`idle`/`overall` deadlines remain strictly unchanged.
- **No retry after output:** `emitted_any_output` remains tracked before any retry/fallback decision; `GatewayError::Protocol` is non-retryable. Transient pre-delta inline errors (`overloaded_error`, `rate_limit_error`, `UNAVAILABLE`, `RESOURCE_EXHAUSTED`) retry *only* when `!emitted_any_output`.
- **Workspace invariants:** Zero `unsafe`, strict Clippy (`unwrap_used`/`expect_used`/`panic` denied), `pub(crate)` isolation, and file-size guardrails (`< 800` lines per file — split `decoder.rs` / `accumulate.rs` cleanly).

---

## 11. Complete Provider Contract-Test Matrix

Store realistic redacted wire fixtures under `crates/openagent-runtime/src/gateway/tests/fixtures/{openai_chat,openai_responses,anthropic,gemini}/`. **Note:** Passing mock fixtures verifies wire-protocol contract conformance only — it does **not** prove live provider or Bifrost deployment compatibility (which requires opt-in live verification).

| Test Scenario | OpenAI Chat | OpenAI Responses | Anthropic | Gemini |
| --- | :---: | :---: | :---: | :---: |
| Golden compile (system, roles, tools, params, caps) | ✓ | ✓ | ✓ | ✓ |
| `max_completion_tokens` / `developer` role / `gpt-5` / `gemini-3` / `claude-4` | ✓ | ✓ | ✓ | ✓ |
| Thinking budget headroom (`Low`/`Medium`/`High` × `None`/`1024`/`2048`/`32768`) | — | — | ✓ | ✓ (`thinkingConfig`) |
| Multimodal images via `convert.rs` (base64, URL, `detail`, empty user text E-03) | ✓ | ✓ | ✓ | ✓ (URL omit/err) |
| Signed/encrypted reasoning round-trip (`thinking`+`sig`, `redacted_thinking`, `encrypted_content`, `thoughtSignature`, `reasoning_details`) | ✓ | ✓ | ✓ | ✓ (single part, no dup!) |
| Parallel tool calls (multi-chunk, fragmented args, missing `index`, repeated `name`, duplicate `id`, zero-arg, inline `input`) | ✓ | ✓ (`.delta`/`.done` dedup) | ✓ | ✓ (multi-chunk + cross-turn + real `fc.id`) |
| Tool-result coalescing, ordering (`tool_result` before `text`/`image`), leading `user`, `tool_name` match/mismatch/unresolved (Q8) | ✓ | ✓ | ✓ | ✓ (`name == fn`) |
| Malformed/truncated args + `Length` cutoff (never coerced/executed, incl. MCP & subagent) | ✓ | ✓ | ✓ | ✓ |
| `tool_choice` + `parallel_tool_calls` + structured outputs + Anthropic thinking conflict | ✓ | ✓ | ✓ | ✓ (Q6 reject vs `parametersJsonSchema`) |
| Finish reasons (`stop`, `tool_calls`, `length`, `content_filter`, `refusal`, `incomplete`, `pause_turn`, `MALFORMED_FUNCTION_CALL`, `promptFeedback`) + `[DONE]`/`message_stop` non-overwrite | ✓ | ✓ | ✓ | ✓ |
| Non-streaming `complete()` real payloads + `Unrecognized` for unknown JSON + `Protocol` for bad JSON/`"[DONE]"` | ✓ | ✓ | ✓ | ✓ |
| Inline errors (with/without `type`, `"error": null` M-01/E-01, transient pre-delta retryable hint) | ✓ | ✓ | ✓ | ✓ |
| Premature EOF without terminal event / unclosed block | ✓ | ✓ | ✓ | ✓ |
| Usage normalization (mutually exclusive buckets, `merge_from` `raw_json` deep-merge, 100% cache hit, unknown `None`) | ✓ | ✓ | ✓ | ✓ |
| Multi-choice/candidate index `0` filtering (M-02) & `event: message` shadowing (M-03) | ✓ | ✓ | ✓ | ✓ |
| Cross-provider replay switch (A → B → A) + empty-message pruning (F-05/E-02) + unmutated history | ✓ | ✓ | ✓ | ✓ |
| URL normalization (`/v1`, `/v1alpha`, `/v1beta`, `/v1beta/openai`, `/anthropic`, `/responses`, `?query`, `#fragment`) | ✓ | ✓ | ✓ | ✓ |
| `ToolAliasMap` (`>64` chars, collisions, leading-digit, reverse map) & read-only subagent `bash` desc | ✓ | ✓ | ✓ | ✓ |
| Bounded `DecoderLimits` cap breaches (`max_tool_call_slots`, `args`, `reasoning`, `opaque`, `text`) | ✓ | ✓ | ✓ | ✓ |
| Legacy Q4 tests: `sse.rs` inline error + `finish_reason`, `http.rs` non-mutating `reasoning_content` strip | ✓ | — | — | — |
| Bifrost header/path matrix (`x-bf-vk`, `Bearer`, `x-api-key`, `x-goog-api-key`) + **opt-in `#[ignore]` live smoke tests** | ✓ | ✓ | ✓ | ✓ |

*(Also update the 9 existing false-positive tests identified in Investigation §8.1: `adapters.rs:9-48, 51-106, 113-173`, `stream.rs:16-30`, `ops.rs:207-230`, `ops_security.rs:477-540`, `core_loop.rs:268-329`, `streaming.rs:1-252`.)*

---

## 12. Proposed Implementation Dependency Graph

```text
Slice 3.1: Canonical IR, Validation, Capabilities & Tool Alias Map
  ├─ protocol/messages/{blocks,opaque,conversation,compatibility}.rs   (Q2, Q5, Q8, C-01, C-02, I-08, F-03, F-05)
  ├─ protocol/models/provider.rs                                       (I-03, I-04, Q6, M-07, M-09)
  ├─ gateway/mod.rs                                                    (FinishReason, ToolChoice, ResponseFormat, StreamDone, NormalizedUsage, M-05)
  ├─ gateway/client/limits.rs                                          (DecoderLimits)
  ├─ gateway/url.rs (shared normalizer)                                (M-04)
  └─ tool/tools/registry.rs + subagent/request.rs                      (ToolAliasMap I-12, read-only bash desc)
          │
          ▼
Slice 3.2: Shared EventAccumulator & Stateful StreamDecoder Skeleton
  ├─ gateway/accumulate.rs                                             (C-08, C-09, C-12, C-15, C-16 merge_from, I-15, N-03)
  └─ gateway/decoder.rs                                                (closed 4-variant StreamDecoder enum + DecoderLimits)
          │
          ├─────────────────────┬─────────────────────┬─────────────────────┐
          ▼                     ▼                     ▼                     ▼
Slice 3.3a: gemini.rs   Slice 3.3b: anthropic.rs  Slice 3.3c: openai_chat.rs  Slice 3.3d: openai_responses.rs
(C-01..04, C-07, C-12,  (C-05..08, C-12, I-09,   (C-09, C-12, I-01, I-03,    (C-10..12, I-02, I-09,
 C-16, I-10, I-14, E-01) C-16, I-14, F-01, M-06)  I-05..06, I-11, M-01..02)   I-14, M-03, Q1)
          │                     │                     │                     │
          └─────────────────────┴──────────┬──────────┴─────────────────────┘
                                           ▼
Slice 3.3e: transport/convert.rs + transport/stream.rs + discovery.rs
  (C-13, E-03, F-04, M-04, M-11, switch transport/stream.rs to StreamDecoder + EventAccumulator)
                                           │
          ┌────────────────────────────────┴────────────────────────────────┐
          ▼                                                                 ▼
Slice 3.4: GatewayClient::complete() + Narrow Legacy Q4 Fixes          Slice 3.5: Fixtures & Contract Tests
  ├─ client/{mod,runner}.rs (CompletionResult, strict JSON, C-15)      ├─ tests/fixtures/{4 providers}
  ├─ turn/stream/gateway.rs (delete dead continuation.json N-01)       ├─ replace false-positive tests
  ├─ turn/stream/{sse,http}.rs (Q4: C-14, I-07, I-11, I-05)            ├─ cross-provider, cap, usage & Q4 tests
  ├─ turn/tool/batch.rs:201-202 + subagent/runner.rs:363-366 (C-12)    └─ guardrails, clippy, fmt, cargo test
  └─ session/freehand/usage.rs + turn/usage_billing.rs (Q3 usage only)
```

*(Slices 3.3a–3.3d are strictly independent and can be authored/reviewed in parallel after 3.1 + 3.2 land.)*

---

## 13. Measurable Phase 3 Acceptance Criteria

1. **All 4 adapters pass golden compile + streaming + non-streaming fixtures** covering every checked cell in §11.
2. **Zero replay crashes / duplicates:** Gemini `thoughtSignature` (text & FC) + `thought: true` round-trip through `validate_replay` with `parts.len() == 1`; Anthropic `thinking` + `signature_delta` + `redacted_thinking` round-trip verbatim; OpenAI Responses `encrypted_content` replays statelessly (`store: false`, `include: ["reasoning.encrypted_content"]`).
3. **Tool-call safety:** Gemini `functionResponse.name` == declared `functionCall.name` (mismatch & unresolved fail explicitly); parallel calls across chunks & turns produce unique IDs; zero-arg tools produce `"{}"`; malformed/truncated/`Length` tool args stay `InvalidRaw` and **never** execute (including MCP & subagent paths).
4. **Terminal & EOF invariants:** `[DONE]` and `message_stop` never overwrite `ToolCalls`/`Length`/`ContentFilter`/`Refusal`/`Incomplete`; premature EOF / unclosed block yields `GatewayError::Stream`; repeated terminal events never duplicate tool calls or arguments; multi-choice/candidate responses emit only index `0`.
5. **Usage normalization (Q3):** Table-driven tests verify mutually exclusive buckets across all 4 providers, `merge_from` preserves `message_start` keys in `raw_json`, 100% cache-hit frames pass `has_any_tokens()`, unknown fields stay `None`, and Anthropic `context_input_tokens()` includes cached read + write tokens. Zero SQLite migration files touched.
6. **`GatewayClient::complete()` (Q7):** Returns `DecodedCompletion::Normalized(CompletionResult)` for all 4 real non-streaming provider payloads, `Unrecognized` for truly unknown HTTP 200 JSON, and `GatewayError::Protocol` for malformed JSON / non-object / literal `"[DONE]"`. `stream()` still returns `GatewayOutcome` without unbounded accumulation.
7. **Bounded memory & Phase 2 preservation:** Unit tests trigger every `DecoderLimits` cap (`max_tool_call_slots`, `args`, `reasoning`, `opaque`, `text`) returning `GatewayError::Protocol`. All existing Phase 2 cancellation, admission, deadline, redirect, and redaction tests pass unmodified.
8. **Legacy safety (Q4):** `sse.rs` fails on inline HTTP 200 `{"error": ...}` and reports `length`/`content_filter`; `http.rs` strips `reasoning_content` outbound without modifying `transcript.json` on disk; dead `continuation.json` write code is gone while existing user files are untouched.
9. **Repo gates:** `cargo test -j 1 --workspace -- --test-threads=1`, `cargo clippy -j 1 --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`, and `powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1` all pass with zero warnings.
10. **Honest verification label:** Report clearly separates mock/fixture-verified protocol contracts from unexecuted/live Bifrost or cloud provider checks.

---

## 14. Explicit Phase 4 and Phase 5 Carry-Forward Requirements

### Phase 4 — Execution Migration & UI Pump
1. **Mandatory `batch.rs` transcript-fidelity regression (`N-05`):** Persist completed/denied `deferred_results` before cancellation returns `BatchOutcome::Stop` (`batch.rs:73, 104-107, 241-244, 273-276, 344-351`) **and** fix `PolicyRevoked`/`LeaseConflict` direct writes (`batch.rs:246-263, 277-293`, `extensions.rs:170-189`) plus duplicate `call.id` collision in `deferred_results: BTreeMap`. Synthesize `INTERRUPTED_TOOL_RESULT` (`freehand/mod.rs:110`) only for genuinely unexecuted calls, with byte-for-byte regression test.
2. **Main-agent turn migration** (`turn/mod.rs:255-260`) onto `GatewayClient` + unified `RecoveryCoordinator` (absorbing `stream_options`, non-mutating `reasoning_content` strip, `reasoning_effort` retry, `context_overflow`, `schema_reject`).
3. **Subagent execution migration** (`subagent/runner.rs`) onto `GatewayClient` + `ProviderAdapter` (fixes non-OpenAI subagent breakage — **I-13**).
4. **GPUI event-pump migration** (`apps/desktop/src/app/turn.rs:344, 402, 415`) onto bounded receiver.
5. **Remove `#[allow(dead_code)]` on `pub(crate) mod client;`** (`gateway/mod.rs:9-11`).
6. **Reconcile `ManagedBackend` `/health` auth divergence** (`discovery.rs:51-57` vs `GatewayClient::probe` — **I-16**).
7. **Persist `accum.reasoning` in `finish_without_tool_calls`** (**M-12**), surface per-block `OmittedBlock` notices and dedupe tool results in `repair.rs` (**M-14**), and preserve interleaved `opaque_blocks` ordering in `transcript.json` (**I-17a**).
8. **Live Bifrost & cloud-provider smoke verification** (incl. `stream_options.include_usage`, Anthropic route, Gemini native pass-through route, and Responses EasyInputMessage `"type": "message"`).

### Phase 5 — Billing Persistence, Pricing & Cost Attribution (Deferred per Q3)
1. **SQLite `billed_usage` migration** adding `cached_read_tokens`, `cache_write_tokens`, `reasoning_tokens`, `cost_basis` columns (`storage/db/migrations.rs:55-68`).
2. **`ModelPricing` & `compute_cost_micros` cache rates** (`storage/billing/pricing.rs`, `convert.rs:141-171`) supporting separate uncached-input, cache-read, cache-write, and output rates (with reasoning already included in billable output per §8).
3. **Persist `CostBasis::MissingPricingExplicitZero`** instead of discarding it (`turn/usage_billing.rs:35`), distinguishing `"Unpriced"` from `"$0.00"`.
4. **Eliminate `f64`→`i64` micro-dollar round-trip** in `session/freehand/usage.rs:151-196` and route writes through `BillingService`.
5. **Fix attribution & partial usage persistence:** fallback-target estimated attribution (**M-13**), subagent `UsageSource::Estimated` mislabel / missing ledger rows / parent `estimated` propagation (**I-13**), and partial/cancelled/stalled stream usage recording (**I-17b**).

### Phase 6 — Legacy Retirement (After Proven Parity)
- Retire `turn/stream/{http,sse}.rs`, `use_gateway_transport`, blocking `apply_auth`, and `reqwest`'s `blocking` feature (once `mcp/http.rs` migrates separately).

---

## 15. Remaining Architectural Decisions Requiring Approval Before `superpowers:brainstorming`

Only 4 focused choices remain open — everything in Q1–Q8 is locked:

| ID | Decision | Recommended Option | Alternative | Trade-off |
| --- | --- | --- | --- | --- |
| **R1** | Should `gateway/transport/stream.rs` switch from stateless `decode_sse_frame` to the new stateful `StreamDecoder` inside Phase 3? | **Yes (minimal internal swap inside `gateway/transport/stream.rs`)** — fixes C-03, C-05, C-08, C-09, C-10 for Stack B immediately without migrating main turns | Keep `transport/stream.rs` on stateless `decode_sse_frame` until Phase 4 | Alternative leaves Stack B broken on Anthropic/Gemini/Responses until Phase 4; swapping inside `gateway/` respects all Phase 3 boundaries |
| **R2** | Serde wire key for new optional fields `thought_signature` (`TextBlock`/`ToolCallBlock`) and `tool_name` (`ToolResultBlock`) | **Keep struct-level `camelCase` (`thoughtSignature`, `toolName`)** matching `toolCallId`/`isError` in `blocks.rs` (note: `cache_control` already overrides to `snake_case`) | Override both with `#[serde(rename = "...")]` to `snake_case` | `camelCase` matches `blocks.rs` convention AND Gemini's native `"thoughtSignature"` directly |
| **R3** | Decouple `options.stream_reasoning` (UI visibility) from sending thinking/reasoning config on the wire? | **Yes** — add `enable_reasoning: bool` (or derive from `reasoning_effort.is_some()` + capability), letting `stream_reasoning` control UI display/emission | Keep `stream_reasoning` gating wire thinking requests (current `anthropic.rs:167` / `openai_responses.rs:176`) | Decoupling avoids silently losing thinking traces when a user hides reasoning deltas in the UI |
| **R4** | `ToolResultBlock.content`: stay `String`-only in Phase 3? | **Yes — defer multimodal `tool_result.content` blocks to Phase 4+** (smaller diff, zero transcript/UI breaking change) | Convert `ToolResultBlock.content` to an untagged `String \| Vec<ContentBlock>` enum now | Changing `content` touches `batch.rs`, `repair.rs`, UI tool cards, and every test; unnecessary for Phase 3 adapter correctness |

---

## GSTACK REVIEW REPORT

| Review | Trigger | Why | Runs | Status | Findings |
| --- | --- | --- | --- | --- | --- |
| VERDICT | Phase 3 eng review | Approve with changes; all 53 findings + 5 footnotes + 3 new edge cases verified against source | 1 | APPROVE_WITH_CHANGES | 16 Critical, 17 Important, 15 Minor, 5 Info, 5 footnotes, 3 new edge cases (E-01..E-03); 0 disputed |
| SCOPE CHALLENGE | §1–§2 | Smallest root-cause architecture stays inside `gateway/`, `openagent-protocol/`, `convert.rs`, `registry.rs`, plus Q4 narrow safety fixes | 1 | DONE | Phase 4 (`batch.rs`, execution/UI migration) & Phase 5 (SQLite/pricing redesign) strictly fenced |
| OUTSIDE COVERAGE | — | Outside voice unavailable in this environment (no external model runner) | 0 | NOT_RUN | Relied on 3 independent read-only subagent verification passes + official provider API docs |
| CROSS-MODEL | — | No cross-model runner available | 0 | NOT_RUN | — |

**UNRESOLVED DECISIONS:**

- R1 — Switch internal `gateway/transport/stream.rs` to `StreamDecoder` inside Phase 3? *(recommended: yes — fixes Stack B without migrating execution paths)*
- R2 — Use struct-level `camelCase` serde keys (`thoughtSignature`, `toolName`) on `blocks.rs` new optional fields? *(recommended: yes — matches `blocks.rs` and Gemini wire format)*
- R3 — Decouple UI `stream_reasoning` from wire reasoning/thinking request enablement? *(recommended: yes)*
- R4 — Keep `ToolResultBlock.content` `String`-only in Phase 3 and defer multimodal tool results? *(recommended: yes)*
