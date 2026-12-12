<!--
Sync Impact Report
- Version change: 1.5.0 -> 1.6.0
- Modified principles: VIII. Modular Architecture & Separation of Concerns now requires justification for advanced patterns and allows simple implementations of lifecycle and dependency contracts.
- Added sections: None.
- Removed governance sections: None.
- Follow-up TODOs: Existing Spec 010 work to add automated module-boundary probes remains open.
-->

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

Frontend presentation code MUST remain lightweight, resilient to streaming failures, built on native React primitives, and styled exclusively through Astryx (`@astryxdesign/core`) with Tailwind CSS restricted to layout glue, in alignment with Frontend Principles I–X.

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

### VII. Architecture-Driven Feature Development

Every feature, including backend-only work, MUST assess frontend impact by tracing affected contracts, user-visible state, latency and failures. A finding of no impact MUST identify the boundaries examined. Features with frontend impact MUST document all five RADIO dimensions and satisfy Frontend Principles I–X:

- **Requirements** MUST identify workflows, failure cases and measurable success criteria.
- **Architecture** MUST define module responsibilities and dependency direction. Each piece of mutable state MUST have one authoritative owner. Actions MUST flow to that owner and updates MUST flow back to consumers through typed contracts. Presentation, transport and execution responsibilities MUST respect Core Principles I–V and VIII and Frontend Principle IV.
- **Data Model** MUST identify entities, identifiers, state transitions and persistence needs.
- **Interface Design** MUST specify interaction states and typed commands, events and errors at affected boundaries, including how consumers recover from failure.
- **Optimizations** MUST identify relevant workloads and performance budgets. Teams SHOULD use measurements to select optimizations (avoiding premature complexity) and MAY retain a design that meets its budget without unnecessary caching or memoization.

Every feature MUST evaluate streaming, agent lifecycle management, event-driven architecture (including delivery and ordering), concurrency, cancellation, tool execution, human approvals, session restoration and resource management. Each feature MUST also evaluate performance, security, accessibility, reliability and observability. Applicable requirements MUST state a measurable pass condition, such as a latency bound under a named workload, keyboard completion of a workflow, or a redacted diagnostic event for a failed run.

The project MUST maintain a shared frontend system design coverage matrix in version-controlled architecture documentation. Every feature MUST classify each architecture concern in the matrix and justify its classification:

- **Applicable** requires a measurable acceptance criterion and an automated test.
- **Already Satisfied** requires a reference to the existing guarantee and a check demonstrating that it covers the feature.
- **Not Applicable** requires a scope or boundary fact explaining why the concern cannot arise.
- **Deferred** requires a reason, an accountable owner and a review trigger. Deferral MUST apply only to future scope and MUST NOT waive an existing guarantee or current acceptance criterion.

Architecture decisions MUST record the chosen approach, alternatives considered, trade-offs and reasons for rejecting alternatives. Features MUST reuse or evolve existing foundations where they meet current requirements. Any new pattern or abstraction MUST identify the current requirement and explain why a simpler change to the existing design is insufficient. Speculative abstractions and duplicate infrastructure are prohibited.

### VIII. Modular Architecture & Separation of Concerns

Modules are defined by responsibility, ownership, contracts, and dependency direction — never by file size or file count. Splitting a large file into many smaller files without establishing those boundaries MUST NOT be reported, reviewed, or accepted as an architectural improvement.

