# Implementation Plan: Provider Connection Lifecycle, Auth Workflows, Keychain Persistence, Plugin Lifecycle, Dynamic Model Discovery, and Provider Endpoints

**Branch**: `004-provider-lifecycle-auth` | **Date**: 2026-12-08 | **Spec**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/spec.md)

**Input**: Feature specification from `specs/004-provider-lifecycle-auth/spec.md`, aligned with [constitution.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/.specify/memory/constitution.md) and building on Feature 03 (`003-desktop-sidecar-shell`).

## Summary

Extend the three-tier desktop architecture established in Feature 03 (`apps/desktop` React UI -> `apps/desktop/src-tauri` Rust shell <-> `apps/sidecar` Bun runtime executing `@openagent/ai`) with full provider lifecycle management:
1. **Rust / Tauri v2 (`apps/desktop/src-tauri`)**: Add `SecretStore` (`OsKeyringSecretStore` via `keyring` + offline `InMemorySecretStore`), run an internal authenticated `127.0.0.1:0` loopback vault server passing `OPENAGENT_VAULT_URL` + per-session `OPENAGENT_VAULT_TOKEN` solely to the sidecar process, and expose a strictly validated `open_external_url` (`https://` only) Tauri IPC command under least-privilege `core:default` capabilities and zero `.unwrap()`/`.expect()`/`panic!`.
2. **Bun Sidecar (`apps/sidecar`)**: Deliver provider connection lifecycle management (`disconnected` / `connecting` / `connected` / `error` / `expired`), API key validation, OAuth 2.0 PKCE (with loopback callback server), Device Authorization Grant (bounded polling & cancellation), `60s` single-flight proactive token refresh, persistent non-secret metadata + `300s` model discovery cache under `OPENAGENT_DATA_DIR`, declarative `@openagent/ai` plugin registry (`register`/`initialize`/`discoverModels`/`dispose`), authenticated provider/model/plugin HTTP endpoints, and lazy `Secret`-wrapped credential wiring inside `POST /v1/chat/stream`.
3. **React + Tailwind UI (`apps/desktop`)**: Add native React + Tailwind provider management views (`ProviderManager`, API key / OAuth PKCE / Device Code flows, model catalog refresh, disconnect controls) and a connected provider/model selector in `ChatPanel`, strictly maintaining zero `@openagent/ai` imports and zero raw secret storage/display.

## Technical Context

