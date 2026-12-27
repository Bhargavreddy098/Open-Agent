# OpenAgent LLM Gateway — Technical Design Specification

> **Status:** Approved with mandatory amendments (no application source files modified yet; Phase 1 implementation plan written separately under `docs/superpowers/plans/`).
> **Date:** 2026-12-25
> **Approved decisions:**
> - **D1 (amended):** Isolated async `reqwest` + minimal Tokio runtime, gated on verified Cargo feature requirements (`rt`, `time`, `sync`, and `macros` if `tokio::select!` is used), runtime lifecycle, concurrent execution, GPUI isolation, Windows build impact, and cancellation semantics.
> - **D2:** Option A — retain stateless canonical transcript replay; remove dead `continuation.json` write after compatibility verification (Phase 2/3).
> - **D3 (amended):** Option A — allow `BIFROST_VIRTUAL_KEY` environment fallback **strictly for explicitly configured loopback endpoints** (`127.0.0.1`, `localhost`, `::1`). Require OS keychain credentials and HTTPS for remote gateways by default. Disable redirects and bind credentials to their configured endpoints.
> - **D4:** Option B — execute **Phase 1 only** after the Phase 1 implementation plan is approved.

---

## 1. Intent, Goals, Non-Goals, and Anti-Goals

OpenAgent needs a single, trustworthy, provider-independent LLM gateway architecture in `openagent-runtime` supporting three explicit connection modes:

1. **Self-hosted Gateway (`SelfHostedGateway`)** — direct HTTP connection to a user-owned gateway such as the running Kiri Docker `openagent-bifrost` container at `http://127.0.0.1:8080/v1`, authenticating with `x-bf-vk` (`AuthHeaderMode::BifrostVirtualKey`) or `Bearer`.
2. **Managed Organization Backend (`ManagedBackend`, optional / dev-only today)** — optional proxy (e.g. `backend/server.mjs` at `http://127.0.0.1:8787`), activated only when `OPENAGENT_MANAGED_GATEWAY_URL` is set or explicitly enabled by the user. **Treated as development-only until production authentication, TLS, token expiry, revocation, tenant isolation, and quotas are implemented.**
3. **Direct BYOK Providers (`Byok`)** — direct upstream connections (`OpenAI`, `Anthropic`, `Gemini`, `OpenRouter`, `Custom`).

### Goals
- Unblock direct connectivity to the existing Kiri `openagent-bifrost` container without modifying Docker configuration, container data, or existing user records.
- Establish a single provider-independent `GatewayClient` and concrete `ProviderAdapter` enum serving main turns, subagents, model discovery, health checks, and future LLM tasks (Phases 2–3).
- Eliminate cross-host credential leakage via redirects and untrusted env fallbacks across all existing HTTP paths (Phase 1).
- Normalize provider-specific token usage without cached-token or reasoning-token double counting, distinguishing unknown pricing from explicit zero cost and recording honest accounting for failed/cancelled/retried/partial requests.

### Non-Goals
- No new background daemon, proxy service, or direct reads/writes to Bifrost's private `config.db`.
- No modification to Docker Compose or the running Kiri `openagent-bifrost` container.
- No `Box<dyn ProviderAdapter>` plugin trait (closed 4-protocol enum suffices).
- No server-side `previous_response_id` continuation state machine (D2: Option A).
- No unrelated frontend redesign or theme changes.

### Anti-Goals
- Claiming zero build overhead or guaranteed physical socket closure without benchmark/test evidence.
- Claiming upstream request deduplication from local SQLite idempotency (pre-output retries can still incur upstream cost).
- Migrating all production traffic onto the unified path before provider adapters pass contract tests and achieve full recovery/streaming/tool-calling/billing parity.
- Treating `backend/server.mjs` as production-ready authentication or multi-tenant isolation.

---

## 2. Verified Facts vs Assumptions

