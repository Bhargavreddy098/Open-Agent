# Research & Technical Decisions: Feature 03 (`003-desktop-sidecar-shell`)

**Date**: 2026-12-08 | **Feature**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/003-desktop-sidecar-shell/spec.md)

## 1. Workspace Topology (`apps/sidecar` + `apps/desktop`)

- **Decision**: Expand root `package.json` `"workspaces"` to `["packages/*", "apps/*"]`, placing the Bun local server at `apps/sidecar` (`@openagent/sidecar`) and the Tauri v2 + React + Tailwind frontend at `apps/desktop` (`@openagent/desktop` + `apps/desktop/src-tauri`).
- **Rationale**: Separates runnable application processes (`apps/*`) from reusable SDK libraries (`packages/*`), keeps `packages/ai` untouched and UI/Tauri-free, and allows `scripts/lint.ts` to enforce process-boundary imports cleanly (`apps/desktop` must never import `@openagent/ai`).
- **Alternatives Considered**:
  - Placing sidecar under `packages/sidecar`: rejected because the sidecar is an executable daemon rather than a shared library package.

## 2. Rust Health Probe & Sidecar Handshake Transport

- **Decision**: Use `tokio::net::TcpStream` for lightweight HTTP/1.1 loopback `GET /health` probing in `apps/desktop/src-tauri` rather than pulling in `reqwest` + TLS stacks, and use `getrandom` for CSPRNG per-session hex token generation.
- **Rationale**: Keeps Rust compilation fast and dependency footprint minimal (zero OpenSSL/rustls overhead for strictly `127.0.0.1` loopback HTTP), while remaining 100% deterministic in offline `cargo test` against real ephemeral loopback listeners.
- **Alternatives Considered**:
  - Adding `reqwest`: rejected due to unnecessary TLS dependency bloat for plain loopback HTTP health checks.

## 3. Sidecar Runtime Execution (`Bun.serve` + `@openagent/ai`)

- **Decision**: Build `apps/sidecar` around a pure `createSidecarApp(options)` factory returning `{ fetch, port?, ... }` / `startSidecarServer(options)` wrapping `Bun.serve({ hostname: "127.0.0.1", port: 0, ... })`. Validate request bodies at runtime, verify Bearer tokens with `node:crypto` `timingSafeEqual`, enforce strict Tauri/loopback `Origin` checks, and bridge `ai.stream(...)` into a Web `ReadableStream<Uint8Array>` with `AbortController` cleanup on client disconnect.
- **Rationale**: Separating `createSidecarApp` from `src/main.ts` enables fast offline tests both through direct `app.fetch(...)` calls and real `127.0.0.1:0` loopback socket tests using `@openagent/ai/testing` / `AI.make({ fetch })`, with zero live provider keys.
- **Alternatives Considered**:
  - Adding Express/Hono/Fastify: rejected because Bun's native `Bun.serve` + Web `Request`/`Response` APIs require zero extra framework dependencies and enforce standard ESM/Web Streams semantics directly.

## 4. Token Rotation & Stale-Connection Recovery

- **Decision**: Rotate `OPENAGENT_SIDECAR_TOKEN` on every spawn/restart in `SidecarSupervisor`, serialize restarts under an async `tokio::sync::Mutex`, return `{ baseUrl, token }` from both `get_sidecar_connection` and `restart_sidecar`, and implement one-shot transparent connection refresh (`get_sidecar_connection`) inside `apps/desktop/src/transport/sidecar-client.ts` whenever a request encounters a `401` or connection-refused error due to a background restart.
- **Rationale**: Prevents stale credentials or dead ports from stranding the UI after crash recovery while guaranteeing no concurrent duplicate sidecar spawns.
- **Alternatives Considered**:
  - Reusing the app-launch secret across restarts: rejected because rotating secrets on respawn reduces session exposure if a previous child process exited abnormally.

## 5. React + Tailwind v4 Frontend & Offline Component Testing

- **Decision**: Build `apps/desktop` with Vite, React 19 functional components + native hooks (`useState`, `useReducer`, `useEffect`, `useRef`, class `ErrorBoundary`), Tailwind CSS v4 (`@tailwindcss/vite` + centralized `@theme` tokens in `src/tokens.css`), and `@tauri-apps/api/core` (`invoke`), using `happy-dom` + `@testing-library/react` for offline `bun test` component/abort/SSE verification.
- **Rationale**: Avoids third-party UI/state bloat per Constitution Principle IV, provides centralized Tailwind design tokens, and allows deterministic offline React DOM/stream testing in Bun without launching a native WebView.
- **Alternatives Considered**:
  - Installing Redux/Zustand or `@tauri-apps/plugin-shell`: rejected as unconstitutional (`IV` prohibits unnecessary state libraries; `V` & `I` prohibit exposing raw shell capabilities to the WebView).

## 6. Tauri v2 Compile-Time Context & Least-Privilege Capabilities

- **Decision**: Configure `apps/desktop/src-tauri/tauri.conf.json` with `frontendDist: "../dist"` (ensuring `apps/desktop/dist` placeholder or build output exists for `tauri::generate_context!()`), `bundle.active: false` (or minimal valid PNG icon), and `capabilities/default.json` granting only `"core:default"` (no `shell`, `fs`, or `http` plugins).
- **Rationale**: Ensures `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test` succeed cleanly offline in CI while strictly enforcing least-privilege Tauri v2 capability boundaries.