**Language/Version**: TypeScript (`strict: true`, `exactOptionalPropertyTypes: true`, zero `any`, ESM-only) on Bun `1.4.5`, plus Rust `1.100.1` (edition 2021, Tauri `v2`, `tokio`)  
**Primary Dependencies**:
- `apps/sidecar`: `@openagent/ai` (`workspace:*`, unchanged)
- `apps/desktop`: `react`, `react-dom`, `@tauri-apps/api`, `tailwindcss`, `@tailwindcss/vite`, `vite` (tests: `happy-dom`, `@testing-library/react`)
- `apps/desktop/src-tauri`: `tauri` (`2`), `serde`, `serde_json`, `tokio`, `getrandom`, `keyring` (`3`, native credential backends)
**Storage**:
- Secrets: OS-native credential manager via Rust `SecretStore` + internal authenticated `127.0.0.1` vault bridge
- Non-secret metadata & caches: `OPENAGENT_DATA_DIR/{providers.json, models-cache.json, plugins.json}` in `apps/sidecar`
**Testing**:
- `bun test`: Offline sidecar tests (`@openagent/ai/testing`, local mock OAuth/device/discovery HTTP servers, injected in-memory vault, isolated temp `OPENAGENT_DATA_DIR`) and React provider/chat UI tests (`happy-dom` + `@testing-library/react`)
- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`: Offline Rust tests (`InMemorySecretStore`, loopback vault auth/CRUD, `open_external_url` URL validation & mock opener)
**Target Platform**: Windows / macOS / Linux desktop shell (`Tauri v2`) + local Bun runtime (`127.0.0.1`)  
**Project Type**: Multi-workspace monorepo (`packages/ai` untouched + `apps/sidecar` + `apps/desktop` + `apps/desktop/src-tauri`)  
**Performance Goals**: Single-flight deduplicated OAuth refresh within `60s` of expiry; `300s` cached model catalog reads with non-blocking static fallback on error; deterministic OAuth loopback listener and plugin shutdown cleanup  
**Constraints**: `packages/ai` untouched; zero `@openagent/ai` imports in `apps/desktop`; zero secrets in `providers.json`, logs, or WebView IPC/HTTP responses; `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]` across Rust crates; least-privilege `core:default` capabilities (no `shell:*`/`fs:*`)  
**Scale/Scope**: Feature 04 vertical slice (provider connections, API key/PKCE/Device auth, OS keychain bridge, `@openagent/ai` plugins, model discovery, provider UI + chat selector); Feature 05+ items (Bifrost, LangGraph, MCP, fs/terminal tools, compaction, non-text media) strictly excluded

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Gate Requirement | Pre-Design | Post-Design | Verification |
|---|---|---|---|---|
| **I. AI SDK Execution Environment** | `@openagent/ai` & plugin execution stay solely in Bun sidecar; React communicates via HTTP/SSE + non-secret IPC; Rust owns keychain + internal loopback vault bridge + safe URL launch | PASS | PASS | `scripts/lint.ts` blocks `@openagent/ai` in `apps/desktop`; React receives zero secrets |
| **II. AI SDK Core Invariants** | `packages/ai` untouched; credentials wrapped in `@openagent/ai` `Secret` lazily at request time; plugins use `Provider.make` / `Api.make` / `api.with`; serializable `ModelRecord` discovery output | PASS | PASS | `packages/ai` unchanged; sidecar uses `Secret.make` & `@openagent/ai/providers` |
| **III. Modern ES6+, TS & Error Handling** | Strict ESM, `strict: true`, zero `any`, `async`/`await`, explicit `try`/`catch`/`finally` with `unknown` narrowing and `Error` `cause`, zero silent `catch {}` | PASS | PASS | `bun run typecheck` + `bun run lint` across all TS/TSX workspaces |
| **IV. Native React & Tailwind CSS** | Functional React components, native hooks (`useState`, `useReducer`, `useEffect` with `AbortController` / cleanup, `useRef`), Error Boundary, Tailwind CSS v4 `@theme` tokens | PASS | PASS | `apps/desktop/src/` review + offline React UI tests |
| **V. Rust (Tauri v2) Desktop Shell** | IPC commands return `Result<T, TypedError>` with zero `.unwrap()`, `.expect()`, `panic!` in prod; least-privilege capabilities (`core:default`, strict HTTPS browser launcher without `shell:*`); `fmt`/`clippy`/`test` green | PASS | PASS | Rust source audit + `cargo fmt`/`clippy --all-targets -- -D warnings`/`cargo test` |
| **VI. Fixture-First Testing & Vertical Slice** | Offline deterministic tests across keychain mock, loopback vault, OAuth/PKCE/device/discovery mocks, plugin lifecycle, and React UI; zero live keys; Feature 05+ excluded | PASS | PASS | `bun test` + `cargo test` offline deterministic |

*Post-Design Re-evaluation*: All 6 gates pass pre-design and post-design with zero Constitution violations.

## Project Structure

### Documentation (this feature)

```text
specs/004-provider-lifecycle-auth/
├── plan.md                                  # This file (/speckit-plan output)
├── research.md                              # Phase 0 architectural & dependency decisions
├── data-model.md                            # Phase 1 entity, auth flow, plugin, and discovery schemas
├── quickstart.md                            # Phase 1 offline verification commands & scenarios
├── contracts/                               # Phase 1 cross-process contracts
│   ├── rust-vault-and-ipc.md                # Internal Rust vault bridge + open_external_url IPC & capabilities
│   ├── sidecar-provider-api.md              # Sidecar provider, API key, PKCE, Device Code, Plugin & Model endpoints
│   └── frontend-provider-ui.md              # React ProviderManager, Auth modals/forms, and ChatPanel selector
├── checklists/
│   └── requirements.md                      # Spec quality validation checklist
└── tasks.md                                 # Phase 2 output (/speckit-tasks - not created here)
```

### Source Code (repository root extensions on Feature 03)

```text
apps/desktop/src-tauri/
├── Cargo.toml                               # Add keyring crate dependency cleanly
└── src/
    ├── keychain.rs                          # SecretStore trait, OsKeyringSecretStore, InMemorySecretStore (mock for tests)
    ├── vault.rs                             # Authenticated 127.0.0.1:0 loopback secret vault HTTP server for Bun sidecar
    ├── browser.rs                           # ExternalUrlOpener trait + strict https:// validator + OS launcher (no shell)
    ├── error.rs                             # Extend TypedErrorCode (KeychainError, InvalidExternalUrl, BrowserOpenFailed, VaultStartupFailed)
    ├── supervisor.rs                        # Inject OPENAGENT_VAULT_URL & OPENAGENT_VAULT_TOKEN env on every sidecar spawn/restart
    ├── commands.rs                          # Add open_external_url IPC command (zero secret-reading IPC commands)
    └── lib.rs                               # Boot internal VaultServer alongside SidecarSupervisor, register open_external_url

