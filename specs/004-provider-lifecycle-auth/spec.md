> **Historical record.** This specification documents work completed before the Phase 9 desktop cutover (2026-12-15). Any React/Astryx/Vite/Tauri desktop presentation it describes was removed from the repository; current governance lives in [AGENTS.md](../AGENTS.md), [docs/frontend-architecture.md](../docs/frontend-architecture.md), and `docs/architecture/*.json`. See [specs/README.md](../README.md) for what remains live.

# Feature Specification: Provider Connection Lifecycle, Auth Workflows, Keychain Persistence, Plugin Lifecycle, Dynamic Model Discovery, and Provider Endpoints

**Feature Branch**: `004-provider-lifecycle-auth`

**Created**: 2026-12-08

**Status**: Draft

**Input**: User description: "Implement Feature 04: Provider Connection Lifecycle, Auth Workflows, Keychain Persistence, Plugin Lifecycle, Dynamic Model Discovery, and Provider Endpoints (`004-provider-lifecycle-auth`) aligned with `.specify/memory/constitution.md` and building on Features 01–03."

## Clarifications

### Session 2026-12-08

- Q: How should the Bun sidecar retrieve and persist provider secrets managed by the Rust OS keychain without exposing raw secrets to the React UI? (FR-005) → A: Rust exposes an authenticated loopback vault bridge strictly between Rust and the Bun sidecar (`OPENAGENT_VAULT_URL` + bearer secret via env), exposing zero secret-reading IPC commands to React.
- Q: Where should the sidecar persist non-secret provider metadata and cached model catalogs on disk, and how should tests isolate storage? (FR-005) → A: Persist non-secret provider config (`providers.json`) and model cache (`models-cache.json`) under a configurable directory (`OPENAGENT_DATA_DIR` / injected test temp directory), defaulting to the user app-data directory.
- Q: How should OAuth 2.0 PKCE and Device Authorization Grant endpoints and client identifiers be supplied for providers and custom plugins? (FR-002) → A: Declared by built-in/plugin provider descriptors with sidecar environment-variable overrides (and optional public `clientId`/endpoint URL overrides at flow start), with zero client secrets accepted from the WebView.
- Q: When should expiring OAuth access tokens be proactively refreshed, and how should permanent revocation versus transient refresh failures update provider state? (FR-003) → A: Proactively single-flight refresh within `60s` of `expiresAt`; transition to `expired` on `400`/`401`/`invalid_grant` revocation, and transition to `error` (or `expired` if already past `expiresAt`) on transient network/`5xx` failures.
- Q: How should custom provider plugins register in the sidecar and what default cache duration should dynamic model discovery enforce? (FR-006, FR-007) → A: Programmatic `ProviderPluginDescriptor` registration in sidecar (`register`/`initialize`/`dispose`) plus declarative HTTP custom compatible-provider registration (no code eval), with a `300s` default model discovery cache TTL bypassed on manual refresh.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Connect, Persist, and Chat with Providers Using Secure Keychain Storage (Priority: P1)

As a desktop user, I want to connect an AI provider using an API key, store my credential safely in my operating system's native credential store (never in plaintext files or in the UI layer), persist non-secret provider settings across restarts, and immediately send streaming chat prompts through that connected provider.

**Why this priority**: Connecting at least one real or plugin provider securely and wiring it into chat streaming is the core user value of Feature 04; without it, chat depends exclusively on process startup environment variables.

**Independent Test**: Can be fully tested offline by connecting a provider with a synthetic API key against a mocked provider health endpoint and an in-memory/mock OS credential store, restarting or reloading non-secret config, verifying zero plaintext secret leakage to disk/logs/UI, and streaming a chat response through the active connection.

**Acceptance Scenarios**:

1. **Given** an unconfigured built-in or plugin provider in `disconnected` state, **When** the user submits a valid API key (and optional base URL or default model), **Then** the provider transitions through `connecting` to `connected`, the secret is persisted exclusively in OS-native credential storage via the desktop shell, non-secret metadata (provider identifier, base URL, auth mode, default model, timestamps) is persisted locally by the backend, and the UI shows `connected` status without ever receiving the raw secret.
2. **Given** a connected provider whose non-secret configuration was saved from a previous session and whose secret exists in OS credential storage, **When** the desktop backend starts and executes a chat stream request selecting that provider and model, **Then** the backend resolves the credential lazily wrapped as a redacted secret and streams the completion successfully.
3. **Given** an invalid API key or unreachable validation check during connection, **When** validation fails, **Then** the provider transitions to `error` with an actionable error message and does not persist invalid credentials as active.
4. **Given** a `connected` provider, **When** the user triggers disconnect, **Then** the credential is deleted from OS credential storage, connection state returns to `disconnected`, cached models are cleared or marked disconnected, and subsequent chat requests for that unauthenticated provider are rejected with a structured configuration error.

---

### User Story 2 - Authenticate via OAuth 2.0 PKCE and Device Authorization Grant (Priority: P1)

As a desktop user, I want to authenticate supported providers via browser-based OAuth 2.0 (PKCE) or Device Authorization Grant flows launched safely from the desktop app, inspect live authentication progress or cancellation, and have expiring access tokens automatically refreshed using stored refresh tokens.

**Why this priority**: Modern AI providers and enterprise gateways increasingly require OAuth PKCE or Device Code login rather than static API keys; safe browser launching and automatic refresh are critical security and reliability requirements.

**Independent Test**: Can be fully tested offline against local mocked authorization/token/device HTTP endpoints and a mocked browser-launch command, covering PKCE state/verifier verification, loopback callback completion, device-code polling/cancellation, token refresh before expiry, and transition to `expired` when refresh fails.

**Acceptance Scenarios**:

1. **Given** a provider configured for OAuth 2.0 PKCE, **When** the user starts OAuth authentication, **Then** the backend generates a PKCE challenge, verifier, and state nonce, opens a temporary loopback callback listener, returns a verified HTTPS authorization URL, and the desktop shell opens that URL in the system browser via a safe URL-only command (rejecting non-HTTPS schemes and exposing zero shell execution to the UI).
2. **Given** an active OAuth loopback listener and matching authorization code callback, **When** the authorization code is exchanged at the token endpoint, **Then** access and refresh tokens plus expiry timestamp are saved in OS credential storage, the loopback callback listener shuts down deterministically, and the provider enters `connected`.
3. **Given** a provider configured for Device Authorization Grant, **When** the user starts device authentication, **Then** the UI displays the verification URL and user code, bounded polling checks the token endpoint while allowing user cancellation at any point, and completion transitions the provider cleanly to `connected`.
4. **Given** an OAuth-connected provider whose access token is expired or within its pre-expiry refresh window and has a valid refresh token, **When** a chat or health operation runs, **Then** the backend refreshes the access token transparently using a serialized single-flight refresh, updates OS credential storage, and succeeds; if refresh fails or is revoked, the provider transitions to `expired` with a clear prompt to re-authenticate.

---

### User Story 3 - Register Custom Provider Plugins & Discover Dynamic Models (Priority: P2)

As a developer or power user, I want custom provider plugins declared via the core SDK's composition primitives to register, initialize, expose supported auth modes, discover live model catalogs (with caching, manual refresh, and static fallback), and dispose cleanly on shutdown or unload.

**Why this priority**: Plugin registration and dynamic model discovery make provider support extensible and keep model lists up to date without hardcoding new releases.

**Independent Test**: Can be fully tested offline by registering a fixture provider plugin with custom auth strategy and mocked `/models` discovery endpoint, listing registered plugins and capabilities, verifying disk/memory cache hits and manual cache-bypass refresh, verifying fallback to static defaults when discovery fails, and verifying clean plugin `dispose` on unload/shutdown.

**Acceptance Scenarios**:

