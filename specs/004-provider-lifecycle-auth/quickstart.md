# Quickstart Validation Guide: Feature 04 (`004-provider-lifecycle-auth`)

## Prerequisites

- Bun `1.4.5+`
- Rust toolchain (`rustc`, `cargo`, `clippy`, `rustfmt`)
- Workspace dependencies installed from repo root (`bun install` + updated `Cargo.toml` dependencies)

## Verification Commands

Run from repository root (`c:\Users\bharg\OneDrive\Desktop\openagent`):

```powershell
# 1. TypeScript strict typecheck across @openagent/ai, @openagent/sidecar, and @openagent/desktop
bun run typecheck

# 2. Monorepo lint & boundary conformance (zero @openagent/ai in apps/desktop, strict ESM/TS rules)
bun run lint

# 3. Full offline Bun test suite (packages/ai + apps/sidecar providers/OAuth/plugins/discovery + apps/desktop UI)
bun test

# 4. Rust formatting, strict clippy, and unit + integration tests (keychain mock, vault HTTP auth, safe browser URL IPC)
cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --check
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml
```

## Offline Validation Scenarios Covered

1. **Rust Keychain & Safe Browser IPC (`apps/desktop/src-tauri/tests/provider_vault_ipc.rs`)**:
   - `InMemorySecretStore` stores/retrieves/deletes `VaultSecretPayload` per `providerId` cleanly without OS GUI prompts.
   - Internal loopback vault HTTP server (`127.0.0.1:0`) rejects missing/invalid Bearer tokens (`401`), enforces valid `providerId` format (`400`), and round-trips `PUT`/`GET`/`DELETE` secrets with `OPENAGENT_VAULT_TOKEN`.
   - `open_external_url` validation rejects `http://`, `file://`, `javascript:`, shell metacharacters, and empty hosts (`InvalidExternalUrl`), while passing verified `https://` URLs cleanly to mocked `ExternalUrlOpener`.
   - `SidecarSupervisor` injects `OPENAGENT_VAULT_URL` and rotated `OPENAGENT_VAULT_TOKEN` on spawn/restart; capabilities remain strictly `core:default`.

2. **Sidecar Lifecycle, OAuth PKCE, Device Code, Plugins & Discovery (`apps/sidecar/test/providers.test.ts`)**:
   - API key connect validation, secret isolation (`0` secrets in `providers.json` or `GET /v1/providers` JSON), disconnect vault cleanup, and lazy `@openagent/ai` `Secret.make(...)` wiring into `POST /v1/chat/stream`.
   - OAuth 2.0 PKCE full flow against local mock authorize/token endpoints + ephemeral `/callback` loopback server (`state` validation, `S256` `code_verifier`, deterministic listener shutdown).
   - Device Authorization Grant polling (`authorization_pending` -> `slow_down` -> `authorized`) + explicit cancellation cleanup.
   - Single-flight proactive access-token refresh (`<= 60s` to `expiresAt`) deduplicating concurrent callers into `1` upstream refresh HTTP call; revocation (`400`/`invalid_grant`) transitions cleanly to `expired`.
   - Declarative plugin registration (`register`/`initialize`/`discoverModels`/`dispose`), dynamic `/models` discovery caching (`300s` TTL + force refresh), and graceful static-model fallback on `5xx`.

3. **React Provider Management & Chat Integration (`apps/desktop/test/provider-ui.test.tsx`)**:
   - Provider listing, API key connect clearing form state, OAuth PKCE start calling `ipc.openExternalUrl` + polling to `connected`, Device Code display & Cancel button, model catalog refresh with fallback notice, disconnect action, and selecting a connected provider + model in `ChatPanel` to stream responses.
