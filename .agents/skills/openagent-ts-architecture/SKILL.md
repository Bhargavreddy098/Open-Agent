---
name: openagent-ts-architecture
description: Use when designing, writing, or refactoring TypeScript modules in packages/ai, apps/sidecar, or scripts. Enforces OpenAgent's strict TypeScript 5.9 ESM rules, dependency direction, runtime boundary validation, explicit state machines, typed errors, cancellation, and senior-human coding style.
license: OpenAgent-Internal
---

# OpenAgent TypeScript & Architecture

## Scope and Non-Scope

- **In scope:** Module layout, dependency direction, type contracts, boundary validation, pure state transitions, error modeling, cancellation, and human-style TypeScript across `packages/ai`, `apps/sidecar`, and `scripts/`.
- **Out of scope:** Rust/GPUI Kit desktop (`apps/desktop/native`, see `gpui-kit` and `rust-*` skills), Bun HTTP/SQLite runtime specifics (`openagent-bun-runtime`, `openagent-sqlite-durability`), and Effect internals (`openagent-effect-ai-sdk`).
- **Installed versions:** TypeScript `^5.9.3`, Bun `1.4.4`, `@types/bun 1.4.5`, ESM (`"type": "module"`), strict `tsconfig.base.json` (`strict`, `noUncheckedIndexedAccess`, `exactOptionalPropertyTypes`, `noImplicitOverride`, `noFallthroughCasesInSwitch`, `verbatimModuleSyntax`).

## Core Engineering Concepts

1. **Responsibility over file count (Core VIII):** Every module owns one capability behind an explicit public entry (`index.ts` or package subpath export). Never split small cohesive files into 20-line micro-files, and never deep-import another layer's internals.
2. **Dependency direction:**
   - `packages/ai` (`ai` layer): UI-agnostic, standalone (`effect`, `@effect/*` only). Never imports React, DOM globals, Tauri, `apps/*`, or `apps/desktop/native` (`DEP-ALLOW-01`, `DEP-DENY-01`, `DEP-DENY-02`).
   - `apps/sidecar` (`sidecar` layer): Imports `@openagent/ai` public entries (`.`, `./effect`, `./testing`, `./apis`, `./providers`) — **never** `@openagent/ai/internal` (`DEP-DENY-09`) and never `apps/desktop/native` (`DEP-DENY-03`).
   - Cross-layer and cross-package cycles are fatal (`DEP-DENY-08`).
3. **Contracts & trust-boundary validation:** Validate untrusted payloads (HTTP JSON, SSE frames, SQLite rows, ACP frames, env vars, gateway responses) once at ingress using explicit runtime validators/schemas, converting `unknown` into canonical `readonly` domain types. Downstream domain functions trust typed inputs.
4. **Pure state machines & injected I/O:** Lifecycle transitions (runs, sessions, approvals, connections, worker states) live in pure functions with legal transition tables (`Record<State, readonly State[]>`), exhaustive `switch` statements, and injected clocks/stores/fetchers for deterministic testing.

## Mandatory Human-Style Coding Rules

Enforced by `AGENTS.md`, `apps/sidecar/AGENTS.md`, and `scripts/lint.ts`:

- **Control flow:** Use early-return `if` guards to keep nesting shallow. Use clear `if / else` for two branches and `switch` for 3+ discrete modes, statuses, or event kinds. Never write nested ternaries (`no-nested-ternary`).
- **Async & errors:** Use `async / await` with explicit `try / catch / finally` around every I/O, HTTP, SSE, SQLite, filesystem, child-process, and `JSON.parse` boundary. Never use `.then()` chains outside Effect internals (`async-await-boundary`) and never write empty `catch {}` (`no-silent-catch`). Catch errors as `unknown` and narrow before inspecting.
- **Types & naming:** Explicit `any` (`no-any`), `var` (`no-var`), CommonJS `require()` (`esm-only`), and `Parameters<Parameters<...>>` (`no-nested-parameters-type`) are forbidden. Use descriptive parameter names (`connection`, `provider`, `event`, `record`) — never cryptic 1-letter identifiers (`v`, `r`, `c`, `p`) or speculative `check()`/`object()` wrappers.
- **Immutability & collections:** Prefer `readonly` properties, `ReadonlyArray<T>`, `Map`, `Set`, `.map()`, `.filter()`, and `.find()`. Keep `//` comments strictly for non-obvious *why*.

See [references/style-and-contracts.md](references/style-and-contracts.md) for compile-checked OpenAgent Good vs Bad examples covering discriminated unions, `exactOptionalPropertyTypes`, typed errors, and `AbortSignal` cancellation.

## Implementation Workflow

1. **Locate ownership:** Check `docs/architecture/ownership.json` and `docs/architecture/layers.json` before adding files or dependencies.
2. **Define contracts first:** Place canonical types and runtime parsers at the module boundary (`*-contracts.ts`, `*-schemas.ts`). Derive types from schemas where practical.
3. **Implement pure domain transitions:** Write pure reducers/transitions and business logic free of HTTP/UI/transport coupling; inject I/O ports (`fetchImpl`, `Vault`, `Store`, `HarnessClock`).
4. **Wire thin adapters:** Keep HTTP routes (`validate -> service -> try/catch -> sendJson/sendError`) and composition roots flat.
5. **Verify invariants:** Run `bun run lint` (`scripts/lint.ts` + `scripts/skills/check.ts` + `scripts/architecture/check.ts`), `bun run typecheck`, and `bun test`.

## Security & Failure Recovery

- Reject unknown fields where credentials could be smuggled (`apiKey`, `authToken`, `secret`, `headers.authorization`).
- Never widen `unknown` with `as T` without runtime verification; fail closed with typed domain/request errors (`SidecarRequestError`, `AIError`).
- Propagate `AbortSignal` through async work and release locks/timers/handles in `finally`.

## Production Acceptance Checklist

- [ ] No new dependencies added without architectural approval; zero forbidden imports (`bun run check:arch`).
- [ ] Zero AST lint violations (`bun run lint`: no `any`, nested ternaries, `.then()`, empty `catch {}`, `require()`, `var`).
- [ ] Passes `bun run typecheck` across `packages/ai`, `apps/sidecar`, and `scripts/` under `exactOptionalPropertyTypes` and `noUncheckedIndexedAccess`.
- [ ] Regression tests added for new transitions, validation rejections, and cancellation paths.

## Authoritative References

- [references/style-and-contracts.md](references/style-and-contracts.md)
- Repository governance: `AGENTS.md`, `CLAUDE.md`, `apps/sidecar/AGENTS.md`, `packages/ai/AGENTS.md`
- Architecture registry: `docs/architecture/layers.json`, `docs/architecture/ownership.json`, `docs/architecture/contracts.json`
- TypeScript Handbook & Release Notes (5.9): https://www.typescriptlang.org/docs/handbook/intro.html
