# Phase 2 Engineering Architecture Review — Async GatewayClient Foundations

> **Reviewer:** plan-eng-review (degraded mode: gstack skill sections absent; review structure applied from the skill body)
> **Date:** 2026-12-26
> **Target:** [`2026-12-26-phase-2-async-gateway-foundations-investigation.md`](2026-12-26-phase-2-async-gateway-foundations-investigation.md)
> **Approved inputs applied:** D1–D6 from the user's decision message (see §1)
> **Scope:** read-only review. No application source, `Cargo.toml`, `Cargo.lock`, Docker configuration,
> credentials, or user data modified.

---

## 1. Decisions already applied (D1–D6)

| ID | Decision | Effect on this review |
| --- | --- | --- |
| D1 | Measure Tokio feature build delta (clean + incremental, peak memory, dependency changes, Windows constraints) | §9 turns the investigation's "unverified" note into a measurement obligation with explicit commands |
| D2 | Bounded event channels with **await backpressure**; never silently drop events; cancel and consumer disconnect must interrupt blocked producers; GPUI pump migration deferred to Phase 4 | **Conflicts with the proposed sync callback** — see F1 (blocking) |
| D3 | Share request preparation, auth, HTTP transport, pooling, cancellation, deadlines and typed errors between `complete()` and `stream()`; separate JSON and incremental SSE decoding; preserve adapter contracts | §10 clarifies the exact share boundary |
| D4 | Introduce `apply_auth_async`; evaluate sharing pure auth policy/header construction | F10 gives the concrete extraction |
| D5 | Prefer `std::future::poll_fn` if it is minimal, correct and maintainable; explicitly review waker registration, lost wakeups, pinning, cancellation races, backpressure, shutdown; use `select!` only if warranted | F6 gives a verdict with the correctness argument |
| D6 | Keep `GatewayClient` and supporting interfaces `pub(crate)` | Applied; removes any public-API commitment in Phase 2 |

---

## 2. Scope Challenge (mandatory)

**Is this the smallest change that unblocks Phase 3?** Yes, with two corrections.

1. The investigation lists seven new files. F1 collapses it to six functional pieces by moving
   the event pump to the caller's thread (no extra thread is created; the caller *is* the pump).
2. The investigation leaves `GatewayRequest` and `Credential` underspecified. They are the actual
   design surface — every thread-boundary, redaction and binding invariant lives in those two structs.

**What is not needed in Phase 2 and must stay out:** retry orchestration, usage normalization,
completion/finish semantics beyond decoding, billing, and any `transport/*` edit. The investigation
already fences these; this review confirms the fence and adds concurrency limiting (F4) which the
investigation omitted entirely.

**Does Phase 2 need `StreamHandle`/`Receiver` types?** Yes — D2's await-backpressure is impossible to
satisfy with a callback invoked on the runtime thread (F1). This is the one structural addition to the
investigation's interface.

**Blast radius:** the only existing files Phase 2 touches are `Cargo.toml` (workspace + runtime) and
`Cargo.lock` (feature flag on the existing `tokio` entry). Everything else is new files under
`gateway/client/` plus `gateway/tests/`. That stays below the 5-file guard; no AskUserQuestion gate required.

---

## 3. Findings (ranked)

### F1 — BLOCKING: the synchronous `&mut dyn FnMut` sink contradicts D2 and would stall the runtime

**Evidence.** Investigation §4 proposes:

```rust
pub fn stream(&self, req: GatewayRequest, sink: &mut dyn FnMut(&NormalizedStreamEvent))
    -> Result<GatewayStreamResult, GatewayError>;
```

§7 then proposes a bounded `tokio::sync::mpsc` channel of capacity 256 with await-backpressure. On a
`current_thread` runtime (investigation §4, D1) the two cannot both be true:

- If the sink is invoked inline on the runtime task, a slow sink blocks the **single** runtime thread,
  starving every concurrent request (main turn, subagents, discovery) that shares it.
- `&mut dyn FnMut(...)` is neither `Send` nor `'static`, so it cannot even be moved to the runtime thread
  in the first place (see F2).

