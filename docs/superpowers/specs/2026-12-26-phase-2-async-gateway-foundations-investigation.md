# Phase 2 Technical Investigation — Async GatewayClient Foundations

> **Status:** Investigation report only. No application source, `Cargo.toml`, `Cargo.lock`,
> Docker configuration, credentials, or user data were modified.
> **Date:** 2026-12-26
> **Inputs read:** [`2026-12-25-openagent-llm-gateway-design.md`](2026-12-25-openagent-llm-gateway-design.md)
> (approved spec), [`../plans/2026-12-25-phase-1-self-hosted-bifrost.md`](../plans/2026-12-25-phase-1-self-hosted-bifrost.md),
> `AGENTS.md`, and the live gateway source tree in `crates/openagent-runtime/src/gateway/`.
> **Awaiting:** user approval before `/plan-eng-review`.

---

## 0. Method and Scope

Read-only investigation of the Phase 1 result, framed strictly against the approved specification's
§5 (async runtime + `GatewayClient`), §6 (retry coordination), and §7 (adapter retirement gate).
Everything below is classified as **Verified** (read from the repository or a vendored crate source),
**Assumption**, **Unresolved**, or **Alternative**.

---

## 1. Verified Codebase Inventory (what exists today)

### 1.1 Gateway layer (`crates/openagent-runtime/src/gateway/`)

| File | Lines | Role | Phase 2 relevance |
| --- | --- | --- | --- |
| `mod.rs` | 314 | `ProviderTarget`, `CompileOptions`, `CompiledProviderRequest`, `NormalizedUsage`, `FinishReason`, `NormalizedStreamEvent`, `ProviderAdapter` enum dispatch | Provider-independent IR already exists — reuse verbatim |
| `sse.rs` | 119 | `SseDecoder` (`push_chunk(&str)`, `push_line`, `finish`) | Text-only decoder; **no byte/UTF-8 carryover** |
| `transport/mod.rs` | 117 | `ProviderFallbackTarget`, `GatewayExecutionConfig`, `GatewayStreamResult` | Config/result types to reuse |
| `transport/convert.rs` | 186 | `build_gateway_client` (blocking), `compute_cost_micros`, `openai_messages_to_canonical` | Blocking client must be paired with an async builder |
| `transport/stream.rs` | 389 | `execute_gateway_stream` — the single blocking streaming loop | Coexistence target; not replaced in Phase 2 |
| `transport/events.rs` | 146 | `spawn_line_reader` (dedicated OS thread), `process_events`, `finalize_tool_calls` | The thread-per-stream pattern Phase 2 replaces |
| `router.rs` | 207 | `RouteDecision`, `classify_http_failure`, `decide_after_failure`, `parse_retry_after` | Pure functions — reusable unchanged by an async retry layer |
| `discovery.rs` | 573 | `probe_gateway_health`, `discover_provider_models`, `health_endpoint`, `discovery_endpoint` | Blocking discovery — the async `discover`/`probe` facade must mirror these |
| `managed.rs` | 425 | `ManagedGatewayClient`, `ManagedGatewayError`, `ManagedGatewayErrorKind` | **Only existing typed gateway error enum** — the shape to generalize |
| `anthropic.rs`, `gemini.rs`, `openai_chat.rs`, `openai_responses.rs` | 259–343 each | Concrete adapters | Out of Phase 2 scope (Phase 3 fixes) |
| `tests/` | 82 + 193 + 252 | Golden compile/decode + `TcpListener` mock-server streaming tests | Reusable fixture pattern |

### 1.2 HTTP/auth layer (`crates/openagent-runtime/src/config/agent/http.rs`)

- `parse_endpoint_url`, `is_loopback_endpoint`, `host_matches_domain`, `validate_gateway_endpoint` — already
  hardened per Phase 1 (rejects userinfo, non-http(s) schemes, missing hosts).
- `build_client(timeout_secs)` (total timeout + connect timeout) and `build_stream_client()`
  (connect timeout only) both apply `RedirectPolicy::none()` + `retry::never()`.
- `apply_auth` (`http.rs:206`) is **monomorphically bound to `reqwest::blocking::RequestBuilder`** — an async
  twin is required; it cannot be reused as-is. Same for the five `AuthHeaderMode` arms.
- `classify_provider_retry`, `is_context_overflow_error`, `is_stream_options_error`,
  `sleep_with_cancel(duration, &AtomicBool)` — the cancel-polling sleep is a 50 ms slice loop.

### 1.3 Cancellation and control plane

- Cancellation is a single `&AtomicBool` (`Ordering::Relaxed`) threaded through the turn, polled every
  `STREAM_POLL_SLICE = 50 ms` (`transport/events.rs:16`) and inside `sleep_with_cancel`.
- There is **no** cancellation token type, no waker, no `Future` cancellation, and no way to interrupt a
  blocking `reqwest` connect or a blocked `recv_timeout`.

