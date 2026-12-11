---

description: "Actionable, dependency-ordered task list for Feature 04: Provider Connection Lifecycle, Auth Workflows, Keychain Persistence, Plugin Lifecycle, Dynamic Model Discovery, and Provider Endpoints"
---

# Tasks: Provider Connection Lifecycle, Auth Workflows, Keychain Persistence, Plugin Lifecycle, Dynamic Model Discovery, and Provider Endpoints

**Input**: Design documents from `/specs/004-provider-lifecycle-auth/`  
**Prerequisites**: `plan.md` (required), `spec.md` (required), `research.md`, `data-model.md`, `contracts/`, `quickstart.md`

**Tests**: Deterministic offline tests across `apps/desktop/src-tauri`, `apps/sidecar`, and `apps/desktop` are included per [constitution.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/.specify/memory/constitution.md) Principle VI, [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/spec.md), and [plan.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/plan.md).

**Organization**: Tasks are grouped by user story (`US1`–`US4`) so each story forms an independently testable vertical increment.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: User story label (`[US1]`–`[US4]`) for user story phases only
- Every task includes exact target file paths and explicit [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/data-model.md) `Entity.field` citations where constrained fields are implemented.

## Path Conventions

- Rust desktop shell: `apps/desktop/src-tauri/{Cargo.toml,src/,tests/}`
- Bun sidecar: `apps/sidecar/{src/,test/}`
- React frontend: `apps/desktop/{src/,test/}`

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Add OS-native credential dependency to the Rust shell and prepare Feature 04 crate compilation.

- [X] T001 Add `keyring = "3"` with native platform credential features (`windows-native`, `apple-native`, `sync-secret-service`) to `apps/desktop/src-tauri/Cargo.toml`
- [X] T002 Verify `apps/sidecar` and `apps/desktop` workspace TypeScript configs and Feature 03 baseline pass `bun run typecheck` and `bun run lint` before Feature 04 edits

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Establish typed error variants and the testable OS-keychain abstraction before building any auth/vault/provider stories.

**⚠️ CRITICAL**: No user story work begins until foundation types and `SecretStore` compile cleanly offline.

- [X] T003 [P] Extend `TypedErrorCode` (`KeychainError`, `VaultStartupFailed`, `InvalidExternalUrl`, `BrowserOpenFailed`) per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/data-model.md) in `apps/desktop/src-tauri/src/error.rs`
- [X] T004 Implement `SecretStore` trait (`OsKeyringSecretStore` + deterministic `InMemorySecretStore`) storing `VaultSecretPayload` JSON per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/data-model.md) (`VaultSecretPayload.apiKey`, `VaultSecretPayload.accessToken`, `VaultSecretPayload.refreshToken`, `VaultSecretPayload.expiresAt`, `VaultSecretPayload.tokenType`) with zero `.unwrap()`/`.expect()`/`panic!` in `apps/desktop/src-tauri/src/keychain.rs`
- [X] T005 Verify `cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml` compiles `keyring` and `SecretStore` cleanly offline (depends on T001, T003, T004)

**Checkpoint**: OS keychain trait/mock and typed error extensions compile cleanly.

---

## Phase 3: User Story 1 - Connect, Persist & Chat with Keychain Secret Vault (Priority: P1) 🎯 MVP

**Goal**: Deliver the authenticated Rust loopback vault bridge (`127.0.0.1:0`), non-secret JSON persistence (`OPENAGENT_DATA_DIR/providers.json`), provider connection lifecycle (`disconnected`/`connecting`/`connected`/`error`), API key connect/disconnect endpoints, and lazy `@openagent/ai` `Secret.make` wiring inside `POST /v1/chat/stream`.

**Independent Test**: Run Rust vault tests in `apps/desktop/src-tauri/tests/provider_vault_ipc.rs` (`401` rejections, `PUT`/`GET`/`DELETE` with `InMemorySecretStore`, supervisor env injection) and sidecar API-key/chat tests in `apps/sidecar/test/providers.test.ts` offline verifying zero secrets on disk or in HTTP responses and streamed completions via `Secret.make`.

### Tests for User Story 1

> **NOTE: Write these tests FIRST and verify they fail before implementation completes.**

