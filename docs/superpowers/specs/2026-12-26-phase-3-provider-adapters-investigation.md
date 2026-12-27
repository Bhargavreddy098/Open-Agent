# Phase 3 Technical Investigation — Provider Adapter Correctness and Protocol Contract Verification

> **Status:** Investigation report only (read-only). No application source files, `Cargo.toml`, `Cargo.lock`, Docker configuration, Bifrost databases, credentials, or user data were modified. No commits, branches, or worktrees were created.
> **Date:** 2026-12-26
> **Baseline:** Phase 1 (self-hosted Bifrost connectivity, endpoint binding, redirect protection) and Phase 2 (isolated async `GatewayClient` foundations) officially closed and approved.
> **Inputs:** [`2026-12-25-openagent-llm-gateway-design.md`](2026-12-25-openagent-llm-gateway-design.md), [`2026-12-26-phase-2-async-gateway-foundations-design.md`](2026-12-26-phase-2-async-gateway-foundations-design.md), [`2026-12-26-phase-2-async-gateway-foundations-investigation.md`](2026-12-26-phase-2-async-gateway-foundations-investigation.md), [`docs/known-gaps.md`](../../known-gaps.md), repository source, and current official OpenAI, Anthropic, and Google Gemini API documentation.
> **Next step:** Stop here. Await explicit approval of scope and open architectural decisions (§12) before beginning Phase 3 engineering planning or implementation.

---

## 1. Executive Summary

This report synthesizes a first-principles, read-only audit conducted across six independent investigation tracks covering:

1. **OpenAI Chat Completions API** (`openai_chat.rs` + direct Freehand `turn/stream/{http,sse}.rs` + `subagent/runner.rs`)
2. **OpenAI Responses API** (`openai_responses.rs` + `continuation.json` wiring)
3. **Anthropic Messages API** (`anthropic.rs`)
4. **Gemini native `generateContent` / `streamGenerateContent` APIs** (`gemini.rs`)
5. **Canonical Request/Response IR, Replay, Usage/Billing Normalization & Cross-Provider Compatibility** (`openagent-protocol/src/messages/*`, `convert.rs`, `registry.rs`, `usage_billing.rs`, `storage/billing/*`, `batch.rs`)
6. **Phase 2 `GatewayClient` Integration, Capabilities, Contract Tests & Execution Compatibility** (`gateway/client/*`, `transport/*`, `router.rs`, `discovery.rs`, `gateway/tests/*`)

### Key Conclusions

