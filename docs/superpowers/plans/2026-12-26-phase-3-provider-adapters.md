# Phase 3 Provider Adapter Correctness and Protocol Contract Verification — Implementation Plan

> **Status:** Finalized implementation plan incorporating independent hostile plan review (all 3 `BLOCKER`, 5 `HIGH`, 3 `MEDIUM`, and 3 `LOW` findings resolved — see end section). Ready for explicit approval before TDD and subagent-driven implementation.
>
> **For agentic workers:** Controlled sequential subagent-driven development. One fresh implementation subagent per task, followed by independent spec-compliance and code-quality/security/protocol review after every task. Parallelize **only** Slices 4–7 (the four provider adapters) once Slices 1–3 land and interfaces are locked. Steps use checkbox (`- [ ]`) syntax for tracking.
>
> **Limitation notice:** `C:\Users\bharg\.gemini\plugins\superpowers\skills\writing-plans\SKILL.md` is not present on disk in this session. This plan was authored directly from the approved specs, engineering review, and repository source following the established `docs/superpowers/plans/` format (matching [`2026-12-26-phase-2-async-gateway-foundations.md`](2026-12-26-phase-2-async-gateway-foundations.md)).

**Goal:** Correct protocol encoding, stateful streaming decoding, non-streaming `complete()` normalization, tool-call validation & execution eligibility, collision-safe tool aliases, signed/encrypted reasoning replay, turn coalescing, multimodal user input conversion, capability gating, and usage normalization across all four wire APIs (`OpenAiChatCompletions`, `OpenAiResponses`, `AnthropicMessages`, `GeminiGenerateContent`) — with **zero** production execution migration, **zero** billing DB/pricing redesign, and **zero** new dependencies.

