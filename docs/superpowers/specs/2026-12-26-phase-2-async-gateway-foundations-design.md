# Phase 2 Technical Design Specification — Async GatewayClient Foundations

> **Status:** Design specification for approval. No application source, `Cargo.toml`, `Cargo.lock`,
> Docker configuration, credentials, or user data modified.
> **Date:** 2026-12-26
> **Approved inputs:** D1–D6 (investigation decisions) and O1–O6 (review decisions), listed in §2.
> **Supersedes (for planning):** none. The investigation and the engineering review remain the evidence
> record and are linked in §20.
> **Next step after approval:** `superpowers:writing-plans` (implementation plan), then implementation.

---

## 1. Intent, Why, and Scope

Phase 2 adds the **asynchronous transport foundation** for the OpenAgent LLM gateway: an isolated Tokio
runtime, a pooled async `reqwest` client, a cancellable request lifecycle with explicit deadlines, typed
errors, and bounded buffering — all **additive**, with **zero production execution call sites migrated**.

Why now: the approved gateway roadmap puts transport correctness before adapter correctness (Phase 3),
before execution migration (Phase 4), and before legacy retirement (Phase 6). Building the transport
first means every later phase inherits one cancellation model, one deadline model, one error taxonomy,
and one bounded-buffering contract instead of three.

### Goals

- One provider-independent async transport that both `complete()` and `stream()` share.
- Cancellation that works during connect, first-byte wait, active streaming, backpressure and admission
  queuing — not only between chunks.
- Deadlines that keep legitimate long-running reasoning streams alive and still bound every failure mode.
- Bounded memory in every buffer the client owns.
- Typed, pre-redacted errors.
- Deterministic, Windows-friendly tests for all of the above.

### Non-goals (Phase 2)

- No migration of main-agent, subagent, discovery, or UI event-pump call sites.
- No provider adapter changes (`anthropic.rs`, `gemini.rs`, `openai_chat.rs`, `openai_responses.rs`,
  `convert.rs` untouched).
- No new retry, fallback, or billing policy; `router.rs` and `transport/stream.rs` stay authoritative.
- No UI work, no `apps/desktop` change, no `mcp/` change.
- No removal of any legacy path, including `reqwest`'s `blocking` feature.

### Anti-goals (what would make this a failure even if it compiles)

- A transport that silently drops text, reasoning, tool-call arguments, usage, or terminal events.
- A client that can block the GPUI UI thread or deadlock its own runtime.
- A timeout model that kills a live reasoning stream, or that never ends a stalled one.
- An unbounded buffer anywhere on the request, event, or response path.
- A security regression: redirect following, credential leakage, unredacted error text.

---

## 2. Approved decisions and amendments applied

| ID | Decision | How this design honours it |
| --- | --- | --- |
| D1 | Measure Tokio feature build delta | §15.2 defines the exact measurements; no unmeasured claim is made |
| D2 | Bounded event channel, await backpressure, never drop events, cancellation and disconnect interrupt producers, GPUI pump migration deferred to Phase 4 | §8, §7.4 (event byte budget), §9 (cancel while blocked on a full channel) |
| D3 | Share request prep, auth, transport, pooling, cancellation, deadlines, typed errors between `complete()` and `stream()`; separate JSON and SSE decode paths; preserve adapter contracts | §11 |
| D4 | `apply_auth_async`; share pure auth policy helpers | §11.2, §13 |
| D5 | `poll_fn` preferred; review wakeups, pinning, races, backpressure, shutdown | §9 (state machine + wakeup proof), §14 (tests) |
| D6 | Keep `GatewayClient` and supporting interfaces `pub(crate)` | §4 (`pub(crate)` throughout) |
| O1 | Caller-thread sink, bounded `tokio::sync::mpsc`, `oneshot` terminal result, ordering, drain-before-terminal, cancel during backpressure, disconnect handling, never `blocking_recv()` on the GPUI UI thread, no promise of immediate interruption of an arbitrary blocking callback | §8, §14 |
| O2 | Owned `GatewayRequest`/`Credential` carrying `ProviderSourceKind`; Phase 1 validation, auth-mode compatibility, loopback-only env fallback, HTTPS, credential binding, redirect rejection, redaction before credential attachment or I/O | §5.3, §13 |
| O3 | Configurable `Semaphore` (default 8); bounded admission capacity, admission timeout, cancel while queued, overload errors, deterministic permit release | §7 |
| O4 | Configurable SSE limits (1 MiB line, 4 MiB frame), `GatewayError::Protocol` on violation, plus bounded complete bodies, HTTP error bodies, aggregate event buffering, malformed UTF-8 handling | §12 |
| O5 | Optional overall deadline defaulting to `None`; bounded connect/first-byte/idle/admission timeouts; keepalive ≠ generation progress; wire turn deadlines in Phase 4 | §10 |
| O6 | Update the investigation document to reflect F1–F5 and accepted decisions, preserving history | §20.2 (amendment record appended, original preserved) |

---

## 3. Verified facts and assumptions

### 3.1 Verified (read from the repository or a vendored crate source)

| Fact | Evidence |
| --- | --- |
| `tokio 1.54.2` already in the lock; `reqwest 0.12.28` depends on tokio with `["net","time"]`; `blocking` adds `sync`; `__tls` adds `io-util`; **`rt` is missing**; **`macros` is missing and `tokio-macros` is not in `Cargo.lock`** | `Cargo.lock:7200`, `reqwest-0.12.28/Cargo.toml:358-364`, `tokio-1.54.2/Cargo.toml:119,95` |
| `reqwest::blocking` has no `read_timeout`; async has `read_timeout` and `chunk()` without the `stream` feature | approved spec §2 |
| `ProviderTarget` has no `source_kind`; `ProviderSourceKind` is `#[non_exhaustive]` (`Byok`, `SelfHostedGateway`, `ManagedBackend`) | `gateway/mod.rs:32-49`, `models/auth.rs:40-48` |
| `BearerToken` already exists with a redacted `Debug` and `expose_secret()` | `crates/openagent-protocol/src/models/auth.rs:10-28` |
| `SseDecoder` line/frame buffers are unbounded (`pending_line: String`, `data_lines: Vec<String>`) and `push_chunk` takes `&str` | `gateway/sse.rs:18-20,31` |
| `execute_gateway_stream` takes `F: FnMut(&NormalizedStreamEvent)` and is the only streaming loop | `gateway/transport/stream.rs:48` |
| Cancellation today is `cancel: &Arc<AtomicBool>` polled every 50 ms | `session/freehand/turn/mod.rs:26`, `transport/events.rs:16` |
| `apply_auth` is bound to `reqwest::blocking::RequestBuilder`; it adds the OpenRouter header pair plus five auth arms | `config/agent/http.rs:206-230` |
| `AppSettings.turn_timeout_secs: Option<u64>` exists (for Phase 4 wiring) | `protocol/settings/app.rs:137` |
| The UI boundary today is an unbounded `std::sync::mpsc` channel drained by a 16 ms GPUI poll; turns run on `std::thread::spawn` | `apps/desktop/src/app/turn.rs:344,402,415` |
| The only typed gateway error today is `ManagedGatewayError` | `gateway/managed.rs:27-54` |
| Existing mock-server tests use `std::net::TcpListener` on `127.0.0.1:0` and pass on this Windows host | `discovery.rs:486`, `gateway/tests/streaming.rs:13,110,176` |

### 3.2 Assumptions (must be validated by the named test before being claimed)

| Assumption | Validated by |
| --- | --- |
| A current-thread runtime driven by `block_on` on a dedicated OS thread can be shut down deterministically by dropping it on that thread after the `block_on` returns | T-shutdown-1, T-shutdown-2 |
| Dropping a `reqwest::Response` releases the hyper stream promptly enough that the mock sees the connection close within a bounded window on Windows loopback | T-cancel-5 (records the observed latency; no claim is made before it runs) |
| A chunk containing only an SSE `: keepalive` comment resets the idle deadline (the deadline is driven by chunk arrival, not by decoded frames) | T-deadline-3 |
| Adding `tokio`'s `rt` feature adds no new crate compilation | §15.2 measurement 2 |

---

## 4. Module structure and dependency boundaries

```text
crates/openagent-runtime/src/gateway/
├── client/                  (new — every item pub(crate), D6)
│   ├── mod.rs               GatewayClient, GatewayEvent, GatewayRunOutcome, facade
│   ├── runtime.rs           GatewayRuntime: thread, Runtime/Handle, shutdown, re-entrancy
│   ├── request.rs           GatewayRequest, Credential, DecodeMode
│   ├── error.rs             GatewayError, TimeoutStage, is_retryable
│   ├── cancel.rs            CancelToken, Cancelled future, token state
│   ├── limits.rs            GatewayLimits (all buffers, timeouts, admission, caps)
│   ├── admission.rs         Admission (semaphores, wait, cancellation, release)
│   ├── http.rs              shared async transport: client builder, apply_auth_async, send
│   └── decode.rs            Utf8Carryover, BoundedSse, body caps, complete() body decode
└── tests/
    ├── mock_http.rs         (new) scripted TcpListener fixture with milestone channel
    └── client.rs            (new) Phase 2 contract/concurrency/cancel/shutdown tests
```