### 1.4 Execution path (verified)

- The main turn runs on a bare `std::thread::spawn` at `apps/desktop/src/app/turn.rs:402`.
- Events flow to the UI through an **unbounded** `std::sync::mpsc::channel()` (`turn.rs:344`), drained by a
  16 ms GPUI timer poll (`turn.rs:415`, `try_recv` loop).
- GPUI async work uses `cx.spawn` + `cx.background_executor().spawn(...)` (smol-based), e.g.
  `apps/desktop/src/app/providers.rs:168`. **No Tokio runtime exists anywhere in the workspace** (no
  `tokio` dependency in any crate `Cargo.toml`).
- Subagent parallelism uses `std::thread::scope` (`session/freehand/subagent/wave.rs:41,147`).
- No shutdown signal, join handle, or drop-time teardown exists for any gateway thread. All
  `std::thread::spawn` sites are detached.

---

## 2. Blocking paths, thread ownership, and the requirement for an isolated runtime

**Verified minimum thread allocation today, per streaming turn:**

1. 1 OS thread for the turn (`turn.rs:402`)
2. 1 OS thread per SSE response for `spawn_line_reader` (`transport/events.rs:18`)
3. N OS threads for a subagent wave (`subagent/wave.rs`)
4. Blocking `reqwest::blocking::Client` call sites: `transport/stream.rs` (all four `.send()`),
   `discovery.rs:104`, `managed.rs`, `mcp/http.rs:4`, `turn/stream/http.rs`, `turn/stream/sse.rs:22`

**Consequence:** `reqwest::blocking` internally spawns and owns a Tokio current-thread runtime per client
instance, so the workspace already links Tokio but has no way to *share* one. Each `build_gateway_client`
call creates a fresh blocking client (and therefore a fresh internal runtime) **per call** — verified at
`transport/stream.rs:57`.

**Phase 2 answer to "feasibility of an isolated Tokio runtime":** Yes, and it is structurally clean:

- `GatewayRuntime` = one named OS thread (`"openagent-gateway-rt"`) hosting
  `tokio::runtime::Builder::new_current_thread().enable_io().enable_time()`.
- A single pooled `reqwest::Client` created once inside that runtime (`reqwest` 0.12 pools hyper
  connections internally; `connect_timeout` is per-connect, `read_timeout` per-read).
- A synchronous facade (`discover_models`, `probe_health`, `complete`, `stream`) exposed to callers, so the
  GPUI UI thread and the smol executor never enter a Tokio context. This is the load-bearing constraint:
  calling `Runtime::block_on` **from** the GPUI executor thread would be a deadlock risk and violates §5.
- All facade entry points must be callable from any non-Tokio OS thread (a `std::sync::mpsc`/`std::sync::OnceLock`
  handoff into the runtime thread), because that is exactly how the desktop calls the runtime today.

**Alternative considered and rejected for Phase 2:** routing the facade through GPUI's
`background_executor().spawn()` (smol). It would avoid a new thread, but it puts a long-lived streaming
response on the shared GPUI background pool, and it would tie the runtime crate to GPUI, breaking the
four-tier dependency rule (`crates/` must not depend on `apps/`).

---

## 3. Dependency, version, and Windows-build facts (verified)

| Fact | Evidence |
| --- | --- |
| `tokio v1.54.2` already in `Cargo.lock:7200`, compiled transitively | `cargo tree -p openagent-runtime -i tokio` |
| Transitive chain | `reqwest 0.12.28 → hyper 1.13.1 / hyper-util 0.1.22 / tokio-rustls 0.26.6 / tower 0.5.3` |
| `reqwest v0.12.28` in lock (`Cargo.lock:5999`), workspace features `["json","rustls-tls","blocking"]` | `Cargo.toml` `[workspace.dependencies]` |
| reqwest declares `tokio` with `features = ["net","time"]`, `default-features = false` | `reqwest-0.12.28/Cargo.toml:358-364` |
| `reqwest/blocking` additionally enables `tokio/sync` | `reqwest-0.12.28/Cargo.toml:85-91` |
| So **currently enabled** tokio features: `net`, `time`, `sync`, `io-util` (via `__tls` → `tokio/io-util`) | derived from the two lines above |
| **`rt` is NOT enabled today** | `tokio-1.54.2/Cargo.toml:119` `rt = []`; no dependency enables it |
| **`macros` is NOT enabled and `tokio-macros` is NOT in `Cargo.lock`** | `grep 'name = "tokio-macros"' Cargo.lock` → no match; `tokio/Cargo.toml:95` `macros = ["tokio-macros"]` |
| `tokio-macros 2.7.2` exists in the local registry cache (from an unrelated project) | `~/.cargo/registry/src/.../tokio-macros-2.7.2` |
| `futures-util 0.3.34` is in the lock but **not** a direct dependency of `openagent-runtime` | `Cargo.lock:2000`, `crates/openagent-runtime/Cargo.toml` |
| `reqwest::blocking` has no `read_timeout` (confirmed in the approved spec, unchanged) | spec §2 |
| `reqwest` async has `read_timeout` + `chunk()` without the `stream` feature | spec §2 |
| `openagent-runtime` has **no** `tokio` dependency entry | `crates/openagent-runtime/Cargo.toml` |