apps/desktop/src-tauri/tests/
└── provider_vault_ipc.rs                    # Offline Rust tests: InMemorySecretStore, vault 401/CRUD, open_external_url validation

apps/sidecar/src/
├── secret-vault.ts                          # SidecarSecretVault client (OPENAGENT_VAULT_URL + Bearer token) & InMemorySecretVault
├── storage.ts                               # Non-secret atomic JSON store under OPENAGENT_DATA_DIR (providers.json, models-cache.json)
├── plugin-registry.ts                       # Declarative PluginRegistry (built-ins + custom Provider.make/Api.make/api.with + HTTP register + dispose)
├── auth-workflows.ts                        # API key validator, OAuth 2.0 PKCE (+ loopback callback), Device Code grant & single-flight 60s refresh
├── model-discovery.ts                       # Dynamic /models discovery, 300s TTL cache, manual refresh & static fallback ModelRecord output
├── provider-manager.ts                      # Stateful lifecycle orchestrator (disconnected/connecting/connected/error/expired) + Secret resolution
├── provider-routes.ts                       # Authenticated HTTP router for /v1/providers/*, /v1/plugins*, /v1/models*, runtime 400 validation
├── model-resolver.ts                        # Resolve connected provider credentials lazily via ProviderManager + @openagent/ai Secret.make
├── server.ts                                # Wire provider lifecycle, plugin shutdown dispose, and provider routes alongside /health & /v1/chat/stream
└── main.ts                                  # Configure OPENAGENT_DATA_DIR / OPENAGENT_VAULT_* and ensure graceful plugin cleanup on exit

apps/sidecar/test/
└── providers.test.ts                        # Offline tests: API key, PKCE callback, Device Code poll/cancel, 60s single-flight refresh, plugins, discovery cache/fallback, chat Secret wiring

apps/desktop/src/
├── types/sidecar.ts                         # Extend DTOs (ProviderSummary, AuthMode, AuthFlowState, PluginSummary, DiscoveredModel) — zero secrets/SDK types
├── transport/tauri-ipc.ts                   # Add openExternalUrl(url) typed IPC invoke() wrapper
├── transport/sidecar-client.ts              # Add typed provider/auth/plugin/model HTTP methods alongside streamChat(provider/model support)
├── components/ProviderManager.tsx           # Native hooks UI: provider list, API key, OAuth PKCE + safe browser launch, Device Code poll/cancel, plugin register, disconnect
├── components/ChatPanel.tsx                 # Add connected provider & discovered/fallback model selector cleanly feeding POST /v1/chat/stream
└── App.tsx                                  # Integrate ProviderManager + shared model selection refresh into ChatPanel

apps/desktop/test/
└── provider-ui.test.tsx                     # Offline React Testing Library + happy-dom tests for ProviderManager, auth flows, model refresh & ChatPanel provider switching
```

**Structure Decision**: Keep `packages/ai` untouched, confine OS keychain and browser-open authority to `apps/desktop/src-tauri` linked to `apps/sidecar` via an authenticated loopback vault bridge, and keep `apps/desktop` strictly limited to non-secret presentation and HTTP/IPC orchestration.

## Complexity Tracking

> No Constitution Check violations exist; table intentionally empty.

| Violation | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| None | N/A | N/A |