**Dependency rules (checked by `scripts/guardrails/arch-check.mjs` and `feature-io-check.mjs`):**

- Only `crates/openagent-runtime` gains code. No `features/*`, no `apps/*`, no `openagent-protocol`
  changes — everything needed (`ProviderSourceKind`, `AuthHeaderMode`, `BearerToken`, `ProviderTarget`,
  `CompiledProviderRequest`, `NormalizedStreamEvent`, `NormalizedUsage`, `FinishReason`) already exists there or in
  `gateway/mod.rs`.
- New direct dependencies: **none**. `tokio` is added to `crates/openagent-runtime/Cargo.toml` with
  `default-features = false, features = ["rt", "time", "sync"]`; `reqwest`, `serde_json`, `tracing` are
  already present.
- `gateway/client/*` must not import `crate::session::*` or `crate::mcp::*`. It may import
  `crate::config::agent::{parse_endpoint_url, is_loopback_endpoint, validate_gateway_endpoint,
  host_matches_domain, redact_secrets}` and `crate::gateway::{sse, router}`.
- `gateway/sse.rs` keeps its public API unchanged (it is shared with the live blocking path). Phase 2
  wraps it (§12) instead of editing it.

**File-size guardrail:** each new file targets ≤ 250 lines; the guardrail warns above 800.

---

## 5. Core types and contracts

### 5.1 `GatewayRuntime` (`client/runtime.rs`)

```rust
pub(crate) struct GatewayRuntime { /* see §6 */ }

impl GatewayRuntime {
    /// Starts the named OS thread and its current-thread Tokio runtime.
    pub(crate) fn new() -> Result<Arc<Self>, GatewayError>;

    /// Tokio handle for spawning request tasks.
    pub(crate) fn handle(&self) -> &tokio::runtime::Handle;

    /// Idempotent, concurrent-safe, bounded. Returns true when the runtime
    /// thread has exited (or was already shut down).
    pub(crate) fn shutdown(&self, timeout: Duration) -> bool;

    pub(crate) fn is_shutdown(&self) -> bool;
}
```

### 5.2 `GatewayClient` (`client/mod.rs`)

```rust
pub(crate) struct GatewayClient { /* Arc<GatewayRuntime> + limits + admission */ }

impl GatewayClient {
    pub(crate) fn new(runtime: Arc<GatewayRuntime>, limits: GatewayLimits) -> Arc<Self>;
    pub(crate) fn limits(&self) -> &GatewayLimits;

    /// Synchronous facade. Must be called from a non-Tokio thread (§6.4).
    pub(crate) fn probe(&self, req: DiscoveryRequest, cancel: &CancelToken)
        -> Result<ProbeOutcome, GatewayError>;

    pub(crate) fn discover(&self, req: DiscoveryRequest, cancel: &CancelToken)
        -> Result<Vec<ModelConfig>, GatewayError>;

    pub(crate) fn complete(&self, req: GatewayRequest, cancel: &CancelToken)
        -> Result<CompletionOutcome, GatewayError>;

    pub(crate) fn stream<F>(&self, req: GatewayRequest, cancel: &CancelToken, sink: F)
        -> Result<GatewayOutcome, GatewayError>
    where F: FnMut(&GatewayEvent);
}
```

`complete()` is `stream()`'s transport with `DecodeMode::Complete` (§11.3) and no events emitted; the
same admission, auth, deadlines, cancellation and error mapping code path runs for both.

**Discovery takes its own request type.** `probe`/`discover` do not go through
`ProviderAdapter::compile`: they build their URL from `health_endpoint(base_url, source_kind)` or
`discovery_endpoint(base_url, api_kind)` (`discovery.rs:13,73`) and need no body. Making
`compiled: CompiledProviderRequest` optional on `GatewayRequest` would weaken the type for the two
operations that always need it.

```rust
pub(crate) struct DiscoveryRequest {
    pub(crate) source_kind: ProviderSourceKind,
    pub(crate) api_kind: ApiKind,
    pub(crate) base_url: String,
    pub(crate) auth_mode: AuthHeaderMode,
    pub(crate) credential: Credential,
    pub(crate) max_body_bytes: Option<usize>,
}
```

**`/health` never sends credentials.** `probe` reuses `health_endpoint` and keeps the existing rule that a
self-hosted `/health` request carries no auth header (documented at `discovery.rs:38-42`, asserted by
`discovery.rs:513`). `probe` therefore ignores `credential` entirely; only `discover` attaches it.

### 5.3 `GatewayRequest` and `Credential` (`client/request.rs`)

```rust
/// Owned, Send + 'static, redacted Debug. The only thing the client accepts.
pub(crate) struct GatewayRequest {
    pub(crate) source_kind: ProviderSourceKind,      // required by O2
    pub(crate) target: ProviderTarget,               // base_url, api_kind, auth_mode, model_id…
    pub(crate) compiled: CompiledProviderRequest,    // url, headers, body from ProviderAdapter::compile
    pub(crate) credential: Credential,               // may be absent for AuthHeaderMode::None
    pub(crate) mode: DecodeMode,                     // Complete | Stream (validated pre-I/O)
    pub(crate) deadlines: DeadlineConfig,            // §10
}

pub(crate) struct Credential(BearerToken);           // reuses the existing redacted BearerToken
```

`Credential::None` and `Credential::Key(BearerToken)` are the two states; `Debug` prints `***`.
`complete()` requires `DecodeMode::Complete` and `stream()` / `spawn_stream_raw()` require
`DecodeMode::Stream`; a mismatch returns `Err(GatewayError::Protocol(_))` before admission,
channel allocation, spawning, or network I/O.

**Why owned (O2 / F2):** every argument crosses a thread boundary into the runtime task; borrowed
arguments cannot. `GatewayRequest` is built by the caller *after* the existing credential resolution
(keychain → session → scoped env) so the client never reads secrets itself — it only enforces the
endpoint/auth invariants of §13.2 before attaching the header.

### 5.4 `GatewayEvent` (`client/mod.rs`)

```rust
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum GatewayEvent {
    /// One provider-neutral event, in wire order (never reordered, never dropped).
    Provider(NormalizedStreamEvent),
}
```

The wrapper exists so Phase 4 can add transport-level notices (for example "reconnected") without
changing the channel type or the sink signature. In Phase 2 it has exactly one variant.

### 5.5 `GatewayError` (`client/error.rs`)

| Variant | Meaning | `is_retryable()` | Maps to today's class |
| --- | --- | --- | --- |
| `Endpoint(String)` | `parse_endpoint_url` / `validate_gateway_endpoint` / auth-mode binding failure | false | pre-send rejection |
| `Credential(String)` | credential missing when `auth_mode != None` | false | `AuthOrMissingKey` |
| `Connect(String)` | TCP/TLS/DNS failure or connect timeout | true | `ConnectError` |
| `Timeout(TimeoutStage)` | `Connect \| FirstByte \| Idle \| Admission \| Overall` | true except `Admission` | `Timeout` |
| `Redirect(StatusCode)` | any 3xx (redirects disabled) | false | new |
| `Status { code: StatusCode, excerpt: String }` | non-2xx after classification | per `router::classify_http_failure` | `RateLimited`/`ServerError`/`ModelUnavailable`/`AuthOrMissingKey` |
| `Stream(String)` | mid-stream read failure after headers | only if `!emitted_any_output` | `ConnectError` |
| `Inline(String)` | provider error frame inside a 200 stream | only if `!emitted_any_output` | inline error |
| `Protocol(String)` | malformed JSON/UTF-8/SSE, or a limit exceeded (§12) | false | new |
| `SinkClosed` | the consumer dropped the receiver mid-stream (O1) | false | new |
| `Overloaded { max_concurrent: usize, max_queued: usize }` | admission full or admission timeout (O3) | false | new |
| `Cancelled` | `CancelToken` fired at any stage | false | new (was a result flag) |
| `Shutdown` | runtime shut down or the task could not be spawned | false | new |
| `ReentrantCall` | facade called from inside a Tokio runtime thread (§6.4) | false | new |

**Invariants on every variant:** the message is redacted with `redact_secrets` at construction; no
credential, header value, or `Authorization` substring can appear; `Status.excerpt` is truncated to
400 characters (matching `transport/stream.rs:240`); `Debug` never prints secret-bearing payloads.

`is_retryable()` is validated by a table-driven test against `router::classify_http_failure` +
`decide_after_failure` for 401/403/404/410/429/5xx/400/422/3xx, so a future change cannot silently
diverge from the approved retry policy (Phase 2 adds no retry logic itself).

### 5.6 Response contracts

```rust
pub(crate) enum ProbeOutcome {
    Healthy { status: u16 },
    Unsupported { status: u16 },   // 404/405 on /health is non-fatal (discovery.rs:466)
}
```

`discover` returns the existing `Vec<ModelConfig>` unchanged.

### 5.8 `complete()` response contract (amendment 1)

Transport-level JSON handling is separated from provider-specific normalization. The transport always
knows what it received; it never claims a payload was normalized when the adapter could not decode it:

```rust
pub(crate) struct CompletionOutcome {
    pub(crate) decoded: DecodedCompletion,
    pub(crate) raw_body: Option<Vec<u8>>,   // Some only when the request asked for it (bounded)
}

pub(crate) enum DecodedCompletion {
    /// The adapter produced at least one normalized event.
    Normalized(GatewayOutcome),
    /// The adapter produced zero events for this body. The transport succeeded;
    /// provider normalization is unsupported for this payload shape (Phase 3).
    Unrecognized { detail: &'static str },
}
```

Rules:

- `DecodedCompletion::Unrecognized` is **not** an error and **not** a normalized response. A caller must
  not treat it as a parsed completion. `complete()` therefore returns
  `Result<CompletionOutcome, GatewayError>`.
- The raw body is retained only when the request sets `retain_raw_body = true` (default `false`) and is
  always capped by `max_complete_body_bytes`. With retention off, the bounded body is fed to the adapter
  and dropped.
- Real non-streaming provider payloads remain Phase 3 adapter work, and `GatewayOutcome` does not
  carry `text`, `reasoning`, `tool_calls`, or `opaque_blocks` until Phase 3. Inline provider errors
  (`NormalizedStreamEvent::Error`) are checked first and always return `Err(GatewayError::Inline(_))`.
  After that check, Phase 2 guards all four `ApiKind`s against reporting non-streaming bodies as
  `Normalized`:
  - `OpenAiChatCompletions`: any choice containing `message` returns `Unrecognized` unless `delta`
    is a JSON object with at least one non-empty recognized delta payload field (`content`,
    `reasoning_content`, `reasoning`, or `tool_calls`).
  - `GeminiGenerateContent`: any candidate with a non-empty `content.parts` array returns
    `Unrecognized` because `:generateContent` shares the streaming JSON shape and would otherwise
    drop content/tool calls silently.
  - `AnthropicMessages` and `OpenAiResponses`: non-streaming bodies (`type: "message"` / top-level
    `output`) produce zero adapter events and return `Unrecognized`.

### 5.7 `GatewayOutcome` — why the terminal result is not `GatewayStreamResult`

`GatewayStreamResult` (`transport/mod.rs:90`) carries `served_pricing`, `accepted_attempt`,
`fallback_notices`, `served_by`, plus accumulated `text`, `reasoning` and `tool_calls`. Those belong to
the **router and execution layer**, not to a single transport attempt:

- `served_pricing` / `accepted_attempt` / `fallback_notices` are produced by the retry-and-fallback loop
  in `transport/stream.rs`, which Phase 2 does not move;
- `text` / `reasoning` / `tool_calls` are accumulated by `transport/events.rs::process_events` and
  `finalize_tool_calls`, which are `pub(super)` and therefore unreachable from `gateway/client/`.

Rebuilding that accumulation inside the client would duplicate ~100 lines of usage merging, tool-call
argument assembly and finish handling (a permanent drift risk against `process_events`), and widening
`events.rs` visibility would change an existing module and make rollback stop being a pure source
delete. So Phase 2 returns a transport-level result instead:

```rust
pub(crate) struct GatewayOutcome {
    pub(crate) finish_reason: FinishReason,        // last Finish seen, default Stop
    pub(crate) usage: NormalizedUsage,             // merged via the public merge_from
    pub(crate) response_id: Option<String>,        // from ContinuationUpdate
    pub(crate) omitted_blocks: Vec<OmittedBlock>,  // copied from the compiled request
    pub(crate) bytes_received: u64,                // for diagnostics/tests
}
```

*(Superseded note: `GatewayOutcome.raw_body` from the original draft was removed; bounded raw bytes
for `complete()` live solely in `CompletionOutcome.raw_body` per §5.8 Amendment 1.)*

Every `NormalizedStreamEvent` still reaches the caller through the sink (or is folded by `complete()`), so
the Phase 4 execution layer keeps full fidelity and simply keeps using `process_events` on the client's
events. Phase 2 therefore adds no second accumulator and no `transport` visibility change.

---

## 6. Runtime: initialization, ownership, concurrency, shutdown, join

### 6.1 Startup

```text
GatewayRuntime::new()            (caller thread)
  ├─ build current_thread runtime (enable_io() + enable_time()) on the caller thread
  ├─ rt.handle().clone() → Handle (Send + Sync)
  ├─ std::thread::Builder::new()
  │      .name("openagent-gateway-rt".to_owned())
  │      .spawn(move || {
  │          rt.block_on(async move {
  │              let _ = shutdown_rx.await;
  │          });                                             // waits for shutdown signal
  │          drop(rt);                                     // drops on its own thread
  │          let _ = done_tx.send(());                     // sentinel
  │      })
  └─ store { handle, thread, done_rx, shutdown_tx } behind a Mutex<Option<..>>
```

The runtime is **owned by the thread closure**, not shared. Outside we keep only a `Handle` (for
spawning tasks) and the control channels. This makes shutdown deterministic and removes any dependency
on cross-thread `Runtime::shutdown_timeout` semantics (Assumption §3.2, validated by T-shutdown-1).

### 6.2 Shutdown

**State machine.**

| State | Meaning | Entered by |
| --- | --- | --- |
| `Running` | requests accepted, tasks may spawn | construction |
| `ShuttingDown` | no new requests; runtime token cancelled; draining | first `shutdown()` |
| `Stopped` | thread exited and joined | sentinel received + join |

- `Running → ShuttingDown` is a compare-and-swap on an `AtomicU8`; only one caller performs the
  transition.
- `ShuttingDown → Stopped` happens when the sentinel arrives and the join returns. The state is
  observable (`is_shutdown()` returns true for `ShuttingDown` and `Stopped`).

`shutdown(&self, timeout)`:

1. **Self-thread guard.** If the current thread **is** the runtime thread
   (`std::thread::current().id() == thread_id`), return `false` immediately — it must never join its own
   thread and must not block the runtime.
2. **Already stopped / CAS** `Running → ShuttingDown`. If `state == Stopped`, return `true`. Otherwise
   if already `ShuttingDown`, wait for the runtime thread to finish within `timeout` and return `true`
   once stopped (or `false` on timeout). This is idempotent and concurrent-safe: concurrent or repeated
   callers do not re-signal or join twice, and all observe `true` once the runtime thread has exited
   (matching T-shutdown-2 and `GatewayRuntime::shutdown`).
3. **Cancel everything.** Fire the runtime-wide `CancelToken` that every spawned request shares with its
   own token. Active requests observe `Cancelled` and drop their `Response`; queued requests stopped at
   the admission semaphore also observe `Cancelled` and never dispatch.
4. **Reject new work.** Any facade call after step 2 returns `Err(GatewayError::Shutdown)` before
   spawning a Task. `Handle::spawn` racing the shutdown is caught by the task observing the runtime token
   on its first poll.
5. **Signal** the shutdown oneshot. The runtime thread returns from `block_on`, drops the runtime (which
   cancels remaining tasks), sends the sentinel and exits.
6. **Bounded wait.** `done_rx.recv_timeout(timeout)`.
   - Sentinel received → set `Stopped`, `join()` (immediate, guaranteed terminated).
   - **Timeout → return `false` and never claim the thread terminated.** The runtime thread may still be
     alive; the caller does not join (Rust has no timed join) and can retry `shutdown` later. The
     spec does not promise that a timed-out shutdown kills the runtime thread.

Default shutdown timeout: 5 s. `GatewayClient` holds `Arc<GatewayRuntime>`; shutdown is callable at any
time from any non-runtime thread. Dropping the runtime's last `Arc` without calling `shutdown` triggers
`GatewayRuntime::drop`, which transitions state to `ShuttingDown`, cancels `runtime_cancel`, and
signals `shutdown_tx` non-blockingly (it does not block or join the runtime thread).

### 6.3 Concurrency

- One runtime thread multiplexes all in-flight requests, timers and channel sends. All blocking work
  happens on caller threads, never on the runtime thread (§8).
- The runtime thread is the only place Tokio context exists. Every request is a `tokio::spawn` on the
  `Handle`; `Handle::spawn` after shutdown returns a cancelled task, mapped to `GatewayError::Shutdown`.
- Connection pooling is the single `reqwest::Client`'s internal hyper pool (§11.1).

### 6.4 Re-entrancy protection

Every facade entry point calls:

```rust
if tokio::runtime::Handle::try_current().is_ok() {
    return Err(GatewayError::ReentrantCall);
}
```

This prevents the "Cannot start a runtime from within a runtime" panic in future `#[tokio::test]`
callers and guarantees that the GPUI executor (smol, not Tokio) and any Tokio future can never nest a
blocking wait inside a runtime.

**GPUI constraint (O1):** the facade blocks the calling thread. The GPUI **UI thread must never call
it**. The existing pattern — a dedicated worker thread (`apps/desktop/src/app/turn.rs:402`) that talks
to the UI through a channel — is the only supported call-site shape, and Phase 2 does not change it.
A doc-comment on each facade entry states this explicitly.

---

## 7. Bounded admission, semaphores, and memory budgets