1. **Given** a declarative provider plugin built with core SDK provider/API composition primitives, **When** it is registered in the backend plugin registry, **Then** its metadata (identifier, name, supported auth modes, capabilities) appears in provider/plugin listings, initialization hooks run once, and requests targeting the plugin execute through the authoritative core AI runtime.
2. **Given** an active plugin on unload or backend shutdown, **When** teardown occurs, **Then** plugin cleanup/disposal hooks execute deterministically in `finally` paths without leaving dangling timers or network handles.
3. **Given** a `connected` provider or plugin supporting model discovery, **When** models are requested, **Then** the backend fetches and caches serializable model records (with TTL metadata), serves cached results on subsequent reads, forces a fresh fetch when manual refresh is requested, and gracefully falls back to known static default models when live discovery fails.

---

### User Story 4 - Manage Connections and Select Provider/Model in Desktop UI (Priority: P2)

As a desktop user, I want a clean React provider management UI where I can browse built-in and plugin providers, connect via API key, OAuth PKCE, or Device Code, inspect connection states and errors, refresh model catalogs, disconnect providers, and select any connected provider and model directly in the chat composer.

**Why this priority**: Exposing all backend and desktop shell capabilities through an intuitive UI completes the vertical slice from user action to authenticated model streaming while enforcing strict UI isolation.

**Independent Test**: Can be fully tested offline in a DOM test environment with mocked desktop IPC and mocked backend HTTP endpoints covering provider listing, API key connect, OAuth start, Device Code countdown/cancel, model refresh/fallback indicator, disconnect, and switching active provider + model during chat streaming—with zero `@openagent/ai` imports or raw secret presence anywhere in UI code or state.

**Acceptance Scenarios**:

1. **Given** the desktop application UI, **When** the user opens the provider management view, **Then** built-in and registered plugin providers render with their current connection state (`disconnected`, `connecting`, `connected`, `error`, `expired`), active auth method, last error if any, and available connect/disconnect/refresh actions.
2. **Given** an active device-code or OAuth authentication flow in progress, **When** the user completes or cancels the flow, **Then** the UI updates connection status in real time without displaying any raw token or credential values.
3. **Given** one or more `connected` providers with discovered or static models, **When** the user chooses a provider and model in the chat composer and sends a prompt, **Then** the request targets that provider/model over the authenticated local backend stream and renders incremental text deltas cleanly.

---

### Edge Cases

- What happens if two concurrent chat requests trigger an access token refresh for the same provider simultaneously? Token refresh MUST be serialized per provider (single-flight lock) so the refresh endpoint is invoked once and rotated tokens are not overwritten out of order.
- What happens if an OAuth callback URL receives an unexpected `state`, missing `code`, or OAuth `error` parameter, or times out without user completion? The loopback server MUST reject mismatched state cleanly, close the temporary listener, surface a structured error, and leave the provider in `error` (or previous `disconnected`) state.
- What happens when the desktop shell restarts the backend sidecar cleanly or after a crash while providers are connected? Non-secret config reloads automatically and the backend securely obtains required secrets from the OS credential manager via the authenticated shell bridge without asking the user to re-enter keys.
- What happens if OS keychain access is unavailable or locked in a headless/restricted environment? The shell MUST return a typed error (never panicking or falling back to plaintext disk secret storage), and offline unit/integration tests MUST verify behavior via an explicit keychain store abstraction/mock.
- What happens if a frontend request attempts to inject raw secrets into chat or config payloads, or query secret endpoints without valid session credentials? Unauthorized requests MUST fail with `401` (or `403` for disallowed origins), and secret retrieval for UI consumers MUST remain impossible.
- What happens if dynamic model discovery fails (`401`, `503`, timeout, malformed payload) for an otherwise configured provider? Discovery falls back cleanly to static default model records and attaches a non-fatal stale/fallback diagnostic rather than breaking provider usage.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: System MUST maintain a provider connection state machine per provider (`disconnected`, `connecting`, `connected`, `error`, `expired`) inside the local TypeScript backend (`apps/sidecar`), enforcing valid transitions, serialized per-provider connect/refresh/disconnect coordination, and request-time credential resolution wrapped in redacted `@openagent/ai` secret objects.
- **FR-002**: System MUST support three authentication modes for providers according to declared capabilities:
  1. Static API key authentication (validated before marking `connected`),
  2. OAuth 2.0 Authorization Code with PKCE (`S256` challenge, random state/verifier, bounded loopback HTTP callback listener, and automatic token exchange), resolving public `clientId`, `authorizeUrl`, `tokenUrl`, and `scopes` from provider/plugin auth descriptors, sidecar environment variables, or optional non-secret flow-start overrides (never accepting confidential client secrets from the WebView), and
  3. OAuth 2.0 Device Authorization Grant (verification URL + user code issuance, bounded interval polling, and immediate user cancellation).
