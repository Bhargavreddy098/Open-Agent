# Phase 2 Async GatewayClient Foundations — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add an isolated, cancellable, bounded asynchronous gateway transport foundation to
`openagent-runtime` — with zero production call sites migrated.

**Architecture:** One `GatewayRuntime` (a named OS thread owning a current-thread Tokio runtime) drives a
pooled async `reqwest::Client` shared by `probe`, `discover`, `complete` and `stream`. Callers use a
synchronous facade from a worker thread; the request task streams `NormalizedStreamEvent`s over a bounded
channel to a caller-thread sink and delivers exactly one terminal result over a `oneshot`.

**Tech Stack:** Rust edition 2024 (MSRV 1.85), `tokio = { default-features = false, features = ["rt",
"time", "sync"] }`, `reqwest 0.12.28` (existing), `serde_json` (existing), `std::future::poll_fn` (no
`tokio::macros`).

**Spec:** [`docs/superpowers/specs/2026-12-26-phase-2-async-gateway-foundations-design.md`](../specs/2026-12-26-phase-2-async-gateway-foundations-design.md)

## Global Constraints

- No `unsafe` anywhere (workspace lint `unsafe_code = "forbid"`).
- No `unwrap()`, `expect()`, `panic!` (workspace lints are `warn`; CI runs `-D warnings`).
- No raw hex/RGBA color literals; no UI dependency added (this plan touches no UI code).
- New direct dependency: **only** `tokio` with `default-features = false, features = ["rt", "time", "sync"]`. Never enable `macros`.
- Every new item is `pub(crate)`. No `pub` item is added.
- No file over 800 lines (`scripts/guardrails/file-size.mjs` warns above it).
- Feature/IO guardrail (`scripts/guardrails/feature-io-check.mjs`) permits `reqwest::` in
  `crates/openagent-runtime`; no feature crate may gain network code.
- Tests: `cargo test -j 1 --workspace -- --test-threads=1`.
- Lint gate: `cargo clippy -j 1 --workspace --all-targets -- -D warnings`.
- Format gate: `cargo fmt --all -- --check`.
- Guardrails: `node scripts/guardrails/run.mjs` (7 checks).
- Phase 2 is **strictly additive**: no production caller of `gateway::client` exists until Phase 4.

## Review Focus

Five implied-but-untested inputs most likely to bite a user of this transport:

1. **HTTP 200 with an empty body** (no SSE frames, no JSON) — expected: the terminal result is delivered
   exactly once with the default `FinishReason::Stop`, no panic, no hang.
2. **A consumer `sink` that panics** — expected: the `EventTicket` drops during unwind, bytes are
   released, the request aborts, and no mutex is left poisoned.
3. **One `CancelToken` shared by two concurrent requests** — expected: both are cancelled, neither
   waiter's wakeup is lost, and the token's waiter map is empty afterwards.
4. **A body exactly at a configured limit, and one byte over** — expected: `== cap` is accepted,
   `cap + 1` returns `GatewayError::Protocol`.
5. **A 200 response whose body the provider adapter cannot decode (`complete()`)** — expected:
   `DecodedCompletion::Unrecognized`, never a normalized success.

---

## File Structure (locked before tasks)

| File | Responsibility |
| --- | --- |
| `crates/openagent-runtime/src/gateway/client/mod.rs` | `GatewayClient` façade, `GatewayEvent`, `CompletionOutcome`, `DecodedCompletion`, `ProbeOutcome` |
| `crates/openagent-runtime/src/gateway/client/runtime.rs` | `GatewayRuntime`: OS thread, current-thread runtime, state machine, shutdown, join |
| `crates/openagent-runtime/src/gateway/client/request.rs` | `GatewayRequest`, `DiscoveryRequest`, `Credential`, `DecodeMode`, `DeadlineConfig` |
| `crates/openagent-runtime/src/gateway/client/error.rs` | `GatewayError`, `TimeoutStage`, `is_retryable` |
| `crates/openagent-runtime/src/gateway/client/cancel.rs` | `CancelToken`, `Cancelled` (multi-waiter) |
| `crates/openagent-runtime/src/gateway/client/limits.rs` | `GatewayLimits` (all caps/timeouts/defaults) |
| `crates/openagent-runtime/src/gateway/client/admission.rs` | `Admission` (2 semaphores), `ByteBudget`, `EventTicket` |
| `crates/openagent-runtime/src/gateway/client/http.rs` | `build_async_client`, `apply_auth_async`, status/redirect classification, deadline helpers |
| `crates/openagent-runtime/src/gateway/client/decode.rs` | `Utf8Carryover`, `BoundedSse`, bounded body reads |
| `crates/openagent-runtime/src/gateway/tests/mock_http.rs` | Scripted `TcpListener` fixture with milestone channel |
| `crates/openagent-runtime/src/gateway/tests/client.rs` | All Phase 2 tests |
| `crates/openagent-runtime/src/gateway/mod.rs` | **Modify**: add `#[allow(dead_code)] pub(crate) mod client;` with the Phase 4 comment |
| `crates/openagent-runtime/src/gateway/tests/mod.rs` | **Modify**: add `mod client;` and `mod mock_http;` |
| `crates/openagent-runtime/src/config/agent/http.rs` | **Modify**: extract `auth_header` and `openrouter_extra_headers`; `apply_auth` delegates |
| `crates/openagent-runtime/Cargo.toml` | **Modify**: add `tokio` dependency |
| `Cargo.toml` | **Modify**: add the `tokio` workspace dependency |

