> **Historical record.** This specification documents work completed before the Phase 9 desktop cutover (2026-12-15). Any React/Astryx/Vite/Tauri desktop presentation it describes was removed from the repository; current governance lives in [AGENTS.md](../AGENTS.md), [docs/frontend-architecture.md](../docs/frontend-architecture.md), and `docs/architecture/*.json`. See [specs/README.md](../README.md) for what remains live.

# Feature Specification: Tauri v2 Desktop Shell, Bun Local Sidecar Server, and React Streaming Foundation

**Feature Branch**: `003-desktop-sidecar-shell`

**Created**: 2026-12-08

**Status**: Draft

**Input**: User description: "Implement Feature 03: Tauri v2 Desktop Shell, Bun Local Sidecar Server, and React Streaming Foundation (`003-desktop-sidecar-shell`) aligned with `.specify/memory/constitution.md`."

## Clarifications

### Session 2026-12-08

- Q: How should the sidecar's `POST /v1/chat/stream` endpoint resolve the target AI model and provider before Feature 04 adds persisted provider connections? → A: Accept optional `provider` and `model` identifiers in `POST /v1/chat/stream` (falling back to a sidecar-configured default client/model when omitted), resolve credentials only from sidecar environment variables or an injected test client, and never accept raw API keys from the WebView.
- Q: How should the Rust desktop shell deliver the per-session bearer secret to the Bun sidecar and receive the sidecar's dynamic port handshake? → A: Pass the per-session secret to the child sidecar via a dedicated environment variable (`OPENAGENT_SIDECAR_TOKEN`, never CLI args) and emit one structured JSON readiness line with `{ host, port }` on stdout once bound to `127.0.0.1`.
- Q: When the Rust supervisor restarts the sidecar (either automatically after a crash or via `restart_sidecar`), should it rotate to a new per-session secret and update `get_sidecar_connection`, or reuse the initial launch secret? → A: Rotate to a newly generated random secret on each sidecar spawn/restart, return updated `{ baseUrl, token }` from `restart_sidecar` and `get_sidecar_connection`, and refresh connection details in the frontend adapter.
- Q: How should the Bun sidecar enforce CORS and `Origin` header checks for requests coming from the Tauri v2 WebView versus external browser origins? → A: Permit absent `Origin` (Rust supervisor/tests) and explicit Tauri/loopback dev origins (`tauri://localhost`, `http(s)://tauri.localhost`, `http://localhost:*`, `http://127.0.0.1:*`), respond to preflight `OPTIONS` for those origins, and reject foreign web origins with `403`.
- Q: What SSE frame format should `POST /v1/chat/stream` emit for normalized `StreamEvent` items and mid-stream failures? → A: Emit `event: <StreamEvent.type>` + `data: <JSON StreamEvent>` for normal SDK events, and `event: error` + `data: {"kind","message","isRetryable","status?","code?"}` for mid-stream errors.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Authenticated Local Sidecar HTTP & SSE Execution (Priority: P1)

As the desktop shell and local frontend, I need a dedicated local backend server that binds exclusively to `127.0.0.1` on an OS-assigned dynamic port, enforces per-session bearer token authentication on every route, validates incoming chat payloads at runtime, and streams AI responses over SSE via `@openagent/ai`, so that all AI execution remains isolated from the UI layer and unauthorized local processes cannot access the runtime.

**Why this priority**: Process-isolated AI execution over an authenticated localhost HTTP/SSE boundary is the foundational security and architectural invariant of the application.

**Independent Test**: Can be fully tested offline by spawning or invoking the sidecar server with a deterministic test AI client (`@openagent/ai/testing` / mock `fetch`), checking loopback binding and dynamic port handshake reporting, verifying `401` rejections on unauthenticated requests, validating `400` responses on invalid payloads, and verifying incremental SSE events, mid-stream errors, and disconnect-triggered `AbortSignal` cleanup.

**Acceptance Scenarios**:

1. **Given** the sidecar process starts with a supervisor-issued per-session secret and dynamic port configuration (`0`), **When** it finishes binding to `127.0.0.1`, **Then** it emits a structured startup handshake reporting its assigned port and readiness without exposing secrets.
2. **Given** an HTTP or SSE request to `GET /health` or `POST /v1/chat/stream` without a valid `Authorization: Bearer <token>` header matching the session secret, **When** received by the sidecar, **Then** the server immediately rejects the request with HTTP `401` and a structured JSON error payload without invoking `@openagent/ai`.
3. **Given** an authenticated `POST /v1/chat/stream` request with an invalid JSON body or invalid request schema, **When** validated at runtime, **Then** the server responds with HTTP `400` and a structured JSON validation error without invoking `@openagent/ai`.
4. **Given** a valid authenticated `POST /v1/chat/stream` request, **When** `@openagent/ai` produces `StreamEvent` items or a mid-stream `AIError`, **Then** the sidecar streams normalized SSE events cleanly to the caller, surfaces mid-stream failures as structured SSE error frames, and aborts the underlying `@openagent/ai` operation via `AbortSignal` whenever the client disconnects.

---

### User Story 2 - Rust/Tauri v2 Sidecar Supervision & Least-Privilege IPC (Priority: P1)

As a desktop user launching the OpenAgent application, I want the native desktop shell to generate a per-session secret, launch and health-check the local sidecar automatically, recover cleanly from unexpected sidecar crashes, terminate the sidecar on exit, and expose strictly scoped status/connection commands to the UI, so that the desktop app works reliably out of the box with least-privilege OS boundaries.

**Why this priority**: Reliable sidecar lifecycle management, secret issuance, and least-privilege IPC are required before the desktop shell can connect the WebView to the local AI runtime safely.

**Independent Test**: Can be fully tested offline with Rust unit/integration tests and capability audits verifying per-session token generation, startup handshake parsing, health-check probing, bounded-backoff crash restart transitions, graceful shutdown cleanup, typed `Result<T, TypedError>` IPC responses, and zero `.unwrap()`/`.expect()`/`panic!` or permissive shell/filesystem capabilities.

**Acceptance Scenarios**:

1. **Given** the desktop shell initializes on startup, **When** launching the sidecar, **Then** it generates a fresh per-session bearer secret, spawns the sidecar process with that secret, captures the dynamic loopback port from the startup handshake, verifies readiness via authenticated `GET /health`, and stores connection details in managed state.
2. **Given** the managed sidecar crashes unexpectedly while running, **When** detected by the supervisor, **Then** status transitions through restarting with bounded backoff up to a capped retry limit (or transitions to a typed error state if recovery fails), updating managed connection state when a replacement instance becomes healthy.
3. **Given** the WebView invokes `get_sidecar_connection`, `get_sidecar_status`, or `restart_sidecar`, **When** handled by the desktop shell, **Then** commands execute within explicit least-privilege Tauri v2 capabilities (with zero raw shell or unrestricted filesystem access exposed to the WebView) and return serializable `Result<T, TypedError>` payloads.
4. **Given** the desktop application closes or exits, **When** shutdown hooks run, **Then** the supervised sidecar process is gracefully terminated so no orphaned local server remains running.

---

### User Story 3 - React Streaming UI & Authenticated Sidecar Transport (Priority: P2)

As an end user interacting with the desktop interface, I want the React UI to obtain the sidecar connection from desktop IPC, display live sidecar status, send chat prompts over authenticated HTTP/SSE, view incremental streaming text updates, handle errors gracefully, and cancel an active response at any time, so that conversations feel responsive and resilient without ever embedding AI SDK logic in the WebView.

**Why this priority**: Delivering a resilient streaming presentation layer completes the vertical slice from desktop shell to sidecar to WebView while preserving strict separation of concerns.

**Independent Test**: Can be tested offline via frontend component and transport tests with mocked Tauri IPC (`get_sidecar_connection`, `get_sidecar_status`, `restart_sidecar`) and mocked SSE `fetch` streams verifying incremental delta rendering, mid-stream error display, Error Boundary recovery, user Cancel/Abort cleanup, unmount abort cleanup, and zero `@openagent/ai` imports in the frontend bundle/sources.

**Acceptance Scenarios**:

1. **Given** the desktop frontend mounts, **When** it queries sidecar connection and status via the typed IPC adapter, **Then** it displays the current sidecar lifecycle status (`starting`, `running`, `restarting`, `stopped`, `error`) and enables sending prompts once ready without importing `@openagent/ai`.
2. **Given** a user submits a prompt while the sidecar is running, **When** the frontend sends an authenticated `POST /v1/chat/stream` request carrying the session bearer token, **Then** incremental text deltas render in order as SSE frames arrive and finalize cleanly when the stream completes.
3. **Given** a stream encounters a mid-stream SSE error event or HTTP/network failure, **When** received by the frontend, **Then** the UI stops streaming cleanly, displays a user-readable error state (and isolates rendering faults via React Error Boundary), and allows retrying or restarting the sidecar.
4. **Given** an active streaming response in progress, **When** the user triggers Cancel (or the streaming component unmounts), **Then** the active `AbortController` cancels the HTTP/SSE connection immediately, discards stale incoming chunks, and restores idle state without memory leaks.

