
Sync Impact Report:
- Version change: 1.0.0 -> 1.1.0
- Modified principles:
  - I. AI SDK Execution Environment — OpenCode-Inspired Architecture (unchanged)
  - II. AI SDK Core Invariants (@openagent/ai) (unchanged)
  - III. Modern ES6+, TypeScript & Async Error Handling Standards (unchanged)
  - IV. Native React, Astryx Design System & Tailwind CSS Standards (mandated Astryx `@astryxdesign/core` + `@astryxdesign/theme-*` as sole UI component system for `apps/desktop`, per-component `@astryxdesign/core/<ComponentName>` imports, `<Theme>` + CSS entry setup, `astryx swizzle` exception gate, banned hand-rolled HTML controls and competing UI libraries, restricted Tailwind to layout glue and light `className` overrides)
  - V. Rust (Tauri v2) Desktop Shell Standards (unchanged)
  - VI. Fixture-First Testing & Vertical-Slice Discipline (unchanged)
- Added sections: None
- Removed sections: None
- Follow-up TODOs:
  - Execute Astryx UI migration pass on existing `apps/desktop/src/` components when requested.


# OpenAgent Constitution

## Core Principles

### I. AI SDK Execution Environment — OpenCode-Inspired Architecture

The `@openagent/ai` SDK MUST execute inside a dedicated local TypeScript backend/server process running on Bun (or Node.js), following OpenCode's separate server architecture, and MUST NOT execute directly inside the React WebView. Tauri v2 MUST act as the native desktop shell, replacing Electron while preserving the separate frontend/backend process architecture.

- **Backend Server & Frontend Communication**: The TypeScript sidecar MUST expose local HTTP APIs and SSE endpoints; React MUST communicate with the local backend exclusively over HTTP for requests and SSE for real-time streaming events.
- **Sidecar Lifecycle & Native Integration**: Rust MUST launch, supervise, monitor, restart when appropriate, and gracefully terminate the TypeScript sidecar. Rust MUST handle OS permissions, secure keychain access, native filesystem integration, and desktop-specific capabilities.
- **AI Runtime Ownership**: The TypeScript sidecar MUST exclusively own `@openagent/ai` SDK execution, Bifrost gateway integration, LangGraph orchestration, the Agent Harness execution lifecycle, MCP client connections, tool execution and middleware, filesystem and terminal operations, and AI streaming and session management.
- **Security**: The backend MUST bind strictly to `localhost` using a dynamically allocated port, authenticate frontend requests using a per-session token/secret issued via the Rust shell, validate all inputs at runtime, enforce tool permissions, and reject unauthorized local connections.
- **Separation of Concerns & Authoritative Runtime**: React is strictly the presentation layer, Rust/Tauri is strictly the desktop shell and native OS integration layer, and Bun/TypeScript is strictly the backend, AI SDK, and agent runtime. There MUST be only one authoritative AI execution runtime; Rust and React MUST NOT duplicate TypeScript agent orchestration or AI SDK execution responsibilities.
- **Canonical Package Naming**: All AI SDK packages and imports MUST use the `@openagent/ai` scope (e.g., `@openagent/ai`, `@openagent/ai/effect`); `@opencode/ai` naming MUST NOT be used anywhere in the repository.

### II. AI SDK Core Invariants (`@openagent/ai`)

The core AI SDK in `packages/ai` MUST remain strictly UI-agnostic, schema-first, and fail-fast before performing network I/O.

- **UI-Agnostic Package**: `packages/ai` MUST never import React, DOM-only APIs, or Tauri/Rust bindings.
- **Dual Public Surface**: Root `@openagent/ai` MUST expose plain `Promise`s and `AsyncIterable`s with zero Effect types leaked; `@openagent/ai/effect` MUST expose the full `Effect` and `Stream` API backed by the `AI` service and `RequestExecutor`.
- **Schema-First Contracts**: Canonical schemas (`LLMRequest`, `Message`, `Media.Asset`, `StreamEvent`, `AIError`, `Usage`) MUST be schema-first using Effect Schema. Tools and structured output MUST support Effect Schema, Standard Schema (with Standard JSON Schema), and raw JSON Schema.
- **Provider & API Composition**: Providers and wire protocols MUST be data-driven via `Provider.make(...)`, `Api.make(...)`, and `api.with(...)`. Models MUST be plain serializable records.
- **Error & Capability Discipline**: Every SDK failure MUST normalize to `AIError` with discriminated `details.kind` and `isRetryable`. Unsupported modalities, options, or compaction mechanisms MUST fail fast before network I/O (`UnsupportedOperation` / `InvalidRequest`) and MUST never be silently dropped.
- **Option Precedence & Caching**: Options MUST layer strictly in order: portable knobs -> `affinity` -> model-typed `native` -> `http` overlays (`headers`, `query`, `body`, `timeout`, `fetch`). Prompt caching MUST default to `"auto"` unless explicitly opted out.
- **Credential & Middleware Safety**: Credentials MUST resolve lazily at request time and be wrapped in `Secret` (redacted in `String`, `JSON.stringify`, and logs). Scoped middleware MUST never leak credentials to third-party CDN or presigned asset downloads.