---

### Task 1: Baseline, Tokio feature addition, and Windows build measurement (Slice 1)

**Files:**
- Modify: `Cargo.toml` (`[workspace.dependencies]`)
- Modify: `crates/openagent-runtime/Cargo.toml` (`[dependencies]`)
- Modify: `Cargo.lock` (generated)

**Interfaces:**
- Consumes: nothing.
- Produces: `tokio` available to `openagent-runtime` with features `rt`, `time`, `sync` and **no** `macros`; the recorded baseline numbers every later task references.

- [ ] **Step 1: Record the baseline before any change**

Run:
```bash
cargo tree -p openagent-runtime -i tokio --offline
grep 'name = "tokio-macros"' Cargo.lock || echo "ABSENT"
```
Expected: `tokio v1.54.2` present via `reqwest`; `ABSENT` for `tokio-macros`.

- [ ] **Step 2: Measure the clean baseline**

Run: `powershell.exe -Command "Measure-Command { cargo build -p openagent-runtime } | Select-Object -ExpandProperty TotalSeconds"`
and sample peak working set while it builds (`powershell.exe -Command "Get-Process cargo -ErrorAction SilentlyContinue | Select-Object -ExpandProperty PeakWorkingSet64"`).

Record both numbers in the commit message of this task.

- [ ] **Step 3: Add the workspace dependency**

In `Cargo.toml` under `[workspace.dependencies]`:
```toml
tokio = { version = "1", default-features = false, features = ["rt", "time", "sync"] }
```

- [ ] **Step 4: Add the runtime dependency**

In `crates/openagent-runtime/Cargo.toml` under `[dependencies]`:
```toml
tokio.workspace = true
```

- [ ] **Step 5: Verify the resolved feature set and that no proc-macro was added**

Run:
```bash
cargo tree -p openagent-runtime -e features -i tokio --offline
grep 'name = "tokio-macros"' Cargo.lock || echo "ABSENT"
```
Expected: `tokio` resolves with `rt`, `time`, `sync`, `net`, `io-util`; `ABSENT` for `tokio-macros`.

- [ ] **Step 6: Re-measure the clean build and record the delta**

Repeat Step 2 after `cargo clean -p openagent-runtime`. Record the delta in the commit message.

- [ ] **Step 7: Run the workspace gates**

Run: `cargo test -j 1 --workspace -- --test-threads=1 && cargo clippy -j 1 --workspace --all-targets -- -D warnings && cargo fmt --all -- --check && node scripts/guardrails/run.mjs`
Expected: all green (569+ tests, 7 guardrail checks).

- [ ] **Step 8: Commit**

```bash
git add Cargo.toml crates/openagent-runtime/Cargo.toml Cargo.lock
git commit -m "build: add minimal tokio rt/time/sync features for gateway client (clean+e2e build delta measured)"
```

**Risks:** Windows build delta is unknown until measured — do not write a zero-overhead claim. **Independent?** No — every later task depends on this dependency change.

---

### Task 2: Core types — limits, error, request, credential, outcome (Slice 2)

**Files:**
- Create: `crates/openagent-runtime/src/gateway/client/{mod,limits,error,request}.rs`
- Modify: `crates/openagent-runtime/src/gateway/mod.rs` (add the module declaration)
- Test: `crates/openagent-runtime/src/gateway/tests/client.rs` (new file) + `gateway/tests/mod.rs` (`mod client;`)

**Interfaces:**
- Consumes: Task 1's `tokio` dependency (unused by these types).
- Produces (exact names used by every later task):
  - `GatewayLimits` with fields `max_concurrent_requests = 8`, `max_queued_requests = 32`,
    `admission_timeout = 30s`, `event_channel_capacity = 256`, `event_byte_budget = 8 MiB`,
    `max_sse_line_bytes = 1 MiB`, `max_sse_frame_bytes = 4 MiB`, `max_complete_body_bytes = 8 MiB`,
    `max_error_body_bytes = 64 KiB`, `connect_timeout = 10s` (clamp 5–30 s), `first_byte_timeout = 60s`,
    `idle_timeout = 180s`, `overall_deadline: Option<Duration> = None`, `shutdown_timeout = 5s`.
  - `GatewayError` (14 variants per design §5.5) + `TimeoutStage` + `fn is_retryable(&self) -> bool`.
  - `GatewayRequest { source_kind, target, compiled, credential, mode, deadlines }`,
    `DiscoveryRequest { source_kind, api_kind, base_url, auth_mode, credential, max_body_bytes }`,
    `Credential`, `DecodeMode { Complete, Stream }`, `DeadlineConfig`.
  - `CompletionOutcome { decoded, raw_body }`, `DecodedCompletion { Normalized(GatewayOutcome), Unrecognized { detail } }`, `GatewayOutcome`.