- **Explicit Module Responsibility**: Every module (an AI SDK area, a sidecar capability, a desktop feature, or a native shell command group) MUST have one documented responsibility, one accountable owner, an explicit public entry point, and stated non-responsibilities. A module that cannot state what it does not own is not a module boundary.
- **Responsibility-Driven Decomposition**: File decomposition MUST be driven by responsibility and cohesion, not arbitrary line-count limits. A change that only relocates code between files, without introducing or clarifying a boundary, contract, owner, or dependency direction, is a refactor — not modularization — and MUST NOT be justified as satisfying this principle.
- **Explicit Public Interfaces & Information Hiding**: Each module MUST expose an intentional public surface (its declared `index.ts`/export map or equivalent) and MUST keep implementation files private. Consumers MUST NOT deep-import another module's internals; internal contracts MUST be distinguishable from stable public contracts.
- **Layered Responsibility & Dependency Direction**: Transport, orchestration, domain logic, state transitions, and presentation MUST maintain explicit boundaries, and dependencies MUST point only from volatile layers toward stable ones (presentation → transport → domain/service → contracts). Domain and state logic MUST NOT import UI frameworks, DOM APIs, transport clients, or platform bindings. Cross-boundary collaboration MUST use declared contracts, which may be typed function signatures. When a dedicated port is justified, supply its concrete adapter at the composition edge.
- **Simplest Sufficient Implementation**: Use Effect services, formal state machines, dedicated
  dependency-injection ports, or comparable advanced patterns only where a named invariant or
  non-trivial lifecycle demands them. The design record MUST name the invariant or lifecycle and
  explain why a plain function, simple discriminated union, or direct control flow cannot satisfy
  the contract. When a simpler hand-written form meets the contract, use it. Existing package,
  runtime and trust-boundary requirements still apply.
- **Runtime Validation at Trust Boundaries**: Untrusted data MUST be validated with runtime schemas exactly once at the ingress trust boundary (HTTP/SSE, Tauri IPC, persistence, external provider payloads) and converted to canonical typed models. Validation MUST NOT be skipped at ingress or duplicated as defensive re-parsing in every downstream layer. Business logic MUST remain independent of UI frameworks wherever practical.
- **Single Contract Source**: Types and schemas MUST NOT be unnecessarily duplicated; canonical types SHOULD be derived from their schemas. Where a contract is mirrored across a process boundary, the canonical source MUST be identified and drift MUST be covered by a contract or fixture test.
- **Pure State Transitions & Isolated Side Effects**: State transition logic (reducers, state machines, selectors, domain functions) MUST be pure and independently testable without React, DOM, network, timers, or platform APIs. Side effects (I/O, subscriptions, streaming, timers, persistence) MUST be isolated at explicit boundaries with a named owner, cancellation path, and deterministic cleanup. UI components MUST render projections of owned state rather than reimplement business rules.
- **Explicit Lifecycle Transitions**: State with non-trivial transitions (streaming runs, provider authentication, connection lifecycle, approvals) MUST define its states, events, legal transitions, terminal states, and illegal-transition handling. Consumers MUST use the declared lifecycle state. Illegal transitions MUST fail explicitly. The simplest sufficient implementation rule governs whether the lifecycle needs a formal state machine.
- **Colocation & Justified Sharing**: Feature-specific code (contracts, schemas, constants, services, state transitions, stream handling, selectors, and the feature hook) SHOULD be colocated inside its owning feature module. Code MUST be promoted to a shared module only when a second real consumer exists; speculative shared abstractions are prohibited.
- **Dependency Injection & Test Seams**: Modules that perform I/O MUST accept collaborators (clients, stores, clocks, ID generators, randomness) through explicit parameters or ports so they can be exercised with deterministic fakes. Module-level mutable singletons MUST NOT be introduced where they prevent isolation, and state owners MUST NOT be duplicated to create a test seam.
- **High Cohesion, Low Coupling & Cycle Ban**: A module SHOULD depend on the smallest stable surface it actually needs. Dependency cycles between modules or layers are forbidden, and boundary checks MUST fail closed on any edge they cannot classify.

#### Architecture Concept Anchors

The following concepts are the shared vocabulary for this principle. Applicable obligations above are enforced through Constitution Checks, RADIO Architecture evidence, ownership records, and boundary checks (Spec 010 `DEP-ALLOW-*` / `DEP-DENY-*`).

| Concept | Obligation in OpenAgent |
|---|---|
| Separation of Concerns (SoC) | Transport, orchestration, domain/state, presentation, and native shell remain separately owned. |
| Single Responsibility Principle (SRP) | One reason to change per module; a module's non-responsibilities are documented. |
| High Cohesion / Low Coupling | Feature code lives together; cross-module dependencies use small explicit contracts. |
| Modular & Layered Architecture | Declared modules inside the four architectural layers, with permitted dependency direction only. |
| Dependency Inversion (DIP) | Domain code depends on typed contracts. Dedicated ports use adapters supplied at composition edges when justified. |
| Information Hiding | Only the declared public entry point is importable; internals stay private. |
| Contract-First Design | Schemas define canonical types; runtime validation occurs at ingress and contracts are versioned or drift-tested. |
| Pure Functions & Side Effects | State transitions are pure; side effects live at explicit, cancellable boundaries. |
| Colocation | Feature contracts, logic, state, and presentation live in the owning feature module. |
| Lifecycle Transitions | Non-trivial lifecycle states, events, transitions, and terminals are explicit and tested. Formal state machines require justification. |
| Dependency Injection | I/O collaborators are injectable so modules are testable in isolation with deterministic fakes. |

