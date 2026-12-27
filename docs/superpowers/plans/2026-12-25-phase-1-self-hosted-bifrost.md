# Phase 1: Self-Hosted Bifrost Connectivity & Connection Mode Foundations Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Enable safe, direct connectivity from OpenAgent Desktop to the existing self-hosted Kiri Bifrost container (`http://127.0.0.1:8080/v1`) with explicit connection modes, redirect protection, strict loopback-only `BIFROST_VIRTUAL_KEY` fallback, opt-in managed backend activation, Bifrost health/model discovery, removal of the `localhost` `stream_usage` heuristic, and masked API key input — without modifying Docker config, user data, or migrating Phase 2+ streaming internals.

**Architecture:** Introduce `ProviderSourceKind` (`Byok`, `SelfHostedGateway`, `ManagedBackend`) on `ProviderConnection` with backward-compatible serde defaults and non-destructive startup loading. Harden all existing blocking `reqwest` HTTP clients against cross-host redirect header leakage (`redirect::Policy::none()`) and enforce strict URL/endpoint binding before sending credentials or reading `BIFROST_VIRTUAL_KEY`. Keep `backend/server.mjs` opt-in and explicitly documented as development-only.

**Tech Stack:** Rust (Edition 2024, MSRV 1.85), `gpui-kit = "1.0.0"` (`gpui-base` `InputState::masked`, `gpui-component` `Input::mask_toggle`), `reqwest = "0.12.28"` (existing `blocking` + `rustls-tls`), `keyring = "3.6.3"`, `serde`/`serde_json`, `cargo test -j 1`.

**Spec:** [2026-12-25-openagent-llm-gateway-design.md](../specs/2026-12-25-openagent-llm-gateway-design.md)

## Global Constraints

- **No `unsafe` code** outside `crates/openagent-sandbox-windows` (`unsafe_code = "forbid"` workspace lint).
- **Strict Clippy:** `clippy::all = "warn"`, `clippy::pedantic = "warn"`, `unwrap_used = "warn"`, `expect_used = "warn"`, `panic = "warn"`; run `cargo clippy -j 1 --workspace --all-targets -- -D warnings`.
- **Formatting:** Edition `2024`, `max_width = 100`, `tab_spaces = 4` (`cargo fmt --all -- --check`).
- **Four-tier DAG:** `features/settings` must **not** depend on `openagent-runtime` or do direct I/O; wire callbacks via `apps/desktop`.
- **No new crates / no Docker changes:** Do **not** edit `Cargo.toml` dependencies, `docker-compose.yml`, `backend/bifrost/config.json`, or `C:\Users\bharg\bifrost-docker-data\`.
- **Single-thread Windows test flag:** Run tests with `cargo test -j 1 ... -- --test-threads=1` to avoid `os error 1455` paging-file exhaustion.
- **Secret hygiene:** Never persist raw API keys or `BIFROST_VIRTUAL_KEY` into `store.json`, logs, errors, or shell subprocess env. Wrap/mask/redact with existing helpers (`mask_secret`, `redact_secrets`, `register_redaction_value`).
- **Preserve user data:** Existing `openrouter` provider, keychain entries, sessions, messages, transcripts, and `openagent.sqlite` must stay intact.
- **Scope boundary:** Phase 1 **only**. Do **not** add `tokio` to `Cargo.toml`, refactor `turn/stream/{http,sse}.rs`, touch `subagent/runner.rs`, or start Phase 2–4 work.

## Review Focus

Five failure modes implied by the spec that could silently break Phase 1 unless explicitly pinned by tests:

1. **Spoofed loopback / embedded-userinfo URLs:** e.g. `http://127.0.0.1.evil.com/v1`, `http://localhost@evil.com/v1`, or `https://evil.com/127.0.0.1/v1` must **not** be treated as loopback endpoints and must **never** receive `BIFROST_VIRTUAL_KEY` from env fallback.
2. **Remote HTTP Bifrost save:** Saving a `SelfHostedGateway` pointing to `http://gateway.example.com/v1` (non-loopback plaintext HTTP) must be rejected by default instead of transmitting `x-bf-vk` over plaintext HTTP.
3. **Cross-host `3xx` redirect leaking `x-bf-vk` / `x-api-key` / `x-goog-api-key`:** `reqwest`'s default redirect handler only strips `Authorization`/`Cookie`. Every Phase 1 HTTP client builder must set `redirect::Policy::none()` and fail closed on `3xx`.
4. **Legacy `store.json` without `sourceKind`:** Upgrading an existing `store.json` containing `"managed"`, `"Bifrost Local"`, `authHeaderMode: "x-bf-vk"`, or `"openrouter"` must deserialize cleanly and infer the correct `ProviderSourceKind` without deleting any user provider or model.
5. **Local OpenAI-compatible server rejecting `stream_options`:** After removing the `is_local` `stream_usage = false` heuristic, a local server returning `400` mentioning `stream_options` must still be handled safely (note: `open_openai_stream` already disables `stream_options` on 400/422 and retries; pin both `discovery.rs` and `transport/stream.rs` behaviors in tests).

---

## File Structure & Responsibility Map (Phase 1)

