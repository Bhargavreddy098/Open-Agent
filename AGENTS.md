# AGENTS.md

Repository-wide guidance for AI coding agents working on OpenAgent. Note: `.specify/memory/constitution.md`, `.specify/templates/overrides/`, and `.agents/skills/verify-openagent/SKILL.md` are absent on disk (historical references); active governance lives in this file, [apps/desktop/AGENTS.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/apps/desktop/AGENTS.md), [docs/frontend-architecture.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/docs/frontend-architecture.md), `docs/architecture/{layers,ownership,contracts}.json`, [docs/architecture-coverage.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/docs/architecture-coverage.md), [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/docs/OpenAgent-GPUI-Kit-Migration-Plan.md), `.agents/skills/skills-manifest.json`, and `package.json` verification scripts.

## Architectural Boundaries

- **`packages/ai` (`@openagent/ai`)**: Strictly UI-agnostic, schema-first AI SDK (Effect internals cleanly isolated from Promise root). Zero React, DOM, Tauri, or GPUI bindings.
- **`apps/sidecar` (`@openagent/sidecar`)**: Dedicated Bun local HTTP/SSE runtime owning `@openagent/ai` execution, provider lifecycle, OAuth/Device flows, plugins, and model discovery bound to `127.0.0.1:0`. Unchanged by the desktop GPUI Kit migration.
- **`apps/desktop` Legacy Frontend (Default through Phase 8, retired in Phase 9)**:
  - `apps/desktop/src`: React + Astryx (`@astryxdesign/core/*`) presentation layer with zero `@openagent/ai` imports and zero raw secret storage/exposure.
  - `apps/desktop/src-tauri`: Least-privilege Rust / Tauri v2 desktop shell owning child supervision, OS-native keychain persistence (`SecretStore` + loopback vault bridge), and safe HTTPS browser launching (`open_external_url`). Zero `.unwrap()`, `.expect()`, or `panic!` in production paths.
  - All existing legacy protections (`scripts/lint.ts`, `scripts/architecture/check.ts`, Astryx `@astryxdesign/core/*` controls, `cargo` checks) MUST remain active until Phase 9 cutover.
- **`apps/desktop/native` Native Desktop Target (GPUI Kit Migration Phase 2+)**:
  - Rust + GPUI Kit native desktop crate (`apps/desktop/native/Cargo.toml` + `apps/desktop/native/src/`).
  - Must depend on `gpui-kit` alone for UI (never standalone `gpui-component`, `gpui`, `gpui-base`, `tauri`, `wry`, `tao`, `webview2-com`, or competing UI crates).
  - Zero web frontend files (`.ts`, `.tsx`, `.js`, `.jsx`, `.mjs`, `.cjs`, `.html`, `.css`, `package.json`) may live under `apps/desktop/native/`.
  - Zero `@openagent/ai` or `apps/sidecar` imports, zero provider HTTP/container/sandbox logic (`reqwest`, `hyper`, `bollard`), zero `.unwrap()`/`.expect()`/`panic!` in production paths, and strict preservation of `dev.openagent.desktop` keychain + `https:`-only `ExternalUrlOpener` boundaries.

## Mandatory Human-Style Coding Standard (All Features — Frontend & Backend)

Every agent implementing or modifying any feature in `apps/desktop`, `apps/sidecar`, or `packages/ai` MUST write clean, direct, senior-human TypeScript/React code. **Zero AI over-engineering, zero unnecessary abstractions, and zero cryptic type gymnastics.**

### 1. Keep Code Limited, Flat, and Cohesive (Anti-Over-Engineering)
- **Write only what the feature needs**: Keep functions short, direct, and easy to scan in one read. Do not invent speculative helper layers, wrapper-on-wrapper indirection, or factory chains for straightforward logic.
- **Cohesive files over micro-file fragmentation**: Do not split small types, helpers, or schemas into dozens of 10–50 line files. Keep each feature cohesive (e.g., `chatTypes.ts`, `chatHelpers.ts`, `session.ts`, `components/`, `index.ts`; `providerHelpers.ts`, hooks, `components/`, `index.ts`).
- **Readable names**: Use clear, descriptive variable and parameter names (`connection`, `provider`, `error`, `response`, `item`) — never cryptic 1-letter identifiers (`v`, `r`, `c`, `p`, `m`, `x`) or terse `check()` / `object()` micro-helpers.
- **No type gymnastics**: Never write `Parameters<Parameters<...>>`, `React.FC`, `: React.JSX.Element`, `: JSX.Element`, `: ReactElement`, or unnecessary `<...>` angle-bracket generics when TypeScript already infers the type. Keep `//` comments strictly for non-obvious *why*, never narrating obvious lines.