**Recommended feature declaration (Phase 2):**

```toml
tokio = { version = "1", default-features = false, features = ["rt", "time", "sync"] }
```

**Do not enable `"macros"`.** `rt` is a zero-cost enum/flag feature, `time` and `sync` are already pulled
in by `reqwest`. `macros` would add `tokio-macros` (a proc-macro crate) to `Cargo.lock` and therefore a
new compile unit on every clean build. Cancellation can be expressed with stdlib `std::future::poll_fn`
(stable since Rust 1.64; MSRV here is 1.85) or `futures_util`, avoiding the proc macro entirely.

**Windows constraints:**

- Workspace `[profile.dev]` already suppresses debuginfo (`debug = "line-tables-only"`, `incremental = false`)
  and `[profile.dev.package."*"] debug = 0`; adding a feature to an already-compiled crate adds **no** new
  artifact. The only artefact delta is `tokio-macros` *if* that feature were enabled — another reason to
  skip it.
- `reqwest`'s `rustls-tls` path does not use the Windows Schannel/native-tls stack, so no new native code is
  pulled in by an async client.
- Existing tests already use `std::net::TcpListener` on `127.0.0.1:0` (`discovery.rs:486`,
  `tests/streaming.rs:13,110,176`) — the mock-server approach is proven to work on this Windows host.
- `.cargo/config.toml` pins `target-dir = "target"`; no cross-compilation concern for Phase 2.

**Unresolved (must be measured, not assumed):** the exact clean-build time delta of adding `rt` — it is
expected to be zero new crate compilations, but that claim must be recorded, not asserted.

---

## 4. Minimal provider-independent `GatewayClient` interface (proposed)

New module: `crates/openagent-runtime/src/gateway/client/` (`mod.rs`, `runtime.rs`, `error.rs`, `cancel.rs`,
`utf8.rs`, `deadline.rs`). Nothing in `transport/` is deleted or rewired in Phase 2.

```rust
pub struct GatewayRuntime { /* owned OS thread + current_thread Tokio runtime */ }
impl GatewayRuntime {
    pub fn new() -> Result<Self, GatewayError>;
    pub fn shutdown(self, timeout: Duration) -> bool;   // bounded join, idempotent
}

pub struct GatewayClient { /* Arc<GatewayRuntime> + pool config */ }
impl GatewayClient {
    pub fn new(runtime: Arc<GatewayRuntime>) -> Self;
    pub fn discover(&self, target: &ProviderTarget, credential: Option<&str>)
        -> Result<Vec<ModelConfig>, GatewayError>;
    pub fn probe(&self, target: &ProviderTarget, source_kind: ProviderSourceKind)
        -> Result<ProbeOutcome, GatewayError>;
    pub fn complete(&self, req: GatewayRequest)
        -> Result<GatewayStreamResult, GatewayError>;
    pub fn stream(&self, req: GatewayRequest, sink: &mut dyn FnMut(&NormalizedStreamEvent))
        -> Result<GatewayStreamResult, GatewayError>;
}
```

**Design constraints derived from the codebase:**

1. `GatewayRequest` **reuses** `ProviderTarget`, `CompileOptions`, `GatewayExecutionConfig`,
   `GatewayStreamResult`, `NormalizedStreamEvent` from `gateway/mod.rs` and `transport/mod.rs` verbatim.
   Duplicating them would create two sources of truth for the IR and break Phase 3/4 parity.
2. `complete` is `stream` with a request-level `stream: false` plus a single non-SSE JSON decode — it must
   not become a second transport implementation.
3. `discover`/`probe` are blocking today (return `Result<_, String>`); the async versions must return the
   same `Vec<ModelConfig>` / status outcome so the existing `apps/desktop/src/app/providers.rs` call sites
   can migrate without a UI rewrite.
4. The client is **provider-independent**: it must not reference `ApiKind` in its public surface — the
   `ProviderAdapter` enum already owns all wire-shape dispatch. The client only knows HTTP, deadlines,
   cancellation, pooling, and error classification.
5. `Credential` must be a newtype (`BearerToken`-style) with `Debug` redaction, not a bare `String` — see
   `SECURITY.md` and the existing `ProviderFallbackTarget` `Debug` impl at
   `transport/mod.rs:29-36` for the precedent.

**Explicitly out of scope for the interface in Phase 2:** retry/fallback orchestration (that stays in
`router.rs::decide_after_failure` and `transport/stream.rs`), usage accounting, billing, and the schema
recovery coordinator.

---

## 5. Typed errors, credential binding, and security invariants