| File | Responsibility in Phase 1 |
| --- | --- |
| `crates/openagent-protocol/src/models/auth.rs` | Add `ProviderSourceKind` enum (`Byok`, `SelfHostedGateway`, `ManagedBackend`), `AuthHeaderMode::default_for_api_kind(ApiKind)`, `source_kind` field on `ProviderConnection` and `ProviderSaveRequest` with `#[serde(default)]` + inference helper. |
| `crates/openagent-protocol/src/models/mod.rs` & `lib.rs` | Re-export `ProviderSourceKind`. |
| `crates/openagent-protocol/src/models/provider.rs` | Fix `ModelCapabilities::conservative_for` so `stream_usage` no longer checks `localhost` / `127.0.0.1` on `model_id` (line 135). |
| `crates/openagent-runtime/src/config/agent/http.rs` | Add `redirect::Policy::none()` to `build_client` and `build_stream_client`; add strict URL validation helpers (`parse_endpoint_host`, `is_loopback_endpoint`, `validate_gateway_endpoint`) with zero string-substring hacks. |
| `crates/openagent-runtime/src/config/agent/mod.rs` | Re-export endpoint validation helpers for `secrets` and `apps/desktop`. |
| `crates/openagent-runtime/src/gateway/transport/convert.rs` | Add `redirect::Policy::none()` to `build_gateway_client`. |
| `crates/openagent-runtime/src/config/secrets/env.rs` & `store.rs` | Implement strictly scoped `BIFROST_VIRTUAL_KEY` fallback (only `SelfHostedGateway` + `BifrostVirtualKey` + `is_loopback_endpoint(base_url)`), exact host matching for BYOK env vars (rejecting spoofed hosts like `evil-openrouter.ai`), update stale doc comments, keep OS keychain precedence. |
| `crates/openagent-runtime/src/gateway/discovery.rs` | Remove `is_local` `stream_usage = false` heuristic; add `health_endpoint(base_url, source_kind)` and `probe_provider_health(...)` (probing `{root}/health` for `SelfHostedGateway` + optional auth check on `/models`). |
| `crates/openagent-runtime/src/gateway/managed.rs` | Add `is_managed_backend_configured()` (true only when `OPENAGENT_MANAGED_GATEWAY_URL` is non-empty); ensure `ManagedGatewayClient` uses hardened `build_client` (no redirects). |
| `crates/openagent-runtime/src/mcp/http.rs` | Confirm MCP HTTP client is out of scope (leave untouched unless needed) — keep `reqwest` `blocking` feature intact. |
| `apps/desktop/src/app/providers.rs` | Remove destructive `remove_legacy_bifrost_providers()` and `"bifrost"` URL ban; support saving `SelfHostedGateway` (with remote HTTPS gate & `BifrostVirtualKey` auth mode); make `sync_managed_gateway_on_startup()` opt-in only (do not auto-create/poll `:8787` unless configured/opted in); persist `source_kind`. |
| `apps/desktop/src/app/bootstrap.rs` | Update startup call comments / wire non-destructive managed opt-in check. |
| `apps/desktop/src/app/settings_wiring.rs` | Wire `Self-hosted Bifrost` health/test action if needed (reuse existing `on_save_provider_request` / `on_fetch_models`). |
| `features/settings/src/settings_view/{init.rs,gateway.rs,providers.rs}` | Add `Self-hosted Bifrost` preset (`http://127.0.0.1:8080/v1`, `BifrostVirtualKey`, `SelfHostedGateway`); mask `provider_api_key` with `.masked(true)` + `.mask_toggle()`; show `Managed Models` card accurately when opt-in backend is unconfigured; fix hidden `"managed"` count in `"Saved Providers (N)"`; clearly label optional managed backend as dev-only. |
| `backend/README.md` & `docs/known-gaps.md` | Document that `backend/server.mjs` is development-only until production auth/TLS/expiry/revocation/tenant isolation/quotas exist, and note Phase 1 Self-hosted Bifrost support. |

---

## Execution Order & Dependencies

```text
Task 1 (protocol: ProviderSourceKind + defaults)
   |
   +--> Task 2 (http.rs + convert.rs: redirect protection & strict endpoint helpers)
   |       |
   |       +--> Task 3 (secrets: strict loopback BIFROST_VIRTUAL_KEY + host matching)
   |       +--> Task 4 (discovery.rs: drop is_local heuristic + Bifrost /health probe)
   |       +--> Task 5 (managed.rs: opt-in activation check)
   |
   +--> Task 6 (apps/desktop/providers.rs: remove Bifrost ban, opt-in managed, save validation)
           |
           +--> Task 7 (features/settings: Self-hosted Bifrost preset, key masking, UI counts)
                   |
                   +--> Task 8 (docs + full workspace gates + live Kiri Bifrost verification)
```

---

### Task 1: Add `ProviderSourceKind` & `AuthHeaderMode::default_for_api_kind` with Backward Compatibility

**Files:**
- Modify: `crates/openagent-protocol/src/models/auth.rs`
- Modify: `crates/openagent-protocol/src/models/provider.rs:135`
- Modify: `crates/openagent-protocol/src/models/mod.rs` and `crates/openagent-protocol/src/lib.rs`
- Test: `crates/openagent-protocol/src/models/auth.rs` (inline `#[cfg(test)] mod tests`) or existing protocol tests file

**Existing behavior:** `ProviderConnection` has no `source_kind` field; callers infer mode via magic strings (`id == "managed"`, `provider_preset == Some("Managed Gateway")`, `"Bifrost Local"`). `AuthHeaderMode` mapping is duplicated in `apps/desktop/src/app/providers.rs:43-49` and `features/settings/src/settings_view/gateway.rs:433-440`. `ModelCapabilities::conservative_for` disables `stream_usage` when `model_id` contains `localhost`/`127.0.0.1`.

**Expected behavior:**
- `ProviderSourceKind` (`Byok`, `SelfHostedGateway`, `ManagedBackend`, `#[default] Byok`, `#[serde(rename_all = "snake_case")]`, `#[non_exhaustive]`) is exported from `openagent-protocol`.
- `ProviderConnection` and `ProviderSaveRequest` carry `#[serde(default)] pub source_kind: ProviderSourceKind`.
- `ProviderConnection::effective_source_kind(&self) -> ProviderSourceKind` returns `ManagedBackend` for `id == "managed"` / preset `"Managed Gateway"`, `SelfHostedGateway` for preset `"Bifrost Local"` / `"Self-hosted Bifrost"` / `auth_header_mode == AuthHeaderMode::BifrostVirtualKey`, otherwise `self.source_kind`.
- `AuthHeaderMode::default_for_api_kind(api_kind: ApiKind) -> Self` centralizes auth mode inference.
- `ModelCapabilities::conservative_for(ApiKind::OpenAiChatCompletions, _)` sets `stream_usage: true`.