- [X] T006 [P] [US1] Write offline Rust tests for `InMemorySecretStore`, authenticated `127.0.0.1:0` vault `401`/`400`/`PUT`/`GET`/`DELETE`, and `OPENAGENT_VAULT_URL`/`OPENAGENT_VAULT_TOKEN` sidecar spawn/restart injection in `apps/desktop/src-tauri/tests/provider_vault_ipc.rs`
- [X] T007 [P] [US1] Write offline sidecar tests for API key validation connect/error, non-secret `providers.json` persistence, disconnect vault cleanup, and lazy `@openagent/ai` `Secret` chat execution in `apps/sidecar/test/providers.test.ts`

### Implementation for User Story 1

- [X] T008 [US1] Implement authenticated `127.0.0.1:0` loopback `VaultServer` (`VaultSecretPayload.apiKey`, `VaultSecretPayload.accessToken`, `VaultSecretPayload.refreshToken`, `VaultSecretPayload.expiresAt`, `VaultSecretPayload.tokenType`) per `contracts/rust-vault-and-ipc.md` and [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/data-model.md) in `apps/desktop/src-tauri/src/vault.rs`, inject vault env in `apps/desktop/src-tauri/src/supervisor.rs`, and wire startup/shutdown in `apps/desktop/src-tauri/src/lib.rs` (depends on T005, T006)
- [X] T009 [P] [US1] Implement `SidecarSecretVault` (`OPENAGENT_VAULT_URL` + Bearer `OPENAGENT_VAULT_TOKEN`) and `InMemorySecretVault` (`VaultSecretPayload` CRUD) in `apps/sidecar/src/secret-vault.ts` (depends on T007)
- [X] T010 [P] [US1] Implement non-secret atomic JSON storage (`providers.json`, `models-cache.json`, `plugins.json`) under configurable `OPENAGENT_DATA_DIR` (`ProviderConnectionRecord.providerId`, `ProviderConnectionRecord.name`, `ProviderConnectionRecord.source`, `ProviderConnectionRecord.authMode`, `ProviderConnectionRecord.supportedAuthModes`, `ProviderConnectionRecord.status`, `ProviderConnectionRecord.baseURL`, `ProviderConnectionRecord.defaultModel`, `ProviderConnectionRecord.connectedAt`, `ProviderConnectionRecord.expiresAt`, `ProviderConnectionRecord.oauthClientId`, `ProviderConnectionRecord.oauthTokenUrl`, `ProviderConnectionRecord.lastError`) per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/data-model.md) in `apps/sidecar/src/storage.ts` (depends on T007)
- [X] T011 [US1] Implement `ProviderManager` connection lifecycle (`ProviderConnectionStatus`, `AuthMode`, connect/disconnect locks, API key validation, lazy `@openagent/ai` `Secret.make` resolution) per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/data-model.md) in `apps/sidecar/src/provider-manager.ts` (depends on T009, T010)
- [X] T012 [US1] Implement authenticated provider routes (`GET /v1/providers`, `POST /v1/providers/:id/connect`, `POST /v1/providers/:id/disconnect`) per `contracts/sidecar-provider-api.md` in `apps/sidecar/src/provider-routes.ts` and mount them in `apps/sidecar/src/server.ts` (depends on T011)
- [X] T013 [US1] Wire connected provider credential resolution via `ProviderManager` + `@openagent/ai` `Secret.make` inside `apps/sidecar/src/model-resolver.ts` and `POST /v1/chat/stream` in `apps/sidecar/src/server.ts` (depends on T012)

**Checkpoint**: User Story 1 (MVP) is independently testable and green across Rust vault tests and sidecar API-key/chat tests.

---

## Phase 4: User Story 2 - OAuth 2.0 PKCE, Device Code & Safe Browser Launch (Priority: P1)

**Goal**: Deliver strict `https://` `open_external_url` Tauri IPC command (zero shell permissions), OAuth 2.0 PKCE with ephemeral loopback `/callback`, Device Authorization Grant with bounded polling and cancellation, and proactive `60s` single-flight access-token refresh.

**Independent Test**: Run Rust URL validation/opener tests in `apps/desktop/src-tauri/tests/provider_vault_ipc.rs` and offline sidecar OAuth PKCE / Device Code / single-flight refresh race tests in `apps/sidecar/test/providers.test.ts`.

