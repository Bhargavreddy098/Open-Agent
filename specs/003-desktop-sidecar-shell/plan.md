# Implementation Plan: Tauri v2 Desktop Shell, Bun Local Sidecar Server, and React Streaming Foundation

**Branch**: `003-desktop-sidecar-shell` | **Date**: 2026-12-08 | **Spec**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/003-desktop-sidecar-shell/spec.md)

**Input**: Feature specification from `specs/003-desktop-sidecar-shell/spec.md`, aligned with [constitution.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/.specify/memory/constitution.md).

## Summary

Establish the three-process desktop architecture mandated by the OpenAgent constitution: (1) `apps/sidecar` (`@openagent/sidecar`), an authenticated Bun HTTP/SSE server bound strictly to `127.0.0.1:0` that enforces Bearer token auth (`OPENAGENT_SIDECAR_TOKEN`), strict Tauri/loopback Origin allowlisting, runtime payload validation, and `@openagent/ai` streaming with disconnect `AbortSignal` propagation; (2) `apps/desktop/src-tauri` (`openagent-desktop`), a Tauri v2 Rust desktop shell that generates CSPRNG per-session secrets, spawns/health-checks/restarts (bounded backoff) and gracefully stops the sidecar, enforces least-privilege capabilities, and exposes typed `Result<T, TypedError>` IPC commands (`get_sidecar_connection`, `get_sidecar_status`, `restart_sidecar`) with zero `.unwrap()`/`.expect()`/`panic!`; and (3) `apps/desktop` (`@openagent/desktop`), a React + TypeScript + Tailwind CSS v4 presentation layer consuming Tauri IPC and authenticated localhost SSE streams with zero `@openagent/ai` imports.

## Technical Context

**Language/Version**: TypeScript (`strict: true`, `exactOptionalPropertyTypes: true`, zero `any`, ESM-only) on Bun `1.4.5`, plus Rust `1.100.1` (edition 2021, Tauri `v2`, `tokio`)  
**Primary Dependencies**:
- `apps/sidecar`: `@openagent/ai` (`workspace:*`)
- `apps/desktop`: `react`, `react-dom`, `@tauri-apps/api`, `tailwindcss`, `@tailwindcss/vite`, `vite`, `@vitejs/plugin-react` (dev/test: `@testing-library/react`, `happy-dom`, `@types/react`, `@types/react-dom`)
- `apps/desktop/src-tauri`: `tauri` (`2`), `tauri-build` (`2`), `serde`, `serde_json`, `tokio` (sync/process/net/time/io), `getrandom`
**Storage**: N/A (in-memory managed Rust `SidecarSupervisor` state; no disk credential persistence—deferred to Feature 04)  
**Testing**:
- `bun test`: Offline sidecar HTTP/SSE unit + integration tests (`@openagent/ai/testing` / mock `fetch` / ephemeral `127.0.0.1:0` socket) and React streaming/abort/ErrorBoundary tests (`happy-dom` + `@testing-library/react`)
- `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`: Offline Rust unit & loopback supervisor lifecycle tests  
**Target Platform**: Windows / macOS / Linux desktop shell (`Tauri v2`) + local Bun runtime (`127.0.0.1`)  
**Project Type**: Multi-workspace monorepo (`packages/ai` + `apps/sidecar` + `apps/desktop` + `apps/desktop/src-tauri`)  
**Performance Goals**: Zero AI execution on unauthenticated (`401`), disallowed-origin (`403`), or invalid (`400`) requests; bounded restart backoff (`250ms` -> `2000ms`, max 3 retries); immediate `AbortController` cleanup on client disconnect or React Cancel/unmount  
**Constraints**: `packages/ai` untouched; zero `@openagent/ai` imports inside `apps/desktop`; zero `.unwrap()`, `.expect()`, or `panic!` in Rust production paths; zero `shell:*` / `fs:*` capabilities exposed to WebView; strict lint & ES6+/ESM rules across all TS packages  
**Scale/Scope**: Feature 03 vertical slice (`GET /health`, `POST /v1/chat/stream`, 3 Rust IPC commands, React chat streaming foundation); Feature 04+ items (OAuth/keychain, provider management UI, Bifrost/LangGraph/MCP/tools) strictly excluded

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Gate Requirement | Pre-Design | Post-Design | Verification |
|---|---|---|---|---|
| **I. AI SDK Execution Environment** | `@openagent/ai` executes exclusively in Bun sidecar (`apps/sidecar`); React WebView communicates only via Tauri IPC + localhost HTTP/SSE; Rust supervises sidecar and issues per-session token; `@openagent/ai` naming preserved | PASS | PASS | `scripts/lint.ts` enforces zero `@openagent/ai` imports in `apps/desktop`; `packages/ai` untouched |
| **II. AI SDK Core Invariants** | `packages/ai` remains UI-agnostic, zero DOM/React/Tauri bindings; sidecar uses `@openagent/ai` public Promise surface and surfaces `AIError` cleanly | PASS | PASS | `packages/ai` unchanged; `apps/sidecar` imports `@openagent/ai` + `@openagent/ai/providers` |
| **III. Modern ES6+, TS & Error Handling** | ESM-only, `strict: true`, zero `any`, `async`/`await`, explicit `try`/`catch`/`finally` with `unknown` narrowing and `Error` `cause`, zero `var`/`require`/silent `catch {}` | PASS | PASS | `bun run typecheck` + `bun run lint` across `packages/ai`, `apps/sidecar`, `apps/desktop` |
| **IV. Native React & Tailwind CSS** | Functional React components, native hooks (`useState`, `useReducer`, `useEffect` with `AbortController` cleanup, `useRef`), React Error Boundary, Tailwind CSS utilities with centralized design tokens | PASS | PASS | `apps/desktop/src/` architecture & offline React component tests |
| **V. Rust (Tauri v2) Desktop Shell** | All IPC commands return `Result<T, TypedError>`; zero `.unwrap()`, `.expect()`, `panic!` in production paths; explicit least-privilege capabilities (`core:default`, no `shell`/`fs`); `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` | PASS | PASS | `apps/desktop/src-tauri` audit + `cargo` gates |
| **VI. Fixture-First Testing & Vertical Slice** | Offline deterministic tests across sidecar, React UI, and Rust without live provider keys; Feature 04 provider persistence, Bifrost/LangGraph/MCP/tools excluded | PASS | PASS | `bun test` + `cargo test` offline deterministic |