### 5.1 `GatewayError` (new, `gateway/client/error.rs`)

The only typed gateway error in the tree today is `ManagedGatewayError` / `ManagedGatewayErrorKind`
(`gateway/managed.rs:27-54`). Phase 2 generalizes that shape:

| Variant | Trigger | Retryable | Maps to today's |
| --- | --- | --- | --- |
| `Endpoint(String)` | `parse_endpoint_url` / `validate_gateway_endpoint` rejection | no | pre-send `String` error |
| `Credential` | missing credential when `auth_mode != None` | no | `FallbackReason::AuthOrMissingKey` |
| `Connect` | TCP/TLS/DNS failure, connect timeout | yes | `FallbackReason::ConnectError` |
| `Timeout(TimeoutStage)` | `Connect` \| `FirstByte` \| `Idle` | yes (pre-output) | `FallbackReason::Timeout` |
| `Redirect(StatusCode)` | any 3xx (redirects are disabled) | no | new (currently generic HTTP error) |
| `Status { code, body_excerpt }` | non-2xx with classified status | per `classify_http_failure` | `FallbackReason::{RateLimited,ServerError,ModelUnavailable,AuthOrMissingKey}` |
| `Stream(String)` | mid-stream read error after headers | conditional on `emitted_any_output` | `FallbackReason::ConnectError` |
| `Inline(String)` | provider error frame inside a 200 SSE stream | conditional | inline error path |
| `Cancelled` | `CancelToken` fired at any stage | no | `GatewayStreamResult { cancelled: true }` |
| `Protocol(String)` | decode/JSON shape failure | no | `ModelUnavailable`/string |
| `Shutdown` | runtime shut down mid-request | no | new |

Every variant must carry a **pre-redacted** message (apply `redact_secrets` at construction, as
`transport/stream.rs` does today at lines ~100, 200, 240). The approved spec §4.3 requires registering every
resolved credential with `register_redaction_value()`.

### 5.2 Security invariants to preserve unchanged (Phase 1 established)

- `.redirect(reqwest::redirect::Policy::none())` on the async client builder (spec §4.1). A 3xx must be
  `GatewayError::Redirect`, never followed, and must never forward `x-bf-vk`, `x-api-key`,
  `x-goog-api-key`, or `Authorization` (spec §4.1: `reqwest`'s own `remove_sensitive_headers` does **not**
  strip `x-bf-vk`).
- `.retry(reqwest::retry::never())` so OpenAgent owns the single retry layer (spec §6).
- `.timeout(...)` must **not** be set on the streaming client — the approved spec and
  `transport/convert.rs:172-177` both explain why a total timeout would sever a legitimate long-running
  reasoning stream.
- Credential endpoint binding: `BIFROST_VIRTUAL_KEY` env fallback only when `source_kind == SelfHostedGateway`
  **and** `auth_header_mode == BifrostVirtualKey` **and** `is_loopback_endpoint(base_url)`; remote gateways
  require keychain + HTTPS (spec §4.2, implemented in `http.rs`).
- `apply_auth` must gain an async sibling; do **not** refactor the blocking one in Phase 2 (both are live until
  Phase 3 retires the legacy path).

---

## 6. Streaming cancellation and deadline model

### 6.1 Cancellation stages (all must be independently testable)

| Stage | Today | Required in Phase 2 |
| --- | --- | --- |
| During connect | impossible — `reqwest::blocking` connect ignores `AtomicBool` | `CancelToken` raced against the send future; drop the future |
| Waiting for first byte (headers) | only the stall watchdog, 50 ms poll | `first_byte_timeout` + token race |
| Active streaming | 50 ms poll of `AtomicBool` in the read loop | token race on `resp.chunk()` |
| Retry backoff sleep | `sleep_with_cancel` 50 ms slices (`http.rs`) | `CancelToken`-aware sleep future |

`CancelToken` design: `Arc<AtomicBool>` + a `tokio::sync::Notify` (enabled by the `sync` feature we already
have), with `cancel()`, `is_cancelled()`, and `cancelled()` (a `Future`). This keeps the existing
`&AtomicBool` API compatible (`CancelToken::from(&AtomicBool)` adapter) so no call site breaks in Phase 2.

**Verified gap:** dropping a `reqwest::Response` cancels polling and releases the hyper connection/stream,
but physical FIN/RST arrival on Windows loopback is **Unverified** (approved spec §2). Phase 2 must ship a
`TcpListener` mock that records `connection_closed` timing and record the observed result, not assert it.

### 6.2 Deadlines (per approved spec §5)

| Deadline | Default | Implementation | Notes |
| --- | --- | --- | --- |
| connect | 10 s, clamp 5–30 s | `ClientBuilder::connect_timeout` | matches existing `.clamp(5_000, 30_000)` in `convert.rs:179` |
| first byte | 60 s | race send future vs. timer | new; no equivalent today |
| idle (per chunk) | 180 s | `ClientBuilder::read_timeout` reset on every read | matches `DEFAULT_STALL_TIMEOUT_SECS = 180` (`transport/mod.rs:13`); **must reset on SSE `: keepalive` comments** |
| overall | **none** | deliberately unset | a reasoning model may stream for minutes |

