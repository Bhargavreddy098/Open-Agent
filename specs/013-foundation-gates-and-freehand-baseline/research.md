# Phase 0 Research: 013-foundation-gates-and-freehand-baseline

**Date:** 2026-12-14 | **Spec:** [spec.md](spec.md) | **Branch:** `feature/freehand-integration`

## 1. Workspace Dependency Hydration State

- **Finding:** Running `bun run typecheck`, `bun run lint`, `bun test packages/ai/test`, and `bun run --cwd apps/desktop test` on the current checkout failed immediately because the root `node_modules/` directory is absent (`Test-Path node_modules === False`), leaving hoisted packages (`typescript`, `effect`, `happy-dom`) and workspace symlinks unresolved after commit `7e6194a` updated `bun.lock` and `@astryxdesign/*` to `0.7.23`.
- **Decision:** Run `bun install --frozen-lockfile` as the initial setup step of `013` before capturing any baseline metric.
- **Rationale:** Guarantees deterministic lockfile-pinned dependency resolution across root scripts (`tsconfig.scripts.json`, `scripts/lint.ts`, `scripts/architecture/`) and all three JS/TS workspaces without mutating `bun.lock`.
- **Alternatives Considered:** Installing packages ad-hoc per workspace (rejected: breaks Bun workspace hoisting and risks lockfile drift).

## 2. Pre-Existing Desktop Test Assertions

- **Finding:** Prior verification records in [docs/architecture-coverage.md](../../docs/architecture-coverage.md) (`010` / `011` / Neutral theme rows) and [specs/010-architecture-boundaries/tasks.md](../010-architecture-boundaries/tasks.md) (`T004`) document 15 pre-existing failures in `apps/desktop/test` across `agent-run.test.tsx`, `chat-session.test.tsx`, `chat-streaming.test.tsx`, and `provider-ui.test.tsx`, plus order-dependent shared DOM state when invoked alongside `workbench-layout.test.tsx` (and `verify-openagent/SKILL.md` §Prerequisites warns to always invoke desktop tests via `bun run --cwd apps/desktop test` so `apps/desktop/bunfig.toml` preloads `./test/setup.ts`).
- **Decision:** After `bun install --frozen-lockfile`, run `bun run --cwd apps/desktop test` and per-file isolated runs to classify every failure into (a) stale test assertions vs current Astryx/UI contracts (e.g., `0.7.23` markup/aria/label changes or `7e6194a` provider logo resolution), (b) shared `happy-dom` teardown leakage between test files, or (c) genuine production bug. Fix test/fixture isolation and stale test assertions without weakening assertions or altering production UX unless a verified contract defect exists.
- **Alternatives Considered:** Leaving 15 failing desktop tests unaddressed (rejected: prevents reliable regression detection in Phase 7).

## 3. Architecture CLI Gate (`scripts/architecture/check.ts`)

- **Finding:** `scripts/architecture/config.ts`, `resolve.ts`, `graph.ts`, and `report.ts` are already implemented (`T012`–`T015`), while `scripts/architecture/check.ts` is still the `T008` placeholder skeleton returning `EMPTY_REPORT` (`filesAnalyzed: 0, edgesAnalyzed: 0, exitCode: 0`) and calling `process.exit(report.exitCode)` at top level. Additionally, `package.json` `"lint"` currently runs only `bun run scripts/lint.ts` without invoking `scripts/architecture/check.ts`.
- **Decision:** Complete `scripts/architecture/check.ts` per [specs/010-architecture-boundaries/contracts/architecture-rules.md](../010-architecture-boundaries/contracts/architecture-rules.md) to wire: `loadConfig` -> `enumerateSourceFiles` -> `resolveImports` -> dependency rule evaluator (`DEP-ALLOW-01..05`, `DEP-DENY-01..09`) -> `detectCycles` -> governance consistency checks (`layers.json` readiness remains fail-closed, `ownership.json` evidence paths exist, `contracts.json` uniqueness) -> `buildReport` / `formatHuman`. Guard CLI execution with `import.meta.main` so importing `checkArchitecture` in tests does not trigger `process.exit()`. Wire `bun run scripts/architecture/check.ts` into `package.json` `"check:arch"` and `"lint"` (or verify `tsconfig.scripts.json` passes `tsc --noEmit` cleanly).
- **Rationale:** Closes the open architecture gate noted in `006-durable-state-persistence/verification-report.md` before Phase 5 adds `harness/`, `workspace/`, and `permissions/` modules.
- **Alternatives Considered:** Writing a separate architecture checker script (rejected: duplicates `scripts/architecture/{config,resolve,graph,report}.ts`).