---

### Edge Cases

- What happens when a local process on the same machine probes `GET /health` or `POST /v1/chat/stream` with a missing, malformed, or wrong bearer token? Every endpoint must reject the request with HTTP `401` and never execute `@openagent/ai` or leak session metadata.
- What happens when the sidecar fails to bind or fails to emit a valid startup handshake within the startup timeout? The Rust supervisor must clean up any partial child process, record a structured error state, and return a typed error from `get_sidecar_connection` rather than hanging or panicking.
- What happens when the sidecar restarts via crash recovery or `restart_sidecar` and binds to a new dynamic port with a freshly rotated session secret? The Rust supervisor must update managed connection state atomically (`baseUrl` + new `token`), `restart_sidecar` must return the updated `{ baseUrl, token }`, and the frontend transport adapter must refresh connection details from `get_sidecar_connection` / `restart_sidecar` on reconnect or stale `401`/connection errors rather than sticking to stale details.
- What happens when a client drops an SSE connection abruptly while `@openagent/ai` is mid-stream? The sidecar must detect stream cancellation/close, abort the active `@openagent/ai` execution via `AbortSignal`, and release stream resources in `finally` blocks.
- What happens when a malformed SSE frame or unexpected non-JSON payload arrives on the frontend? The frontend SSE reader must surface a structured stream error and transition to an error state without throwing an uncaught rejection or leaving stale loading indicators.
- What happens when `restart_sidecar` is invoked concurrently from multiple UI triggers? The Rust supervisor must serialize restart transitions cleanly so duplicate orphaned sidecar processes are never spawned.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: The local TypeScript sidecar MUST run on Bun using strict ESM (`"type": "module"`), `strict: true`, `async`/`await`, explicit `try`/`catch`/`finally` blocks with `unknown` error narrowing, zero `any`, zero `var`/`require`, and zero silent `catch {}` blocks.
- **FR-002**: The sidecar MUST bind strictly to `127.0.0.1` using dynamically allocated port `0`, read its per-session secret from the environment (`OPENAGENT_SIDECAR_TOKEN`, never CLI flags), and emit one structured JSON readiness line (`{ host, port }`) on stdout once bound without printing the session secret to stdout/logs.
- **FR-003**: Every HTTP and SSE endpoint on the sidecar (`GET /health`, `POST /v1/chat/stream`) MUST enforce constant-time or strict bearer token verification against the Rust-issued per-session secret, returning HTTP `401` JSON errors for missing or invalid tokens before processing request bodies, and MUST enforce origin isolation (permitting absent `Origin` or explicit Tauri/loopback dev origins `tauri://localhost`, `http(s)://tauri.localhost`, `http://localhost:*`, `http://127.0.0.1:*`, handling `OPTIONS` preflight for allowed origins, and rejecting disallowed external `Origin` headers with `403`).
- **FR-004**: `POST /v1/chat/stream` MUST validate incoming JSON request payloads (`messages` or `prompt`, optional `system`, optional `provider` and `model`, rejecting raw API keys from the WebView) at runtime, reject invalid payloads with HTTP `400` structured JSON errors, resolve any provider credentials strictly from sidecar environment variables or an injected test client (falling back to a configured default model/client when omitted), delegate AI execution exclusively to `@openagent/ai`, stream normalized frames over `text/event-stream` (`event: <StreamEvent.type>` + `data: <JSON StreamEvent>`, and `event: error` + `data: {"kind","message","isRetryable","status?","code?"}` for mid-stream failures), and cancel active `@openagent/ai` streams via `AbortSignal` upon client disconnect.
- **FR-005**: The Rust/Tauri v2 desktop shell MUST generate a fresh cryptographically random per-session auth token on each spawn/restart, spawn and supervise the Bun sidecar, verify readiness via authenticated health checks, automatically restart on unexpected crashes with bounded backoff, serialize restart transitions, and gracefully terminate the sidecar on application exit.
- **FR-006**: The Rust/Tauri v2 desktop shell MUST store sidecar connection info and lifecycle state in managed state and expose typed IPC commands (`get_sidecar_connection`, `get_sidecar_status`, `restart_sidecar` returning updated connection info) returning `Result<T, TypedError>` with zero `.unwrap()`, `.expect()`, or `panic!` in production paths.
- **FR-007**: The Tauri v2 shell MUST define explicit least-privilege capabilities and permissions granting only required window/IPC access while prohibiting raw shell execution or unrestricted filesystem access from the WebView.
- **FR-008**: The React + TypeScript + Tailwind CSS frontend MUST reside strictly as a presentation layer with zero `@openagent/ai` imports, built using functional components, native React hooks (`useState`, `useReducer`, `useEffect` with deterministic `AbortController` cleanup, `useRef`), React Error Boundaries, and utility-first Tailwind CSS with centralized design tokens.
- **FR-009**: The frontend transport adapter MUST retrieve `{ baseUrl, token }` via Tauri IPC, send authenticated `POST /v1/chat/stream` requests, render incremental streaming text deltas, display sidecar status and mid-stream/transport errors, and support immediate user-initiated Cancel/Abort and unmount cleanup without stale closures or leaked listeners.
- **FR-010**: Offline deterministic verification MUST cover sidecar HTTP/SSE routes, auth rejection, validation errors, and disconnect cancellation (using `@openagent/ai/testing` or mock `fetch`), React streaming/abort/error component flows with mocked IPC and SSE streams, and Rust `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test`.
- **FR-011**: Provider connection lifecycle UI, OAuth/device auth flows, OS keychain credential persistence, provider management endpoints, Bifrost gateway, LangGraph orchestration, MCP client connections, filesystem/terminal agent tools, compaction, freeform tools, and non-text media modalities MUST remain out of scope for this feature slice.