- [ ] **Step 1: Write the failing tests**

In `gateway/tests/client.rs`:
```rust
#[test] fn limits_defaults_match_the_spec() { /* assert the 14 values above */ }
#[test] fn error_retryable_table_matches_router() { /* T-err-1: compare is_retryable() against classify_http_failure + decide_after_failure for 401,403,404,410,429,500,503,400,422,302 */ }
#[test] fn error_messages_never_contain_the_canary_secret() { /* T-err-2: build every variant with a canary token in the excerpt; assert !format!("{e:?}").contains(canary) && !format!("{e}").contains(canary) */ }
#[test] fn credential_debug_is_redacted() { /* Credential::Key(BearerToken::new("canary")); assert !format!("{:?}", c).contains("canary") */ }
```

- [ ] **Step 2: Run them and confirm they fail**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client -- --test-threads=1`
Expected: FAIL to compile — the types do not exist.

- [ ] **Step 3: Create the module scaffold**

In `gateway/mod.rs`, add next to the other `pub mod` lines:
```rust
#[allow(dead_code)] // Phase 2 foundation; production consumers arrive in Phase 4 (main turn, subagent wave, discovery, UI pump).
pub(crate) mod client;
```
In `gateway/tests/mod.rs` add `mod client;`.

- [ ] **Step 4: Implement `limits.rs`** with `GatewayLimits` and `impl Default` using the exact values above.

- [ ] **Step 5: Implement `error.rs`** with the 14 variants from design §5.5, `TimeoutStage`, `Display`, `std::error::Error`, and `is_retryable()`; redact every message with `redact_secrets` in the constructors.

- [ ] **Step 6: Implement `request.rs`** with `Credential` (`Debug` prints `Credential(***)`, no `Display`, no `Serialize`), `GatewayRequest`, `DiscoveryRequest`, `DecodeMode`, `DeadlineConfig`.

- [ ] **Step 7: Run the tests**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client -- --test-threads=1`
Expected: PASS (4 tests).

- [ ] **Step 8: Commit**

```bash
git add crates/openagent-runtime/src/gateway/client crates/openagent-runtime/src/gateway/mod.rs crates/openagent-runtime/src/gateway/tests
git commit -m "feat(gateway): add Phase 2 client core types, limits, typed errors and redacted credential"
```

**Risks:** `redact_secrets` must exist for every error string; `TimeoutStage` display must not leak. **Independent?** Yes after Task 1's module scaffold — but Task 2 creates the scaffold, so it must run before Tasks 3–8.

---

### Task 3: Multi-waiter `CancelToken` (Slice 3)

**Files:**
- Create: `crates/openagent-runtime/src/gateway/client/cancel.rs`
- Test: `gateway/tests/client.rs` (append)

**Interfaces:**
- Consumes: nothing from Task 2 except the module scaffold.
- Produces:
  - `CancelToken: Clone`, `fn new() -> Self`, `fn cancel(&self)`, `fn is_cancelled(&self) -> bool`, `fn cancelled(&self) -> Cancelled<'_>`; `Cancelled: Future<Output = ()> + Unpin`.
  - `impl From<&Arc<AtomicBool>> for CancelToken` (shared flag; contract: cancellation must go through `token.cancel()`).
  - Internal: `TokenState { flag: AtomicBool, next_id: AtomicU64, waiters: Mutex<HashMap<u64, Waker>> }`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn cancel_token_wakes_multiple_waiters() { /* T-cancel-multi: two futures on one token; cancel; assert both complete */ }
#[test] fn cancel_token_removes_dropped_waiters() { /* create 50 Cancelled futures, drop 49, cancel, assert waiters map has 0 entries (via a #[cfg(test)] accessor) */ }
#[test] fn cancel_token_lost_wakeup_stress() { /* T-cancel-6: 1000 iterations, cancel from a second thread at 1µs intervals against a pending future; every iteration resolves */ }
#[test] fn cancel_token_already_cancelled_is_ready() { /* cancel() then poll -> Ready immediately */ }
```

- [ ] **Step 2: Run and confirm failure**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client::cancel -- --test-threads=1`
Expected: FAIL — `cancel` module missing.

