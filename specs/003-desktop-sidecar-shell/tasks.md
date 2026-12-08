---

description: "Actionable, dependency-ordered task list for Feature 03: Tauri v2 Desktop Shell, Bun Local Sidecar Server, and React Streaming Foundation"
---

# Tasks: Tauri v2 Desktop Shell, Bun Local Sidecar Server, and React Streaming Foundation

**Input**: Design documents from `/specs/003-desktop-sidecar-shell/`
**Prerequisites**: `plan.md` (required), `spec.md` (required), `research.md`, `data-model.md`, `contracts/`, `quickstart.md`

**Tests**: Deterministic offline tests across Bun sidecar (`apps/sidecar`), React UI (`apps/desktop`), and Rust/Tauri v2 (`apps/desktop/src-tauri`) are explicitly included per [constitution.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/.specify/memory/constitution.md) Principle VI, [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/003-desktop-sidecar-shell/spec.md), and [plan.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/003-desktop-sidecar-shell/plan.md).

**Organization**: Tasks are grouped by user story (`US1`–`US3`) to enable independent implementation and verification of each slice.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (different files, no dependencies on incomplete tasks)
- **[Story]**: User story label (`[US1]`–`[US3]`) for user story phases only
- Every task includes exact target file paths and explicit [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/003-desktop-sidecar-shell/data-model.md) `Entity.field` citations where constrained fields are implemented.

## Path Conventions

- Root workspace: `package.json`, `scripts/lint.ts`
- Bun sidecar: `apps/sidecar/{package.json,tsconfig.json,src/,test/}`
- Desktop frontend: `apps/desktop/{package.json,tsconfig.json,vite.config.ts,src/,test/}`
- Desktop Rust shell: `apps/desktop/src-tauri/{Cargo.toml,tauri.conf.json,capabilities/,src/}`

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Initialize `apps/sidecar`, `apps/desktop`, and `apps/desktop/src-tauri` workspace packages and enforce monorepo lint/boundary gates.

- [X] T001 Expand root workspaces to `["packages/*", "apps/*"]` and update workspace `typecheck`/`test` scripts in `package.json`
- [X] T002 [P] Create `apps/sidecar` (`package.json`, `tsconfig.json`) and `apps/desktop` (`package.json`, `tsconfig.json`, `vite.config.ts`, `index.html`, `dist/index.html`) workspace manifests and directories
- [X] T003 [P] Create `apps/desktop/src-tauri` crate manifest (`Cargo.toml`), `build.rs`, `tauri.conf.json` (`frontendDist: "../dist"`), and least-privilege `capabilities/default.json` (`windows: ["main"]`, `permissions: ["core:default"]`)
- [X] T004 [P] Run `bun install` to link workspace packages and extend `scripts/lint.ts` to validate `apps/sidecar` and `apps/desktop` (enforcing zero `@openagent/ai` imports inside `apps/desktop`)

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Verify the Rust/Tauri v2 build context and workspace toolchain resolve cleanly before building story slices.

**⚠️ CRITICAL**: No user story phase can complete until workspace linking and Tauri build verification pass.

- [X] T005 Verify `cargo check --manifest-path apps/desktop/src-tauri/Cargo.toml` compiles Tauri v2 macro context (`tauri::generate_context!()`) cleanly offline

**Checkpoint**: Monorepo workspace, lint boundaries, and Tauri v2 crate skeleton are ready.

---

## Phase 3: User Story 1 - Authenticated Local Sidecar HTTP & SSE Execution (Priority: P1) 🎯 MVP

**Goal**: Deliver `apps/sidecar` (`@openagent/sidecar`) binding strictly to `127.0.0.1:0`, verifying `OPENAGENT_SIDECAR_TOKEN` with `timingSafeEqual`, enforcing Tauri/loopback Origin/CORS checks, validating payloads, and streaming `@openagent/ai` events over SSE with disconnect `AbortSignal` cleanup.

**Independent Test**: Run `apps/sidecar/test/sidecar.test.ts` offline against `@openagent/ai/testing` / mock `fetch` and an ephemeral `127.0.0.1:0` listener verifying startup handshake, `401` auth rejections, `403` foreign Origin rejections, `204` CORS preflight, `400` payload validation, incremental SSE events, mid-stream `event: error`, and disconnect abort cleanup.

### Tests for User Story 1