## Frontend Engineering, Design Governance & Verification Principles

The following principles govern all UI, presentation logic, design tokens, desktop interactions, and verification across `apps/desktop` and any feature with frontend impact. They adapt strict design-system governance and runtime engineering discipline to OpenAgent's Tauri v2, React 19, Astryx (`@astryxdesign/core/*`), and authenticated local sidecar architecture.

### I. Design System First

All frontend implementations MUST follow a centralized, documented design system with one authoritative token and theme source (`apps/desktop/src/astryx-themes.ts` and the ejected Neutral fork at `apps/desktop/src/themes/neutral/neutralTheme.ts` via `defineTheme`, paired with canonical OpenAgent layout tokens).

- **Semantic Token Authority**: Colors, typography scales and licensed font stacks, spacing, borders, radii, icons, elevation, color-scheme tokens, and motion timings MUST consume approved semantic tokens. Ad-hoc raw color values, hardcoded pixel overrides, and parallel theme authorities inside feature components are forbidden.
- **Brand & Surface Fidelity**: Canonical OpenAgent branding (`assets/Logo.svg`) MUST be preserved across shell and application surfaces. Background and surface fills MUST read from semantic theme tokens rather than assuming hardcoded white or black backgrounds so future color-scheme or theme extensions remain safe.
- **Iconography & SVG Hygiene**: All UI icons MUST come from the shared icon module (`apps/desktop/src/components/Icons.tsx`) or approved Astryx icon primitives, drawn in `currentColor` with consistent stroke geometry; duplicate inline SVG copies inside feature views are forbidden. Any SVG `<pattern>`, `<clipPath>`, or gradient MUST use a per-instance unique ID (such as React `useId()`) rather than a static global ID so multiple instances never collide.
- **Licensed Typography Discipline**: Only properly licensed or open-source font stacks with verified redistribution rights and fallback metrics may be bundled or referenced. Proprietary fonts MUST NEVER be fetched or redistributed without documented authorization.

### II. Component Reusability

Shared UI primitives (`@astryxdesign/core/*`) and OpenAgent composite components MUST be reused across all views. Duplicate implementations, forked markup, and unnecessary wrapper abstractions MUST be avoided.

- **Single Shared Primitive Per Pattern**: Buttons, inputs, textareas, selectors/comboboxes, popovers/menus, dialogs/sheets, tabs, banners, cards, badges, code blocks, and tooltips MUST use the single designated Astryx or shared OpenAgent component rather than one-off custom implementations.
- **Documented Component Contracts**: Each reusable OpenAgent component MUST maintain documented visual, behavioral, and accessibility contracts covering supported props/variants, state styling (`aria-expanded`, `aria-busy`, `aria-disabled`), keyboard and focus behavior, layout containment, and state ownership.
- **Explicit Swizzle & Wrapper Justification**: `astryx swizzle` or new shared composite components MUST be justified in the feature plan by a concrete current requirement that cannot be met through existing props, `defineTheme` tokens, or layout-only `className`.
- **Controlled Icon-Only Actions**: Icon-only buttons MUST be restricted to clear, universal actions (such as close, copy, collapse/expand, send/stop, navigation toggles) and MUST provide both an accessible name (`aria-label`) and an accessible tooltip.

### III. UI/UX Consistency

Navigation, layouts, menus, dialogs, keyboard interactions, focus management, scrolling, streaming, and interaction states (`default`, `hover`, `focus-visible`, `active`, `selected`, `loading`, `empty`, `error`, `disabled`, and `success`/confirmation) MUST behave consistently across the entire application.

