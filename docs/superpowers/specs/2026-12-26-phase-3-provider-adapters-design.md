# Phase 3 Technical Design Specification — Provider Adapter Correctness and Protocol Contract Verification

> **Status:** Finalized design specification incorporating independent hostile design review (§21), approved defaults **D1–D2**, and mandatory implementation safeguards (§22). Approved for `writing-plans`.
> **Date:** 2026-12-26
> **Inputs:**
> - [`2026-12-26-phase-3-provider-adapters-investigation.md`](2026-12-26-phase-3-provider-adapters-investigation.md)
> - [`2026-12-26-phase-3-eng-review.md`](2026-12-26-phase-3-eng-review.md)
> - [`2026-12-26-phase-2-async-gateway-foundations-design.md`](2026-12-26-phase-2-async-gateway-foundations-design.md)
> - [`2026-12-25-openagent-llm-gateway-design.md`](2026-12-25-openagent-llm-gateway-design.md)
> - [`docs/known-gaps.md`](../../known-gaps.md)
> **Scope discipline:** Zero application source modifications, zero dependency changes, zero production execution migration, zero Docker/database/credential/user-data changes, zero commits/branches/worktrees.
> **Note on brainstorming skill:** `C:\Users\bharg\.gemini\plugins\superpowers\skills\brainstorming\SKILL.md` was not present on disk in this session; design proceeded directly from first principles against the approved inputs and repository source.

---

## 1. Executive Summary and Approved Decisions

Phase 3 corrects protocol encoding, stateful streaming decoding, non-streaming completion decoding, tool-call validation, reasoning/signature replay, multimodal conversion, turn coalescing, capability gating, and usage normalization across all four supported wire APIs (`OpenAiChatCompletions`, `OpenAiResponses`, `AnthropicMessages`, `GeminiGenerateContent`). It also closes the Phase 2 `GatewayClient::complete()` gap (`DecodedCompletion::Unrecognized`), wires the shared stateful `StreamDecoder` into the existing blocking `gateway/transport/stream.rs`, and applies narrowly scoped protocol safety fixes to legacy `turn/stream/{http,sse}.rs`, `turn/tool/batch.rs`, and `subagent/runner.rs` without migrating production execution paths.

### Binding Architectural Decisions (Q1–Q8 + R1–R4)

| ID | Decision | Binding Contract in This Specification |
| --- | --- | --- |
| **Q1** | Stateless OpenAI Responses | Emit `store: false` and capability-gated `include: ["reasoning.encrypted_content"]`; reject `previous_response_id` combined with full transcript replay; delete dead `continuation.json` read/write code in `turn/stream/gateway.rs:95-115` without deleting existing user files. |
| **Q2** | Gemini `thoughtSignature` ownership | Attach `thought_signature` (`thoughtSignature` on wire) directly to owning `TextBlock` / `ToolCallBlock`; single authoritative owner; preserve exact part order; prevent duplicate replay parts by construction; fix camelCase `thoughtSignature` & boolean `thought: true` validation in `opaque.rs`; stay backward-compatible with historical `OpaqueBlock`s. |
| **Q3** | Usage normalization vs billing redesign | Normalize mutually exclusive token buckets, `context_input_tokens()`, unknown-as-`None`, and `raw_json` deep-merge in Phase 3 — **and** update existing usage callers (`convert.rs::compute_cost_micros`, `turn/stream/gateway.rs`, `turn/usage_billing.rs`) to read `context_input_tokens()` / `has_any_tokens()` so Phase 3 compiles and never double-subtracts cached tokens. **Defer** SQLite `billed_usage` migration, `ModelPricing` cache rates, `CostBasis` persistence, `f64`→`i64` cleanup, and cost attribution to **Phase 5**. |
| **Q4** | Legacy execution boundaries | Keep existing production execution dispatch (`turn/mod.rs:255-260`) until Phase 4. Permit only narrowly scoped safety fixes: inline error + `finish_reason` + refusal + tool-id/name hygiene in `turn/stream/sse.rs`; outbound-only non-mutating `reasoning_content` strip + `stream_usage` gating + R3 `reasoning_effort` decoupling in `turn/stream/http.rs`. |
| **Q5** | Malformed responses & tool args | Return `GatewayError::Protocol` for malformed recognized payloads (and literal `"[DONE]"` in `complete()`). Distinguish unknown extension events from corrupt known events. Never coerce malformed/truncated tool arguments into `{}` or execute incomplete/malformed/truncated/cancelled tool calls. Keep legitimate zero-arg tools valid (`{}`). |
| **Q6** | Gemini schema encoding | Add `supports_parameters_json_schema: bool` (default `false`). Use `parametersJsonSchema` only where verified supported; otherwise run strict OpenAPI-subset validator/translator returning `CompileError::UnsupportedSchema` instead of silently weakening constraints. |
| **Q7** | Streaming vs non-streaming outcomes | Preserve `GatewayOutcome` for `stream()` (no unbounded accumulation). Introduce `CompletionResult` inside `DecodedCompletion::Normalized(CompletionResult)` for `complete()`, sharing normalization primitives with `stream()`. |
| **Q8** | Tool result names | Add optional `tool_name` (`toolName` on wire) on `ToolResultBlock`. Resolve missing names from the matching prior `ToolCall.name`. Explicitly reject mismatches and unresolved names. **Never** substitute `tool_call_id` for a function name. |
| **R1** | Shared `StreamDecoder` in blocking transport | Update `gateway/transport/stream.rs` to consume the new per-request stateful `StreamDecoder` (independent state per attempt/request). No migration of main turns/subagents onto `GatewayClient`. Document remaining legacy transport resource-limit weaknesses for Phase 4 (§12.3). |
| **R2** | `camelCase` metadata serialization | Rust fields `thought_signature`, `tool_name`, `raw_arguments`, `item_id` serialize as `thoughtSignature`, `toolName`, `rawArguments`, `itemId` matching `blocks.rs`'s `#[serde(rename_all = "camelCase")]`. Prevent alias/promoted-key collisions in flattened `extra: BTreeMap<String, Value>` and reject raw duplicate JSON keys via strict deserialization (§4.3). |
| **R3** | Decouple UI `stream_reasoning` from wire enablement | Separate (1) model capabilities, (2) reasoning enablement & effort, (3) provider thinking budgets, (4) user-visible `stream_reasoning` presentation, and (5) mandatory replay metadata preservation. Disabling `stream_reasoning` must **never** discard signatures, encrypted content, or replay metadata (§8.1). |
| **R4** | `ToolResultBlock.content` stays `String` | Keep `ToolResultBlock.content: String` in Phase 3. Losslessly JSON-serialize structured JSON tool results (never collapse to `""`). Explicitly reject/diagnose unsupported multimodal tool results with Phase 4 carry-forward. Preserve ordinary user multimodal image input across Phase 3 (§4.4, §8.3). |

### Non-Goals and Strict Phase Boundaries

- **Not in Phase 3:** Main-agent turn migration, subagent execution migration, GPUI event-pump migration, `RecoveryCoordinator` unification, removing `#[allow(dead_code)] pub(crate) mod client;`, native multimodal `ToolResultBlock` content, SQLite `billed_usage` migration, `ModelPricing` cache rates, `CostBasis` persistence, cost attribution redesign, retiring `turn/stream/{http,sse}.rs`, changing Docker/Bifrost/DB/credentials/user data.

---

## 2. Current vs Proposed Architecture

### Current State (Three Divergent Stacks)

```text
Main Turn (turn/mod.rs:255-260)
 ├─ OpenAI Chat w/o fallbacks ──▶ Stack A: turn/stream/{http,sse}.rs
 │     • Ignores inline SSE errors & finish_reason; mutates transcript.json on strip
 │     • Bypasses ProviderAdapter & convert.rs (so vision tests only pass here!)
 └─ All other routes ───────────▶ Stack B: turn/stream/gateway.rs
       • convert.rs (drops images, reasoning, non-string tool results, coerces args→{})
       • ProviderAdapter::compile (no ToolChoice/ResponseFormat, Gemini bugs, Anthropic 1-tok bug)
       • transport/stream.rs (BufReader::read_line, unbounded SseDecoder, stateless decode_sse_frame)
       • transport/events.rs (process_events clobbers finish_reason on [DONE])
       • dead continuation.json write
Subagent (subagent/runner.rs) ──▶ Hardcoded POST /chat/completions, stream: false, coerces args→{}
Phase 2 (gateway/client/*) ─────▶ Stack C: isolated async GatewayClient (#[allow(dead_code)])
       • BoundedSse + Utf8Carryover + CancelToken + ByteBudget + Admission + redirect none
       • Reuses stateless decode_sse_frame & metadata-only fold_event
       • complete() returns DecodedCompletion::Unrecognized for real non-streaming bodies
```

### Proposed Phase 3 Target State (One Canonical Contract, Zero Execution Migration)

```text
                    ┌──────────────────────────────────────────────────────────┐
                    │ openagent-protocol                                       │
                    │  • blocks.rs: thoughtSignature, toolName, rawArguments,  │
                    │    itemId (camelCase, serde(default), strict dup/conflict│
                    │    checks, BlockValidationError::MetadataConflict)       │
                    │  • opaque.rs: Gemini thoughtSignature + bool thought     │
                    │  • conversation.rs: validate_replay (Q2/Q5/Q8/dupes)     │
                    │  • compatibility.rs: prune empty messages (F-05)         │
                    │  • models/provider.rs: conservative caps + 5 new flags   │
                    └──────────────────────────┬───────────────────────────────┘
                                               ▼
                    ┌──────────────────────────────────────────────────────────┐
                    │ openagent-runtime::gateway (shared core)                 │
                    │  • url.rs: replaces normalize_api_base; shared normalizer│
                    │  • alias.rs: ToolAliasMap (<=64, sha256, reversible)     │
                    │  • limits.rs: DecoderLimits (no gateway::client dep!)    │
                    │  • schema.rs: strict Gemini translator (Q6) + M-05       │
                    │  • mod.rs: FinishReason, ToolChoice, ResponseFormat,     │
                    │    CompileOptions, CompileError, NormalizedUsage (Q3),   │
                    │    NormalizedStreamEvent (incl. StreamDone, RefusalDelta)│
                    │  • decoder.rs: closed 4-variant stateful StreamDecoder   │
                    │  • accumulate.rs: bounded pure EventAccumulator          │
                    │  • 4 adapters: compile_checked + StreamDecoder +         │
                    │    decode_completion_json (openai_chat, responses,       │
                    │    anthropic, gemini)                                    │
                    └───────────┬───────────────────────────────┬──────────────┘
                                │                               │
             (R1: shared decoder)                               │ (Q7: shared decoder + CompletionResult)
                                ▼                               ▼
┌─────────────────────────────────────────┐   ┌─────────────────────────────────────────┐
│ Stack B: gateway/transport/stream.rs    │   │ Stack C: gateway/client/* (pub(crate))  │
│  • Per-attempt StreamDecoder (unique    │   │  • GatewayLimits + DecoderLimits        │
│    id_seed) + EventAccumulator::into_*  │   │  • stream() -> GatewayOutcome (bounded) │
│  • Carries thought_signature, item_id,  │   │  • complete() -> CompletionOutcome      │
│    raw_arguments into transcript (Q2!)  │   │    { DecodedCompletion::Normalized(     │
│  • Keeps blocking I/O & retry/recovery  │   │      CompletionResult) | Unrecognized } │
│  • convert.rs (lossless + diagnostics)  │   │  • GatewayError::Inline honors hint     │
└─────────────────────────────────────────┘   └─────────────────────────────────────────┘

Narrow Q4 safety fixes only (no architecture change):
  • turn/stream/sse.rs: inline error, finish_reason, refusal, id/name hygiene
  • turn/stream/http.rs: outbound-only reasoning_content strip, stream_usage cap, R3 decoupling
  • turn/tool/batch.rs:204-210 & subagent/runner.rs:373-380: block coerced {} malformed execution
  • turn/stream/gateway.rs: delete dead continuation.json writer, propagate finish_reason,
    use context_input_tokens() & has_any_tokens()
```

---

## 3. Exact Rust Module and Interface Proposals

### 3.1 New Modules (All Under `crates/openagent-runtime/src/gateway/`, Target ≤ 400 Lines Each)