The existing adapter layer provides a sound architectural skeleton (closed 4-protocol `ProviderAdapter` enum, `OpaqueBlock` provenance checks, `ProviderCompatibility::none()` default, `BearerToken` / header-based auth with no query-key leakage, and Phase 2's bounded/cancellable async `GatewayClient`). However, **none of the four provider adapters is currently protocol-complete or safe for full production migration**.

This investigation confirmed every previously identified defect **and uncovered several previously unreported Critical defects** that would deterministically break multi-turn conversations, reasoning models, parallel tool calls, and billing accuracy:

| Newly Uncovered Critical Defects | Exact Location | Impact |
| --- | --- | --- |
| Gemini `thoughtSignature` (camelCase) vs `thought_signature` (snake_case) validation mismatch | `gemini.rs:182-192` vs `opaque.rs:180-183` | Hard `validate_replay` failure on Turn 2+ for **every** Gemini turn returning a thought signature |
| Gemini replays `OpaqueBlock` (`part.clone()`) alongside reconstructed `Text` / `ToolCall` | `gemini.rs:76-98, 182-218` | Every signed `text` or `functionCall` part is duplicated in `contents[].parts[]` (and the copy lacks `thoughtSignature`) |
| Gemini chunk-local `fc_index` reset + ignored `functionCall.id` | `gemini.rs:174, 202-218`, `events.rs:124` | Intra-turn overwrites drop parallel calls across chunks; cross-turn `gemini-fc-0-<name>` causes `DuplicateToolCallId` crashes |
| Anthropic `DEFAULT_MAX_TOKENS` (4,096) + default `EffortLevel::Medium` (4,096) clamps `budget_tokens` to `4,095` | `anthropic.rs:13, 136, 166-176` | Leaves **1 output token** for text + tool calls under default settings |
| Anthropic zero-arg `tool_use` ignores `content_block_start.input` and finalizes to `""` | `anthropic.rs:228-240`, `events.rs:48-65`, `turn/stream/gateway.rs:136-140` | Invalid JSON `""` persisted in `transcript.json`; inline `input` dropped |
| `data: [DONE]` unconditionally overwrites `ToolCalls` / `Length` / `ContentFilter` with `FinishReason::Stop` | `gateway/mod.rs:271-273`, `events.rs:136-139`, `runner.rs:699-706` | Truncated, filtered, and tool-call completions reported as normal `Stop` |
| Direct Freehand OpenAI Chat SSE (`sse.rs`) ignores inline `{"error": ...}` and `finish_reason` | `turn/stream/sse.rs:67-80` | Default single-provider OpenAI/OpenRouter/Bifrost turns silently complete empty on HTTP 200 inline errors |
| Billing & usage normalization corrupts cache/reasoning totals, drops `CostBasis`, overwrites `raw_json` on merge, and undercounts Anthropic context window | `convert.rs:141-174`, `gateway/mod.rs:101-130`, `usage_billing.rs:20-89`, `migrations.rs:55-68` | Overcharges OpenAI cached input, undercharges Anthropic cache reads/writes & Gemini thoughts, breaks Anthropic emergency compaction |

### Summary Counts

| Severity | Count | Focus |
| --- | --- | --- |
| **Critical** | 16 | Replay crashes, dropped signatures/blocks, broken parallel tool calling, `functionResponse.name`, `[DONE]` clobbering, 1-token Anthropic budget, malformed args coerced to `{}`, inline errors ignored in `sse.rs`, usage/billing corruption |
| **Important** | 17 | Non-streaming `complete()` & `decode_sse_json`, `max_tokens` vs `max_completion_tokens`, missing SSE events & refusals, `reasoning_content` disk mutation, `tool_choice`/`response_format`, `gpt-5` capabilities, MCP 64-char limit, subagent bypass, partial stream billing, `ManagedBackend` `/health` divergence |
| **Minor** | 15 | URL edge cases, `error: null`, multi-candidate/choice interleaving, `temperature` clamp, `parameters: null`, `anthropic-beta`, `event: message` shadowing, `nextPageToken`, `finish_without_tool_calls` reasoning drop, `OmittedBlock` notices, fallback estimated billing attribution |
| **Informational** | 5 | `continuation.json` dead write confirmation, Phase 4 `batch.rs` carry-forward, `#[allow(dead_code)] mod client`, `runner.rs` vs `events.rs` duality, Bifrost pass-through verification notes |

### Status of All Previously Identified Defects

| Previously Identified Defect | Verified Status | Exact Evidence |
| --- | --- | --- |
| Gemini `functionResponse.name` using tool-call ID | **Confirmed (Critical — C-02)** | `gemini.rs:55-65` writes `"name": tr.tool_call_id.as_str()` |
| Anthropic thinking signatures and opaque blocks dropped | **Confirmed (Critical — C-05)** | `anthropic.rs:220-291` ignores `thinking` start, `signature_delta`, `content_block_stop` (`redacted_thinking` works) |
| Parallel tool-result coalescing and ordering | **Confirmed (Critical — C-06, C-07)** | `anthropic.rs:109-128`, `gemini.rs:39-70` emit separate `user` turns; `anthropic.rs:29-70` doesn't place `tool_result` before `text`/`image` |
| OpenAI reasoning replay compatibility | **Confirmed (Important — I-06, I-07)** | `openai_chat.rs:76-112` drops `Reasoning`/`Opaque`; `http.rs:177-191` mutates `transcript.json` on disk; `openai_responses.rs` omits `store: false` and `include: ["reasoning.encrypted_content"]` (**C-11**) |
| OpenAI Responses function argument delta assembly & finish-reason mapping | **Confirmed (Critical — C-10, C-12)** | `openai_responses.rs:205-292` ignores `function_call_arguments.delta`/`.done`, `response.incomplete`, and hardcodes `FinishReason::Stop` |
| Structured-output and tool-choice inconsistencies | **Confirmed (Important — I-09, I-10)** | `CompileOptions` (`gateway/mod.rs:51-69`) lacks `tool_choice` and `response_format`; `http.rs:27` & `subagent/runner.rs:180` hardcode `"tool_choice": "auto"` |
| Dynamic subagent tool definitions | **Confirmed (Important — I-12, I-13)** | `subagent/request.rs:5-16` reuses host-permission `bash` description in read-only mode; `registry.rs:209-219` lacks 64-char truncation for MCP names; `subagent/runner.rs` hardcodes `/chat/completions` |
| Non-streaming `complete()` returning `DecodedCompletion::Unrecognized` | **Confirmed (Important — I-01)** | `runner.rs:212-274, 728-769`; `GatewayOutcome` (`client/mod.rs:342-353`) lacks content/reasoning/tool-call/opaque/refusal/metadata fields |
| Silent content, reasoning, or tool-call loss | **Confirmed (Critical — C-13, C-14)** | `convert.rs:28-34` drops all images; `convert.rs:73-77`, `openai_responses.rs:246`, `gemini.rs:87` coerce malformed JSON args to `{}`; `gateway/mod.rs:274-276` swallows invalid SSE JSON |
| Provider-specific usage accounting differences | **Confirmed (Critical — C-16)** | `convert.rs:141-174`, `gateway/mod.rs:101-130`, `usage_billing.rs:20-89`, `migrations.rs:55-68` |

---

## 2. Existing Provider Adapter Architecture

The codebase currently has **three parallel LLM execution stacks** — a core driver of inconsistency and silent behavioral drift:

```text
+---------------------------------------------------------------------------------+
| Main Freehand Turn (crates/openagent-runtime/src/session/freehand/turn/mod.rs)  |
|   Line 255-260:                                                                 |
|   - api_kind == OpenAiChatCompletions && fallback_targets.is_empty()            |
|       ==> STACK A: Legacy Direct OpenAI Chat (turn/stream/{http,sse}.rs)        |
|           - Bypasses ProviderAdapter, router.rs, and openai_messages_to_canonical|
|           - Has reasoning_content strip, context overflow compact, schema revert |
|           - Lacks inline SSE error detection & finish_reason handling           |
|   - Otherwise (Anthropic / Gemini / Responses / any fallback configured):       |
|       ==> STACK B: Gateway Blocking Transport (turn/stream/gateway.rs)          |
|           - openai_messages_to_canonical (convert.rs)                           |
|           - ProviderAdapter::compile (gateway/mod.rs:226-261)                   |
|           - execute_gateway_stream (gateway/transport/stream.rs)                |
|           - spawn_line_reader (BufReader::read_line) + unbounded SseDecoder     |
|           - process_events / finalize_tool_calls (gateway/transport/events.rs)  |
|           - ProviderAdapter::decode_sse_frame (stateless per-frame!)            |
+---------------------------------------------------------------------------------+
| Subagent Loop (session/freehand/subagent/runner.rs)                             |
|   ==> Hardcoded POST {base_url}/chat/completions, stream: false,                |
|       tool_choice: "auto". Breaks on Anthropic/Gemini/Responses.                |
+---------------------------------------------------------------------------------+
| Phase 2 Foundation (crates/openagent-runtime/src/gateway/client/*)              |
|   ==> STACK C: Isolated Async GatewayClient (#[allow(dead_code)], 0 callers)    |
|       - Dedicated current_thread Tokio runtime + pooled async reqwest::Client   |
|       - Bounded admission (8/32), ByteBudget (8/32 MiB), BoundedSse + Utf8      |
|       - Multi-waiter CancelToken, typed redacted GatewayError, redirect none    |
|       - Reuses ProviderAdapter::decode_sse_frame (stateless) & fold_event       |
|       - complete() guards non-streaming bodies -> DecodedCompletion::Unrecognized|
+---------------------------------------------------------------------------------+
```

### Architectural Observations

1. **Stateless `decode_sse_frame` cannot express stateful wire protocols.**
   - `ProviderAdapter::decode_sse_frame(self, target, event_name, data)` (`gateway/mod.rs:265-289`) processes one SSE frame in isolation.
   - Anthropic extended thinking (`content_block_start(thinking)` → `thinking_delta`* → `signature_delta`* → `content_block_stop`), Anthropic inline `tool_use.input` fallback, OpenAI Responses incremental tool calls (`output_item.added` → `function_call_arguments.delta`* → `.done` / `output_item.done`), and Gemini multi-chunk parallel `functionCall` indexing **all require per-stream decoder state**.
2. **Double-accumulation duality.**
   - `transport/events.rs:70-145` (`process_events` + `finalize_tool_calls`) accumulates full content, reasoning, tool calls, opaque blocks, usage, and finish reasons.
   - `gateway/client/runner.rs:699-708` (`fold_event`) folds only `Finish`, `Usage`, and `ContinuationUpdate`, discarding everything else.
3. **Dual URL normalization logic.**
   - `config/agent/http.rs:85-102` (`normalize_api_base`) does not strip `?query`/`#fragment` or handle `/responses` suffixes, whereas `gateway/discovery.rs:73-83` does strip query/fragment. `gemini.rs:21-35` has its own suffix stripping; `discovery.rs:17-29` (`health_endpoint`) strips `/v1` and `/v1beta` but not `/anthropic`.
4. **Canonical conversion bottleneck (`convert.rs`).**
   - `openai_messages_to_canonical` (`transport/convert.rs:18-134`) is the sole bridge from `transcript.json` to `CanonicalMessage`. It silently drops images, `reasoning_content`, non-string tool content, and malformed opaque blocks, and coerces invalid tool arguments to `{}` — **affecting all four providers** on Stack B.
5. **Phase 2 `GatewayClient` guarantees that MUST be preserved in Phase 3:**
   - Synchronous admission reservation (`try_reserve_queue`), `overall_deadline` post-admission, `CancelToken` / `rt_cancel` race precedence (`Cancelled > Shutdown > SinkClosed`), `max_complete_body_bytes` cap, redirect rejection (`Policy::none()`), pre-I/O origin/header/credential validation, `RedactedMessage` scrubbing, bounded `ByteBudget` with `EventTicket`, zero-duplication `retain_raw_body`, `#[allow(dead_code)] pub(crate) mod client;` isolation, and `pub(crate)` visibility.

---

## 3. Provider-by-Provider Protocol Compliance Matrix

Legend: **✅ Compliant** · **⚠️ Partial / Buggy** · **❌ Missing / Broken** · **N/A** Not applicable

| Lifecycle Area | OpenAI Chat Completions | OpenAI Responses | Anthropic Messages | Gemini Native |
| --- | --- | --- | --- | --- |
| System instructions & roles | ⚠️ Strips untrusted `system`/`developer`; no `developer` role for o-series/GPT-5 (`openai_chat.rs:19-28`) | ✅ Top-level `instructions`; drops untrusted `system` (`openai_responses.rs:24, 122-124`) | ⚠️ Top-level `system`; drops `System` in `messages`; doesn't enforce leading `user` (`anthropic.rs:27, 144`) | ⚠️ Top-level `systemInstruction`; drops `System` in `messages` (`gemini.rs:39, 108`) |
| Multimodal content (`Image`) | ❌ Dropped by `convert.rs:28-34`; `detail` stripped (`openai_chat.rs:36-48`). Direct `http.rs` works | ❌ Dropped by `convert.rs:28-34` (adapter supports `input_image` directly) | ❌ Dropped by `convert.rs:28-34` (adapter supports `base64` & `url` directly) | ❌ Dropped by `convert.rs:28-34`; `ImageSource::Url` & `fileData` silently dropped (`gemini.rs:45-53`) |
| Streaming SSE decode | ⚠️ Missing `refusal`, `reasoning_details`, multi-`choice` filter, `"error": null` guard | ❌ Only 5 event types; drops `refusal`, `function_call_arguments.delta`, `reasoning_text.delta`, `created`, `incomplete` | ❌ Drops `thinking` start, `signature_delta`, `content_block_stop`, `tool_use.input` | ⚠️ Streams text/thought/FC; chunk-local `fc_index` overwrites; drops `promptFeedback` & `fc.id` |
| Non-streaming response decode | ❌ `decode_sse_json` uses `delta.unwrap_or(choice)` (`openai_chat.rs:191`); `complete()` → `Unrecognized` | ❌ No `output[]` decoder; `complete()` → `Unrecognized`; misses `status: "failed"` w/o `type` | ❌ No `type: "message"` decoder; `complete()` → `Unrecognized` | ⚠️ Guarded to `Unrecognized` in `runner.rs:750-760` (shape matches chunk decoder) |
| Reasoning / thinking config | ⚠️ Sends `reasoning_effort` ignoring `stream_reasoning`; no `max_completion_tokens` | ⚠️ Sends `reasoning.{effort,summary}`; misses `gpt-5` in `conservative_for` | ❌ `budget_tokens` clamped to `4095` of `4096` (leaves 1 output token!) | ❌ No `generationConfig.thinkingConfig` (`includeThoughts` / budget / level) |
| Reasoning / signature replay | ❌ Drops `Reasoning`/`Opaque` in `openai_chat.rs`; `http.rs` mutates `transcript.json` | ❌ Never sends `store: false` / `include: ["reasoning.encrypted_content"]`; no `id` validation | ❌ `thinking` signatures never captured; `opaque_blocks` order lost | ❌ `thoughtSignature` vs `thought_signature` mismatch crashes Turn 2; duplicates parts on replay |
| Tool definitions & JSON Schema | ⚠️ Clones verbatim without `extract_function_tool`; no `strict`; MCP > 64 chars un-truncated | ✅ Flat `{type, name, description, parameters}`; drops `strict`; MCP > 64 chars | ⚠️ `input_schema: null` if `parameters: null`; MCP > 64 chars un-truncated | ❌ Raw JSON Schema sent in `parameters` (not `parametersJsonSchema` / sanitized) |
| `tool_choice` & `parallel_tool_calls` | ⚠️ `parallel_tool_calls` gated; `tool_choice` absent (`http.rs`/subagent hardcode `"auto"`) | ⚠️ `parallel_tool_calls` gated; `tool_choice` absent | ❌ `tool_choice` & `disable_parallel_tool_use` absent; thinking conflict unguarded | ❌ `toolConfig.functionCallingConfig` & parallel flag absent |
| Incremental tool-call assembly | ⚠️ Missing `index` collides on `0`; `events.rs` overwrites `name` vs `sse.rs` appends; `sse.rs` allows `id: ""` | ❌ Waits for `output_item.done`; ignores `.delta`/`.done`; missing `output_index` → `0` | ❌ Ignores `content_block_start.input`; zero-arg finalizes to `""`; missing `index` → `0` | ❌ Chunk-local `fc_index = 0` overwrites parallel calls & causes `DuplicateToolCallId` |
| Tool-call ID / name / result map | ⚠️ Works for strings; non-string tool result → `""`; `is_error` dropped (expected) | ⚠️ `call_id` mapped; item `id` (`fc_...`) dropped; `is_error` dropped | ⚠️ `tool_use_id` & `is_error` mapped; no `^[a-zA-Z0-9_-]+$` cross-provider check | ❌ `functionResponse.name` uses `tool_call_id` instead of `functionCall.name` (`gemini.rs:58`) |
| Malformed / incomplete args | ❌ `convert.rs` & `batch.rs` coerce invalid JSON to `{}`; `Length` tools still run | ❌ `openai_responses.rs:246` coerces invalid JSON to `{}` | ❌ `anthropic.rs:90-96` & `batch.rs` coerce invalid JSON to `{}` | ❌ `gemini.rs:87` coerces invalid JSON to `{}`; accepts non-object `args` |
| Structured outputs | ❌ Absent from `CompileOptions` & adapter | ❌ `text.format` absent | ❌ `output_format`/`output_config` absent | ❌ `responseMimeType`/`responseSchema`/`responseJsonSchema` absent |
| Finish reasons & refusals | ❌ `[DONE]` overwrites real reason; `refusal` ignored; EOF → `Stop` | ❌ `response.incomplete` dropped; `completed` hardcodes `Stop`; `refusal` ignored | ⚠️ `"refusal"`/`"model_context_window_exceeded"` → `Other`; `stop_reason` unused | ❌ `promptFeedback.blockReason` ignored; `MALFORMED_FUNCTION_CALL` → `Other`; no `ToolCalls` |
| Inline errors & malformed JSON | ❌ `sse.rs` ignores inline `error` completely; `openai_chat.rs` fires on `"error": null`; JSON dropped | ⚠️ Handles `response.failed`/`error`; drops `code`/`type`/`param`; misses `status: "failed"` w/o `type` | ⚠️ Drops `error.type`; pre-delta `overloaded_error` non-retryable; JSON dropped | ⚠️ Drops `error.code`/`status`; pre-delta `UNAVAILABLE` non-retryable; JSON dropped |
| Usage accounting & caching | ⚠️ Parses all 4 fields; `input_tokens` includes cached (overbilled!); `reasoning_tokens` dropped in `UsageInfo` | ⚠️ Parses all 4 fields; `input_tokens` includes cached (overbilled!); `reasoning_tokens` dropped in `UsageInfo` | ❌ `raw_json` clobbered on `message_delta`; `cache_write` dropped; `context_tokens` excludes cache! | ❌ `thoughtsTokenCount` excluded from `total_tokens()` & billing; `promptTokenCount` includes cached |
| Replay & turn coalescing | ✅ Consecutive `role: "tool"` valid; `assistant` `content: null` valid | ⚠️ `store: false` + `include` missing; `continuation.json` dead write; mixed `User` reorder | ❌ No parallel `Tool` coalescing; no `tool_result`-before-`text` ordering; no leading-`user` check | ❌ No parallel `Tool` coalescing; duplicate part emission on replay |
| Request params & capabilities | ❌ Always `max_tokens`; `gpt-5` missing from `is_o_series`; `http.rs` ignores `stream_usage` | ⚠️ `gpt-5` missing from `is_o_series`; `temperature`/`top_p` gated | ⚠️ `temperature` clamped to `2.0` (max `1.0`); `prompt_caching` hardcoded `true` | ⚠️ `gemini-3` missing from `is_reasoning`; no `thinkingConfig` |
| Bifrost & direct BYOK compat | ✅ `x-bf-vk` / `Bearer`, `normalize_api_base`, OpenRouter headers; no `reasoning_effort` retry | ✅ `/v1/responses`, `x-bf-vk` / `Bearer`; URL suffix/query gap | ⚠️ `/v1/messages`, `x-bf-vk` / `x-api-key`; `health_endpoint` misses `/anthropic` | ⚠️ `x-goog-api-key` (no `?key=`), `x-bf-vk`; Bifrost native path unverified |

---

## 4. Complete Request/Response and Tool-Call Lifecycle Analysis

### 4.1 Verified Protocol Requirements vs Model-Specific vs Bifrost Compatibility Behavior

Distinguishing **hard protocol requirements** from **model-specific constraints**, **assumptions**, and **proxy/Bifrost behavior** prevents over-constraining compatible endpoints:

| Category | Fact | Classification | Source |
| --- | --- | --- | --- |
| OpenAI Chat `finish_reason` vs `[DONE]` | `[DONE]` is a transport EOF sentinel; final choice chunk carries `finish_reason` (`stop`, `tool_calls`, `length`, `content_filter`) | **Verified protocol requirement** | OpenAI Chat Completions API docs |
| OpenAI Chat `stream_options.include_usage` | Sends final chunk with `choices: []` and populated `usage` before `[DONE]` | **Verified protocol requirement** (some proxies reject it) | OpenAI docs; live `stream_options` 400 retry in repo |
| OpenAI Chat `max_completion_tokens` & `developer` role | `o1`/`o3`/`o4`/`gpt-5` require `max_completion_tokens` and restrict `temperature`/`top_p`/`stop`; legacy compatible servers expect `max_tokens` and `system` | **Model-specific / endpoint-specific** | OpenAI docs |
| OpenAI Chat `reasoning_content` / `reasoning_details` | DeepSeek R1 thinking-mode tool calls require `reasoning_content` echoed back; OpenRouter uses `reasoning_details`; standard OpenAI rejects unknown `reasoning_content` | **Model-specific / proxy-specific** | Provider/OpenRouter conventions |
| OpenAI Chat tool function name | `^[a-zA-Z0-9_-]{1,64}$`; `strict: true` requires `additionalProperties: false` and all properties in `required` | **Verified protocol requirement** | OpenAI docs |
| OpenAI Chat usage | `prompt_tokens` **includes** `prompt_tokens_details.cached_tokens`; `completion_tokens` **includes** `completion_tokens_details.reasoning_tokens` | **Verified protocol requirement** | OpenAI docs |
| OpenAI Responses `encrypted_content` | Stateless replay (`store: false`) requires `include: ["reasoning.encrypted_content"]` and replaying reasoning items verbatim with tool loops | **Verified protocol requirement** | OpenAI Responses API docs |
| OpenAI Responses streaming tool args | `response.output_item.added` carries `id` (`fc_...`), `call_id`, `name`; `.delta` carries `item_id`, `output_index`, `delta`; `.done` carries final `arguments` | **Verified protocol requirement** | OpenAI Responses API docs |
| OpenAI Responses `response.incomplete` | Terminal event for `max_output_tokens` / `content_filter` with `incomplete_details.reason` and `usage` | **Verified protocol requirement** | OpenAI Responses API docs |
| Anthropic `thinking` + `signature` & `redacted_thinking` | Every `thinking` block carries cryptographic `signature`; must be replayed unmodified (incl. `redacted_thinking`) in multi-turn tool loops or API returns HTTP 400 | **Verified protocol requirement** | Anthropic Messages API docs |
| Anthropic `budget_tokens` & `tool_choice` with thinking | `budget_tokens >= 1024` and `< max_tokens`; `temperature`/`top_p` and forced `tool_choice` (`any`/`tool`) are incompatible with extended thinking | **Verified protocol requirement** | Anthropic Messages API docs |
| Anthropic role alternation & `tool_result` ordering | Strict `user`/`assistant` alternation; first message `user`; all `tool_result`s for a turn coalesced into one `user` message; `tool_result`s must precede `text`/`image` | **Verified protocol requirement** | Anthropic Messages API docs |
| Anthropic `temperature` & empty text | `temperature` range is `0.0..=1.0`; empty text blocks rejected with HTTP 400 | **Verified protocol requirement** | Anthropic Messages API docs |
| Anthropic usage | `input_tokens` **excludes** `cache_read_input_tokens` and `cache_creation_input_tokens`; `message_delta.usage.output_tokens` is **cumulative** (not incremental delta) | **Verified protocol requirement** | Anthropic Messages API docs |
| Anthropic `stop_reason` | Includes `end_turn`, `max_tokens`, `stop_sequence`, `tool_use`, `pause_turn`, `refusal`, `model_context_window_exceeded` | **Verified protocol requirement** | Anthropic Messages API docs |
| Gemini `functionResponse.name` & `id` | `name` must equal declared `functionCall.name` (not opaque call ID); `id` links parallel calls when supplied | **Verified protocol requirement** | Google Gemini API docs |
| Gemini `thought` & `thoughtSignature` | `part.thought` is boolean `true` (text in `part.text`); `part.thoughtSignature` is camelCase opaque token that Gemini 3+ requires on replayed `functionCall` parts | **Verified protocol requirement** | Google Gemini API docs |
| Gemini `parameters` vs `parametersJsonSchema` | `parameters` accepts OpenAPI 3.0 subset (rejects `additionalProperties`, `$schema`, etc.); `parametersJsonSchema` accepts JSON Schema directly | **Verified protocol requirement** | Google Gemini API docs |
| Gemini `usageMetadata` | `promptTokenCount` **includes** `cachedContentTokenCount`; `candidatesTokenCount` **excludes** `thoughtsTokenCount`; `totalTokenCount` sums prompt + candidates + thoughts (+ toolUsePrompt) | **Verified protocol requirement** | Google Gemini API docs |
| Gemini `finishReason` & `promptFeedback` | `functionCall` normally ends with `finishReason: "STOP"`; safety blocks include `BLOCKLIST`, `PROHIBITED_CONTENT`, `SPII`, `IMAGE_SAFETY`; `MALFORMED_FUNCTION_CALL` signals bad tool gen; `promptFeedback.blockReason` blocks with no candidates | **Verified protocol requirement** | Google Gemini API docs |
| OpenAI Responses EasyInputMessage `"type": "message"` | Currently omitted on replayed assistant message `{ "role": "assistant", "content": [...] }` (`openai_responses.rs:69, 98`) | **Assumption — verify live** | Not live-tested in repo |
| Bifrost native Gemini pass-through path | Whether Bifrost mounts Gemini at `/v1beta/models/...` vs `/genai/v1beta/models/...` | **Assumption — unverified** | No Bifrost Gemini config/test in repo |
| Bifrost Anthropic route & `cache_control` | Whether Bifrost expects `/anthropic/v1/messages` vs `/v1/messages` and forwards `cache_control` on `system` | **Assumption — deployment-dependent** | Depends on Bifrost version/config |
| Kiri Bifrost `stream_options.include_usage` | Verified in Phase 1 design doc as unverified live until opt-in smoke test | **Unverified live** | `BIFROST_VIRTUAL_KEY` unset during Phase 2 R5 |

### 4.2 End-to-End Request / Response Lifecycle Gaps

1. **Transcript → Canonical (`convert.rs`)**: Drops images, `reasoning_content`/`reasoning_details`, non-string tool results, unknown `opaque_blocks`, and replaces malformed JSON args with `{}`.
2. **Replay Validation & Compatibility (`openagent-protocol/src/messages/`)**: `OpaqueBlock::validate` fails on valid Gemini `thoughtSignature` and boolean `thought`; `validate_replay` omits dangling-call, adjacency, and duplicate-result checks; `ProviderCompatibility::none()` leaves empty assistant messages when all opaque blocks are omitted.
3. **Compilation (`ProviderAdapter::compile`)**: Missing `ToolChoice`, `ResponseFormat`, `strict`, `max_completion_tokens`, `thinkingConfig`, Anthropic `budget_tokens` headroom, Anthropic/Gemini coalescing & ordering, Gemini `functionResponse.name` lookup & schema sanitization, OpenAI Responses `store: false` / `include`.
4. **Transport (`http.rs` / `transport/stream.rs` / `client/runner.rs`)**: Stack A (`sse.rs`) drops inline errors and `finish_reason`; Stack B uses `BufReader::read_line` + unbounded `SseDecoder` and swallows premature EOF; Stack C (`client/runner.rs`) lacks non-streaming decoding and full event accumulation.
5. **Streaming Decode (`decode_sse_frame`)**: Stateless per-frame signature prevents accumulating Anthropic thinking signatures, Anthropic inline `tool_use.input`, OpenAI Responses incremental tool args, and Gemini turn-scoped tool call indices.
6. **Accumulation & Finalization (`events.rs` / `runner.rs`)**: `[DONE]` clobbers `finish_reason`; `name` overwrite vs append diverges; empty `arguments` stays `""`; truncated `Length` tool calls execute as `{}`; `fold_event` drops content.
7. **Usage & Billing (`gateway/mod.rs` / `convert.rs` / `usage_billing.rs` / `storage/billing/`)**: `merge_from` clobbers `raw_json`; cache/reasoning tokens dropped or double-counted; `CostBasis` discarded; Anthropic context utilization undercounted; partial/cancelled streams unbilled; subagent estimated rows mislabeled as `Provider`.

---

## 5. Findings (Critical, Important, Minor, Informational)

### 5.1 Critical Findings

#### C-01: Gemini `thoughtSignature` vs `thought_signature` mismatch breaks Turn 2+ replay
- **Severity:** Critical
- **Location:** `crates/openagent-runtime/src/gateway/gemini.rs:182-192`; `crates/openagent-protocol/src/messages/opaque.rs:180-183`; enforced at `crates/openagent-runtime/src/gateway/mod.rs:235`
- **Existing behavior:** `gemini::decode_sse_json` stores `part.clone()` verbatim (containing camelCase `"thoughtSignature"`) with `block_type = "thought_signature"`. On Turn 2, `validate_replay` calls `OpaqueBlock::validate()`, which requires snake_case `"thought_signature"`.
- **Expected protocol behavior:** Gemini native REST JSON uses camelCase `"thoughtSignature"`. Round-tripped `OpaqueBlock`s must validate against the verbatim wire field name.
- **Root cause & impact:** Schema drift between adapter and validator. Every multi-turn Gemini conversation returning a `thoughtSignature` deterministically crashes `ProviderAdapter::compile` on the next turn with `MissingField("thought_signature")`.
- **Evidence:** Directly verified in `opaque.rs:180-183` and `gemini.rs:182-192`.
- **Recommended correction:** Change `opaque.rs:182` to validate `"thoughtSignature"` (and fix `"thought"` validation per **I-08**).
- **Required tests:** Decode Gemini SSE with `thoughtSignature` (text + `functionCall`) → build `CanonicalMessage` → run `ProviderAdapter::GeminiGenerateContent.compile` for Turn 2 → assert `Ok` and exact `thoughtSignature` preservation.

#### C-02: Gemini `functionResponse.name` sends `tool_call_id` instead of declared `functionCall.name`
- **Severity:** Critical
- **Location:** `crates/openagent-runtime/src/gateway/gemini.rs:55-65`; `crates/openagent-protocol/src/messages/blocks.rs:174-192`
- **Existing behavior:** Emits `"functionResponse": { "name": tr.tool_call_id.as_str(), "response": { "content": tr.content, "isError": tr.is_error } }`.
- **Expected protocol behavior:** `functionResponse.name` must match the declared `functionCall.name` (e.g., `"bash"`), not the call ID (`"call_1"` or `"gemini-fc-0-bash"`). `functionResponse.id` carries correlation ID when provided.
- **Root cause & impact:** `ToolResultBlock` carries only `tool_call_id`, and `gemini.rs` never maps `tool_call_id -> tc.name` from prior assistant messages. Real Gemini rejects tool results with HTTP 400.
- **Evidence:** Verified at `gemini.rs:58`.
- **Recommended correction:** Pre-scan `messages` to build `HashMap<&str, &str>` (`tc.id -> tc.name`), emit `"name": lookup.get(id).copied().unwrap_or(id)`, and optionally carry `tool_name: Option<String>` on `ToolResultBlock` and pair `"id"` on both `functionCall` and `functionResponse`.
- **Required tests:** Multi-turn Gemini compile test with `ToolCall { id: "call_abc", name: "bash" }` + `ToolResult { tool_call_id: "call_abc" }` asserting `functionResponse.name == "bash"`.

#### C-03: Gemini chunk-local `fc_index` overwrites parallel calls and triggers cross-turn `DuplicateToolCallId`
- **Severity:** Critical
- **Location:** `crates/openagent-runtime/src/gateway/gemini.rs:174, 202-218`; `crates/openagent-runtime/src/gateway/transport/events.rs:124`; `crates/openagent-protocol/src/messages/conversation.rs:172-177`
- **Existing behavior:** `let mut fc_index = 0usize;` resets on every SSE frame; `fc.get("id")` is ignored; ID is synthesized as `format!("gemini-fc-{fc_index}-{name}")`. `events.rs:124` calls `tc_acc.insert(*index, ...)`.
- **Expected protocol behavior:** Each `functionCall` in a turn needs a unique index; each `tool_call_id` in a conversation must be globally unique. Real `functionCall.id` must be preserved when present.
- **Root cause & impact:** (1) Two `functionCall` parts in separate SSE frames overwrite index `0` (silent data loss). (2) Calling `bash` on Turn 1 and Turn 2 both yield `"gemini-fc-0-bash"`, crashing Turn 3 `validate_replay` with `DuplicateToolCallId`.
- **Evidence:** Verified at `gemini.rs:174, 206, 211-217`.
- **Recommended correction:** Use `fc.get("id")` when non-empty; otherwise assign a monotonic turn/conversation-unique ID (via stateful stream decoder / UUID) and monotonic index across chunks.
- **Required tests:** Two SSE frames each carrying one `functionCall` (both preserved); two turns calling `bash` (no `DuplicateToolCallId` on Turn 3); real `functionCall.id` preserved.

#### C-04: Gemini replays `OpaqueBlock` (`part.clone()`) alongside `Text` / `ToolCall`, duplicating parts
- **Severity:** Critical
- **Location:** `crates/openagent-runtime/src/gateway/gemini.rs:76-98, 182-218`
- **Existing behavior:** For a single part containing `thoughtSignature` + `text` or `functionCall`, `decode_sse_json` emits both `OpaqueBlockComplete(part.clone())` and `TextDelta`/`ToolCallComplete`. On replay, `compile_request` emits `ob.raw_json.clone()` AND the reconstructed `text`/`functionCall` part.
- **Expected protocol behavior:** Each wire part must be emitted exactly once with its `thoughtSignature` attached to that part.
- **Root cause & impact:** Every signed `functionCall` is sent twice — once with `thoughtSignature` and once without (triggering HTTP 400 on Gemini 3+ or duplicate calls in history). Signed `text` parts are also duplicated.
- **Evidence:** Verified at `gemini.rs:76-98, 182-218`.
- **Recommended correction:** Attach `thoughtSignature` to the corresponding `ToolCallBlock`/`TextBlock` metadata (keeping `OpaqueBlock` for pure thought/detached parts), OR deduplicate during replay so a part emitted via `OpaqueBlock` is not reconstructed again.
- **Required tests:** Round-trip single Gemini part with `functionCall` + `thoughtSignature` asserting `contents[model].parts.len() == 1` containing both fields.

#### C-05: Anthropic `thinking` blocks and `signature_delta` are dropped during SSE decode
- **Severity:** Critical
- **Location:** `crates/openagent-runtime/src/gateway/anthropic.rs:220-291`; `gateway/mod.rs:265-289`; `gateway/transport/events.rs:70-145`
- **Existing behavior:** `content_block_start` handles only `tool_use` and `redacted_thinking`; `content_block_delta` drops `signature_delta`; `content_block_stop` is ignored.
- **Expected protocol behavior:** Accumulate `content_block_start(thinking)` + `thinking_delta`* + `signature_delta`* per block `index` and emit `OpaqueBlockComplete { block_type: "thinking", raw_json: { type: "thinking", thinking, signature, ... } }` on `content_block_stop`.
- **Root cause & impact:** Stateless `decode_sse_frame` cannot assemble multi-event thinking blocks. Replaying assistant `tool_use` turns without their signed `thinking` block causes Anthropic HTTP 400.
- **Evidence:** Verified at `anthropic.rs:228-290`. `adapters.rs:9-48` is a false positive (hand-crafts `OpaqueBlock`, never calls `decode_sse_frame`).
- **Recommended correction:** Introduce a stateful per-stream decoder (e.g., `StreamDecoder` held across SSE frames) keyed by block `index`. Preserve exact block order relative to `text`/`tool_use`/`redacted_thinking`.
- **Required tests:** Multi-chunk Anthropic SSE fixture (`content_block_start(thinking)` → `thinking_delta` → `signature_delta` → `content_block_stop`) asserting `OpaqueBlockComplete` passes `validate_replay` and compiles back verbatim.

#### C-06: Anthropic extended thinking `budget_tokens` leaves only 1 output token under default settings
- **Severity:** Critical
- **Location:** `crates/openagent-runtime/src/gateway/anthropic.rs:13, 136, 166-176`; `gateway/mod.rs:307-313`; `openagent-protocol/src/settings/appearance.rs:117`
- **Existing behavior:** `DEFAULT_MAX_TOKENS = 4_096`, `EffortLevel::Medium` (`#[default]`) maps to `4_096`, `High` maps to `16_384`. `budget = thinking_budget.min(max_tokens.saturating_sub(1).max(1_024))` emits `max_tokens: 4096, thinking: { type: "enabled", budget_tokens: 4095 }`.
- **Expected protocol behavior:** `budget_tokens >= 1024` and `< max_tokens`, with meaningful output headroom for assistant text and tool calls.
- **Root cause & impact:** Default Anthropic thinking turns starve text/tool output to 1 token, causing immediate `max_tokens` truncation.
- **Evidence:** Verified at `anthropic.rs:170-175`.
- **Recommended correction:** Raise default `max_tokens` when thinking is enabled (within model limits) and/or reserve minimum output headroom (e.g. cap `budget_tokens <= max_tokens - min_output_reserve`).
- **Required tests:** Compile tests for `Low`/`Medium`/`High` with `max_output_tokens` = `None`, `Some(1024)`, `Some(2048)`, `Some(32768)`.

#### C-07: Missing parallel tool-result coalescing & role alternation in Anthropic and Gemini (plus Anthropic block order)
- **Severity:** Critical
- **Location:** `crates/openagent-runtime/src/gateway/anthropic.rs:25-130`; `crates/openagent-runtime/src/gateway/gemini.rs:39-70`; `crates/openagent-runtime/src/gateway/transport/convert.rs:100-126`
- **Existing behavior:** `convert.rs` emits one `CanonicalRole::Tool` per tool result. Both `anthropic.rs` and `gemini.rs` push a separate `role: "user"` message per `Tool` or `User` message, never merging consecutive same-role entries (nor checking leading `user` on Anthropic). In Anthropic mixed `User` messages (`anthropic.rs:29-70`), `text`/`image` blocks emitted before `tool_result` stay in front.
- **Expected protocol behavior:** Both APIs require parallel tool results answering one assistant turn to be coalesced into a single `user` message; Anthropic additionally requires strict `user`/`assistant` alternation, leading `user`, and **all `tool_result` blocks preceding `text`/`image` blocks**.
- **Root cause & impact:** Any 2+ parallel tool batch (e.g. two `bash` calls) triggers HTTP 400 on Anthropic and violates Gemini turn structure. Mixed `User([Text, ToolResult])` triggers HTTP 400 on Anthropic.
- **Evidence:** Verified at `anthropic.rs:68-70, 107-109, 125-127` and `gemini.rs:68-70`.
- **Recommended correction:** Coalesce adjacent same-role wire messages in both adapters; in Anthropic, partition each `user` message's `content` so all `tool_result` blocks precede `text`/`image` blocks (including after merging `Tool` + `User`). Guard leading `user`.
- **Required tests:** 2- and 3-way parallel tool calls, `Tool`+`User` merge, `Assistant`+omitted-empty+`Assistant`, mixed `User([Text, Image, ToolResult])`, and leading `Assistant`.

#### C-08: Anthropic `tool_use.input` in `content_block_start` ignored; zero-arg tools finalize to invalid JSON `""`
- **Severity:** Critical
- **Location:** `crates/openagent-runtime/src/gateway/anthropic.rs:228-240, 277-287`; `gateway/transport/events.rs:48-65`; `session/freehand/turn/stream/gateway.rs:133-145`
- **Existing behavior:** `content_block_start(tool_use)` discards `block.get("input")` and emits `arguments_delta: ""`. `finalize_tool_calls` leaves `args_str` as `""` when no `input_json_delta` arrives. `turn/stream/gateway.rs:136-140` uses `.unwrap_or("{}")`, which does not fire on `Some("")`.
- **Expected protocol behavior:** Preserve non-empty inline `content_block_start.input` when no deltas follow; normalize zero-arg empty accumulation to valid JSON `"{}"`.
- **Root cause & impact:** Zero-arg tools persist `"arguments": ""` (invalid JSON); inline proxy `input` is silently lost.
- **Recommended correction:** Track inline `input` in stateful block decoder as fallback when no `input_json_delta` arrives; normalize empty `args_str` to `"{}"` in `finalize_tool_calls` (shared across all providers).
- **Required tests:** Zero-arg `tool_use` with no deltas; inline `input: {"a":1}` with no deltas; `input: {}` followed by `input_json_delta`.

#### C-09: `data: [DONE]` unconditionally overwrites real `FinishReason` with `Stop`
- **Severity:** Critical
- **Location:** `crates/openagent-runtime/src/gateway/mod.rs:271-273`; `gateway/transport/events.rs:136-139`; `gateway/client/runner.rs:699-706`
- **Existing behavior:** `decode_sse_frame` emits `Finish(FinishReason::Stop)` for `[DONE]`. Both `process_events` and `fold_event` unconditionally overwrite `finish_reason`.
- **Expected protocol behavior:** `[DONE]` is a transport terminator, not a semantic `finish_reason`. Earlier `ToolCalls`, `Length`, `ContentFilter`, or `Other` must survive.
- **Root cause & impact:** Every OpenAI Chat Completions stream ending in `[DONE]` loses its real `finish_reason` (masked in tests that only send `"stop"` before `[DONE]`).
- **Evidence:** Verified directly at `gateway/mod.rs:271-273` and `runner.rs:701`.
- **Recommended correction:** Introduce `NormalizedStreamEvent::StreamDone` (or track `finish_reason: Option<FinishReason>` and `saw_done: bool`, defaulting to `Stop` only when `None`).
- **Required tests:** OpenAI Chat SSE with `finish_reason: "tool_calls"`, `"length"`, and `"content_filter"` followed by optional usage chunk and `[DONE]`.

#### C-10: OpenAI Responses drops `response.incomplete`, hardcodes `FinishReason::Stop`, and misses core SSE events
- **Severity:** Critical
- **Location:** `crates/openagent-runtime/src/gateway/openai_responses.rs:205-292`; `gateway/transport/stream.rs:149`
- **Existing behavior:** Only 5 event types decoded (`output_text.delta`, `reasoning_summary_text.delta`, `output_item.done` for `reasoning`/`function_call`, `completed`, `failed`/`error`). `response.incomplete` hits `_ => {}`. `response.completed` unconditionally emits `Finish(FinishReason::Stop)` (line 281). Ignored events include `response.created`/`in_progress`, `output_item.added`, `function_call_arguments.delta`/`.done`, `refusal.delta`/`.done`, `reasoning_text.delta`/`.done`, `reasoning_summary_part.added`/`.done`, `content_part.added`/`.done`, `output_text.done`. Missing `output_index` defaults to `0` (line 255).
- **Expected protocol behavior:** Decode `response.incomplete` (preserving `id`, `usage`, `incomplete_details.reason` → `Length`/`ContentFilter`), emit `ToolCalls` when `function_call` items were produced, stream incremental tool args cleanly (avoiding duplicate emission between `.delta` and `.done`/`output_item.done`), decode refusals and raw reasoning deltas, and emit `response.id` early on `response.created`.
- **Root cause & impact:** Truncated/filtered Responses turns lose `usage` (underbilling!) and `response_id`, masquerading as `Stop`. Note: no duplicate tool-arg emission exists *today* because `.delta` is ignored, but naive addition of `.delta` alongside `output_item.done` without stateful reconciliation **would** cause duplicate deltas on `on_delta` listeners and clobber valid delta text if `.done` fails JSON parse.
- **Recommended correction:** Stateful Responses stream decoder reconciling `output_item.added`, `function_call_arguments.delta`/`.done`, and `output_item.done` by `output_index`/`item_id`; shared terminal helper for `completed`/`incomplete`/`failed`.
- **Required tests:** Full realistic Responses SSE fixture covering all lifecycle events above plus parallel `function_call` items and `response.incomplete` (`max_output_tokens`, `content_filter`).

#### C-11: OpenAI Responses missing `store: false` / `include: ["reasoning.encrypted_content"]` and split-brain `continuation.json`
- **Severity:** Critical
- **Location:** `crates/openagent-runtime/src/gateway/openai_responses.rs:116-128, 163-180`; `session/freehand/turn/stream/gateway.rs:94-115`; `apps/desktop/src/app/turn.rs:287`
- **Existing behavior:** Neither `store` nor `include` is ever set. `stream/gateway.rs:94-115` appends every `response_id` to `continuation.json`, but `apps/desktop/src/app/turn.rs:287` hardcodes `continuation: None` and nothing reads it. If `options.continuation` is ever populated, `openai_responses.rs:116-128` sends **both** full `input_items` **and** `previous_response_id`.
- **Expected protocol behavior:** Per D2 Option A (stateless canonical transcript replay), send `store: false`, omit `previous_response_id`, and send `include: ["reasoning.encrypted_content"]` when `capabilities.reasoning` is true.
- **Root cause & impact:** OpenAI won't return replayable encrypted reasoning content for stateless replay; enabling `previous_response_id` without delta-slicing would duplicate the entire conversation server-side.
- **Recommended correction:** Emit `store: false` and `include: ["reasoning.encrypted_content"]` (capability-gated) for stateless mode; validate non-empty `item.id` before creating `OpaqueBlock` (`opaque.rs:172-175`); delete dead `continuation.json` write per D2 Option A.
- **Required tests:** Compile test asserting `store: false` and `include`; multi-turn encrypted reasoning replay round-trip; confirm zero reads of `continuation.json`.

#### C-12: Malformed or truncated tool arguments silently coerced to `{}` and executed
- **Severity:** Critical
- **Location:** `crates/openagent-runtime/src/gateway/openai_responses.rs:242-251`; `gemini.rs:84-90, 205`; `anthropic.rs:90-96`; `transport/convert.rs:70-78`; `session/freehand/turn/tool/batch.rs:80, 121, 201`; `subagent/runner.rs:365-368`
- **Existing behavior:** All four paths silently replace invalid/truncated JSON argument strings with `{}` (`unwrap_or_else(|_| json!({}))`), pass through non-object JSON (`"[]"`, `"42"`), and execute tool calls even when `finish_reason == FinishReason::Length`. `subagent/runner.rs` also turns object `arguments` into `"{}"` because it only checks `as_str()`.
- **Expected protocol behavior:** Preserve raw malformed strings or emit a structured invalid-argument error; never silently substitute `{}` for corrupt/truncated tool calls; refuse to execute tool calls when `finish_reason == FinishReason::Length`.
- **Root cause & impact:** Silent data corruption and dangerous tool execution with empty arguments after truncation or malformed output.
- **Recommended correction:** Preserve raw unparsed string (or typed `ToolArgumentError`) instead of `{}`; validate JSON object shape; gate tool execution on `finish_reason != Length`.
- **Required tests:** Truncated JSON (`"{\"cmd\":\"ls"`), invalid JSON, non-object JSON (`"[]"`), and `finish_reason: "length"` + partial tool call fixtures across all 4 providers.

#### C-13: `openai_messages_to_canonical` silently drops ALL images, `reasoning_content`, and non-string tool content
- **Severity:** Critical
- **Location:** `crates/openagent-runtime/src/gateway/transport/convert.rs:28-34, 44-99, 105-110`
- **Existing behavior:** `user` content arrays extract only `part.get("text")` (dropping all `image_url`, `image`, `input_image`). `assistant` drops `reasoning_content`, `reasoning`, `reasoning_details`, `name`, `extra`. Tool calls missing `id`/`name` vanish silently (orphaning `role: "tool"`). Non-string tool `content` collapses to `""`. Malformed `opaque_blocks` are dropped with `if let Ok(...)`.
- **Expected protocol behavior:** Lossless conversion of images (data URI → `Base64`, remote URL → `Url`, preserving `detail`), `reasoning_content` → `Reasoning`, structured tool content, and diagnostics for dropped/malformed entries.
- **Root cause & impact:** **Breaks vision input for ALL 4 providers** on Stack B (`run_gateway_stream`), even though each adapter implements image encoding directly and `core_loop.rs:268-329` gives false confidence by testing only Stack A (`http.rs`).
- **Recommended correction:** Parse `image_url`/`image`/`input_image`, `reasoning_content`/`reasoning`, `name`, `detail`, and return conversion diagnostics instead of silent drops.
- **Required tests:** Round-trip `openai_messages_to_canonical` → all 4 adapters for base64 data URI, remote URL + `detail`, `reasoning_content`, non-string tool content, and malformed `opaque_blocks`.

#### C-14: Direct Freehand OpenAI Chat SSE (`sse.rs`) ignores inline `{"error": ...}` and `finish_reason`
- **Severity:** Critical
- **Location:** `crates/openagent-runtime/src/session/freehand/turn/stream/sse.rs:67-80`
- **Existing behavior:** Only reads `usage` and `choices[0].delta`. Ignores `chunk.get("error")`, `choice.get("finish_reason")`, `delta.get("refusal")`, and `delta.get("function_call")`.
- **Expected protocol behavior:** HTTP 200 SSE inline error frames (`{"error": {...}}`) must fail the turn with redacted message; `length`/`content_filter` must be surfaced.
- **Root cause & impact:** Because `turn/mod.rs:255-260` routes default single-provider OpenAI Chat/OpenRouter/Bifrost turns through `sse.rs`, upstream mid-stream errors silently return `SseOutcome::Complete` with empty text.
- **Recommended correction:** In Phase 3 (minimal surgical fix or defer unification to Phase 4 — see §12 Q4), detect inline `error` and `finish_reason` in `sse.rs` (or delegate parsing to `openai_chat::decode_sse_json`).
- **Required tests:** Direct `run_freehand_turn` with HTTP 200 SSE emitting inline `{"error":{"message":"upstream down"}}` pre-delta and post-delta.

#### C-15: `GatewayClient::complete()` drops all semantic content, and `decode_sse_frame` swallows invalid JSON
- **Severity:** Critical (for Phase 3 non-streaming completeness)
- **Location:** `crates/openagent-runtime/src/gateway/client/mod.rs:342-353`; `client/runner.rs:212-274, 699-708, 728-769`; `gateway/mod.rs:274-276`
- **Existing behavior:** `GatewayOutcome` carries only metadata (`finish_reason`, `usage`, `response_id`, `omitted_blocks`, `bytes_received`). `run_complete` reuses `decode_sse_frame` (streaming delta decoder) and guards OpenAI `message` / Gemini `candidates[*].content.parts` to `Unrecognized`; Anthropic and Responses fall through to `Unrecognized`. Invalid JSON in `complete()` silently becomes `Unrecognized` instead of `GatewayError::Protocol`, and literal `"[DONE]"` decodes as `Normalized(Stop)`!
- **Expected protocol behavior:** Strict JSON parse (`GatewayError::Protocol` on malformed JSON / literal `"[DONE]"`), inline error check across all 4 wire shapes, and full canonical non-streaming decoding (`text`, `reasoning`, `tool_calls`, `opaque_blocks`, `refusal`, `usage`, `finish_reason`, `response_id`, `provider_metadata`) for all 4 providers.
- **Recommended correction:** Add `ProviderAdapter::decode_completion_json` + shared pure `EventAccumulator` + `CompletionResult` wrapping `GatewayOutcome` (see §6).
- **Required tests:** Non-streaming fixtures for all 4 providers + malformed JSON + literal `"[DONE]"` + truly unknown HTTP 200 JSON (`Unrecognized`).

#### C-16: Usage normalization & billing corruption across all 4 providers
- **Severity:** Critical
- **Location:** `gateway/transport/convert.rs:141-174`; `gateway/mod.rs:87-130`; `session/freehand/turn/stream/gateway.rs:147-156`; `session/freehand/turn/usage_billing.rs:20-89`; `session/freehand/usage.rs:11-55, 151-196`; `storage/billing/pricing.rs:50-55, 114-120`; `storage/db/migrations.rs:55-68`
- **Existing behavior:** Six compounding defects:
  1. **No inclusive/exclusive bucket normalization:** OpenAI `input_tokens` includes `cached_read_tokens` (overbilled at full input rate); Anthropic `input_tokens` excludes `cache_read` & `cache_creation` (underbilled!); Gemini `candidatesTokenCount` excludes `thoughtsTokenCount` (underbilled and omitted from `total_tokens()`).
  2. **`compute_cost_micros` (`convert.rs:146-156`)** ignores `ModelPricingMeta.cached_input_usd_micros_per_million`, `cache_write_usd_micros_per_million`, and `freehand.cached_input_usd_per_mtok`.
  3. **`UsageInfo` lossy conversion (`turn/stream/gateway.rs:148-155`)** drops `cache_write_tokens` and `reasoning_tokens`; `usage_billing.rs:32` hardcodes both to `0`.
  4. **Anthropic `last_context_tokens` (`usage_billing.rs:61-62`)** uses only uncached `input_tokens`, severely undercounting context utilization and breaking emergency compaction when prompt caching is active. `total_tokens() > 0` check also drops 100%-cache-hit frames!
  5. **`CostBasis::MissingPricingExplicitZero` discarded (`usage_billing.rs:34-38`)**; `billed_usage` table lacks `cost_basis`, `cached_read_tokens`, `cache_write_tokens`, `reasoning_tokens` — making unpriced models indistinguishable from `$0.00`.
  6. **`NormalizedUsage::merge_from` (`gateway/mod.rs:124-128`)** replaces `self.raw_json` wholesale — on Anthropic, `message_delta.usage` wipes out `input_tokens` and cache counts from `message_start.message.usage` in audit records!
- **Expected protocol behavior:** Mutually exclusive billing buckets (`uncached_input`, `cached_read`, `cache_write`, `billable_output`, plus `reasoning` metadata) matching the approved spec §8; integer micro-dollar pricing with cache rates; persisted `cost_basis`; merged JSON objects in `raw_json`; Anthropic context tokens = `input + cache_read + cache_creation`.
- **Recommended correction:** Normalize inside each adapter's usage parser, pass `NormalizedUsage` directly without lossy `UsageInfo`, merge `raw_json` objects in `merge_from`, extend `ModelPricing` / `compute_cost_micros` with cache rates (and plan additive SQLite columns — keep billing *persistence* redesign out of Phase 3 unless explicitly approved per §12 Q3).
- **Required tests:** Table-driven usage + cost tests across all 4 providers (zero double-counting, cache read/write billing, Gemini thoughts billing, Anthropic `message_start`+`message_delta` `raw_json` merge, 100% cache hit, `MissingPricingExplicitZero` vs priced `$0.00`).

---

### 5.2 Important Findings

| ID | Summary | Exact Location | Root Cause / Impact | Recommended Fix |
| --- | --- | --- | --- | --- |
| **I-01** | Non-streaming `chat.completion` (`choices[].message`) silently dropped in `openai_chat.rs` & `transport/stream.rs`; hybrid `message`+`delta` edge gap in `runner.rs` | `openai_chat.rs:191`, `transport/stream.rs:165-221`, `client/runner.rs:733-748` | `delta.unwrap_or(choice)` misses `message`; `transport/stream.rs` has no `application/json` handler | Separate `decode_completion_json` from `decode_sse_json`; remove `unwrap_or(choice)` fallback |
| **I-02** | Non-streaming Responses `status: "failed"` without top-level `type` bypasses inline error detection | `openai_responses.rs:192-293`, `client/runner.rs:240-253` | `decode_sse_frame` checks only `type`/`event_name` | Check `status == "failed"` and top-level `error` in Responses `decode_completion_json` |
| **I-03** | Always sends `max_tokens` instead of `max_completion_tokens` for OpenAI o-series / `gpt-5` | `openai_chat.rs:153-155`, `turn/stream/http.rs:56-59`, `provider.rs:68-138` | No `uses_max_completion_tokens` capability; HTTP 400 with no retry on `o1`/`o3`/`o4`/`gpt-5` | Add capability flag (conservative for OpenAI o-series/`gpt-5`), keep `max_tokens` for legacy compat |
| **I-04** | Capability heuristics miss `gpt-5`, `gemini-3`, `claude-4-*`/`haiku-4-*`, and `streaming` flag is never checked | `openagent-protocol/src/models/provider.rs:14, 68-89, 104-114`; `discovery.rs:216-225` | `gpt-5` gets `reasoning: false, supports_temperature: true`; `discovery.rs` ignores `parallel_tool_calls`/`stream_usage` | Update `conservative_for` patterns; derive `parallel_tool_calls`/`stream_usage` in discovery; gate `streaming` |
| **I-05** | `openai_chat.rs` ignores `options.stream_reasoning`; `http.rs` sends `reasoning_effort` when `gateway` is `None` and ignores `stream_usage` | `openai_chat.rs:159-167`, `turn/stream/http.rs:29-36, 64-74` | Divergent gating across adapters and Stack A; 400 errors on non-reasoning models | Align `stream_reasoning` gating; add `reasoning_effort` / `parallel_tool_calls` 400 strip-retry |
| **I-06** | `openai_chat.rs` drops `Reasoning`/`Opaque` (`reasoning_content`, `reasoning_details`) on replay | `openai_chat.rs:76-112, 192-199` | Breaks DeepSeek thinking-mode tool loops and OpenRouter signed `reasoning_details` | Capture `reasoning_details` as provider-scoped `OpaqueBlock`; capability-gate `reasoning_content` replay |
| **I-07** | `http.rs` permanently mutates `transcript.json` on disk when stripping `reasoning_content` | `turn/stream/http.rs:177-191` | Strips `reasoning_content` and calls `atomic_write_json`, erasing reasoning history permanently | Strip only in the outbound request copy for the retry; keep `transcript.json` immutable |
| **I-08** | `OpaqueBlock::validate` for `(GeminiGenerateContent, "thought")` expects string instead of boolean `true` | `openagent-protocol/src/messages/opaque.rs:176-179` | Latent bug — Gemini uses `"thought": true` with `"text": "..."` | Validate boolean `"thought": true` + string `"text"` |
| **I-09** | `tool_choice` & `ResponseFormat` (structured outputs) missing from `CompileOptions` & all 4 adapters; Anthropic thinking conflict unguarded | `gateway/mod.rs:51-69`, all 4 adapters | Cannot constrain tool choice or structured output; Anthropic must reject forced `tool_choice` when `thinking` enabled | Add `ToolChoice`, `ResponseFormat`, `strict` to `CompileOptions` with per-provider compilation & Anthropic conflict guard |
| **I-10** | Gemini `functionDeclarations` sends raw JSON Schema in `parameters` (unsupported keywords) & lacks `thinkingConfig` | `gemini.rs:112-151`, `gateway/mod.rs:293-303` | `$schema`, `additionalProperties: false`, `const` fail under OpenAPI `parameters`; `includeThoughts` never sent | Support `parametersJsonSchema` (or sanitize for `parameters`); emit `thinkingConfig` when reasoning enabled |
| **I-11** | `openai_chat` tool-call assembly bugs: missing `index` collides on `0`; `events.rs` overwrites vs `sse.rs` appends `name`; `sse.rs` allows `id: ""` | `openai_chat.rs:205-228`, `events.rs:48-66, 95-115`, `sse.rs:116-132` | Non-compliant proxies double names (`"bashbash"`), wipe IDs, or merge parallel calls | Position fallback when `index` missing; ignore empty `id`/`name`; avoid doubling identical `name`; deduplicate duplicate `id` |
| **I-12** | MCP tool names lack 64-char truncation (`^[a-zA-Z0-9_-]{1,64}$`); read-only subagent reuses host `bash` description | `tool/tools/registry.rs:149-165, 209-219`; `subagent/request.rs:5-16` | Long MCP `server__tool` names rejected by OpenAI/Anthropic/Gemini; misleading subagent prompt | Deterministic `truncate_tool_name(64)` with hash suffix; dedicated read-only subagent `bash` description |
| **I-13** | Subagents bypass `ProviderAdapter`, fallbacks, per-model pricing, and SQLite billing on estimated turns (and mislabel missing-count objects as `Provider`) | `subagent/runner.rs:82-85, 178-184, 274-337`; `models/usage.rs:68-84` | Breaks on Anthropic/Gemini/Responses; `estimated` not propagated to parent | Migrate subagents in Phase 4; fix `UsageSource::Estimated` & `estimated` propagation note |
| **I-14** | Refusals ignored (`delta.refusal`, `message.refusal`, `response.refusal.*`, Anthropic `stop_reason: "refusal"`, Gemini `promptFeedback.blockReason` & policy reasons) | `openai_chat.rs:190-240`, `openai_responses.rs:205-292`, `anthropic.rs:302-310`, `gemini.rs:175-227` | Safety refusals & blocked prompts silently become empty `FinishReason::Stop` or `Other` | Add `FinishReason::{Refusal, Incomplete, PauseTurn}` / `RefusalDelta` (or map to `ContentFilter` + refusal text) |
| **I-15** | Clean EOF without terminal event reports `Ok` / `FinishReason::Stop`; `run_gateway_stream` ignores `res.finish_reason` | `transport/stream.rs:149, 200-221, 275-279`; `turn/stream/gateway.rs:68-159` | Truncated streams masquerade as normal completions | Track `saw_finish` / `saw_done`; surface premature EOF; propagate `finish_reason` to turn loop |
| **I-16** | `ManagedBackend` `/health` auth divergence between `discovery.rs` and `GatewayClient::probe` | `discovery.rs:51-55` vs `client/mod.rs:120-137`, `client/runner.rs:94-112` | Legacy sends auth headers on `ManagedBackend` `/health`; `GatewayClient::probe` sends `Credential::None` | Reconcile contract before Phase 4 migrates discovery (confirm if managed `/health` is public) |
| **I-17** | Cancelled / stalled / mid-stream-errored turns drop partial usage; Anthropic `opaque_blocks` ordering lost across `transcript.json` | `turn/stream/gateway.rs:69-71`, `turn/mod.rs:255-263, 299-302`, `turn/tool/batch.rs:53-58` | Partial upstream cost unrecorded; interleaved `[thinking1, text1, thinking2]` invalidates Anthropic replay | Return partial usage on cancel/mid-stream failure; preserve block-level ordering for opaque turns |

*(Also notable under Important: **Anthropic empty text blocks** emitted without filtering at `anthropic.rs:32-41, 86-88` → HTTP 400; **Gemini `ImageSource::Url` / `fileData`** silently dropped at `gemini.rs:45-53`; **`validate_replay`** omits dangling-call / adjacency / duplicate-result checks at `conversation.rs:163-194`; **inline error retryability** loses `error.type`/`error.code`/`status` and treats transient `overloaded_error`/`RESOURCE_EXHAUSTED` as non-retryable at `transport/stream.rs:242-256`; **`ProviderCompatibility::none()`** leaves empty `CanonicalMessage { blocks: [] }` at `compatibility.rs:197-202`.)*

### 5.3 Minor Findings

| ID | Summary | Location | Recommended Fix |
| --- | --- | --- | --- |
| **M-01** | `openai_chat::decode_sse_json` emits `Error("null")` for `"error": null` | `openai_chat.rs:180-186` | Guard with `!err.is_null()` |
| **M-02** | `openai_chat` & `gemini` loop over all `choices[]` / `candidates[]` without filtering index `0` | `openai_chat.rs:189-240`, `gemini.rs:175-228` | Filter to index `0` or track candidate/choice index |
| **M-03** | SSE `event: message` header shadows JSON `payload.type` | `openai_responses.rs:197-200`, `anthropic.rs:209-211` | Prefer `payload.get("type")` over generic `event_name == "message"` |
| **M-04** | URL normalization gaps: `normalize_api_base` misses `?query`/`#fragment` and `/responses`; `gemini.rs` case-sensitive suffix; `health_endpoint` misses `/anthropic` | `config/agent/http.rs:85-102`, `gemini.rs:21-35`, `discovery.rs:17-29` | Share one query/fragment-stripping normalizer helper |
| **M-05** | `extract_function_tool` emits `"input_schema": null` when `"parameters": null` | `gateway/mod.rs:297-300` | Filter `.filter(|v| v.is_object())` |
| **M-06** | Anthropic `temperature` clamped to `0.0..=2.0` (max allowed is `1.0`) | `settings/freehand.rs:226`, `anthropic.rs:177-182` | Clamp to `0.0..=1.0` inside `anthropic::compile_request` |
| **M-07** | `prompt_caching: true` hardcoded for all `AnthropicMessages` models; `TextBlock.cache_control` falls back to `null` | `provider.rs:98`, `anthropic.rs:38, 146-148` | Gate cleanly and omit `cache_control` if serialization fails |
| **M-08** | `openai_chat` strips `image_url.detail` on compile | `openai_chat.rs:36-48` | Forward `detail` from `img.extra` |
| **M-09** | `system` vs `developer` role not differentiated for OpenAI o-series / `gpt-5` | `openai_chat.rs:19-24` | Host/capability-scoped role selection (`api.openai.com` o-series/`gpt-5`) |
| **M-10** | `anthropic-beta` header hook absent; `ToolResultBlock.content` is `String`-only | `anthropic.rs:197`, `blocks.rs:175-182` | Optional beta header support; consider structured tool result content |
| **M-11** | `gemini` `discovery.rs` ignores `nextPageToken` pagination; `parse_anthropic_models` omits pricing | `discovery.rs:115-156, 248-329` | Paginate Gemini model list |
| **M-12** | `finish_without_tool_calls` drops `accum.reasoning` | `turn/usage_billing.rs:152-171` | Persist `reasoning_content` matching `batch.rs:45-52` |
| **M-13** | `account_turn_usage` estimated fallback bills primary provider/model after fallback | `turn/usage_billing.rs:117-128` | Pass `served_provider_override` / `served_model_override` on both branches |
| **M-14** | `run_gateway_stream` drops per-block `OmittedBlock` notices; `repair.rs` doesn't deduplicate duplicate tool results | `turn/stream/gateway.rs:72-84`, `transcript/repair.rs:21-25` | Include `OmittedBlock` detail; dedupe results in `repair.rs` |
| **M-15** | `CanonicalRole::System` in `messages` silently dropped by `anthropic`/`gemini`/`responses`; `User` block reordering in `responses`/`chat` | `anthropic.rs:27`, `gemini.rs:39`, `openai_responses.rs:24, 28-54`, `openai_chat.rs:30-75` | Document `options.system_prompt` contract; flush preceding parts before `ToolResult` |

### 5.4 Informational Findings

- **N-01 (`continuation.json` dead write confirmed — D2 Option A):** Repo-wide search confirms the sole reference to `continuation.json` is `session/freehand/turn/stream/gateway.rs:95-115` (reads only to append and rewrite). Zero production code sets `GatewayExecutionConfig.continuation` (`apps/desktop/src/app/turn.rs:287` hardcodes `None`). Safe to remove once approved.
- **N-02 (`#[allow(dead_code)] pub(crate) mod client;`):** Verified at `gateway/mod.rs:9-11` — zero callers outside `crates/openagent-runtime/src/gateway/`. Must stay until Phase 4.
- **N-03 (`runner.rs` vs `events.rs` accumulator duplication):** Unifying behind a single pure accumulator in Phase 3 eliminates duplicate tool-call/usage logic without touching `transport/` visibility.
- **N-04 (What already works well):** Header-based auth with `set_sensitive(true)` and zero query-string keys (`x-api-key`, `x-goog-api-key`, `x-bf-vk`, `Bearer`); `anthropic-version: 2023-06-01`; flat Responses tool schema; `temperature`/`top_p` suppression when Anthropic `thinking` is active; `redacted_thinking` verbatim capture/replay; cross-provider omission leaving canonical messages unmutated; `assistant` `content: null` on OpenAI tool calls; `stream_options` 400 strip-and-retry; untrusted `system`/`developer` transcript stripping; `GatewayClient`'s `BoundedSse` + `Utf8Carryover` + `CancelToken` + `ByteBudget` + redirect refusal.
- **N-05 (Phase 4 carry-forward defect in `batch.rs`):** Documented separately in §11. Do **not** modify in Phase 3.

---

## 6. Canonical IR and `GatewayClient` Integration Gaps

### 6.1 Canonical IR Additions Needed for Lossless 4-Provider Support

| Type / File | Current Gap | Minimal Phase 3 Addition |
| --- | --- | --- |
| `FinishReason` (`gateway/mod.rs`) | Missing `Incomplete`, `Refusal`, `PauseTurn` | Add `Incomplete`, `Refusal`, `PauseTurn` (keep `Other`) |
| `NormalizedStreamEvent` (`gateway/mod.rs`) | `[DONE]` conflated with `Finish(Stop)`; no refusal delta; no `SignatureDelta` / `ContentBlockStop` | Add `StreamDone`, `RefusalDelta(String)`, plus stateful decoder handling for thinking signatures & inline tool input |
| `NormalizedUsage` (`gateway/mod.rs`) | No cache-inclusive/exclusive contract; `merge_from` overwrites `raw_json` | Normalize inside each adapter to mutually exclusive `uncached_input_tokens`, `cached_read_tokens`, `cache_write_tokens`, `output_tokens` + separate `reasoning_tokens` (and `total_tokens()` / `context_input_tokens()` helpers); merge JSON objects in `merge_from` |
| `ToolResultBlock` (`protocol/messages/blocks.rs`) | Missing optional `name` (Gemini `functionResponse.name`) | Add optional `tool_name: Option<String>` with `#[serde(default)]` (plus adapter-level lookup map for legacy messages lacking it) |
| `CompileOptions` (`gateway/mod.rs`) | Missing `tool_choice`, `response_format` | Add `Option<ToolChoice>` and `Option<ResponseFormat>` (optional, backwards-compatible) |
| `OpaqueBlock::validate` (`protocol/messages/opaque.rs`) | Gemini `"thought"` expects string; `"thought_signature"` expects snake_case | Fix `"thought"` to boolean `true` (+ text) and `"thought_signature"` to camelCase `"thoughtSignature"` |
| `ModelCapabilities` (`protocol/models/provider.rs`) | Missing `uses_max_completion_tokens`, `structured_outputs`; `gpt-5`/`gemini-3`/`claude-4-*` gaps | Add with `#[serde(default)]` (or derive conservatively) to preserve `store.json` compatibility |

### 6.2 Full Non-Streaming `GatewayClient::complete()` Design (Preserving Phase 2 Guarantees)

Today `run_complete` (`client/runner.rs:212-274`) routes raw bytes through `decode_sse_frame`, hits `is_unsupported_non_streaming`, and discards content via `fold_event`.

**Recommended minimal Phase 3 design (zero duplication, zero Phase 2 regression):**

1. **Shared pure `EventAccumulator`** (new `crates/openagent-runtime/src/gateway/accumulate.rs`, `pub(crate)`):
   - Holds `text: String`, `reasoning: String`, `opaque_blocks: Vec<OpaqueBlock>`, `tool_calls: BTreeMap<usize, ToolCallAccum>`, `usage: NormalizedUsage`, `response_id: Option<String>`, `finish_reason: Option<FinishReason>`, `saw_done: bool`, `refusal: Option<String>`, `provider_metadata: Option<Value>`, `emitted_any_output: bool`, `inline_error: Option<String>`.
   - Provides `apply(&mut self, event: &NormalizedStreamEvent)` and `finalize(self, ...)`.
   - Consumed by **both** `transport/events.rs` (wrapping existing `process_events`/`finalize_tool_calls` without changing public signatures!) and `client/runner.rs::run_complete`.
2. **Dedicated `ProviderAdapter::decode_completion_json(self, target, payload: &Value) -> CompletionDecode`**:
   - `run_complete` reads the bounded UTF-8 body (`max_complete_body_bytes` unchanged), rejects literal `"[DONE]"` and invalid JSON with **`GatewayError::Protocol`**, checks inline errors first across all 4 wire shapes (returning redacted **`GatewayError::Inline`**), and calls `decode_completion_json`.
   - Each adapter implements true non-streaming decoding:
     - `openai_chat`: `choices[0].message` (`content`, `reasoning_content`/`reasoning`/`reasoning_details`, `refusal`, `tool_calls`, `finish_reason`, `id`, `usage`).
     - `openai_responses`: top-level `output[]` (`message`/`output_text`/`refusal`, `reasoning`+`encrypted_content`, `function_call`), `id`, `status`/`incomplete_details`, `usage`, `error` even without `type`.
     - `anthropic`: top-level `type: "message"` (`content[]`: `text`, `thinking`+`signature`, `redacted_thinking`, `tool_use`), `id`, `stop_reason`, `usage`.
     - `gemini`: `candidates[0].content.parts[]` (`text`, `thought`, `thoughtSignature`, `functionCall`), `finishReason`, `promptFeedback.blockReason`, `usageMetadata`.
   - Unknown HTTP 200 JSON shapes (e.g., `{"ok": true, "unexpected": 1}`) return `DecodedCompletion::Unrecognized { detail }`.
3. **Preserve `GatewayOutcome` for `stream()` and extend `DecodedCompletion::Normalized`**:
   ```rust
   pub(crate) struct CompletionResult {
       pub(crate) outcome: GatewayOutcome,          // preserves finish_reason, usage, response_id, omitted_blocks, bytes_received
       pub(crate) text: String,
       pub(crate) reasoning: String,
       pub(crate) tool_calls: Vec<CompletedToolCall>,
       pub(crate) opaque_blocks: Vec<OpaqueBlock>,
       pub(crate) refusal: Option<String>,
       pub(crate) provider_metadata: Option<serde_json::Value>,
   }
   ```
   - `CompletionOutcome.raw_body` remains optional (`retain_raw_body`, default `false`, bounded).
   - **All Phase 2 guarantees untouched**: admission reservation, `overall_deadline`, `CancelToken`/`rt_cancel` race precedence, `max_complete_body_bytes`, redirect refusal, pre-I/O endpoint/header/credential validation, `RedactedMessage` scrubbing, `pub(crate)` visibility, and `#[allow(dead_code)] mod client;`.

---

## 7. Streaming and Non-Streaming Correctness Gaps

1. **Stateful stream decoding is required** — create `ProviderAdapter::new_stream_decoder(self, target) -> StreamDecoder` (closed 4-variant enum, zero heap trait objects) holding:
   - `Anthropic`: per-`index` active `thinking` buffer (`thinking` text + `signature` text + extra fields), per-`index` `tool_use` inline `input` fallback, `message_start` ID.
   - `OpenAiResponses`: per-`output_index`/`item_id` active `function_call` (`id`, `call_id`, `name`, accumulated `arguments`, saw-delta flag), `saw_function_call` flag.
   - `Gemini`: turn-scoped monotonic `fc_index` & unique ID fallback generator, `saw_function_call` flag.
   - `OpenAiChat`: `saw_choice_finish`, per-`index` `id`/`name` hygiene (optional `StreamDecoder` variant for consistency).
2. **Terminate-event fidelity**:
   - Never let `[DONE]` overwrite a real `FinishReason`.
   - Track `saw_finish` / `saw_done`; distinguish clean terminal completion from premature TCP/EOF truncation.
3. **Malformed frame/body policy**:
   - `complete()`: malformed JSON, non-object root, or literal `"[DONE]"` → `Err(GatewayError::Protocol)`.
   - `stream()`: malformed non-empty JSON frame (especially `event: error`) → emit diagnostic / `NormalizedStreamEvent::Error` (instead of silently dropping in `gateway/mod.rs:274-276`).
4. **Legacy Stack B UTF-8 / buffer limits**:
   - `transport/events.rs` uses `BufReader::read_line` (errors on invalid UTF-8) and unbounded `SseDecoder`. Phase 2's `GatewayClient` already solves this via `Utf8Carryover` + `BoundedSse`; full production switch happens in Phase 4.

---

## 8. Required Provider Contract-Test Matrix

### 8.1 Existing False-Positive / Defect-Masking Tests (Must Be Fixed or Replaced in Phase 3)

| Test | File:Line | Why It Is a False Positive / Blind Spot |
| --- | --- | --- |
| `anthropic_preserves_signed_thinking_and_omits_on_openai_switch` | `gateway/tests/adapters.rs:9-48` | Hand-crafts `OpaqueBlock`, never calls `decode_sse_frame` (missed **C-05**), never asserts `body["max_tokens"]`/`body["thinking"]` (missed **C-06**) |
| `responses_adapter_preserves_previous_response_id_and_reasoning_item` | `gateway/tests/adapters.rs:51-106` | Never puts a reasoning `OpaqueBlock` into `stored`; never decodes `response.output_item.done` |
| `gemini_adapter_encodes_without_query_key_and_decodes_thought_signature` | `gateway/tests/adapters.rs:113-173` | Never replays decoded `OpaqueBlock` (missed **C-01**, **C-04**); never tests tools (missed **C-02**, **C-03**); never asserts `ReasoningDelta` or `Finish` |
| `stream_delivers_all_events_before_terminal` | `gateway/tests/client/facade/stream.rs:16-30` | Sends only `finish_reason: "stop"` before `[DONE]`, masking **C-09** |
| `complete_and_stream_agree_on_delta_shaped_payload` | `gateway/tests/client/facade/ops.rs:207-230` | Passes SSE delta / `response.completed` event as non-streaming JSON body instead of real non-streaming provider payloads |
| `complete_returns_unrecognized_for_non_streaming_provider_payloads` | `gateway/tests/client/facade/ops_security.rs:477-540` | Intentionally locks in Phase 2 `Unrecognized`; update per provider as decoders land (keep a dedicated truly-unknown JSON test) |
| `vision_base64_block_passes_through_unchanged` | `session/freehand/tests/core_loop.rs:268-329` | Passes only on Stack A (`http.rs`), masking that Stack B (`convert.rs:28-34`) drops all images (**C-13**) |
| `gateway/tests/streaming.rs` (all 3 tests) | `gateway/tests/streaming.rs:1-252` | OpenAI Chat only; zero Anthropic, Responses, or Gemini streaming tests; never checks `tool_calls`/`length` before `[DONE]` |
| `probe_managed_backend_ignores_credential_and_redacts_500_503` | `gateway/tests/client/facade/ops_security.rs:491` | Conflicts with `discovery.rs:51-55` (**I-16**) |

### 8.2 Required Contract Tests & Realistic Wire Fixtures (All 4 Providers)

Store realistic redacted JSON / `.sse` wire fixtures under `crates/openagent-runtime/src/gateway/tests/fixtures/{openai_chat,openai_responses,anthropic,gemini}/`:

| Contract Test Scenario | OpenAI Chat | OpenAI Responses | Anthropic Messages | Gemini Native |
| --- | :---: | :---: | :---: | :---: |
| Golden compile: system, roles, tools, params, capability gating | Req | Req | Req | Req |
| `max_completion_tokens` / `gpt-5` / `gemini-3` / `claude-4` caps | Req | Req | Req | Req |
| Thinking / reasoning budget & headroom (`Low`/`Medium`/`High`, `None`/small `max_tokens`) | Req | Req | Req | Req |
| Multimodal images (base64 + URL + `detail`) through `convert.rs` → adapter | Req | Req | Req | Req (incl. URL omit/error) |
| Streaming SSE: text + reasoning + opaque block + signature round-trip into Turn 2 compile | Req (`reasoning_details`) | Req (`encrypted_content`) | Req (`thinking` + `signature_delta` + `redacted_thinking`) | Req (`thoughtSignature` on text & FC) |
| Streaming parallel tool calls (2–3 tools, multi-chunk, fragmented args, missing `index`, zero-arg / inline `input`) | Req | Req (`.delta` + `.done` + `output_item.done`) | Req (inline `input` + empty `{}`) | Req (multi-chunk + real `id` + cross-turn bash) |
| Multi-turn parallel tool result coalescing & ordering (`tool_result` before `text`/`image`) | Req | Req | Req | Req (`functionResponse.name == fn`) |
| Malformed / truncated tool JSON args + `finish_reason: Length` non-execution | Req | Req | Req | Req |
| `tool_choice` + `parallel_tool_calls` + structured outputs (incl. Anthropic thinking conflict) | Req | Req | Req | Req (`parametersJsonSchema`/sanitize) |
| Finish reasons (`stop`, `tool_calls`, `length`, `content_filter`, `refusal`, `incomplete`, `MALFORMED_FUNCTION_CALL`, `promptFeedback.blockReason`) + `[DONE]` preservation | Req | Req | Req | Req |
| Non-streaming `complete()` real wire payload (text, reasoning, tools, refusal, usage, `id`, metadata) | Req | Req | Req | Req |
| Inline HTTP 200 errors (with/without `type`, `"error": null`, transient vs fatal) & malformed JSON / literal `"[DONE]"` | Req | Req | Req | Req |
| Premature EOF without terminal event | Req | Req | Req | Req |
| Usage normalization (input/output/cached_read/cache_write/reasoning, `merge_from` `raw_json`, 100% cache hit, unpriced vs `$0.00`) | Req | Req | Req | Req |
| Cross-provider replay switch (A → B → A) preserving unmutated history & reporting `omitted_blocks` | Req | Req | Req | Req |
| URL normalization (trailing slash, `/v1`, `/v1beta`, `/anthropic`, `/responses`, `?query`, `#fragment`) | Req | Req | Req | Req |
| Bifrost vs direct BYOK headers & `event: message` SSE wrapping | Req | Req | Req | Req |
| MCP tool name > 64 chars truncation + collision hash + schema sanitization | Req | Req | Req | Req |

---

## 9. Cross-Provider Compatibility and Regression Risks

1. **Switching between providers with signed/encrypted opaque blocks** (Anthropic ↔ OpenAI ↔ Gemini):
   - `ProviderCompatibility::none()` (`gateway/mod.rs:231`) safely omits foreign opaque blocks without mutating stored messages.
   - **Risk:** Emptying an assistant message that contained *only* opaque blocks leaves `CanonicalMessage { blocks: [] }` (`compatibility.rs:197-202`), which can create consecutive same-role turns in Anthropic/Gemini if not pruned before coalescing.
2. **Switching between OpenAI Chat thinking models and non-thinking models** (e.g., DeepSeek R1 → GPT-4o):
   - Today `http.rs:177-191` permanently erases `reasoning_content` from `transcript.json` on disk; Phase 3 must keep `transcript.json` immutable and strip outbound only.
3. **Fallback chains with `tool_use.id` formats**:
   - Synthetic IDs or OpenAI `call_...` IDs work across OpenAI/Responses; Anthropic requires `^[a-zA-Z0-9_-]+$`; Gemini requires `functionResponse.name` to match the declared function name.
4. **Usage double-counting during cross-provider billing**:
   - Normalizing to mutually exclusive billing buckets inside each adapter removes all ambiguity for `compute_cost_micros`, provided **every** caller (`transport/stream.rs`, `client/runner.rs`, `turn/usage_billing.rs`, and later `subagent/runner.rs`) treats `NormalizedUsage` under the exact same contract.
5. **Phase 2 regression risk**:
   - Changing `GatewayClient::complete()` return shape could disturb `gateway/tests/client/facade/*` tests that assert `Unrecognized` — keep `DecodedCompletion::Unrecognized` for truly unknown payloads and update only the 4 real-provider assertions as each decoder lands.

---

## 10. Recommended Phase 3 Scope and Architecture

**Strictly additive/corrective inside `crates/openagent-runtime/src/gateway/` and `crates/openagent-protocol/src/`** (plus targeted `convert.rs` / `registry.rs` / `usage_billing.rs` fixes only where approved in §12). **Zero migration of main-agent, subagent, or UI event-pump execution paths. Zero retirement of legacy paths.**

### Recommended Phased Slice Order Inside Phase 3

1. **Slice 3.1 — Canonical IR & Validator Fixes (`openagent-protocol` + `gateway/mod.rs`):**
   - Fix `opaque.rs` Gemini `thoughtSignature` (camelCase) and `thought` (boolean).
   - Add `FinishReason::{Incomplete, Refusal, PauseTurn}`, `NormalizedStreamEvent::{StreamDone, RefusalDelta}`, `ToolResultBlock.tool_name`, `CompileOptions::{tool_choice, response_format}`, `NormalizedUsage` inclusive/exclusive normalization + JSON object merge in `merge_from`.
   - Fix `extract_function_tool` (`parameters: null`), `conservative_for` (`gpt-5`, `gemini-3`, `claude-4`), and shared URL normalizer helper.
   - Add `truncate_tool_name(64)` in `tool/tools/registry.rs`.
2. **Slice 3.2 — Shared `EventAccumulator` & Stateful `StreamDecoder`:**
   - Add `gateway/accumulate.rs` (pure shared accumulator used by `transport/events.rs` and `client/runner.rs`).
   - Add `ProviderAdapter::new_stream_decoder` (`StreamDecoder` enum) + `ProviderAdapter::decode_completion_json`.
   - Fix `[DONE]` preservation, zero-arg `"{}"` normalization, `name` overwrite/append hygiene, empty `id: ""` guard, malformed JSON error handling, and premature EOF tracking.
3. **Slice 3.3 — Four Provider Adapters + `convert.rs`:**
   - `gemini.rs`: `functionResponse.name` lookup, turn-scoped `fc_index` + `fc.id`, no duplicate opaque part emission, `Tool` coalescing, `parametersJsonSchema`/sanitizer, `thinkingConfig`, `promptFeedback` & full `finishReason`, `decode_completion_json`, `ImageSource::Url` handling, `thoughtsTokenCount` normalization.
   - `anthropic.rs`: stateful `thinking` + `signature_delta` + `content_block_stop`, `budget_tokens` headroom, `Tool` coalescing + `tool_result`-before-`text` ordering + leading `user`, inline `tool_use.input`, empty text filtering, `temperature` clamp `0.0..=1.0`, `refusal`/`model_context_window_exceeded`, `tool_choice` + thinking conflict guard, `decode_completion_json`, cache-excluded input normalization.
   - `openai_chat.rs`: `max_completion_tokens` cap, `stream_reasoning` gating, `reasoning_details` opaque replay, `refusal`, `"error": null` guard, choice index `0` filter, `index` fallback, `tool_choice`/`response_format`, `decode_completion_json`, cached-inclusive input normalization.
   - `openai_responses.rs`: `store: false` + `include: ["reasoning.encrypted_content"]`, stateful `output_item.added` / `function_call_arguments.delta` / `.done` / `output_item.done`, `response.incomplete`, `response.created`, `refusal`, `reasoning_text.delta`, `event: message` precedence fix, non-empty `item.id` check, `decode_completion_json`, `FinishReason::ToolCalls`.
   - `convert.rs`: preserve `Image` blocks (`base64` + `url` + `detail`), `reasoning_content`/`reasoning_details`, non-string tool content, malformed JSON string preservation (no `{}` coercion).
4. **Slice 3.4 — `GatewayClient::complete()` Full Canonical Support:**
   - Wire `decode_completion_json` + `EventAccumulator` into `client/runner.rs::run_complete`, returning `DecodedCompletion::Normalized(CompletionResult)` with full content/reasoning/tool calls/opaque blocks/refusal/usage/finish reason/response ID/provider metadata while preserving every Phase 2 guarantee.
5. **Slice 3.5 — Wire Fixture & Contract Test Suite:**
   - Replace false-positive assertions; add full streaming + non-streaming + error + replay + usage + Bifrost/BYOK contract tests across all 4 providers.
   - Keep `#[allow(dead_code)] pub(crate) mod client;` intact and leave `turn/stream/{http,sse}.rs`, `subagent/runner.rs`, and `apps/desktop/src/app/turn.rs` unmigrated.

---

## 11. Explicit Phase 4 Carry-Forward Requirements

**Do NOT implement in Phase 3.** Track as mandatory blocking requirements for Phase 4 (execution migration):

1. **Transcript fidelity on mid-batch cancellation (`session/freehand/turn/tool/batch.rs`)**:
   - Lines `30-60` (persist assistant `tool_calls` upfront), `73` (`deferred_results`), `104-107` / `241-244` / `277-280` (early `emit_batch_cancel` + `BatchOutcome::Stop` skipping the flush loop at `347-356`), `245-263` / `281-300` / `extensions.rs:182-186` (early `PolicyRevoked`/`LeaseConflict` dropping `deferred_results`), and `transcript/repair.rs:10-65` (`INTERRUPTED_TOOL_RESULT`).
   - Phase 4 must flush completed/denied `deferred_results` before cancellation/stop returns and only synthesize `INTERRUPTED_TOOL_RESULT` for genuinely unexecuted calls, with a byte-for-byte regression test.
2. **Main-agent turn migration** (`session/freehand/turn/mod.rs:255-260`) onto `GatewayClient` + unified `RecoveryCoordinator` (absorbing `stream_options`, `reasoning_content` non-mutating strip-retry, `reasoning_effort` retry, `context_overflow` compaction, and `schema_reject`).
3. **Subagent migration** (`session/freehand/subagent/runner.rs`) onto `GatewayClient` + `ProviderAdapter` + per-model pricing + SQLite billing (including `UsageSource::Estimated` and parent `estimated` propagation).
4. **GPUI event-pump migration** (`apps/desktop/src/app/turn.rs:344, 402, 415`) from unbounded `std::sync::mpsc` + 16 ms poll to Phase 2's bounded receiver.
5. **Remove temporary `#[allow(dead_code)]` on `pub(crate) mod client;`** (`crates/openagent-runtime/src/gateway/mod.rs:9-11`) once production consumers wire in.
6. **Reconcile `ManagedBackend` `/health` auth divergence** (`discovery.rs:51-55` vs `GatewayClient::probe`) when discovery migrates to `GatewayClient`.
7. **Legacy retirement (Phase 6, only after proven parity)**: retire `turn/stream/{http,sse}.rs`, `reqwest` `blocking` (once `mcp/http.rs` migrates), and legacy blocking `apply_auth`.
8. **SQLite `billed_usage` schema expansion** (if deferred from Phase 3 per §12 Q3): add `cached_read_tokens`, `cache_write_tokens`, `reasoning_tokens`, `cost_basis` columns and eliminate `f64` round-trip in `usage.rs`.
9. **Live Bifrost verification** against the running Kiri `openagent-bifrost` container (`OPENAGENT_LIVE_GATEWAY=1`) including `stream_options.include_usage`, Anthropic route, and Gemini pass-through route verification.

---

## 12. Open Architectural Decisions Requiring Approval

Before starting Phase 3 implementation planning, please approve or choose on the following decisions:

1. **Q1 — Stateless vs `previous_response_id` for OpenAI Responses (`continuation.json`)**
   - *(Recommended)* **Option A (confirm D2):** Force `store: false`, include `["reasoning.encrypted_content"]`, never send `previous_response_id`, and delete the dead `continuation.json` write in `turn/stream/gateway.rs:94-115`.
   - **Option B:** Keep `continuation.json` and build delta-only `input` slicing bound to `(provider_id, api_kind, model_id, transcript_revision)`.
2. **Q2 — Gemini `thoughtSignature` replay representation**
   - *(Recommended)* **Option A:** Store `thoughtSignature` as metadata on the matching `ToolCallBlock` / `TextBlock` (so replay emits one part cleanly without deduplication heuristics), using `OpaqueBlock` only for pure `thought` / detached signature parts; update `opaque.rs` to validate camelCase `"thoughtSignature"` and boolean `"thought"`.
   - **Option B:** Keep storing full `part.clone()` in `OpaqueBlock` and add deduplication logic in `gemini::compile_request`.
3. **Q3 — Scope of billing/usage changes in Phase 3**
   - *(Recommended)* **Option A:** Normalize `NormalizedUsage` (mutually exclusive buckets + `merge_from` JSON merge) and fix `compute_cost_micros` cache-rate math in Phase 3, while keeping `billed_usage` SQLite **schema migrations** deferred to Phase 4 (no billing persistence redesign in Phase 3).
   - **Option B:** Include additive `billed_usage` migration columns (`cached_read_tokens`, `cache_write_tokens`, `reasoning_tokens`, `cost_basis`) in Phase 3.
4. **Q4 — Surgical fix in legacy `turn/stream/sse.rs` & `http.rs` vs leaving untouched until Phase 4**
   - *(Recommended)* **Option A (strict Phase 3 boundary):** Leave `turn/stream/{http,sse}.rs` untouched in Phase 3 and fix everything inside `gateway/`, `openagent-protocol/`, and `convert.rs`; Stack A retires when Phase 4 migrates main turns onto `GatewayClient`.
   - **Option B:** Apply two minimal surgical fixes to Stack A now (inline `{"error": ...}` check in `sse.rs` + stop disk-mutating `transcript.json` in `http.rs`) to protect active default-path users before Phase 4.
5. **Q5 — Malformed SSE `data:` JSON frame handling**
   - *(Recommended)* **Option A:** Strict `GatewayError::Protocol` in `complete()` (including literal `"[DONE]"`), and emit `NormalizedStreamEvent::Error` (or structured warning event) on malformed `event: error` frames in `stream()`, while logging and tracking non-error corrupt frames.
   - **Option B:** Fail the stream immediately with `GatewayError::Protocol` on *any* unparseable non-empty SSE `data:` frame.
6. **Q6 — Gemini tool schema strategy (`parametersJsonSchema` vs sanitizer)**
   - *(Recommended)* **Option A:** Use OpenAPI-safe sanitizer for `parameters` by default (maximally compatible with Gemini v1beta + proxies/Bifrost), with an explicit opt-in capability flag for `parametersJsonSchema`.
   - **Option B:** Emit `parametersJsonSchema` directly for all `GeminiGenerateContent` targets (requires verifying Bifrost/older Gemini support).
7. **Q7 — `GatewayClient::complete()` return shape**
   - *(Recommended)* **Option A:** Keep `GatewayOutcome` unchanged for `stream()` and return `DecodedCompletion::Normalized(CompletionResult)` (wrapping `outcome: GatewayOutcome` plus `text`, `reasoning`, `tool_calls`, `opaque_blocks`, `refusal`, `provider_metadata`) for `complete()`.
   - **Option B:** Add content/tool-call fields directly onto `GatewayOutcome` (changes `stream()`'s terminal type even when streaming emits via sink).
8. **Q8 — `ToolResultBlock` `tool_name` field**
   - *(Recommended)* **Option A:** Add `#[serde(default)] tool_name: Option<String>` on `ToolResultBlock` **and** keep the `tool_call_id -> name` lookup fallback in `gemini::compile_request` for existing stored transcripts.
   - **Option B:** Rely solely on the `tool_call_id -> name` lookup map in `gemini::compile_request` (zero `openagent-protocol` change).

---

## 13. Verification Statement

- **Mode:** Strictly read-only investigation.
- **Files modified:** None (only this new report under `docs/superpowers/specs/`).
- **Commands executed:** Read-only directory listings and file reads across `docs/`, `crates/openagent-runtime/`, and `crates/openagent-protocol/`, plus authoritative official documentation web searches for OpenAI, Anthropic, and Google Gemini APIs.
- **Git / Docker / data:** Zero commits, zero branches, zero worktrees, zero Docker/Bifrost/DB/credential/user-data changes.
- **Coordinator spot-check:** Directly re-read `opaque.rs:150-200`, `gemini.rs:45-235`, `anthropic.rs:160-295`, `gateway/mod.rs:255-295`, and `client/runner.rs:695-770` to confirm exact lines and code behavior for the highest-severity findings.
- **Status:** Complete — awaiting approval of §10 and §12 before planning or implementation.