- [ ] **Step 3: Implement `cancel.rs`** with the register-then-recheck protocol from design §9.2, the drain-and-wake-all `cancel()`, and removal of the waiter entry in `Drop`.

- [ ] **Step 4: Run the tests**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client -- --test-threads=1`
Expected: PASS (all Task 3 tests).

- [ ] **Step 5: Commit**

```bash
git add crates/openagent-runtime/src/gateway/client/cancel.rs crates/openagent-runtime/src/gateway/tests/client.rs
git commit -m "feat(gateway): add multi-waiter CancelToken with lost-wakeup coverage"
```

**Risks:** a single-slot regression would silently drop waiters — T-cancel-multi is the guard. **Independent?** Yes (no dependency on Tasks 4–8).

---

### Task 4: `GatewayRuntime` lifecycle and shutdown (Slice 4)

**Files:**
- Create: `crates/openagent-runtime/src/gateway/client/runtime.rs`
- Test: `gateway/tests/client.rs` (append)

**Interfaces:**
- Consumes: `GatewayError` (Task 2), `CancelToken` (Task 3).
- Produces:
  - `GatewayRuntime::new() -> Result<Arc<Self>, GatewayError>`
  - `fn handle(&self) -> &tokio::runtime::Handle`
  - `fn shutdown(&self, timeout: Duration) -> bool`
  - `fn is_shutdown(&self) -> bool`
  - `fn cancellation_token(&self) -> CancelToken` (runtime-wide token; shared by every spawned request)

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn runtime_starts_and_shuts_down() { /* T-shutdown-1: new(); shutdown(5s) == true; is_shutdown() */ }
#[test] fn runtime_shutdown_is_idempotent_and_concurrent() { /* T-shutdown-2: two threads call shutdown; both return true; no panic */ }
#[test] fn runtime_shutdown_from_its_own_thread_returns_false() { /* T-shutdown-3: spawn a task that calls shutdown; assert false (no deadlock) */ }
#[test] fn runtime_rejects_work_after_shutdown() { /* T-shutdown-4: shutdown, then handle().spawn -> the spawned future never runs; the runtime token is cancelled */ }
```

- [ ] **Step 2: Run and confirm failure**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client::runtime -- --test-threads=1`
Expected: FAIL — `runtime` module missing.

- [ ] **Step 3: Implement `runtime.rs`** with: the named thread `"openagent-gateway-rt"`, the current-thread runtime built on the caller thread, `rt.block_on(std::future::pending::<()>())`, `drop(rt)` on the thread, the sentinel over `std::sync::mpsc`, the `AtomicU8` state machine (`Running`/`ShuttingDown`/`Stopped`), the self-thread guard via `std::thread::current().id()`, and the bounded `recv_timeout` (never `join()` on timeout).

- [ ] **Step 4: Run the tests**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client -- --test-threads=1`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openagent-runtime/src/gateway/client/runtime.rs crates/openagent-runtime/src/gateway/tests/client.rs
git commit -m "feat(gateway): add isolated GatewayRuntime with documented shutdown state machine"
```

**Risks:** cross-thread runtime ownership; `shutdown` timeout must never claim termination; the self-thread guard is the deadlock prevention. **Independent?** Yes after Task 3.

---

### Task 5: Bounded admission, byte budget, and event channel (Slice 5)

**Files:**
- Create: `crates/openagent-runtime/src/gateway/client/admission.rs`
- Test: `gateway/tests/client.rs` (append)

**Interfaces:**
- Consumes: `GatewayLimits` (Task 2), `CancelToken` (Task 3), `GatewayError` (Task 2).
- Produces:
  - `Admission::new(limits: &GatewayLimits) -> Self`
  - `async fn acquire(&self, cancel: &CancelToken) -> Result<Permit, GatewayError>` (Permit is held for the request lifetime; dropping it releases both semaphores)
  - `ByteBudget::new(cap: usize) -> Arc<Self>`; `async fn acquire(self: &Arc<Self>, n: usize, cancel: &CancelToken) -> Result<EventTicket, GatewayError>`; `EventTicket` releases `n` bytes on `Drop`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn admission_limits_concurrency_and_releases_permits() { /* T-adm-1: max_concurrent=2, 3 tasks, 3rd waits; after all complete, available_permits()==2 */ }
#[test] fn admission_overloads_when_queue_is_full() { /* T-adm-2: max_concurrent=2, max_queued=1, 4th request -> Overloaded within admission_timeout */ }
#[test] fn admission_cancel_while_queued_never_dispatches() { /* T-adm-3: cancel a queued waiter -> Cancelled, permit count unchanged */ }
#[test] fn admission_releases_permits_on_every_exit_path() { /* T-adm-4: success, error, cancel, drop */ }
#[test] fn byte_budget_blocks_then_releases_on_ticket_drop() { /* acquire cap, next acquire awaits; drop ticket -> unblocks */ }
#[test] fn byte_budget_rejects_oversized_event() { /* T-chan-2: n > cap -> Protocol, no deadlock */ }
#[test] fn byte_budget_acquire_is_cancellable_while_blocked() { /* cancel while awaiting -> Cancelled */ }
```