### Key Entities *(include if feature involves data)*

- **Sidecar Connection Info**: Session-scoped connection record (`baseUrl`, `token`) created by the Rust supervisor and retrieved by the WebView via `get_sidecar_connection`.
- **Sidecar Lifecycle Status**: Discriminated status record (`state`: `"starting" | "running" | "restarting" | "stopped" | "error"`, optional `port`, `restartCount`, `lastError`) managed by the Rust supervisor and exposed via `get_sidecar_status`.
- **Typed IPC Error (`TypedError`)**: Serializable structured error returned by Tauri IPC commands containing an error code/kind and human-readable message.
- **Chat Stream Request & SSE Envelope**: Runtime-validated JSON payload sent to `POST /v1/chat/stream` and normalized SSE frames (`StreamEvent` data events and structured error events) returned to the frontend.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: 100% of unauthenticated or wrong-token requests to any sidecar endpoint fail with HTTP `401` and execute `0` AI generation calls, while the sidecar never binds to non-loopback network interfaces (`0.0.0.0`) or hardcoded ports.
- **SC-002**: 100% of sidecar lifecycle states (initial startup handshake, authenticated health verification, crash detection with bounded restart, serialized manual restart, and clean shutdown termination) pass deterministic supervisor verification with zero `.unwrap()`, `.expect()`, or `panic!` in production Rust paths.
- **SC-003**: 100% of invalid `POST /v1/chat/stream` requests reject with HTTP `400` prior to AI dispatch, while valid requests stream incremental events and abort upstream `@openagent/ai` execution promptly upon client disconnect or UI Cancel.
- **SC-004**: 100% of frontend streaming, cancellation, and error-isolation scenarios pass offline without any `@openagent/ai` dependency or import inside the WebView layer.
- **SC-005**: All offline verification suites across TypeScript (`typecheck`, `lint`, sidecar tests, frontend tests) and Rust (`cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`) pass with zero warnings or live network/provider dependencies.

## Assumptions

- **Foundation Dependency**: Builds on `@openagent/ai` (`packages/ai`) implemented in Features 01 and 02, plus root workspace configuration (`package.json`, `tsconfig.base.json`).
- **Workspace Placement**: Exact workspace directories (e.g., `apps/sidecar` or `packages/sidecar`, and `apps/desktop` with `apps/desktop/src-tauri`) will be finalized in `/speckit-plan` within the existing Bun workspace layout.
- **Deterministic Offline Mode**: For `POST /v1/chat/stream` in Feature 03 (before Feature 04 provider connection persistence), requests accept optional `provider`/`model` identifiers and default to a sidecar-configured client/model when omitted, reading any real provider credentials exclusively from sidecar environment variables or using an injected test client in offline tests.
- **Bounded Crash Recovery**: Reasonable defaults (such as a capped exponential backoff delay and maximum restart attempt count, e.g., 3–5 attempts) will be specified in `/speckit-plan` to prevent infinite crash loops.