| File | Visibility | Responsibility |
| --- | --- | --- |
| `gateway/url.rs` | `pub(crate)` | Replaces `config/agent/http.rs::normalize_api_base` (thin delegating wrapper kept in `http.rs` for compatibility). Shared case-insensitive, query/fragment-stripping URL normalization for all 4 adapters, `health_endpoint`, and `discovery_endpoint` (handles `/v1`, `/v1alpha`, `/v1beta`, `/v1beta/openai`, `/anthropic`, `/responses`). |
| `gateway/alias.rs` | `pub(crate)` | `ToolAliasMap` deterministic `<= 64`-char collision-safe aliaser using existing `sha2` workspace dep + reverse lookup used by `registry.rs`, `compile_checked`, `StreamDecoder`, and `decode_completion_json`. |
| `gateway/limits.rs` | `pub(crate)` | `DecoderLimits` shared by `StreamDecoder`, `EventAccumulator`, `transport/stream.rs`, and embedded inside `client/limits.rs::GatewayLimits`. **Zero imports from `gateway::client`** so `#[allow(dead_code)] pub(crate) mod client;` stays strictly isolated! |
| `gateway/decoder.rs` | `pub(crate)` | Closed 4-variant `StreamDecoder` enum, `ToolCallArguments`, `DecoderAccounting`, `push_frame` / `finish_stream`, shared validation helpers. |
| `gateway/accumulate.rs` | `pub(crate)` | Bounded pure `EventAccumulator`, `CompletedToolCall`, `CompletionResult`, `into_stream_result()` (moves owned buffers with zero duplication), `into_completion_result()`. |
| `gateway/schema.rs` | `pub(crate)` | Strict OpenAPI-subset validator/translator for Gemini `parameters` (Q6) + strict `extract_function_tool` rejecting `parameters: null` (M-05). |

### 3.2 Core Types and Signatures

```rust
// crates/openagent-runtime/src/gateway/mod.rs
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinishReason {
    Stop,
    ToolCalls,
    Length,
    ContentFilter,
    Refusal,      // OpenAI refusal / Anthropic stop_reason: "refusal"
    Incomplete,   // OpenAI Responses response.incomplete / Chat [DONE] without finish_reason
    PauseTurn,    // Anthropic stop_reason: "pause_turn"
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolChoice {
    Auto,
    None,
    Required,
    Named(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ResponseFormat {
    Text,
    JsonObject,
    JsonSchema { name: String, schema: Value, strict: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ToolCallArguments {
    /// Legitimate JSON object (including `{}` for verified zero-arg tools).
    Parsed(Value),
    /// Malformed, non-object, truncated, cancelled, or incomplete tool arguments — NEVER execute.
    InvalidRaw { raw: String, error: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ReasoningMode {
    Disabled,
    Enabled { effort: Option<EffortLevel>, budget_tokens: Option<u64> },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct CompileOptions {
    pub system_prompt: String,
    pub tools: Vec<Value>,
    pub tool_choice: Option<ToolChoice>,
    pub response_format: Option<ResponseFormat>,
    pub stream: bool,
    /// R3: Controls wire-level reasoning/thinking enablement & effort (independent of UI visibility).
    pub reasoning_mode: Option<ReasoningMode>,
    /// R3: Controls UI presentation/forwarding of visible reasoning deltas ONLY;
    /// NEVER suppresses signatures, encrypted content, or replay metadata.
    pub stream_reasoning: bool,
    pub enable_parallel_tool_calls: bool,
    pub generation: GenerationParams,
    /// Retained for backwards compat; superseded when `reasoning_mode` is `Some`.
    pub reasoning_effort: Option<EffortLevel>,
    pub anthropic_beta: Vec<String>,
    pub stateless_responses: bool, // defaults true in helper constructor / treated true when continuation is None (Q1)
    /// Optional connection ID for Replay Provenance (Safeguard #6); kept on CompileOptions
    /// in Phase 3 so `ProviderTarget` and `apps/desktop/src/app/turn.rs` stay untouched.
    pub connection_id: Option<String>,
    /// Optional discovered model max output token limit (D1 Anthropic headroom calculation).
    pub max_output_tokens: Option<u64>,
    pub continuation: Option<ContinuationState>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum CompileError {
    Replay(ReplayValidationError),
    UnresolvedToolName { tool_call_id: String },
    ToolNameMismatch { tool_call_id: String, expected: String, actual: String },
    UnsupportedSchema { tool_name: String, keyword: String, detail: String },
    UnsupportedFeature { api_kind: ApiKind, feature: &'static str, detail: String },
    ConflictingOptions(String),
    InvalidToolDefinition { index: usize, reason: String },
    EmptyConversationAfterOmission,
    InvalidRoleOrder(String),
    MetadataConflict { field: &'static str, detail: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct NormalizedUsage {
    /// Uncached billable input tokens (excludes cached reads & cache writes).
    /// `None` when provider did not report input tokens (unknown != 0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_read_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u64>,
    /// Billable output tokens INCLUDING reasoning tokens when billed at output rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    /// Informational subset: reasoning/thinking tokens (never added twice to output_tokens!).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_tokens_reported: Option<u64>,
    pub raw_json: Value,
}

impl NormalizedUsage {
    /// Inclusive prompt/context window token count (`input + cached_read + cache_write`).
    pub const fn context_input_tokens(&self) -> u64;
    /// Total billable tokens (`input + cached_read + cache_write + output`).
    pub const fn total_tokens(&self) -> u64;
    /// `true` iff any bucket (including cache-only frames) is `Some(_)`.
    pub const fn has_any_tokens(&self) -> bool;
    /// Merges present `Some(_)` buckets and deep-merges `raw_json` object keys,
    /// returning `DecodeError::LimitExceeded` if merged `raw_json` exceeds `max_metadata_bytes`.
    pub fn merge_from_bounded(&mut self, other: &Self, max_metadata_bytes: usize) -> Result<(), DecodeError>;
}

#[derive(Clone, Debug, PartialEq)]
pub enum NormalizedStreamEvent {
    TextDelta(String),
    TextSignature { signature: String }, // Q2: attaches to active/last text block (bounded)
    ReasoningDelta(String),
    RefusalDelta(String),
    OpaqueBlockComplete(OpaqueBlock),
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
        arguments: ToolCallArguments,
        thought_signature: Option<String>,
    },
    Usage(NormalizedUsage),
    ContinuationUpdate { response_id: String },
    Finish(FinishReason),
    /// Transport sentinel (OpenAI `[DONE]`, Anthropic `message_stop`). NEVER overwrites `Finish`.
    StreamDone,
    /// Structured inline error replacing legacy `Error(String)` across `gateway/`.
    InlineError {
        code: Option<String>,
        kind: Option<String>,
        message: String,
        retryable_hint: bool,
    },
    /// Unknown non-fatal provider extension event (Q5; counted against `max_extension_events`).
    ExtensionEvent { name: String },
}
```

### 3.3 `ProviderAdapter`, `StreamDecoder`, `EventAccumulator` & Unified `DecodedCompletion` (Q7)

Standardize on **one** enum name (`DecodedCompletion`) — no duplicate `DecodedCompletionBody`:

```rust
// crates/openagent-runtime/src/gateway/decoder.rs
pub(crate) enum StreamDecoder {
    OpenAiChat(openai_chat::ChatStreamDecoder),
    OpenAiResponses(openai_responses::ResponsesStreamDecoder),
    Anthropic(anthropic::AnthropicStreamDecoder),
    Gemini(gemini::GeminiStreamDecoder),
}

impl StreamDecoder {
    /// `id_seed` must be conversation-unique (monotonic persisted counter or
    /// hashed `(run_id, turn_index, attempt)` nonce — NEVER `0` or reset per process).
    pub(crate) fn new(target: ProviderTarget, limits: DecoderLimits, id_seed: u64) -> Self;
    pub(crate) fn with_tool_aliases(mut self, aliases: Arc<ToolAliasMap>) -> Self;
    pub(crate) fn push_frame(&mut self, event_name: Option<&str>, data: &str)
        -> Result<Vec<NormalizedStreamEvent>, GatewayError>;
    pub(crate) fn finish_stream(&mut self) -> Result<Vec<NormalizedStreamEvent>, GatewayError>;
}

// crates/openagent-runtime/src/gateway/accumulate.rs
pub(crate) struct CompletedToolCall {
    pub(crate) index: usize,
    pub(crate) id: String,
    pub(crate) item_id: Option<String>,
    pub(crate) name: String,
    pub(crate) arguments: ToolCallArguments,
    pub(crate) thought_signature: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum OutputBlock {
    Text { text: String, thought_signature: Option<String> },
    Reasoning(String),
    Refusal(String),
    ToolCall(CompletedToolCall),
    Opaque(OpaqueBlock),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolExecutionEligibility {
    /// Semantic terminal state allows executing syntactically valid tool calls.
    Eligible,
    /// One or more terminal/safety conditions forbid dispatching ANY tool call.
    Blocked(ToolBlockReason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ToolBlockReason {
    Cancelled,
    UnexpectedEof,
    IncompleteOutput,
    ContentFiltered,
    Refusal,
    ProviderError,
    MalformedFunctionCall,
    InvalidArguments,
    MissingTerminalEvent,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CompletionResult {
    pub(crate) outcome: GatewayOutcome, // finish_reason, usage, response_id, omitted_blocks, bytes_received
    /// Single authoritative ordered block list preserving exact association of
    /// text, signatures, reasoning, refusals, tool calls, and opaque blocks (Safeguard #1).
    pub(crate) blocks: Vec<OutputBlock>,
    pub(crate) text: String,            // derived convenience view
    pub(crate) reasoning: String,       // derived convenience view
    pub(crate) tool_calls: Vec<CompletedToolCall>,
    pub(crate) opaque_blocks: Vec<OpaqueBlock>,
    pub(crate) refusal: Option<String>,
    pub(crate) execution_eligibility: ToolExecutionEligibility, // Safeguard #2
    pub(crate) provider_metadata: Option<Value>,
}

// crates/openagent-runtime/src/gateway/client/mod.rs (single authoritative enum name!)
pub(crate) enum DecodedCompletion {
    Normalized(CompletionResult),
    Unrecognized { detail: &'static str },
}

// crates/openagent-runtime/src/gateway/client/error.rs
// Extend `GatewayError::Inline` to carry structured retryability (F-04):
Inline {
    message: RedactedMessage,
    code: Option<RedactedMessage>,
    kind: Option<RedactedMessage>,
    retryable_hint: bool,
}
// `is_retryable_with_output(false)` returns `retryable_hint` instead of unconditional `true`!

// crates/openagent-runtime/src/gateway/mod.rs
impl ProviderAdapter {
    pub fn compile_checked(
        self,
        target: &ProviderTarget,
        messages: &[CanonicalMessage],
        options: &CompileOptions,
        aliases: Option<&ToolAliasMap>, // H7: shared alias table for compile + decode!
    ) -> Result<CompiledProviderRequest, CompileError>;

    pub(crate) fn decode_completion_json(
        self,
        target: &ProviderTarget,
        payload: &Value,
        limits: &DecoderLimits,
        aliases: Option<&ToolAliasMap>,
        id_seed: u64,
    ) -> Result<DecodedCompletion, GatewayError>;
}
```

*(Keep `ProviderAdapter::compile(...) -> Result<CompiledProviderRequest, String>` as a thin wrapper delegating to `compile_checked(..., None)` until Phase 4 updates callers.)*

### 3.4 Exhaustive Blast-Radius Callers Updated in Phase 3 (B1, B4, M7)

Because `NormalizedStreamEvent`, `NormalizedUsage`, `DecodedCompletion`, `blocks.rs` structs, and `GatewayError::Inline` change shape, the following callers **must** be updated in the same slice:
- `gateway/client/admission.rs:506-539` (`estimate_event_bytes` exhaustive match on `NormalizedStreamEvent` + fix array double-count in `estimate_json_value_bytes` at `:474-501`).
- `gateway/client/error.rs:116, 236-248` (`GatewayError::Inline` carries `retryable_hint`).
- `gateway/client/mod.rs:277-309, 360-368` (`capabilities.streaming` check returning `GatewayError::Protocol`; `DecodedCompletion::Normalized(CompletionResult)`).
- `gateway/client/runner.rs:245-282, 614-618, 724-770` (remove `is_unsupported_non_streaming`; match `InlineError`; strict JSON parse; `EventAccumulator` → `CompletionResult`).
- `gateway/transport/convert.rs:81, 115, 146-147` (`ToolCallBlock`/`ToolResultBlock` literals; `compute_cost_micros` reads `context_input_tokens()` until Phase 5 adds cache-rate pricing).
- `gateway/transport/mod.rs:90-117` (`GatewayStreamResult` carries `thought_signature`/`item_id`/`raw_arguments` — see B2 & §12.1).
- `gateway/transport/events.rs:118-143` (delegate to `EventAccumulator`; drop ad-hoc `tc_acc`).
- `gateway/transport/stream.rs:78` (`CompileOptions` literal + `..Default::default()`).
- `session/freehand/turn/state.rs:56-68`, `turn/stream/gateway.rs:116-156`, `turn/usage_billing.rs:27-35, 59-60` (use `context_input_tokens()` + `has_any_tokens()`, carry `thought_signature`/`item_id`/`raw_arguments`, update `UsageInfo` literal).
- `session/freehand/usage.rs:42-55` (`compute_cost_usd` remains inclusive on `UsageInfo.prompt` — fed by `res.usage.context_input_tokens()` so zero double-subtraction occurs!).
- Tests: `gateway/tests/mod.rs:61, 74`, `gateway/tests/streaming.rs:94-95`, `gateway/tests/client/facade/ops.rs:268, 296`, `gateway/tests/client/facade/stream.rs:68-69, 471-472, 593`.