- **FR-003**: For OAuth and Device Code connections carrying refresh tokens and expiry metadata, system MUST proactively refresh expiring access tokens within `60s` before `expiresAt` (single-flight serialized per provider), transition to `expired` on `400`/`401`/`invalid_grant` revocation errors, and transition to `error` (or `expired` if already past `expiresAt`) on transient network/`5xx` failures.
- **FR-004**: Desktop shell (`apps/desktop/src-tauri`) MUST provide a safe typed command to open verified external authentication URLs (`https://` only, explicitly rejecting `file://`, `javascript:`, `http://` non-loopback, or arbitrary commands) in the OS browser without exposing raw shell execution or arbitrary URI schemes to the WebView.
- **FR-005**: System MUST separate non-secret provider metadata from sensitive credentials:
  - Backend persists non-secret metadata (provider ID, base URL, selected default model, auth mode, plugin ID, timestamps, non-secret status) and cached model catalogs (`providers.json`, `models-cache.json`) under a configurable data directory (`OPENAGENT_DATA_DIR` or injected test temp path, defaulting to the OS user app-data directory) without ever writing API keys, access tokens, or refresh tokens to disk or logs.
  - Desktop shell persists all sensitive credentials strictly inside OS-native keychain/credential storage behind a testable backend trait/adapter (using an in-memory mock store for offline CI verification) and exchanges stored credentials strictly between the Rust shell and Bun sidecar over an authenticated `127.0.0.1` loopback vault bridge (`OPENAGENT_VAULT_URL` + per-session vault bearer secret via environment variables), exposing zero secret-reading IPC commands to the React WebView.
- **FR-006**: Backend MUST provide a declarative provider plugin registry supporting programmatic `ProviderPluginDescriptor` plugins built with `@openagent/ai` composition primitives (`Provider.make`, `Api.make`, `api.with`) plus declarative HTTP registration of custom compatible-provider endpoints (with zero arbitrary JS/TS evaluation from WebView), managing `register`, `initialize`, capability/auth-mode advertisement, request execution wiring, and deterministic `dispose` on unload or server shutdown.
- **FR-007**: Backend MUST implement dynamic model discovery and caching per connected provider/plugin: querying provider discovery endpoints (`/models` or plugin discovery hooks), caching serializable model records in memory and non-secret disk cache with a `300s` default TTL (`models-cache.json`), supporting manual force-refresh to bypass TTL, and gracefully falling back to static known default models when discovery fails.
- **FR-008**: Backend MUST expose authenticated, Origin-checked, runtime-validated HTTP endpoints (using the existing `OPENAGENT_SIDECAR_TOKEN` Bearer auth and Origin allowlist from Feature 03) for: listing providers & connection status, connecting via API key, starting/checking OAuth PKCE, starting/polling/canceling Device Code, disconnecting/revoking, listing plugins, and listing/refreshing discovered models—returning `400` on invalid input and structured JSON error envelopes.
- **FR-009**: `POST /v1/chat/stream` MUST resolve credentials for connected providers/plugins automatically via the connection manager (lazily reading credentials through `@openagent/ai` secret wrappers) when a connected provider ID is selected in the chat request, while retaining Feature 03's strict ban on raw API keys supplied by the WebView.
- **FR-010**: Desktop React UI (`apps/desktop`) MUST deliver native React + Tailwind CSS provider management and chat selector components allowing users to inspect built-in and plugin providers, run API key / OAuth PKCE / Device Code connect flows, monitor status/errors, refresh/pick models, disconnect providers, and chat against a connected provider/model—with zero `@openagent/ai` imports and zero raw secret storage in UI state.
- **FR-011**: System MUST provide full deterministic offline verification across all layers without live provider keys: sidecar endpoint/auth/PKCE/device/plugin/discovery tests, Rust keychain-mock & safe browser-open/secret-bridge IPC tests passing `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`, and React connection-flow UI tests under `happy-dom`.
- **FR-012**: System MUST strictly exclude out-of-scope items deferred beyond Feature 04: compaction, freeform tools, WebSocket Responses, non-text media modalities, Bifrost gateway, LangGraph orchestration, MCP client connections, and filesystem/terminal agent tools.

