---
name: openagent-bun-runtime
description: Use when building or modifying Bun.serve endpoints, HTTP/SSE routes, fetch calls, ReadableStream backpressure, AbortSignal handling, subprocess spawning, graceful shutdown, or bun:test suites in apps/sidecar or scripts/.
license: OpenAgent-Internal
---

# OpenAgent Bun Runtime

## Scope and Non-Scope

- **In scope:** `Bun.serve` HTTP/SSE lifecycle, loopback binding, bearer/origin guards, streaming (`ReadableStream<Uint8Array>`), request size/timeout bounds, `fetch` timeouts, safe subprocess execution (`spawn` / `execFile`), graceful shutdown, `bun:test`, and Windows sidecar compilation (`bun build --compile` / bundling via `scripts/package-native-windows.ts`).
- **Out of scope:** SQLite schema & durability (`openagent-sqlite-durability`), Effect v4 & AI SDK internals (`openagent-effect-ai-sdk`), and Rust desktop sidecar supervision (`apps/desktop/native/src/platform/sidecar.rs`).
- **Installed versions:** Bun `1.4.4`, `@types/bun 1.4.5`.

## Core Engineering Concepts

1. **Loopback-only HTTP server:** `startSidecarServer` (`apps/sidecar/src/server.ts`) binds strictly to `127.0.0.1` (`port: options.port ?? 0`) and prints a single JSON ready handshake (`{"type":"ready","host":"127.0.0.1","port":...}\n`) to stdout for the native Rust supervisor.
2. **Per-request timeouts:** Bun's default idle timeout terminates long-lived connections unless explicitly disabled per route. Call `nativeServer.timeout(request, 0)` only on intentionally long-lived SSE or gateway mutation routes (`/v1/sessions/:sessionId/events`, `/v1/provider-connections`). Keep standard JSON routes bounded.
3. **SSE streaming & backpressure:** Wrap `ReadableStream<Uint8Array>` with `AbortController` linked to `request.signal` and `cancel(reason)`. Check `abortController.signal.aborted` before enqueueing frames, emit terminal error frames inside `try / catch`, and always remove signal listeners and close the controller in `finally`.
4. **Subprocess safety:** Never invoke `sh -c` or `cmd /c` with interpolated arguments. Use `execFile` / `spawn` with explicit argument arrays, minimal sanitized `env` allowlists, `windowsHide: true` on Windows, bounded stdout/stderr buffers, and explicit process-tree termination on abort/timeout.

## Mandatory Architectural Rules

- **Flat route handlers (`apps/sidecar/AGENTS.md`):** Keep route dispatch linear (`auth/origin check -> parse/validate -> service/store -> try/catch -> sendJson/sendError`) using helpers in `apps/sidecar/src/http/respond.ts`.
- **Single-port readiness & shutdown:** On `SIGINT`/`SIGTERM` or `handle.close()`, clear interval timers (`expirationTimer`), dispose active runs (`agentRunManager.disposeAll()`), stop `Bun.serve` (`await server.stop(true)`), close SQLite stores, and dispose the AI client in nested `try / finally` blocks so cleanup never leaks handles on partial failure.
- **Route contract parity:** Every sidecar route, SSE event name, and error code must match `docs/architecture/contracts.json` (`ARCH-CONTRACT-*`).
- **Fetch hygiene:** Every outbound `fetch` uses an explicit `AbortSignal.timeout(...)` or linked request signal, `redirect: "error"` for internal/vault/gateway hops where redirects must not occur, and never forwards raw upstream error bodies to clients.

See [references/bun-patterns.md](references/bun-patterns.md) for concrete OpenAgent `Bun.serve`, SSE `ReadableStream`, bounded body reading, and `bun:test` patterns.

## Implementation Workflow

1. **Check contracts:** Verify the route path, auth (`bearer`), response kind (`json` | `sse`), SSE event names, and error codes against `docs/architecture/contracts.json`.
2. **Enforce bounds:** Cap request body sizes and JSON depth before parsing; set explicit timeouts on outbound `fetch` and child processes.
3. **Handle cancellation:** Wire `request.signal` into `createSseResponseStream` or service `AbortController` so client disconnect stops upstream streaming immediately.
4. **Verify lifecycle cleanup:** Confirm `close()` stops timers, active runs, server sockets, and SQLite connections cleanly under `bun test`.

## Security & Failure Recovery

- Enforce `verifyBearerToken` (`timingSafeEqual`) and `isAllowedOrigin` before reading request bodies.
- Reject oversized or non-object JSON payloads (`readJsonObject` returns `null` -> `400 INVALID_JSON` / `INVALID_REQUEST`).
- On SSE failure before stream close, emit a single normalized `event: error` payload (`normalizeSseError`) with zero stack traces or secret leaks; never emit duplicate terminal events.

## Production Acceptance Checklist

- [ ] Server binds to `127.0.0.1:0` with bearer + origin enforcement on all routes.
- [ ] Long-lived SSE routes call `nativeServer.timeout(request, 0)` and propagate `request.signal` abort to `cancel()` and upstream `AbortController`.
- [ ] Every outbound `fetch` and child process has an explicit timeout, bounded output buffer, and non-shell `execFile`/`spawn` invocation.
- [ ] `close()` cleans up timers, active runs, HTTP server, SQLite handles, and AI client in `finally`.
- [ ] `bun run typecheck`, `bun run lint`, and `bun test` pass.

## Authoritative References

- [references/bun-patterns.md](references/bun-patterns.md)
- Sidecar codebase: `apps/sidecar/src/main.ts`, `apps/sidecar/src/server.ts`, `apps/sidecar/src/http/respond.ts`, `apps/sidecar/src/http/sse.ts`
- Packaging script: `scripts/package-native-windows.ts`
- Bun official documentation: https://bun.sh/docs/api/http , https://bun.sh/docs/api/sqlite , https://bun.sh/docs/cli/test