---

## 4. Canonical IR and Serialization Contracts (Q2, Q8, R2, R4)

### 4.1 New Optional Fields (`crates/openagent-protocol/src/messages/blocks.rs`)

All structs retain `#[serde(rename_all = "camelCase")]` and `#[serde(flatten, default)] pub extra: BTreeMap<String, Value>`:

| Struct | New Rust Field | Serialized Key (R2) | Serde Attributes | Ownership / Meaning |
| --- | --- | --- | --- | --- |
| `TextBlock` | `thought_signature: Option<String>` | `thoughtSignature` | `#[serde(default, skip_serializing_if = "Option::is_none")]` | Q2: sole owner of Gemini `thoughtSignature` for signed text parts |
| `ToolCallBlock` | `thought_signature: Option<String>` | `thoughtSignature` | `#[serde(default, skip_serializing_if = "Option::is_none")]` | Q2: sole owner of Gemini `thoughtSignature` for signed `functionCall` parts |
| `ToolCallBlock` | `raw_arguments: Option<String>` | `rawArguments` | `#[serde(default, skip_serializing_if = "Option::is_none")]` | Q5: verbatim malformed/truncated/cancelled JSON |
| `ToolCallBlock` | `item_id: Option<String>` | `itemId` | `#[serde(default, skip_serializing_if = "Option::is_none")]` | OpenAI Responses `fc_...` item id distinct from `call_id` |
| `ToolResultBlock` | `tool_name: Option<String>` | `toolName` | `#[serde(default, skip_serializing_if = "Option::is_none")]` | Q8: declared function name (never `toolCallId`) |

**Strict `ToolCallBlock` invariant (H2):**
- When `raw_arguments.is_none()`, `arguments` **must** be `Value::Object(_)`.
- When `raw_arguments.is_some()`, `arguments` **must** be `Value::Null` (validated in `ContentBlock::validate()`).
- On replay (`compile_checked`), all four compilers **must** inspect `raw_arguments` explicitly — **never** coercing `Value::Null` into `json!({})` or `"null"`. A `ToolCallBlock` carrying `raw_arguments` is rejected from tool replay (or skipped with explicit `CompileError::InvalidToolDefinition` / diagnostic notice).

### 4.2 Ordered Content-Block Ownership & Stack B Carry-Through (Q2, B2)

- `CanonicalMessage.blocks: Vec<ContentBlock>` is the single authoritative ordered representation.
- **Duplicate replay prevention by construction (Q2):**
  - Gemini signed `text` → `TextBlock { text, thought_signature: Some(sig), .. }` (NO sibling `OpaqueBlock`).
  - Gemini signed `functionCall` → `ToolCallBlock { id, name, arguments, thought_signature: Some(sig), .. }` (NO sibling `OpaqueBlock`).
  - Gemini pure `thought: true` part → `OpaqueBlock` (`block_type: "thought"`, verbatim `raw_json`).
  - Detached Gemini `thoughtSignature` (no `thought`, `text`, or `functionCall`) → `OpaqueBlock` (`block_type: "thought_signature"`, verbatim `raw_json`).
