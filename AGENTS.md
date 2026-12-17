# AGENTS.md

Repository-wide guidance for AI coding agents working on OpenAgent. Note: `.specify/memory/constitution.md`, `.specify/templates/overrides/`, and `.agents/skills/verify-openagent/SKILL.md` are absent on disk (historical references); active governance lives in this file, [apps/desktop/AGENTS.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/apps/desktop/AGENTS.md), [docs/frontend-architecture.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/docs/frontend-architecture.md), `docs/architecture/{layers,ownership,contracts}.json`, [docs/architecture/folder-structure.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/docs/architecture/folder-structure.md), [docs/architecture-coverage.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/docs/architecture-coverage.md), [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](file:///c:/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/docs/OpenAgent-GPUI-Kit-Migration-Plan.md), `.agents/skills/skills-manifest.json`, and `package.json` verification scripts.

## Architectural Boundaries

- **`packages/ai` (`@openagent/ai`)**: Strictly UI-agnostic, schema-first AI SDK (Effect internals cleanly isolated from Promise root). Zero React, DOM, Tauri, or GPUI bindings.
- **`apps/sidecar` (`@openagent/sidecar`)**: Dedicated Bun local HTTP/SSE runtime owning `@openagent/ai` execution, provider lifecycle, OAuth/Device flows, plugins, and model discovery bound to `127.0.0.1:0`. Unchanged by the desktop GPUI Kit migration.
- **`apps/desktop/native` (Desktop — sole desktop since Phase 9)**:
  - Rust + GPUI Kit native desktop crate (`apps/desktop/native/Cargo.toml` + `apps/desktop/native/src/`). This is the only desktop application in the repository.
  - Must depend on `gpui-kit` alone for UI (never standalone `gpui-component`, `gpui`, `gpui-base`, `tauri`, `wry`, `tao`, `webview2-com`, or competing UI crates).
  - Zero web frontend files (`.ts`, `.tsx`, `.js`, `.jsx`, `.mjs`, `.cjs`, `.html`, `.css`, `package.json`) may live under `apps/desktop/native/`.
  - Zero `@openagent/ai` or `apps/sidecar` imports, zero provider HTTP/container/sandbox logic (`reqwest`, `hyper`, `bollard`), zero `.unwrap()`/`.expect()`/`panic!` in production paths, and strict preservation of `dev.openagent.desktop` keychain + `https:`-only `ExternalUrlOpener` boundaries.
  - Retained assets live inside the crate: `apps/desktop/native/assets/` (app icon, brand mark, provider logos) and are embedded via `include_bytes!` in `src/platform/assets.rs` / `build.rs`.
- **GPUI Kit component policy**: Every native user-facing surface composes official GPUI Kit components from `gpui_kit::component`; raw layout elements are structural only, no parallel custom widget library or imitation controls. Authoritative inventory and exceptions: `docs/gpui-migration/component-matrix.md`, enforced by `ARCH-NATIVE-COMPONENT-POLICY` (`scripts/architecture/rules.ts`).
- **Historical records (do not implement against)**: `specs/`, `apps/desktop/specs/`, and `docs/gpui-migration/phase-*-report.md` describe earlier or retired desktop generations. The React/Vite/Astryx/Tauri stack was deleted in Phase 9.

## Mandatory Human-Style Coding Standard

Every agent implementing or modifying any feature in `apps/desktop/native`, `apps/sidecar`, or `packages/ai` MUST write clean, direct, senior-human code. **Zero AI over-engineering, zero unnecessary abstractions, and zero cryptic type gymnastics.**

### 1. Keep Code Limited, Flat, and Cohesive (Anti-Over-Engineering)
- **Write only what the feature needs**: Keep functions short, direct, and easy to scan in one read. Do not invent speculative helper layers, wrapper-on-wrapper indirection, or factory chains for straightforward logic.
- **Cohesive files over micro-file fragmentation**: Do not split small types, helpers, or schemas into dozens of 10–50 line files. Keep each feature cohesive (`features/chat/{mod.rs, chat_view.rs, session.rs}`, `features/providers/{mod.rs, ...}`).
- **Readable names**: Use clear, descriptive variable and parameter names (`connection`, `provider`, `error`, `response`, `item`) — never cryptic 1-letter identifiers (`v`, `r`, `c`, `p`, `m`, `x`) or terse `check()` / `object()` micro-helpers.
- **No type gymnastics**: Never write `Parameters<Parameters<...>>`, `React.FC`, `: React.JSX.Element`, `: JSX.Element`, `: ReactElement`, or unnecessary `<...>` angle-bracket generics when the compiler already infers the type. Keep `//` comments strictly for non-obvious *why*, never narrating obvious lines.

### 2. Rust & GPUI Kit Code (`apps/desktop/native`)
- **State ownership**: Long-lived feature state lives in an `Entity<T>` owned by the composing view; pure transitions and reducers stay in plain functions that are independently testable. Domain modules never take `cx`, `Window`, or `App` unless they genuinely render or schedule.
- **Rendering**: Compose from `gpui_kit::component::*` / `gpui_kit::base::*` primitives; never hand-roll a competing control when a GPUI Kit component exists. Give every interactive element a stable `ElementId` so focus and accessibility survive re-render.
- **Async & effects**: Use `cx.spawn` / `cx.background_spawn` for async work; cancel tasks on drop or view teardown. Blocking I/O (keychain, filesystem, process spawn) never runs on the UI thread.
- **Errors**: No `.unwrap()`, `.expect()`, or `panic!` in production paths. Surface failures through typed errors mapped to user-visible status, never silently swallowed; `match` on `Result` and propagate.
- **Testing**: Add a regression test for every behavioral fix. UI behavior is verified with GPUI Kit test helpers and, for release evidence, real Windows window + UI Automation runs.

### 3. TypeScript Standard (`apps/sidecar`, `packages/ai`)
- **Control flow**: Use early-return `if` guards to keep nesting shallow. Use readable `if / else` statements for two-way logic and a clean `switch (value)` when branching on 3+ discrete modes, statuses, event kinds, or routes. **Never** write nested ternary expressions.
- **`async / await` & `try / catch / finally`**: Always use `async / await` for asynchronous code (never `.then().catch()` chains outside `@openagent/ai/effect` internals). Wrap every network, HTTP/SSE, filesystem, storage, and JSON parse boundary in explicit `try / catch` (plus `finally` to reset `loading` / `busy` / locks / timers or close handles). Catch errors as `unknown`, extract safe messages (`error instanceof Error ? error.message : "Fallback message"`), and never leave an empty `catch {}` block.
- **Backend routes (`apps/sidecar`)**: keep route handlers flat (`parse/validate -> service/store -> try/catch`) and map failures explicitly with `sendJson` / `sendError` / `readJsonObject` from `apps/sidecar/src/http/respond.ts`.
- **Collections**: Prefer direct, readable `.map()`, `.filter()`, `.find()`, `.some()`, `.every()`, `Map`, and `Set` operations with descriptive parameter names.

### 4. Preserve Constitutional & Architecture Gates
- Keep all existing boundaries active: `scripts/lint.ts`, `scripts/skills/check.ts`, `scripts/architecture/check.ts`, the `apps/desktop/native` GPUI Kit isolation rules (`DEP-DENY-10/11/12`), the native web-file ban, and zero raw secret retention.

## Mandatory Backend Skill Activation Matrix (`packages/ai`, `apps/sidecar`, `integrations/freehand`, `scripts/`)

**Strict Style Enforcement:** Every coding agent implementing, refactoring, or reviewing backend code MUST load the task-appropriate skills below **before editing** and write code strictly in the style, architecture, and security boundaries defined in those skills and the `Mandatory Human-Style Coding Standard` above. Load only the skills relevant to the current task.

| Task Area | Load These Skills First (`.agents/skills/<name>/SKILL.md`) |
|---|---|
| **AI SDK development (`packages/ai`)** | `openagent-ts-architecture`, `openagent-effect-ai-sdk`, `typescript-strict`, `typescript-publish-types`, `api-and-interface-design`, `source-driven-development`; plus `packages/ai/node_modules/effect/AGENTS.md` |
| **Sidecar HTTP/SSE development** | `openagent-ts-architecture`, `openagent-bun-runtime`, `api-and-interface-design`, `typescript-strict` |
| **Bifrost management & inference** | `openagent-bifrost-gateway`, `openagent-ts-architecture`, `openagent-backend-security`, `source-driven-development` |
| **Provider connections & model discovery** | `openagent-bifrost-gateway`, `openagent-sqlite-durability`, `openagent-backend-security`, `openagent-bun-runtime` |
| **SQLite persistence (`bun:sqlite`)** | `openagent-sqlite-durability`, `openagent-ts-architecture`, `deprecation-and-migration` |
| **Credential & authorization boundaries** | `openagent-backend-security`, `security-and-hardening`, `openagent-ts-architecture` |
| **Freehand worker & ACP** | `openagent-freehand-acp`, `openagent-backend-security`, `openagent-bun-runtime`, `source-driven-development` |
| **Sandbox & workspace execution** | `openagent-backend-security`, `openagent-bun-runtime`, `security-and-hardening` |
| **Backend testing** | `openagent-backend-verification`, `test-driven-development`, `debugging-and-error-recovery` |
| **Security review** | `openagent-backend-security`, `security-and-hardening`, `code-review-and-quality` |
| **Performance optimization** | `performance-optimization`, `openagent-sqlite-durability`, `openagent-bun-runtime`, `observability-and-instrumentation` |
| **Production release** | `openagent-backend-verification`, `shipping-and-launch`, `observability-and-instrumentation`, `code-review-and-quality`, `code-simplification`, `incremental-implementation` |
| **Effect v3 → v4 verification** | `effect-v3-to-v4` (when checking legacy Effect v3 APIs against installed `effect@4.2.1`) |

## Modular Architecture (Constitution Core VIII)

- **Responsibility over file count**: Modules are defined by responsibility, ownership, public interface, and dependency direction — not by file size or arbitrary line-count limits. Splitting a large file into many smaller files without establishing those boundaries MUST NOT be presented or accepted as an architectural improvement.
- **Explicit public surface**: Every module exposes an intentional entry point (`mod.rs` re-exports / `index.ts`/export map); consumers never deep-import internals. Feature-specific code (contracts, schemas, constants, services, reducers/state machines, streaming/effects, selectors) stays colocated in its owning feature module.
- **Dependency direction**: Presentation → transport → domain/service → contracts. Domain and state logic never import UI toolkits, DOM, transport clients, or platform bindings; adapters are supplied at the composition edge (DIP).
- **Trust-boundary validation**: Validate untrusted payloads once at ingress (HTTP/SSE, persistence, sidecar frames) with runtime schemas and convert them to canonical typed models; do not skip or duplicate validation downstream. Derive types from schemas instead of duplicating them.
- **Pure state + isolated effects**: Reducers, state machines, selectors, and domain functions are pure and independently testable. Non-trivial lifecycles (streaming runs, provider auth, connections) declare states, events, legal transitions, and terminal states. I/O collaborators are injected so tests can use deterministic fakes.
- **No cycles, no speculative sharing**: Module/layer dependency cycles are forbidden. Shared code is promoted only for a second real consumer; speculative abstractions are prohibited (Core VII).

## Mandatory GPUI Kit & Rust Normative Guide Reading (`apps/desktop/native`)

Before designing, creating, or modifying any code in `apps/desktop/native/`, every agent MUST read the versioned normative guides **in full** from disk (never from memory or unrelated examples) and follow only GPUI Kit + repo Rust patterns:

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

## Spec Kit architecture gates

All Spec Kit commands and verification skills MUST apply Core Principles VII–VIII using the
[architecture catalog](docs/frontend-architecture.md) and [shared matrix](docs/architecture-coverage.md).
These project requirements apply to standalone commands as well as the full workflow.

- Specify and plan MUST complete the architecture, ownership, contract, and runtime verification sections in their resolved templates.
- Tasks MUST map every applicable criterion to implementation, automated testing, actual runtime verification (where applicable), and documentation.
  Generic command examples describing tests as optional do not apply to constitutional guarantees.
- Analyze MUST compare the feature's catalog IDs, classifications, criteria, decisions, contracts,
  tasks and tests. Report missing impact assessments, missing IDs, unmapped criteria, conflicting
  contracts or state owners, unsupported reuse, unjustified deferrals, missing runtime verification plans, and missing tests as CRITICAL.
  Keep analysis read-only. Resolve findings and repeat analysis before implementation.
- Implement MUST follow the reviewed decisions, update the matrix and canonical architecture/design docs in each
  slice, and reopen affected gates on scope or contract changes.
- Verify MUST check functional acceptance, pre-merge results, accessibility/visual conformance, actual Desktop runtime verification, and matrix evidence
  against the delivered revision. Record failing, skipped or unavailable required checks as open.
  A standalone verification recipe can verify its stated scope. Feature completion requires all
  gates, including when using standalone implement or verification commands.