- [ ] **Step 2: Run and confirm failure**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client::admission -- --test-threads=1`
Expected: FAIL — `admission` module missing.

- [ ] **Step 3: Implement `admission.rs`** with the two semaphores (`slots` = `max_concurrent_requests`, `queue` = `max_queued_requests`), `tokio::time::timeout` raced with `cancel.cancelled()`, `ByteBudget` using `AtomicUsize` + `tokio::sync::Notify`, and `EventTicket`'s `Drop` releasing the charge.

- [ ] **Step 4: Run the tests**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client -- --test-threads=1`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openagent-runtime/src/gateway/client/admission.rs crates/openagent-runtime/src/gateway/tests/client.rs
git commit -m "feat(gateway): bounded admission semaphores and event byte budget"
```

**Risks:** permit release on every path; cancellation while queued; the budget must not deadlock on oversized events. **Independent?** Yes after Task 3.

---

### Task 6: UTF-8 carryover, bounded SSE framing, bounded body reads (Slice 6)

**Files:**
- Create: `crates/openagent-runtime/src/gateway/client/decode.rs`
- Test: `gateway/tests/client.rs` (append)

**Interfaces:**
- Consumes: `GatewayLimits` (Task 2), `GatewayError` (Task 2), existing `crate::gateway::sse::SseDecoder`.
- Produces:
  - `Utf8Carryover::new()`; `fn push(&mut self, bytes: &[u8]) -> String`; `fn finish(&mut self) -> String`
  - `BoundedSse::new(limits: &GatewayLimits)`; `fn push(&mut self, chunk: &[u8]) -> Result<Vec<SseFrame>, GatewayError>`; `fn finish(&mut self) -> Result<Vec<SseFrame>, GatewayError>`
  - `fn bounded_body(body: &[u8], cap: usize) -> Result<Vec<u8>, GatewayError>`

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn utf8_carryover_round_trips_every_boundary() { /* T-utf8-1: 2/3/4-byte codepoints, feed one byte at a time, reconstruct exact text */ }
#[test] fn utf8_invalid_bytes_become_replacement() { /* T-utf8-2: invalid sequence yields U+FFFD and later bytes still decode */ }
#[test] fn sse_line_over_cap_is_protocol_error() { /* T-sse-1: max_sse_line_bytes+1 without \n -> Protocol */ }
#[test] fn sse_frame_over_cap_is_protocol_error() { /* T-sse-2: many data: lines exceeding max_sse_frame_bytes -> Protocol */ }
#[test] fn sse_exact_cap_boundary_is_allowed() { /* Review Focus 4: == cap passes, cap+1 fails */ }
#[test] fn sse_handles_crlf_keepalive_and_multiline_data() { /* T-sse-3: sse.rs:92 expectations across chunk boundaries */ }
#[test] fn bounded_body_rejects_over_cap() { /* T-body-1: len == cap ok, cap+1 -> Protocol */ }
```