- **Stack B round-trip carry-through (resolves B2 & Safeguard #1):** Never store detached `text_signatures: Vec<String>` without unambiguous block association. Carry ordered `output_blocks: Vec<OutputBlock>` (or `block_index`-keyed signatures) through `GatewayStreamResult` → `StreamAccum` → `transcript.json` alongside existing flat fields for backwards compatibility. If a legacy flat transcript cannot represent a required signed sequence unambiguously, reject unsafe replay explicitly with `CompileError::MetadataConflict` rather than misassociating signatures. Full `canonical_blocks` transcript unification stays in Phase 4 (**I-17a**).

### 4.3 Duplicate-Key & Metadata-Conflict Rejection (R2, H8)

Standard `serde_json` applies silent last-write-wins for duplicate JSON object keys (e.g., `{"thoughtSignature":"A","thoughtSignature":"B"}`), so checking `extra` inside `validate()` alone catches **alias** collisions, not **raw duplicate keys**. Therefore:
1. Add `BlockValidationError::MetadataConflict { field: &'static str, detail: String }` to `blocks.rs` (and `ContentBlock::validate()` + per-struct `validate()` helpers).
2. Add a small reusable serde `Deserialize` helper (`reject_duplicate_promoted_keys`) on `TextBlock`, `ToolCallBlock`, and `ToolResultBlock` that rejects duplicate occurrences of any promoted key (`thoughtSignature`, `toolName`, `rawArguments`, `itemId`, `cache_control`) during deserialization.
3. Inside `validate()`, reject `extra` containing any reserved promoted key or legacy snake_case alias (`thought_signature`, `raw_arguments`, `item_id`, `tool_name`) — especially if both the struct field and the `extra` key exist and disagree.
4. Constructors/setters never insert promoted keys into `extra`.

### 4.4 `ToolResultBlock.content` Contract (R4)

- Remains `String` during Phase 3.
- In `convert.rs`:
  - `Value::String(s)` → preserved verbatim (`s`).
  - `Value::Object(_)` / `Array(_)` / `Number(_)` / `Bool(_)` → **losslessly serialized** via `serde_json::to_string(v)` (never collapsed to `""`!).
  - **Multimodal tool-result array** (containing `image` / `image_url` / `input_image` / `inlineData`): emit explicit `ConversionDiagnostic::UnsupportedMultimodalToolResult { tool_call_id }` and preserve lossless JSON string (never silently drop or coerce to `""`). Native multimodal tool results are deferred to Phase 4.
  - **Ordinary user multimodal images** (`CanonicalRole::User` with `image_url` / `image` / `input_image`) **are fully preserved in Phase 3** (`data:` → `ImageSource::Base64`, remote URL → `ImageSource::Url`, `detail` preserved in `extra`; empty user text `""` dropped per **E-03**).

---

## 5. Four Provider-Specific State Machines

Common rules for **all four** `StreamDecoder` variants:
1. Enforce `DecoderLimits` before appending to any buffer or allocating any slot (§11).
2. Filter strictly to choice / candidate index `0` (**M-02**).
3. Malformed JSON for **recognized** events → `Err(GatewayError::Protocol)`. Unknown extension events → `ExtensionEvent { name }` (counted against `max_extension_events`, non-fatal — **Q5**).
4. Event kind precedence: `payload.get("type").and_then(Value::as_str)` wins over generic `event_name == Some("message")` (**M-03**); a specific non-`"message"` `event_name` contradicting `payload["type"]` → `Err(GatewayError::Protocol)`.
5. `payload["error"]`: checked with `!err.is_null()` (**M-01**, **E-01**).
6. Transport terminator (`[DONE]`, `message_stop`) emits `StreamDone` — **never** overwrites an established `FinishReason`.
7. Repeated terminal events are idempotent — never duplicate `ToolCallComplete` or arguments.
8. Reverse-map wire tool names through `Option<&ToolAliasMap>` before emitting `ToolCallDelta` / `ToolCallComplete`.

### 5.1 OpenAI Chat Completions (`ChatStreamDecoder`)

- **States:** `Active` → `Finished(FinishReason)` → `Done` (or `Failed(InlineError)`).
- **Per-stream state:** `saw_finish: Option<FinishReason>`, `saw_done: bool`, `saw_refusal: bool`, `saw_text: bool`, `saw_any_output: bool`, `tool_slots: BTreeMap<usize, ChatSlot>`, `seen_ids: HashSet<String>`.
- **Deterministic tool-call `index` & `name` rules (resolves H5):**
  - If `tc.index` is present → use it (must be `< max_tool_call_slots`).
  - If `tc.index` is missing → assign positional `enumerate()` within the chunk; if a new chunk carries a **different non-empty `id`** than the existing slot at that position, allocate `next_free_index` instead of overwriting slot `0`!
  - `id`: update only if non-empty; duplicate `id` across distinct slots → `GatewayError::Protocol`.
  - `name` (exact deterministic rule, zero ambiguity):
    1. If `new_name.is_empty()` → ignore.
    2. If `slot.saw_args_delta` and `new_name != slot.name` → `Err(GatewayError::Protocol("tool name mutated after arguments started"))`.
    3. If `slot.name.is_empty()` → set `slot.name = new_name`.
    4. Else if `new_name == slot.name` and (`slot.saw_id_repeat || slot.saw_args_delta`) → ignore (proxy repeated full name).
    5. Else if `new_name.starts_with(&slot.name)` and `new_name.len() > slot.name.len()` → replace `slot.name = new_name` (progressive full-name chunk).
    6. Else → append `slot.name.push_str(new_name)` (fragmented streaming name).
- **Semantic finish promotion (consistent across adapters):**
  - `finish_reason == "stop"` promotes to `ToolCalls` if `!tool_slots.is_empty()`, or to `Refusal` if `saw_refusal && !saw_text && tool_slots.is_empty()`.
  - `finish_reason == "tool_calls" | "function_call"` → `ToolCalls`; `"length"` → `Length`; `"content_filter"` → `ContentFilter`; unknown non-null → `Other`.
- **Transport `[DONE]` & EOF (resolves H5):**
  - `data == "[DONE]"` sets `saw_done = true` and emits `StreamDone` (never overwrites `saw_finish`).
  - If `saw_done && saw_finish.is_none()` → **always** emit `Finish(FinishReason::Incomplete)` (even when `!saw_any_output`, so `GatewayOutcome.finish_reason` is never default `Stop`!).
  - If `!saw_done && saw_finish.is_none()` → `Err(GatewayError::Stream("unexpected EOF before finish_reason or [DONE]"))`.
- **Non-streaming `decode_completion_json`:** Checks top-level non-null `error` first; requires `choices` array; strictly reads `choices[0].message` (`content`, `reasoning_content`/`reasoning`/`reasoning_details`, `refusal`, `tool_calls`, legacy `function_call`), `id`, `finish_reason`, `usage`. Never uses `delta.unwrap_or(choice)`.
- **Request compilation (`compile_checked`):** `uses_developer_role` (derived from `target.base_url` host == `api.openai.com` + o-series/`gpt-5` — **M1**), `uses_max_completion_tokens`, `reasoning_mode` decoupled from `stream_reasoning` (**R3**), capability-gated `reasoning_content` replay, provider-scoped `reasoning_details` opaque replay, omit empty assistant messages (**E-02**), forward `image_url.detail` (**M-08**), `extract_function_tool` (**M-05**), `tool_choice` & `response_format` (**I-09**), reject `ToolCallBlock` with `raw_arguments.is_some()` (**H2**).

### 5.2 OpenAI Responses (`ResponsesStreamDecoder`)

- **States:** `Start` → `Active` → `Terminal(FinishReason | InlineError)` (idempotent).
- **Per-stream state:** `response_id: Option<String>`, `items: BTreeMap<usize, ResponsesItemState>`, `saw_text_delta: BTreeSet<(usize, usize)>`, `saw_refusal_delta: BTreeSet<(usize, usize)>`, `saw_function_call: bool`, `saw_refusal: bool`, `saw_text: bool`, `terminal: Option<FinishReason>`.
- **Deterministic transitions (resolves H4):**
  - `response.created` / `response.in_progress` → emit `ContinuationUpdate`.
  - `response.output_item.added` (`output_index` required; count checked against `max_content_blocks`): register slot (`id`, `call_id`, `name`, `args_buf`, `saw_delta: false`, `completed: false`, `kind`).
  - `response.function_call_arguments.delta` (`output_index` required): if `output_item.added` was omitted by a proxy, lazily create a pending slot (with empty `call_id`/`name`); append `delta` to `args_buf` (bounded), set `saw_delta = true`, emit `ToolCallDelta`.
  - `response.function_call_arguments.done` (`output_index` required): lazily create slot if missing. Reconcile arguments:
    - If `done.arguments` is present and non-empty → prefer `done.arguments` (parse as JSON object; non-object/invalid → `InvalidRaw`).
    - Else if `!args_buf.is_empty()` → parse `args_buf` (invalid → `InvalidRaw`).
    - Else → `Parsed(json!({}))` (legitimate zero-arg).
    - **Emit `ToolCallComplete` only if `call_id` and `name` are already known!** Otherwise store resolved args on the slot and wait for `response.output_item.done` (prevents emitting invalid empty-id/empty-name calls and skipping `output_item.done`).
  - `response.output_item.done`:
    - `function_call`: if `!completed`, resolve `call_id`/`name`/`item_id`/args (same reconciliation rule, never `{}` coercion), emit `ToolCallComplete`, set `completed = true`, `saw_function_call = true`. If already `completed`, skip (idempotent).
    - `reasoning`: **require non-empty `item.id`** (reject missing `id` with `GatewayError::Protocol` per Q5 — never emit an invalid `OpaqueBlock` that crashes Turn 2 `validate_replay`!). Emit `OpaqueBlockComplete` verbatim (preserving `encrypted_content`).
  - `response.output_text.delta` / `.done` & `response.refusal.delta` / `.done`: track `(output_index, content_index)` in `saw_text_delta` / `saw_refusal_delta` (bounded by `max_content_blocks`); `.done` emits only if no prior `.delta`.
  - `response.reasoning_text.delta` / `response.reasoning_summary_text.delta`: emit `ReasoningDelta` (`.done` fallback only if no `.delta`).
  - `response.completed`: idempotent; inspect `response.status` (`"incomplete"` → incomplete path, `"failed"` → failed path); emit `id` + `Usage` + `Finish(if saw_function_call { ToolCalls } else if saw_refusal && !saw_text { Refusal } else { Stop })`.
  - `response.incomplete`: **mark all open uncompleted `function_call` slots as `InvalidRaw { raw: args_buf, error: "truncated by response.incomplete" }`** (never execute!), emit `id` + `Usage` + `Finish` (`"max_output_tokens"` → `Length`, `"content_filter"` → `ContentFilter`, else `Incomplete`).
  - `response.failed` / `error`: emit `InlineError` (`code`, `type`, `param`, `message`).
  - `finish_stream()`: if `terminal.is_none()` → `Err(GatewayError::Stream("unexpected EOF before response.completed/incomplete/failed"))`.
- **Non-streaming `decode_completion_json`:** Checks top-level non-null `error` and `status == "failed"` **even without `type`** (**I-02**); requires `output` array; decodes `message`, `reasoning`, `function_call`, `id`, `status`, `incomplete_details`, `usage`.
- **Request compilation (`compile_checked`, Q1):** Always emits `"store": false` when stateless; emits `"include": ["reasoning.encrypted_content"]` when `capabilities.reasoning` (**R3** independent of `stream_reasoning`); rejects `continuation.is_some()` alongside full replay (`CompileError::ConflictingOptions`); compiles `tool_choice`, `text.format`, `strict`.

### 5.3 Anthropic Messages (`AnthropicStreamDecoder`)

- **States:** `Start` → `Active` → `Finished(FinishReason)` → `Done` (or `Failed(InlineError)`).
- **Per-stream state:** `active_blocks: BTreeMap<usize, AnthropicBlockState>` (bounded by `max_content_blocks`), `message_id: Option<String>`, `saw_finish: Option<FinishReason>`, `saw_done: bool`.
- **Deterministic transitions (resolves H6):**
  - Integer `index` is **required** on every `content_block_start`, `content_block_delta`, and `content_block_stop` (missing/non-integer → `GatewayError::Protocol`).
  - `content_block_start`:
    - `"thinking"`: insert `Thinking { text, sig, extra }` (bounded).
    - `"redacted_thinking"`: validate non-empty `data`, emit `OpaqueBlockComplete` verbatim.
    - `"text"`: emit `TextDelta` if initial `text` is non-empty.
    - `"tool_use"`: validate non-empty `id` & `name`; classify `block.get("input")` strictly: absent or `{}` → `None`; non-empty object → `Some(Parsed(obj))`; non-object → `Some(InvalidRaw { raw, error })` (**no `{}` coercion!**). Insert `ToolUse { id, name, inline_input, saw_delta: false }` and emit `ToolCallDelta`.
  - `content_block_delta`:
    - `"text_delta"` → `TextDelta`.
    - `"thinking_delta"` → append to `Thinking.text` (bounded by `max_reasoning_buffer_bytes`) + emit `ReasoningDelta`.
    - `"signature_delta"` → append to `Thinking.sig` (bounded by `max_metadata_bytes`). **Never** dropped when `stream_reasoning == false` (**R3**).
    - `"input_json_delta"` → set `saw_delta = true` **only when `!partial_json.is_empty()`** (preserves valid inline `input` against empty keepalive deltas!); emit `ToolCallDelta(partial_json)`.
  - `content_block_stop`:
    - `Thinking`: if `!sig.trim().is_empty()`, emit `OpaqueBlockComplete { block_type: "thinking", raw_json: { "type": "thinking", "thinking": text, "signature": sig, ..extra } }`. If `sig.trim().is_empty()` (e.g., `thinking` block truncated by `max_tokens` before signature arrived — **H6**!), **do not hard-fail** a valid `Length` response: omit the unsigned `OpaqueBlock` (already-emitted `ReasoningDelta` stays intact) and record a diagnostic warning.
    - `ToolUse`: if `!saw_delta`, emit `ToolCallComplete` with `inline_input.unwrap_or(ToolCallArguments::Parsed(json!({})))`.
  - `message_delta`: emit `Usage` (cumulative `output_tokens`; absent `input`/`cache_*` remain `None`); map all 7 `stop_reason` values (`end_turn`/`stop_sequence` → `Stop`, `tool_use` → `ToolCalls`, `max_tokens`/`model_context_window_exceeded` → `Length`, `refusal` → `Refusal`, `pause_turn` → `PauseTurn`, unknown → `Other`).
  - `message_stop`: set `saw_done = true`, emit `StreamDone` (never overwrites `saw_finish`).
  - `ping`: ignored.
  - `error`: emit `InlineError` (`error.type`, `retryable_hint = matches!(kind, "overloaded_error" | "rate_limit_error")`).
  - `finish_stream()`: if `!active_blocks.is_empty()` or `saw_finish.is_none()` → `Err(GatewayError::Stream)`.
- **Non-streaming `decode_completion_json`:** Validates `type == "message"`, decodes `content[]` in exact order, `id`, `stop_reason`, `usage`.
- **Request compilation (`compile_checked`):**
  - **Thinking budget headroom (C-06, L2):** `MIN_OUTPUT_HEADROOM = 4_096` default. When `max_output_tokens` is `None` and thinking is enabled, set `max_tokens = budget + MIN_OUTPUT_HEADROOM` (capped by discovered model limit). When explicit `max_output_tokens <= 1_024`, omit `thinking` with notice. When `1_024 < explicit <= budget + MIN_OUTPUT_HEADROOM`, clamp `budget` to `explicit.saturating_sub(1_024)` (intentional `1_024`-token floor when explicit limit is tight — **L2**).
  - Suppress `temperature`/`top_p` when `thinking` enabled; clamp `temperature` to `0.0..=1.0` otherwise (**M-06**); reject forced `tool_choice` (`Required`/`Named`) when `thinking` enabled (`CompileError::ConflictingOptions`).
  - Coalesce consecutive same-role entries, enforce leading `user`, partition `user` content so all `tool_result` blocks precede `text`/`image` (**C-07**), skip empty text (**F-01**), omit `cache_control` on error (**M-07**), attach `options.anthropic_beta` (**M-10**).

### 5.4 Gemini Native (`GeminiStreamDecoder`)

- **States:** `Active` → `Finished(FinishReason)` (or `Failed(InlineError)`).
- **Per-stream state:** `next_fc_index: usize`, `id_seed: u64` (conversation-unique — **M2**), `seen_ids: HashSet<String>`, `saw_fc: bool`, `saw_finish: Option<FinishReason>`, `saw_prompt_block: bool`.
- **Deterministic transitions (resolves M5):**
  - `payload["error"]` (non-null — **E-01**): emit `InlineError` (`code`, `status`, `message`, `retryable_hint = matches!(status, "UNAVAILABLE" | "RESOURCE_EXHAUSTED")`).
  - `promptFeedback.blockReason` (`!= "BLOCK_REASON_UNSPECIFIED"`): mark `saw_prompt_block = true`, emit `Finish(ContentFilter)` + `InlineError`.
  - Inspect `candidates[0].finishReason` **before** emitting `ToolCallComplete` from that same chunk (**M5**):
    - If `finishReason` is `"MALFORMED_FUNCTION_CALL" | "UNEXPECTED_TOOL_CALL"`, **suppress** all `ToolCallComplete` events in that chunk and emit `InlineError { code: Some(reason), retryable_hint: false, .. }` (non-executable!).
  - For each `part` in `candidates[0].content.parts[]` (count checked against `max_content_blocks`; ignore `index != 0`):
    - `part.thought == true`: emit `ReasoningDelta(text)` only when `text` is non-empty (**M5**); if `thoughtSignature` present (even when `text` is missing or `""`!), emit `OpaqueBlockComplete { block_type: "thought", raw_json: part.clone() }`.
    - Non-thought `part.text`: emit `TextDelta(text)`; if `thoughtSignature` present, emit `TextSignature { signature }` (**Q2: NO sibling `OpaqueBlock`!**).
    - `part.functionCall` (when not suppressed by `MALFORMED_FUNCTION_CALL`): `id = fc.id` or `format!("gemini-fc-{id_seed}-{index}-{name}")` (**C-03, M2**); reject duplicate `id` with `Protocol`; absent `args` → `Parsed(json!({}))`, object → `Parsed(obj)`, non-object → `InvalidRaw`; emit `ToolCallComplete { index, id, name, arguments, thought_signature: sig }` (**Q2: NO sibling `OpaqueBlock`!**).
    - Standalone `thoughtSignature` (no `thought`/`text`/`functionCall`): emit `OpaqueBlockComplete { block_type: "thought_signature", raw_json: part.clone() }`.
  - `finishReason` mapping: `"STOP"` → `if saw_fc { ToolCalls } else { Stop }`, `"MAX_TOKENS"` → `Length`, `"SAFETY" | "RECITATION" | "BLOCKLIST" | "PROHIBITED_CONTENT" | "SPII" | "IMAGE_SAFETY"` → `ContentFilter`, `"FINISH_REASON_UNSPECIFIED"` → ignore until real reason, other → `Other`.
  - `finish_stream()`: if `saw_finish.is_none() && !saw_prompt_block` → `Err(GatewayError::Stream)`.
- **Opaque validation fix (`opaque.rs:176-184`, C-01, I-08, M5):**
  - `(GeminiGenerateContent, "thought_signature")`: require non-empty string `"thoughtSignature"` (camelCase).
  - `(GeminiGenerateContent, "thought")`: require `payload.get("thought") == Some(&Value::Bool(true))`, with `"text"` optional/empty string allowed when a non-empty `"thoughtSignature"` is present.
- **Request compilation (`compile_checked`):** Q8 `functionResponse.name` (`tool_name` → lookup map → `CompileError::UnresolvedToolName`, never `tool_call_id`); coalesce consecutive `Tool`/`User` entries; inline `thoughtSignature` replay (+ legacy dedup fallback); Q6 `parametersJsonSchema` opt-in vs strict OpenAPI translator (`CompileError::UnsupportedSchema`); `thinkingConfig` gated on `reasoning_mode` + `capabilities.reasoning`; `toolConfig` & `responseMimeType`/`responseSchema`; explicit omission/error for `ImageSource::Url` (**F-02**).

---

## 6. Streaming and Non-Streaming Normalization Contracts (Q7)

1. **`GatewayClient::stream()`**: Returns `Result<GatewayOutcome, GatewayError>` (metadata only — zero unbounded response accumulation inside `GatewayClient`). **Consumer contract (L3):** `ChatStreamDecoder` and `AnthropicStreamDecoder` (when streaming deltas) emit `ToolCallDelta`, while `ResponsesStreamDecoder`, `GeminiStreamDecoder`, and inline `Anthropic` emit `ToolCallComplete` — streaming callers consuming `GatewayEvent` **must** handle both variants (typically via `EventAccumulator`). `event_tx` closes strictly before `terminal_tx.send(...)` (Phase 2 §8.2).
2. **`GatewayClient::complete()`**: Reads bounded body (`max_complete_body_bytes`, 8 MiB). Rejects invalid UTF-8, invalid JSON, non-object JSON root, and literal `"[DONE]"` with `Err(GatewayError::Protocol)`. Calls `decode_completion_json(...)` → `DecodedCompletion::Normalized(CompletionResult)` or `DecodedCompletion::Unrecognized { detail }`. Inline errors across all 4 wire shapes (incl. Responses `status: "failed"` w/o `type`) return `Err(GatewayError::Inline { ..., retryable_hint })`. `raw_body` is retained solely in `CompletionOutcome.raw_body` when `retain_raw_body == true`.
3. **Shared `EventAccumulator` (`gateway/accumulate.rs`)**: Owns `text`, `reasoning`, `refusal`, `tool_calls`, `opaque_blocks`, `text_signatures`, `usage`, `response_id`, `finish_reason`, `saw_done`. `into_stream_result()` moves owned buffers directly into `GatewayStreamResult` — **zero double-memory copy** (**H1**)!

---

## 7. Tool-Call Lifecycle and Execution Safety Invariants

1. **Deterministic collision-safe `ToolAliasMap` (`gateway/alias.rs`, I-12, H7):**
   - Wire regex: `^[a-zA-Z_][a-zA-Z0-9_-]{0,63}$`.
   - Core tools (`bash`, `update_plan`, `spawn_subagent`, `load_skill`) pass through unchanged.
   - Non-conforming / `> 64`-char names use pure content-addressed truncation: `<sanitized_prefix_55>_<sha256_8hex>` (using existing `sha2.workspace = true` — **zero new dependencies**). Built deterministically from **sorted** `options.tools` ∪ historical `ToolCall.name` / `ToolResult.tool_name` so aliases stay **identical across turns and disconnected MCP servers**.
   - Passed into `compile_checked`, `StreamDecoder::with_tool_aliases`, and `decode_completion_json`.
   - Read-only subagent `bash` uses a dedicated read-only description (`subagent/request.rs`).
2. **ID uniqueness:** Real provider IDs preserved; Gemini synthetic IDs use conversation-unique `id_seed` (**M2**); duplicate `id` in one turn → `Protocol`; duplicate `id` across turns → `ReplayValidationError::DuplicateToolCallId`.
3. **Strict malformed/incomplete validation (Q5, C-12, H2):**
   - `Length`/`Incomplete`/cancelled/unclosed block → `ToolCallArguments::InvalidRaw` (even if `args_buf` is empty — **never** turned into `"{}"`!).
   - Cleanly terminated empty args → `ToolCallArguments::Parsed(json!({}))`.
   - Invalid or non-object JSON → `InvalidRaw { raw, error }`.
   - `turn/tool/batch.rs:204-210` (MCP calls) and `subagent/runner.rs:373-380` (non-string/object/invalid args) refuse `InvalidRaw` / malformed / non-object arguments with explicit tool-error feedback instead of executing `{}`.
4. **Coalescing & ordering:** Anthropic (strict alternation, leading `user`, `tool_result` before `text`/`image`, skip empty text, prune empty turns first); Gemini (coalesce `Tool`/`User`, Q8 name lookup, single inline signed part); OpenAI Chat (`role: "tool"` consecutive, omit empty assistant **E-02**, `content: null` when tool calls present).

---

## 8. Reasoning, Multimodal, and Replay Compatibility Matrix

### 8.1 Five-Layer Reasoning Contract (R3)

| Layer | Type / Field | Suppressed when `stream_reasoning == false`? |
| --- | --- | --- |
| 1. Model capability | `ModelCapabilities.{reasoning, uses_max_completion_tokens, supports_reasoning_content_replay}` | No |
| 2. Reasoning enablement & effort | `CompileOptions.reasoning_mode: Option<ReasoningMode>` | **No** |
| 3. Provider thinking budget | `anthropic.rs` headroom / `gemini.rs` `thinkingConfig` | **No** |
| 4. UI visible presentation | `CompileOptions.stream_reasoning: bool` | Yes (UI only) |
| 5. Mandatory replay metadata | `thinking`+`signature`, `redacted_thinking`, `encrypted_content`, `thoughtSignature`, `reasoning_details` | **NEVER** |

*(Also update `turn/stream/http.rs:69` under Q4 so `reasoning_effort` honors `reasoning_mode` rather than coupling to `g.stream_reasoning` — **M3**.)*

### 8.2 Cross-Provider Replay & Privacy

- `ProviderCompatibility::none()` remains default; signatures, `encrypted_content`, `thoughtSignature`, and `reasoning_details` **never** leak to another `(provider_id, api_kind)`.
- OpenAI Chat `reasoning_content` replays only when `supports_reasoning_content_replay == true`; stripped outbound only (never mutates `transcript.json` — **I-07**).
- Empty `CanonicalMessage`s remaining after foreign opaque-block omission are pruned before coalescing (**F-05, E-02**).

### 8.3 Multimodal User Input vs Tool Results (R4)

- User images (`image_url`, `image`, `input_image`) fully preserved via `convert.rs` (base64 data URI, remote URL, `detail` in `extra`); empty user text `""` dropped (**E-03**).
- Gemini `ImageSource::Url` produces explicit omission/error (never silent drop — **F-02**).
- Tool results stay `String`-only in Phase 3; structured JSON losslessly serialized; multimodal tool-result arrays produce `ConversionDiagnostic::UnsupportedMultimodalToolResult` (native multimodal tool results deferred to Phase 4).

---

## 9. Capability and Structured-Output Contracts

- **6 new `ModelCapabilities` flags (all `#[serde(default)]`, conservative `false`):** `uses_max_completion_tokens`, `uses_developer_role`, `supports_reasoning_content_replay`, `supports_parameters_json_schema`, `structured_outputs`, `adaptive_thinking`.
- **`uses_developer_role` derivation (M1):** `conservative_for(api_kind, model_id)` has no `base_url` parameter — keep `uses_developer_role: false` there and derive it inside `openai_chat.rs` (or `discovery.rs`) where `target.base_url` host equals `api.openai.com` for verified o-series/`gpt-5` models.
- **`prompt_caching` (`M4`):** Change `conservative_for(AnthropicMessages, ..)` from unconditional `true` to opt-in / explicit Anthropic host matching (since proxies/Bedrock endpoints vary); cite exact model-ID patterns (`claude-3-7`, `claude-sonnet-4`, `claude-opus-4`, `claude-haiku-4`, `gpt-5`, `gemini-3`) as conservative heuristics — **explicitly flagged unverified until live-tested**.
- **`discovery.rs`:** Derive `parallel_tool_calls` and `stream_usage` from `supported_parameters`; bound Gemini `nextPageToken` pagination (`MAX_DISCOVERY_PAGES = 20`).
- **`streaming` gate:** `GatewayClient::stream` checks `target.capabilities.streaming` and returns `Err(GatewayError::Protocol("model does not support streaming"))` when `false` (**M7**).
- **Tool choice & structured outputs:** Mapped per §9.2 of the Engineering Review; Anthropic rejects forced `tool_choice` (`Required`/`Named`) when `thinking` is enabled (`CompileError::ConflictingOptions`); Gemini emits `parametersJsonSchema` only when `supports_parameters_json_schema == true`, otherwise strict OpenAPI translator (`CompileError::UnsupportedSchema` — **Q6**).

---

## 10. Usage Normalization Examples (Q3 — No DB/Pricing Redesign in Phase 3)

| Provider | Raw Input Includes Cache? | Raw Output Includes Reasoning? | `input_tokens` (uncached) | `cached_read_tokens` | `cache_write_tokens` | `output_tokens` (billable) | `reasoning_tokens` (info) | `context_input_tokens()` |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **OpenAI Chat** | Yes | Yes | `prompt - cached` (`Some(600)`) | `Some(400)` | `None` | `completion` (`Some(300)`) | `Some(180)` | `1000` |
| **OpenAI Responses** | Yes | Yes | `input - cached` (`Some(600)`) | `Some(200)` | `None` | `output` (`Some(250)`) | `Some(100)` | `800` |
| **Anthropic** (merged) | No | N/A | `Some(50)` | `Some(1200)` | `Some(300)` | `Some(140)` (from `message_delta`) | `None` | `1550` |
| **Gemini** | Yes | No | `prompt - cached` (`Some(400)`) | `Some(100)` | `None` | `candidates + thoughts` (`Some(200)`) | `Some(120)` | `500` |
| **Unknown (`{}`)** | — | — | `None` | `None` | `None` | `None` | `None` | `0` (`has_any_tokens() == false`) |

- **`raw_json` deep-merge:** When both `self.raw_json` and `other.raw_json` are objects, insert/overwrite only keys present in `other` (bounded by `max_metadata_bytes` — **H1**!).
- **Safe Phase 3 caller updates (resolves B1 — zero double-subtraction!):**
  - `turn/stream/gateway.rs`: gate on `res.usage.has_any_tokens()`, pass `prompt: res.usage.context_input_tokens()` (inclusive!) into `UsageInfo` so `session/freehand/usage.rs:42-55` (`compute_cost_usd`) never double-subtracts cached tokens!
  - `gateway/transport/convert.rs:146-147` (`compute_cost_micros`): pass `usage.context_input_tokens()` and `usage.output_tokens.unwrap_or(0)` until Phase 5 adds separate cache-read/write rates.
  - `turn/usage_billing.rs:27-35, 59-60`: update `NormalizedUsage` struct literal to `Option<u64>` and keep `last_context_tokens = usage.prompt` (now inclusive of Anthropic cache read + write!).

---

## 11. Decoder Resource-Budget and Security Analysis

### 11.1 Separate Payload-Byte vs Heap-Estimate Budgets (Resolves B3, H1)

**Critical bug caught in review (`admission.rs:474-501`):** `estimate_json_value_bytes` currently **double-counts** `Value` size in arrays (`arr.capacity() * 32` + `32` per popped element = **64 B per 2-byte number**, 32× inflation) and charges `120+ B` per ~6 B object entry (20×+ inflation). Therefore:
1. **Fix `admission.rs:474-501` array double-count** (charge `arr.capacity() * size_of::<Value>()` once, skip adding `size_of::<Value>()` again when popping array children — keep iterative stack!).
2. Track **raw decoded payload bytes** (`String::len()` + serialized JSON byte length) for `max_total_decoded_bytes` — **never** compare inflated heap estimates against an 8 MiB wire-byte cap! Keep `estimate_event_bytes` / `estimate_json_value_bytes` solely for Phase 2's `ByteBudget` channel backpressure.

### 11.2 `DecoderLimits` (`gateway/limits.rs`, Embedded in `GatewayLimits`)

| Field | Default | Accounting Rule | Violation |
| --- | --- | --- | --- |
| `max_total_decoded_bytes` | `8 * 1024 * 1024` (8 MiB) | Decoded payload bytes across `text` + `reasoning` + `refusal` + `args` + `opaque` + `text_signatures` + merged `raw_json` | `GatewayError::Protocol` |
| `max_tool_call_slots` | `128` | Distinct slots in `StreamDecoder` + `EventAccumulator` | `GatewayError::Protocol` |
| `max_tool_args_bytes_per_call` | `2 * 1024 * 1024` (2 MiB) | Exact **delta-accounting** (`new_bytes - old_bytes`) when `ToolCallComplete` replaces a `ToolCallDelta` slot (**H1**!) | `GatewayError::Protocol` |
| `max_tool_args_bytes_total` | `8 * 1024 * 1024` (8 MiB) | Aggregate across all slots (delta-adjusted) | `GatewayError::Protocol` |
| `max_reasoning_buffer_bytes` | `2 * 1024 * 1024` (2 MiB) | Active Anthropic `thinking` buffer + accumulated `reasoning` | `GatewayError::Protocol` |
| `max_metadata_bytes` | `4 * 1024 * 1024` (4 MiB) | `signature`, `encrypted_content`, `thoughtSignature`, `reasoning_details`, `text_signatures`, **AND merged `Usage.raw_json`!** (**H1**) | `GatewayError::Protocol` |
| `max_opaque_blocks` | `128` | Count of `OpaqueBlock`s | `GatewayError::Protocol` |
| `max_content_blocks` | `256` | Active + completed blocks (`active_blocks`, `items`, `saw_text_delta`, `saw_refusal_delta`) | `GatewayError::Protocol` |
| `max_extension_events` | `1_024` | Unknown `ExtensionEvent`s per stream (counted, dropped after cap or `Protocol` — never unbounded!) (**H1**) | Drop + warn (or `Protocol`) |

- **Concurrent memory bound:** Under Phase 2's `Admission` (`max_concurrent_requests = 8`), worst-case decoded payload across active `complete()`/`EventAccumulator` instances is `8 × 8 MiB = 64 MiB` (plus Phase 2's `32 MiB` aggregate channel budget, excluding allocator/TLS/HTTP/caller copies — honest caveat matching `client/limits.rs:28-33`).
- **Cleanup on every exit path:** Owned local state inside each task/attempt; zero shared mutable state, zero locks, zero leaks on cancel/timeout/shutdown/panic unwind.
- **Security invariants unchanged:** `Policy::none()`, `retry::never()`, `apply_auth_async`, `CREDENTIAL_HEADER_DENYLIST`, origin/endpoint validation, loopback-only `BIFROST_VIRTUAL_KEY`, `RedactedMessage` scrubbing, `CancelToken` multi-waiter precedence (`Cancelled > Shutdown > SinkClosed`), `ByteBudget` + `EventTicket`, zero cross-provider metadata leakage, zero untrusted `system`/`developer` promotion.