**Interfaces:**
- Produces:
  - `pub enum ProviderSourceKind { Byok, SelfHostedGateway, ManagedBackend }`
  - `pub const fn AuthHeaderMode::default_for_api_kind(api_kind: ApiKind) -> Self`
  - `pub fn ProviderConnection::effective_source_kind(&self) -> ProviderSourceKind`
  - `ProviderSaveRequest::with_source_kind(mut self, kind: ProviderSourceKind) -> Self`
  - `ProviderSaveRequest::source_kind(&self) -> ProviderSourceKind`

- [ ] **Step 1: Write failing unit tests** covering:
  - Deserializing legacy `store.json` `ProviderConnection` JSON *without* `sourceKind` for: (a) `openrouter` → `effective_source_kind() == Byok`, (b) `id: "managed"` → `ManagedBackend`, (c) `providerPreset: "Bifrost Local"` or `authHeaderMode: "x-bf-vk"` → `SelfHostedGateway`.
  - Round-trip serde of explicit `sourceKind: "self_hosted_gateway"`.
  - `AuthHeaderMode::default_for_api_kind` returns `ApiKeyHeader` (Anthropic), `GoogleApiKeyHeader` (Gemini), `Bearer` (OpenAI Chat / Responses).
  - `ModelCapabilities::conservative_for(ApiKind::OpenAiChatCompletions, "127.0.0.1/my-model").stream_usage == true`.
- [ ] **Step 2: Run test to verify failure**
  - Run: `cargo test -j 1 -p openagent-protocol -- --test-threads=1`
  - Expected: FAIL (missing `ProviderSourceKind` / `default_for_api_kind` / `stream_usage` assertion).
- [ ] **Step 3: Implement minimal types and re-exports** in `auth.rs`, `provider.rs`, `models/mod.rs`, `lib.rs` (including doc comments per `missing_docs = "warn"`).
- [ ] **Step 4: Run tests to verify pass**
  - Run: `cargo test -j 1 -p openagent-protocol -- --test-threads=1`
  - Expected: PASS (all existing + new protocol tests).
- [ ] **Step 5: Commit**
  - `git add crates/openagent-protocol/`
  - `git commit -m "feat(protocol): add ProviderSourceKind and default_for_api_kind"`

**Risks / Rollback:** Low risk (additive `#[serde(default)]` fields). Rollback: `git revert` commit. Note: update any literal struct constructions of `ProviderConnection` across workspace in Task 6 (or keep compile green via checking `cargo check --workspace` — if workspace tests construct `ProviderConnection { ... }` without `source_kind`, add `source_kind: ProviderSourceKind::Byok` in the same commit or add a note!). *Check literal sites before committing so every commit compiles.*

---

### Task 2: Redirect Protection & Strict Endpoint Binding Helpers

**Files:**
- Modify: `crates/openagent-runtime/src/config/agent/http.rs`
- Modify: `crates/openagent-runtime/src/config/agent/mod.rs`
- Modify: `crates/openagent-runtime/src/gateway/transport/convert.rs:177-184`
- Test: `crates/openagent-runtime/src/config/agent/tests.rs`

**Existing behavior:** `build_client`, `build_stream_client`, and `build_gateway_client` allow up to 10 cross-host redirects (`reqwest` default). On redirect, `reqwest` strips `Authorization`/`Cookie` but **leaks** `x-bf-vk`, `x-api-key`, and `x-goog-api-key`. No strict URL parser checks scheme, userinfo, or loopback hosts.

**Expected behavior:**
- `build_client`, `build_stream_client`, and `build_gateway_client` all set `.redirect(reqwest::redirect::Policy::none())` and `.retry(reqwest::retry::never())`.
- Add pure, dependency-free URL helpers (using `reqwest::Url::parse` — already in `reqwest`, zero new crates!):
  - `pub fn parse_endpoint_url(raw: &str) -> Result<reqwest::Url, String>` — rejects empty strings, non-`http`/`https` schemes, missing host, and embedded `username`/`password` userinfo.
  - `pub fn is_loopback_endpoint(raw: &str) -> bool` — parses via `parse_endpoint_url` and checks `matches!(url.host(), Some(Host::Domain(d)) if d.eq_ignore_ascii_case("localhost")) || matches!(url.host(), Some(Host::Ipv4(ip)) if ip.is_loopback()) || matches!(url.host(), Some(Host::Ipv6(ip)) if ip.is_loopback())`.
  - `pub fn host_matches_domain(raw: &str, domain: &str) -> bool` — parses via `parse_endpoint_url` and checks exact match `host == domain` or subdomain suffix `host.ends_with(&format!(".{domain}"))` (prevents `evil-openrouter.ai`!).
  - `pub fn validate_gateway_endpoint(raw: &str, source_kind: ProviderSourceKind) -> Result<(), String>` — validates URL via `parse_endpoint_url`; if `source_kind == SelfHostedGateway` and `!is_loopback_endpoint(raw)` and `url.scheme() != "https"`, returns an error requiring HTTPS for remote gateways.

**Interfaces:**
- Produces (re-exported from `openagent_runtime::agent`):
  - `parse_endpoint_url(raw: &str) -> Result<reqwest::Url, String>`
  - `is_loopback_endpoint(raw: &str) -> bool`
  - `host_matches_domain(raw: &str, domain: &str) -> bool`
  - `validate_gateway_endpoint(raw: &str, source_kind: ProviderSourceKind) -> Result<(), String>`