### 7.1 `GatewayLimits` (`client/limits.rs`)

| Field | Default | Meaning |
| --- | --- | --- |
| `max_concurrent_requests` | 8 | execution-side semaphore slots (O3) |
| `max_queued_requests` | 32 | admission-side queue slots (O3) |
| `admission_timeout` | 30 s | max wait for both a queue slot and an execution slot |
| `event_channel_capacity` | 256 | bounded `mpsc` message count (D2) |
| `event_byte_budget` | 8 MiB | conservative per-stream buffered bytes across the stream's event channel (O4) |
| `aggregate_event_byte_budget` | 32 MiB | conservative client-wide byte budget shared across all active streams (O4) |
| `max_sse_line_bytes` | 1 MiB | per-line cap before `\n` (O4) |
| `max_sse_frame_bytes` | 4 MiB | per-frame cap across all `data:` lines (O4) |
| `max_sse_data_lines` | 4_096 | maximum `data:` lines permitted within a single SSE frame (O4) |
| `max_complete_body_bytes` | 8 MiB | non-streaming JSON body cap (O4) |
| `max_error_body_bytes` | 64 KiB | read cap on non-2xx bodies (O4) |
| `MAX_ERROR_BODY_TIMEOUT` | 5 s | constant capping total wait when draining a non-2xx HTTP error body (O4) |
| `connect_timeout` | 10 s (clamped 5–30 s) | per-connection |
| `first_byte_timeout` | 60 s | request start → response headers |
| `idle_timeout` | 180 s | per-chunk idle (transport liveness) |
| `overall_deadline` | `None` | optional, off by default (O5) |
| `shutdown_timeout` | 5 s | default for `GatewayRuntime::shutdown` |

All values live in one struct so a test can shrink them (for example a 200 ms idle timeout) without
patching constants. `GatewayLimits::default()` is the production configuration.

### 7.2 Two-stage admission

```text
acquire queue slot  ──(admission_timeout / cancel)──▶  acquire execution slot  ──▶  run request
      │                                                      │
      └─ timeout → Overloaded{..}                drop queue slot after the execution permit is held
```

- `slots = Semaphore(max_concurrent_requests)`, `queue = Semaphore(max_queued_requests)`.
- Waiting on either permit is raced against `admission_timeout` **and** the `CancelToken`, so a queued
  request is cancellable while it waits (O3).
- Exhausting the queue immediately (no free queue permit within the timeout) OR exceeding
  `admission_timeout` returns `GatewayError::Overloaded { max_concurrent, max_queued }`.
- **Deterministic release:** both permits are moved into the task scope and dropped when the task
  finishes — success, error, cancellation, panic-free early return, or shutdown. The permit is never
  stored in a struct that outlives the task, so a dropped task always releases it. Tests assert the
  semaphore's available permits return to `max_concurrent` after every outcome.

### 7.3 Ordering

Admission is acquired **inside** the task before the HTTP send; the caller's blocking portion only
waits on the terminal `oneshot`. Therefore an overloaded client never blocks a caller thread forever:
it fails at the deadline.

### 7.4 Event byte budget

The channel bounds the message count, not the bytes. A `ByteBudget` (`AtomicUsize` + `Notify`) bounds
the aggregate:

```text
producer:  budget.acquire(n).await   // n = event payload size; awaits when full
           event_tx.send((event, EventTicket{ bytes: n })).await
consumer:  sink(&event)              // runs to completion
           drop(ticket)              // releases n bytes
```

- An event larger than `event_byte_budget` fails with `GatewayError::Protocol` rather than deadlocking.
- `acquire` is raced against the `CancelToken` (§9), so a producer blocked on a full budget is still
  cancellable (D2).

**Budget ownership and release (amendment 4).**

| Situation | Bytes released by |
| --- | --- |
| sink returns normally | facade drops the `EventTicket` after `sink()` returns |
| sink panics | `EventTicket::drop` unwinds and releases |
| consumer drops the receiver | the queued `EventTicket`s drop with the channel, and the producer's pending `acquire` is dropped with the task |
| cancellation / shutdown | task drops its pending acquires; queued tickets drop with the channel |
| oversized event | never acquired; `Protocol` returned |

The ticket is the only owner of the charge, so no path can leak bytes. A streaming request never
accumulates the whole response: events leave through the bounded channel, and the only retained copy is
the optional `raw_body` in `CompletionOutcome`, which is capped and off by default (§5.8).

---

## 8. Caller-thread sink and terminal result ordering

### 8.1 Flow

```text
 caller thread (worker, never the GPUI UI thread)        runtime thread (current_thread Tokio)
 ─────────────────────────────────────────────────         ──────────────────────────────────
 stream(req, cancel, sink)
   ├─ re-entrancy check (§6.4)
   ├─ tokio::spawn(task) ──────────────────────────────▶  task:
   │                                                        ├─ admission (§7.2)
   │                                                        ├─ send + first-byte (§10)
   │                                                        ├─ chunk loop → decode (§11, §12)
   │                                                        │      budget.acquire → event_tx.send (await)
   │   ┌──── bounded mpsc::Receiver<GatewayEvent> ◀──────────┤      (backpressure on await)
   │   │                                                    └─ terminal_tx.send(Result)   [last]
   ├─ loop: rx.blocking_recv() → sink(&event)                 drop(event_tx)
   └─ await terminal oneshot → return Result<GatewayOutcome, GatewayError>
```

### 8.2 Ordering contract (O1)

1. Events are sent in wire order; the channel is FIFO; the sink observes them in that order.
2. The task **drops the event sender, then completes the terminal oneshot**. The caller drains until
   `blocking_recv()` returns `None`, and only then consumes the terminal result — so every buffered
   event is delivered before the caller sees success, error or cancellation.
3. The terminal result is delivered **exactly once** on success, error, cancellation and consumer
   disconnect (a single `oneshot::Sender`, consumed once, dropped on all paths).
4. If the terminal `oneshot` is lost (runtime shut down), the facade returns
   `GatewayError::Shutdown`, never panics and never hangs.
5. **No silent drops:** a failed `send().await` is either the consumer disconnecting
   (`GatewayError::SinkClosed`, request aborted) or a runtime shutdown (`GatewayError::Shutdown`). A
   full channel awaits; it never skips an event.

### 8.3 Backpressure and interruption (D2 / O1)

- When the sink is slow, the channel fills and the task blocks **in an await** — the runtime thread stays
  free for other requests.
- Cancellation during backpressure: the cancel future is polled in the same combinator as the
  `send().await` (§9.2), so a cancelled request leaves `Cancelled` even if the channel is full.
- Consumer disconnect: dropping the receiver makes `send().await` return `Err`; the task maps it to
  `SinkClosed`, drops the `Response` and exits.
- **Not promised:** immediate interruption of an arbitrary blocking synchronous callback. If the
  caller's `sink` itself blocks forever, the caller thread stays blocked — that is the caller's own
  behaviour and is documented, not worked around.

### 8.4 Never on the UI thread

`blocking_recv()` blocks the caller. Every facade entry point documents: "must be called from a
dedicated worker thread, never from the GPUI UI thread or any Tokio context." Phase 2 adds no UI code
and the existing worker-thread shape (`turn.rs:402`) is unchanged. The Phase 4 migration replaces the
16 ms unbounded `try_recv` pump with this bounded receiver.

---

## 9. Cancellation state machine and wakeup correctness

### 9.1 State

```rust
pub(crate) struct CancelToken(Arc<TokenState>);

struct WaitersState {
    next_id: u64,
    map: HashMap<u64, Waker>,
}

struct TokenState {
    flag: Arc<AtomicBool>,
    waiters: Mutex<WaitersState>,   // multi-waiter (amendment 2)
}
```

**Multi-waiter, not a single slot.** One `CancelToken` is shared by every await inside one request
(admission, send, chunk, channel send, budget acquire) and may also be shared across concurrent
requests (a session-level cancel). A single `Waker` slot would silently drop the previous waiter's
registration. Each `Cancelled` future therefore registers under a unique id and removes its entry on
`Drop`; `cancel()` drains the map and wakes every waiter. The map is bounded by the number of live
waiters, and dropping a future removes its own entry so a cancelled-then-dropped waiter cannot leak.

API: methods `cancel()`, `is_cancelled()`, and `cancelled(&self) -> Cancelled<'_>` (a
`Future`). `Cancelled` implements `Unpin` (no self-referential state).

For Phase 4 compatibility, a converter from `&Arc<AtomicBool>` to `CancelToken` shares the flag with
the existing `&Arc<AtomicBool>` (`session/freehand/turn/mod.rs:26`). **Contract:** the shared flag must be
flipped through `token.cancel()`, not a raw `AtomicBool::store`, or no waker is registered. Documented on
the converter; no production caller exists in Phase 2.

### 9.2 Wakeup protocol (D5)

```text
poll(self, cx):
  1  if flag.load(Acquire) { return Poll::Ready(()) }
  2  waiters.lock().insert(my_id, cx.waker().clone())
  3  if flag.load(Acquire) { return Poll::Ready(()) }   // re-check after registering
  4  return Poll::Pending

drop(self):
  1  waiters.lock().remove(&my_id)

cancel(&self):
  1  flag.store(true, Release)
  2  let all: Vec<Waker> = waiters.lock().drain().map(|(_, w)| w).collect()
  3  for w in all { w.wake() }
```