---

## 12. Existing Transport Integration Strategy (R1, Q4)

1. **`gateway/transport/stream.rs` (R1):** Instantiate a fresh `StreamDecoder::new(candidate.target.clone(), DecoderLimits::default(), unique_id_seed)` + `EventAccumulator` **inside each attempt iteration**. Call `decoder.finish_stream()` on clean EOF. Move owned fields out via `EventAccumulator::into_stream_result()` (zero double memory!). Carry `text_signatures`, `thought_signature`, `item_id`, `raw_arguments` into `GatewayStreamResult` → `StreamAccum` → `transcript.json` (**B2**). Note: newly enforced 2 MiB per-call arg / reasoning caps are documented as intentional DoS protection for Stack B.
2. **Narrow legacy Q4 safety fixes:** `turn/stream/sse.rs` (inline error, `finish_reason`, `refusal`, `id`/`name` hygiene); `turn/stream/http.rs` (outbound-only `reasoning_content` strip — no `atomic_write_json`; `stream_usage` cap; decouple `reasoning_effort` from `stream_reasoning` per **M3**); `turn/stream/gateway.rs` (delete dead `continuation.json` writer; propagate `finish_reason`; `context_input_tokens()` + `has_any_tokens()`); `turn/tool/batch.rs:204-210` & `subagent/runner.rs:373-380` (reject malformed/non-object args — **C-12**).
3. **Remaining legacy transport resource-limit weaknesses (documented for Phase 4):** `BufReader::read_line` invalid-UTF-8 failure & uncapped lines (`transport/events.rs:26-44`), unbounded `gateway/sse.rs` `SseDecoder`, thread-per-stream with 50 ms `AtomicBool` poll (`events.rs:18`), per-call blocking `reqwest::Client` (`stream.rs:57`), no separate `first_byte_timeout`, and no `application/json` handling in `http.rs`.