**Keepalive interaction (important, easy to get wrong):** the existing `SseDecoder::push_line` returns
`None` for `:`-prefixed lines (`sse.rs:52-54`) and the blocking loop resets `last_chunk` on *any* line
(`transport/stream.rs:135`). `reqwest`'s `read_timeout` resets on every successful `chunk()` including
comment-only frames, so keepalives naturally keep a long reasoning stream alive. This must be covered by a
test with a >idle-timeout-delayed `: keepalive` stream to prove the reset behaviour (approved spec §5 calls
this out explicitly).

---

## 7. Incremental UTF-8, SSE framing, channels, and concurrency

**Verified gap — no UTF-8 carryover exists.** `SseDecoder::push_chunk(&mut self, chunk: &str)`
(`sse.rs:31`) accepts text only. The blocking path avoids split-codepoint bugs by reading whole lines on a
worker thread (`transport/events.rs:18`, `BufReader::read_line`). An async byte-chunk reader has neither a
`BufReader` line guarantee nor a carryover buffer, so it needs a small `Utf8Carryover` decoder:

- hold the trailing 0–3 bytes of an incomplete multi-byte sequence, prepend to the next chunk;
- on `push_bytes` return the largest valid prefix; on `finish` emit `U+FFFD` for an unrepairable tail;
- feed decoded `&str` into the **existing** `SseDecoder` (no change to `sse.rs`).

**Bounded event channel.** Today the UI boundary is an unbounded `std::sync::mpsc::channel()`
(`apps/desktop/src/app/turn.rs:344`). Phase 2 introduces a bounded channel (capacity 256 per approved spec
§5) between the gateway task and the sink. Because the desktop **sink is synchronous**
(`&mut dyn FnMut(&NormalizedStreamEvent)`), Phase 2 must pick one of:

- (A) bounded `tokio::sync::mpsc` with `try_send` + drop-oldest/drop-newest policy, or
- (B) bounded channel with `.send().await` backpressure, which requires the sink consumer to be a Tokio task.

**Recommendation: (B) for the library, with the desktop wrapper draining into the existing unbounded
channel.** The approved spec says "bounded event channel (capacity 256) between gateway and UI pump for
backpressure"; that requires the consumer side to be async, so the Phase 2 deliverable is the bounded
channel + a documented backpressure test, while the actual UI pump migration stays in Phase 3.

**Concurrency.** A single shared `reqwest::Client` (hyper connection pool) behind an `Arc` allows concurrent
turns, subagents, and discovery without a mutex: the client is `Clone + Send + Sync`. Verified: no `Sync`
issue arises because `ProviderTarget` and `GatewayRequest` are plain data. This is the first point where the
current design (one blocking client per call, `transport/stream.rs:57`) is a real scalability ceiling —
worth noting in the benefits, but never as a claim of measured speedups.

**Resource cleanup.** `GatewayRuntime::shutdown` must (a) signal cancellation to all in-flight
`CancelToken`s, (b) call `Runtime::shutdown_timeout(d)` (bounded join), not `shutdown_background`. Drop on
`GatewayClient` must be idempotent and must not panic from a non-Tokio thread (workspace `unwrap_used` /
`expect_used` / `panic` are deny-by-default warnings).

---

## 8. Behavior that must survive migration (nothing here is changed in Phase 2)

These are verified live code paths that Phase 3 depends on and Phase 2 must not disturb:

| Behavior | Location |
| --- | --- |
| Post-delta hard stop (zero retry/fallback once any delta emitted) | `router.rs:78-100`; asserted in `router.rs:140` test |
| `429` retry with `Retry-After` clamped to 30 s, then fallback | `router.rs:66`, `router.rs:150` test |
| `401/403/404/410` skip same-target retry, fall back immediately | `router.rs:45-52` |
| Exponential backoff with `attempt.min(4)` cap | `router.rs:86-89` |
| `stream_options` strip-and-retry on 400/422 (`include_usage` unsupported) | `transport/stream.rs:213-222`, detects via `http.rs::is_stream_options_error` |
| Schema reject → `handle_schema_reject` (1 rewrite per error class per turn) | `turn/stream/http.rs:146,161` |
| `reasoning_content` strip-and-retry | `turn/stream/http.rs:177` |
| Context overflow → `try_emergency_compact`; else `revert_from_backup` | `turn/stream/http.rs:192-217`; `session/context/compact.rs` |
| Stall watchdog → abort only after partial-output check | `transport/stream.rs:158`, `turn/stream/sse.rs:14-40` |
| Response-continuation dead write (`continuation.json`) — kept until D2 verification | `turn/stream/gateway.rs:101-125` |