- **State-Driven Open & Busy Affordances**: Triggers that open popovers, menus, or dialogs MUST expose `aria-expanded="true"` while open and derive open styling from semantic attributes rather than hover alone. Loading states MUST expose `aria-busy="true"` or equivalent accessible progress semantics without shifting control geometry.
- **Overlay Placement & Dismissal**: Menus, popovers, and dialogs MUST use shared viewport-aware placement and top-layer/portal containment so scrolling containers never clip them, MUST close cleanly on `Escape` and outside interaction (when non-modal), and MUST return focus to the invoking trigger on close.
- **Disabled & Confirmation Semantics**: Disabled controls (`disabled` or `aria-disabled="true"`) MUST render distinct muted styling with no hover or press activation; focusable `aria-disabled="true"` controls MUST short-circuit activation in their handlers. Copy, save, disconnect, and terminal feedback MUST confirm consistently in place or via bounded accessible status cues.
- **Keyboard & Pointer Parity**: Single-key or global shortcuts MUST skip editable text fields and modified keystrokes unless explicitly scoped as global commands (such as `Esc` to cancel or platform Settings shortcuts). No essential action may depend solely on hover without keyboard and pointer reachability.
- **Container-Aware Responsiveness & Truthful UI**: Layout adaptations inside split panes or collapsible rails SHOULD adapt to available container width (such as `@container` queries) rather than window width alone where sidebars narrow the content region. Shipped views MUST NOT render dead controls, placeholder mock data, or unimplemented workflow affordances; unshipped capabilities MUST remain explicitly absent or gated behind explicit feature flags.

### IV. Frontend Architectural Integrity

Application shell, feature modules, shared components, state management, API clients, runtime events, and persistence MUST have explicit ownership and unidirectional dependency boundaries. Frontend changes MUST preserve all existing backend, gateway (`Bifrost`), orchestrator (`LangGraph`), Agent Harness, MCP, and sandbox contracts.

- **Single State Ownership & Unidirectional Flow**: Each mutable state slice (draft text, active conversation transcript, streaming run lifecycle, provider connection form, active settings tab, sidebar collapse state) MUST have exactly one authoritative owner. UI components dispatch explicit intent to the owner and render typed projections back.
- **Boundary Isolation**: `apps/desktop` MUST strictly remain a presentation layer with zero `@openagent/ai` imports, zero raw secret persistence or logging, zero duplicated sidecar execution logic, and zero direct WebView access to unrestricted shell or filesystem operations.
- **Contract Preservation**: All HTTP/SSE transport (`apps/desktop/src/transport/sidecar-client.ts`) and Tauri IPC (`apps/desktop/src/transport/tauri-ipc.ts`) boundaries MUST validate untrusted payloads with explicit discriminated schemas and preserve existing authenticated loopback, tool permission, cancellation, and OS `SecretStore` vault contracts.

### V. Accessibility by Default

All applicable interfaces MUST support keyboard navigation, accessible names, visible focus indicators, appropriate contrast, screen readers, focus restoration, and reduced-motion preferences, targeting **WCAG 2.2 AA**.

- **Accessibility Precedence**: Whenever decorative visual fidelity conflicts with WCAG 2.2 AA accessibility or security, accessibility and security MUST win; any resulting visual adjustment MUST be documented in a Visual Deviation Register.
- **Contrast & Non-Color Cues**: Normal text MUST achieve at least `4.5:1` contrast, and large text, meaningful UI icons, interactive control boundaries, and focus rings MUST achieve at least `3:1` contrast against adjacent surfaces. Status states (`running`, `completed`, `pending`, `cancelled`, `interrupted`, `error`, `warning`) MUST pair color with distinct icons and readable text.
- **Focus & Keyboard Operability**: Every user workflow MUST be completable by keyboard alone. Keyboard focus MUST render a visible `focus-visible` indicator that does not clip or bleed across adjacent controls. Dialogs and modal flows MUST trap focus cleanly and restore focus to the trigger upon close or view transition.
- **Screen Readers, Motion & Scaling**: Decorative SVGs MUST be marked `aria-hidden="true"`. Live-region announcements MUST summarize status transitions cleanly without flooding screen readers on every streaming delta. Interfaces MUST support `prefers-reduced-motion: reduce` (replacing spatial motion with subtle fades or instant state changes and pausing background animations) and `200%` text scaling without clipping, overlap, or hidden controls.

