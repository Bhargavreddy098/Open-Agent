# Quickstart Validation Guide: Feature 03 (`003-desktop-sidecar-shell`)

## Prerequisites

- Bun `1.4.5+`
- Rust toolchain (`rustc`, `cargo`, `clippy`, `rustfmt`)
- Workspace dependencies installed from repo root: `bun install`

## Verification Commands

Run from repository root (`c:\Users\bharg\OneDrive\Desktop\openagent`):

```powershell
# 1. TypeScript strict typecheck across @openagent/ai, @openagent/sidecar, and @openagent/desktop
bun run typecheck

# 2. Monorepo lint & boundary conformance (includes zero @openagent/ai in apps/desktop)
bun run lint

# 3. Bun offline test suite (packages/ai + apps/sidecar + apps/desktop React/SSE tests)
bun test

# 4. Rust / Tauri v2 shell verification (zero warnings, formatted, all supervisor/IPC tests passing)
cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --check
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml
```

## Validation Scenarios

1. **Sidecar (`apps/sidecar`)**:
   - Ephemeral `127.0.0.1:0` server start + JSON stdout readiness check without secret leakage.
   - `401` rejection on `/health` and `/v1/chat/stream` without Bearer token or with wrong token.
   - `403` rejection for disallowed external `Origin` headers; `204` CORS preflight for allowed Tauri/loopback origins.
   - `400` rejection for malformed JSON, missing/conflicting `prompt`/`messages`, or WebView-supplied `apiKey`.
   - Valid `POST /v1/chat/stream` backed by `@openagent/ai/testing` / echo client streaming `text-delta`, `finish`, mid-stream `event: error`, and `AbortSignal` cleanup on client abort.

2. **Rust Shell (`apps/desktop/src-tauri`)**:
   - CSPRNG token generation (unique, 64 hex chars, zero static fallback).
   - Handshake JSON parser (`127.0.0.1` + valid port validation, rejection of `0.0.0.0` or invalid JSON).
   - Bounded exponential backoff & max-restart limit enforcement.
   - Real loopback TCP `/health` check + child process spawn/restart/shutdown lifecycle tests (spawning a lightweight Bun/test subprocess).
   - Capability audit verifying `capabilities/default.json` has zero `shell:*` or `fs:*` permissions and source audit verifying zero `.unwrap()`/`.expect()`/`panic!` in production paths.

3. **React Frontend (`apps/desktop`)**:
   - Mocked Tauri IPC + mocked SSE `fetch` verifying status badge updates, incremental text delta rendering, mid-stream `event: error` handling, Error Boundary fallback, token refresh after stale `401`, Cancel abort, and unmount `AbortController` cleanup.