- [ ] **Step 2: Run and confirm failure**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client::decode -- --test-threads=1`
Expected: FAIL — `decode` module missing.

- [ ] **Step 3: Implement `decode.rs`**: `Utf8Carryover` with a `[u8;4]` carry and `std::str::from_utf8` error handling; `BoundedSse` counting line bytes and frame bytes and delegating to the unchanged `SseDecoder::push_chunk`; `bounded_body` comparing `len()` against `cap`.

- [ ] **Step 4: Run the tests**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client -- --test-threads=1`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/openagent-runtime/src/gateway/client/decode.rs crates/openagent-runtime/src/gateway/tests/client.rs
git commit -m "feat(gateway): incremental UTF-8 decoding and bounded SSE/body framing"
```

**Risks:** `SseDecoder` stays unchanged (shared with the blocking path); caps inclusive at `== cap`. **Independent?** Yes after Task 2.

---

### Task 7: Shared async HTTP transport, auth helpers, redirect rejection (Slice 7)

**Files:**
- Create: `crates/openagent-runtime/src/gateway/client/http.rs`
- Modify: `crates/openagent-runtime/src/config/agent/http.rs` (extract `auth_header`, `openrouter_extra_headers`; `apply_auth` delegates)
- Create: `crates/openagent-runtime/src/gateway/tests/mock_http.rs`
- Modify: `crates/openagent-runtime/src/gateway/tests/mod.rs` (`mod mock_http;`)
- Test: `crates/openagent-runtime/src/gateway/tests/client.rs` (append)

**Interfaces:**
- Consumes: `GatewayLimits`, `GatewayError`, `GatewayRequest`, `DiscoveryRequest`, `Credential`, `CancelToken`, `Utf8Carryover`, `BoundedSse`.
- Produces:
  - `config::agent::http::{auth_header, openrouter_extra_headers}` (pure, `pub(crate)`)
  - `fn build_async_client(limits: &GatewayLimits) -> Result<reqwest::Client, GatewayError>`
  - `fn apply_auth_async(req: reqwest::RequestBuilder, credential: &Credential, mode: AuthHeaderMode, base_url: &str) -> reqwest::RequestBuilder`
  - `MockServer` in `gateway/tests/mock_http.rs` with a scripted response list and a milestone channel (`HeadersSent`, `FramesSent(n)`, `ConnectionClosed`).

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn auth_header_table_matches_all_modes() { /* T-auth-1: five AuthHeaderMode arms, byte-identical to the blocking builder */ }
#[test] fn bifrost_virtual_key_rejected_over_remote_http() { /* T-auth-2: Endpoint error, mock never receives a request */ }
#[test] fn redirect_response_is_rejected_without_following() { /* T-redirect-1: 302 -> Redirect; second listener gets no connection */ }
#[test] fn endpoint_validation_matches_blocking_path() { /* T-endpoint-1: loopback http, remote https, remote http, userinfo, bad scheme */ }
#[test] fn error_body_is_capped_and_redacted() { /* T-err-3: > max_error_body_bytes truncated; excerpt <= 400 chars; canary absent */ }
#[test] fn first_byte_deadline_fires_before_headers() { /* T-deadline-1: server accepts, never sends headers, first_byte_timeout=200ms -> Timeout(FirstByte) */ }
#[test] fn idle_deadline_fires_between_chunks() { /* T-deadline-2: headers then silence, idle_timeout=200ms -> Timeout(Idle) */ }
#[test] fn keepalive_comment_resets_the_idle_deadline() { /* T-deadline-3: `: keepalive` every 100ms for 500ms with idle=200ms -> Ok, no Timeout */ }
#[test] fn overall_deadline_bounds_a_keepalive_stream() { /* T-deadline-4: overall_deadline=300ms with keepalives -> Timeout(Overall) */ }
#[test] fn timeout_stages_map_to_the_right_error_variant() { /* Connect / FirstByte / Idle / Overall; Admission maps to Overloaded, not Timeout */ }
```

- [ ] **Step 2: Run and confirm failure**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client -- --test-threads=1`
Expected: FAIL — `http` module and `mock_http` missing.

- [ ] **Step 3: Extract the two pure helpers** in `config/agent/http.rs` and make `apply_auth` delegate with no behaviour change.

- [ ] **Step 4: Implement `http.rs`** with the client builder (`connect_timeout`, `redirect(Policy::none())`, `retry(retry::never())`, no `read_timeout`, no total timeout), the pre-I/O validation sequence (endpoint, auth-mode compatibility, loopback rule), `apply_auth_async`, status classification with `is_redirection()` checked before `is_success()`, the bounded error body read, and the deadline helpers: a `poll_fn` race of `send()`/`chunk()` against a `tokio::time::Sleep` timer re-armed on every received chunk, and the optional overall deadline. `TimeoutStage` is chosen by caller-position (headers not yet received → `FirstByte`; a chunk gap → `Idle`).

- [ ] **Step 5: Implement `mock_http.rs`** — `TcpListener` on `127.0.0.1:0`, scripted responses (200 JSON, 200 SSE, 302, 429, 5xx, never-send, headers-then-stall, abrupt disconnect) and the milestone channel.

- [ ] **Step 6: Run the tests**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client -- --test-threads=1`
Expected: PASS.

- [ ] **Step 7: Commit**

```bash
git add crates/openagent-runtime/src/config/agent/http.rs crates/openagent-runtime/src/gateway/client/http.rs crates/openagent-runtime/src/gateway/tests
git commit -m "feat(gateway): shared async transport, auth policy helpers, redirect rejection"
```

**Risks:** the only existing-file change is the two helper extractions — `apply_auth` must stay byte-identical (T-auth-1 pins it); the 302 path must never emit a second request; the keepalive-resets-idle rule must be proven by T-deadline-3 before any claim about long reasoning streams is written. **Independent?** Yes after Tasks 2 and 6.

---

### Task 8: `GatewayClient` facades and caller-thread event pump (Slice 8)

**Files:**
- Create/replace: `crates/openagent-runtime/src/gateway/client/mod.rs`
- Test: `crates/openagent-runtime/src/gateway/tests/client.rs` (append)