---

## 13. Backward Compatibility and Migration Strategy

- All new fields on `blocks.rs` (`thoughtSignature`, `toolName`, `rawArguments`, `itemId`) and `ModelCapabilities` (5 flags) use `#[serde(default, skip_serializing_if = "Option::is_none")]` / `#[serde(default)]`.
- Historical Gemini `OpaqueBlock`s (`thoughtSignature` camelCase, `thought: true`) validate cleanly; replay deduplicates legacy sibling `OpaqueBlock`s while new responses use single inline ownership (**Q2**).
- Historical `ToolResultBlock`s without `toolName` resolve via `ToolCall.id -> name` map (**Q8**).
- Existing user `continuation.json` files are **never deleted** (**Q1**).
- Zero SQLite schema migrations, zero `store.json` format bumps, clean revert rollback.

---

## 14. Complete Finding-to-Remediation Matrix (All 61 Items)

*(All 61 IDs verified unique and mapped — 16 Critical, 17 Important, 15 Minor, 5 Footnotes, 3 New Edge Cases, 5 Informational.)*

| ID | Remediation | Affected Module(s) | Slice | Test | AC | Phase |
| --- | --- | --- | --- | --- | --- | --- |
| **C-01** | Validate camelCase `thoughtSignature` | `opaque.rs`, `gemini.rs` | 3.1 | `gemini_thought_signature_round_trip` | AC-2 | Ph3 |
| **C-02** | Resolve `functionResponse.name` via `toolName`/map; error if missing | `blocks.rs`, `conversation.rs`, `gemini.rs` | 3.1 | `gemini_function_response_name_and_errors` | AC-3 | Ph3 |
| **C-03** | Stateful monotonic `fc_index` + preserve `fc.id` + unique `id_seed` | `gemini.rs`, `decoder.rs`, `transport/stream.rs` | 3.2 | `gemini_parallel_multi_chunk_and_cross_turn_ids` | AC-3 | Ph3 |
| **C-04** | Inline `thoughtSignature` ownership + Stack B carry-through + legacy dedup | `blocks.rs`, `gemini.rs`, `transport/mod.rs`, `state.rs` | 3.1–3.3 | `gemini_signed_fc_emits_single_part` | AC-2 | Ph3 |
| **C-05** | Stateful `thinking` + `signature_delta` + `content_block_stop` (+ `max_tokens` carve-out) | `anthropic.rs`, `decoder.rs` | 3.2–3.3b | `anthropic_signed_thinking_sse_round_trip` | AC-2 | Ph3 |
| **C-06** | Thinking `budget_tokens` headroom & raised default `max_tokens` (L2 floor `1_024`) | `anthropic.rs`, `gateway/mod.rs` | 3.3b | `anthropic_thinking_budget_headroom_matrix` | AC-1 | Ph3 |
| **C-07** | Role coalescing, Anthropic `tool_result`-first & leading-`user` | `anthropic.rs`, `gemini.rs` | 3.3a/b | `parallel_tool_coalescing_and_ordering` | AC-1 | Ph3 |
| **C-08** | Inline `tool_use.input` fallback (non-empty `partial_json` rule) + zero-arg `"{}"` | `anthropic.rs`, `accumulate.rs` | 3.2–3.3b | `anthropic_inline_and_zero_arg_tool_use` | AC-3 | Ph3 |
| **C-09** | Separate `StreamDone` from `Finish(FinishReason)` | `gateway/mod.rs`, `accumulate.rs`, `decoder.rs` | 3.1–3.2 | `done_never_overwrites_semantic_finish` | AC-4 | Ph3 |
| **C-10** | Full `ResponsesStreamDecoder` (lazy `.delta`, `.done` defer, `incomplete` invalidates open slots) | `openai_responses.rs`, `decoder.rs` | 3.2–3.3d | `responses_full_sse_lifecycle_and_incomplete` | AC-1, AC-4 | Ph3 |
| **C-11** | `store: false`, `include: ["reasoning.encrypted_content"]`, delete dead `continuation.json` write | `openai_responses.rs`, `turn/stream/gateway.rs` | 3.3d, 3.4 | `responses_stateless_encrypted_replay` | AC-2, AC-8 | Ph3 |
| **C-12** | `ToolCallArguments::{Parsed, InvalidRaw}`; `Value::Null` invariant; block MCP (`batch.rs:204-210`) & subagent (`runner.rs:373-380`) | `blocks.rs`, `decoder.rs`, `accumulate.rs`, `convert.rs`, `batch.rs`, `subagent/runner.rs` | 3.1–3.4 | `malformed_and_truncated_args_never_execute` | AC-3 | Ph3 |
| **C-13** | Lossless `convert.rs` (images, reasoning, JSON tool results, diagnostics) | `transport/convert.rs` | 3.3e | `convert_round_trip_images_reasoning_json` | AC-1 | Ph3 |
| **C-14** | Q4: inline `error`, `finish_reason`, `refusal` in `turn/stream/sse.rs` | `turn/stream/sse.rs` | 3.4 | `legacy_sse_surfaces_inline_error_and_length` | AC-8 | Ph3 |
| **C-15** | Strict JSON parse + `decode_completion_json` + unified `DecodedCompletion::Normalized(CompletionResult)` | `client/{mod,runner}.rs`, `accumulate.rs`, 4 adapters | 3.2–3.4 | `complete_all_four_providers_and_protocol_errors` | AC-6 | Ph3 |
| **C-16** | Mutually exclusive `Option<u64>` usage, `context_input_tokens()`, `has_any_tokens()`, `raw_json` merge, caller fixes (B1) | `gateway/mod.rs`, 4 adapters, `convert.rs`, `usage.rs`, `turn/stream/gateway.rs`, `usage_billing.rs` | 3.1, 3.4 | `usage_normalization_and_merge_matrix` | AC-5 | Ph3 (DB/pricing **Ph5**) |
| **I-01** | Separate `openai_chat::decode_completion_json` (no `unwrap_or(choice)`) | `openai_chat.rs`, `client/runner.rs` | 3.3c | `openai_chat_non_streaming_and_hybrid` | AC-6 | Ph3 |
| **I-02** | Responses non-streaming `status: "failed"` w/o `type` | `openai_responses.rs` | 3.3d | `responses_non_streaming_failed_no_type` | AC-6 | Ph3 |
| **I-03** | `uses_max_completion_tokens` cap for `o1`/`o3`/`o4`/`gpt-5` | `provider.rs`, `openai_chat.rs`, `http.rs` | 3.1–3.3c | `openai_max_completion_tokens_matrix` | AC-1 | Ph3 |
| **I-04** | Update `conservative_for`, discovery caps, gate `streaming` (`GatewayError::Protocol`) | `provider.rs`, `discovery.rs`, `client/mod.rs` | 3.1, 3.4 | `capabilities_matrix_and_streaming_gate` | AC-1 | Ph3 |
| **I-05** | Decouple `reasoning_mode` vs `stream_reasoning` (R3); gate `http.rs` `stream_options` & `reasoning_effort` (M3) | `gateway/mod.rs`, `openai_chat.rs`, `http.rs` | 3.1, 3.4 | `reasoning_mode_decoupled_from_ui_flag` | AC-1 | Ph3 |
| **I-06** | `reasoning_details` opaque replay; cap-gated `reasoning_content` replay | `openai_chat.rs`, `provider.rs` | 3.3c | `openai_chat_reasoning_replay_scoped` | AC-2 | Ph3 |
| **I-07** | Q4: outbound-only `reasoning_content` strip (never mutate `transcript.json`) | `turn/stream/http.rs` | 3.4 | `http_strip_does_not_mutate_transcript` | AC-8 | Ph3 |
| **I-08** | Validate Gemini `thought: true` (optional/empty `text` when `thoughtSignature` present — M5) | `opaque.rs` | 3.1 | `opaque_gemini_thought_bool_validation` | AC-2 | Ph3 |
| **I-09** | `ToolChoice`, `ResponseFormat`, Anthropic thinking conflict guard | `gateway/mod.rs`, 4 adapters | 3.1, 3.3 | `tool_choice_and_response_format_matrix` | AC-1 | Ph3 |
| **I-10** | Q6 Gemini `parametersJsonSchema` / strict translator + `thinkingConfig` | `gemini.rs`, `schema.rs`, `provider.rs` | 3.1, 3.3a | `gemini_schema_strict_and_thinking_config` | AC-1 | Ph3 |
| **I-11** | Chat `index` fallback (never merge diff `id`), exact `name` rule (H5), empty `id`, dup-`id` | `openai_chat.rs`, `accumulate.rs`, `sse.rs` | 3.2–3.4 | `chat_tool_delta_edge_cases` | AC-3 | Ph3 |
| **I-12** | `ToolAliasMap` (`<=64`, `sha2`, sorted stable, passed into `compile_checked` — H7) + read-only `bash` desc | `gateway/alias.rs`, `registry.rs`, `subagent/request.rs` | 3.1 | `tool_alias_map_and_subagent_desc` | AC-3 | Ph3 |
| **I-13** | Subagent execution migration + billing ledger + `estimated` propagation | `subagent/runner.rs`, `models/usage.rs`, `usage.rs` | Ph4/Ph5 | Ph4/Ph5 tests | — | **Ph4** / **Ph5** |
| **I-14** | `Refusal`, `Incomplete`, `PauseTurn`, `promptFeedback.blockReason`, Gemini `MALFORMED_FUNCTION_CALL` suppression (M5) | `gateway/mod.rs`, 4 adapters | 3.1, 3.3 | `refusals_and_safety_blocks_all_providers` | AC-4 | Ph3 |
| **I-15** | Track `saw_finish`/`saw_done`; premature EOF error; `[DONE]` w/o reason → `Incomplete` | `decoder.rs`, `transport/stream.rs`, `turn/stream/gateway.rs` | 3.2–3.4 | `premature_eof_never_reports_stop` | AC-4 | Ph3 |
| **I-16** | Reconcile `ManagedBackend` `/health` auth divergence | `discovery.rs`, `client/mod.rs` | Ph4 | Discovery parity test | — | **Ph4** |
| **I-17** | (a) Interleaved `canonical_blocks` persistence; (b) partial usage on cancel/stall | `convert.rs`, `transport/stream.rs`, `client/runner.rs` | 3.3e | `interleaved_blocks_and_partial_usage` | AC-2 | Ph3 (read) / **Ph4–5** |
| **M-01** | OpenAI Chat `"error": null` guard | `openai_chat.rs` | 3.3c | `openai_chat_error_null_ignored` | AC-1 | Ph3 |
| **M-02** | Filter strictly to choice/candidate index `0` | `openai_chat.rs`, `gemini.rs` | 3.3a/c | `multi_choice_candidate_index_zero_only` | AC-4 | Ph3 |
| **M-03** | Prefer `payload.type` over generic `event: message` | `decoder.rs`, `openai_responses.rs`, `anthropic.rs` | 3.2 | `sse_event_message_does_not_shadow_type` | AC-1 | Ph3 |
| **M-04** | `gateway/url.rs` replaces `normalize_api_base` (delegating wrapper kept in `http.rs`) | `gateway/url.rs`, `http.rs`, 4 adapters, `discovery.rs` | 3.1 | `url_normalization_matrix` | AC-1 | Ph3 |
| **M-05** | `extract_function_tool` rejects `parameters: null` | `gateway/schema.rs` | 3.1 | `extract_function_tool_null_parameters` | AC-1 | Ph3 |
| **M-06** | Clamp Anthropic `temperature` to `0.0..=1.0` | `anthropic.rs` | 3.3b | `anthropic_temperature_clamped` | AC-1 | Ph3 |
| **M-07** | Conservative `prompt_caching` default (M4); omit `cache_control` on error | `anthropic.rs`, `provider.rs` | 3.1, 3.3b | `anthropic_cache_control_gating` | AC-1 | Ph3 |
| **M-08** | Forward `image_url.detail` | `openai_chat.rs` | 3.3c | `openai_chat_image_detail_preserved` | AC-1 | Ph3 |
| **M-09** | `uses_developer_role` derived from `target.base_url` host (M1) | `openai_chat.rs`, `discovery.rs`, `provider.rs` | 3.3c | `openai_chat_developer_role_scoping` | AC-1 | Ph3 |
| **M-10** | Optional `anthropic-beta` header; defer multimodal `ToolResultBlock` (R4) | `anthropic.rs`, `gateway/mod.rs` | 3.3b | `anthropic_beta_header_emitted` | AC-1 | Ph3 / **Ph4** |
| **M-11** | Bounded Gemini `nextPageToken` pagination (`MAX_DISCOVERY_PAGES = 20`) | `discovery.rs` | 3.3e | `gemini_discovery_pagination_bounded` | AC-1 | Ph3 |
| **M-12** | Persist `accum.reasoning` in `finish_without_tool_calls` | `turn/usage_billing.rs` | Ph4 | Ph4 test | — | **Ph4** |
| **M-13** | Fallback-target attribution on estimated usage | `turn/usage_billing.rs` | Ph5 | Ph5 test | — | **Ph5** |
| **M-14** | Per-block `OmittedBlock` notices; dedupe `repair.rs` | `turn/stream/gateway.rs`, `repair.rs` | Ph4 | Ph4 test | — | **Ph4** |
| **M-15** | Document `system_prompt` boundary; flush parts before `ToolResult` | 4 adapters | 3.3 | `mixed_user_block_ordering` | AC-1 | Ph3 |
| **F-01** | Skip empty text blocks in Anthropic | `anthropic.rs` | 3.3b | `anthropic_skips_empty_text` | AC-1 | Ph3 |
| **F-02** | Explicit omission/error for Gemini `ImageSource::Url` | `gemini.rs` | 3.3a | `gemini_url_image_not_silently_dropped` | AC-1 | Ph3 |
| **F-03** | Tighten `validate_replay` (`toolName`, dup result, orphan check) | `conversation.rs` | 3.1 | `validate_replay_strict_matrix` | AC-3 | Ph3 |
| **F-04** | `GatewayError::Inline` carries `retryable_hint` (H3) | `decoder.rs`, `client/error.rs`, `transport/stream.rs` | 3.2, 3.4 | `inline_error_retry_hint_pre_delta_only` | AC-4 | Ph3 |
| **F-05** | Prune empty `CanonicalMessage` after foreign opaque omission | `compatibility.rs` | 3.1 | `compatibility_prunes_empty_messages` | AC-2 | Ph3 |
| **E-01** | Gemini `"error": null` guard | `gemini.rs` | 3.3a | `gemini_error_null_ignored` | AC-1 | Ph3 |
| **E-02** | Omit empty assistant message after reasoning/opaque drop | `openai_chat.rs` | 3.3c | `openai_chat_omits_empty_assistant` | AC-2 | Ph3 |
| **E-03** | Guard `!text.is_empty()` for user content in `convert.rs` | `transport/convert.rs` | 3.3e | `convert_skips_empty_user_text` | AC-1 | Ph3 |
| **N-01** | Delete dead `continuation.json` write (keep user files) | `turn/stream/gateway.rs` | 3.4 | `no_continuation_json_writes` | AC-8 | Ph3 |
| **N-02** | Keep `#[allow(dead_code)] pub(crate) mod client;` | `gateway/mod.rs:9-11` | Ph4 | Verify unchanged | AC-9 | **Ph4** |
| **N-03** | Unified `EventAccumulator` removes `fold_event` duplication | `gateway/accumulate.rs` | 3.2 | Covered by AC-6 | AC-6 | Ph3 |
| **N-04** | Preserve existing security/header/`stream_options` strengths | `http.rs`, `client/http.rs`, `anthropic.rs`, `stream.rs` | All | Existing tests green | AC-7 | Preserved |
| **N-05** | Mandatory `batch.rs` `deferred_results` + dup `call.id` + `extensions.rs` direct writes | `batch.rs`, `extensions.rs`, `repair.rs` | Ph4 | Ph4 cancel test | — | **Ph4** |