| Topic | Status | Evidence |
| --- | --- | --- |
| Transitive `tokio` in `Cargo.lock` | **Verified** | `cargo tree -p openagent-runtime -i tokio` shows `tokio v1.54.2` is already compiled and linked via `reqwest 0.12.28` / `hyper 1.13.1` / `hyper-rustls` / `tokio-rustls` / `tower`. |
| `tokio::select!` feature requirement | **Verified** | `tokio-1.54.2/Cargo.toml` defines `macros = ["tokio-macros"]`. `rt`, `time`, and `sync` alone do **not** provide `tokio::select!`; either add `macros` or poll with `futures_util` / `std::future::poll_fn`. |
| `reqwest::blocking` `read_timeout` | **Verified (refuted)** | `reqwest-0.12.28/src/blocking/client.rs` has **no** `read_timeout` method (0 matches). It only exposes `timeout` (total deadline, default 30 s) and `connect_timeout`. |
| `reqwest` async `read_timeout` and `chunk()` | **Verified** | `reqwest-0.12.28/src/async_impl/client.rs:1453` exposes `pub fn read_timeout(Duration)` (per-read, resets on successful read). `async_impl/response.rs:315` exposes `pub async fn chunk(&mut self) -> crate::Result<Option<Bytes>>` without requiring the `"stream"` feature. `retry::never()` exists at `retry.rs:85`. |
| `reqwest` redirect credential leak | **Verified** | `reqwest-0.12.28/src/redirect.rs:239-247` (`remove_sensitive_headers`) strips only `AUTHORIZATION`, `COOKIE`, `cookie2`, and `PROXY_AUTHORIZATION` on cross-host redirects. It does **not** strip `x-bf-vk`, `x-api-key`, or `x-goog-api-key`. Default policy follows up to 10 redirects. |
| `gpui-kit` API key masking API | **Verified** | `gpui-base-1.0.0/src/input/base/state.rs:15848,15854` provides `InputState::masked(mut self, bool) -> Self` and `InputState::set_masked(&mut self, bool, &mut Window, &mut Context<Self>)`. `gpui-component-1.0.0/src/input/input.rs:470` provides `Input::mask_toggle(mut self) -> Self` with built-in accessible toggle button. |
| `mcp/http.rs` dependency on `reqwest::blocking` | **Verified** | `crates/openagent-runtime/src/mcp/http.rs:4` imports `reqwest::blocking::Client`. The `blocking` feature must remain enabled in `Cargo.toml` until MCP migrates separately. |
| Live Kiri Bifrost container | **Verified** | `openagent-bifrost` (`bifrost:local`) listens on `0.0.0.0:8080->8080/tcp`, mounts `C:\Users\bharg\bifrost-docker-data:/app/data`. `GET /health` → `200 {"components":{"db_pings":"ok"},"status":"ok"}`. `GET /v1/models` → `401` without auth, `200` with `187` models using root `.env` `BIFROST_VIRTUAL_KEY` via both `x-bf-vk` and `Authorization: Bearer`. Port `:8787` is not listening. |
| `store.json` current state | **Verified** | Contains `prov_1798131772095_78` (`openrouter`, keychain key, `defaultProviderId`), `managed` (`http://127.0.0.1:8787/v1`, no key), and stale `settings.gateway.url = "http://127.0.0.1:8080/v1"`. |
| Windows build impact of explicit `tokio` features | **Unverified** | Must be measured in Phase 2 (adding `macros` adds proc-macro compilation of `tokio-macros`). Do not claim zero build overhead before measuring. |
| Physical TCP socket closure timing on future drop | **Unverified** | Dropping a `reqwest::Response` cancels polling and releases hyper's connection/stream, but physical FIN/RST arrival on Windows/loopback and pooled keepalive reuse must be verified by integration test in Phase 2. |
| Kiri Bifrost `stream_options.include_usage` support | **Unverified** | Must be tested live against `http://127.0.0.1:8080/v1/chat/completions` in Phase 1 live verification (not assumed). |

---

## 3. Connection Modes & Boundary Architecture

```text
+-------------------------------------------------------------------------------+
| Desktop Shell & Settings (apps/desktop, features/settings)                    |
|  - ProviderSourceKind: Byok | SelfHostedGateway | ManagedBackend              |
|  - Self-hosted Bifrost preset: http://127.0.0.1:8080/v1, x-bf-vk (keychain)   |
|  - ManagedBackend: opt-in only (env OPENAGENT_MANAGED_GATEWAY_URL or user)    |
|  - Direct BYOK: OpenAI, Anthropic, Gemini, OpenRouter, Custom                 |
|  - Masked API key input (.masked(true) + .mask_toggle())                      |
+---------------------------------------+---------------------------------------+
                                        |
                                        v
+-------------------------------------------------------------------------------+
| openagent-runtime                                                             |
|  - Phase 1: hardened existing HTTP clients (redirect::Policy::none(),         |
|             credential endpoint binding, scoped loopback BIFROST_VIRTUAL_KEY, |
|             Bifrost /health + /v1/models discovery, drop is_local heuristic)  |
|  - Phase 2+: single GatewayClient over isolated GatewayRuntime (Tokio),       |
|              typed GatewayError, RecoveryCoordinator, RetryPolicy,            |
|              main turns + subagents unified AFTER adapter parity tests pass   |
+-------------+-------------------------+-------------------------+-------------+
              |                         |                         |
       SelfHostedGateway          ManagedBackend                Byok
      (direct to Bifrost)      (DEV-ONLY optional)        (direct upstream)
              |                         |                         |
              v                         v                         v
+-------------------------+  +----------------------+  +------------------------+
| Kiri Bifrost (:8080)    |  | backend/server.mjs   |  | OpenAI / Anthropic /   |
| - Owns upstream keys    |  | (:8787, dev-only)    |  | Gemini / OpenRouter /  |
| - Owns virtual keys &   |  | - Needs real auth,   |  | Custom OpenAI-compat   |
|   server retry/fallback |  |   TLS, expiry,       |  +------------------------+
| - Desktop sends x-bf-vk |  |   revocation, tenant |
|   (unchanged container) |  |   isolation, quotas  |
+-------------------------+  +----------------------+
```