### 2. React Components, Hooks & UI Patterns (`apps/desktop`)
- **Component declarations**: Write components as `export const ComponentName = ({ propA, propB }: ComponentNameProps) => { ... }`. Let TypeScript infer the JSX return type (never annotate `: React.JSX.Element` / `: JSX.Element` or use `React.FC`).
- **`useState` (Strict)**:
  - Use plain, matching `useState` pairs: `const [loading, setLoading] = useState(false)`, `const [searchQuery, setSearchQuery] = useState("")`, `const [count, setCount] = useState(0)`.
  - **Omit `<...>` generics** whenever TypeScript infers the type from the initial value (`useState(false)`, `useState("")`, `useState(0)`, `useState(INITIAL_STATE)`). Only include `<Type>` when the initial value is `undefined` or an empty collection (`useState<string | undefined>(undefined)` or `useState<Provider[]>([])`).
- **`useEffect` (Strict)**:
  - Use `useEffect` **only** for real external synchronization: window/DOM listeners, polling/timers, stream subscriptions, focus restoration, and abort cleanup on unmount.
  - Always return a cleanup function for listeners, timers, and `AbortController` handles (`() => window.removeEventListener(...)`, `() => clearTimeout(timer)`).
  - **Never** add a `useEffect` to compute derived values or reset local UI flags when an inline `const` calculation or an event handler can do it directly.
- **`useMemo` & `useCallback` (Strict)**:
  - Use `useMemo` **only** for measurably expensive work (heavy filtering/sorting/grouping over large datasets) or to keep an object reference stable when passed to a `useEffect` dependency array. Never wrap simple expressions, object literals, or trivial array operations in `useMemo`.
  - Use `useCallback` **only** when a function is listed in a `useEffect` dependency array or passed to a memoized child (`React.memo`). Never wrap simple click/input handlers (`handleClick`, `handleChange`, `handleSubmit`) in `useCallback`, and never write `useCallback<SomeType>(...)`.
- **Lists (`.map`) & CSS / Styling**:
  - Render lists directly with `.map((item) => <Row key={item.id} ... />)` using stable, unique `key` props (never array index for reorderable lists).
  - Style with Astryx component props, semantic tokens (`tokens.css`, `astryx-themes.ts`), and concise Tailwind layout classes (`flex`, `grid`, `gap-*`, `min-w-0`). Avoid inline `style={{...}}` hacks, raw CSS sprawl, or over-engineered class-builder helpers.
- **Toast & Status Feedback**:
  - Surface async confirmations and actionable errors clearly using Astryx `Toast` (`@astryxdesign/core/Toast`), `Banner` (`@astryxdesign/core/Banner`), or explicit inline error state — never fail silently or swallow errors.

### 3. Control Flow, Async/Await & Error Handling (Frontend & Backend)
- **`if / else` and Early Returns**:
  - Use early-return `if` guards to keep nesting shallow (`if (!target) return`).
  - Use readable `if / else` statements (or small named helper functions) for multi-branch logic. **Never** write nested ternary expressions (`a ? b ? c : d : e`). Single flat ternaries (`isOpen ? "Close" : "Open"`) are allowed only for simple two-way values.
- **`switch` Statements**:
  - Use a clean `switch (value)` statement when branching on 3+ discrete modes, statuses, event kinds, or routes (`case "running": ...; default: ...`), instead of sprawling `if / else if` chains or over-engineered dynamic lookup factories.
- **`async / await` & `try / catch / finally`**:
  - Always use `async / await` for asynchronous code (never `.then().catch()` chains outside `@openagent/ai/effect` internals).
  - Wrap every network, HTTP/SSE, Tauri IPC, filesystem, storage, and JSON parse boundary in explicit `try / catch` (plus `finally` to reset `loading` / `busy` / locks / timers or close handles).
  - Catch errors as `unknown`, extract safe messages (`error instanceof Error ? error.message : "Fallback message"`), and handle them explicitly:
    - **Frontend**: update user-visible error state or Astryx `Toast` / `Banner`, and clear loading state in `finally`.
    - **Backend (`apps/sidecar`)**: keep route handlers flat (`parse/validate -> service/store -> try/catch`) and map failures explicitly with `sendJson` / `sendError` / `readJsonObject` from `apps/sidecar/src/http.ts`. Empty `catch {}` blocks are forbidden.
- **Collections (`.map`, `.filter`, `.find`)**:
  - Prefer direct, readable `.map()`, `.filter()`, `.find()`, `.some()`, `.every()`, `Map`, and `Set` operations with descriptive parameter names (`(provider) => ...`, `(connection) => ...`).