> **NOTE: Write these tests FIRST and verify they fail before implementation completes.**

- [X] T006 [P] [US1] Write offline sidecar unit and ephemeral `127.0.0.1:0` integration tests (stdout `ReadyHandshake`, `401` auth, `403` Origin, `204` `OPTIONS`, `400` validation/forbidden credentials, SSE `StreamEvent` deltas, `event: error`, client disconnect `AbortSignal`) in `apps/sidecar/test/sidecar.test.ts`

### Implementation for User Story 1

- [X] T007 [P] [US1] Implement optional `provider`/`model`/`baseURL` resolver reading real credentials strictly from sidecar environment variables or falling back to an injected test/default `@openagent/ai` client in `apps/sidecar/src/model-resolver.ts`
- [X] T008 [P] [US1] Implement runtime request body validation (`ChatStreamPayload.prompt`, `ChatStreamPayload.messages`, `ChatStreamPayload.system`, `ChatStreamPayload.provider`, `ChatStreamPayload.model`, `ChatStreamPayload.baseURL`, `SidecarErrorResponse.error`, rejecting `apiKey`, `authToken`, `secret`, `headers.authorization`, and `http.headers.authorization` with case-insensitive header key matching) per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/003-desktop-sidecar-shell/data-model.md) in `apps/sidecar/src/validation.ts`
- [X] T009 [P] [US1] Implement SSE stream encoder (`event: <StreamEvent.type>` + `data: <JSON>`, `SidecarSseError.kind`, `SidecarSseError.message`, `SidecarSseError.isRetryable`, `SidecarSseError.status`, `SidecarSseError.code`) and disconnect `AbortSignal` bridge in `apps/sidecar/src/sse.ts`
- [X] T010 [US1] Implement `createSidecarApp` and `startSidecarServer` (`127.0.0.1:0`, Origin/CORS allowlist, `timingSafeEqual` Bearer check, `GET /health` -> `HealthResponse.status`/`HealthResponse.port`/`HealthResponse.uptimeMs`, `POST /v1/chat/stream`, `SidecarErrorResponse.error`) per `contracts/sidecar-http-sse-api.md` and [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/003-desktop-sidecar-shell/data-model.md) in `apps/sidecar/src/server.ts` (depends on T007, T008, T009)
- [X] T011 [US1] Implement CLI entrypoint reading `OPENAGENT_SIDECAR_TOKEN` from `process.env` (never CLI args) and emitting stdout `ReadyHandshake.type`/`ReadyHandshake.host`/`ReadyHandshake.port` without logging the secret per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/003-desktop-sidecar-shell/data-model.md) in `apps/sidecar/src/main.ts` (depends on T010)

**Checkpoint**: User Story 1 (MVP) is complete and passes `apps/sidecar/test/sidecar.test.ts` offline.

---

## Phase 4: User Story 2 - Rust/Tauri v2 Sidecar Supervision & Least-Privilege IPC (Priority: P1)

**Goal**: Deliver `apps/desktop/src-tauri` supervising the Bun sidecar with CSPRNG token generation/rotation, stdout handshake parsing, `/health` probing, bounded crash restarts, serialized `restart_sidecar`, graceful shutdown termination, and typed `Result<T, TypedError>` IPC commands with zero `.unwrap()`, `.expect()`, or `panic!`.