### Mandatory boundary rules
- **Existing Kiri Bifrost container is untouched:** Do not edit `docker-compose.yml`, `backend/bifrost/config.json`, or files under `C:\Users\bharg\bifrost-docker-data\`.
- **`backend/server.mjs` is development-only:** Do not present it as production authentication, tenant isolation, or quota enforcement.
- **No silent destruction:** Existing user provider records, sessions, messages, transcripts, and keychain credentials are preserved on upgrade.

---

## 4. Credential Security, Endpoint Binding & Redirect Protection (Amended D3)

1. **Disable redirects on LLM HTTP clients:**
   - Apply `.redirect(reqwest::redirect::Policy::none())` in `config/agent/http.rs` (`build_client`, `build_stream_client`) and `gateway/transport/convert.rs` (`build_gateway_client`) in **Phase 1**, and in the async `GatewayClient` builder in **Phase 2**.
   - Any `3xx` response fails closed with a clear, secret-scrubbed error naming the status code and never forwarding `x-bf-vk`, `x-api-key`, `x-goog-api-key`, or `Authorization`.
2. **Endpoint binding for credentials:**
   - Parse endpoint URLs cleanly (reject embedded userinfo such as `http://user:pass@host` and non-`http`/`https` schemes).
   - **Loopback check** (`is_loopback_endpoint(base_url)`): true **only** when the parsed host is `127.0.0.1`, `localhost`, or `::1` (strict host parsing — never `.contains("127.0.0.1")` or `.contains("bifrost")`!).
   - **Remote HTTPS requirement:** For `SelfHostedGateway` endpoints with a non-loopback host, require `https://` by default when saving a provider in Settings/shell (with no silent plaintext HTTP credential transmission to remote hosts).
   - **Credential resolution precedence:**
     1. OS keychain (`SecretStore`) keyed by `provider_id` (always wins).
     2. Session-memory fallback (only when OS keychain is unavailable, with existing warning).
     3. Scoped env fallback:
        - `BIFROST_VIRTUAL_KEY`: read **only** when `source_kind == ProviderSourceKind::SelfHostedGateway` **AND** `auth_header_mode == AuthHeaderMode::BifrostVirtualKey` **AND** `is_loopback_endpoint(base_url)` is `true`. **Remote gateways require OS keychain credentials by default** (no env fallback for remote hosts).
        - `OPENAI_API_KEY` → `api.openai.com` host exact/subdomain match.
        - `ANTHROPIC_API_KEY` → `api.anthropic.com` host exact/subdomain match.
        - `GEMINI_API_KEY` → `generativelanguage.googleapis.com` host exact/subdomain match.
        - `OPENROUTER_API_KEY` → `openrouter.ai` host exact/subdomain match.
        - `DEEPSEEK_API_KEY` → `api.deepseek.com` host exact/subdomain match.
        - All other hosts → `None`.
3. **Secret redaction & input masking:**
   - Register every resolved credential with `register_redaction_value()`.
   - Never persist raw keys or virtual keys in `store.json`, logs, diagnostics, crash reports, or subprocess (`bash`) env.
   - Mask the API key input inline with `InputState::masked(true)` and `Input::mask_toggle()`.

---

## 5. Async Runtime & Unified `GatewayClient` (Amended D1 — Phase 2)