### Key Entities

- **ProviderConnectionRecord**: Non-secret persisted state for a provider (`providerId`, `source`: built-in or plugin, `authMode`: `"apiKey" | "oauthPkce" | "deviceCode" | "none"`, `status`: `"disconnected" | "connecting" | "connected" | "error" | "expired"`, optional `baseURL`, `defaultModel`, `connectedAt`, `expiresAt`, `lastError`).
- **VaultSecretPayload**: Sensitive credential material stored strictly in OS keychain and backend memory wrapped in `Secret` (`apiKey?`, `accessToken?`, `refreshToken?`, `expiresAt?`, `tokenType?`), never serialized to disk JSON or returned to the UI.
- **AuthFlowSession**: Evolving in-memory state for active OAuth PKCE (`flowId`, `providerId`, `state`, `verifier`, `authorizeUrl`, `redirectUri`, `status`) or Device Code (`flowId`, `providerId`, `userCode`, `verificationUri`, `verificationUriComplete?`, `expiresAt`, `intervalSec`, `status`) workflows.
- **ProviderPluginDescriptor**: Registered plugin definition combining metadata (`id`, `name`, `supportedAuthModes`, `supportsDiscovery`, static default models) with an `@openagent/ai` provider factory and lifecycle hooks (`initialize`, `discoverModels?`, `dispose`).
- **DiscoveredModelCatalog**: Cached per-provider list of serializable model records (`providerId`, `models`, `fetchedAt`, `source`: `"remote" | "cache" | "static-fallback"`, optional non-fatal discovery warning).

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: Users/tests can connect API-key, OAuth PKCE, and Device Code providers end-to-end offline using mocked provider endpoints and an isolated keychain mock, with `0` plaintext secrets written to disk config files, logs, or UI responses.
- **SC-002**: Concurrent requests triggering an expiring OAuth token refresh issue exactly `1` upstream refresh request, update OS credential storage cleanly, and succeed without race errors.
- **SC-003**: Disconnecting a provider removes its secret from credential storage and rejects subsequent authenticated chat requests for that provider with a structured error (`100%` enforcement).
- **SC-004**: Registered plugins can initialize, execute chat streams, discover/cache models (with verified fallback on upstream `5xx`/network failure), and dispose cleanly on shutdown/unload without leaked timers or open sockets.
- **SC-005**: Workspace-wide `typecheck`, `lint` (including zero `@openagent/ai` imports in `apps/desktop`), offline `bun test`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` all pass with zero failures or warnings.

## Assumptions

- Built-in providers from `@openagent/ai/providers` (`openai`, `anthropic`, `google`, `openai-compatible`, `anthropic-compatible`) are pre-registered alongside support for custom `ProviderPluginDescriptor` plugins built with `@openagent/ai`'s composition APIs.
- Since Rust owns the OS keychain (`keyring` / platform credential store) and spawns the Bun sidecar, Rust and sidecar exchange provider secrets strictly over a private authenticated localhost/IPC secret-store channel using the per-session secret so secrets never cross into the React WebView.
- OAuth PKCE and Device Authorization Grant provider configurations (client IDs, authorization/token/device URLs, scopes) are supplied from built-in/plugin auth metadata and/or sidecar environment configuration so offline tests and enterprise gateways can configure endpoints cleanly without hardcoding confidential client secrets in the UI.
- Offline CI tests must run deterministically without OS GUI keychain prompts by injecting an in-memory keychain backend in Rust unit/integration tests while targeting OS-native credential APIs in production builds.