### III. Modern ES6+, TypeScript & Async Error Handling Standards

All TypeScript and JavaScript code across the repository MUST adhere to modern ESM standards, structured async error handling, and strict static typing.

- **Modern ES6+ & ESM Only**: All TypeScript/JavaScript code MUST use native ES6+ features (`const`/`let`, ESM `import`/`export`, arrow functions, destructuring, spread/rest, template literals, optional chaining `?.`, nullish coalescing `??`, `Map`/`Set`, `AbortController`/`AbortSignal`, and `for await...of` for streams). Legacy `var`, CommonJS `require`, and callback pyramids are forbidden.
- **Async/Await Boundary**: Outside of Effect internals inside `@openagent/ai/effect`, all asynchronous code (Promise SDK facade, sidecar HTTP/SSE routes, LangGraph/MCP/tool orchestration, and React data/stream flows) MUST use `async`/`await` rather than nested `.then()` chains.
- **Structured Try/Catch & Typed Errors**: Every I/O, network, IPC, filesystem, JSON parsing, and sidecar boundary MUST wrap async operations in explicit `try`/`catch`/`finally` blocks. Caught values MUST be typed as `unknown` and narrowed (`error instanceof AIError` / `error instanceof Error`), preserve original context via `Error` `cause`, and map to structured error responses. Silent `catch {}` blocks that swallow errors are forbidden; cleanup (streams, abort listeners, temporary handles) MUST happen in `finally`.
- **Type Safety**: TypeScript `strict: true` is mandatory across all packages. Public APIs, HTTP/SSE payloads, and Tauri IPC commands MUST use explicit discriminated unions and zero `any`.

### IV. Native React, Astryx Design System & Tailwind CSS Standards

Frontend presentation code MUST remain lightweight, resilient to streaming failures, built on native React primitives, and styled exclusively through Astryx (`@astryxdesign/core`) with Tailwind CSS restricted to layout glue.

- **Exclusive UI Component Library (Astryx)**: `@astryxdesign/core` (paired with `@astryxdesign/theme-*` and `defineTheme` in `src/astryx-themes.ts`) MUST be the sole UI component system for `apps/desktop`. Hand-rolling raw HTML UI controls (`<button>`, `<input>`, `<textarea>`, `<select>`, `<dialog>`, custom modals, badges, alerts, tabs, cards, dropdowns) is **forbidden** whenever an equivalent Astryx component exists.
- **No Competing UI Libraries**: Introducing competing UI component libraries or primitive suites (`shadcn/ui`, MUI, Chakra UI, Ant Design, raw Radix primitives, Headless UI, etc.) is strictly **forbidden**.
- **Per-Component Imports & Root Theme Entry**: Every Astryx component MUST be imported from its dedicated subpath entry (`@astryxdesign/core/<ComponentName>`). The application root MUST wrap its UI tree with Astryx `<Theme>` and import `@astryxdesign/core/reset.css` and `@astryxdesign/core/astryx.css` once at the app entrypoint (`src/main.tsx`).
- **Tailwind Scope & Swizzle Gate**: Tailwind CSS utility classes MUST be used strictly for layout glue, spacing, and light `className` overrides on Astryx components — never to build duplicate custom UI primitives or ad-hoc global CSS sprawl. `astryx swizzle` is permitted **only** when an explicit customization cannot be achieved via Astryx props, theme tokens (`defineTheme`), or `className`.
- **Native React First**: Frontend UI MUST rely on native React primitives — functional components, composition over inheritance, idiomatic hooks (`useState`, `useReducer`, `useEffect` with deterministic cleanup and `AbortController`, `useRef`, `useContext`, and `useMemo`/`useCallback` only for measured bottlenecks), and React Error Boundaries for fault isolation. Unnecessary wrapper abstractions or heavy third-party state libraries MUST be avoided unless strictly justified.
- **Streaming & Cancellation Resilience**: React components consuming SSE streams MUST handle incremental deltas, tool execution steps, reconnect/disconnect states, mid-stream errors, and user-initiated aborts cleanly without memory leaks or stale closures.