**Architecture:**
- Shared, `gateway::client`-independent core modules (`gateway/{limits,url,schema,alias,decoder,accumulate}.rs`) own `DecoderLimits`, `DecodeError`, `StreamDecoder` (closed 4-variant enum), `EventAccumulator`, `OutputBlock`, `ToolExecutionEligibility`, and `ToolAliasMap`.
- `gateway/client/*` adapts `DecodeError` → redacted `GatewayError` and wraps `GatewayOutcome` inside `CompletionResult` for `DecodedCompletion::Normalized(CompletionResult)` — zero circular deps, zero imports from `gateway::client` in shared modules, preserving `#[allow(dead_code)] pub(crate) mod client;`.
- Existing blocking `gateway/transport/stream.rs` adopts per-attempt `StreamDecoder` + `EventAccumulator` (**R1**) and carries ordered `output_blocks` / `thought_signature` / `item_id` / `raw_arguments` through `GatewayStreamResult` → `StreamAccum` → `transcript.json` (**B2**, Safeguard #1).
- Legacy `turn/stream/{http,sse}.rs`, `turn/tool/batch.rs`, and `subagent/runner.rs` receive **only** narrowly scoped **Q4** / **Q5** / **R3** safety fixes.

**Tech Stack:** Rust edition 2024 (MSRV 1.85), existing workspace crates only (`openagent-protocol`, `serde`, `serde_json`, `sha2`, `reqwest`, `tokio`, `tracing`). **Zero new dependencies.**

**Approved Inputs:**
- Spec: [`docs/superpowers/specs/2026-12-26-phase-3-provider-adapters-design.md`](../specs/2026-12-26-phase-3-provider-adapters-design.md)
- Eng review: [`docs/superpowers/specs/2026-12-26-phase-3-eng-review.md`](../specs/2026-12-26-phase-3-eng-review.md)
- Investigation: [`docs/superpowers/specs/2026-12-26-phase-3-provider-adapters-investigation.md`](../specs/2026-12-26-phase-3-provider-adapters-investigation.md)
- Phase 2 spec: [`docs/superpowers/specs/2026-12-26-phase-2-async-gateway-foundations-design.md`](../specs/2026-12-26-phase-2-async-gateway-foundations-design.md)
- Binding decisions: **Q1–Q8**, **R1–R4**, **D1** (Anthropic headroom), **D2** (unsupported multimodal tool results), and **Safeguards #1–#7**.

---

## Global Constraints & Phase Boundaries

- **No `unsafe`** outside `openagent-sandbox-windows`; **no `unwrap()`, `expect()`, `panic!`**; strict Clippy (`-D warnings`), `cargo fmt --all -- --check`, and all 7 guardrails (`powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1`).
- **No file over 800 lines** (`scripts/guardrails/file-size.mjs`).
- **Zero new dependencies** (`sha2.workspace = true` is already in `crates/openagent-runtime/Cargo.toml`).
- **Zero imports of `gateway::client::*`** inside `gateway/{limits,url,schema,alias,decoder,accumulate,anthropic,gemini,openai_chat,openai_responses}.rs` or `gateway/transport/*`.
- **Keep `#[allow(dead_code)] pub(crate) mod client;`** at `crates/openagent-runtime/src/gateway/mod.rs:9-11`.
- **Preserve dirty-tree changes:** work only on task-scoped files; zero edits to `apps/desktop/src/` (`connection_id` and `max_output_tokens` live on `CompileOptions` with `Default`, keeping `ProviderTarget` untouched in Phase 3); no destructive git operations; no commits/branches/worktrees unless explicitly requested.
- **No Docker, Bifrost database, credentials, or user-data modifications** (never delete existing user `continuation.json` files).
- **Strict Phase 4 carry-forwards (DO NOT implement here):** `batch.rs` `deferred_results` mid-batch cancel transcript fidelity, duplicate `call.id` collision in `deferred_results: BTreeMap`, `extensions.rs:170-189` direct transcript writes, main-agent & subagent execution migration to `GatewayClient`, GPUI event-pump migration, `RecoveryCoordinator`, native multimodal `ToolResultBlock`, `ManagedBackend` `/health` auth divergence (`I-16`), `finish_without_tool_calls` reasoning persistence (`M-12`), `OmittedBlock` detail / `repair.rs` dedupe (`M-14`), removing `#[allow(dead_code)] mod client`.
- **Strict Phase 5 carry-forwards (DO NOT implement here):** SQLite `billed_usage` schema migration, `ModelPricing` cache-read/write rates, `CostBasis` persistence, `f64`→`i64` micro-dollar cleanup, fallback-target estimated attribution (`M-13`), subagent billing ledger / `estimated` propagation (`I-13`), partial/cancelled/stalled usage ledger persistence (`I-17b`).
- **Strict Phase 6 carry-forwards:** retiring `turn/stream/{http,sse}.rs`, blocking `apply_auth`, `reqwest/blocking`.

---

## Execution & Autonomous Subagent Rules

1. **Sequential by default:** Execute Slices 1 → 2 → 3 → (4, 5, 6, 7 in parallel or sequence; no shared files except explicit adapter modules) → 8 → 9 → 10 → 11 → 12.
2. **Atomic compile boundaries:** Slices marked **Atomic** must land with all listed callers updated together so `cargo check -j 1 --workspace` stays green after every single slice.
3. **Per-task TDD loop:**
   - Write behavioral RED test reproducing the actual defect directly against existing code (do **not** rely on missing-symbol compile failures when the defect can be reproduced directly).
   - Run the targeted test and verify it fails for the **expected behavioral reason**.
   - Implement minimal GREEN change.
   - Re-run targeted test, `cargo clippy -j 1 -p <crate> --all-targets -- -D warnings`, and `cargo fmt --all -- --check`.
   - Run **independent spec-compliance review** + **independent code-quality/protocol/security/concurrency review** before advancing.
4. **Stop conditions (autonomous after approval):** Stop **only** on a genuine architectural blocker, unsafe change, unresolved review failure, or final completion.
5. **Estimated complexity:** ~12 slices, ~4–6 focused files per slice (all well below the 800-line guardrail).

---

## Dependency Graph

```text
Slice 1: Canonical IR, Provenance, Strict Serde (openagent-protocol)
   │     [blocks.rs, opaque.rs, conversation.rs, compatibility.rs, messages/mod.rs]
   ▼
Slice 2: Shared Event Contracts, DecodeError, Capabilities, DecoderLimits, URL
   │     [protocol/models/provider.rs, gateway/{mod,limits,url}.rs, config/agent/http.rs,
   │      gateway/client/{error,admission}.rs]  <-- ATOMIC with NormalizedStreamEvent/Error
   ▼
Slice 3: Tool Argument Validation, Execution Eligibility, Schema & Alias Map
   │     [gateway/{alias,schema}.rs, tool/tools/registry.rs, subagent/request.rs]
   ▼
   ├─── Slice 4: OpenAI Chat Completions (openai_chat.rs)   ─┐
   ├─── Slice 5: OpenAI Responses (openai_responses.rs)      ├─ (Independent — parallel-safe
   ├─── Slice 6: Anthropic Messages (anthropic.rs)           │   once Slice 3 + decoder stub land!)
   └─── Slice 7: Gemini Native (gemini.rs)                  ─┘
   │
   ▼
Slice 8: Shared EventAccumulator, OutputBlock & Non-Streaming CompletionResult
   │     [gateway/{decoder,accumulate}.rs, client/{mod,runner}.rs]  <-- ATOMIC DecodedCompletion
   ▼
Slice 9: Usage Normalization & Caller Compatibility (Q3, zero double-subtraction)
   │     [gateway/mod.rs, 4 adapters, transport/convert.rs, session/freehand/usage.rs,
   │      turn/stream/gateway.rs, turn/usage_billing.rs]  <-- ATOMIC Option<u64> migration
   ▼
Slice 10: Shared StreamDecoder in Blocking Transport & Async GatewayClient (R1, B2)
   │      [transport/{mod,stream,events,convert}.rs, discovery.rs, turn/state.rs]
   ▼
Slice 11: Narrow Legacy Q4 Safety Fixes & Stack B Metadata Carry-Through
   │      [turn/stream/{gateway,sse,http}.rs, turn/tool/batch.rs, subagent/runner.rs,
   │       turn/usage_billing.rs]
   ▼
Slice 12: Complete Contract Fixtures, False-Positive Replacement, Docs & Final QA
          [gateway/tests/fixtures/*, adapters.rs, streaming.rs, client/*, docs/known-gaps.md]
```

*(Compile ordering locked — **B-3**: `DecodeError` lives unconditionally in `gateway/limits.rs` [Slice 2]. `gateway/decoder.rs` skeleton lives unconditionally in Slice 3 with stub variants returning `Err(DecodeError::Protocol(...))`, and `compile_checked(..., aliases)` delegates to existing `compile_request` until Slices 4–7 update each adapter. Thus Slices 4–7 truly compile independently and in parallel.)*

---

## Slice 1 — Canonical IR, Metadata Ownership, Replay Provenance & Strict Serde

- **Findings:** `C-01`, `C-02`, `C-04` (IR), `C-12` (IR), `I-08`, `F-03`, `F-05`, `H2`, `H8`, **Q2**, **Q5**, **Q8**, **R2**, **R4**, **Safeguards #1, #6**.
- **Dependencies:** None (root slice). **Atomic** across `openagent-protocol` + struct-literal updates in `openagent-runtime`.
- **Files:**
  - Modify: `crates/openagent-protocol/src/messages/blocks.rs`
  - Modify: `crates/openagent-protocol/src/messages/opaque.rs`
  - Modify: `crates/openagent-protocol/src/messages/conversation.rs`
  - Modify: `crates/openagent-protocol/src/messages/compatibility.rs`
  - Modify: `crates/openagent-protocol/src/messages/tests/{mod,round_trip,validation}.rs` (incl. `validation.rs:160` `TextBlock` literal and `round_trip.rs:148,182,217` `prepare_conversation_for_provider` callers — **B-1, B-2**)
  - Update struct literals: `crates/openagent-runtime/src/gateway/transport/convert.rs:81,115`, `crates/openagent-runtime/src/gateway/tests/mod.rs:61,74`
- **Existing symbols → Proposed changes:**
  - `TextBlock` (`blocks.rs:12-26`): add `#[serde(default, skip_serializing_if = "Option::is_none")] pub thought_signature: Option<String>` (`thoughtSignature`); `validate()` helper.
  - `ToolCallBlock` (`blocks.rs:138-156`): add `thought_signature: Option<String>` (`thoughtSignature`), `raw_arguments: Option<String>` (`rawArguments`), `item_id: Option<String>` (`itemId`); enforce `raw_arguments.is_none() => arguments.is_object()` and `raw_arguments.is_some() => arguments.is_null()` (**H2**).
  - `ToolResultBlock` (`blocks.rs:173-192`): keep `content: String` (**R4**); add `tool_name: Option<String>` (`toolName`).
  - `BlockValidationError`: add `MetadataConflict { field: &'static str, detail: String }`, `InvalidToolCallArgumentsState`.
  - Custom `Deserialize` helper (`reject_duplicate_promoted_keys`) rejecting raw duplicate JSON keys for promoted fields (`thoughtSignature`, `toolName`, `rawArguments`, `itemId`, `cache_control`) — **H8**; `validate()` also rejects promoted/alias keys inside `extra`.
  - `OpaqueBlock` (`opaque.rs:150-190`): add optional `connection_id: Option<String>` and `model_id: Option<String>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`) for **Safeguard #6** provenance; fix `(GeminiGenerateContent, "thought_signature")` to require camelCase `"thoughtSignature"`; fix `(GeminiGenerateContent, "thought")` to require `thought == Value::Bool(true)` (allowing missing/empty `text` when non-empty `thoughtSignature` is present — **M5**).
  - `ProviderCompatibility::is_block_compatible` & `prepare_conversation_for_provider` (`compatibility.rs:93-104, 170-202`) & `OpaqueBlock::is_compatible_with` (`opaque.rs:127-134`): accept optional `TargetProvenance { provider_id, api_kind, connection_id: Option<&str>, model_id: Option<&str> }` via `*_with_provenance` helpers (keeping existing `(provider_id, api_kind)` signatures delegating with `None` — **B-1**, keeping `apps/desktop/src/app/turn.rs:241` untouched!). Check `connection_id` and `model_id` whenever present on the `OpaqueBlock` (missing on legacy blocks → preserve historical `(provider_id, api_kind)` behavior so existing user data stays readable — **Safeguard #6**!).
  - `prepare_conversation_for_provider` (`compatibility.rs:197-202`): prune `CanonicalMessage` entries whose `blocks` become empty after foreign opaque omission (**F-05**).
  - `validate_replay` (`conversation.rs:163-194`): check `ToolResultBlock.tool_name` matches prior `ToolCallBlock.name` (**Q8**, `ReplayValidationError::ToolNameMismatch`), reject duplicate `ToolResult` for the same `tool_call_id` (**F-03**), optional strict final-turn flag for orphaned `ToolCall`s.
- [ ] **Step 1 (Behavioral RED tests):** Add failing tests in `messages/tests/validation.rs` and `round_trip.rs`:
  1. `gemini_thought_signature_camelcase_validates`: `OpaqueBlock { GeminiGenerateContent, "thought_signature", json!({"thoughtSignature":"sig1"}) }.validate()` — fails today with `MissingField("thought_signature")`.
  2. `gemini_thought_bool_validates`: `json!({"thought": true, "thoughtSignature": "sig1"})` — fails today with `InvalidFieldType("thought")`.
  3. `compatibility_prunes_empty_message_after_omission`: message with only foreign opaque block produces `prepared.messages.is_empty()` — fails today (`len() == 1`, empty `blocks`).
  4. `duplicate_promoted_json_key_and_alias_conflict_rejected`: `{"text":"hi","thoughtSignature":"A","thoughtSignature":"B"}` and `{"text":"hi","thoughtSignature":"A","thought_signature":"B"}` rejected.
  5. `tool_call_raw_arguments_requires_null_arguments` & `tool_result_tool_name_mismatch_rejected` & `duplicate_tool_result_rejected`.
  6. `opaque_provenance_blocks_different_model_or_connection`: same `api_kind` with different `model_id` or `connection_id` is omitted!
- [ ] **Step 2:** Run `cargo test -j 1 -p openagent-protocol messages -- --test-threads=1`; verify behavioral failures on existing tests 1–3 (and new contract assertions 4–6).
- [ ] **Step 3 (Minimal GREEN):** Implement changes in `blocks.rs`, `opaque.rs`, `conversation.rs`, `compatibility.rs`, and update struct literals.
- [ ] **Step 4:** Verify `cargo test -j 1 -p openagent-protocol -- --test-threads=1; cargo check -j 1 -p openagent-runtime --tests; cargo clippy -j 1 -p openagent-protocol --all-targets -- -D warnings`.
- [ ] **Step 5:** Independent spec-compliance + code-quality/serde-compatibility review.
- **Completion criteria:** All historical JSON fixtures deserialize cleanly with `None`; camelCase `thoughtSignature`/`toolName`/`rawArguments`/`itemId` round-trip; raw duplicate keys and alias conflicts fail loudly; empty opaque-only messages pruned.

---

## Slice 2 — Shared Event Contracts, `DecodeError`, Capabilities, `DecoderLimits` & URL Normalizer

- **Findings:** `C-09` (enum), `I-03`, `I-04`, `I-05`, `I-09` (types), `I-14` (types), `M-03` (helper), `M-04`, `M-07` (default), `M-09`, `F-04`, `B3`, `B4`, `H1`, `H3`, **Q5**, **R3**, **Safeguards #2, #4, #7**.
- **Dependencies:** Slice 1. **Atomic** across `NormalizedStreamEvent` & `GatewayError::Inline` callers!
- **Files:**
  - Create: `crates/openagent-runtime/src/gateway/limits.rs` (`DecoderLimits` **and** `DecodeError` unconditionally — **B-3**, **zero `gateway::client` imports!**)
  - Create: `crates/openagent-runtime/src/gateway/url.rs` (distinct `normalize_openai_base` [appends `/v1` for `openrouter.ai`/OpenAI-compat; `config/agent/http.rs::normalize_api_base` and `crates/openagent-runtime/src/lib.rs:31` delegate to it] and `normalize_provider_root` [strips `/v1`, `/v1alpha`, `/v1beta`, `/v1beta/openai`, `/anthropic`, `/responses`, query/fragment, case-insensitive] — **M-3**)
  - Modify: `crates/openagent-protocol/src/models/provider.rs` (add **6** `#[serde(default)]` flags — **L-1**: `uses_max_completion_tokens`, `uses_developer_role`, `supports_reasoning_content_replay`, `supports_parameters_json_schema`, `structured_outputs`, `adaptive_thinking`; update `conservative_for` for `gpt-5`, `gemini-3`, `claude-4-*` marked with honest heuristic doc-comment; change `AnthropicMessages` `prompt_caching` to conservative opt-in / explicit Anthropic host check — **M4**)
  - Modify: `crates/openagent-runtime/src/gateway/mod.rs` (`FinishReason::{Refusal, Incomplete, PauseTurn}`, `ToolChoice`, `ResponseFormat`, `ToolCallArguments`, `ReasoningMode`, `CompileOptions` + `reasoning_mode` + `stateless_responses` + `anthropic_beta` + `connection_id: Option<String>` [**B-1**] + `max_output_tokens: Option<u64>` [**H-5**], `CompileError`, `NormalizedStreamEvent` with `TextSignature { block_index, signature }` [Safeguard #1!], `RefusalDelta`, `StreamDone`, `InlineError`, `ExtensionEvent`)
  - Modify: `crates/openagent-runtime/src/gateway/client/error.rs` (`GatewayError::Inline { message, code, kind, retryable_hint }` with constructor default `retryable_hint = false` [**B-2**], `From<DecodeError> for GatewayError`, update `is_retryable_with_output` to honor `retryable_hint` — **H3**)
  - Modify: `crates/openagent-runtime/src/gateway/client/limits.rs` (embed `pub(crate) decoder: DecoderLimits` in `GatewayLimits`, validate in `GatewayLimits::validate()`; verify all remaining `GatewayLimits` test literals in `lifecycle.rs`/`cancel.rs`/`coverage.rs`/`stream.rs`/`ops.rs` use `..GatewayLimits::default()`)
  - Modify: `crates/openagent-runtime/src/gateway/client/admission.rs` (fix `estimate_json_value_bytes` array double-count at `:474-501` — **B3**; update `estimate_event_bytes` exhaustive match at `:506-539`)
  - Modify: `crates/openagent-runtime/src/gateway/client/runner.rs:245-248, 614-618`, `gateway/transport/events.rs:118-143`, `gateway/tests/client/facade/{bounds.rs:196, coverage.rs:600,616, ops_security.rs:145,156,461, stream.rs:593,603,628,631}`, `gateway/tests/client/mod.rs:114` (**B-2**!), 4 adapters' error-event emission (`anthropic.rs:314`, `gemini.rs:169`, `openai_chat.rs:185`, `openai_responses.rs:293`)
  - Modify: `crates/openagent-runtime/src/gateway/discovery.rs:17-29, 86-98, 216-225` (use `gateway/url.rs`, derive `parallel_tool_calls` & `stream_usage` from `supported_parameters`)
- **Shared `DecodeError` (defined unconditionally in `gateway/limits.rs` — Safeguard #7, B-3):**
  ```rust
  pub(crate) enum DecodeError {
      Protocol(String),
      Stream(String),
      Inline { message: String, code: Option<String>, kind: Option<String>, retryable_hint: bool },
      LimitExceeded { limit: &'static str, max: usize },
  }
  ```
- **Exact `TextSignature { block_index, signature }` 1:1 numbering contract (B-3, Safeguard #1):**
  `StreamDecoder` tracks a monotonic `emitted_block_index: Option<usize>` that starts `None`, becomes `Some(0)` on the first content block emitted (`Text`, `Reasoning`, `Refusal`, `ToolCall`, `Opaque`), and increments by `1` whenever the block kind changes or a distinct block starts (e.g., Gemini `parts[i]`). `EventAccumulator` maintains the identical index rule on `self.blocks` (coalescing adjacent same-kind `TextDelta`s into the current `OutputBlock::Text` at that index). On `TextSignature { block_index, signature }`, `EventAccumulator` asserts `block_index == expected` and `matches!(self.blocks.get(block_index), Some(OutputBlock::Text { .. }))`, returning `DecodeError::Protocol` on any mismatch.
- [ ] **Step 1 (Behavioral RED tests):**
  1. `estimate_json_value_bytes_does_not_double_count_array`: assert `[0,0,...,0]` (1,000 numbers) does not charge `64 * 1000` bytes (fails today: `admission.rs:487-490` double-counts!).
  2. `gateway_error_inline_non_retryable_hint_respected`: existing `GatewayError::Inline` always returns `retryable = true` pre-delta (`client/error.rs:236-248`).
  3. `conservative_for_gpt5_and_gemini3_detects_reasoning`: fails today (`provider.rs:68-89` misses `gpt-5` and `gemini-3`).
  4. `url_normalize_strips_query_fragment_and_handles_v1beta_case_insensitive`: fails today on `?key=leaked` / `/V1BETA` / `/anthropic`.
  5. `discovery_supported_parameters_derives_parallel_tool_calls_and_stream_usage`: fails today (`discovery.rs:216-225`).
- [ ] **Step 2:** Run targeted tests; confirm behavioral failures.
- [ ] **Step 3 (Minimal GREEN):** Implement all Slice 2 files atomically; confirm `gateway/{limits,url}.rs` contain zero `crate::gateway::client` imports.
- [ ] **Step 4:** Run `cargo test -j 1 -p openagent-protocol -p openagent-runtime gateway::tests::client::admission gateway::discovery config::agent::tests -- --test-threads=1; cargo clippy -j 1 --workspace --all-targets -- -D warnings`.
- [ ] **Step 5:** Independent review (verify zero `gateway::client` imports in shared modules, `#[allow(dead_code)]` preserved, `DecoderLimits` distinguishes wire vs decoded payload vs heap estimates).
- **Completion criteria:** Workspace compiles cleanly; array double-count fixed; `GatewayError::Inline` honors `retryable_hint`; `DecoderLimits` includes `max_total_decoded_bytes`, `max_tool_call_slots`, `max_tool_args_bytes_per_call`, `max_tool_args_bytes_total`, `max_reasoning_buffer_bytes`, `max_metadata_bytes`, `max_opaque_blocks`, `max_content_blocks`, `max_extension_events`, and `max_temp_json_bytes`.

---

## Slice 3 — Tool Argument Validation, Execution Eligibility, Schema Translator, Alias Map & `StreamDecoder` Skeleton

- **Findings:** `C-12`, `I-10` (schema), `I-12`, `M-05`, `H7`, **Q5**, **Q6**, **Safeguards #2, #3, #4, #7**.
- **Dependencies:** Slice 2.
- **Files:**
  - Create: `crates/openagent-runtime/src/gateway/alias.rs` (`ToolAliasMap` using existing `sha2`)
  - Create: `crates/openagent-runtime/src/gateway/schema.rs` (`extract_function_tool` rejecting `parameters: null`, strict OpenAPI translator for Gemini **Q6** returning `CompileError::UnsupportedSchema`)
  - Create: `crates/openagent-runtime/src/gateway/decoder.rs` (**locked unconditionally in Slice 3 — B-3!** Closed 4-variant `StreamDecoder` enum skeleton with stub variants returning `Err(DecodeError::Protocol(...))`, `DecoderAccounting`, `ToolExecutionEligibility`, `ToolBlockReason`, shared event-kind resolver for **M-03**, `parse_tool_args_strict`, per-frame event vector cap — **H-3**)
  - Modify: `crates/openagent-runtime/src/gateway/mod.rs` (`pub(crate) mod alias; pub(crate) mod schema; pub(crate) mod decoder;`, add `aliases: Option<&ToolAliasMap>` to `compile_checked` — **delegating to existing `compile_request` shims until Slices 4–7 update each adapter! — B-3**)
  - Modify: `crates/openagent-runtime/src/tool/tools/registry.rs:152-160, 212-222` (pass **raw `(server_key, tool.name)`** with unambiguous length-prefixed encoding `format!("{}:{server}:{name}", server.len())` into `ToolAliasMap` *before* ASCII prefix sanitization so Unicode tools never collapse before SHA-256! — **H-4**)
  - Modify: `crates/openagent-runtime/src/session/freehand/subagent/request.rs:5-16` (dedicated read-only `bash` description)
- **Key Safeguard #3 rules (`ToolAliasMap`):**
  - Core built-ins (`bash`, `update_plan`, `spawn_subagent`, `load_skill`) reserved verbatim; any colliding MCP name is aliased away from reserved names.
  - Content-addressed alias: `<sanitized_ascii_prefix>_<sha256_hex_slice>` (`<= 64` chars, Gemini leading-letter `^[a-zA-Z_][a-zA-Z0-9_-]{0,63}$`).
  - **Actual hash collision detection:** if `reverse.contains_key(&alias)` with a different original name, extend hash slice (8 → 12 → 16 → ...) deterministically over **sorted** `(options.tools ∪ historical_names)` — identical across turns and disconnected MCP servers. When `aliases` passed to `compile_checked` is `None`, `compile_checked` builds/augments it deterministically from sorted `options.tools ∪ historical ToolCall.name / ToolResult.tool_name` (**H-4**).
  - Unknown or ambiguous alias on decode/lookup returns explicit error — **never** dispatches silently.
  - Handle Unicode tool names cleanly (ASCII-safe folding + full UTF-8 bytes hashed via SHA-256).
- [ ] **Step 1 (Behavioral RED tests):**
  1. `mcp_long_tool_name_exceeds_64_chars` (existing `registry.rs:152-160` produces `> 64`-char name!).
  2. `extract_function_tool_rejects_null_parameters` (existing `gateway/mod.rs:297-300` returns `Value::Null`!).
  3. `read_only_subagent_bash_desc_does_not_claim_os_user_perms` (existing `subagent/request.rs:5-16` returns host description!).
  4. `alias_map_resolves_forced_hash_collision_unicode_core_collision_and_duplicates`.
  5. `alias_map_rejects_unknown_or_ambiguous_alias`.
  6. `schema_translator_rejects_lossy_oneof_pattern_properties_without_weakening`.
  7. `parse_tool_args_strict_distinguishes_zero_arg_from_malformed_and_non_object`.
- [ ] **Step 2:** Run targeted tests; confirm existing defects 1–3 fail behaviorally.
- [ ] **Step 3 (Minimal GREEN):** Implement `alias.rs`, `schema.rs`, `decoder.rs` skeleton, update `registry.rs` & `subagent/request.rs`.
- [ ] **Step 4:** Verify `cargo test -j 1 -p openagent-runtime gateway::alias gateway::schema tool::tools::tests -- --test-threads=1; cargo clippy -j 1 -p openagent-runtime --all-targets -- -D warnings`.
- [ ] **Step 5:** Independent review verifying Safeguards #2, #3, #4, #7.
- **Completion criteria:** All alias/schema/arg-validation tests green; zero new deps; zero `gateway::client` imports.

---

## Slice 4 — OpenAI Chat Completions Adapter (`ChatStreamDecoder` + `decode_completion_json` + `compile_checked`)

*(Slices 4, 5, 6, and 7 touch disjoint adapter files and are parallel-safe after Slice 3.)*

- **Findings:** `C-09`, `C-12`, `I-01`, `I-03`, `I-05`, `I-06`, `I-09`, `I-11`, `I-14`, `M-01`, `M-02`, `M-08`, `M-09`, `M-15`, `E-02`, `H5`.
- **Files:**
  - Modify: `crates/openagent-runtime/src/gateway/openai_chat.rs`
  - Test: `crates/openagent-runtime/src/gateway/tests/openai_chat_contract.rs` (new, wired in `gateway/tests/mod.rs`)
- **Exact behavioral contract:**
  - Implement `ChatStreamDecoder`: choice `index == 0` filter (**M-02**); `!err.is_null()` guard (**M-01**); missing `tc.index` positional fallback never overwriting a slot with a different non-empty `id`; exact 6-step deterministic `name` merge rule (**H5**); duplicate `id` → `DecodeError::Protocol`; `refusal` → `RefusalDelta`; `reasoning_details` → scoped `OpaqueBlockComplete`; `[DONE]` → `StreamDone` (never overwrites `Finish`); `[DONE]` without `finish_reason` → **always** emit `Finish(Incomplete)` (**H5**); `finish_reason == "stop"` promotes to `ToolCalls` if tool slots exist or `Refusal` if refusal-only; clean EOF without `[DONE]`/`finish_reason` → `DecodeError::Stream`.
  - Implement `decode_completion_json`: strictly reads `choices[0].message` (no `delta.unwrap_or(choice)` — **I-01**); checks non-null `error` first; handles `content`, `reasoning_content`/`reasoning`/`reasoning_details`, `refusal`, `tool_calls`, legacy `function_call`, `usage`, `id`, `finish_reason`.
  - Update `compile_checked`: `uses_max_completion_tokens` (**I-03**), `uses_developer_role` derived from `target.base_url` host == `api.openai.com` + o-series/`gpt-5` (**M1**), `reasoning_mode` decoupled from `stream_reasoning` (**R3**), capability-gated `reasoning_content` replay & provider-scoped `reasoning_details` replay (**I-06**), omit empty assistant turns (**E-02**), forward `image_url.detail` (**M-08**), `extract_function_tool` (**M-05**), `tool_choice` & `response_format` (**I-09**), reject `raw_arguments.is_some()` (**H2**), use `ToolAliasMap` (**H7**), use `gateway/url.rs` (**M-04**).
- [ ] **Step 1 (Behavioral RED):** Test existing `openai_chat::decode_sse_json` directly on: (1) `"error": null` (emits `Error("null")` today!), (2) `choices[0].message` non-streaming body (returns empty today!), (3) `choices` with 2 entries (interleaves both today!), (4) `[DONE]` after `finish_reason: "length"` (overwrites to `Stop` today!), (5) assistant turn with only dropped reasoning (emits `content: ""` today!), (6) missing `index` with 2 distinct `id`s, (7) progressive/repeated/fragmented `name`, (8) `delta.refusal`, (9) `max_completion_tokens` for `o3-mini`/`gpt-5`.
- [ ] **Step 2:** Run RED tests and confirm exact failures against current `openai_chat.rs`.
- [ ] **Step 3 (Minimal GREEN):** Implement `ChatStreamDecoder`, `decode_completion_json`, and `compile_checked` updates.
- [ ] **Step 4:** Run `cargo test -j 1 -p openagent-runtime gateway::tests::openai_chat_contract -- --test-threads=1; cargo clippy -j 1 -p openagent-runtime --all-targets -- -D warnings`.
- [ ] **Step 5:** Independent spec + protocol/security review.
- **Completion criteria:** Every OpenAI Chat finding and **H5** edge case passes deterministically; zero `unwrap_or(choice)` fallback remains.

---

## Slice 5 — OpenAI Responses Adapter (`ResponsesStreamDecoder` + `decode_completion_json` + `compile_checked`)

- **Findings:** `C-10`, `C-11`, `C-12`, `I-02`, `I-09`, `I-14`, `M-03`, `M-15`, `H4`, **Q1**, **R3**, **Safeguards #1, #2, #6**.
- **Files:**
  - Modify: `crates/openagent-runtime/src/gateway/openai_responses.rs`
  - Test: `crates/openagent-runtime/src/gateway/tests/openai_responses_contract.rs` (new)
- **Exact behavioral contract (incorporating H4):**
  - `ResponsesStreamDecoder`: event kind `payload.type` over generic `event: message` (**M-03**); `created`/`in_progress` → `ContinuationUpdate`; `output_item.added` (`output_index` required); lazy slot creation on `.delta`/`.done` if proxy omitted `output_item.added`; `function_call_arguments.done` emits `ToolCallComplete` **only** when `call_id` & `name` are known (else defers to `output_item.done`); `output_item.done` idempotent; `reasoning` requires non-empty `item.id` (else `DecodeError::Protocol` — **Q5**); `response.incomplete` marks all open uncompleted `function_call` slots `InvalidRaw` and emits `Length`/`ContentFilter`/`Incomplete`; `response.completed` inspects `status`, promotes `ToolCalls`/`Refusal`, idempotent; `output_text.delta`/`.done` & `refusal.delta`/`.done` deduped per `(output_index, content_index)`; `reasoning_text.delta` & `reasoning_summary_text.delta`; `response.failed`/`error` → `InlineError`; clean EOF without terminal → `DecodeError::Stream`.
  - `decode_completion_json`: checks top-level non-null `error` and `status == "failed"` **without `type`** (**I-02**); decodes `output[]` (`message`, `reasoning`, `function_call` preserving `item_id` & `call_id`), `id`, `status`, `incomplete_details`, `usage`.
  - `compile_checked` (**Q1**): `store: false` when stateless; `include: ["reasoning.encrypted_content"]` when `capabilities.reasoning` (**R3**: independent of `stream_reasoning`); reject `continuation.is_some()` + full replay (`CompileError::ConflictingOptions`); `tool_choice`, `text.format`, `strict`; reject `raw_arguments.is_some()` (**H2**); flush text before `ToolResult` in `User` (**M-15**).
- [ ] **Step 1 (Behavioral RED):** Test existing `openai_responses::decode_sse_json` & `compile_request`: (1) `response.incomplete` returns `vec![]` today, (2) `response.completed` with `function_call` returns `Finish(Stop)` today, (3) `event: message` shadows `payload.type` today, (4) invalid `arguments` coerces to `{}` today, (5) `status: "failed"` w/o `type` returns `vec![]` today, (6) `compile_request` omits `store`/`include` and combines `previous_response_id` + full `input` today, (7) missing `output_item.added` before `.delta`/`.done`, (8) missing `reasoning.id` rejected.
- [ ] **Step 2–5:** Confirm RED → GREEN → `cargo test -j 1 -p openagent-runtime gateway::tests::openai_responses_contract -- --test-threads=1` + clippy → independent review.
- **Completion criteria:** All Responses lifecycle events, idempotency, stateless replay, and **H4** edge cases green.

---

## Slice 6 — Anthropic Messages Adapter (`AnthropicStreamDecoder` + `decode_completion_json` + `compile_checked`)

- **Findings:** `C-05`, `C-06`, `C-07`, `C-08`, `C-12`, `I-09`, `I-14`, `M-03`, `M-06`, `M-07`, `M-10`, `M-15`, `F-01`, `H6`, **D1**, **R3**, **Safeguard #2**.
- **Files:**
  - Modify: `crates/openagent-runtime/src/gateway/anthropic.rs`
  - Test: `crates/openagent-runtime/src/gateway/tests/anthropic_contract.rs` (new)
- **Exact behavioral contract (incorporating D1 & H6):**
  - `AnthropicStreamDecoder`: integer `index` **required** on every `content_block_{start,delta,stop}`; `thinking` start + `thinking_delta` (bounded) + `signature_delta` (bounded, **never** dropped when `stream_reasoning == false` — **R3**) → `content_block_stop` emits `OpaqueBlockComplete` when `!sig.trim().is_empty()`; if empty/missing signature (e.g., `max_tokens`-truncated thinking — **H6**), omit unsigned `OpaqueBlock` without failing a valid `Length` turn! `tool_use`: non-empty object `input` → `Some(Parsed(obj))`, non-object → `Some(InvalidRaw)` (never coerced — **H6**), `saw_delta = true` **only** when `!partial_json.is_empty()`; `content_block_stop` emits `ToolCallComplete` with `inline_input` or zero-arg `Parsed({})`; all 7 `stop_reason` values mapped (`refusal`, `pause_turn`, `model_context_window_exceeded`); `message_stop` → `StreamDone`; `error` sets `retryable_hint` for `overloaded_error`/`rate_limit_error`; unclosed `active_blocks` or missing `finish` at EOF → `DecodeError::Stream`.
  - `decode_completion_json`: validates `type == "message"`, decodes `content[]` in exact order (`thinking`, `redacted_thinking`, `text`, `tool_use`), `id`, `stop_reason`, `usage`.
  - `compile_checked` (**D1, H-5**): `MIN_OUTPUT_HEADROOM = 4_096` default; raise default `max_tokens` when `options.max_output_tokens == None` (capped by `options.max_output_tokens` / model limit when known — **H-5**); intentional `1_024`-token floor when explicit `max_output_tokens` is tight (`1_024 + min_budget <= max_out <= budget + MIN_OUTPUT_HEADROOM`); **never silently override explicit `ReasoningMode::Enabled`** — return `CompileError::ConflictingOptions` if unsatisfiable (checked/saturating math!); distinguish legacy `options.reasoning_effort` (soft hint) from explicit `options.reasoning_mode: Some(ReasoningMode::Enabled { .. })` (strict); for `adaptive_thinking == true` emit `thinking: { "type": "adaptive" }` + `output_config: { "effort": ... }` (marked model-specific/unverified live!) and suppress `temperature`/`top_p` (**H-5**); otherwise emit `thinking: { "type": "enabled", "budget_tokens": budget }`; clamp `temperature` to `0.0..=1.0` (**M-06**); reject forced `tool_choice` (`Required`/`Named`) when thinking enabled; coalesce same-role turns, enforce leading `user`, partition `tool_result` before `text`/`image` (**C-07**); skip empty text (**F-01**); omit `cache_control` on error (**M-07**); attach `anthropic-beta` (**M-10**); reject `raw_arguments.is_some()` (**H2**).
- [ ] **Step 1 (Behavioral RED):** Test existing `anthropic.rs`: (1) `thinking` + `signature_delta` + `content_block_stop` emits no `OpaqueBlockComplete` today, (2) default `Medium` + `None` emits `max_tokens: 4096, budget_tokens: 4095` (1 output token!) today, (3) 2 parallel `Tool` messages emit 2 separate `user` turns today, (4) mixed `User([Text, ToolResult])` emits `text` before `tool_result` today, (5) `tool_use` inline `input: {"a":1}` dropped today, (6) empty text emitted today, (7) `temperature: 1.8` not clamped today, (8) `stop_reason: "refusal"` maps to `Other` today, (9) **D1** unsatisfiable explicit `ReasoningMode::Enabled` + `max_output_tokens: 512` returns `CompileError::ConflictingOptions`, plus checked-overflow test with `budget_tokens = u64::MAX` / `max_output_tokens = u64::MAX` (**H-5**) and `adaptive_thinking` wire JSON test, (10) **H6** `max_tokens`-truncated thinking w/o sig + empty `partial_json` + non-object `inline_input`.
- [ ] **Step 2–5:** Confirm RED → GREEN → `cargo test -j 1 -p openagent-runtime gateway::tests::anthropic_contract -- --test-threads=1` + clippy → independent review.
- **Completion criteria:** All Anthropic thinking, headroom (**D1**), coalescing, ordering, tool-use, and **H6** edge cases green.

---

## Slice 7 — Gemini Native Adapter (`GeminiStreamDecoder` + `decode_completion_json` + `compile_checked`)

- **Findings:** `C-01`, `C-02`, `C-03`, `C-04`, `C-07`, `C-12`, `I-10`, `I-14`, `M-02`, `M-04`, `M-15`, `F-02`, `E-01`, `M2`, `M5`, **Q2**, **Q6**, **Q8**, **R3**, **Safeguards #1, #2, #6**.
- **Files:**
  - Modify: `crates/openagent-runtime/src/gateway/gemini.rs`
  - Test: `crates/openagent-runtime/src/gateway/tests/gemini_contract.rs` (new)
- **Exact behavioral contract (incorporating M2 & M5):**
  - `GeminiStreamDecoder`: `!err.is_null()` (**E-01**, `retryable_hint` for `UNAVAILABLE`/`RESOURCE_EXHAUSTED`); `promptFeedback.blockReason` → `Finish(ContentFilter)` + `InlineError`; inspect `candidates[0].finishReason` **before** emitting `ToolCallComplete` from the same chunk — if `MALFORMED_FUNCTION_CALL` / `UNEXPECTED_TOOL_CALL`, suppress those `ToolCallComplete` events and emit `InlineError { retryable_hint: false }` (**M5**); `thought: true` emits `ReasoningDelta` only when non-empty and `OpaqueBlockComplete("thought")` if `thoughtSignature` present (even when `text` absent/empty — **M5**); non-thought `text` emits `TextDelta` + `TextSignature { block_index, signature }` (**Q2, Safeguard #1 — NO sibling `OpaqueBlock`!**); `functionCall` uses `fc.id` or `format!("gemini-fc-{id_seed}-{index}-{name}")` (conversation-unique `id_seed` — **M2**), rejects dup `id`, validates `args` object (no `{}` coercion on non-object), emits `ToolCallComplete { thought_signature, .. }` (**NO sibling `OpaqueBlock`!**); full `finishReason` mapping (`STOP`→`ToolCalls` if `saw_fc`, safety variants→`ContentFilter`, `FINISH_REASON_UNSPECIFIED` ignored); clean EOF without `finishReason`/`promptFeedback` → `DecodeError::Stream`.
  - `decode_completion_json`: shares exact part/finish/promptFeedback/usage logic.
  - `compile_checked`: Q8 `functionResponse.name` (`tool_name` → map → `CompileError::UnresolvedToolName`, never `tool_call_id`!); coalesce consecutive `Tool`/`User` entries (**C-07**); single inline `thoughtSignature` replay (+ legacy sibling `OpaqueBlock` dedup fallback); Q6 `parametersJsonSchema` only when `supports_parameters_json_schema == true`, else strict `gateway/schema.rs` translator (`CompileError::UnsupportedSchema`); `thinkingConfig` gated on `reasoning_mode` + `capabilities.reasoning` (**R3**); `toolConfig` & `responseMimeType`/`responseSchema`; explicit omission/error for `ImageSource::Url` (**F-02**); reject `raw_arguments.is_some()` (**H2**).
- [ ] **Step 1 (Behavioral RED):** Test existing `gemini.rs`: (1) `functionResponse.name` sends `"call_abc"` instead of `"bash"` today, (2) 2 SSE chunks with `functionCall` both emit `index: 0, id: "gemini-fc-0-bash"` today, (3) `thoughtSignature` replay crashes `validate_replay` and duplicates parts today, (4) `"error": null` emits `Error("null")` today, (5) `promptFeedback.blockReason: "SAFETY"` returns `vec![]` today, (6) `MALFORMED_FUNCTION_CALL` same chunk as `functionCall` suppressed (**M5**), (7) `thought: true` w/ empty `text` + `thoughtSignature`, (8) raw `$schema`/`additionalProperties`/`oneOf` schema (Q6).
- [ ] **Step 2–5:** Confirm RED → GREEN → `cargo test -j 1 -p openagent-runtime gateway::tests::gemini_contract -- --test-threads=1` + clippy → independent review.
- **Completion criteria:** All Gemini replay, `functionResponse.name`, chunk-indexing, schema, `MALFORMED_FUNCTION_CALL`, and **Q2/Q6/Q8** tests green.

---

## Slice 8 — Shared `EventAccumulator`, Ordered `OutputBlock` & Non-Streaming `CompletionResult`

- **Findings:** `C-08` (finalization), `C-09`, `C-12`, `C-15`, `I-15`, `N-03`, `B3`, `B4`, `H1`, `H2`, **Q5**, **Q7**, **Safeguards #1, #2, #4, #7**.
- **Dependencies:** Slices 4–7. **Atomic** across `DecodedCompletion::Normalized(CompletionResult)`.
- **Files:**
  - Create: `crates/openagent-runtime/src/gateway/accumulate.rs` (`OutputBlock`, `CompletedToolCall`, `ToolExecutionEligibility`, `ToolBlockReason`, `EventAccumulator`, `into_stream_result()`, `into_completion_parts()`)
  - Modify: `crates/openagent-runtime/src/gateway/decoder.rs` (wire all 4 adapter decoders into `StreamDecoder` enum)
  - Modify: `crates/openagent-runtime/src/gateway/client/mod.rs:346-368` (`CompletionResult`, unified `DecodedCompletion::Normalized(CompletionResult)`, add `pub(crate) execution_eligibility: ToolExecutionEligibility` to `GatewayOutcome` — **H-1**!, `capabilities.streaming` check at `:277-309` returning `GatewayError::Protocol`)
  - Modify: `crates/openagent-runtime/src/gateway/client/runner.rs:212-282, 699-770` (remove `is_unsupported_non_streaming`; strict JSON parse rejecting invalid JSON / non-object / literal `"[DONE]"` with `GatewayError::Protocol`; run `ProviderAdapter::decode_completion_json`; fold via `EventAccumulator`; enforce `max_event_vec_len` per SSE frame before channel send — **H-3**!)
  - Modify: `crates/openagent-runtime/src/gateway/tests/client/facade/ops.rs:268, 283-285, 296, 309-311` (`complete_gw.outcome.{finish_reason, usage, response_id}` — **B-2**!) & `ops_security.rs:477-540`
- **Streaming consumer contract (H-1, Safeguard #2):** `GatewayClient::stream()` emits `ToolCallDelta`/`ToolCallComplete` incrementally before terminal events arrive. Streaming callers **MUST** buffer tool calls and check `outcome.execution_eligibility == ToolExecutionEligibility::Eligible` after `stream()` returns `Ok(outcome)` before dispatching any tool!
- **Peak memory note for `complete()` (H-3, Safeguard #4):** `complete()` bounds each stage explicitly — `max_complete_body_bytes` (8 MiB raw body) + transient `serde_json::Value` DOM (~8–24 MiB) + `max_total_decoded_bytes` (8 MiB decoded `CompletionResult`). (update `DecodedCompletion` match arm)
- **Key Safeguard #1, #2, #4 rules:**
  - **Ordered `OutputBlock` list:** `EventAccumulator` maintains `blocks: Vec<OutputBlock>` in exact arrival order; `TextSignature { block_index, signature }` binds directly to its exact `OutputBlock::Text` (never a detached `Vec<String>`!). If `block_index` is invalid/out-of-bounds or targets a non-`Text` block → `DecodeError::Protocol`.
  - **Tool execution eligibility (Safeguard #2):** Computed once at `finalize()` over the final terminal state: `Eligible` **only** when `finish_reason == FinishReason::ToolCalls` (or `Stop` with valid parsed tool calls and no blocking condition), **not** cancelled, **not** premature EOF, **no** inline error, **no** `MalformedFunctionCall`, **no** `ContentFilter`/`Refusal`/`Length`/`Incomplete`, and **every** tool call has `ToolCallArguments::Parsed(_)`. If a later terminal event invalidates an earlier `ToolCallComplete`, `execution_eligibility` becomes `Blocked(reason)` and callers MUST refuse dispatch!
  - **Exact bounded memory accounting (Safeguard #4, B3, H1):** Separate `decoded_payload_bytes` (wire/string bytes checked against `max_total_decoded_bytes = 8 MiB`) from `heap_estimate_bytes` (channel `ByteBudget`). Charge `Usage.raw_json` deep-merge and `TextSignature` against `max_metadata_bytes`. Use exact **delta-accounting** (`new_bytes - old_bytes`) when `ToolCallComplete` replaces a `ToolCallDelta` slot. Count/cap `ExtensionEvent` via `max_extension_events`. Guard temporary JSON parsing depth/size via `max_complete_body_bytes` / `max_sse_frame_bytes` before calling `serde_json::from_str`.
- [ ] **Step 1 (Behavioral RED):**
  1. `complete_returns_unrecognized_for_real_non_streaming_payloads` (fails today: `runner.rs:255-282` returns `Unrecognized` for all 4 real provider bodies!).
  2. `complete_literal_done_returns_protocol_error` (fails today: returns `Normalized(Stop)`!).
  3. `complete_invalid_json_returns_protocol_error` (fails today: returns `Unrecognized`!).
  4. `earlier_tool_call_complete_blocked_by_later_length_or_error`.
  5. `text_signature_binds_to_exact_output_block_index`.
  6. `decoder_limits_reject_excess_usage_raw_json_extension_events_and_delta_replace`.
  7. `legitimate_500kib_json_array_passes_max_total_decoded_bytes` (**B3**!).
- [ ] **Step 2–5:** Confirm RED → GREEN → `cargo test -j 1 -p openagent-runtime gateway::accumulate gateway::tests::client::facade -- --test-threads=1` + clippy → independent review (verify `stream()` still returns `GatewayOutcome` with zero unbounded accumulation!).
- **Completion criteria:** Full streaming/non-streaming parity; all 4 `complete()` payloads normalize cleanly; unknown JSON returns `Unrecognized`; bad JSON/`"[DONE]"` returns `Protocol`; **Safeguards #1, #2, #4** proven.

---

## Slice 9 — Usage Normalization & Existing Caller Compatibility (Q3, Zero Double-Subtraction)

- **Findings:** `C-16` (Ph3 portion: items 1, 3, 4, 6), `B1`, **Q3**, **Safeguard #5**.
- **Dependencies:** Slice 8. **Atomic** across `NormalizedUsage` `u64` → `Option<u64>` migration!
- **Files:**
  - Modify: `crates/openagent-runtime/src/gateway/mod.rs:87-130` (`NormalizedUsage` fields → `Option<u64>`, `context_input_tokens()`, `total_tokens()`, `has_any_tokens()`, `merge_from_bounded(&mut self, other: &Self, max_metadata_bytes: usize) -> Result<(), DecodeError>` returning `LimitExceeded` when merged `raw_json` exceeds budget — **H-3**!)
  - Modify: usage parsers in `openai_chat.rs:243-270`, `openai_responses.rs:301-322`, `anthropic.rs:322-343`, `gemini.rs:232-256` (mutually exclusive buckets, `saturating_sub`/`saturating_add`, unknown `None` vs explicit `Some(0)`)
  - Modify: `crates/openagent-runtime/src/gateway/client/runner.rs:702` (`fold_event` calls `merge_from_bounded` — **H-3**!)
  - Modify: `crates/openagent-runtime/src/gateway/transport/convert.rs:141-171` (`compute_cost_micros` reads `context_input_tokens()` and `output_tokens.unwrap_or(0)` — **no pricing redesign!**)
  - Modify: `crates/openagent-runtime/src/session/freehand/usage.rs:11-55` (add `cache_write: Option<u64>`, `reasoning: Option<u64>` to `UsageInfo`; keep `compute_cost_usd` inclusive on `UsageInfo.prompt` so **zero** double-subtraction occurs!)
  - Modify: `crates/openagent-runtime/src/session/freehand/turn/stream/gateway.rs:147-156` (gate on `res.usage.has_any_tokens()`, pass `prompt: res.usage.context_input_tokens()`)
  - Modify: `crates/openagent-runtime/src/session/freehand/turn/usage_billing.rs:27-35, 59-60` (update `NormalizedUsage` literal to `Option<u64>`, keep `last_context_tokens = usage.prompt` now inclusive of Anthropic cache!)
  - Update tests: `gateway/tests/streaming.rs:94-95`, `gateway/tests/client/facade/stream.rs:68-69, 471-472`, `gateway/tests/client/facade/bounds.rs:176-183`, `gateway/tests/adapters.rs:107, 169` (**B-2**!)
- **Strict Q3 boundary check:** Zero edits to `crates/openagent-runtime/src/storage/billing/*` or `storage/db/migrations.rs`!
- [ ] **Step 1 (Behavioral RED):**
  1. `openai_chat_cached_tokens_not_double_billed` (raw `prompt: 1000, cached: 400, completion: 300, reasoning: 180` → `input: Some(600), cached: Some(400), output: Some(300), context: 1000`).
  2. `anthropic_merge_preserves_message_start_raw_json_and_cache_context` (fails today: `merge_from` wipes `raw_json` and `context_tokens` excludes cache!).
  3. `anthropic_100_percent_cache_hit_not_dropped` (`input: 0, cache_read: 2000, output: 0` → `has_any_tokens() == true`; fails today!).
  4. `gemini_thoughts_added_to_billable_output_without_double_count` (`prompt: 500, cached: 100, candidates: 80, thoughts: 120` → `input: Some(400), output: Some(200), reasoning: Some(120)`).
  5. `unknown_usage_stays_none_vs_explicit_zero_some_zero`.
  6. `overflow_and_underflow_saturating_usage_math` (`cached > prompt` → `input: Some(0)`, `u64::MAX` saturates safely).
- [ ] **Step 2–5:** Confirm RED → GREEN → `cargo test -j 1 -p openagent-runtime gateway::tests::streaming session::freehand::tests -- --test-threads=1` + clippy → independent review confirming zero `storage/billing/*` or `migrations.rs` edits!
- **Completion criteria:** All 4 provider buckets, merge, unknown/zero/partial, and inclusive caller compatibility verified with zero double-subtraction.

---

## Slice 10 — Shared `StreamDecoder` Integration into Blocking Transport & `GatewayClient` (R1, B2)

- **Findings:** `C-03` (seed), `C-04` (Stack B), `C-13`, `I-15`, `I-17a` (read), `M-11`, `F-04`, `E-03`, `B2`, **R1**, **R4**, **D2**, **Safeguards #1, #2, #4, #7**.
- **Dependencies:** Slice 9.
- **Files:**
  - Modify: `crates/openagent-runtime/src/gateway/transport/mod.rs:90-117` (add `blocks: Vec<OutputBlock>`, `execution_eligibility: ToolExecutionEligibility` to `GatewayStreamResult` — **B2** & **Safeguard #1/#2**)
  - Modify: `crates/openagent-runtime/src/gateway/transport/events.rs` (delegate accumulation to `EventAccumulator`; remove ad-hoc `tc_acc`)
  - Modify: `crates/openagent-runtime/src/gateway/transport/stream.rs:78-295` (fresh `StreamDecoder::new(target, DecoderLimits::default(), unique_id_seed)` + `EventAccumulator` per attempt; call `finish_stream()` on EOF; move buffers out via `into_stream_result()`; honor `retryable_hint` pre-delta for `InlineError` — **F-04**)
  - Modify: `crates/openagent-runtime/src/gateway/mod.rs:275-276` (update legacy `ProviderAdapter::decode_sse_frame` `"[DONE]"` branch to emit `StreamDone` instead of `Finish(FinishReason::Stop)` — **L-3**!)
  - Modify: `crates/openagent-runtime/src/gateway/transport/convert.rs:18-134` (add `openai_messages_to_canonical_with_diagnostics(&[Value]) -> ConversionResult`, keeping public `openai_messages_to_canonical(&[Value]) -> Vec<CanonicalMessage>` wrapper intact — **M-2**!; lossless `image_url`/`image`/`input_image` conversion + `detail`, `reasoning_content`/`reasoning` → `Reasoning`, `reasoning_details` → scoped `OpaqueBlock`, `rawArguments` preserved verbatim, **D2** replace base64 image payloads inside multimodal tool results with bounded placeholder `"[omitted multimodal image payload]"` + `ConversionDiagnostic::UnsupportedMultimodalToolResult` while keeping non-image structured JSON lossless up to `MAX_TOOL_RESULT_SERIALIZED_BYTES`, skip empty user text **E-03**, read optional `canonical_blocks`/`output_blocks` when present)
  - Modify: `crates/openagent-runtime/src/gateway/discovery.rs:115-156` (bounded Gemini `nextPageToken` pagination, `MAX_DISCOVERY_PAGES = 20` — **M-11**)
  - Modify: `crates/openagent-runtime/src/gateway/client/runner.rs` (wire `StreamDecoder` into `run_stream` alongside `BoundedSse` + `Utf8Carryover`, enforce `finish_stream()` on EOF, zero unbounded accumulation)
  - Modify: `crates/openagent-runtime/src/session/freehand/turn/state.rs:56-68` (carry `output_blocks` & `execution_eligibility` on `StreamAccum` — **B2**)
- [ ] **Step 1 (Behavioral RED):**
  1. `convert_drops_user_images_and_reasoning_today` (reproduces **C-13** directly!).
  2. `convert_coerces_malformed_tool_args_to_empty_object_today` (reproduces `convert.rs:73-74` — **M-1**!).
  3. `convert_emits_empty_user_text_today` (**E-03**!).
  4. `convert_multimodal_tool_result_emits_diagnostic_and_redacts_base64` (**D2, M-2**!).
  4. `blocking_transport_eof_without_terminal_returns_err` (**I-15**!).
  5. `blocking_transport_preserves_anthropic_signed_thinking_and_gemini_single_part` (**R1, B2**!).
  6. `blocking_transport_inline_error_honors_retryable_hint_pre_delta_only` (**F-04**!).
  7. `gemini_discovery_follows_next_page_token_bounded` (**M-11**!).
- [ ] **Step 2–5:** Confirm RED → GREEN → `cargo test -j 1 -p openagent-runtime gateway:: -- --test-threads=1` + clippy → independent review (confirm **zero** imports of `gateway::client` in `transport/` and zero migration of `turn/mod.rs`!).
- **Completion criteria:** Both blocking `transport/stream.rs` and async `GatewayClient::stream` share the identical stateful `StreamDecoder`; **D2** bounded serialization verified; `B2` carries ordered `OutputBlock`s cleanly; legacy transport limits (`BufReader::read_line`, unbounded `SseDecoder`, per-call client, thread-per-stream) remain documented for Phase 4.

---

## Slice 11 — Narrow Legacy Safety Fixes & Metadata Carry-Through (Q1, Q4, Q5, R3, B2)

- **Findings:** `C-11` (`continuation.json`), `C-12` (MCP/subagent `{}` exec), `C-14`, `I-05` (`http.rs`), `I-07`, `I-11` (`sse.rs`), `M3`, `N-01`, `B2`, **Q1**, **Q4**, **Q5**, **R3**, **Safeguards #1, #2**.
- **Dependencies:** Slice 10.
- **Files (strictly narrow diffs — NO structural refactor of Stack A!):**
  - Modify: `crates/openagent-runtime/src/session/freehand/turn/stream/gateway.rs` (delete dead `continuation.json` read/append/write at `:95-115` — do **not** delete user files!; persist optional `output_blocks` / `thought_signature` / `item_id` / `raw_arguments` on assistant message; **refuse to populate `accum.tool_calls_map`** [and emit explicit error/notice] when `res.execution_eligibility != ToolExecutionEligibility::Eligible` — **H-2**!)
  - Modify: `crates/openagent-runtime/src/session/freehand/turn/stream/sse.rs:67-132` (Q4: detect non-null inline `chunk["error"]` → `SseOutcome::Failed(redact_secrets(...))`; track `finish_reason` & `refusal`; ignore empty `id: ""`; exact `name` dedup hygiene — **C-14, I-11**)
  - Modify: `crates/openagent-runtime/src/session/freehand/turn/stream/http.rs:29-36, 56-74, 177-191` (Q4: strip `reasoning_content` on outbound JSON retry clone **without** calling `atomic_write_json` — **I-07**; gate `stream_options` on `capabilities.stream_usage` — **I-05**; decouple `reasoning_effort` from `stream_reasoning` — **M3/R3**; use `uses_max_completion_tokens` when `ctx.config.gateway` is `Some(gw)` and keep legacy `"max_tokens"` fallback when `gateway` is `None` — **I-03, L-2**)
  - Modify: `crates/openagent-runtime/src/session/freehand/turn/tool/batch.rs:175-176, 204-210` (Q5: reject malformed/non-object MCP JSON arguments instead of executing coerced `{}` — note built-in `bash`/`update_plan` already reject invalid JSON in `session/freehand/args.rs:27-55` [**M-1**]; **DO NOT touch `deferred_results` cancel logic, Phase 4 `N-05`!**)
  - Modify: `crates/openagent-runtime/src/session/freehand/subagent/request.rs:25` (`parse_subagent_message` returns `(String, Vec<Value>, Option<FinishReason>)` — **H-2**!)
  - Modify: `crates/openagent-runtime/src/session/freehand/subagent/runner.rs:373-380` (Q5: reject object/malformed/non-object `arguments` instead of executing coerced `{}`; block tools on non-executable `finish_reason` returned by `parse_subagent_message`!)
- [ ] **Step 1 (Behavioral RED):**
  1. `legacy_sse_inline_error_fails_turn_and_redacts_secret` (fails today: returns `Complete`!).
  2. `legacy_http_reasoning_strip_preserves_transcript_on_disk` (fails today: `atomic_write_json` erases `reasoning_content`!).
  3. `legacy_http_respects_stream_usage_false_and_decouples_reasoning_effort`.
  4. `batch_mcp_rejects_malformed_and_non_object_arguments_without_executing` (fails today: executes `{}`!).
  5. `subagent_rejects_malformed_and_non_object_arguments_without_executing` (fails today: executes `{}`!).
  6. `gateway_turn_blocks_tool_execution_when_eligibility_blocked`.
  7. `no_continuation_json_written_by_gateway_turn` (existing file untouched if present!).
- [ ] **Step 2–5:** Confirm RED → GREEN → targeted tests + clippy → independent review confirming `deferred_results` (`N-05`) and `turn/mod.rs:255-260` remain untouched!
- **Completion criteria:** Every **Q4** / **Q5** / **N-01** safety fix proven; zero legacy architecture refactor.

---

## Slice 12 — Complete Contract Wire Fixtures, False-Positive Replacement, Docs & Final QA

- **Findings:** All remaining test coverage + honest doc synchronization + full verification suite.
- **Dependencies:** Slice 11.
- **Files:**
  - Create: `crates/openagent-runtime/src/gateway/tests/fixtures/{openai_chat,openai_responses,anthropic,gemini}/` (redacted realistic `.json` and `.sse` wire fixtures)
  - Update 9 false-positive tests: `gateway/tests/adapters.rs:9-48, 51-106, 113-173`, `gateway/tests/client/facade/stream.rs:16-30`, `gateway/tests/client/facade/ops.rs:207-230`, `gateway/tests/client/facade/ops_security.rs:477-540`, `session/freehand/tests/core_loop.rs:268-329`, `gateway/tests/streaming.rs:1-252`
  - Update: `docs/known-gaps.md` (and `scripts/guardrails/doc-symbols.json` if any symbol referenced there changed) — clearly distinguishing **mock-fixture verified** vs **live-verified / unverified** capabilities.
- **Required Fixture Matrix (All 4 Providers):**
  Ordinary text · streaming/non-streaming parity · reasoning/thinking · signed & encrypted reasoning replay · multi-turn conversations · single & parallel tool calls · fragmented arguments · valid zero-arg tools · malformed & truncated arguments · duplicate IDs & repeated terminal events · refusals & content filtering · inline errors & `"error": null` · unexpected EOF · cancellation after partial output · usage-only events · unknown/explicit-zero/partial/cached/reasoning usage · multimodal user inputs · `tool_choice` constraints · structured outputs · unsupported capabilities · multiple choices & candidates · `DecoderLimits` exhaustion · historical serialized conversations (pre-Phase-3 JSON snapshots) · native provider vs compatible proxy (`event: message`, OpenRouter `reasoning_details`, Bifrost headers).
  Every fixture asserts: exact normalized `OutputBlock`s, `FinishReason`, `NormalizedUsage`, `ToolExecutionEligibility`, and Turn-2 replay payload.
- [ ] **Step 1:** Add all realistic wire fixtures and replace all 9 false-positive tests.
- [ ] **Step 2:** Run full verification suite:
  ```powershell
  cargo test -j 1 --workspace -- --test-threads=1
  cargo clippy -j 1 --workspace --all-targets -- -D warnings
  cargo fmt --all -- --check
  powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1
  cargo tree -p openagent-runtime -e features -i tokio --offline
  ```
- [ ] **Step 3:** Confirm zero new dependencies (`Cargo.toml` / `Cargo.lock` unchanged!), zero edits to `storage/billing/*`, `storage/db/migrations.rs`, `apps/desktop/src/`, `features/`, `mcp/`, and `#[allow(dead_code)] pub(crate) mod client;` intact.
- [ ] **Step 4:** Run dedicated independent **`/review`** pass across the full diff.
- [ ] **Step 5:** Run dedicated final **`/qa`** verification report separating mock-verified contracts from opt-in `#[ignore]` live smoke checks (`OPENAGENT_LIVE_GATEWAY=1` against Kiri Bifrost and direct BYOK APIs).

---

## Complete Finding & Review Coverage Index

- **All 61 tracked findings:** `C-01` (S1,S7), `C-02` (S1,S7), `C-03` (S7,S10), `C-04` (S1,S7,S10), `C-05` (S6), `C-06` (S6), `C-07` (S6,S7), `C-08` (S6,S8), `C-09` (S2,S4,S8), `C-10` (S5), `C-11` (S5,S11), `C-12` (S1,S3,S4–S8,S11), `C-13` (S10), `C-14` (S11), `C-15` (S8), `C-16` (S9; DB/pricing **Ph5**), `I-01` (S4), `I-02` (S5), `I-03` (S2,S4,S11), `I-04` (S2,S8), `I-05` (S2,S4,S11), `I-06` (S4), `I-07` (S11), `I-08` (S1), `I-09` (S2,S4–S7), `I-10` (S3,S7), `I-11` (S4,S11), `I-12` (S3), `I-13` (**Ph4/Ph5**), `I-14` (S2,S4–S7), `I-15` (S8,S10), `I-16` (**Ph4**), `I-17` (S10 read; **Ph4/Ph5**), `M-01` (S4), `M-02` (S4,S7), `M-03` (S2,S5,S6), `M-04` (S2), `M-05` (S3), `M-06` (S6), `M-07` (S2,S6), `M-08` (S4), `M-09` (S4), `M-10` (S6; multimodal **Ph4**), `M-11` (S10), `M-12` (**Ph4**), `M-13` (**Ph5**), `M-14` (**Ph4**), `M-15` (S4–S7), `F-01` (S6), `F-02` (S7), `F-03` (S1), `F-04` (S2,S10), `F-05` (S1), `E-01` (S7), `E-02` (S4), `E-03` (S10), `N-01` (S11), `N-02` (preserved, **Ph4**), `N-03` (S8), `N-04` (preserved across all), `N-05` (**Ph4** carry-forward).
- **All 23 hostile design-review findings:** `B1` (S9), `B2` (S10,S11), `B3` (S2,S8), `B4` (S2,S8), `H1` (S2,S8,S10), `H2` (S1,S4–S7,S11), `H3` (S2,S10), `H4` (S5), `H5` (S4), `H6` (S6), `H7` (S3,S4–S7), `H8` (S1), `M1` (S4), `M2` (S7,S10), `M3` (S11), `M4` (S2,S6), `M5` (S1,S7), `M6` (S2), `M7` (S1,S8,S10), `L1` (exact lines used throughout), `L2` (S6), `L3` (S8), `L4` (S2,S10).
- **All 7 final safeguards:** #1 Ordered content (S1,S8,S10), #2 Execution eligibility (S3,S8,S11), #3 Tool alias collisions (S3), #4 Memory accounting (S2,S8,S10), #5 Usage normalization (S9), #6 Replay provenance (S1), #7 Zero `gateway::client` deps in shared modules (S2,S3,S8,S10).

---

## Independent Hostile Plan Review Record

An independent read-only hostile plan review audited this plan against the repository source and design specification and returned **REQUEST CHANGES** (3 `BLOCKER`, 5 `HIGH`, 3 `MEDIUM`, 3 `LOW`). Every finding has been incorporated verbatim above:

| Review ID | Severity | Issue Caught | Resolution |
| --- | --- | --- | --- |
| **B-1** | BLOCKER | `ProviderTarget` has no `connection_id` (updating it breaks `apps/desktop/src/app/turn.rs:241`); unlisted `round_trip.rs:148,182,217` | Carry `connection_id` in `CompileOptions` (`apps/desktop/` stays untouched); add `*_with_provenance` helpers + list `round_trip.rs:148,182,217` (Slices 1–2) |
| **B-2** | BLOCKER | Unlisted callers break compile/tests: `validation.rs:160`, `bounds.rs:176-183,196`, `coverage.rs:600,616`, `ops_security.rs:145,156,461`, `stream.rs:603,628,631`, `tests/client/mod.rs:114`, `ops.rs:283-285,309-311`, `adapters.rs:107,169` | All added explicitly to Slices 1, 2, 8, 9; `GatewayError::inline*()` default `retryable_hint = false` |
| **B-3** | BLOCKER | Ambiguous `DecodeError` / `decoder.rs` placement, `compile_checked` forward dep, undefined `TextSignature.block_index` contract | `DecodeError` locked to `gateway/limits.rs` (S2), `decoder.rs` skeleton to S3, delegating `compile_checked` shims in S3, exact 1:1 `emitted_block_index` contract in S2 |
| **H-1** | HIGH | `GatewayOutcome` lacked `execution_eligibility` for `GatewayClient::stream()` callers | Added to `GatewayOutcome` in Slice 8 with mandatory caller buffering contract |
| **H-2** | HIGH | `turn/stream/gateway.rs` populates `accum.tool_calls_map` (doesn't dispatch); `subagent/request.rs:25` drops `finish_reason` | Refuse to populate `tool_calls_map` when ineligible; update `parse_subagent_message` in Slice 11 |
| **H-3** | HIGH | Unbounded per-frame event vector, `merge_from` lacked budget param, `complete()` peak memory unstated | Cap per-frame event vector (S8), add `merge_from_bounded` (S9), document `complete()` peak memory (S8) |
| **H-4** | HIGH | `registry.rs` sanitized Unicode before `ToolAliasMap` could hash it; historical names absent | Pass raw length-prefixed `(server_key, tool.name)` before ASCII sanitization; augment over sorted historical names in `compile_checked` (S3) |
| **H-5** | HIGH | `max_output_tokens` absent from `ProviderTarget`/`ModelCapabilities`; `adaptive_thinking` wire JSON & overflow test missing | Add `max_output_tokens: Option<u64>` to `CompileOptions` (S2), specify `{"type":"adaptive"}` + `output_config.effort` (S6), add `u64::MAX` overflow test (S6) |
| **M-1** | MEDIUM | Missing RED test for `convert.rs:73-74`; built-in tool args rejection note missing | Added `convert_coerces_malformed_tool_args_to_empty_object_today` (S10); noted `args.rs:27-55` coverage + `load_skill` (S11) |
| **M-2** | MEDIUM | Public `openai_messages_to_canonical` signature & multimodal base64 placeholder wording | Add `*_with_diagnostics` wrapper (S10); explicitly redact base64 image payloads with bounded placeholder |
| **M-3** | MEDIUM | `gateway/url.rs` must separate OpenAI `/v1` append vs Anthropic/Gemini root strip (`lib.rs:31`) | Distinct `normalize_openai_base` vs `normalize_provider_root` helpers (S2) |
| **L-1..L-3** | LOW | Flag count typo (5→6), `http.rs:58` `gateway: None` fallback, `decode_sse_frame` `[DONE]` → `StreamDone` | Fixed in Slices 2, 10, 11 |