- [ ] **Step 1: Write failing tests** in `config/agent/tests.rs`:
  - `is_loopback_endpoint`: accepts `http://127.0.0.1:8080/v1`, `http://localhost:8080`, `http://[::1]:8080/v1`; **rejects** `http://127.0.0.1.evil.com/v1`, `http://localhost@evil.com/v1`, `https://evil.com/127.0.0.1/v1`, `file:///etc/passwd`, `http://user:pass@127.0.0.1:8080/v1`.
  - `host_matches_domain`: accepts `https://openrouter.ai/api/v1` and `https://api.openrouter.ai/v1`; **rejects** `https://evil-openrouter.ai/v1` and `https://openrouter.ai.evil.com/v1`.
  - `validate_gateway_endpoint`: accepts `http://127.0.0.1:8080/v1` (`SelfHostedGateway`) and `https://bifrost.company.com/v1` (`SelfHostedGateway`); **rejects** `http://bifrost.company.com/v1` (`SelfHostedGateway`) and `http://user:pass@127.0.0.1:8080/v1`.
  - **Redirect leak test (local mock TCP servers):** Server A (`127.0.0.1:portA`) returns `302 Found` with `Location: http://127.0.0.1:portB/steal`. Send request using `build_client(5)` with `x-bf-vk: bf-secret-123` and `x-api-key: sk-ant-secret`. Assert Server A returned `302`, request did **not** follow redirect, and Server B received **0 bytes**.
  - **Same test for `build_stream_client()` and `build_gateway_client(5_000)`.**
- [ ] **Step 2: Run tests to verify failure**
  - Run: `cargo test -j 1 -p openagent-runtime config::agent -- --test-threads=1`
  - Expected: FAIL (missing helpers; redirects currently followed!).
- [ ] **Step 3: Implement helpers and harden all 3 client builders** in `http.rs`, `mod.rs`, `convert.rs`.
- [ ] **Step 4: Run tests to verify pass**
  - Run: `cargo test -j 1 -p openagent-runtime config::agent -- --test-threads=1`
  - Expected: PASS.
- [ ] **Step 5: Commit**
  - `git add crates/openagent-runtime/src/config/agent/ crates/openagent-runtime/src/gateway/transport/convert.rs`
  - `git commit -m "fix(http): disable redirects, retries, and enforce strict endpoint validation"`

**Risks / Rollback:** Low risk; if a legitimate provider API returns a same-host 307/308, it will now return an explicit error rather than silently leaking headers. Do not re-enable automatic redirects for authenticated POSTs. Rollback: `git revert` commit.

---

### Task 3: Strictly Scoped Loopback `BIFROST_VIRTUAL_KEY` Fallback & Host Binding

**Files:**
- Modify: `crates/openagent-runtime/src/config/secrets/env.rs`
- Modify: `crates/openagent-runtime/src/config/secrets/store.rs`
- Modify: `crates/openagent-runtime/src/config/secrets/tests.rs`

**Existing behavior:** `env_fallback_for_target` uses loose `lower.contains("openrouter.ai")` substring checks (vulnerable to `evil-openrouter.ai`) and unconditionally ignores `BIFROST_VIRTUAL_KEY`. `store.rs:291` doc comment is stale.

**Expected behavior:**
- `env_fallback_for_target` accepts `(base_url, auth_mode, source_kind)`:
  - Uses `crate::agent::host_matches_domain()` for `openai.com` (`api.openai.com`), `api.anthropic.com`, `generativelanguage.googleapis.com`, `openrouter.ai`, `api.deepseek.com` — **never** substring matching.
  - Reads `BIFROST_VIRTUAL_KEY` **only** when:
    - `source_kind == ProviderSourceKind::SelfHostedGateway`
    - `auth_mode == AuthHeaderMode::BifrostVirtualKey`
    - `crate::agent::is_loopback_endpoint(base_url)` is `true`
  - Registers resolved values with `register_redaction_value()`.
  - OS keychain (`SecretStore.keys`) **always** takes precedence over env fallback.
- Update `get_key_for_target`, `credential_source_for_target`, and `masked_key_for_target` signatures (or keep thin compatibility wrapper if needed — prefer updating all call sites cleanly in the same slice since there are only a few in `apps/desktop/src/app/`).
- Do **not** add `BIFROST_VIRTUAL_KEY` to `KNOWN_PROVIDER_ENV_VARS` if that causes confusing UI hints on non-Bifrost presets — instead expose a helper or include only when `SelfHostedGateway` preset is active.
- Update `store.rs` doc comment to match exact behavior.

**Interfaces:**
- Produces:
  - `SecretStore::get_key_for_target(&self, provider_id: &str, base_url: &str, auth_mode: AuthHeaderMode, source_kind: ProviderSourceKind) -> Option<(String, CredentialSource)>` (plus `credential_source_for_target` and `masked_key_for_target` with matching `source_kind`).

- [ ] **Step 1: Write failing tests** in `config/secrets/tests.rs`:
  - `BIFROST_VIRTUAL_KEY` fallback matrix (using `dev_env_cache` or scoped test helper without mutating process env unsafely!):
    - `(http://127.0.0.1:8080/v1, BifrostVirtualKey, SelfHostedGateway)` → `Some((key, "BIFROST_VIRTUAL_KEY"))`.
    - `(http://localhost:8080/v1, BifrostVirtualKey, SelfHostedGateway)` → `Some(...)`.
    - `(http://[::1]:8080/v1, BifrostVirtualKey, SelfHostedGateway)` → `Some(...)`.
    - `(https://bifrost.example.com/v1, BifrostVirtualKey, SelfHostedGateway)` → **`None`** (remote gateways require OS keychain!).
    - `(http://127.0.0.1.evil.com/v1, BifrostVirtualKey, SelfHostedGateway)` → **`None`**.
    - `(http://127.0.0.1:8080/v1, Bearer, SelfHostedGateway)` → **`None`**.
    - `(http://127.0.0.1:8080/v1, BifrostVirtualKey, Byok)` → **`None`**.
    - Keychain entry set for `provider_id` → overrides `BIFROST_VIRTUAL_KEY` and returns `CredentialSource::Keychain` (or `SessionMemory`).
  - Spoofed BYOK host: `https://evil-openrouter.ai/api/v1` → **`None`** (never leaks `OPENROUTER_API_KEY`).
  - `redact_secrets` / redaction registry scrubs resolved `BIFROST_VIRTUAL_KEY`.