### V. Rust (Tauri v2) Desktop Shell Standards

The Tauri v2 shell MUST guarantee memory-safe error propagation, least-privilege OS integration, and clean compiler/linter hygiene.

- **Typed Error Propagation**: All Tauri IPC commands MUST return `Result<T, TypedError>` with serializable error variants; `.unwrap()`, `.expect()`, and `panic!` are forbidden in production paths.
- **Security & Capabilities**: The shell MUST enforce explicit least-privilege Tauri v2 capabilities and permissions. Raw shell execution or unrestricted filesystem access MUST NEVER be exposed directly to the WebView.
- **Clean Tooling Gates**: All Rust code MUST pass `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test`.

### VI. Fixture-First Testing & Vertical-Slice Discipline

Verification MUST remain fast, offline-deterministic in CI, and strictly scoped to the active vertical slice.

- **Deterministic Testing**: Protocol lowering, streaming, tool loops, compaction, error mapping, sidecar endpoints, and React streaming states MUST be verified with deterministic fixture tests (`TestLLM`, `TestAI`, `compileRequest`, mock `fetch`/SSE streams) without requiring live provider keys.
- **Live Cassettes**: Live provider behavior MUST be isolated in recorded cassette tests (`*.recorded.test.ts`), separate from CI unit suites.
- **Vertical Slices**: Features MUST be delivered incrementally in vertical slices; speculative providers, modalities, or abstractions MUST NOT be scaffolded ahead of the active feature spec. Every slice MUST keep typecheck, lint, unit tests, and Rust build green.

## Architectural Boundaries & Security Constraints

- **Process Topology**:
  - `React WebView` -> HTTP + authenticated SSE -> `Bun/TypeScript Sidecar` (`localhost:<dynamic-port>`)
  - `Rust/Tauri v2 Shell` -> Sidecar process supervision, per-session auth token issuance, OS keychain/permissions, least-privilege IPC
- **Package Isolation**: `packages/ai` (`@openagent/ai`) MUST remain zero-UI, zero-DOM, and zero-Tauri, enabling independent testing and reuse across sidecar and CLI contexts.
- **Trust Boundary**: Every HTTP/SSE request to the sidecar MUST carry the Rust-issued per-session token/secret and pass runtime schema validation before invoking tools, filesystem/terminal APIs, MCP clients, or LLM providers.

## Development Workflow & Quality Gates

- **Pre-Merge Gates (Mandatory for Every Slice)**:
  1. TypeScript strict typecheck (`strict: true`, zero `any`, zero Effect type leakage from `@openagent/ai` root).
  2. Lint and ESM/ES6+ conformance checks (no `var`, no `require`, no silent `catch {}`, no nested `.then()` outside `@openagent/ai/effect` internals).
  3. Deterministic fixture-based unit/integration test suite (passing offline without live provider credentials; `*.recorded.test.ts` excluded from default offline CI).
  4. Rust shell verification (`cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`).
- **Incremental Delivery**: Specifications, plans, and task lists MUST decompose work into end-to-end vertical slices and pass a Constitution Check before implementation begins.

## Governance

This Constitution supersedes all other local coding conventions and architectural shortcuts. Any feature specification, implementation plan, task breakdown, or pull request MUST demonstrate compliance with Principles I–VI.

- **Amendment Procedure**: Amendments require a documented rationale, explicit review of affected architectural boundaries and package contracts, and an accompanying update to any impacted Spec Kit templates or plans.
- **Versioning Policy**: Constitution revisions follow semantic versioning (`MAJOR.MINOR.PATCH`): `MAJOR` for backward-incompatible principle removals or redefinitions, `MINOR` for new principles or materially expanded guidance, and `PATCH` for non-semantic clarifications or wording fixes.
- **Compliance Review**: All PRs and design reviews MUST verify process isolation, `@openagent/ai` package purity, credential redaction, typed error handling, least-privilege Tauri capabilities, and green fixture-first test/Rust gates. Any justified exception MUST be recorded explicitly in the feature plan's Complexity Tracking table before implementation.

**Version**: 1.1.0 | **Ratified**: 2026-12-07 | **Last Amended**: 2026-12-08