**Required correction (matches D2 and today's shape).** Keep the callback **on the caller's thread**:

```text
caller thread (sync facade)        runtime thread (current_thread Tokio)
  stream(req, sink, cancel)  ──▶   spawn task: send HTTP, read SSE
        ▲                                 │ bounded send (cap 256), .await
        │                                 ▼
        └── blocking_recv() loop ── mpsc::Receiver<NormalizedStreamEvent>
            invoke sink(event)            │ on finish/error
                                          └─ oneshot::Sender<Result<GatewayStreamResult, GatewayError>>
```

Properties this gives us:

- backpressure is real: when the sink is slow the channel fills and the **task** awaits; awaiting a full
  channel is non-blocking, so other requests on the runtime keep progressing;
- cancellation interrupts a blocked producer: `CancelToken` wakes the task; the task drops the send half
  and the `Response`; the caller's `blocking_recv()` returns `None` after draining;
- consumer disconnect interrupts the producer: dropping the `Receiver` makes `send().await` return `Err`,
  which the task maps to `GatewayError::SinkClosed` and aborts;
- the signature stays `F: FnMut(&NormalizedStreamEvent)`, which is exactly `execute_gateway_stream`'s
  callback today (`transport/stream.rs:48`), so the Phase 4 swap is mechanical.

**Also required:** a `oneshot` for the terminal `Result`, consumed by the facade after the event loop ends,
so the caller sees exactly one terminal outcome on success, error, cancel and disconnect (F8).

---

### F2 — HIGH: the proposed signatures cannot cross the thread boundary, and `shutdown(self)` cannot compile with `Arc<GatewayRuntime>`

**Evidence.** Proposed in §4 of the investigation:

- `discover(&self, target: &ProviderTarget, credential: Option<&str>)` — borrowed arguments must be
  `'static` to move into a spawned runtime task. They are not.
- `probe(&self, target: &ProviderTarget, source_kind: ProviderSourceKind)` — same.
- `GatewayRuntime::shutdown(self, timeout: Duration) -> bool` — but `GatewayClient::new(runtime: Arc<GatewayRuntime>)`
  takes an `Arc`, so `shutdown(self)` is uncallable while any client exists.

**Required correction.**

- `GatewayRequest` is `Clone + Send + 'static` and owns: `ProviderTarget`, `CompiledProviderRequest`,
  `Credential`, `ProviderSourceKind`, `DecodeMode`.
- `Credential` is a newtype (not `String`) with a redacted `Debug`, following the existing
  `ProviderFallbackTarget` precedent (`transport/mod.rs:29-36`).
- `GatewayRuntime::shutdown(&self, timeout: Duration) -> bool`, backed by an internal
  `Mutex<Option<Runtime>>` taken on first shutdown; second call returns `true` (idempotent).
- The facade must reject re-entrant calls: if `tokio::runtime::Handle::try_current().is_ok()`, return
  `GatewayError::ReentrantCall` instead of panicking on nested `block_on`. This also protects future
  `#[tokio::test]` callers.

---

### F3 — HIGH: `ProviderSourceKind` is missing from the request, so credential binding cannot be enforced

**Verified:** `ProviderTarget` (`gateway/mod.rs:32-49`) carries `provider_id`, `api_kind`, `base_url`,
`auth_mode`, `provider_preset`, `model_id`, `capabilities` — **no `source_kind`**. `ProviderSourceKind`
lives on `ProviderConnection` in the protocol crate.

The investigation gives `probe` a `source_kind` parameter but not `discover` or `stream`. Phase 1's
binding rule (spec §4.2) is a three-part predicate: `source_kind == SelfHostedGateway` **and**
`auth_mode == BifrostVirtualKey` **and** `is_loopback_endpoint(base_url)`. Without `source_kind` on the
request the new transport cannot enforce or even assert it.

**Required correction.** `GatewayRequest.source_kind: ProviderSourceKind` and a transport-level
invariant in the client builder: `BifrostVirtualKey` over a non-loopback, non-`https://` endpoint is
`GatewayError::Endpoint` — fail before any socket is opened. The full precedence resolution stays where
it is (keychain → session → scoped env), untouched.

---

### F4 — HIGH: no concurrency limit and no bounded request admission

The investigation notes concurrency (§7) but adds no bound. A single `GatewayClient` serving main turns,
subagents and discovery on one runtime thread can be asked for unbounded simultaneous requests; each
holds a pooled connection and a 256-slot channel. D2 bounds the *event* queue; nothing bounds the
*request* queue.

**Required correction.** `GatewayClient` owns a `tokio::sync::Semaphore` (`sync` is already an enabled
feature) with default `max_concurrent_requests = 8`, configurable at construction. A permit is acquired
before dispatch and held until the task completes; excess requests queue in the semaphore FIFO.
Document the interaction with the existing per-turn retry budget so Phase 4 does not multiply
concurrency × retries silently.

---

### F5 — HIGH: `SseDecoder` buffers are unbounded; a malformed stream can grow memory without limit

**Verified** at `gateway/sse.rs:18-20`: `pending_line: String` grows until it finds `\n`; `data_lines:
Vec<String>` accumulates every `data:` line of a frame. Neither is capped — a gateway that emits one
enormous line, or never emits a newline, or emits a frame of a million `data:` lines, grows without bound
in the new long-lived async reader (the blocking reader today is bounded by `BufReader::read_line`'s
per-line behaviour only in that it reads line by line, which is not a size cap either).

**Required correction.** The Phase 2 client validates before feeding: cap `max_line_bytes` (default
1 MiB) and `max_frame_bytes` (default 4 MiB). Exceeding either closes the stream with
`GatewayError::Protocol("SSE frame exceeded N bytes")`. Do this by wrapping the existing decoder
(`SseDecoder::push_chunk` returns frames; the client tracks the byte delta between calls), **not** by
changing `sse.rs`'s public API — `sse.rs` is shared with the live blocking path.

---

### F6 — D5 review verdict: `std::future::poll_fn` is correct here; `tokio::select!` is not needed

The explicit D5 review items:

**Wakeup registration and lost wakeups.** Use an explicit waker slot, not `Notify`:

```rust
struct TokenState { flag: AtomicBool, waker: Mutex<Option<Waker>> }
```

- poll: `if flag.load(Acquire) { return Poll::Ready(()) }`; otherwise lock, store the waker, then
  **re-check** `flag` under the same lock; if set, `return Poll::Ready(())`.
- `cancel()`: `flag.store(true, Release);` then take the waker under the lock and `wake()`.

The store-then-recheck ordering on the poll side and the flag-then-wake ordering on the cancel side
close the lost-wakeup window: any cancel either happens before the re-check (and the poll returns Ready)
or after the waker is installed (and the wake fires). This is the classic two-phase pattern and is worth
a comment in the code so a future refactor does not "simplify" it away.

**Pinning.** The `cancelled()` future has no self-referential state → `Unpin`. The target future
(`req.send()`, `resp.chunk()`, retry sleep, channel `send()`) is pinned with `std::pin::pin!`
(stable since 1.68; MSRV 1.85) before `poll_fn` polls it. No `unsafe`.

**Cancellation races.** Three cases all resolve correctly with the same combinator: (a) token already
cancelled before poll → first poll returns `Cancelled`; (b) cancelled while the inner future is pending →
`cancel()` wakes the task → next poll returns `Cancelled` and the inner future is dropped; (c) cancel
arrives after the inner future resolves → the outcome is whichever `poll_fn` returns first, which is the
actual race the caller wants.

**Backpressure and shutdown.** The combinator wraps the bounded-channel `send()` and the retry sleep, so
cancellation also interrupts a producer blocked on a full channel (D2) and a task sleeping between
retries.

**Verdict:** implement with `poll_fn`; do **not** enable `tokio`'s `macros` feature (see §6).
Add a unit test that cancels from a second thread at 1 µs intervals against a pending future 1 000 times
and asserts every iteration resolves (a lost-wakeup regression test).

---

### F7 — MEDIUM: no overall deadline, and no link to the existing turn timebox

**Verified:** `AppSettings.turn_timeout_secs: Option<u64>` exists at
`crates/openagent-protocol/src/settings/app.rs:137`. The investigation proposes connect / first-byte /
idle deadlines and deliberately no overall deadline — correct for reasoning streams, but it leaves
keepalive-only streams (transport progress with no generation progress) without a backstop inside the
client.

**Required correction.** Add `overall_deadline: Option<Duration>` on `GatewayRequest` (default `None`),
distinct from the idle deadline. Phase 2 wires nothing to it; Phase 4 can pass
`turn_timeout_secs`. Also add a `progress_filter`: `read_timeout` resets on `: keepalive` because reqwest
resets per successful read — that keeps legitimate long streams alive, but it also means "transport is
alive" ≠ "the model is generating". Document this explicitly and test both a keepalive-only stream (must
stay alive beyond the idle timeout) and a stalled stream (must abort at the idle timeout).