### Tests for User Story 2

- [X] T014 [P] [US2] Add offline Rust tests validating `ExternalUrlRequest.url` rejection (`http://`, `file://`, `javascript:`, shell metacharacters) and mocked `ExternalUrlOpener` execution in `apps/desktop/src-tauri/tests/provider_vault_ipc.rs`
- [X] T015 [P] [US2] Add offline sidecar tests covering OAuth 2.0 PKCE loopback `/callback` (`S256`, `state` mismatch, timeout cleanup), Device Code polling (`authorization_pending`, `slow_down`, cancel), and concurrent single-flight `60s` refresh + revocation (`expired`) vs `5xx` (`error`) in `apps/sidecar/test/providers.test.ts`

### Implementation for User Story 2

- [X] T016 [US2] Implement `ExternalUrlOpener` (`OsExternalUrlOpener` + `MockExternalUrlOpener`, validating `ExternalUrlRequest.url` strictly per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/data-model.md) and `contracts/rust-vault-and-ipc.md`) in `apps/desktop/src-tauri/src/browser.rs`, expose `open_external_url` in `apps/desktop/src-tauri/src/commands.rs`, and register in `apps/desktop/src-tauri/src/lib.rs` (depends on T014)
- [X] T017 [US2] Implement OAuth 2.0 PKCE, Device Authorization Grant, and `60s` single-flight refresh (`ProviderAuthDescriptor.oauthPkce`, `ProviderAuthDescriptor.deviceCode`, `AuthFlowStatus`, `OAuthFlowSession.flowId`/`.providerId`/`.state`/`.codeVerifier`/`.authorizeUrl`/`.redirectUri`/`.status`/`.error`/`.createdAt`, `DeviceFlowSession.flowId`/`.providerId`/`.userCode`/`.verificationUri`/`.verificationUriComplete`/`.intervalSec`/`.expiresAt`/`.status`/`.error`) per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/data-model.md) in `apps/sidecar/src/auth-workflows.ts` and integrate with `apps/sidecar/src/provider-manager.ts` (depends on T011, T015)
- [X] T018 [US2] Expose authenticated `/v1/providers/:id/oauth/start`, `/v1/providers/:id/oauth/status`, `/v1/providers/:id/device/start`, `/v1/providers/:id/device/status`, and `/v1/providers/:id/device/cancel` endpoints per `contracts/sidecar-provider-api.md` in `apps/sidecar/src/provider-routes.ts` (depends on T017)

**Checkpoint**: User Stories 1 and 2 pass independently across Rust and Bun suites.

---

## Phase 5: User Story 3 - Custom Plugins & Dynamic Model Discovery (Priority: P2)

**Goal**: Deliver declarative `@openagent/ai` provider plugin lifecycle (`register`/`initialize`/`discoverModels`/`dispose`), HTTP compatible-plugin management, dynamic `/models` discovery with `300s` TTL cache (`models-cache.json`), manual refresh, and graceful static fallback.

**Independent Test**: Run offline sidecar tests in `apps/sidecar/test/providers.test.ts` verifying custom `@openagent/ai` plugin registration, initialization, chat streaming, plugin unload/shutdown `dispose`, `300s` cache hits, manual `refresh=true`, and static fallback on `5xx`.

### Tests for User Story 3

- [X] T019 [P] [US3] Add offline sidecar tests for `PluginRegistry` (`register`, `initialize`, custom `@openagent/ai` model execution, HTTP `POST /v1/plugins` / `DELETE /v1/plugins/:id` `dispose`) and `ModelDiscoveryService` (`300s` cache hit, `refresh=true`, static fallback on `5xx`) in `apps/sidecar/test/providers.test.ts`

### Implementation for User Story 3