**Interfaces:**
- Consumes: everything from Tasks 2–7.
- Produces:
  - `GatewayClient::new(runtime: Arc<GatewayRuntime>, limits: GatewayLimits) -> Arc<Self>`
  - `probe(&self, req: DiscoveryRequest, cancel: &CancelToken) -> Result<ProbeOutcome, GatewayError>`
  - `discover(&self, req: DiscoveryRequest, cancel: &CancelToken) -> Result<Vec<ModelConfig>, GatewayError>`
  - `complete(&self, req: GatewayRequest, cancel: &CancelToken) -> Result<CompletionOutcome, GatewayError>`
  - `stream<F: FnMut(&GatewayEvent)>(&self, req: GatewayRequest, cancel: &CancelToken, sink: F) -> Result<GatewayOutcome, GatewayError>`
  - `GatewayEvent::Provider(NormalizedStreamEvent)`

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn reentrant_call_returns_reentrant_error() { /* T-reentrant-1: from inside a tokio runtime -> ReentrantCall, no panic */ }
#[test] fn stream_delivers_all_events_before_terminal() { /* ordering: sink sees N events, then Ok(outcome) */ }
#[test] fn stream_returns_exactly_one_terminal_on_success_and_error() { /* Review Focus 1: 200 empty body -> one terminal, FinishReason::Stop */ }
#[test] fn slow_consumer_backpressures_without_dropping_events() { /* T-chan-1: 256 cap, no drops, a second concurrent request still progresses */ }
#[test] fn cancelled_while_connecting_returns_cancelled() { /* T-cancel-1 barrier: ListenerConnected, never respond */ }
#[test] fn cancelled_during_first_byte_wait_returns_cancelled() { /* T-cancel-2 barrier: headers delayed */ }
#[test] fn cancelled_mid_stream_returns_cancelled_once() { /* T-cancel-3 barrier: FramesSent(2) */ }
#[test] fn cancelled_while_blocked_on_full_channel_returns_cancelled() { /* T-cancel-4 */ }
#[test] fn mock_observes_connection_close_after_cancel() { /* T-cancel-5: records elapsed ms; asserts connection_closed arrives */ }
#[test] fn dropping_the_receiver_aborts_the_request() { /* T-cancel-7: sink drop -> SinkClosed */ }
#[test] fn panicking_sink_releases_budget_and_aborts() { /* Review Focus 2: catch_unwind; budget available again */ }
#[test] fn shared_token_cancels_two_concurrent_requests() { /* Review Focus 3 */ }
#[test] fn shutdown_with_inflight_stream_returns_true_within_bound() { /* T-shutdown-1 */ }
#[test] fn complete_returns_unrecognized_for_unsupported_payload() { /* Review Focus 5: DecodedCompletion::Unrecognized, never Normalized */ }
#[test] fn complete_and_stream_agree_on_delta_shaped_payload() { /* T-decode-1: identical finish/usage/response_id */ }
```

- [ ] **Step 2: Run and confirm failure**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client -- --test-threads=1`
Expected: FAIL — `GatewayClient` missing.

- [ ] **Step 3: Implement the facade** in `client/mod.rs`:
  - re-entrancy check (`Handle::try_current().is_ok()` → `ReentrantCall`);
  - shutdown check (`runtime.is_shutdown()` → `Shutdown`);
  - `stream()` spawning the task, `mpsc::channel(limits.event_channel_capacity)`, a `oneshot` for the
    terminal result, and the caller loop `while let Some((event, ticket)) = rx.blocking_recv() { sink(&event); drop(ticket); }` then `terminal_rx.blocking_recv()`;
  - `complete()` reusing the same transport with `DecodeMode::Complete`, folding decoded events into
    `GatewayOutcome`, and producing `DecodedCompletion::Unrecognized` when the adapter produced zero events;
  - `probe()` using `health_endpoint` and sending **no** credential; `discover()` using `discovery_endpoint`.