---

### F8 — MEDIUM: terminal event guarantee needs one explicit channel

With the caller-thread pump, the terminal `Result<GatewayStreamResult, GatewayError>` must arrive exactly
once on success, error, cancellation and consumer disconnect. A single `oneshot` sent by the task at the
end of every path gives that; the facade awaits it after the `Receiver` closes. Test all four paths and
assert no second terminal.

---

### F9 — MEDIUM: error classification and redaction details

- With `Policy::none()`, a 3xx is returned as `Ok(resp)` — the client must test `status.is_redirection()`
  **before** `is_success()` and return `GatewayError::Redirect(status)`. Today `transport/stream.rs`
  falls into `Ok(resp)` → `Provider error HTTP 302` with no dedicated class.
- `GatewayError::Status { code, body_excerpt }` must cap the excerpt (400 chars, matching
  `transport/stream.rs:240`) and run `redact_secrets` at construction. Every variant carries a
  pre-redacted message (`SECURITY.md`).
- Add `GatewayError::SinkClosed` (consumer disconnect) and `GatewayError::ReentrantCall` (F2).
- `GatewayError::is_retryable()` must be a table-driven **test** that agrees with
  `router::classify_http_failure` + `decide_after_failure` for every status class
  (401/403/404/410/429/5xx/400/422/3xx), so Phase 3 cannot drift.