**Independent Test**: Run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` offline verifying token uniqueness, handshake parsing, backoff bounds, loopback `/health` check, spawn/restart/shutdown lifecycle against a local test subprocess, capability restrictions, and zero-panic source hygiene.

### Tests for User Story 2

- [X] T012 [P] [US2] Write Rust unit and offline subprocess/loopback integration tests for CSPRNG tokens, `ReadyHandshake` validation, bounded backoff, `/health` probing, crash recovery, serialized restart rotation, shutdown termination, and capability/zero-panic checks in `apps/desktop/src-tauri/src/supervisor.rs` and `apps/desktop/src-tauri/tests/lifecycle.rs`

### Implementation for User Story 2

- [X] T013 [P] [US2] Implement CSPRNG 32-byte hex per-session bearer secret generator (`getrandom`) in `apps/desktop/src-tauri/src/token.rs`
- [X] T014 [P] [US2] Implement serializable `TypedError` (`TypedErrorCode`, `TypedError.code`, `TypedError.message`) per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/003-desktop-sidecar-shell/data-model.md) in `apps/desktop/src-tauri/src/error.rs`
- [X] T015 [P] [US2] Implement `SidecarConnection` (`SidecarConnection.baseUrl`, `SidecarConnection.token`) and `SidecarStatus` (`SidecarLifecycleState`, `SidecarStatus.state`, `SidecarStatus.port`, `SidecarStatus.restartCount`, `SidecarStatus.lastError`) per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/003-desktop-sidecar-shell/data-model.md) in `apps/desktop/src-tauri/src/state.rs`
- [X] T016 [US2] Implement `SidecarSupervisor` (spawn with `OPENAGENT_SIDECAR_TOKEN`, stdout `ReadyHandshake.host`/`ReadyHandshake.port` parser, `TcpStream` `/health` verification, bounded crash-restart watcher with token rotation, serialized restart mutex, graceful exit termination) per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/003-desktop-sidecar-shell/data-model.md) in `apps/desktop/src-tauri/src/supervisor.rs` (depends on T013, T014, T015)
- [X] T017 [US2] Implement typed Tauri IPC commands (`get_sidecar_connection`, `get_sidecar_status`, `restart_sidecar` returning updated `SidecarConnection.baseUrl` and `SidecarConnection.token`) per `contracts/tauri-ipc-and-capabilities.md` in `apps/desktop/src-tauri/src/commands.rs` (depends on T016)
- [X] T018 [US2] Wire Tauri v2 runtime setup, managed `SidecarSupervisor` state, `RunEvent::Exit` graceful shutdown, and `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic))]` in both `apps/desktop/src-tauri/src/lib.rs` and `apps/desktop/src-tauri/src/main.rs` (depends on T017)

**Checkpoint**: User Stories 1 and 2 pass independently; Rust `fmt`, `clippy`, and `cargo test` succeed with zero warnings or panics.

---

## Phase 5: User Story 3 - React Streaming UI & Authenticated Sidecar Transport (Priority: P2)

**Goal**: Deliver `apps/desktop` React + TypeScript + Tailwind CSS v4 frontend obtaining `{ baseUrl, token }` from Tauri IPC, rendering sidecar status, streaming authenticated SSE responses incrementally, handling mid-stream errors and Error Boundaries, and aborting cleanly on Cancel or unmount with zero `@openagent/ai` imports.

**Independent Test**: Run `apps/desktop/test/chat-streaming.test.tsx` offline under `happy-dom` + `@testing-library/react` with mocked IPC and SSE `fetch` verifying status badge updates, incremental delta streaming, `401` token refresh retry, mid-stream error display, Error Boundary isolation, Cancel abort, and unmount `AbortController` cleanup.

### Tests for User Story 3

- [X] T019 [P] [US3] Set up `happy-dom` test environment (`apps/desktop/test/setup.ts`) and write offline React streaming/abort/reconnect/ErrorBoundary tests in `apps/desktop/test/chat-streaming.test.tsx`

### Implementation for User Story 3

- [X] T020 [P] [US3] Configure Tailwind CSS v4 centralized `@theme` design tokens and WebView entry (`apps/desktop/src/tokens.css`, `apps/desktop/index.html`, `apps/desktop/src/main.tsx`)
- [X] T021 [P] [US3] Define frontend DTOs (`SidecarConnection`, `SidecarStatus`, `StreamEvent`, `ChatMessage`) with zero `@openagent/ai` imports in `apps/desktop/src/types/sidecar.ts`
- [X] T022 [P] [US3] Implement typed Tauri IPC bridge (`getSidecarConnection`, `getSidecarStatus`, `restartSidecar`) per `contracts/frontend-transport-api.md` in `apps/desktop/src/transport/tauri-ipc.ts` (depends on T021)
- [X] T023 [US3] Implement authenticated `POST /v1/chat/stream` SSE `fetch` client (`ReadableStream` frame parser, `AbortSignal`, one-shot `401`/connection-error refresh via `getSidecarConnection`) per `contracts/frontend-transport-api.md` in `apps/desktop/src/transport/sidecar-client.ts` (depends on T022)
- [X] T024 [P] [US3] Implement `ErrorBoundary` (`apps/desktop/src/components/ErrorBoundary.tsx`), `StatusBadge` (`apps/desktop/src/components/StatusBadge.tsx`), and `ChatPanel` (`ChatStreamState.status`, `ChatStreamState.messages`, `ChatStreamState.error`, `useReducer`, `useEffect` unmount `AbortController` cleanup, `useRef`, Cancel button) per [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/003-desktop-sidecar-shell/data-model.md) in `apps/desktop/src/components/ChatPanel.tsx` and `apps/desktop/src/App.tsx` (depends on T023)

**Checkpoint**: User Stories 1, 2, and 3 all pass independently offline.

---

## Phase 6: Polish & Cross-Cutting Verification

**Purpose**: Build frontend static assets for Tauri `frontendDist` and verify every TypeScript, lint, Bun test, and Rust gate from `quickstart.md`.

- [X] T025 [P] Build `apps/desktop` Vite bundle into `apps/desktop/dist` so `tauri.conf.json` `frontendDist` contains current static assets
- [X] T026 Run full [quickstart.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/003-desktop-sidecar-shell/quickstart.md) verification suite (`bun run typecheck`, `bun run lint`, `bun test`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`) from repository root

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: Starts immediately — adds `apps/*` workspaces, scaffolds `apps/sidecar` and `apps/desktop`, and updates `scripts/lint.ts`.
- **Foundational (Phase 2)**: Depends on Phase 1 (`T005`) — validates Tauri v2 crate resolution before user stories begin.
- **User Story 1 (Phase 3, P1)** & **User Story 2 (Phase 4, P1)**: Both depend on Phase 2 and can execute in parallel (`apps/sidecar` TypeScript vs `apps/desktop/src-tauri` Rust).
- **User Story 3 (Phase 5, P2)**: Depends on Phase 2 (and aligns to IPC/HTTP contracts from US1 & US2); tests run offline against mocked IPC/SSE.
- **Polish (Phase 6)**: Depends on Phases 3–5 completion.