**Phase 2 scope does not touch any of these.** A contract test suite (below) pins them so a later migration
cannot silently regress them.

---

## 9. Smallest safe Phase 2 boundary (recommended scope)

**In scope (new code, additive only):**

1. `Cargo.toml`: add `tokio = { version = "1", default-features = false, features = ["rt", "time", "sync"] }`
   to `[workspace.dependencies]` and to `openagent-runtime` only.
2. `gateway/client/runtime.rs` — `GatewayRuntime` (named OS thread, current-thread runtime, `enable_io` +
   `enable_time`, bounded `shutdown_timeout`).
3. `gateway/client/mod.rs` — `GatewayClient` with the four sync-facade entry points above; a shared
   pooled `reqwest::Client` built with `.redirect(none())`, `.retry(never())`, `connect_timeout`,
   `read_timeout`.
4. `gateway/client/cancel.rs` — `CancelToken` (atomic + `Notify`) and its `&AtomicBool` adapter.
5. `gateway/client/utf8.rs` — `Utf8Carryover` feeding the existing `SseDecoder`.
6. `gateway/client/deadline.rs` — connect / first-byte / idle deadline helpers.
7. `gateway/client/error.rs` — `GatewayError` + `TimeoutStage` + `is_retryable()`.

**Explicitly NOT in Phase 2 (guarding the boundary):**

- ✗ No change to `transport/stream.rs`, `transport/events.rs`, `transport/convert.rs`
- ✗ No change to `turn/stream/{http,sse,gateway}.rs`
- ✗ No change to `session/freehand/subagent/` or `apps/desktop/src/app/turn.rs`
- ✗ No provider adapter corrections (Phase 3)
- ✗ No `Router`/retry orchestration rewrite — the new client exposes only transport semantics
- ✗ No removal of `reqwest`'s `blocking` feature (still used by `mcp/http.rs:4`)
- ✗ No change to `Cargo.lock` beyond the feature flag on the existing `tokio` entry
- ✗ No Docker, credential, or user-data change

**Coexistence guarantee:** the new module is unreferenced by production call sites except a single-feature
keepalive/unit test, and it introduces no behaviour change. `cargo test --workspace`, clippy, fmt, and the
seven guardrails must be green before any Phase 3 wiring begins.

**File-size guardrail:** `scripts/guardrails/file-size.mjs` warns above 800 lines; the new module is
small by construction (≤250 lines each) and does not touch any existing file budget.

---

## 10. Test plan (contract, mock, concurrency, cancellation, live)

### 10.1 Contract tests (pure, no network)

- `GatewayError::is_retryable()` truth table matches `router::classify_http_failure` + `decide_after_failure`
  for every status class (401/403/404/410/429/5xx/400/422/3xx).
- `Endpoint` error parity: `validate_gateway_endpoint` accept/reject set must be identical through both the
  blocking and async paths (table-driven; reuse the assertions in `discovery.rs:466`).
- `Utf8Carryover`: split every multi-byte codepoint boundary (2/3/4-byte sequences, byte-at-a-time feeding)
  and assert reconstructed text == original; lone trailing bytes at EOF → `U+FFFD`.
- `SseDecoder` + carryover round trip: `: keepalive`, `event:`, multi-line `data:`, CRLF, chunk boundaries
  at every byte offset (reuse `sse.rs:92` expectations).

### 10.2 Mock HTTP fixture (extend the proven `TcpListener` pattern)

New helper `gateway/tests/mock_http.rs` supporting scripted responses: success JSON, 3xx with `Location`,
429 with `Retry-After`, 5xx, never-send-headers (first-byte timeout), headers-then-stall (idle timeout),
keepalive-only stream, and abrupt-disconnect. Existing fixtures to reuse:
`discovery.rs:486` (`/health`, 302), `tests/streaming.rs:13,110,176`.

### 10.3 Concurrency tests

- 8 concurrent `stream` calls on one `GatewayClient` → all complete, no panic, pool reused (assert the
  mock saw 8 requests on ≤8 TCP connections, i.e. pooling works).
- Bounded channel backpressure: a slow sink stalls the producer at capacity 256 with no unbounded memory
  growth (assert the queue never exceeds capacity).
- `shutdown(timeout)` with an in-flight stream → returns `true` within the bound, stream receives
  `GatewayError::Shutdown` or `Cancelled`.

### 10.4 Cancellation tests (deterministic)

- Cancel during connect (mock listener accepts but never responds).
- Cancel during first-byte wait (headers delayed).
- Cancel mid-stream (after N frames; assert `gateway_error == Cancelled`, `emitted_any_output == true`
  preserved on the result, no retry attempted).
- Cancel during retry backoff (assert the backoff future resolves immediately).
- Assert `/netstat`-free: read the mock socket and verify the connection is closed within a bounded window
  (document the observed latency; do not promise FIN/RST timing).

### 10.5 Non-destructive live Bifrost integration (opt-in, ignored by default)