---

### F10 — MEDIUM: the D4 shared surface should be two pure helpers

**Verified:** `apply_auth` (`config/agent/http.rs:206`) is bound to `reqwest::blocking::RequestBuilder`
and contains the OpenRouter header pair plus the five `AuthHeaderMode` arms.

Extract exactly two pure functions used by both the blocking and the async builder:

```rust
fn auth_header(mode: AuthHeaderMode, key: &str) -> Option<(&'static str, String)>
fn openrouter_extra_headers(base_url: &str) -> Vec<(&'static str, &'static str)>
```

`apply_auth` and the new `apply_auth_async` then both call them; the drift surface becomes two tiny pure
functions with unit tests. Do not generify `apply_auth` over a builder trait — that would churn a live
path for no gain in Phase 2.

---

### F11 — LOW-MEDIUM: discovery logic stays in `discovery.rs`

`health_endpoint` and `discovery_endpoint` (`discovery.rs:13,73`) already encode the Phase 1 `/health`
and provider-specific `/models` rules, and the probe test asserts no credential is sent to a
self-hosted `/health` (`discovery.rs:519`). Phase 2 replaces only the HTTP call inside those flows; the
client gains no provider discovery knowledge. `probe` must keep the "404/405 on `/health` is non-fatal"
behaviour (`discovery.rs:466`).

---

### F12 — LOW: bounded shutdown needs a join handshake (Rust has no timed `join`)

The investigation says "bounded join". `JoinHandle::join` cannot time out. Concrete sequence:
`Runtime::shutdown_timeout(d)` → send a sentinel through a `std::sync::mpsc` channel that the runtime
thread writes after the runtime drops → caller `recv_timeout(d)` → then `join()` (which is now immediate).
Return `false` if the sentinel never arrives; never call `join()` unbounded on the UI thread.

---

### F13 — LOW: deterministic cancellation tests need a barrier, not sleeps

The mock server must expose explicit milestones (`headers_sent`, `frames_sent(n)`) over a
`std::sync::mpsc` channel so the test cancels *at a stage*. Sleep-based tests on Windows are the most
common source of flakiness in this area.

---

## 4. Review of the twelve requested areas