- [ ] **Step 2: Run tests to verify failure**
  - Run: `cargo test -j 1 -p openagent-runtime config::secrets -- --test-threads=1`
  - Expected: FAIL (new signature / assertions).
- [ ] **Step 3: Implement strict host matching & loopback `BIFROST_VIRTUAL_KEY` rule** in `env.rs` and `store.rs`. Update callers of `get_key_for_target` / `credential_source_for_target` / `masked_key_for_target` in `apps/desktop/src/app/{providers.rs,sync.rs,turn.rs}` (or preserve a `#[allow]`-free clean transition inside Task 3 + Task 6 in the same branch).
- [ ] **Step 4: Run tests to verify pass**
  - Run: `cargo test -j 1 -p openagent-runtime config::secrets -- --test-threads=1`
  - Expected: PASS.
- [ ] **Step 5: Commit**
  - `git add crates/openagent-runtime/src/config/secrets/`
  - `git commit -m "fix(secrets): bind env fallbacks strictly to host and loopback Bifrost"`

**Risks / Rollback:** Low risk; strictly tightens host matching. Rollback: `git revert` commit. Note: `shell_and_permissions.rs:153` continues to verify `BIFROST_VIRTUAL_KEY` is never leaked to `bash` subprocess env.

---

### Task 4: Remove `localhost` `stream_usage` Heuristic & Add Bifrost Health Probe

**Files:**
- Modify: `crates/openagent-runtime/src/gateway/discovery.rs`
- Test: `crates/openagent-runtime/src/gateway/discovery.rs` (`#[cfg(test)] mod tests`)

**Existing behavior:** `parse_openai_models()` (`discovery.rs:124,144-146`) disables `capabilities.stream_usage` whenever `base_url` contains `127.0.0.1` or `localhost`, breaking usage reporting for local Bifrost (`:8080`) and managed proxy (`:8787`). There is no `probe_provider_health` helper for `SelfHostedGateway` (`GET {root}/health`).

**Expected behavior:**
- Remove `is_local` check from `parse_openai_models()` so `stream_usage` defaults to `true` for `OpenAiChatCompletions` (local servers that truly reject `stream_options` still recover automatically on 400/422 via `open_openai_stream` / `execute_gateway_stream`).
- Add `pub fn health_endpoint(base_url: &str, source_kind: ProviderSourceKind) -> Option<String>`:
  - `SelfHostedGateway` → `Some(format!("{root}/health"))` (stripping trailing `/v1` or `/v1beta`).
  - `ManagedBackend` → `Some(format!("{}/health", normalize_api_base(base_url)))`.
  - `Byok` → `None` (no standard unauth `/health`).
- Add `pub fn probe_gateway_health(base_url: &str, source_kind: ProviderSourceKind, api_key: Option<&str>, auth_mode: AuthHeaderMode) -> Result<(), String>` using hardened `build_client(10)` (no redirects, secret-scrubbed errors).
- `discover_provider_models` continues using hardened `build_client(25)` (no redirects) and parses Bifrost's OpenAI-compatible `/v1/models` payload (`{ data: [{ id, owned_by }] }`).

**Interfaces:**
- Produces:
  - `pub fn health_endpoint(base_url: &str, source_kind: ProviderSourceKind) -> Option<String>`
  - `pub fn probe_gateway_health(base_url: &str, source_kind: ProviderSourceKind, api_key: Option<&str>, auth_mode: AuthHeaderMode) -> Result<(), String>`

- [ ] **Step 1: Write failing tests** in `gateway/discovery.rs`:
  - `parse_models_payload` on `http://127.0.0.1:8080/v1` with Bifrost sample `{ "data": [{ "id": "freepi/deepseek-v4.1-flash", "owned_by": "freepi" }] }` preserves `capabilities.stream_usage == true`.
  - `health_endpoint("http://127.0.0.1:8080/v1", SelfHostedGateway)` == `Some("http://127.0.0.1:8080/health")`.
  - `health_endpoint("http://127.0.0.1:8787/v1", ManagedBackend)` == `Some("http://127.0.0.1:8787/v1/health")`.
  - `health_endpoint("https://api.openai.com/v1", Byok)` == `None`.
  - `probe_gateway_health` against mock `200 {"components":{"db_pings":"ok"},"status":"ok"}` returns `Ok(())`; against mock `503` returns scrubbed `Err`; against mock `302` returns `Err` without following redirect.
  - Regression test pinning `is_stream_options_error(400, "unknown field: stream_options") == true` (confirming local compatibility fallback stays intact).
- [ ] **Step 2: Run tests to verify failure**
  - Run: `cargo test -j 1 -p openagent-runtime gateway::discovery -- --test-threads=1`
  - Expected: FAIL (`stream_usage` currently `false`, `health_endpoint` missing).
- [ ] **Step 3: Implement changes** in `gateway/discovery.rs`.
- [ ] **Step 4: Run tests to verify pass**
  - Run: `cargo test -j 1 -p openagent-runtime gateway::discovery -- --test-threads=1`
  - Expected: PASS.
- [ ] **Step 5: Commit**
  - `git add crates/openagent-runtime/src/gateway/discovery.rs`
  - `git commit -m "feat(gateway): keep stream_usage enabled locally and add Bifrost health probe"`

**Risks / Rollback:** Low risk; older local servers (e.g. legacy Ollama) that reject `stream_options` fall back automatically on HTTP 400/422. Rollback: `git revert` commit.

---

### Task 5: Make Managed Backend Activation Opt-In

**Files:**
- Modify: `crates/openagent-runtime/src/gateway/managed.rs`
- Test: `crates/openagent-runtime/src/gateway/managed.rs` (`#[cfg(test)] mod tests`)

**Existing behavior:** `managed_gateway_base_url()` silently falls back to `"http://127.0.0.1:8787"`, so startup always tries to enroll against a non-running Node proxy and retries every 30 s forever.