*Post-Design Re-evaluation*: All 6 gates pass pre-design and post-design with zero violations or exceptions.

## Project Structure

### Documentation (this feature)

```text
specs/003-desktop-sidecar-shell/
├── plan.md                                  # This file (/speckit-plan output)
├── research.md                              # Phase 0 architecture & dependency decisions
├── data-model.md                            # Phase 1 Rust/Sidecar/Frontend state & DTO models
├── quickstart.md                            # Phase 1 offline verification commands & scenarios
├── contracts/                               # Phase 1 cross-process contracts
│   ├── sidecar-http-sse-api.md              # Sidecar handshake, Origin/CORS, Bearer auth, /health, /v1/chat/stream
│   ├── tauri-ipc-and-capabilities.md        # Rust IPC commands & least-privilege capabilities
│   └── frontend-transport-api.md            # React IPC adapter, SSE client, hooks & ErrorBoundary
├── checklists/
│   └── requirements.md                      # Spec quality validation checklist
└── tasks.md                                 # Phase 2 output (/speckit-tasks - not created here)
```

### Source Code (repository root)

```text
package.json                                 # Expand workspaces to ["packages/*", "apps/*"], add workspace typecheck/test scripts
scripts/lint.ts                              # Extend lint targets to apps/sidecar and apps/desktop; forbid @openagent/ai in apps/desktop

apps/
├── sidecar/
│   ├── package.json                         # @openagent/sidecar (type: module, depends on @openagent/ai)
│   ├── tsconfig.json                        # Extends ../../tsconfig.base.json (strict: true)
│   ├── src/
│   │   ├── main.ts                          # CLI bootstrap: reads OPENAGENT_SIDECAR_TOKEN, starts 127.0.0.1:0, emits stdout JSON ready line
│   │   ├── server.ts                        # createSidecarApp & startSidecarServer (Origin/CORS, Bearer timingSafeEqual, /health, /v1/chat/stream)
│   │   ├── validation.ts                    # Runtime JSON schema validation for ChatStreamPayload (rejects raw API keys, 400 errors)
│   │   ├── model-resolver.ts                # Resolves optional provider/model via sidecar env vars or injected default/test client
│   │   └── sse.ts                           # StreamEvent + AIError SSE frame serializer & AbortSignal disconnect bridge
│   └── test/
│       └── sidecar.test.ts                  # Offline unit + loopback socket tests (401, 403, 400, SSE deltas, mid-stream error, abort)
│
└── desktop/
    ├── package.json                         # @openagent/desktop (React 19, Vite, Tailwind CSS v4, @tauri-apps/api, happy-dom, testing-library)
    ├── tsconfig.json                        # Extends ../../tsconfig.base.json + DOM libs for React WebView
    ├── vite.config.ts                       # Vite + React + @tailwindcss/vite
    ├── index.html                           # Desktop WebView root HTML
    ├── dist/
    │   └── index.html                       # Initial frontendDist asset so tauri::generate_context!() compiles offline
    ├── src/
    │   ├── main.tsx                         # React root mount
    │   ├── tokens.css                       # Centralized Tailwind CSS v4 @theme design tokens
    │   ├── App.tsx                          # ErrorBoundary + StatusBadge + ChatPanel layout
    │   ├── types/
    │   │   └── sidecar.ts                   # Plain frontend DTOs (SidecarConnection, SidecarStatus, StreamEvent, TypedIpcError)
    │   ├── transport/
    │   │   ├── tauri-ipc.ts                 # Typed invoke() wrapper for get_sidecar_connection, get_sidecar_status, restart_sidecar
    │   │   └── sidecar-client.ts            # Authenticated POST /v1/chat/stream SSE parser with stale-401 connection refresh
    │   └── components/
    │       ├── ErrorBoundary.tsx            # Native React class Error Boundary with recovery
    │       ├── StatusBadge.tsx              # Sidecar lifecycle indicator + Restart control
    │       └── ChatPanel.tsx                # Native hooks (useReducer, useEffect, useRef) prompt & incremental streaming UI + Cancel
    ├── test/
    │   ├── setup.ts                         # happy-dom + testing-library DOM environment setup
    │   └── chat-streaming.test.tsx          # Offline React component, SSE delta, reconnect-on-401, mid-stream error, Cancel/unmount abort tests
    └── src-tauri/
        ├── Cargo.toml                       # Tauri v2, serde, serde_json, tokio, getrandom
        ├── build.rs                         # tauri_build::build()
        ├── tauri.conf.json                  # Tauri v2 app config (frontendDist: "../dist", main window, no permissive bundle/shell)
        ├── capabilities/
        │   └── default.json                 # Least-privilege: windows: ["main"], permissions: ["core:default"]
        └── src/
            ├── main.rs                      # Desktop binary entrypoint calling openagent_desktop_lib::run()
            ├── lib.rs                       # Tauri builder, managed SidecarSupervisor state, RunEvent::Exit graceful termination
            ├── error.rs                     # TypedError & TypedErrorCode (serializable, zero panic)
            ├── state.rs                     # SidecarConnection, SidecarStatus, SidecarLifecycleState
            ├── token.rs                     # CSPRNG 32-byte hex secret generator via getrandom
            ├── supervisor.rs                # Spawn, stdout ReadyHandshake parser, TcpStream /health probe, bounded backoff restart, serialized restart, shutdown
            └── commands.rs                  # Typed IPC: get_sidecar_connection, get_sidecar_status, restart_sidecar
```