| # | Area | Verdict |
| --- | --- | --- |
| 1 | Runtime ownership, init, concurrency, shutdown, join | Sound after F2 (`shutdown(&self)`) and F12 (join handshake) |
| 2 | Minimal Tokio/reqwest features | Verified correct: add only `rt`; do not enable `macros` (§6) |
| 3 | `GatewayClient` interface, request ownership, response types, boundaries | Blocked until F1/F2/F3 are fixed; `GatewayRequest` must own everything |
| 4 | Safe sync facade without blocking GPUI or deadlocking the runtime | Sound once F2's re-entrancy guard is in place; the sink runs on the caller thread (F1) |
| 5 | Cancellation in connect, first-byte, streaming, backpressure, shutdown | Sound; F6 gives the corrected wakeup protocol |
| 6 | Connect / first-byte / idle / overall deadlines | Missing overall deadline and transport-vs-generation distinction — F7 |
| 7 | UTF-8, SSE framing, malformed responses, max buffers, terminal events | Buffer caps missing — F5; terminal guarantee — F8 |
| 8 | Bounded request queues, event queues, concurrency limits, cleanup | Event queue bounded by D2; request admission missing — F4 |
| 9 | Error classification, redaction, endpoint validation, redirects, credential binding | Needs F3, F9 |
| 10 | Shared `complete`/`stream` transport without protocol assumptions | Confirmed: share auth/HTTP/pooling/cancel/deadlines/errors; separate decode paths per D3 |
| 11 | Contract, concurrency, cancellation, security, live Bifrost tests | Good plan; add F13 barrier protocol and the F9 retry table test |
| 12 | Compatibility with Phase 1 security guarantees and production paths | Confirmed: nothing in `transport/*`, `turn/*`, `mcp/*` or `config/agent/http.rs` changes behaviour |

---

## 5. Architectural alternatives (with trade-offs)