## 4. Bifrost Scoped Inference, Readiness & Parallel Gateway Track

- **Finding:** `apps/sidecar/src/model-resolver.ts`, `apps/sidecar/src/gateway/connection-service.ts`, and `.agents/skills/verify-openagent/scripts/verify-sidecar.ts` (`9241a0b`) implement connection-scoped `x-bf-vk` inference and mock Bifrost + vault smoke tests. `apps/sidecar/src/provider-routes.ts` returns `503 GATEWAY_NOT_CONFIGURED` / `502 GATEWAY_UNAVAILABLE` when catalog/management is unconfigured or failing.
- **Decision:** Run `verify-sidecar.ts` and `bifrost-*.test.ts` / `provider-connections*.test.ts` as mandatory `013` checks; verify gateway readiness negative cases (`GATEWAY_NOT_CONFIGURED`, `GATEWAY_UNAVAILABLE`, `MODEL_NOT_ALLOWED` without global `BIFROST_VIRTUAL_KEY` fallback); keep automatic Bifrost binary/container installer & distribution explicitly documented as the parallel Phase 4 track (to converge in `022`).
- **Alternatives Considered:** Blocking `013` on building a Bifrost auto-installer (rejected: user roadmap explicitly allows gateway installer/distribution work to proceed in parallel while scoped inference & secure credentials are verified now).

## 5. Freehand Upstream Lock, WSL2 Verification & Wrapper-First Patch Policy

- **Finding:** `third_party/freehand` is pinned at `67a968330f376e5b3791e2778caf27cd908c5781` with `LICENSE`, `THIRD_PARTY_NOTICES.md`, and `uv.lock` present. [integrations/freehand/README.md](../../integrations/freehand/README.md) documents four WSL2 environment blockers on `/mnt/c` OneDrive mounts: (1) slow I/O timeouts (`tests/test_acp.py:257`), (2) Windows `git.exe` shadowing `/usr/bin/git` unless `PATH=/usr/bin:/bin:...`, (3) CRLF line endings on Windows checkout breaking shell/prompt tests, and (4) parent `package.json` `"type": "module"` interfering with Freehand's `.js` test helpers.
- **Decision:**
  1. Export a frozen dependency lock (`integrations/freehand/requirements.lock.txt`) via `uv export --frozen --no-emit-project` without touching `third_party/freehand/uv.lock`.
  2. Add `integrations/freehand/scripts/verify-freehand-env.sh` enforcing `PATH=/usr/bin:/bin:...`, checking LF line endings on adapter scripts (via `.gitattributes` for `integrations/freehand/**/*.sh`), checking `freehand --version == freehand 0.1.5`, running `pytest tests/test_acp.py`, and running the credential-free ACP `initialize` handshake.
  3. Codify a **wrapper-first** integration policy (`integrations/freehand/POLICY.md` + `integrations/freehand/patch-series.json` schema): future features (`014`+) load Freehand through an OpenAgent Python entrypoint wrapper (`OPENAGENT_BRIDGE_MODE=1`) keeping `third_party/freehand/` clean, using numbered patch files only when internal hooks are unreachable via subclassing/wrapping.
- **Alternatives Considered:** Forking or editing files directly inside `third_party/freehand/` (rejected: breaks clean upstream pin bumps and ADR 001).

## 6. Native Desktop Baseline & Profiling Blocker (`008` + Phase 4 Vault Acceptance)

- **Finding:** `specs/008-desktop-brand-foundation/visual-review.md` records visual capture approval (`VDR-01`–`VDR-06`), while `baseline.md` records Windows ETW profiling policy error `0xc5585011` (`SeSystemProfilePrivilege` unavailable in non-elevated sessions) as an open residual obligation (`candidate p95 <= 100 ms`). Meanwhile, `docs/architecture-coverage.md` line 319 records a 2026-12-12 native Tauri acceptance run against an isolated mock gateway.
- **Decision:** In `013`, execute and record the deterministic native Tauri runtime acceptance flow (`connect -> Chat -> restart -> Chat -> disconnect` + keyboard/focus/console checks) on the current `7e6194a`+ revision; attempt `capture-native-baseline.ps1` if elevated profiling is available, and if `0xc5585011` persists in the non-elevated environment, record it honestly as an open environmental gate per Constitution Frontend Principle VIII & IX without blocking `013` offline completion.