- **Cargo features to verify explicitly during Phase 2 setup:**
  - `tokio = { version = "1", default-features = false, features = ["rt", "time", "sync"] }` (plus `"macros"` **only** if using `tokio::select!`, or avoid `"macros"` by using an explicit cancellation poll combinator via `std::future::poll_fn` / `futures_util` — evaluate compile cost in Phase 2!).
  - `reqwest = { version = "0.12", default-features = false, features = ["json", "rustls-tls", "blocking"] }` (keep `"blocking"` until `mcp/http.rs` migrates separately).
  - Verify `enable_io()` works under minimal `tokio` features without pulling `rt-multi-thread`, `fs`, `process`, or `signal`.
- **Runtime lifecycle:**
  - Single named OS thread (`"openagent-gateway-rt"`) owned by `GatewayRuntime`, running a `current_thread` Tokio runtime.
  - Synchronous facade on `GatewayClient` (`discover_models`, `probe_health`, `complete`, `stream`) so GPUI's `smol` executor and UI thread never touch Tokio context directly.
  - Explicit shutdown signal + bounded join timeout on `Drop`.
  - Concurrent multiplexing across main turns, subagents, and discovery on the isolated runtime thread.
- **Cancellation & timeouts:**
  - `connect_timeout` (10 s default, clamped 5–30 s).
  - `first_byte_timeout` (60 s default) before response headers arrive.
  - `read_timeout` (per-chunk idle timeout, e.g. 180 s, resets on every received byte including `: keepalive` SSE comments; never kills an actively streaming response).
  - `CancelToken` wakes the waiting chunk future immediately and drops the `Response` (verify socket teardown behavior on Windows loopback via mock server test; do not claim instant physical FIN/RST across all OSes/proxies).
  - UTF-8 carryover decoder (holds incomplete trailing multi-byte sequence before `SseDecoder::push_chunk`).
  - Bounded event channel (capacity 256) between gateway and UI pump for backpressure.

---

## 6. Retry Coordination & Upstream Attempt Budgets (Amendment 2)

**Critical distinction:**
- **Local billing idempotency** (`billed_request_id(run_id, turn_index, attempt)` + SQLite `ON CONFLICT(request_id) DO NOTHING`) prevents **duplicate local ledger rows** for the same recorded attempt.
- It does **not** guarantee upstream deduplication! Any pre-output retry (e.g. after timeout, 502/503, dropped connection after server accepted request) **can still incur upstream provider cost**.

**Coordinated retry policy:**
- Disable Reqwest's hidden automatic retries (`.retry(reqwest::retry::never())`) so OpenAgent owns the single client retry layer.
- Define an explicit bounded **attempt budget** per turn (`max_total_attempts` across primary + fallbacks, default `3`; e.g. `1` initial + at most `2` retries/fallbacks).
- When `source_kind == SelfHostedGateway` (Bifrost may already perform server-side retries/fallbacks), default client-side retry budget conservatively (e.g. honor `Retry-After` on `429`, avoid multiplying client retries × Bifrost retries, and document the combined worst-case `client_attempts * server_attempts`).
- Explicit failure classification (`GatewayError`) drives whether retry is allowed:
  - **Pre-output only:** once `StreamGuard.emitted_any_output == true`, always `HardStop` (zero retry, zero fallback).
  - `401`/`403`/`404`/`410`: no same-target retry; advance to next fallback only if configured and budget remains.
  - `429`: retry with clamped `Retry-After` (max 30 s) or exp backoff + jitter, within budget.
  - `5xx` / connect / pre-output idle timeout: retry within budget; warn in notice when upstream execution may already have started (unknown outcome).
  - `400`/`422`: handled by `RecoveryCoordinator` (max 1 rewrite per error class per turn).

---

## 7. Provider Adapters, Canonical IR & Legacy Retirement Gate (Amendment 4)

- **Strict migration gate:** Fix and contract-test all 4 adapters **before** switching all production traffic onto the unified execution path. Retire `turn/stream/{http,sse}.rs` and `use_gateway_transport` **only after** recovery, streaming, tool-calling, and billing parity tests pass.
- **Adapter fixes (Phase 3):**
  - `gemini.rs`: map `tool_call_id` → declared `functionCall.name` for `functionResponse.name`; coalesce consecutive tool/user turns; `toolConfig` + `responseSchema`.
  - `anthropic.rs`: capture `thinking` block start + `signature_delta` → complete `OpaqueBlock`; coalesce consecutive tool/user turns; `tool_choice`.
  - `openai_chat.rs`: `tool_choice`, `response_format`, capability-gated `reasoning_content` replay, mixed user/tool ordering.
  - `openai_responses.rs`: `response.function_call_arguments.delta`, `response.incomplete` finish mapping, `text.format`.
  - `convert.rs`: preserve `Image` blocks.
  - Remove dead `continuation.json` write only after verifying zero readers exist across the workspace (D2: Option A).