**Lost-wakeup proof.** There are two orderings. If `cancel()` runs before step 3's load, the poll sees
`true` and returns `Ready`. If it runs after, the waiter is already in the map and `cancel()` wakes it.
Insert-under-lock then re-check is what makes the two-waiter case safe as well: `cancel()` drains the whole
map under the same lock, so a waiter registering concurrently is either drained or observes the flag.
This is documented in the code so a later "simplification" does not reintroduce a single slot.

**Pinning.** `poll_fn` polls the inner future (`req.send()`, `resp.chunk()`, a channel/budget send, the
retry-free timer) after `std::pin::pin!`; no `unsafe` is required.

### 9.3 Combinator

A single helper drives every cancellable await:

```rust
poll_fn(|cx| {
    if token.poll_cancelled(cx).is_ready() { return Poll::Ready(Err(GatewayError::Cancelled)); }
    inner.as_mut().poll(cx)
})
```

Raced against: admission waits, the HTTP send (connect + first-byte), every `chunk()`, every
`event_tx.send()`, every `budget.acquire()`, the retry-free sleep (none in Phase 2) and the terminal send.

### 9.4 Cancellation state machine

```text
        ┌──────────┐  cancel() anywhere   ┌───────────┐
        │  Active  │ ───────────────────▶ │ Cancelled │
        └────┬─────┘                      └─────┬─────┘
             │ completes / errors                │
             ▼                                   ▼
        Terminal(Ok | Err)  ◀────────────  Terminal(Err(Cancelled))
```

- Cancellation is observed at the **next await point**. It never unwinds mid-decode; the current
  decoded event is delivered and the next loop iteration sees `Cancelled`.
- On cancellation the task drops the `Response` (releasing the hyper stream), sends
  `Err(GatewayError::Cancelled)` as the terminal result, and drops the sender.
- Cancellation after the terminal result is a no-op (the token is simply unused).

### 9.5 Why `poll_fn` and not `tokio::select!` (D5 verdict)

`poll_fn` is a ~25-line combinator with no proc macro. `tokio::select!` requires the `macros` feature,
which pulls `tokio-macros` into `Cargo.lock` — a new proc-macro compile unit on Windows. The wakeup
argument above is short enough to review directly, so the stated complexity threshold for switching to
`select!` is not met.

---

## 10. Timeout and deadline semantics

| Deadline | Stage boundary | Default | Enforced by |
| --- | --- | --- | --- |
| admission | caller queued before dispatch | 30 s | semaphore wait raced with timer + cancel (§7.2) |
| connect | TCP+TLS connect | 10 s (clamp 5–30) | `ClientBuilder::connect_timeout` |
| first byte | request dispatch → response headers | 60 s | `poll_fn` race between `send()` and a timer |
| idle | per chunk arrival | 180 s | re-armed timer raced against each `resp.chunk()` |
| overall | request start → task end (optional) | `None` | optional timer raced against the whole task |

### 10.1 Start points

- `first_byte_timeout` starts when the task leaves admission and dispatches the request.
- `idle_timeout` is armed **after** the response headers arrive and is re-armed on every received chunk.
- `overall_deadline`, when set, starts at task start (after admission) and covers everything.

### 10.2 Transport liveness ≠ generation progress (O5)

`idle_timeout` measures **transport** liveness: any chunk — including an SSE `: keepalive` comment or a
blank line — re-arms it. That is deliberate: a provider that keeps the connection alive must not be
killed. It also means a keepalive-only stream can live indefinitely, which is why:

- `idle_timeout` is not the only bound — `overall_deadline` exists for callers that need one, and
- Phase 4 wires `AppSettings.turn_timeout_secs` into `overall_deadline`, not into `idle_timeout`.

The client does not attempt to distinguish "keepalive" from "progress" strictly: it reports transport
liveness only. `NormalizedStreamEvent::TextDelta`/`ReasoningDelta` arrival is what a caller would use for
generation progress, and that decision belongs to the harness, not the transport.

### 10.3 Timeout classification

A timer that fires yields `GatewayError::Timeout(stage)`. The stage is `Connect`, `FirstByte`, `Idle`,
`Admission` or `Overall`. `Timeout(Admission)` is mapped to `Overloaded` instead (a full client is an
overload, not a slow provider), so callers see one admission error class.

---

## 11. Shared transport with separate decode paths

### 11.1 The one shared HTTP client

`GatewayClient` builds exactly one `reqwest::Client` at construction:

```rust
Client::builder()
    .connect_timeout(limits.connect_timeout)
    .redirect(reqwest::redirect::Policy::none())   // Phase 1 invariant
    .retry(reqwest::retry::never())                // Phase 1 invariant (spec §6)
    .build()?
```

- One pool shared by `complete`, `stream`, `discover` and `probe` (and, later, concurrent turns and
  subagents).
- `read_timeout` is **not** set: the idle deadline is per-request (§10), and two competing timers would
  make the behaviour untestable.
- `.timeout(...)` (total) is never set.
- `rustls-tls` is already the workspace backend; no new TLS stack is pulled in.

### 11.2 Shared request path

`client/http.rs` owns, for both `complete` and `stream`:

1. `validate_gateway_endpoint(&req.target.base_url, req.source_kind)` and the auth-mode compatibility
   check (§13.2) — **before** anything touches the network or a credential header.
2. `apply_auth_async(|key| req.credential, req.target.auth_mode, &req.target.base_url)` (new sibling of
   the blocking `apply_auth`, §13.1).
3. The compiled request headers from `CompiledProviderRequest.headers` and the JSON body.
4. The `send()` → status classification → error mapping (§5.5).
5. Redirect rejection: `status.is_redirection()` is checked **before** `is_success()` and yields
   `GatewayError::Redirect(status)`; the redirected target is never contacted.
6. Bounded read of a non-2xx body (`max_error_body_bytes`, excerpt 400 chars) → `GatewayError::Status`.
7. Optional `overall_deadline` wrapping.

### 11.3 Separate decode paths

| Mode | Body handling | Terminal |
| --- | --- | --- |
| `DecodeMode::Complete` | read at most `max_complete_body_bytes`, then one semantic decode | `CompletionOutcome` (with optional `raw_body`) |
| `DecodeMode::Stream` | incremental: `Utf8Carryover` → `BoundedSse` → `SseDecoder` → `ProviderAdapter::decode_sse_frame` | `GatewayOutcome` |

**Semantic decoding stays with the adapters.** Both paths call
`ProviderAdapter::decode_sse_frame(target, event_name, data)`. Phase 2 writes no provider-specific
parsing and inherits whatever Phase 3 corrects in the adapters. The client owns framing (bytes → frames
→ semantic events) and nothing else.

**Scope of `complete()` in Phase 2 (explicit).** `ProviderAdapter::decode_sse_frame` decodes the
*streaming delta shape*: `openai_chat::decode_sse_json` reads `choice.delta` (falling back to `choice`)
and looks for `content`/`tool_calls` there, and `GatewayOutcome` has no fields for text, reasoning,
tool calls, or opaque blocks. After inspecting for inline provider errors (`NormalizedStreamEvent::Error`),
`run_complete` guards all four `ApiKind`s against reporting non-streaming bodies as `Normalized`:
OpenAI Chat `choices[].message` (unless `delta` contains a non-empty recognized delta payload field)
and Gemini `candidates[].content.parts` (non-empty) return `DecodedCompletion::Unrecognized`;
Anthropic and OpenAI Responses non-streaming payloads already decode to zero events and return
`DecodedCompletion::Unrecognized`. Phase 2 therefore guarantees `complete()` parity only for a
**single JSON payload in the streaming delta shape** (what a single-frame SSE stream decodes to).
Real non-streaming provider payloads and full content/tool-call accumulation belong to Phase 3 —
T-decode-1 asserts the delta shape, and the limitation is written next to the `DecodeMode::Complete`
branch so no later phase assumes more.

### 11.4 Why this is not over-abstraction

The shared surface is exactly the list in §11.2 — all of it is byte-identical between `complete` and
`stream` in the existing blocking code. The only difference is how the body is consumed, which is the
`DecodeMode` branch. No trait object, no generic transport, no provider dispatch in the client.

---

## 12. UTF-8, SSE framing, malformed input, resource limits

### 12.1 `Utf8Carryover`

```text
push(bytes) -> &str (valid prefix), carrying 0..3 trailing bytes of an incomplete sequence
finish()    -> &str (replacement U+FFFD for an incomplete tail)
```

Rules:
- `std::str::from_utf8` error with `error_len() == None` → incomplete tail → carry over.
- `error_len() == Some(n)` → malformed sequence → emit U+FFFD for those `n` bytes and continue (lossy,
  never panics, never loops).
- State is a `[u8; 4]` + length; no allocation per chunk.

### 12.2 `BoundedSse` (wraps the existing `SseDecoder`)