**Structure Decision**: Place the Bun backend in `apps/sidecar` and the Tauri v2 desktop app in `apps/desktop` (`src-tauri` for Rust, `src` for React + Tailwind), updating root `package.json` workspaces to include `apps/*` and extending `scripts/lint.ts` to validate boundary rules across all workspace packages and apps.

## Architecture & Design Notes

1. **Zero-Trust Localhost Boundary (`apps/sidecar`)**:
   - Every incoming request checks `Origin` against the explicit Tauri/loopback allowlist (`403` for foreign origins; `204` for allowed `OPTIONS` preflight; absent `Origin` permitted for Rust/CLI/tests).
   - Non-`OPTIONS` requests require `Authorization: Bearer <token>` checked via `timingSafeEqual` against `OPENAGENT_SIDECAR_TOKEN` (`401` on failure) before JSON body parsing or `@openagent/ai` invocation.
   - `POST /v1/chat/stream` explicitly rejects any WebView-supplied credential keys (`apiKey`, `authToken`, `secret`, `headers.authorization`, `http.headers.authorization`, with case-insensitive header key matching) with `400`.

2. **Safe Rust Supervision (`apps/desktop/src-tauri`)**:
   - All production modules enforce `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]` in both `lib.rs` and `main.rs` alongside `cargo clippy --all-targets -- -D warnings`.
   - `SidecarSupervisor` wraps child process handle, current `SidecarConnection`, and `SidecarStatus` under `Arc` + `tokio::sync::Mutex` so concurrent restarts or shutdown hooks never double-spawn or leave orphaned Bun processes.
   - Automatic crash recovery runs on a background tokio monitor task with bounded exponential backoff (`250ms * 2^(attempt-1)` capped at `2000ms`, max 3 attempts) and fresh token rotation on every spawn.

3. **Frontend Streaming Resilience (`apps/desktop`)**:
   - `sidecar-client.ts` caches the `{ baseUrl, token }` tuple from `get_sidecar_connection`, performs one transparent refresh + retry if a request encounters `401` or a loopback connection error (caused by a background sidecar restart), and cleanly aborts active `fetch` streams via `AbortController` when Cancel is clicked or `ChatPanel` unmounts.
   - `scripts/lint.ts` fails immediately if any file under `apps/desktop/` imports `@openagent/ai` or `@openagent/ai/*`.

## Complexity Tracking

> No Constitution Check violations exist; table intentionally empty.

| Violation | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| None | N/A | N/A |