- [ ] **Step 4: Run the tests**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client -- --test-threads=1`
Expected: PASS (all).

- [ ] **Step 5: Commit**

```bash
git add crates/openagent-runtime/src/gateway/client/mod.rs crates/openagent-runtime/src/gateway/tests/client.rs
git commit -m "feat(gateway): GatewayClient sync facades with caller-thread sink and terminal ordering"
```

**Risks:** the ordering contract (drop sender → send terminal → caller drains first) and backpressure cancellation are the two subtle points. **Independent?** No — depends on Tasks 2–7.

---

### Task 9: Live Bifrost verification, documentation, final gates (Slice 9)

**Files:**
- Modify: `crates/openagent-runtime/src/gateway/tests/client.rs` (add the ignored live test)
- Modify: `docs/known-gaps.md` (record the Phase 2 foundation status)

**Interfaces:**
- Consumes: the full Task 8 surface.

- [ ] **Step 1: Add the ignored live test**

```rust
#[test]
#[ignore = "requires a running Bifrost; set OPENAGENT_LIVE_GATEWAY=1"]
fn live_bifrost_probe_discover_and_cancel_stream() { /* probe Healthy; discover > 0; one short stream cancelled after 2 frames */ }
```
It reads `OPENAGENT_LIVE_GATEWAY` and the virtual key from the environment at run time; it writes nothing.

- [ ] **Step 2: Run the default suite and confirm the live test is skipped**

Run: `cargo test -j 1 -p openagent-runtime gateway::tests::client -- --test-threads=1`
Expected: all pass; the live test reported as ignored.

- [ ] **Step 3: Run the live test only if Bifrost is running**

Run: `OPENAGENT_LIVE_GATEWAY=1 cargo test -j 1 -p openagent-runtime gateway::tests::client::live_bifrost_probe_discover_and_cancel_stream -- --ignored --test-threads=1`
Expected: PASS, or skipped with a clear message when the env var is unset.

- [ ] **Step 4: Update `docs/known-gaps.md`** with one line recording that the Phase 2 async gateway
  foundation exists and is unreferenced by production until Phase 4.

- [ ] **Step 5: Run every gate**

Run:
```bash
cargo fmt --all -- --check
cargo clippy -j 1 --workspace --all-targets -- -D warnings
cargo test -j 1 --workspace -- --test-threads=1
node scripts/guardrails/run.mjs
```
Expected: all green.

- [ ] **Step 6: Commit**

```bash
git add crates/openagent-runtime/src/gateway/tests/client.rs docs/known-gaps.md
git commit -m "test(gateway): ignored live Bifrost smoke and Phase 2 documentation"
```

**Risks:** the live test must stay opt-in and non-destructive. **Independent?** Yes, last.

---

## Dependency graph and execution order

```text
Task 1 (deps + measurements)
  ├── Task 2 (types, limits, errors, credential)
  │     ├── Task 4 (runtime)   ← also needs Task 3
  │     ├── Task 5 (admission) ← also needs Task 3
  │     ├── Task 6 (decode)
  │     └── Task 7 (http)      ← also needs Task 6
  │           └── Task 8 (facades) ← needs 2,3,4,5,6,7
  │                 └── Task 9 (live + docs)
  └── Task 3 (CancelToken)
```

Hard sequencing (cannot be parallelised safely): **1 → 2 → {3, 6} → {4, 5, 7} → 8 → 9**.
Tasks 3, 5 and 6 may run concurrently after Task 2; Task 4 needs Task 3; Task 7 needs Task 6;
Task 8 needs all of them.

## Execution strategy (recommended)

**Subagent-driven**, one task per fresh subagent with a fresh reviewer between tasks. The tasks share
exact interfaces (`CancelToken`, `Admission`, the HTTP builder) and a mistake in one propagates into
Task 8's ordering and cancellation tests. Each task ends with its own commit and gate.

## Measurable acceptance criteria

- AC-1 `Cargo.lock` changes only the existing `tokio` entry; no new crate; `tokio-macros` still absent.
- AC-2 Task 1's build measurements (clean, incremental, peak working set) are recorded.
- AC-3 all Task 2–8 tests pass under `cargo test -j 1 --workspace -- --test-threads=1`.
- AC-4 `cargo clippy -j 1 --workspace --all-targets -- -D warnings` clean.
- AC-5 `cargo fmt --all -- --check` clean.
- AC-6 `node scripts/guardrails/run.mjs` passes all seven checks.
- AC-7 no file under `apps/desktop`, `features/`, `crates/openagent-runtime/src/session/`,
  `crates/openagent-runtime/src/mcp/` or `crates/openagent-protocol/` is modified.
- AC-8 `cargo doc` shows no new `pub` items; every new item is `pub(crate)`.
- AC-9 the ignored live Bifrost test passes when explicitly enabled and is skipped by default.
- AC-10 no `unwrap`/`expect`/`panic!`/`unsafe` in any new file.

## Rollback strategy

- Whole phase: delete `gateway/client/`, `gateway/tests/{client,mock_http}.rs`, the module declaration in
  `gateway/mod.rs`, restore the two auth helpers in `config/agent/http.rs`, and drop the `tokio` line from
  `crates/openagent-runtime/Cargo.toml`. No data migration exists.
- Per task: revert that task's commit; nothing outside `gateway/client/` depends on it except Task 8.

## Unresolved risks

1. **Build-delta measurement** is a result, not an assumption — if `rt` unexpectedly pulls a new crate,
   the plan pauses before Task 2.
2. **`#[allow(dead_code)]` on the `client` module** is a temporary single-line suppression; if rejected,
   the alternative is a feature-gated scaffold, which changes the package manifest and needs re-approval.
3. **`poll_fn` wakeup correctness** is subtle; the 1 000-iteration stress test (Task 3) is the guard.
4. **Windows socket close latency** for T-cancel-5 is recorded, not promised; a slow close is reported,
   not failed.
5. **Task 8 ordering** (drain before terminal) is the most failure-prone surface; its tests lead that
   task's review.
