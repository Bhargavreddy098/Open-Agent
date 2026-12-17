# AGENTS.md

SDK-specific guidance for AI coding agents working in `packages/ai` (`@openagent/ai`). Always read and follow the root [AGENTS.md](../../AGENTS.md) and [docs/architecture/layers.json](../../docs/architecture/layers.json) / [docs/architecture/contracts.json](../../docs/architecture/contracts.json).

## Strict Effect v4, TypeScript & Isolation Rules (`packages/ai`)

Every agent working in `packages/ai` MUST follow the skills below **before editing** and write code strictly in the style defined in those skills:

1. **Effect v4 Source Authority (`effect@^4.2.1`)**:
   - Read [node_modules/effect/AGENTS.md](node_modules/effect/AGENTS.md) before writing Effect code and verify unfamiliar APIs in `node_modules/effect/src/`. Never introduce Effect v3 APIs (`Context.Tag`, deprecated `@effect/platform` imports).
   - Keep Effect internals cleanly isolated behind `src/effect.ts`, `src/internal.ts`, and `src/runtime/`; never leak `Effect` or `Stream` types into the root `.` Promise entry (`test/types/root-no-effect.test.ts`).
2. **UI & App Isolation (`DEP-ALLOW-01`, `DEP-DENY-01`, `DEP-DENY-02`)**:
   - Depend only on `effect` and `@effect/*`. Never import React, DOM globals (`window`, `document`, `localStorage`), Tauri, `apps/sidecar`, or `apps/desktop/native`.
3. **Secret & Compilation Discipline**:
   - Wrap provider credentials in `Secret` (`src/core/secret.ts`) and read them lazily at request time. Validate options, required `baseURL`, capabilities, and schemas before network I/O.
4. **Human-Style TypeScript (`scripts/lint.ts`)**:
   - Strict ESM, zero `any`, zero `Parameters<Parameters<...>>`, zero empty `catch {}`, descriptive identifiers, and `async / await` outside Effect internals (`src/core`, `src/registry`, `src/runtime/executor.ts`, `src/runtime/ai-service.ts`, `src/testing`).

## Task-Based Skill Activation Matrix (`packages/ai`)

Load only the skills relevant to the current task from `../../.agents/skills/<name>/SKILL.md`:

| Task Area | Required Skills |
|---|---|
| **Effect v4 services, layers, streams & AI SDK** | `openagent-effect-ai-sdk`, `openagent-ts-architecture`, `typescript-strict`, `source-driven-development`, plus `packages/ai/node_modules/effect/AGENTS.md` |
| **Public API exports & `.d.ts` declarations** | `api-and-interface-design`, `typescript-publish-types`, `openagent-effect-ai-sdk`, `deprecation-and-migration` |
| **Provider / protocol adapters & SSE** | `openagent-effect-ai-sdk`, `openagent-ts-architecture`, `openagent-backend-security`, `source-driven-development` |
| **Effect v3 → v4 API checks** | `effect-v3-to-v4` |
| **Testing, debugging & verification** | `openagent-backend-verification`, `test-driven-development`, `debugging-and-error-recovery` |
| **Review, simplification & release** | `code-review-and-quality`, `code-simplification`, `incremental-implementation`, `shipping-and-launch` |