### VI. Performance and Rendering Stability

Frontend implementations MUST prevent avoidable layout shifts, unnecessary rerenders, duplicate requests, uncontrolled subscriptions, and scroll instability. Streaming interfaces MUST remain responsive under load.

- **Layout & Scroll Stability**: Views MUST reserve space for streaming, loading, and state transitions (such as swapping Send and Stop within an identical slot) to achieve zero avoidable layout shift. Navigation, sidebar toggling, and reload MUST NOT unexpectedly jump scroll position, remount active sessions, or re-trigger execution requests.
- **Bounded Streaming & Resource Hygiene**: High-frequency SSE text deltas, tool logs, and agent events MUST be batched/projected cleanly without dropping control or terminal events, with bounded retention for long code blocks, diffs, and outputs inside dedicated scrollable regions. All `AbortController` handles, event listeners, timers, and subscriptions MUST have deterministic owners and cleanup on unmount or cancellation.
- **Composite-Only Motion & Budgeted Assets**: Animations MUST animate only composite-friendly properties (`transform`, `opacity`) and pause off-screen or background loops. Long lists or documents exceeding measured budgets MUST adopt virtualization or progressive rendering while preserving keyboard identity. Heavy unbudgeted binary assets MUST NOT degrade cold startup or bundle footprints.
- **Measured Optimization**: Performance budgets and latency targets MUST be verified against deterministic workloads (such as streaming delta + typing benchmarks) on the target desktop runtime before shipping regressions.

### VII. Specification-Driven Development

Every significant frontend change MUST have traceable requirements (`FR-*`, `NFR-*`), RADIO implementation plans, measurable acceptance criteria (`SC-*`), shared architecture coverage classifications (`docs/architecture-coverage.md`), and verification evidence before implementation begins and before closure.

- **Traceability Chain**: Every applicable requirement and matrix concept ID (`FE01`–`FE17`, `AI01`–`AI16`) MUST trace continuously from `spec.md` -> `plan.md` (RADIO + contracts + visual tolerances/deviations) -> `tasks.md` (implementation, automated tests, runtime verification, and doc updates) -> delivered code and verification artifacts.
- **Zero Optional-Test Loopholes**: Spec Kit workflows and tasks MUST treat automated tests, accessibility checks, and runtime verification for applicable constitutional guarantees as mandatory deliverables, overriding generic optional-test template phrasing.

### VIII. Actual Runtime Verification

Preview HTML files, static mockups, standalone screenshots, successful compilation, and browser-only verification MUST NOT be treated as sufficient evidence of Desktop application completion.

- **Mandatory Desktop Runtime Verification**: UI changes MUST be verified in the actual supported Desktop application runtime (the Tauri v2 WebView2 desktop shell communicating with the authenticated Bun sidecar via the supported development or production entry point, as applicable), exercising real IPC, sidecar startup/readiness, authenticated HTTP/SSE streaming, cancellation, provider/settings flows, and visual rendering across target viewport sizes.
- **Browser Preview Boundary**: Browser-only Vite execution (`isPreview === true`, where `__TAURI_INTERNALS__` is absent) MAY be used for rapid UI iteration and unit-test isolation, but MUST NEVER be reported as Desktop completion or substituted for Tauri IPC/WebView2 verification.
- **Honest Blockers**: If native desktop runtime verification or profiling is blocked by environmental limitations (such as missing display session, missing WebDriver/UIA harness, or OS profiling privileges), the limitation MUST be recorded explicitly as an open gate rather than waived or disguised as passing.

### IX. Evidence-Based Completion

A feature or slice MUST NOT be marked complete until all applicable acceptance gates pass on the delivered revision.

- **Recorded Revision-Scoped Proof**: Every claimed pass across typecheck, lint, unit/integration suites, Rust checks, build verification, visual comparisons, accessibility checks, and actual Desktop runtime runs MUST cite the exact tested revision, command or inspection method, exact scope, and observed result.
- **Explicit Gaps & Non-Extrapolation**: Unverified requirements, failing or skipped checks, mocked/filtered test scopes, visual or accessibility exceptions, and environmental blockers MUST be explicitly documented as open items. Partial checks, unchecked tasks, or prior-revision passes MUST NEVER be extrapolated to claim full completion.