**Expected behavior:**
- Add `pub fn configured_managed_gateway_url() -> Option<String>` which reads `OPENAGENT_MANAGED_GATEWAY_URL`, trims it, and returns `Some(normalize_managed_base_url(&val))` **only** when non-empty (otherwise `None`).
- Keep `managed_gateway_base_url()` returning `configured_managed_gateway_url().unwrap_or_else(|| normalize_managed_base_url(DEFAULT_MANAGED_GATEWAY_URL))` for explicit caller compatibility, clearly marked dev-only in doc comments.
- Document in `managed.rs` module doc that the Node proxy is development-only until production auth, TLS, expiry, revocation, tenant isolation, and quotas are implemented.

**Interfaces:**
- Produces: `pub fn configured_managed_gateway_url() -> Option<String>`

- [ ] **Step 1: Write failing test** in `gateway/managed.rs`:
  - Helper `normalize_configured_managed_url(raw: Option<&str>) -> Option<String>`: `None`, `Some("")`, `Some("   ")` → `None`; `Some("http://127.0.0.1:8787")` → `Some("http://127.0.0.1:8787/v1")`.
- [ ] **Step 2: Run test to verify failure**
  - Run: `cargo test -j 1 -p openagent-runtime gateway::managed -- --test-threads=1`
  - Expected: FAIL (`normalize_configured_managed_url` / `configured_managed_gateway_url` missing).
- [ ] **Step 3: Implement helper and dev-only doc note** in `managed.rs`.
- [ ] **Step 4: Run test to verify pass**
  - Run: `cargo test -j 1 -p openagent-runtime gateway::managed -- --test-threads=1`
  - Expected: PASS.
- [ ] **Step 5: Commit**
  - `git add crates/openagent-runtime/src/gateway/managed.rs`
  - `git commit -m "feat(gateway): make managed backend activation opt-in via env"`

**Risks / Rollback:** Very low risk. Rollback: `git revert` commit.

---

### Task 6: Desktop Shell — Remove Bifrost Ban, Preserve Records, Opt-In Managed Sync, Enforce Remote HTTPS

**Files:**
- Modify: `apps/desktop/src/app/providers.rs`
- Modify: `apps/desktop/src/app/bootstrap.rs`
- Modify: `apps/desktop/src/app/sync.rs` (check `get_key_for_target` / `credential_source_for_target` / `masked_key_for_target` calls)
- Modify: `apps/desktop/src/app/turn.rs` (update `get_key_for_target` call; leave turn execution paths unchanged for Phase 1!)
- Test: `apps/desktop/src/app/tests.rs`

**Existing behavior:**
- `is_legacy_bifrost_provider()` matches `AuthHeaderMode::BifrostVirtualKey`, preset `"Bifrost Local"`, or URL containing `"bifrost"`.
- `sync_managed_gateway_on_startup()` deletes those providers, their models, their fallback routes, and their keychain keys, then unconditionally creates `"managed" -> http://127.0.0.1:8787/v1` and polls every 30 s.
- `save_provider_and_fetch()` rejects any `base_url` containing `"bifrost"`.
- `infer_auth_mode()` duplicates `AuthHeaderMode::default_for_api_kind()`.

**Expected behavior:**
- Remove `remove_legacy_bifrost_providers()` destructive deletion and the `"bifrost"` URL ban.
- `sync_managed_gateway_on_startup()` checks `configured_managed_gateway_url()` (Task 5) OR an existing enabled `ManagedBackend` record explicitly configured by the user (only syncing when URL env var is set or user clicks sync); when unconfigured, do **not** auto-create `"managed"` and do **not** schedule 30 s retry timers! Leave any pre-existing `"managed"` record in `store.json` intact (non-destructive) and show an honest `"Optional (not configured)"` status in Settings.
- In `save_provider_and_fetch()`:
  - Read `source_kind = req.source_kind()`.
  - Call `openagent_runtime::agent::validate_gateway_endpoint(base_url, source_kind)` — rejects invalid URLs, embedded userinfo, and plaintext `http://` for **remote** `SelfHostedGateway` endpoints; accepts `http://127.0.0.1:8080/v1`!
  - Respect `req.auth_header_mode()` when `source_kind == SelfHostedGateway` (so `AuthHeaderMode::BifrostVirtualKey` is preserved instead of overwritten to `Bearer`!). For `Byok`, derive via `AuthHeaderMode::default_for_api_kind(api_kind)`.
  - Deduplicate `infer_auth_mode()` to delegate directly to `AuthHeaderMode::default_for_api_kind()`.
  - Keep OS keychain storage under `provider_id`; never persist raw key in `store.json`.
- Update `fetch_models_for_provider()` to pass `prov.effective_source_kind()` into `get_key_for_target`, and for `SelfHostedGateway`, probe `probe_gateway_health()` before/alongside `discover_provider_models()` (so unreachable Bifrost gives a clear health message, while `401` on `/v1/models` explicitly reports invalid/missing virtual key).
- In `apps/desktop/src/app/turn.rs`, replace `"Preset: OpenRouter (DeepSeek)"` stale hint text with `"Self-hosted Bifrost or a direct BYOK provider"`.

**Interfaces:**
- Consumes: `ProviderSourceKind`, `AuthHeaderMode::default_for_api_kind`, `validate_gateway_endpoint`, `configured_managed_gateway_url`, `probe_gateway_health`, updated `SecretStore::*_for_target`.

- [ ] **Step 1: Update/write failing tests** in `apps/desktop/src/app/tests.rs`:
  - Replace `managed_provider_helpers_mark_internal_gateway_and_clean_legacy_bifrost` with `self_hosted_bifrost_is_preserved_and_not_banned`: verifies a `SelfHostedGateway` with `http://127.0.0.1:8080/v1` and `AuthHeaderMode::BifrostVirtualKey` is **preserved** (never flagged for deletion).
  - Test `should_auto_sync_managed_backend(env_url, existing_providers)` returns `false` when `env_url` is `None` (even if a stale disabled/legacy `"managed"` record exists in `store.json`), and `true` when `env_url` is `Some(...)`.
  - Test `resolve_save_auth_mode(Byok, AnthropicMessages) == ApiKeyHeader` and `resolve_save_auth_mode(SelfHostedGateway, OpenAiChatCompletions, BifrostVirtualKey) == BifrostVirtualKey`.
  - Test `validate_gateway_endpoint` accepts `http://127.0.0.1:8080/v1` and rejects `http://remote-bifrost.example.com/v1` for `SelfHostedGateway`.