- [X] T020 [P] [US3] Implement `PluginRegistry` (loading/persisting declarative custom plugins via `OPENAGENT_DATA_DIR/plugins.json` on startup/register/unload alongside programmatic plugins, implementing `ProviderPluginDescriptor.id`, `.name`, `.kind`, `.baseURL`, `.supportedAuthModes`, `.authDescriptor`, `.supportsDiscovery`, `.staticModels`, `.createModel`, `.initialize`, `.discoverModels`, `.dispose`, and `PluginSummary.id`, `.name`, `.kind`, `.supportedAuthModes`, `.supportsDiscovery`, `.initialized`) per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/data-model.md) in `apps/sidecar/src/plugin-registry.ts` (depends on T019)
- [X] T021 [P] [US3] Implement `ModelDiscoveryService` (`ModelDiscoverySource`, `DiscoveredModelRecord.id`/`.name`/`.provider`/`.kind`/`.contextWindow`, `DiscoveredModelCatalog.providerId`/`.models`/`.fetchedAt`/`.source`/`.warning`) with `300s` cache TTL and static fallback per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/data-model.md) in `apps/sidecar/src/model-discovery.ts` (depends on T010, T019)
- [X] T022 [US3] Expose `/v1/plugins`, `POST /v1/plugins` (persisting to `plugins.json`), `DELETE /v1/plugins/:id` (removing from `plugins.json` and calling `dispose()`), `GET /v1/providers/:id/models`, and `POST /v1/providers/:id/models/refresh` per `contracts/sidecar-provider-api.md` in `apps/sidecar/src/provider-routes.ts` and integrate plugin execution/discovery with `apps/sidecar/src/provider-manager.ts` and `apps/sidecar/src/model-resolver.ts` (depends on T020, T021)
- [X] T023 [US3] Wire `OPENAGENT_DATA_DIR`, `OPENAGENT_VAULT_URL`/`OPENAGENT_VAULT_TOKEN`, and deterministic `PluginRegistry.disposeAll()` cleanup on shutdown in `apps/sidecar/src/server.ts` and `apps/sidecar/src/main.ts` (depends on T022)

**Checkpoint**: User Stories 1, 2, and 3 pass offline across Rust and Bun suites.

---

## Phase 6: User Story 4 - Desktop React Provider UI & Chat Selector (Priority: P2)

**Goal**: Deliver native React + Tailwind v4 UI (`ProviderManager`, API key / OAuth PKCE / Device Code workflows, model catalog refresh, disconnect, and `ChatPanel` provider/model selection) with zero `@openagent/ai` imports and zero raw secret storage/display.

**Independent Test**: Run `apps/desktop/test/provider-ui.test.tsx` (and existing `apps/desktop/test/chat-streaming.test.tsx`) offline under `happy-dom` + `@testing-library/react` with mocked IPC (`openExternalUrl`) and mocked sidecar HTTP/SSE verifying all provider flows and chat streaming integration.

### Tests for User Story 4

- [X] T024 [P] [US4] Write offline React component tests for provider list, API key connect clearing form state, OAuth PKCE `openExternalUrl` + poll completion, Device Code display & Cancel button, model refresh fallback notice, disconnect, and `ChatPanel` connected provider/model selection in `apps/desktop/test/provider-ui.test.tsx`

### Implementation for User Story 4

- [X] T025 [P] [US4] Extend frontend DTOs (`ProviderSummary`, `AuthMode`, `AuthFlowStatus`, `OAuthFlowStartResult`, `DeviceFlowStartResult`, `PluginSummary`, `DiscoveredModelRecord`, `DiscoveredModelCatalog`) with zero `@openagent/ai` imports or secret fields in `apps/desktop/src/types/sidecar.ts` (depends on T024)
- [X] T026 [P] [US4] Extend `SidecarIpcBridge` and `createTauriIpcBridge()` with `openExternalUrl(url: string)` per `contracts/frontend-provider-ui.md` in `apps/desktop/src/transport/tauri-ipc.ts` (depends on T025)
- [X] T027 [US4] Extend `SidecarClient` with typed provider, OAuth PKCE, Device Code, plugin, and model discovery methods plus `{ provider, model }` routing in `streamChat` per `contracts/frontend-provider-ui.md` in `apps/desktop/src/transport/sidecar-client.ts` (depends on T025)
- [X] T028 [US4] Implement `ProviderManager` functional React component (API key, OAuth PKCE + safe `openExternalUrl`, Device Code polling/cancel, model refresh, disconnect, declarative plugin registration, unmount polling cleanup) per `contracts/frontend-provider-ui.md` in `apps/desktop/src/components/ProviderManager.tsx` (depends on T026, T027)
- [X] T029 [US4] Add connected provider & model selectors to `apps/desktop/src/components/ChatPanel.tsx` and compose `ProviderManager` + synchronized refresh state in `apps/desktop/src/App.tsx` (depends on T028)