---

## 8. Usage Accounting & Honest Billing Semantics (Amendment 5)

Each adapter normalizes raw usage into **mutually exclusive billing buckets** before cost computation:

| Provider | Raw `input` includes cached? | Raw `output` includes reasoning? | Billable uncached input | Billable output |
| --- | --- | --- | --- | --- |
| OpenAI Chat / Responses | **Yes** | **Yes** | `input.saturating_sub(cached_read)` | `output` |
| Anthropic Messages | **No** | N/A (`0`) | `input` | `output` |
| Gemini `usageMetadata` | **Yes** | **No** (`thoughtsTokenCount` separate) | `input.saturating_sub(cached_read)` | `output.saturating_add(reasoning)` |

**Honest billing rules:**
1. **Unknown pricing ≠ zero cost:** Record `CostBasis::MissingPricingExplicitZero` (and display `"Unpriced"`, never `"$0.00"`) when neither per-model `ModelPricingMeta` nor user rates exist.
2. **Failed / cancelled / retried / partial requests:**
   - Pre-200 HTTP failures with no usage returned: do **not** fabricate priced billing rows; record attempt status / diagnostic count (and surface that upstream cost may still apply for ambiguous post-send timeouts).
   - Cancelled or mid-stream-failed requests **with partial output** (no final provider usage frame): record `UsageSource::Estimated` with explicit `partial: true` / `outcome` metadata (in `raw_usage_json`) and honest notice that final upstream charges may differ.
   - Retried requests that returned usage on the winning attempt record the winning attempt's `request_id`; earlier ambiguous attempts are logged as retried/unknown outcome, never silently claimed free.
3. **Attribution consistency:** Pass `served_provider_override` and `served_model_override` on **both** `UsageSource::Provider` and `UsageSource::Estimated` rows, and record subagent requests (both `Provider` and `Estimated`) in SQLite `billed_usage`.

---

## 9. Backward Compatibility & Migration

- `ProviderConnection.source_kind` uses `#[serde(default)]` and infers cleanly on load from existing records:
  - `id == "managed"` or `provider_preset == Some("Managed Gateway")` → `ManagedBackend`.
  - `provider_preset == Some("Bifrost Local")` or `auth_header_mode == AuthHeaderMode::BifrostVirtualKey` → `SelfHostedGateway`.
  - Otherwise → `Byok`.
- Existing `prov_*` BYOK entries (e.g. `openrouter`), OS keychain secrets, sessions, messages, transcripts, and `openagent.sqlite` remain untouched.
- Existing `"managed"` record (`http://127.0.0.1:8787/v1`) is **not** deleted; startup simply stops auto-creating it or spamming 30 s retries when `OPENAGENT_MANAGED_GATEWAY_URL` is unset and the user has not opted in.
- Phase 1 ships independently as a working, tested slice without touching the Phase 2–4 runtime internals.

---

## 10. High-Level Roadmap Across Phases

- **Phase 1 (planned in detail now):** Self-hosted Bifrost connectivity, `ProviderSourceKind`, backward-compatible migration, remove Bifrost ban & destructive cleanup, redirect protection + credential endpoint binding across existing HTTP paths, scoped loopback `BIFROST_VIRTUAL_KEY` fallback, opt-in managed backend, Bifrost `/health` + `/v1/models` discovery, remove `localhost` `stream_usage` heuristic, masked API key input, live smoke test against Kiri `openagent-bifrost`.
- **Phase 2 (future plan):** Verify exact Tokio features (`macros` vs poll combinator), build isolated `GatewayRuntime` + `GatewayClient` + typed `GatewayError` + `RetryPolicy` (attempt budgets) + `RecoveryCoordinator` + UTF-8 chunk decoder, measure Windows build impact and test socket teardown.
- **Phase 3 (future plan):** Fix and contract-test all 4 provider adapters (`gemini`, `anthropic`, `openai_chat`, `openai_responses`), image preservation, `ResponseFormat`, normalized billing buckets (unknown pricing vs zero, partial/cancelled/retried accounting), subagent parity; then migrate main turns + subagents and retire `turn/stream/{http,sse}.rs` + dead `continuation.json` write.
- **Phase 4 (future plan):** Strict `provider_id` catalog ownership, deduplicate `AuthHeaderMode::default_for_api_kind()`, remove dead settings inputs and stale defaults/docs, harden dev-only `backend/server.mjs` (`pathToFileURL`, idle SSE timeout, atomic `tokens.json`, `/v1/models` timeout, scoped usage) and document production-auth prerequisites.