- Feeds `Utf8Carryover` output into `SseDecoder::push_chunk` (unchanged, `gateway/sse.rs:31`).
- Tracks `line_bytes` (bytes since the last `\n`) and `frame_bytes` (bytes across the current frame's
  `data:` lines). A cap breach returns `GatewayError::Protocol` and closes the stream.
- Defaults: `max_sse_line_bytes = 1 MiB`, `max_sse_frame_bytes = 4 MiB` (O4, configurable via
  `GatewayLimits`).
- A comment-only chunk (`: keepalive`) counts as a received chunk for the idle deadline and produces no
  frame.

### 12.3 Malformed input matrix

| Input | Outcome |
| --- | --- |
| incomplete UTF-8 across chunk boundary | carried over, decoded correctly (T-utf8-1) |
| invalid UTF-8 bytes | U+FFFD replacement, parsing continues (T-utf8-2) |
| line longer than `max_sse_line_bytes` | `GatewayError::Protocol`, stream closed (T-sse-1) |
| frame larger than `max_sse_frame_bytes` | `GatewayError::Protocol`, stream closed (T-sse-2) |
| invalid JSON in a frame | frame ignored (existing `ProviderAdapter::decode_sse_frame` behaviour: returns an empty vec) — unchanged |
| `[DONE]` frame | existing `FinishReason::Stop` mapping, unchanged |
| `complete()` body > `max_complete_body_bytes` | `GatewayError::Protocol` (T-body-1) |
| HTTP error body > `max_error_body_bytes` | truncated read, excerpt capped at 400 chars (T-body-2) |
| response ends without a terminal frame | terminal result still delivered exactly once; `finish_reason` remains the default, as today |

### 12.4 Resource limits summary

Every bounded resource has one constant in `GatewayLimits` (§7.1): the event queue is bounded by count
and bytes, every response body by read cap, every SSE line and frame by byte cap, and every wait by a
timeout. There is no unbounded `Vec`, `String`, channel or wait on the request path.

---

## 13. Phase 1 security invariant preservation

### 13.1 Shared auth policy (D4)

Extract two pure functions used by **both** the blocking and the async path:

```rust
fn auth_header(mode: AuthHeaderMode, key: &str) -> Option<(&'static str, String)>
fn openrouter_extra_headers(base_url: &str) -> Vec<(&'static str, &'static str)>
```

- `apply_auth` (`config/agent/http.rs:206`) keeps its exact signature and call sites, but its body
  delegates to the two helpers.
- `apply_auth_async` (new, `client/http.rs`) builds the same headers on `reqwest::RequestBuilder`.
- Both helpers are unit-tested (five `AuthHeaderMode` arms + the OpenRouter header pair + the
  loopback/HTTPS gate of `host_matches_domain`).
- No builder-trait generification of `apply_auth`: the live blocking path is not refactored.

### 13.2 Invariants enforced before credential attachment or network I/O

1. `parse_endpoint_url` — rejects non-`http`/`https` schemes, embedded userinfo, missing hosts.
2. `validate_gateway_endpoint(base_url, source_kind)` — remote self-hosted gateways require `https://`.
3. **Auth-mode compatibility (O2):** `BifrostVirtualKey` is refused unless
   `source_kind == SelfHostedGateway` **and** `is_loopback_endpoint(base_url)` (or the URL is `https://`).
   `ApiKeyHeader` / `GoogleApiKeyHeader` / `Bearer` are allowed for their intended `api_kind`s.
4. **No credential is attached before 1–3 pass.** A rejected request never constructs a header.
5. Redirects are disabled at the client level; a 3xx is `GatewayError::Redirect` and the body is never
   read past the cap.
6. Every resolved credential is registered with `register_redaction_value()` (existing mechanism in
   `config/secrets`) and every error string passes through `redact_secrets` at construction.
7. `Credential` and `BearerToken` both have redacted `Debug`; no `Display` on either.
8. The client never reads env vars, the keychain, or any file — it only receives an already-resolved
   credential and enforces the binding above. Phase 1's loopback-only `BIFROST_VIRTUAL_KEY` fallback
   stays exactly where it is (the resolver).

### 13.3 Credential non-disclosure (amendment 6)

`Credential` and `BearerToken` must not expose secrets through any of: `Debug`, `Display`,
`Serialize`/`Deserialize`, `Clone`-derived diagnostics, panic messages, error text, or logs.

- `Credential`: `Debug` prints `Credential(***)`; **no** `Display`; **no** `Serialize` derive.
- Errors are constructed from `redact_secrets` output; a test (T-err-2) asserts a canary token never
  appears in `format!("{err:?}")` or `format!("{err}")`.
- No `unwrap`/`expect`/`panic!` on any path that could include a header value (workspace lints already
  forbid them; the client adds no `unsafe` and no `panic!`).
- `apply_auth_async` never logs headers.

### 13.4 What Phase 2 does not change

`config/agent/http.rs` keeps `build_client` / `build_stream_client` and every existing call site;
`gateway/transport/*`, `gateway/discovery.rs`, `turn/stream/*`, `mcp/http.rs` and `apps/desktop` are
untouched. The only diff in an existing file is the two extracted pure helpers.

---

## 14. Test plan (deterministic, Windows-friendly)

All tests live under `gateway/tests/client.rs`, using a shared `gateway/tests/mock_http.rs` fixture: a
`std::net::TcpListener` on `127.0.0.1:0` that scripts responses **and** reports milestones
(`headers_sent`, `frames_sent(n)`, `connection_closed`) over a `std::sync::mpsc` channel, so every
cancellation test cancels **at a stage** instead of sleeping (F13).

### 14.1 Contract tests

- **T-err-1** `GatewayError::is_retryable()` agrees with `router::classify_http_failure` +
  `decide_after_failure` for 401/403/404/410/429/500/503/400/422/302.
- **T-err-2** every variant's message is secret-free after `redact_secrets` (canary token).
- **T-err-3** error body excerpt is capped at 400 chars; a >64 KiB error body does not allocate past the
  read cap.
- **T-endpoint-1** `validate_gateway_endpoint` accept/reject parity between the blocking path and the
  client: http loopback, https remote, http remote, userinfo URL, non-http scheme.
- **T-auth-1** `auth_header` table for all five `AuthHeaderMode` arms; `apply_auth_async` produces
  byte-identical headers to `apply_auth` for the same inputs.
- **T-auth-2** `BifrostVirtualKey` over remote plaintext is `GatewayError::Endpoint` and the mock never
  receives a request.
- **T-redirect-1** a 302 yields `GatewayError::Redirect`; the mock's second listener receives **no**
  connection and no auth header.

### 14.2 Protocol tests

- **T-utf8-1** every multi-byte codepoint split at every byte boundary round-trips.
- **T-utf8-2** invalid bytes become U+FFFD and decoding continues.
- **T-sse-1** a line > `max_sse_line_bytes` → `Protocol` (T-sse-2 frame cap likewise).
- **T-sse-3** CRLF/LF, `: keepalive`, `event:`, multi-line `data:` across arbitrary chunk boundaries.
- **T-body-1** `complete()` body over the cap → `Protocol`.
- **T-decode-1** `complete()` and `stream()` produce identical `GatewayOutcome` (finish reason, usage,
  response id) for the same logical response encoded in the streaming delta shape (json body vs a single
  SSE frame). A production non-streaming payload is explicitly out of scope (see §11.3).

### 14.3 Concurrency and admission tests

- **T-conc-1** 8 concurrent `stream` calls on one client all complete; the mock sees ≤ 8 TCP connections.
- **T-adm-1** with `max_concurrent = 2`, a third request queues and completes; permits return to 2.
- **T-adm-2** `max_queued = 1` and a fourth request → `Overloaded { .. }` within the admission timeout.
- **T-adm-3** a request cancelled while queued returns `Cancelled` and never reaches the mock.
- **T-adm-4** every exit path (success, error, cancel, disconnect) restores the available permits.
- **T-chan-1** a stalled consumer fills the channel to capacity 256; max observed queue depth is exactly
  256, no event is dropped, and a second concurrent request still makes progress (proves the runtime is
  not blocked — O1/D2).
- **T-chan-2** an event larger than `event_byte_budget` → `Protocol`, no deadlock.

### 14.4 Cancellation tests

- **T-cancel-1** cancel while connecting (listener accepts, never responds).
- **T-cancel-2** cancel during first-byte wait (headers delayed).
- **T-cancel-3** cancel mid-stream after N frames (barrier); `emitted_any_output` semantics preserved;
  terminal result is `Cancelled` exactly once.
- **T-cancel-4** cancel while blocked on a full event channel.
- **T-cancel-5** the mock observes the connection close within a bounded window (records the measured
  latency; no claim of instant FIN/RST).
- **T-cancel-6** 1 000-iteration lost-wakeup stress: cancel from a second thread at 1 µs intervals
  against a pending future; every iteration resolves.
- **T-cancel-7** dropping the receiver mid-stream yields `SinkClosed` on the task and stops reads.

### 14.5 Shutdown tests

- **T-shutdown-1** `shutdown(timeout)` with an in-flight stream returns `true` within the bound and the
  caller observes `Shutdown`/`Cancelled`.
