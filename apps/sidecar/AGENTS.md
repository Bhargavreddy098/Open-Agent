# AGENTS.md

Backend-specific guidance for AI coding agents working in `apps/sidecar`. Always read and follow the root [AGENTS.md](../../AGENTS.md) and [.specify/memory/constitution.md](../../.specify/memory/constitution.md).

## Mandatory Human-Style Backend Standard (Strict)

Write clean, limited, senior-human TypeScript code — **zero over-engineering, zero speculative abstractions, and zero cryptic type gymnastics**:

1. **Flat, Readable Route Handlers**:
   - Keep HTTP/SSE route handlers flat and linear: parse/validate request -> call service/store -> `try / catch` error mapping using `sendJson`, `sendError`, and `readJsonObject` from [src/http.ts](src/http.ts).
   - Never hide simple route dispatch behind over-engineered middleware stacks or dynamic handler-factory chains.
2. **Control Flow (`if / else`, `switch`)**:
   - Use early-return `if` guards (`if (!service) return sendError(...)`) to keep nesting shallow.
   - Use clear `if / else` blocks for two-way branching. **Never** write nested ternary expressions (`a ? b ? c : d : e`).
   - Use `switch (value)` with explicit `case` blocks when branching across 3+ discrete modes, event types, or actions instead of long `if / else if` chains.
3. **`async / await` & `try / catch / finally`**:
   - Always use `async / await` for asynchronous I/O (never `.then().catch()` chains).
   - Wrap every HTTP request, `fetch`, `request.json()`, filesystem, SQLite, child-process, and `@openagent/ai` boundary in explicit `try / catch` (plus `finally` for cleanup of streams, locks, timers, or handles).
   - Catch errors as `unknown`, narrow safely (`error instanceof SidecarRequestError`, `error instanceof Error`), and return structured errors via `sendError(...)`. Empty `catch {}` blocks are forbidden.
4. **Collections & Naming (`.map`, `.filter`, `.find`, `Map`, `Set`)**:
   - Use clean `.map()`, `.filter()`, `.find()`, `Map`, and `Set` transformations with descriptive parameter names (`connection`, `provider`, `modelId`, `event`) — never 1-letter variables (`v`, `r`, `c`, `p`, `m`), terse `check()`/`object()` micro-helpers, or `Parameters<Parameters<...>>`.
5. **Security & Trust Boundaries**:
   - Bind strictly to `127.0.0.1:0`, authenticate requests with the per-session bearer token, validate untrusted inputs once at HTTP/IPC ingress, and never log or return raw API keys or tokens.