**Checkpoint**: User Stories 1–4 all pass independently offline with zero UI boundary violations.

---

## Phase 7: Polish & Cross-Cutting Verification

**Purpose**: Rebuild desktop static assets and verify all workspace-wide TypeScript, lint, Bun, and Rust Cargo quality gates.

- [X] T030 [P] Rebuild `apps/desktop` Vite bundle into `apps/desktop/dist` so `tauri.conf.json` `frontendDist` contains Feature 04 UI assets
- [X] T031 Run full [quickstart.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/quickstart.md) verification suite (`bun run typecheck`, `bun run lint`, `bun test`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`) from repository root

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: Starts immediately (`T001`–`T002`).
- **Foundational (Phase 2)**: Depends on Setup (`T003`–`T005`) — blocks all user story work until `SecretStore` and `TypedErrorCode` compile.
- **User Story 1 (Phase 3, P1)**: Depends on Phase 2 — establishes Rust vault bridge + non-secret storage + API key connection + `/v1/chat/stream` `Secret` wiring.
- **User Story 2 (Phase 4, P1)**: Depends on Phase 3 (`ProviderManager` & `vault` foundation) — adds OAuth PKCE, Device Code, `60s` refresh, and `open_external_url`.
- **User Story 3 (Phase 5, P2)**: Depends on Phase 3 (`ProviderManager` & storage) — adds `PluginRegistry` and `ModelDiscoveryService` (can run concurrently with US2 once `provider-manager.ts` / `storage.ts` stabilize).
- **User Story 4 (Phase 6, P2)**: Depends on Phase 2 and aligns to HTTP/IPC contracts from US1–US3 (`provider-ui.test.tsx` tests against mocked IPC/HTTP).
- **Polish (Phase 7)**: Depends on Phases 3–6 completion.

### Parallel Opportunities

- Within **Phase 3 (US1)**: `T006` and `T007` run in parallel; `T009` and `T010` run in parallel before `T011`.
- Within **Phase 4 (US2)**: `T014` (Rust) and `T015` (Sidecar) run in parallel; `T016` (Rust browser opener) and `T017` (Sidecar OAuth/Device workflows) run in parallel.
- Within **Phase 5 (US3)**: `T020` (`plugin-registry.ts`) and `T021` (`model-discovery.ts`) run in parallel.
- Within **Phase 6 (US4)**: `T025`, `T026` can run together after `T024`.

---

## Parallel Example: User Story 2 & User Story 3

```bash
# US2 parallel Rust + Sidecar work:
Task: "T016 [US2] apps/desktop/src-tauri/src/browser.rs + commands.rs"
Task: "T017 [US2] apps/sidecar/src/auth-workflows.ts"

# US3 parallel Sidecar modules:
Task: "T020 [P] [US3] apps/sidecar/src/plugin-registry.ts"
Task: "T021 [P] [US3] apps/sidecar/src/model-discovery.ts"
```

---

## Implementation Strategy

### MVP First (User Story 1 Only)

1. Complete Phase 1 (Setup) + Phase 2 (Foundational `SecretStore` + `TypedErrorCode`).
2. Complete Phase 3 (US1: Rust `VaultServer` + sidecar API key lifecycle + `Secret`-wrapped chat streaming).
3. **STOP and VALIDATE**: Run `tests/provider_vault_ipc.rs` and `apps/sidecar/test/providers.test.ts` offline.

### Incremental Delivery

1. Setup + Foundational → `keyring` + `SecretStore` verified.
2. US1 → Keychain vault bridge + API key connect/disconnect + `/v1/chat/stream` `Secret` execution.
3. US2 → Safe `open_external_url` IPC + OAuth PKCE + Device Code + single-flight `60s` refresh.
4. US3 → `@openagent/ai` `PluginRegistry` + cached `300s` dynamic model discovery with static fallback.
5. US4 → React `ProviderManager` + `ChatPanel` connected provider/model selector.
6. Polish → Vite build + full workspace `typecheck`, `lint`, `bun test`, and `cargo` gates green.
