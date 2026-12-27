# Managed Model Provider Gateway Implementation Plan

The model provider gateway treats Bifrost as internal, centrally managed backend
infrastructure. The desktop application never installs, configures, or talks to
Bifrost directly, and it never stores a Bifrost endpoint or virtual key.

## Goals and boundaries

- Bifrost runs under Docker in the backend (`docker-compose.yml`, `backend/`).
- The backend owns `BIFROST_URL` and `BIFROST_VIRTUAL_KEY` in server-side `.env`
  configuration.
- The desktop application authenticates to the backend, discovers managed
  providers and models through the backend, and routes managed generations
  through the backend's OpenAI-compatible proxy.
- Direct/custom providers remain an optional BYOK feature. Their credentials
  stay in the OS keychain through `SecretStore`.
- The desktop UI shows a read-only "Managed Models" card and the normal model
  picker. Bifrost presets, virtual key inputs, auth-header selectors, fallback
  chain editing, and gateway runtime configuration are removed from the UI.

## Data flow

```text
Desktop (Rust/GPUI)
  |  POST /v1/auth/device  -> device bearer token (OS keychain)
  |  GET  /v1/models       -> managed provider/model catalog
  |  POST /v1/chat/completions  -> authenticated backend proxy
  v
Managed backend (Node, backend/server.mjs)
  |  x-bf-vk from BIFROST_VIRTUAL_KEY (server-side only)
  |  streams SSE and records usage in DATA_DIR/usage.jsonl
  v
Bifrost (Docker, internal)
  |  provider keys from server-side .env
  v
Upstream model providers
```

## Implementation slices

| Slice | Status | Evidence |
| --- | --- | --- |
| Dockerized Bifrost and authenticated proxy | Done | `docker-compose.yml`, `backend/Dockerfile`, `backend/server.mjs`, `backend/bifrost/config.json`, `backend/.env.example`. `node --test test/*.test.mjs` covers auth, streaming proxy, server-side remote key injection, usage ledger, and unavailable/degraded errors. |
| Desktop managed client | Done | `crates/openagent-runtime/src/gateway/managed.rs` implements device enrollment, token reuse, model sync, automatic re-enrollment on `401`, availability health, and secret-free errors. Unit tests use mock HTTP servers. |
| Automatic catalog sync | Done | `apps/desktop/src/app/providers.rs` creates the stable `managed` provider, syncs on startup, retries unavailable syncs every 30 seconds, refreshes every 10 minutes, stores the device token in the OS keychain, and populates `store.data().models`, which feeds Settings and the Chat model picker. |
| Legacy Bifrost removal | Done | Startup removes stored `Bifrost Local` providers, `BifrostVirtualKey` entries, and their models/keys. `BIFROST_VIRTUAL_KEY` is removed from desktop env fallback and env detection. |
| BYOK optional flow | Done | Settings exposes only direct presets (OpenAI, Anthropic, Gemini, OpenRouter, Custom), infers the auth header from `ApiKind`, and keeps keys in `SecretStore` (OS keychain with session-only fallback warning). |
| UI cleanup | Done | Settings renders the managed status card and model catalog; Bifrost preset, virtual key input, auth-header selector, fallback chain, and gateway runtime panel are removed. |

## Error and usage handling

- Missing device token: enroll automatically.
- Expired/rejected token: re-enroll once and retry catalog sync.
- Backend unreachable: show a managed status message, keep BYOK providers
  usable, and retry automatically.
- Bifrost unavailable: backend returns `503` with a structured
  `upstream_unavailable` / `gateway_unavailable` message; the desktop surfaces
  the message instead of leaking internal URLs or keys.
- Managed requests: the backend forwards SSE bytes unchanged while parsing
  usage frames and appending one ledger record per request.

## Verification

- Backend tests: `cd backend && node --test test/*.test.mjs`.
- Desktop/runtime tests: `cargo test -j 1 -p openagent-runtime gateway::managed`
  and `cargo test -j 1 -p openagent-desktop`.
- Workspace gates: `cargo fmt --all -- --check`, `cargo clippy -j 1 --workspace --all-targets -- -D warnings`, `cargo test -j 1 --workspace`, and `node scripts/guardrails/run.mjs`.