---

## 15. Deterministic Contract-Test Matrix

All fixtures live under `crates/openagent-runtime/src/gateway/tests/fixtures/{openai_chat,openai_responses,anthropic,gemini}/`. Includes every scenario from §14 plus explicit regression tests for **B1** (double-subtraction & 100% cache hit through `UsageInfo`), **B2** (Stack B `transcript.json` Gemini `thoughtSignature` round-trip), **B3** (legitimate 500 KiB JSON array/object passes `max_total_decoded_bytes`), **H1** (10,000 `Usage` frames with unique keys & `ExtensionEvent`s hit caps cleanly; slot replacement delta-accounts accurately), **H2** (strict `arguments: Value::Null` when `raw_arguments.is_some()` across all 4 compilers), **H3** (`GatewayError::Inline` non-retryable when `retryable_hint == false`), **H4** (Responses `.delta`/`.done` without `output_item.added`), **H5** (Chat `name` progressive/fragment/repeat rules & `[DONE]`-without-output), **H6** (Anthropic `max_tokens`-truncated thinking without signature, empty `partial_json`, non-object `inline_input`), **H7** (cross-turn `ToolAliasMap` stability with disconnected MCP server), and **H8** (duplicate promoted raw JSON key rejected on deserialize). Also replaces all 9 false-positive tests from Investigation §8.1.

---

## 16. Proposed Implementation Slices and Dependency Graph

```text
Slice 3.1 (IR, Limits, URL, Schema, Alias)
  openagent-protocol: blocks.rs (incl. BlockValidationError::MetadataConflict + dup-key deser),
                      opaque.rs, conversation.rs, compatibility.rs, provider.rs
  openagent-runtime:  gateway/{mod,limits,url,schema,alias}.rs, config/agent/http.rs (thin wrapper),
                      gateway/client/admission.rs (fix array double-count + match InlineError),
                      gateway/client/error.rs (Inline retryable_hint),
                      tool/tools/registry.rs, subagent/request.rs
         │
         ▼
Slice 3.2 (Stateful Decoder & Bounded Accumulator)
  gateway/decoder.rs, gateway/accumulate.rs
         │
         ├───────────────────┬───────────────────┬───────────────────┐
         ▼                   ▼                   ▼                   ▼
Slice 3.3a: gemini   Slice 3.3b: anthropic  Slice 3.3c: chat   Slice 3.3d: responses
         │                   │                   │                   │
         └───────────────────┴─────────┬─────────┴───────────────────┘
                                       ▼
Slice 3.3e: convert.rs (incl. compute_cost_micros -> context_input_tokens())
            + transport/{mod,stream,events}.rs (R1, B2) + discovery.rs
            + turn/state.rs (B2)
                                       │
         ┌─────────────────────────────┴─────────────────────────────┐
         ▼                                                           ▼
Slice 3.4: GatewayClient::complete() (Q7) + Narrow Q4 Fixes    Slice 3.5: Fixtures & Contract Suite
  client/{mod,runner}.rs (remove is_unsupported_non_streaming)   tests/fixtures/{4 providers}
  turn/stream/{gateway,sse,http}.rs (Q1, Q4, B1, M3)             replace 9 false positives + update
  turn/usage_billing.rs (B1 Option<u64> + B2 persist)            streaming.rs:94-95, ops.rs:268,296,
  turn/tool/batch.rs:204-210, subagent/runner.rs:373-380         stream.rs:68-69,471-472,593,
  session/freehand/usage.rs (Q3 UsageInfo)                       tests/mod.rs:61,74
```

---

## 17. Measurable Acceptance Criteria

- **AC-1:** All 4 adapters pass golden compile, capability, multimodal, `tool_choice`, `ResponseFormat`, URL, schema (Q6), and `event: message` contract tests.
- **AC-2:** Zero replay crashes or duplicate parts across both `GatewayClient` **and** Stack B (`transcript.json` round-trip via B2): Gemini `thoughtSignature` (text & FC) and `thought: true` round-trip with `parts.len() == 1`; Anthropic `thinking`+`signature_delta`+`redacted_thinking` round-trip verbatim; OpenAI Responses stateless `store: false` + `include: ["reasoning.encrypted_content"]`; cross-provider switch omits incompatible metadata and prunes empty turns (F-05/E-02).
- **AC-3:** Gemini `functionResponse.name` == declared `functionCall.name` (mismatch/unresolved rejected explicitly); `ToolAliasMap` keeps names `<= 64` chars, deterministic across turns, with reverse lookup; zero-arg tools produce `"{}"`; malformed/truncated/`Length`/cancelled calls stay `InvalidRaw` (`arguments: Value::Null`) and never execute (incl. MCP & subagent).
- **AC-4:** `[DONE]`/`message_stop` never overwrite semantic `FinishReason`; `[DONE]` without `finish_reason` yields `Incomplete`; premature EOF / unclosed blocks return `GatewayError::Stream`; repeated terminal events never duplicate tool calls/args; only choice/candidate index `0` emitted; `GatewayError::Inline` honors `retryable_hint`.
- **AC-5:** Mutually exclusive `NormalizedUsage` buckets verified across all 4 providers; `merge_from` deep-merges `raw_json` (bounded); 100% cache hits pass `has_any_tokens()`; unknown usage stays `None`; `context_input_tokens()` prevents double-subtraction in `compute_cost_usd` & `compute_cost_micros`. **Zero SQLite migration or `storage/billing/*` files modified.**
- **AC-6:** `GatewayClient::complete()` returns `DecodedCompletion::Normalized(CompletionResult)` for all 4 real non-streaming payloads, `Unrecognized` for truly unknown JSON, and `GatewayError::Protocol` for bad JSON / non-object / literal `"[DONE]"`. `stream()` still returns `GatewayOutcome` without unbounded accumulation.
- **AC-7:** Every `DecoderLimits` cap breach returns `GatewayError::Protocol`; legitimate 500 KiB JSON array/object passes `max_total_decoded_bytes` (B3 fixed); all Phase 2 cancel/admission/deadline/redirect/redaction tests pass unmodified.
- **AC-8:** Legacy Q4 safety tests pass (`sse.rs` inline error & `length`; `http.rs` non-mutating strip & R3 decoupling; `continuation.json` writer deleted, user files untouched).
- **AC-9:** `#[allow(dead_code)] pub(crate) mod client;` intact; zero execution migration; `cargo test -j 1 --workspace -- --test-threads=1`, `cargo clippy -j 1 --workspace --all-targets -- -D warnings`, `cargo fmt --all -- --check`, and `scripts/guardrails.ps1` all green.