### X. Documented Design Decisions

Approved visual, interaction, and architectural decisions MUST be maintained in canonical, version-controlled project documentation, and coding agents MUST read applicable instructions before modifying frontend code.

- **Mandatory Pre-Edit Reading**: Before modifying any frontend file, coding agents MUST read the repository [AGENTS.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/AGENTS.md), [apps/desktop/AGENTS.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/apps/desktop/AGENTS.md), the active feature's `spec.md`, `plan.md`, and `contracts/`, and inspect Astryx component documentation via `@astryxdesign/cli`. Agents MUST re-read target files immediately prior to editing.
- **Canonical Decision Records**: Visual references, token authorities, component contracts, Visual Deviation Registers, and 33-concept matrix updates MUST live in canonical project documentation (`docs/frontend-architecture.md`, `docs/architecture-coverage.md`, `docs/brand-design-reference.md`, `apps/desktop/src/themes/neutral/neutralTheme.ts`, and feature `plan.md` / `visual-review.md` artifacts) rather than ephemeral chat transcripts or unreviewed scratch files.

## Architectural Boundaries & Security Constraints

- **Process Topology**:
  - `React WebView` -> HTTP + authenticated SSE -> `Bun/TypeScript Sidecar` (`localhost:<dynamic-port>`)
  - `Rust/Tauri v2 Shell` -> Sidecar process supervision, per-session auth token issuance, OS keychain/permissions, least-privilege IPC
- **Package Isolation**: `packages/ai` (`@openagent/ai`) MUST remain zero-UI, zero-DOM, and zero-Tauri, enabling independent testing and reuse across sidecar and CLI contexts. `apps/desktop` MUST remain zero-`@openagent/ai` and zero-raw-secret persistence.
- **Trust Boundary**: Every HTTP/SSE request to the sidecar MUST carry the Rust-issued per-session token/secret and pass runtime schema validation before invoking tools, filesystem/terminal APIs, MCP clients, or LLM providers.

## Development Workflow & Quality Gates

- **Pre-Merge Gates (Mandatory for Every Slice)**:
  1. TypeScript strict typecheck (`strict: true`, zero `any`, zero Effect type leakage from `@openagent/ai` root) and declaration build (`bun run typecheck && bun run build:types`).
  2. Constitution AST lint and ESM/ES6+/Astryx conformance checks (`bun run lint`: no `var`, no `require`, no silent `catch {}`, no nested `.then()` outside `@openagent/ai/effect` internals, zero `@opencode/ai`, zero `@openagent/ai` in `apps/desktop`, exclusive `@astryxdesign/core/*` imports).
  3. Deterministic fixture-based unit/integration test suites across `packages/ai`, `apps/sidecar`, and `apps/desktop` (passing offline without live provider credentials; `*.recorded.test.ts` excluded from default offline CI).
  4. Desktop bundle & design-system validation (`bun run --cwd apps/desktop build` and `bunx @astryxdesign/cli doctor --built apps/desktop/dist` when desktop UI changes).
  5. Rust shell verification (`cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`).
  6. Actual Desktop Runtime, Accessibility & Visual Verification (for features with frontend impact: verified in the supported Tauri v2 WebView2 desktop runtime connected to the authenticated sidecar, covering keyboard-only navigation, WCAG 2.2 AA contrast/scaling/reduced-motion checks, zero console/page errors, and approved visual tolerances/deviations).
- **Incremental Delivery**: Specifications, plans, and task lists MUST decompose work into end-to-end vertical slices and pass a Constitution Check before implementation begins.

### Workspace Skills for Implementation

Coding agents MUST use only repository-local skills in `.agents/skills/` as skill guidance for
OpenAgent implementation and coding style. Before editing code, agents MUST read the `SKILL.md`
files that match the touched layers and behaviors, along with the applicable `AGENTS.md` files and
existing code. This Constitution and approved contracts govern which skill examples can be applied.
Required repository tools, including the Astryx CLI and the repository's browsing workflow, still
apply.