### Parallel Opportunities

- Within **Phase 1**: `T002`, `T003`, and `T004` run in parallel after `T001` (with `bun install` running after `T002` package manifests exist).
- Across **US1** & **US2**: Sidecar (`T006`–`T011`) and Rust shell (`T012`–`T018`) are independent codebases and can proceed concurrently.
- Within **US1**: `T007`, `T008`, `T009` run in parallel after `T006`.
- Within **US2**: `T013`, `T014`, `T015` run in parallel after `T012`.
- Within **US3**: `T020`, `T021`, `T022` run in parallel after `T019`.

---

## Parallel Example: User Story 1 & User Story 2

```bash
# US1 sidecar modules in parallel:
Task: "T007 [P] [US1] apps/sidecar/src/model-resolver.ts"
Task: "T008 [P] [US1] apps/sidecar/src/validation.ts"
Task: "T009 [P] [US1] apps/sidecar/src/sse.ts"

# US2 Rust modules in parallel:
Task: "T013 [P] [US2] apps/desktop/src-tauri/src/token.rs"
Task: "T014 [P] [US2] apps/desktop/src-tauri/src/error.rs"
Task: "T015 [P] [US2] apps/desktop/src-tauri/src/state.rs"
```

---

## Implementation Strategy

### MVP First (User Story 1 Only)

1. Complete Phase 1 (Setup) + Phase 2 (Foundational).
2. Complete Phase 3 (US1: `apps/sidecar` HTTP/SSE server).
3. **STOP and VALIDATE**: Run `apps/sidecar/test/sidecar.test.ts` offline.

### Incremental Delivery

1. Setup + Foundational → Workspace, lint boundaries, and Tauri build verified.
2. US1 → Authenticated loopback Bun sidecar (`GET /health`, `POST /v1/chat/stream`).
3. US2 → Rust/Tauri v2 supervisor (`get_sidecar_connection`, `get_sidecar_status`, `restart_sidecar`) + least-privilege capabilities.
4. US3 → React + Tailwind streaming UI + Cancel/ErrorBoundary/auto-refresh.
5. Polish → Full `typecheck`, `lint`, `bun test`, `cargo fmt`, `cargo clippy`, `cargo test` green.

---

## Notes

- `packages/ai` (`@openagent/ai`) remains untouched except as consumed by `apps/sidecar`.
- All tasks verify offline without live API keys.
- Strictly excludes Feature 04 provider connection lifecycle/OAuth/keychain/model discovery, Bifrost/LangGraph/MCP/tools, and compaction/freeform/media.
