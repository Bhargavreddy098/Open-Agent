# AGENTS.md

Backend-specific guidance for AI coding agents working in `apps/sidecar`. Always read and follow the root [AGENTS.md](../../AGENTS.md) and active governance in [docs/architecture/layers.json](../../docs/architecture/layers.json), [docs/architecture/ownership.json](../../docs/architecture/ownership.json), and [docs/architecture/contracts.json](../../docs/architecture/contracts.json) (note: `.specify/memory/constitution.md` is a historical reference absent on disk).

## Mandatory Human-Style & Skill-Governed Backend Standard (Strict)

Every agent working in `apps/sidecar` MUST load the task-relevant skills below **before writing code** and write code strictly in the style, patterns, and boundaries defined in these skills — **zero over-engineering, zero speculative abstractions, and zero cryptic type gymnastics**:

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
   - Bind strictly to `127.0.0.1:0`, authenticate requests with the per-session bearer token, validate untrusted inputs once at HTTP/IPC ingress, never import `@openagent/ai/internal` (`DEP-DENY-09`), and never log or return raw API keys or tokens.

## Task-Based Skill Activation Matrix (`apps/sidecar`)

Load only the skills relevant to the current task from `../../.agents/skills/<name>/SKILL.md`:

| Task Area | Required Skills |
|---|---|
| **Sidecar HTTP/SSE routes & runtime** | `openagent-ts-architecture`, `openagent-bun-runtime`, `api-and-interface-design`, `typescript-strict` |
| **Bifrost management & inference** | `openagent-bifrost-gateway`, `openagent-ts-architecture`, `openagent-backend-security`, `source-driven-development` |
| **Provider connections & model discovery** | `openagent-bifrost-gateway`, `openagent-sqlite-durability`, `openagent-backend-security`, `openagent-bun-runtime` |
| **SQLite persistence (`bun:sqlite`)** | `openagent-sqlite-durability`, `openagent-ts-architecture`, `deprecation-and-migration` |
| **Credentials, vault & authorization** | `openagent-backend-security`, `security-and-hardening`, `openagent-ts-architecture` |
| **Freehand worker & ACP** | `openagent-freehand-acp`, `openagent-backend-security`, `openagent-bun-runtime`, `source-driven-development` |
| **Sandbox & workspace execution** | `openagent-backend-security`, `openagent-bun-runtime`, `security-and-hardening` |
| **Testing & debugging** | `openagent-backend-verification`, `test-driven-development`, `debugging-and-error-recovery` |
| **Security review** | `openagent-backend-security`, `security-and-hardening`, `code-review-and-quality` |
| **Performance & observability** | `performance-optimization`, `observability-and-instrumentation`, `openagent-sqlite-durability`, `openagent-bun-runtime` |
| **Code review, simplification & release** | `openagent-backend-verification`, `code-review-and-quality`, `code-simplification`, `incremental-implementation`, `shipping-and-launch` |