- **T-shutdown-2** `shutdown` twice returns `true` both times; concurrent `shutdown` calls from two
  threads are both `true`.
- **T-shutdown-3** `shutdown` from the runtime thread itself returns `false` and does not deadlock.
- **T-shutdown-4** a request submitted after shutdown returns `GatewayError::Shutdown`.
- **T-reentrant-1** calling any facade entry point from inside a Tokio runtime returns
  `GatewayError::ReentrantCall` instead of panicking.

---

## 15. Live Bifrost verification and Windows build-delta measurement

### 15.1 Non-destructive live Bifrost test

`#[ignore]` test, run only with `OPENAGENT_LIVE_GATEWAY=1`:

- Target `http://127.0.0.1:8080/v1` (`SelfHostedGateway`, `AuthHeaderMode::BifrostVirtualKey`), credential
  read from the environment at run time only — never hardcoded, never persisted.
- Assertions: `probe` → 200 (`Healthy`); `discover` → more than zero models; one `complete` against a
  tiny prompt; one `stream` cancelled after two frames (using the milestone barrier, not a sleep).
- Read-only: no model writes, no config mutation, no container change. Skipped by default in CI.
- Must work with the existing Kiri `openagent-bifrost` container untouched.

### 15.2 Windows build-delta measurement (D1)

Recorded, not asserted:

1. `cargo tree -p openagent-runtime -i tokio --offline` before and after — versions unchanged.
2. `grep 'name = "tokio-macros"' Cargo.lock` must still return nothing (no proc-macro added).
3. Clean build wall time + peak working set for `cargo build -p openagent-runtime` before and after;
   record both numbers.
4. Incremental build wall time for a one-line comment change in `client/mod.rs`.
5. `cargo test -j 1 --workspace -- --test-threads=1`, `cargo clippy -j 1 --workspace --all-targets -- -D warnings`,
   `cargo fmt --all -- --check`, `node scripts/guardrails/run.mjs` — all green.
6. T-cancel-5 records the observed Windows loopback close latency.

---

## 16. Acceptance criteria

**Build**

- AC-1 `Cargo.lock` changes only the existing `tokio` entry (feature footprint); no new package.
- AC-2 `tokio-macros` is still absent from `Cargo.lock`.
- AC-3 the §15.2 measurements are recorded in the plan/commit body.

**Correctness**

- AC-4 T-err-1 passes (error taxonomy matches the approved retry policy).
- AC-5 T-utf8-1/2, T-sse-1/2/3, T-body-1, T-decode-1 pass.
- AC-6 T-redirect-1 passes: a 3xx never contacts the target and never forwards a credential.

**Concurrency / cancellation / shutdown**

- AC-7 T-conc-1 and T-adm-1..4 pass; permits always released.
- AC-8 T-chan-1 proves the runtime is not blocked by a slow consumer.
- AC-9 T-cancel-1..7 and T-shutdown-1..4 pass; T-cancel-6 runs 1 000 iterations.
- AC-10 T-reentrant-1 passes (no nested-runtime panic).

**Compatibility**

- AC-11 no public item of `gateway::transport`, `gateway::sse`, or `config::agent::http` changes
  signature or behaviour; all existing gateway tests pass unmodified.
- AC-12 no file under `crates/openagent-runtime/src/session/`, `apps/desktop/src/`,
  `crates/openagent-runtime/src/mcp/`, `crates/openagent-protocol/` or `features/` is modified.
- AC-13 every new item is `pub(crate)`; `cargo doc` shows no new public items.
- AC-14 the live Bifrost test passes when explicitly enabled and is skipped by default.

---

## 17. Rollback boundaries

- **Full rollback is a source delete.** Phase 2 touches no production execution path, so reverting is:
  delete `crates/openagent-runtime/src/gateway/client/` and `gateway/tests/{mock_http,client}.rs`,
  restore `apply_auth`'s body, and drop the `tokio` line from `crates/openagent-runtime/Cargo.toml`.
  No database, credential, config or transcript migration exists to undo.
- **Partial rollback is safe**: any single test file or helper can be removed without affecting the rest,
  because nothing outside `gateway/client/` depends on it.
- **Feature-disable without delete**: if the `tokio` feature line must be reverted, only the client module
  stops compiling; no other crate uses Tokio directly.
- **No runtime flag is needed** (nothing is wired).

---

## 18. Alternatives considered where uncertainty remains

| # | Uncertainty | Chosen | Alternative | Why the chosen one wins |
| --- | --- | --- | --- | --- |
| A1 | How to stop the runtime | Thread owns the runtime; shutdown signal → `block_on` returns → runtime dropped on its own thread → bounded `join` (§6.1–6.2) | Call `Runtime::shutdown_timeout` from the caller thread | Removes any doubt about cross-thread `Runtime` drop on a current-thread runtime, and makes the join observable with a sentinel |
| A2 | Idle deadline enforcement | Re-arm a timer in the read loop, raced against `chunk()` | Set `ClientBuilder::read_timeout` | Per-request control, testable with 200 ms limits in tests, and no second competing timer |
| A3 | Event memory bound | Explicit `ByteBudget` in addition to the message count cap | Rely on count × max-frame-size (≈ 1 GiB worst case) | Bounded memory must be derivable, not incidental |
| A4 | `complete()` body decode | Reuse `ProviderAdapter::decode_sse_frame` over the whole JSON body | Write a second non-stream decoder | Preserves adapter ownership and guarantees parity when Phase 3 fixes adapters |
| A5 | Cancellation primitive | `poll_fn` + waker slot | `tokio::select!` | No `macros` feature, no `tokio-macros` in the lock, ~25 reviewable lines (D5) |
| A6 | Request admission bound | Two semaphores (execution + queue) | One semaphore with an unbounded waiter list | Bounded admission capacity is required by O3 |
| A7 | Terminal result type | Transport-level `GatewayOutcome` (§5.7) | Re-accumulate a full `GatewayStreamResult` inside the client | Re-accumulating duplicates `process_events`/`finalize_tool_calls` (~100 lines, permanent drift risk) or widens `transport/events.rs` visibility, which would break "no signature change in `gateway::transport`" (AC-11) and pure-source-delete rollback |

---

## 19. Roadmap preservation and Phase 4 carry-forward

| Phase | Content | Phase 2 effect |
| --- | --- | --- |
| 1 | Self-hosted Bifrost, endpoint binding, redirect protection | Closed; untouched except the two extracted pure auth helpers |
| 2 | **Async gateway foundations** | This specification; strictly additive |
| 3 | Provider adapter correctness (`gemini`, `anthropic`, `openai_chat`, `openai_responses`, `convert.rs`) | Not touched |
| 4 | Main agent, subagent and UI event-pump migration; **deferred transcript fidelity regression fix** | Not touched; the GPUI pump migration is explicitly deferred here by D2 |
| 5 | Not detailed in the supplied inputs | Not started |
| 6 | Legacy execution retirement after proven parity | Not started |
| 7 | Not detailed in the supplied inputs | Not started |
| 8 | Not detailed in the supplied inputs | Not started |

**Mandatory Phase 4 regression requirement (carried forward, not Phase 2 work).**
In `crates/openagent-runtime/src/session/freehand/turn/tool/batch.rs`, the assistant `tool_calls` message
is persisted before the batch runs (line ~325) while per-call results accumulate in `deferred_results`
(line 73). Cancellation at lines 105/245/278 calls `emit_batch_cancel` (line 390), which returns
`BatchOutcome::Stop` without running the persist loop (line 347). The next turn's transcript repair
(`transcript/init.rs:29,110` → `repair_dangling_tool_calls`, `transcript/repair.rs:10`) then inserts
`INTERRUPTED_TOOL_RESULT` (`freehand/mod.rs:109`) for every pending id — replacing completed or denied
results. Phase 4 must persist the already-computed `deferred_results` and synthesize interrupted results
only for unexecuted calls; a regression test must prove a completed/denied result survives cancellation
byte-for-byte.

---

## 20. References and document maintenance

### 20.1 Documents

- Approved design: [`2026-12-25-openagent-llm-gateway-design.md`](2026-12-25-openagent-llm-gateway-design.md)
- Phase 1 plan: [`../plans/2026-12-25-phase-1-self-hosted-bifrost.md`](../plans/2026-12-25-phase-1-self-hosted-bifrost.md)
- Investigation: [`2026-12-26-phase-2-async-gateway-foundations-investigation.md`](2026-12-26-phase-2-async-gateway-foundations-investigation.md)
- Engineering review: [`2026-12-26-phase-2-eng-review.md`](2026-12-26-phase-2-eng-review.md)

### 20.2 Consistency amendment (O6)

The investigation document is amended with a short errata section at its end that records, in place, the
five corrections (F1–F5) and the accepted O1–O6 decisions, so its original findings and history stay
readable. This specification is authoritative where the two differ.

---

## 21. What is left to the builder

Not decided here, to be settled during implementation planning:

- Exact test module layout inside `gateway/tests/client.rs` (splitting if it passes the file-size
  guardrail).