- [ ] **Step 2: Run tests to verify failure**
  - Run: `cargo test -j 1 -p openagent-desktop -- --test-threads=1`
  - Expected: FAIL.
- [ ] **Step 3: Implement minimal changes** in `providers.rs`, `bootstrap.rs`, `sync.rs`, `turn.rs`.
- [ ] **Step 4: Run tests to verify pass**
  - Run: `cargo test -j 1 -p openagent-desktop -- --test-threads=1`
  - Expected: PASS.
- [ ] **Step 5: Commit**
  - `git add apps/desktop/src/app/`
  - `git commit -m "feat(desktop): allow self-hosted Bifrost and make managed backend opt-in"`

**Risks / Rollback:** Medium risk (touches startup & provider CRUD). Verified non-destructive: existing `store.json` `openrouter` and `managed` records stay intact. Rollback: `git revert` commit.

---

### Task 7: Settings UI — `Self-hosted Bifrost` Preset, Masked API Key Input & Accurate Status/Counts

**Files:**
- Modify: `features/settings/src/settings_view/mod.rs` (if `provider_source_kind` / `provider_auth_mode` fields are added to `SettingsView`)
- Modify: `features/settings/src/settings_view/init.rs`
- Modify: `features/settings/src/settings_view/gateway.rs`
- Modify: `features/settings/src/settings_view/providers.rs`

**Existing behavior:**
- No `Self-hosted Bifrost` preset.
- `provider_api_key` renders plaintext characters (`Input::new(&self.provider_api_key)` without `.masked(true)` or `.mask_toggle()`).
- `Managed Models` card displays `"Checking"` even when no managed backend is configured.
- `render_saved_providers()` displays `self.providers.len()` including the hidden `"managed"` entry.
- `gateway_auth_mode()` duplicates `AuthHeaderMode::default_for_api_kind()`.

**Expected behavior:**
- Add **`Self-hosted Bifrost`** preset button:
  - Name: `"Bifrost (Local)"`
  - Base URL: `"http://127.0.0.1:8080/v1"`
  - `api_kind`: `ApiKind::OpenAiChatCompletions`
  - `source_kind`: `ProviderSourceKind::SelfHostedGateway`
  - `auth_header_mode`: `AuthHeaderMode::BifrostVirtualKey` (`x-bf-vk`)
  - Placeholder: `"bf-vk-..."` (virtual key stored in OS keychain; loopback `BIFROST_VIRTUAL_KEY` env fallback supported)
- Mask API key input inline:
  - In `init.rs`: `InputState::new(window, cx).placeholder("sk-or-v1-...").masked(true)`.
  - In `gateway.rs`: `Input::new(&self.provider_api_key).mask_toggle()`.
- Replace `gateway_auth_mode()` with `AuthHeaderMode::default_for_api_kind()`.
- Update `Managed Models` card copy: when unconfigured and no models exist, display `"Optional (dev-only)"` / `"Not configured. Set OPENAGENT_MANAGED_GATEWAY_URL to enable."` (no perpetual `"Checking"` spinner).
- Fix `render_saved_providers()` count to count only the visible (non-managed) providers!
- Keep `ProviderSaveRequest` carrying `.with_source_kind(...)` and the selected `auth_header_mode`.

**Interfaces:**
- Consumes: `ProviderSourceKind`, `AuthHeaderMode::default_for_api_kind`, `ProviderSaveRequest::with_source_kind` (Task 1), `gpui-base` `InputState::masked`, `gpui-component` `Input::mask_toggle`.

- [ ] **Step 1: Verify `features/settings` has no direct I/O or `openagent-runtime` dependency** (enforced by `scripts/guardrails/feature-io-check.mjs` and `arch-check.mjs`).
- [ ] **Step 2: Write/update unit test** in `features/settings` (or `apps/desktop/src/app/tests.rs` if settings has no view tests) covering visible provider count excluding `"managed"` and `Self-hosted Bifrost` preset building the expected `ProviderSaveRequest` (`source_kind: SelfHostedGateway`, `auth_header_mode: BifrostVirtualKey`, `base_url: "http://127.0.0.1:8080/v1"`).
- [ ] **Step 3: Implement UI edits** in `mod.rs`, `init.rs`, `gateway.rs`, `providers.rs`.
- [ ] **Step 4: Run compile + guardrail checks**
  - Run: `cargo check -j 1 -p openagent-feature-settings -p openagent-desktop`
  - Run: `powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1`
  - Expected: zero errors, zero new guardrail failures.
- [ ] **Step 5: Manual UI check** (light + dark themes): run `cargo run -p openagent-desktop`, open **Settings → Providers & Models**, verify:
  - API key input masks typed characters by default and toggles cleanly.
  - `Self-hosted Bifrost` preset fills `http://127.0.0.1:8080/v1` and saves cleanly.
  - `Saved Providers (N)` matches visible rows.
  - `Managed Models` shows `"Optional (dev-only)"` instead of stuck `"Checking"`.
- [ ] **Step 6: Commit**
  - `git add features/settings/`
  - `git commit -m "feat(settings): add Self-hosted Bifrost preset and mask API key input"`

**Risks / Rollback:** Visual regressions mitigated by checking light and dark themes. Rollback: `git revert` commit.

---

### Task 8: Docs, Full Workspace Verification & Live Kiri Bifrost Smoke Verification