| # | Choice | Option A (recommended) | Option B | Trade-off |
| --- | --- | --- | --- | --- |
| A1 | Event delivery | Caller-thread pump: bounded channel + sink on the caller's thread (F1) | Sink invoked inline on the runtime task | B blocks the single runtime thread and cannot take a non-`Send` callback; A matches `execute_gateway_stream` |
| A2 | Cancellation | `poll_fn` + explicit waker slot (F6) | `tokio::select!` (needs `macros` + `tokio-macros`) | A: zero new crates, deterministic, unit-testable without a runtime. B: slightly shorter syntax, new proc-macro build unit on Windows — D5 says prefer A unless A is complex; it is not |
| A3 | Runtime shape | 1 current-thread runtime on a named OS thread | `rt-multi-thread` | B adds worker threads and the `rt-multi-thread` feature for network I/O that a single epoll/IOCP driver already multiplexes; A is sufficient and easier to shut down |
| A4 | Client sharing | One `GatewayClient` behind `Arc`, shared by turns, subagents and discovery | One client per call (today's shape) | B recreates today's per-call runtime and defeats pooling; A is the point of Phase 2 |
| A5 | Bounded-buffer policy | Reject with `GatewayError::Protocol` at the cap (F5) | Drop or truncate silently | B violates D2's no-silent-drop rule; A surfaces the malformed gateway |
| A6 | Auth sharing | Two pure helpers shared by both `apply_auth` and `apply_auth_async` (F10) | Duplicate the 20 lines | A prevents security drift; B is what the investigation implicitly proposed |

---

## 6. Dependency and build boundary (D1 measurement obligations)

**Verified (unchanged from the investigation):** `tokio 1.54.2` is in `Cargo.lock:7200`; `reqwest 0.12.28`
declares `tokio` with `features = ["net", "time"]`; `blocking` adds `sync`; `__tls` adds `io-util`;
`rt` is missing and is a zero-dependency feature flag; `macros` is missing **and** `tokio-macros` is not in
`Cargo.lock`.

**Phase 2 must declare exactly:**

```toml
tokio = { version = "1", default-features = false, features = ["rt", "time", "sync"] }
```

**Measurement obligations (D1) — record, do not assert:**

1. `cargo tree -p openagent-runtime -i tokio --offline` before and after — versions unchanged.
2. `grep 'name = "tokio-macros"' Cargo.lock` must still return nothing.
3. Clean build: `cargo build -p openagent-runtime` wall time and peak working set
   (`powershell.exe -Command "Measure-Command { cargo build -p openagent-runtime }"` plus a
   `Get-Process cargo` working-set sample) before and after the change; record both numbers.
4. Incremental build: same measurement with a one-line comment change in `gateway/client/mod.rs`.
5. `cargo test -j 1 --workspace -- --test-threads=1`, `cargo clippy -j 1 --workspace --all-targets -- -D warnings`,
   `cargo fmt --all -- --check`, `node scripts/guardrails/run.mjs` — all green.
6. Record the observed socket-teardown latency on Windows loopback from the cancellation test (§7, T5)
   — **Unverified** in the approved spec §2 and not to be claimed until measured.

---

## 7. Acceptance criteria (measurable)

**Build / dependency**

- AC-1: `Cargo.lock` diff touches only the `tokio` package's dependency/feature footprint; no new package.
- AC-2: AC-1's `tokio-macros` check passes (no proc-macro crate added).
- AC-3: the D1 measurements from §6 are recorded in the Phase 2 plan/commit message.

**Correctness**

- AC-4: `GatewayError::is_retryable()` agrees with `router::classify_http_failure` +
  `decide_after_failure` for every status class (table-driven test).
- AC-5: `Utf8Carryover` round-trips every multi-byte codepoint split at every byte boundary; lone
  trailing bytes at EOF produce `U+FFFD`.
- AC-6: `SseDecoder` + carryover round-trip handles CRLF/LF, `: keepalive`, `event:`, multi-line `data:`
  at every chunk boundary; a line > `max_line_bytes` or frame > `max_frame_bytes` yields
  `GatewayError::Protocol` (F5).
- AC-7: a 3xx response yields `GatewayError::Redirect` and the mock never observes the credential header
  on a second request.

**Concurrency / cancellation**

- AC-8: 8 concurrent `stream` calls on one `GatewayClient` all complete; the mock sees ≤ 8 TCP
  connections (pooling works).
- AC-9: a consumer that stalls at capacity 256 blocks the task at the channel boundary and never
  exceeds capacity (assert max observed queue depth == 256) while a second concurrent request still
  progresses (proves the runtime is not blocked — F1).
- AC-10: cancellation at each stage (connect, first-byte, mid-stream after N frames, retry backoff,
  blocked-on-full-channel) resolves within 1 s and returns `GatewayError::Cancelled`; a 1 000-iteration
  lost-wakeup test passes (F6).
- AC-11: dropping the `Receiver` mid-stream surfaces `GatewayError::SinkClosed` from the task and stops
  the request (verified by the mock seeing no further reads).
- AC-12: `shutdown(timeout)` returns `true` with an in-flight stream within the bound (F12 handshake).

**Compatibility**

- AC-13: no public item of `gateway::transport`, `gateway::sse`, or `config::agent::http` changes
  signature or behaviour; all existing gateway tests still pass unmodified.
- AC-14: no file under `crates/openagent-runtime/src/session/`, `apps/desktop/src/`, or
  `crates/openagent-runtime/src/mcp/` is modified.
- AC-15: the new module is `pub(crate)` only (D6) — `cargo doc` shows no new public items.

**Non-destructive live Bifrost (opt-in, `#[ignore]`)**

- AC-16: with `OPENAGENT_LIVE_GATEWAY=1`, `probe` → 200, `discover` → > 0 models, one `complete`, one
  `stream` cancelled after 2 frames. Read-only; credentials from the environment only; skipped by
  default in CI.

---

## 8. Roadmap preservation check

| Phase | Content | Status after this review |
| --- | --- | --- |
| 1 | Self-hosted Bifrost connectivity, endpoint binding, redirect protection | Closed; untouched by Phase 2 (`config/agent/http.rs` gains only the two extracted pure helpers) |
| 2 | **Async foundations** — runtime, client, cancel, deadlines, error, UTF-8/SSE, bounded channel, concurrency limit | This review; additive only |
| 3 | Provider adapter correctness (`gemini`, `anthropic`, `openai_chat`, `openai_responses`, `convert.rs`) | Not started; Phase 2 does not touch adapter behaviour |
| 4 | Main agent, subagent and **UI event pump** migration | Bounded-channel pump migration is explicitly deferred here per D2; the mid-batch cancellation regression requirement is recorded below |
| 5 | Not detailed in the inputs supplied to this review | Not started |
| 6 | Legacy execution retirement (`turn/stream/{http,sse}.rs`, `use_gateway_transport`) after proven parity | Not started; Phase 2 keeps every legacy path intact |
| 7 | Not detailed in the inputs supplied to this review | Not started |
| 8 | Not detailed in the inputs supplied to this review | Not started |

---

## 9. Mandatory Phase 4 regression requirement (carried forward, not Phase 2 work)

> **Transcript fidelity on mid-batch cancellation.** `session/freehand/turn/tool/batch.rs` writes the
> assistant `tool_calls` message before executing the batch (line ~325) and buffers per-call results in
> `deferred_results` (line 73). Cancellation at line 105 / 245 / 278 calls `emit_batch_cancel` (line 390),
> which returns `BatchOutcome::Stop` **without** running the persist loop at line 347. The next turn's
> `transcript/init.rs:29,110` → `repair_dangling_tool_calls` (`transcript/repair.rs:10`) then inserts
> `INTERRUPTED_TOOL_RESULT` (`freehand/mod.rs:109`) for every pending id, replacing the results of tools
> that had already completed or been explicitly denied.
>
> **Phase 4 requirement:** persist the already-computed `deferred_results` before cancelling and
> synthesize `INTERRUPTED_TOOL_RESULT` only for genuinely unexecuted calls. Regression test: a
> completed/denied result in a partially executed batch must survive cancellation byte-for-byte.
>
> This is **not** implemented or scheduled in Phase 2.

---

## 10. Implementation risks (post-correction)

1. **F1 is a design-level change** to the interface the investigation proposed — the plan must be updated
   before implementation, or the first implementation pass will build the wrong shape.
2. **`poll_fn` correctness** (F6) is easy to regress by "simplifying" the two-phase waker protocol; the
   1 000-iteration test is the guard.
3. **Keepalive vs idle** (F7): the test matrix must include a keepalive-only stream and a stalled stream;
   a single wrong assumption here kills long reasoning streams in production.
4. **Bounded channel + sync facade** is the largest new concurrency surface; AC-9 is the test that proves
   the runtime stays responsive.
5. **Build-delta claim** (D1) must be measured; the investigation explicitly refuses to claim zero
   overhead before measuring, and this review keeps that.

---

## 11. Review disposition

**Verdict: APPROVE WITH CHANGES.** The investigation's boundary (additive `gateway/client/` module,
four sync facade entry points, isolated current-thread runtime, typed errors, cancellation token, UTF-8
carryover, bounded channel, opt-in live test) is architecturally sound and correctly scoped. Four
corrections are required before implementation planning:

1. **F1** — move the sink to the caller's thread and add the completion `oneshot` (satisfies D2).
2. **F2** — own the request data, make `shutdown(&self)` and add the re-entrancy guard.
3. **F3** — carry `ProviderSourceKind` on the request and enforce the binding invariant.
4. **F4/F5** — add a request semaphore and SSE buffer caps (neither was in the investigation).

D5 is resolved: `poll_fn` with the waker slot is correct; do not enable `tokio` `macros`. D1, D4 and D6
are unaffected by these corrections.

---

## GSTACK REVIEW REPORT

| Review | Trigger | Why | Runs | Status | Findings |
| --- | --- | --- | --- | --- | --- |
| VERDICT | Phase 2 architecture review | Approved with changes; 4 blocking/high corrections required before implementation | 1 | APPROVE_WITH_CHANGES | F1 blocking, F2/F3/F4/F5 high, F6 D5 verdict, F7–F13 medium/low |
| SCOPE CHALLENGE | §2 | Smallest safe boundary is the additive `gateway/client/` module; two interface corrections shrink it | 1 | DONE | F1 collapses 7 files to 6 pieces; `GatewayRequest`/`Credential` are the real design surface |
| OUTSIDE COVERAGE | — | Outside voice unavailable in this environment (no external model runner) | 0 | NOT_RUN | Review relies on repository evidence only |
| CROSS-MODEL | — | No cross-model check available | 0 | NOT_RUN | — |

**UNRESOLVED DECISIONS:**

- O1 — Adopt the F1 corrected interface (sink on the caller thread + completion `oneshot` + bounded await-backpressure channel) instead of the investigation's `&mut dyn FnMut` on the runtime task? *(recommended: yes — required by D2)*
- O2 — `GatewayRequest` carries `ProviderSourceKind` and the client enforces the `BifrostVirtualKey` loopback/HTTPS invariant (F3)? *(recommended: yes)*
- O3 — Request admission via `tokio::sync::Semaphore`, default 8 concurrent requests, configurable (F4)? *(recommended: yes; the value is a guess to be tuned after measurement)*
- O4 — SSE caps `max_line_bytes = 1 MiB`, `max_frame_bytes = 4 MiB` producing `GatewayError::Protocol` (F5)? *(recommended: yes)*
- O5 — Add `overall_deadline: Option<Duration>` (default `None`) on `GatewayRequest`, wired to `turn_timeout_secs` only in Phase 4 (F7)? *(recommended: yes)*
- O6 — Update the Phase 2 investigation document to reflect F1–F5 before the implementation plan is written? *(recommended: yes)*