### 4. Preserve Constitutional & Architecture Gates
- Keep all existing boundaries (`scripts/lint.ts`, `scripts/skills/check.ts`, `scripts/architecture/check.ts`, legacy Astryx `@astryxdesign/core/*` controls until Phase 9, `apps/desktop/native` GPUI Kit isolation, and zero raw secret retention).

## Modular Architecture (Constitution Core VIII)

- **Responsibility over file count**: Modules are defined by responsibility, ownership, public interface, and dependency direction — not by file size or arbitrary line-count limits. Splitting a large file into many smaller files without establishing those boundaries MUST NOT be presented or accepted as an architectural improvement.
- **Explicit public surface**: Every module exposes an intentional entry point (`index.ts`/export map); consumers never deep-import internals. Feature-specific code (contracts, schemas, constants, services, reducers/state machines, streaming/effects, selectors, feature hook) stays colocated in its owning feature module.
- **Dependency direction**: Presentation → transport → domain/service → contracts. Domain and state logic never import React, DOM, transport clients, or platform bindings; adapters are supplied at the composition edge (DIP).
- **Trust-boundary validation**: Validate untrusted payloads once at ingress (HTTP/SSE, Tauri IPC, persistence) with runtime schemas and convert them to canonical typed models; do not skip or duplicate validation downstream. Derive types from schemas instead of duplicating them.
- **Pure state + isolated effects**: Reducers, state machines, selectors, and domain functions are pure and independently testable. Non-trivial lifecycles (streaming runs, provider auth, connections) declare states, events, legal transitions, and terminal states. I/O collaborators are injected so tests can use deterministic fakes.
- **No cycles, no speculative sharing**: Module/layer dependency cycles are forbidden. Shared code is promoted only for a second real consumer; speculative abstractions are prohibited (Core VII).

## Mandatory GPUI Kit & Rust Normative Guide Reading (`apps/desktop/native`)

Before designing, creating, or modifying any code in `apps/desktop/native/` (Phase 2+), every agent MUST read the versioned normative guides **in full** from disk (never from memory or unrelated examples) and follow only GPUI Kit + repo Rust patterns:

1. **Design Guides (read in full before any visible UI, layout, spacing, hierarchy, color, interaction, overlay, or copy work)**:
   - [gpui-kit-design-guides SKILL.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/.agents/skills/gpui-kit-design-guides/SKILL.md)
   - [design-guides.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/.agents/skills/gpui-kit-design-guides/references/design-guides.md)
2. **Coding Guides, Conventions & Recipe (read in full before any crate layering, state ownership, `Entity<T>`/`RenderOnce`, `ElementId`, event/focus, async, public API, naming, or testing decision)**:
   - [gpui-kit SKILL.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/.agents/skills/gpui-kit/SKILL.md)
   - [coding-guides.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/.agents/skills/gpui-kit/references/coding-guides.md)
   - [conventions.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/.agents/skills/gpui-kit/references/conventions.md)
   - [recipes.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/.agents/skills/gpui-kit/references/recipes.md)
   - [usage.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/.agents/skills/gpui-kit/references/usage.md) and relevant topic files under `.agents/skills/gpui-kit/references/gpui/` (`action.md`, `async.md`, `context.md`, `element.md`, `entity.md`, `event.md`, `focus-handle.md`, `global.md`, `layout-style.md`, `element-id.md`, `test.md`).
3. **Applicable Rust Domain Skills (`.agents/skills/rust-*/SKILL.md`)**:
   - Always read: `rust-module-layout`, `rust-style-clippy`, `rust-testing`, `rust-code-review`.
   - For build/dependencies/toolchain: `rust-cargo-build`, `rust-dependencies`, `rust-stable`, `rust-workspace`.
   - For runtime/transport/API/perf/docs: `rust-concurrency`, `rust-http-client`, `rust-api-design`, `rust-performance`, `rust-documentation`, `rust-stdlib`, `rust-observability`, `rust-unsafe-ffi`.
4. **Single UI Authority & Verification**:
   - Use `gpui_kit::*` and `gpui_kit::{component, base, assets, platform}` exclusively; never invent methods by analogy or import standalone `gpui-component` / `gpui` / `gpui-base`.
   - Verify every native change with `bun run check:skills`, `bun run check:arch`, `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`, design/coding checklists, and real Windows window + UIA verification (never unit tests alone).

## Mandatory Astryx UI Workflow (`apps/desktop/src` Legacy Path Only — Preserved Until Phase 9)

When working anywhere in `apps/desktop`, follow [apps/desktop/AGENTS.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/apps/desktop/AGENTS.md), Constitution Frontend Principles I–X, and these mandatory UI rules:

1. **Read Before Editing**: Before creating or modifying any component in `apps/desktop/src/`, read [AGENTS.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/AGENTS.md), [apps/desktop/AGENTS.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/apps/desktop/AGENTS.md), the active feature `spec.md`, `plan.md`, and `contracts/`, re-read target files before editing, and inspect available components and prop docs via `bunx @astryxdesign/cli component --list` and `bunx @astryxdesign/cli component <Name>` (or `bunx @astryxdesign/cli search "<query>"`).
2. **Design System First & Single Token Authority**: Compose UI strictly from dedicated `@astryxdesign/core/<ComponentName>` imports, wrap the app root in Astryx `<Theme>` with `@astryxdesign/core/reset.css` and `@astryxdesign/core/astryx.css` loaded in `apps/desktop/src/main.tsx`, and keep all theme/semantic tokens in `apps/desktop/src/astryx-themes.ts` and the ejected Neutral fork at `apps/desktop/src/themes/neutral/neutralTheme.ts` (`defineTheme`). Take UI icons from `apps/desktop/src/components/Icons.tsx` (drawn in `currentColor`) or approved Astryx primitives, and give any SVG `<pattern>`/`<clipPath>`/gradient a per-instance unique ID (`useId()`).
3. **Component Reusability & Consistent States**: Never hand-roll raw HTML UI controls (`<button>`, `<input>`, `<textarea>`, `<select>`, `<dialog>`, custom modals, badges, alerts, tabs, cards, dropdowns) when an Astryx component exists, and never introduce competing UI component libraries. Document visual, behavioral, and accessibility contracts for reusable components, drive open/busy/disabled states via `aria-expanded`, `aria-busy`, and `disabled`/`aria-disabled`, restore focus on dialog/menu close, and never ship dead controls or placeholder mock workflows.
4. **Tailwind, Accessibility & Rendering Stability**: Restrict Tailwind CSS utility classes strictly to layout glue, spacing, and light `className` overrides on Astryx components; use `astryx swizzle` only when props, `defineTheme` tokens, or `className` cannot solve a requirement. Target WCAG 2.2 AA (`>= 4.5:1` text, `>= 3:1` UI boundaries and `focus-visible`, keyboard-only operation, `200%` text scaling, `prefers-reduced-motion: reduce`), composite-only animations (`transform`, `opacity`), bounded technical scroll regions, and zero avoidable layout shift.
5. **Architectural Boundaries & Actual Runtime Verification**: Keep zero `@openagent/ai` imports and zero raw secret handling in `apps/desktop`. Browser preview (`vite dev` with `isPreview === true`) and standalone HTML mockups are **not** sufficient for Desktop completion: verify UI changes in the actual Tauri v2 WebView2 runtime connected to the authenticated sidecar (see `.agents/skills/verify-openagent/SKILL.md` §7.4), and record any environmental blocker explicitly as open.

## Spec Kit architecture gates

All Spec Kit commands and verification skills MUST apply Core Principles VII–VIII and Frontend Principles I–X using the
[architecture catalog](docs/frontend-architecture.md) and [shared matrix](docs/architecture-coverage.md),
resolving project template overrides from `.specify/templates/overrides/` (Priority 1 in `resolve-template.ps1`).
These project requirements apply to standalone commands as well as the full workflow.

- Specify and plan MUST complete the architecture, RADIO, design-system/component contract, Visual Deviation Register (where applicable), and runtime verification sections in their resolved templates.
- Tasks MUST map every applicable criterion to implementation, automated testing, actual runtime verification (where applicable), and documentation.
  Generic command examples describing tests as optional do not apply to constitutional guarantees.
- Analyze MUST compare the feature's catalog IDs, classifications, criteria, decisions, contracts,
  tasks and tests. Report missing impact assessments, missing IDs, unmapped criteria, conflicting
  contracts or state owners, unsupported reuse, unjustified deferrals, missing runtime verification plans, and missing tests as CRITICAL.
  Keep analysis read-only. Resolve findings and repeat analysis before implementation.
- Implement MUST follow the reviewed decisions, update the matrix and canonical architecture/design docs in each
  slice, and reopen affected gates on scope or contract changes.
- Verify MUST check functional acceptance, constitutional pre-merge results, accessibility/visual conformance, actual Desktop runtime verification, and matrix evidence
  against the delivered revision (Frontend Principle IX: Evidence-Based Completion). Record failing, skipped or unavailable required checks as open.
  A standalone verification recipe can verify its stated scope. Feature completion requires all
  five gates, including when using standalone implement or verification commands.