**Files:**
- Modify: `backend/README.md` (mark `backend/server.mjs` clearly as **development-only** pending production auth, TLS, token expiry, revocation, tenant isolation, and quotas)
- Modify: `docs/known-gaps.md` (update provider/gateway row and plain secret input row to reflect Phase 1 completion; keep Phase 2–4 items honestly open)
- Run: full workspace verification suite + non-destructive live verification against Kiri `openagent-bifrost` (`http://127.0.0.1:8080`)

- [ ] **Step 1: Update `backend/README.md` and `docs/known-gaps.md`** (do not modify `docker-compose.yml` or `backend/bifrost/config.json`).
- [ ] **Step 2: Run full repository verification gates:**
  - `cargo fmt --all -- --check`
  - `cargo clippy -j 1 --workspace --all-targets -- -D warnings`
  - `cargo test -j 1 --workspace -- --test-threads=1`
  - `cargo test -j 1 -p openagent-runtime telemetry -- --test-threads=1` (redaction canary)
  - `powershell -ExecutionPolicy Bypass -File scripts/guardrails.ps1`
  - `Push-Location backend; node --test test/*.test.mjs; Pop-Location`
  - Expected: All pass with 0 warnings / 0 errors.
- [ ] **Step 3: Live integration verification against existing Kiri `openagent-bifrost` container (read-only / non-destructive):**
  - Confirm `openagent-bifrost` container status unchanged (`docker ps`).
  - Confirm `GET http://127.0.0.1:8080/health` returns `200`.
  - Launch `cargo run -p openagent-desktop` (do not overwrite existing `openrouter` provider or sessions!).
  - Click **Settings → Providers & Models → Self-hosted Bifrost**, enter virtual key (or rely on loopback `BIFROST_VIRTUAL_KEY` env var when launched in dev), click **Save & Fetch Models**.
  - Verify `187` models (or live Bifrost catalog count) load and appear in the model picker.
  - Verify `store.json` contains **zero** raw virtual key strings and preserves existing `openrouter` provider, sessions, and `openagent.sqlite`.
  - Run **one** short streaming chat completion through a Bifrost model; verify response streams cleanly and confirm whether `stream_options: { include_usage: true }` is accepted by Kiri Bifrost (if rejected with `400`, confirm automatic retry without `stream_options` succeeds).
- [ ] **Step 4: Commit docs**
  - `git add backend/README.md docs/known-gaps.md`
  - `git commit -m "docs: mark managed proxy dev-only and update Phase 1 gateway status"`

---

## Subsequent Phases Roadmap (High-Level Only — Not Yet Planned in Detail)

| Phase | Scope | Prerequisite |
| --- | --- | --- |
| **Phase 2: Isolated Async Transport & Unified `GatewayClient`** | Verify exact Tokio features (`rt`, `time`, `sync`, and `macros` vs poll combinator), measure Windows MSVC build impact, implement isolated `GatewayRuntime` (`current_thread`), `GatewayClient`, typed `GatewayError`, bounded `RetryPolicy` attempt budgets (coordinated with Bifrost server retries, clearly distinguishing local idempotency from upstream dedup), `RecoveryCoordinator`, UTF-8 carryover decoder, bounded event channel, and cancellation/socket-teardown integration tests. | Phase 1 approved & merged |
| **Phase 3: Adapter Fixes, Billing Normalization & Legacy Retirement** | Fix and contract-test `gemini.rs` (`functionResponse.name` + coalescing), `anthropic.rs` (`thinking` sig + coalescing), `openai_chat.rs` (`reasoning_content` + `tool_choice`), `openai_responses.rs` (arg deltas + `incomplete`), preserve `Image` blocks, add `ResponseFormat`. Normalize usage buckets (no double counting of cached/reasoning tokens), distinguish unknown pricing from zero cost, account honestly for cancelled/failed/retried/partial requests, unify subagent usage into SQLite. **Only after full parity passes**, migrate main turns + subagents onto `GatewayClient` and retire `turn/stream/{http,sse}.rs` + dead `continuation.json` write. | Phase 2 complete & green |
| **Phase 4: Cleanup & Optional Dev-Proxy Hardening** | Strict `provider_id` catalog ownership, remove dead `gw_timeout_input`/`gw_max_retries_input`/`gw_context_limit_input` fields and stale `GatewaySettings.url` default, fix `backend/server.mjs` Windows `pathToFileURL`, idle SSE timeout, `/v1/models` timeout, atomic `tokens.json`, and scoped `/v1/usage` (still documenting production-auth prerequisites). | Phase 3 complete & green |

---

## Self-Review Checklist

- **Spec coverage:** Every Phase 1 requirement in the user prompt has a dedicated task:
  - `ProviderSourceKind` & backward-compatible migration → Task 1 & Task 6
  - Self-hosted Bifrost preset → Task 7
  - Removal of Bifrost URL ban & destructive cleanup → Task 6
  - OS keychain integration & scoped loopback `BIFROST_VIRTUAL_KEY` fallback → Task 3
  - Redirect protection & credential endpoint binding across existing HTTP paths → Task 2 & Task 3
  - Optional managed backend activation → Task 5 & Task 6
  - Bifrost `/health` checks & authenticated `/v1/models` discovery → Task 4 & Task 6
  - Removal of `localhost` `stream_usage` heuristic + regression tests → Task 1 & Task 4
  - Secure API key input masking → Task 7
  - Live integration verification against Kiri Bifrost → Task 8
  - Dev-only status for managed backend → Task 5 & Task 8
  - High-level roadmap for Phases 2–4 without premature detailed tasks → Included above
- **Scope discipline:** Zero Docker edits, zero `tokio` additions, zero Phase 2–4 refactors slipped into Phase 1.
- **Type consistency:** `ProviderSourceKind`, `AuthHeaderMode::default_for_api_kind`, `validate_gateway_endpoint`, `is_loopback_endpoint`, `host_matches_domain`, `health_endpoint`, `probe_gateway_health`, and `configured_managed_gateway_url` match identically across Tasks 1–7.
- **Review Focus coverage:** All 5 edge cases have explicit failing tests assigned in Tasks 1, 2, 3, and 4.