---

## 18. Live Provider Verification Strategy (Mock vs Live Distinction)

Passing mock fixtures verifies *contract conformance against our documented expectations* — it does **not** prove live cloud provider or Bifrost compatibility.

| Surface | Verified by Mock Fixtures (CI) | Requires Opt-In Live Smoke Test (`#[ignore]`) |
| --- | --- | --- |
| OpenAI Chat Completions | All §15 scenarios | `max_completion_tokens`, `developer` role, `stream_options.include_usage` on Kiri Bifrost |
| OpenAI Responses | All §15 scenarios | `store: false` + `include: ["reasoning.encrypted_content"]`, EasyInputMessage `"type": "message"` |
| Anthropic Messages | All §15 scenarios | Extended thinking + `signature_delta` replay, `thinking` + `tool_choice` conflict, Bifrost `/anthropic/v1/messages` & `cache_control` |
| Gemini Native | All §15 scenarios | `thoughtSignature` replay on Gemini 2.5/3+, `parametersJsonSchema`, Bifrost pass-through path (`/v1beta` vs `/genai/v1beta`) |

Live tests remain `#[ignore]`, gated by `OPENAGENT_LIVE_GATEWAY=1`, strictly read-only/non-destructive, using runtime env credentials only (never hardcoded, never persisted).

---

## 19. Explicit Phase 4 and Phase 5 Carry-Forwards

### Phase 4 — Unified Execution Migration, UI Pump & Transcript Fidelity
- **Mandatory `batch.rs` transcript-fidelity regression (`N-05`):** flush completed/denied `deferred_results` before cancellation returns `BatchOutcome::Stop` (`batch.rs:73, 104-107, 241-244, 273-276, 344-351`); fix `PolicyRevoked`/`LeaseConflict` direct writes (`batch.rs:246-263, 277-293`, `extensions.rs:170-189`); fix **duplicate `call.id` collision** inside `deferred_results: BTreeMap`; synthesize `INTERRUPTED_TOOL_RESULT` (`freehand/mod.rs:110`) only for unexecuted calls, with byte-for-byte regression test.
- Migrate main turns (`turn/mod.rs:255-260`) & subagents (`subagent/runner.rs` — **I-13**) onto `GatewayClient` + unified `RecoveryCoordinator`.
- Migrate GPUI event pump (`apps/desktop/src/app/turn.rs:344, 402, 415`) onto bounded receiver.
- Remove `#[allow(dead_code)]` on `pub(crate) mod client;` (`gateway/mod.rs:9-11`).
- Resolve §12.3 legacy transport weaknesses (`BufReader::read_line`, unbounded `SseDecoder`, per-call blocking client, thread-per-stream).
- Reconcile `ManagedBackend` `/health` auth divergence (**I-16**).
- Persist `accum.reasoning` in `finish_without_tool_calls` (**M-12**), surface per-block `OmittedBlock` detail & dedupe `repair.rs` (**M-14**), write interleaved `canonical_blocks` (**I-17a**).
- Native multimodal `ToolResultBlock` content (**R4**).

### Phase 5 — Billing Persistence, Pricing & Cost Attribution (Q3)
- SQLite `billed_usage` migration (`cached_read_tokens`, `cache_write_tokens`, `reasoning_tokens`, `cost_basis`).
- `ModelPricing` & `compute_cost_micros` cache-read/write rates (reasoning already included in normalized billable output).
- Persist `CostBasis::MissingPricingExplicitZero` (`"Unpriced"` vs `"$0.00"`).
- Remove `f64`→`i64` micro-dollar round-trip in `session/freehand/usage.rs:151-196`; route via `BillingService`.
- Fallback-target estimated attribution (**M-13**), subagent `UsageSource::Estimated` / parent `estimated` propagation (**I-13**), partial/cancelled/stalled usage ledger recording (**I-17b**).

### Phase 6 — Legacy Retirement (After Proven Parity)
- Retire `turn/stream/{http,sse}.rs`, `use_gateway_transport`, blocking `apply_auth`, `reqwest`'s `blocking` feature (after `mcp/http.rs` migrates).

---

## 20. Remaining Architectural Questions

None — **all Q1–Q8, R1–R4, D1–D2, and independent design review findings are resolved.**

---

## 22. Approved Implementation Defaults (D1–D2) & Mandatory Safeguards

### D1 — Anthropic Thinking Headroom (Approved)
- `MIN_OUTPUT_HEADROOM` defaults to `4_096` tokens.
- Permit an intentional `1_024`-token non-thinking output floor when explicit `max_output_tokens` is tight (`1_024 + min_budget <= max_output_tokens <= budget + MIN_OUTPUT_HEADROOM`).
- Respect model-specific minimum thinking budgets, maximum output limits, adaptive thinking capability flags, and capability constraints.
- **Do not silently override explicitly requested reasoning settings** — return a typed `CompileError::ConflictingOptions` (or explicit diagnostic) when an explicit `ReasoningMode::Enabled` cannot be satisfied within the model's or request's output limits.
- Cover boundary and overflow arithmetic with unit tests (checked/saturating math).

### D2 — Unsupported Multimodal Tool Results (Approved)
- Preserve structured JSON tool results through lossless, bounded JSON serialization (never truncate silently, never collapse to `""`).
- Emit `ConversionDiagnostic::UnsupportedMultimodalToolResult` for unsupported native multimodal tool-result content (never forward unrestricted base64 image payloads as ordinary text).
- Keep `ToolResultBlock.content: String` during Phase 3; enforce bounded serialization size (`MAX_TOOL_RESULT_SERIALIZED_BYTES`) and defer native multimodal tool results to Phase 4.

### Seven Mandatory Implementation Safeguards
1. **Ordered canonical content:** Preserve exact ordering and 1:1 ownership of text, reasoning, signatures, tool calls, refusals, and opaque blocks. Detached `Vec<String>` signature lists are prohibited; `OutputBlock` / `block_index` association is required across `CompletionResult` and Stack B carry-through. Reject ambiguous legacy replay explicitly.
2. **Tool execution eligibility:** Separate syntactically complete arguments from executable tool calls via `ToolExecutionEligibility::{Eligible, Blocked(ToolBlockReason)}`. Block ALL tool execution after cancellation, unexpected EOF, `Length`/`Incomplete`, `ContentFilter`, `Refusal`, provider error, `MALFORMED_FUNCTION_CALL`, invalid arguments, or missing terminal event — including previously emitted `ToolCallComplete` events invalidated by a later terminal event.
3. **Tool alias correctness:** Detect and resolve actual SHA-256 hash collisions deterministically (extending hash slice / deterministic disambiguation), guard collisions against core built-ins, already-valid names, and disconnected historical MCP tools. Never dispatch unknown or ambiguous aliases.
4. **Decoder memory accounting:** Distinguish wire bytes, decoded payload bytes, and estimated heap allocation (including decoder state, `EventAccumulator`, temporary `serde_json::Value` parsing, generated event vectors, retained raw bodies, and queued events). Preserve Phase 2 per-stream/aggregate backpressure and admission limits; avoid unbounded temporary allocations before limit checks.
5. **Usage normalization:** Preserve unknown (`None`), explicit zero (`Some(0)`), and partial usage distinctly; define cumulative (`message_delta`, `usageMetadata`) vs incremental semantics; use checked/saturating arithmetic to prevent overflow, underflow, double counting, and wrong context totals; preserve Phase 2/legacy billing compatibility without SQLite/pricing redesign.
6. **Replay provenance:** Require `(provider_id, connection, api_kind, model_id)` compatibility checks for signed/encrypted replay content — never assume matching `ApiKind` alone implies replay compatibility. Preserve existing user data and historical conversation readability.
7. **Shared module boundaries:** `gateway/{decoder,accumulate,limits,alias,schema,url}.rs` must **never** import `gateway::client::*`. Shared outcome/error types (`GatewayError` / `DecodeError`, `GatewayOutcome`, `CompletionResult`, `DecodedCompletion`) live without circular dependencies; keep `#[allow(dead_code)] pub(crate) mod client;` intact until Phase 4.

---

## 21. Independent Design Review Record

An independent read-only hostile design review subagent audited the initial draft against the repository source and returned **REQUEST CHANGES** with 4 BLOCKERs, 8 HIGHs, 7 MEDIUMs, and 4 LOWs (all 61 finding IDs verified present and unique; zero phase-boundary violations outside noted fixes). Every item has been incorporated into this finalized specification:

| Review ID | Severity | Issue Caught | Resolution in This Spec |
| --- | --- | --- | --- |
| **B1** | BLOCKER | `NormalizedUsage` `Option<u64>` / uncached `input_tokens` breaks callers & double-subtracts cached tokens in `compute_cost_usd` (`usage.rs:42-55`) | §1 (Q3), §3.4, §10, §16 — update `convert.rs`, `usage_billing.rs`, `turn/stream/gateway.rs`, and tests to use `context_input_tokens()` / `has_any_tokens()` |
| **B2** | BLOCKER | Stack B (`GatewayStreamResult` → `StreamAccum` → `transcript.json`) dropped `thought_signature`/`item_id`/`raw_arguments`, breaking AC-2 | §3.4, §4.2, §12.1, §16 — carry fields through Stack B & `transcript.json` in Phase 3 |
| **B3** | BLOCKER | `estimate_json_value_bytes` (`admission.rs:474-501`) double-counts array `Value`s (32× inflation), killing legitimate <400 KiB JSON | §11.1, §17 (AC-7) — fix array double-count + track raw decoded bytes for `max_total_decoded_bytes` |
| **B4** | BLOCKER | `DecodedCompletion` vs `DecodedCompletionBody` contradiction + unlisted exhaustive match callers (`admission.rs`, `runner.rs`, `ops.rs`, `stream.rs`) | §3.3, §3.4, §16 — unified `DecodedCompletion`; all callers listed |
| **H1** | HIGH | Unbounded `ExtensionEvent` / `Usage.raw_json` / `TextSignature`; slot-replace double-charge; `EventAccumulator`+`GatewayStreamResult` double-copy | §6.3, §11.2 — `max_extension_events`, `raw_json`/`TextSignature` charged to `max_metadata_bytes`, delta-accounting, `into_stream_result()` |
| **H2** | HIGH | `ToolCallBlock.arguments` unspecified when `raw_arguments.is_some()` (coerced to `{}` in Anthropic/Gemini) | §4.1, §7.3 — strict `Value::Null` invariant validated & enforced across all 4 compilers |
| **H3** | HIGH | `GatewayError::Inline` lacked `retryable_hint` (`client/error.rs:116, 236-248`) | §3.3, §3.4, §14 (F-04) — structured `GatewayError::Inline` honoring `retryable_hint` |
| **H4** | HIGH | `ResponsesStreamDecoder` missing `output_item.added`, `.done` precedence, `incomplete` open slots, `saw_refusal`, missing `reasoning.id` | §5.2 — fully deterministic rules added |
| **H5** | HIGH | `ChatStreamDecoder` draft prose for `name`, `[DONE]` w/o output, missing `index` diff `id`, `ToolCalls`/`Refusal` promotion | §5.1 — exact deterministic rules replace draft prose |
| **H6** | HIGH | `AnthropicStreamDecoder` `max_tokens`-truncated thinking w/o sig, empty `partial_json`, non-object inline `input`, required `index` | §5.3 — carve-out & strict rules added |
| **H7** | HIGH | `ToolAliasMap` missing from `compile_checked` & cross-turn stability unspecified | §3.3, §7.1 — passed into `compile_checked`; sorted + `sha2` content-addressed |
| **H8** | HIGH | Standard `serde_json` last-write-wins hides duplicate raw JSON keys from `validate()` | §4.3, §16 — custom dup-key `Deserialize` helper + `BlockValidationError::MetadataConflict` |
| **M1–M7** | MEDIUM | `conservative_for` lacks `base_url`; `id_seed` uniqueness; `http.rs:69` R3 gap; `prompt_caching` default; Gemini `MALFORMED_FUNCTION_CALL` suppression & `thought: true` empty text; `url.rs` vs `normalize_api_base`; missing struct literals & `streaming` gate | §3.1, §3.4, §5.4, §8.1, §9, §12.2 — all resolved |
| **L1–L4** | LOW | Stale citations (`admission.rs:474`, `batch.rs:204-210`, `subagent/runner.rs:373-380`), `1_024` clamp floor note, `stream()` `ToolCallComplete` note, `gateway::client` isolation | Fixed in-place throughout |