- Whether `GatewayLimits` is a builder struct or a plain struct with `Default`.
- Whether `ByteBudget` lives in `admission.rs` or its own file.
- The precise wording of the `pub(crate)` doc comments (they must name the thread-boundary constraint).
- The measurement command wrappers for §15.2 on this Windows host.


---

## 22. Amendment record (post-approval, 2026-12-26)

| # | Amendment | Where applied |
| --- | --- | --- |
| 1 | `complete()` returns `CompletionOutcome` with `DecodedCompletion::Normalized` / `Unrecognized` and an optional bounded raw body; unsupported non-streaming payloads are never reported as normalized | §5.8, §5.2 |
| 2 | `CancelToken` is multi-waiter (`HashMap<u64, Waker>`, unique id per waiter, removal on `Drop`, drain-and-wake-all on cancel) | §9.1, §9.2 |
| 3 | Explicit shutdown state machine (`Running → ShuttingDown → Stopped`), rejection of new work, cancellation of active and queued requests, and a timed-out shutdown that never claims thread termination | §6.2 |
| 4 | `retain_raw_body` is optional and bounded (default off); byte-budget ownership and release enumerated for every exit path | §5.8, §7.4 |
| 5 | Unused `pub(crate)` foundation modules: narrow, temporary, documented exception instead of broad `dead_code` suppression (§23) | §23 |
| 6 | Credential non-disclosure across Debug/Display/Serialize/panic/error/log | §13.3 |
| 7 | Exact Tokio/reqwest feature verification by Cargo feature inspection and real compilation before any claim | §15.2, §23.2 |

---

## 23. Strict verification compatibility (amendment 5)

### 23.1 Unused `pub(crate)` foundation

Phase 2 adds `pub(crate)` items with **no production caller** until Phase 4. Rust's `dead_code` lint
fires on the lib target (`cargo build`), and the workspace builds with `-D warnings` in CI.

Options considered and rejected:

- **Broad `#![allow(dead_code)]`** in `gateway/client/mod.rs` — hides genuinely dead code later.
- **Weakened workspace lint settings** — forbidden by AGENTS.md.
- **Artificial production call sites** — violates the strictly additive boundary.
- **Integration before Phase 4** — out of scope.

**Accepted approach:** on the `mod client;` declaration in `gateway/mod.rs` only, add
`#[allow(dead_code)]` together with a comment naming Phase 4 as the removal point and the specific
consumers (main-agent turn, subagent wave, discovery, UI event pump). No other file gets the lint
suppression. Because the attribute is on the module declaration, removing it in Phase 4 is a single line
change and cannot silently mask dead code elsewhere.

Tests in `gateway/tests/client.rs` exercise every item, so `cargo test` proves the code is used even
while the lib build suppresses the warning.

### 23.2 Dependency feature verification (amendment 7)

Before any claim is made, and before the implementation is considered complete:

1. Inspect the resolved features actually compiled: `cargo tree -p openagent-runtime -e features -i tokio`.
2. Compile with the minimal feature set `["rt", "time", "sync"]` and confirm it builds on this Windows
   host.
3. Confirm `tokio-macros` is still absent from `Cargo.lock`.
4. Record the clean/incremental build delta and peak working set (§15.2).
5. Only then state the dependency impact in the commit/report; no assumption may be written as a result.

---

## 24. Build measurements and verification evidence

Measured on Windows (MSVC toolchain) with the uncommitted repository profile overrides in
[`Cargo.toml`](../../../Cargo.toml):

- `[profile.dev]` (inherited by `[profile.test]`):
  - `debug = "line-tables-only"`
  - `incremental = false`
  - `[profile.dev.package."*"] debug = 0`
  - `[profile.dev.build-override] debug = 0`
- `[profile.release]` (inherited by `[profile.bench]`):
  - `debug = "none"`
  - `lto = "thin"`
  - `strip = "symbols"`
  - `[profile.release.build-override] debug = 0`

Methodology: single-threaded Cargo compilation (`-j 1`), crate-scoped clean rebuild via
`cargo clean -p openagent-runtime` followed by `cargo build -j 1 -p openagent-runtime` with 50 ms
`PeakWorkingSet64` polling. Because the dirty `[profile.dev]` and `[profile.release]` overrides remain
in the working tree, absolute timings and peak working sets reflect those overrides rather than stock
Cargo defaults.

### 24.1 Directly measured in Batch R5

| Measurement | Command / scope | Result |
| --- | --- | --- |
| Direct `tokio` feature set | `cargo tree -p openagent-runtime -e features -i tokio --offline` | Direct: `rt`, `time`, `sync` (`default-features = false`); transitive via `reqwest`/`hyper`: `bytes`, `io-util`, `libc`, `mio`, `net`, `socket2`, `windows-sys` |
| `tokio-macros` presence | Search `Cargo.lock` for `name = "tokio-macros"` | `ABSENT` |
| Crate-only clean rebuild (`openagent-runtime`) | `cargo clean -p openagent-runtime` (removed 80 files, `287.8 MiB`) then `cargo build -j 1 -p openagent-runtime` with 50 ms `PeakWorkingSet64` polling | Wall time `27.194s`, Cargo `26.93s`, `cargo.exe` peak WS `28.60 MiB`, `rustc.exe` peak WS `570.43 MiB` |
| Phase 2 test suite | `cargo test -j 1 -p openagent-runtime gateway::tests::client -- --test-threads=1` | `111 passed; 0 failed; 1 ignored` (`3.65s` execution, `37.20s` compile) |
| Clippy | `cargo clippy -j 1 -p openagent-runtime --all-targets -- -D warnings` | Clean (`14.82s`) |
| Formatting | `cargo fmt --all -- --check` | Clean |

### 24.2 Previously reported Task 1 & Task 2 measurements (not newly reproduced)

The following Task 1 build-delta numbers are **previously reported measurements (not newly reproduced in
this session; original raw stdout/log artifacts unavailable)**:

| Measurement | Previously reported wall time | Previously reported peak WS |
| --- | --- | --- |
| Baseline clean (`openagent-runtime`) | `18.34s` | `611.3 MB` |
| After clean (`openagent-runtime`) | `16.07s` | `607.4 MB` |
| Baseline no-op (`openagent-runtime`) | `0.69s` | `94.6 MB` |
| After no-op (`openagent-runtime`) | `0.71s` | `94.7 MB` |

- A prior Task 2 report also recorded an incremental build of `17.116s` wall time (Cargo `16.92s`,
  `cargo.exe` peak WS `29.09 MiB`, `rustc.exe` peak WS `539.97 MiB`) and a clean rebuild of `16.26s`,
  not previously committed into repository docs.
- Because the original raw stdout/log artifacts for Task 1 were not archived in git or docs, no
  independently verified pre/post clean-build delta claim is made here.

### 24.3 Isolated pre-Task-1 shell cancellation baseline comparison

To check `freehand::tests::host_shell_cancel_aborts_hanging_command` non-destructively against `HEAD` (`0c849f0`, prior to Task 1 and prior to the uncommitted modularization refactors), `git archive --format=zip 0c849f0` was extracted to a temporary scratch folder outside the repository and run with an isolated `CARGO_TARGET_DIR` (removed immediately afterwards):

- Command: `cargo test -j 1 -p openagent-runtime host_shell_cancel_aborts_hanging_command -- --test-threads=1 --nocapture`
- Result: `test freehand::tests::host_shell_cancel_aborts_hanging_command ... ok` (`1 passed; 0 failed; 354 filtered out; finished in 1.93s`; fresh archive build `4m 05s`).
- Verdict: **inconclusive**. The test passed at `0c849f0`, so any previously reported failure cannot be claimed as proven pre-existing.

### 24.4 Live Bifrost smoke test status and preserved deferred requirements

- `BIFROST_VIRTUAL_KEY` and `OPENAGENT_LIVE_GATEWAY` were both unset during Batch R5 verification; `live_bifrost_probe_discover_and_cancel_stream` remained `ignored` and was not executed against a live authenticated Bifrost instance.
- `live_bifrost_probe_discover_and_cancel_stream` checks `BIFROST_BASE_URL` loopback containment strictly before reading `BIFROST_VIRTUAL_KEY`.
- **Preserved Phase 3 and Phase 4 deferred requirements:**
  - Temporary `#[allow(dead_code)]` on `pub(crate) mod client;` in `crates/openagent-runtime/src/gateway/mod.rs:9` (remove in Phase 4 when production consumers wire in).
  - `session/freehand/turn/tool/batch.rs` transcript-fidelity fix (§19): persist completed/denied `deferred_results` before cancellation returns `BatchOutcome::Stop`.
  - Phase 3 non-streaming `complete()` decoders for all four `ApiKind`s (Phase 2 `complete()` intentionally returns `DecodedCompletion::Unrecognized` for non-streaming shapes).
  - Legacy blocking `apply_auth` (`config/agent/http.rs`) stays untouched until Phase 6 retirement.
  - `ManagedBackend` `/health` auth divergence (`discovery.rs` attaches auth on `ManagedBackend` `/health`, whereas `GatewayClient::probe` deliberately omits credentials on `/health`).