- `#[ignore]` test gated behind `OPENAGENT_LIVE_GATEWAY=1`; points at `http://127.0.0.1:8080/v1` with
  `x-bf-vk` from the environment only (never hardcoded, never persisted).
- Assertions: `probe_health` → 200; `discover_models` → >0 models; one `complete` against a tiny prompt;
  one short `stream` that cancels after 2 frames.
- Must be read-only: no model writes, no config mutation, no container change. Uses the same credentials
  resolution as production (`SecretStore` / scoped loopback env fallback).

---

## 11. Mandatory Phase 4 execution-migration regression requirement (carried forward)

**Do not implement in Phase 2.** Record as a blocking requirement for the Phase 4 execution-path migration:

> **Transcript fidelity on mid-batch cancellation.** In
> `crates/openagent-runtime/src/session/freehand/turn/tool/batch.rs`, a tool batch writes the assistant
> message with `tool_calls` to the transcript *before* executing tools (line ~325), then accumulates
> per-call results in `deferred_results` (line 73). When cancellation is observed at the top of the loop
> (line 105) or inside the subagent/extension arms (lines 245, 278), `emit_batch_cancel` (line 390) returns
> `BatchOutcome::Stop` **without** persisting `deferred_results` (the write loop at line 347 is skipped). On
> the next turn, `transcript/init.rs:29` / `:110` calls `repair_dangling_tool_calls` (`transcript/repair.rs:10`),
> which inserts `INTERRUPTED_TOOL_RESULT` (`"[harness] Interrupted before completion."`, `freehand/mod.rs:109`)
> for **every** pending `tool_call_id` — replacing the results of tools that had already completed or been
> explicitly denied earlier in the same batch.
>
> **Requirement:** when the execution path is migrated (Phase 4), a mid-batch cancellation must persist the
> already-computed `deferred_results` entries and only synthesize `INTERRUPTED_TOOL_RESULT` for genuinely
> unexecuted calls. A regression test must assert that a completed or denied tool result in a partially
> executed batch survives cancellation byte-for-byte.
>
> References: `session/freehand/turn/tool/batch.rs:73,105,245,278,325,347-350,390`;
> `session/freehand/transcript/init.rs:29,110`; `session/freehand/transcript/repair.rs:10,34,59`;
> `session/freehand/mod.rs:109`.

---

## 12. Assumptions, unresolved questions, alternatives

### Assumptions (believed safe, not yet proven in this session)

- A current-thread Tokio runtime with `enable_io` + `enable_time` and only the `rt` feature addition will
  compile `reqwest 0.12.28`'s async client (reqwest already requires `net`+`time`; `rt` is the only missing
  piece, and it is a zero-dependency flag).
- `read_timeout` on the async client resets on every `chunk()` including SSE comment frames (spec §2/§5
  asserts this; Phase 2 must confirm with a live mock).
- OS-level socket teardown after dropping a `reqwest::Response` is timely on Windows loopback (explicitly
  flagged **Unverified** in spec §2).

### Unresolved questions (need a decision or measurement in Phase 2)

1. **Exact clean-build delta of adding `tokio` `rt`.** Deliverable: a recorded measurement, not a claim.
2. **Bounded channel semantics.** Drop-oldest, drop-newest, or await-backpressure? Recommendation: await
   backpressure (spec wording), but the desktop sink is synchronous today → the Phase 2 library exposes the
   async channel and Phase 3 owns the pump migration. This needs your sign-off.
3. **Does `GatewayClient::complete` reuse the SSE path with `stream: false`, or call a separate non-SSE
   decode?** Recommendation: reuse the same request compiler with `CompileOptions { stream: false }` and a
   single JSON decode branch.
4. **Should the new client reuse `apply_auth` via a generic builder** or add an async sibling?
   Recommendation: async sibling (`apply_auth_async`) to avoid touching the live blocking path.
5. **`tokio::select!` vs `poll_fn`.** Recommendation: `poll_fn` (no `macros` feature, no new `tokio-macros`
   compile unit). If measurement shows the ergonomic cost is high, `macros` can be added later.
6. **Whether to expose the new client publicly now** or keep it `pub(crate)` until Phase 3 wires it. Only
   `apps/desktop` and tests consume the runtime crate today; `pub` is safe but unnecessarily expands the
   API surface for zero consumers.

### Architectural alternatives

| Alternative | Pros | Cons | Verdict |
| --- | --- | --- | --- |
| Isolated single-thread Tokio runtime (spec D1) | UI thread and smol executor untouched; one place to own timeouts/cancellation; pooled client | one extra OS thread; must hand results across a sync boundary | **Recommended** |
| Add `hyper` directly without Tokio runtime wrapper | full control over connection/stream lifecycle | reimplements reqwest TLS/redirect/retry and breaks Phase 1 invariants | Rejected |
| Reuse `reqwest::blocking` with `read_timeout` emulated | no new dependency feature | `blocking` has no `read_timeout` (spec §2 verified); cannot cancel a connect | Rejected |
| Run the client on GPUI's smol executor | no new thread | couples `crates/` to `apps/`, long streams on the UI pool | Rejected |

