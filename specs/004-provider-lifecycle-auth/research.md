# Research & Technical Decisions: Feature 04 (`004-provider-lifecycle-auth`)

**Date**: 2026-12-08 | **Feature**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/spec.md)

## 1. OS Keychain & Authenticated Rust-to-Sidecar Vault Bridge

- **Decision**: Define a Rust `SecretStore` trait in `apps/desktop/src-tauri/src/keychain.rs` with two implementations: `OsKeyringSecretStore` (backed by the `keyring` crate using OS-native credential managers on Windows, macOS, and Linux) and `InMemorySecretStore` (deterministic mock for offline `cargo test` CI suites). Run an authenticated `127.0.0.1:0` loopback vault server inside `apps/desktop/src-tauri/src/vault.rs` using `tokio::net::TcpListener`, delivering `OPENAGENT_VAULT_URL` and a per-session CSPRNG `OPENAGENT_VAULT_TOKEN` solely to the Bun sidecar via environment variables.
- **Rationale**: Keeps all raw credentials strictly out of the React WebView (zero secret-reading Tauri IPC commands) and out of disk JSON configs (`providers.json`), while permitting sidecar restarts/crash recoveries to fetch stored credentials automatically and enabling 100% offline deterministic Rust & TypeScript tests.
- **Alternatives Considered**:
  - Passing secrets from React IPC or storing encrypted secrets on disk with a single key: rejected because passing secrets through the WebView widens XSS/IPC exposure, and custom on-disk encryption reinvents OS credential protection less securely.

## 2. Safe External Browser Opening (`open_external_url`)

- **Decision**: Expose a dedicated `open_external_url(url: String)` Tauri IPC command backed by an `ExternalUrlOpener` trait (`OsExternalUrlOpener` + `MockExternalUrlOpener` for tests). Enforce strict pre-launch validation: `https://` scheme only, valid non-empty host, no whitespace/control characters, and no shell metacharacters, then invoke OS native URL handlers directly (`rundll32.exe url.dll,FileProtocolHandler` on Windows, `open` on macOS, `xdg-open` on Linux) without spawning `cmd.exe` or `/bin/sh`, keeping `capabilities/default.json` strictly `core:default`.
- **Rationale**: Satisfies Constitution Principle V (no `shell:*` permissions exposed to WebView) while supporting real browser-based OAuth 2.0 PKCE and Device Code verification URLs.

## 3. Provider Storage & Keychain Synchronization (`apps/sidecar`)

- **Decision**: Persist non-secret provider connection metadata (`providers.json`) and discovered model caches (`models-cache.json`) under a configurable directory (`OPENAGENT_DATA_DIR` / injected constructor option, defaulting to OS app-data configuration paths) using atomic temp-file writes (`write` + `rename`), while storing secrets through a `SidecarSecretVault` client targeting `OPENAGENT_VAULT_URL` (with an injected `InMemorySecretVault` for sidecar-only unit tests).
- **Rationale**: Prevents plaintext credentials from ever touching disk logs or JSON files, isolates CI/test runs via temporary directories, and cleanly supports sidecar restarts.

## 4. OAuth 2.0 PKCE, Device Authorization Grant & Single-Flight Refresh

- **Decision**: Implement self-contained OAuth state machines inside `apps/sidecar`:
  - **OAuth 2.0 PKCE**: Generates 32-byte `code_verifier`, SHA-256 `code_challenge` (`S256`), and random `state` nonce via `node:crypto`; binds a temporary `127.0.0.1:0` loopback callback server (`Bun.serve`) with configurable callback timeout; verifies `state`, exchanges `code` via `POST tokenUrl` with `code_verifier`, stores `accessToken`/`refreshToken`/`expiresAt` in `SecretStore` vault, shuts down the temporary callback listener cleanly in `finally`, and transitions provider state to `connected`.
  - **Device Authorization Grant**: Posts to `deviceAuthorizationUrl`, stores `deviceCode`/`userCode`/`verificationUri`/`intervalSec`/`expiresAt`, runs bounded polling handling `authorization_pending` and `slow_down` backoff, supports instant cancellation via `AbortController`, and exchanges completion tokens cleanly into the vault.
  - **Proactive Single-Flight Refresh**: Checks `expiresAt - 60_000 <= now` before returning runtime credentials; deduplicates concurrent refresh calls per `providerId` via an active `Promise` map; transitions to `expired` on `400`/`401`/`invalid_grant` revocation or `error` on transient `5xx`/network failures.

## 5. Declarative Plugin Lifecycle & Dynamic Model Discovery

- **Decision**: Create `PluginRegistry` supporting programmatic `ProviderPluginDescriptor` registration (custom `@openagent/ai` `Provider.make`/`Api.make`/`api.with` definitions with `initialize`, optional `discoverModels`, and `dispose` hooks) plus safe declarative HTTP registration of custom `openai-compatible` / `anthropic-compatible` endpoints (zero arbitrary JS/TS `eval`). Model discovery caches serializable `ModelRecord[]` in memory and `models-cache.json` with a `300s` default TTL, supports force-refresh (`refresh=true` / `POST /models/refresh`), and degrades gracefully to static fallback models on failure.