| Scope | Workspace skills and required patterns |
| --- | --- |
| AI SDK (`packages/ai`) | Use `effect` for Effect Schema, services, typed errors, streams, and the plain Promise/AsyncIterable boundary. |
| Bun sidecar (`apps/sidecar`) | Use `api-design-principles` for HTTP/SSE contracts and `error-handling-patterns` for typed failures. Apply `auth-implementation-patterns` to authentication and `openapi-spec-generation` when maintaining an OpenAPI contract. Follow the sidecar's strict ESM TypeScript conventions and authenticated loopback boundary. |
| React desktop (`apps/desktop/src`) | Use `vercel-composition-patterns` for React composition, `design-system-patterns` for Astryx components and theme tokens, and `accessibility-compliance` for interactions. Apply `frontend-design` to new or redesigned surfaces and `responsive-design` to layout changes. Keep Tailwind within Core Principle IV. |
| Rust shell (`apps/desktop/src-tauri`) | Use `rust-async-patterns` for Tokio tasks, cancellation, and shutdown. Preserve typed Tauri IPC errors and least-privilege capabilities. |
| Cross-layer work and verification | Use `migration` for compatibility-sensitive transitions, `mcp-builder` when building an MCP server, and `verify-openagent` for implementation verification. Apply `wcag-audit-patterns` and `screen-reader-testing` when those checks are in scope. Use the local Spec Kit skills for feature workflow gates. |

The plan's Constitution Check MUST identify the applied skills for each affected layer and the
conventions reviewers can verify in code and tests. For maintenance work without a feature plan,
record the same information in the change review. If no local skill covers a topic, record the
gap and follow the closest established repository pattern. Any external skill proposed to fill
that gap MUST be reviewed and added to `.agents/skills/` before it guides implementation.

### Feature Compliance Gates

Each gate MUST pass before work advances. Changes to scope or contracts MUST reopen affected gates. Feature records MAY link to shared evidence.

1. **Specification.** The spec MUST record the frontend impact assessment, classify each concern in the matrix, define measurable criteria for applicable guarantees (including accessibility and runtime verification where frontend-impacting), and document scope exclusions.
2. **Planning.** The plan MUST complete RADIO for features with frontend impact, document architecture decisions and design-system/component contracts (plus Visual Deviation Register entries where applicable), and identify the owners, contracts, runtime verification plan, and tests for each guarantee.
3. **Task generation.** The task list MUST map each applicable criterion to implementation, automated verification, runtime verification (when applicable), and documentation work within its vertical slice.
4. **Implementation.** Each slice MUST implement its approved contracts, design-system tokens, and tests, update affected architecture documentation and matrix entries, and resolve design deviations through the affected gates.
5. **Verification.** The reviewer MUST verify functional acceptance criteria, confirm passing automated tests, pre-merge checks, accessibility checks, and actual Desktop runtime verification on the delivered revision, and link revision-scoped evidence in the matrix before marking any feature complete.

## Governance

This Constitution supersedes all other local coding conventions and architectural shortcuts. Any feature specification, implementation plan, task breakdown, or pull request MUST demonstrate compliance with Core Principles I–VIII and Frontend Principles I–X.

- **Amendment Procedure**: Amendments require a documented rationale, explicit review of affected architectural boundaries and package contracts, and an accompanying update to any impacted Spec Kit templates, agent instructions, or plans.
- **Versioning Policy**: Constitution revisions follow semantic versioning (`MAJOR.MINOR.PATCH`): `MAJOR` for backward-incompatible principle removals or redefinitions, `MINOR` for new principles or materially expanded guidance, and `PATCH` for non-semantic clarifications or wording fixes.
- **Compliance Review**: All PRs and design reviews MUST verify process isolation, `@openagent/ai` package purity, credential redaction, typed error handling, least-privilege Tauri capabilities, design-system/Astryx and WCAG 2.2 AA compliance, actual Desktop runtime verification, green fixture-first test/Rust gates, and module-boundary compliance under Core Principle VIII. Any justified exception MUST be recorded explicitly in the feature plan's Complexity Tracking table (and Visual Deviation Register for visual/accessibility variances) before implementation.

**Version**: 1.6.0 | **Ratified**: 2026-12-07 | **Last Amended**: 2026-12-12