---

## 13. Technical risks (ranked)

1. **Cancellation correctness** is the hardest part and the easiest to test badly — a `CancelToken` that
   only polls the atomic (as today) hides a non-responsive connect. Mitigation: mock-server tests that
   cancel at each stage before the code is wired into anything live.
2. **Keepalive vs. idle timeout** — if `read_timeout` is misconfigured or the keepalive test is skipped, a
   long reasoning stream dies silently. Mitigation: explicit keepalive-delay test.
3. **Bounded channel choice** can leak into the UI pump contract; a wrong choice forces a Phase 3 rewrite.
   Mitigation: resolve question 2 before implementation.
4. **Build impact** of `tokio` feature flags is unverified; adding `macros` would silently add a proc-macro
   crate to a Windows build already tuned for size.
5. **Scope creep** — the spec tempts a router/retry migration in the same pass; that would break the
   approved Phase 3 retirement gate (spec §7). Mitigation: the boundary in §9 is explicit.

---

## 14. Recommended Phase 2 scope (one-line summary)

Add an **additive, side-effect-free** `gateway/client` module: an isolated current-thread Tokio runtime on a
named OS thread, a pooled async `reqwest` client with redirect/retry disabled and staged deadlines, a
`CancelToken`, a UTF-8 carryover decoder feeding the existing `SseDecoder`, a typed `GatewayError`, and a
synchronous facade (`discover`/`probe`/`complete`/`stream`) — proven by contract, mock-server, concurrency,
cancellation, and opt-in live Bifrost tests, with **zero** change to any production execution path.

**Sufficiency check:** no existing file is required to change except `Cargo.toml` (workspace + runtime) and
`Cargo.lock` (feature flag on the already-present `tokio` entry). That is the smallest boundary that
satisfies approved decision D1 and leaves Phase 3 free to migrate adapters and the execution path.

---

## 15. Verification statement

- All repository facts above were read from the files cited, not assumed.
- No application source file, `Cargo.toml`, `Cargo.lock`, Docker configuration, credential, or user data was
  modified.
- The new document at this path is the only file written.
- No tests were executed (the deliverable is an investigation, not a code change).
- The next step requires explicit approval before `/plan-eng-review`.


---

## 16. Errata and amendments (added after the engineering review, 2026-12-26)

The findings above are preserved as originally written. This section records the corrections accepted
in the engineering review (F1–F5) and the approved decisions (O1–O6). Where this section and the body
differ, the final design specification
([`2026-12-26-phase-2-async-gateway-foundations-design.md`](2026-12-26-phase-2-async-gateway-foundations-design.md))
is authoritative.

| Item | Original text in this document | Accepted correction |
| --- | --- | --- |
| F1 (§4, §7) | `stream(&self, req, sink: &mut dyn FnMut(..))` invoked on the runtime task | The sink runs on the **caller's thread**; the task sends into a bounded `tokio::sync::mpsc` channel (cap 256) and awaits when full; a `oneshot` carries the terminal `GatewayStreamResult`. Never `blocking_recv()` on the GPUI UI thread; no promise of interrupting an arbitrary blocking callback |
| F2 (§4) | Borrowed arguments (`&ProviderTarget`, `Option<&str>`) and `shutdown(self)` | Owned `GatewayRequest` + `Credential` (reusing the existing redacted `BearerToken`), `shutdown(&self, timeout)` idempotent and concurrent-safe, plus a re-entrancy guard returning `GatewayError::ReentrantCall` |
| F3 (§4, §5) | `source_kind` only on `probe` | `ProviderSourceKind` is carried on `GatewayRequest` for every operation; the client enforces the loopback/HTTPS binding for `BifrostVirtualKey` before attaching a credential |
| F4 (new) | No request admission bound | Two semaphores: 8 concurrent execution slots and 32 queue slots, with admission timeout, cancellation while queued, `GatewayError::Overloaded`, and deterministic permit release |
| F5 (§7) | No SSE buffer caps | `max_sse_line_bytes = 1 MiB`, `max_sse_frame_bytes = 4 MiB`, `max_complete_body_bytes = 8 MiB`, `max_error_body_bytes = 64 KiB`, plus an 8 MiB aggregate event byte budget; violations return `GatewayError::Protocol` |
| O5 | Overall deadline deliberately unset | Overall deadline stays `None` by default but becomes an optional field on the request so Phase 4 can wire `turn_timeout_secs`; keepalive activity is transport liveness, not generation progress |
| D5 | `poll_fn` preferred, conditional | Confirmed: `poll_fn` with an explicit waker slot (store-then-recheck, flag-then-wake); `tokio` `macros` stays disabled |
