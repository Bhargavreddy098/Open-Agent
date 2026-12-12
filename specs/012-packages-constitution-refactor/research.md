# Research: Packages Constitution Refactor

**Feature**: 012-packages-constitution-refactor
**Date**: 2026-12-12
**Method**: Direct codebase audit of `packages/ai/src` (export/type inventory, consumer import scan, entry-point and architecture-contract review, style-pattern greps) plus a baseline test run. No external research was required: every unknown below is internal to this workspace and governed by the constitution.

## Baseline evidence (audit start)

- `bun test` in `packages/ai`: **59 pass / 0 fail, 515 expect() calls, 21 files** — the regression oracle is green before any change (matches the pre-existing record in spec 011).
- Syntax-level style scan of `packages/ai/src` for `.then(`, `: any`/`as any`, `var`, `require(`, `TODO`, `FIXME`, `@generated`, `DO NOT EDIT`: **zero matches**. The deviations are structural, not syntactic.
- Export map (`packages/ai/package.json`) already declares six entry points explicitly: `.`, `./effect`, `./internal`, `./testing`, `./apis`, `./providers`. `docs/architecture/contracts.json` classifies them: `/effect`, `/testing`, `/apis` stable (sidecar consumer), `/internal` advanced-unstable (package-internal consumers only). Sidecar imports only `@openagent/ai` and `@openagent/ai/providers` (plus `@openagent/ai/testing` in tests) — no deep source imports.
- Type inventory: `public-types.ts` exports 63 types/interfaces; `core/*.ts` exports 62; **39 names exist in both** (e.g. `TextPart`, `Message`, `LLMRequest`, `StreamEvent`, `GenerationOptions`, `HttpOptions`, `CacheHint`, `MediaSource`, `ToolCallPart`, `StandardTypedSchema`).

## Decisions

### R-01 — Canonical type sourcing (FR-008, Core VIII single contract source)

- **Decision**: `core/*.ts` schema-derived types are the canonical source. Where a public root type is shape-identical to a core type, the root surface re-exports the core type instead of maintaining a hand copy. `public-types.ts` retains hand-written definitions only where the Promise surface genuinely differs (input-side unions such as media inputs accepting raw bytes/URLs/strings, secret-bearing request inputs, client-level call options). Every retained mirror gets a compile-time drift test (type-equality assertions alongside the existing root-no-effect boundary tests in `packages/ai/test/types/`).
- **Rationale**: Core Principle VIII requires types derived from schemas with no unnecessary duplication; 39 hand-maintained duplicates are the largest structural deviation found. The Promise facade's mapping code in `runtime/promise-client.ts` exists largely to convert between the two copies.
- **Alternatives considered**: (a) Keep duplication and add tests only — rejected: tests would pin the symptom, not satisfy single-source. (b) Collapse to one type file for both surfaces — rejected: root types must stay plain with zero Effect leakage (Core II), while canonical schemas are Effect Schema definitions; derivation + selective re-export achieves one source without leakage.

### R-02 — Entry points retained as declared (FR-003, FR-006)

- **Decision**: Keep all six export-map entries. `/internal` remains classified advanced-unstable with package-internal consumers only (its `RequestExecutor` re-export is documented in `docs/TARGET_API.md`); `/apis` and `/providers` remain stable with sidecar consumers; `/testing` remains the fixture surface. No entry point is removed or renamed in this feature.
- **Rationale**: Core Principle VIII requires explicit public entry points, which the export map already provides; FR-006 permits surface changes only where II/III/VIII require them, and a declared, stability-classified entry point is compliant. The sidecar already respects the boundary (never imports `/internal` or deep paths).
- **Alternatives considered**: (a) Remove `/internal` for a strict dual-surface reading — rejected: it is a declared advanced-unstable entry with internal consumers and documented API; removal would be a speculative breaking change. (b) Add per-provider subpaths — rejected: speculative surface expansion (Core VI/VII), already deferred by spec 002.

### R-03 — Best-effort cleanup catches (FR-002, Core III)

- **Decision**: Audit each best-effort catch (known sites: `apis/shared/sse.ts` reader-cancel paths, `runtime/stream-transport.ts` iterator-return path, `apis/shared/error-map.ts` error-body read). Convert to explicit `try/catch/finally` structured form where semantics are identical. Where swallowing a cleanup rejection is provably the observable behavior (cancelling an already-closed stream), retain it only as a recorded justified exception in `plan.md` Complexity Tracking.
- **Rationale**: Core III forbids silent error swallowing but mandates deterministic cleanup; FR-006 forbids behavior change. A no-op cancel rejection carries no information and propagating it would change user-visible errors ("cancel of closed stream" surfacing as a request failure), so those residual sites are exceptions, not violations to hide.
- **Alternatives considered**: (a) Propagate all cleanup rejections — rejected: observable behavior change. (b) Blanket-retain all `.catch(() => ...)` — rejected: hides sites that should become structured handling.

### R-04 — Slice sequencing per module area (FR-006, Core VI)

- **Decision**: Delivery slices in dependency order, each independently green (typecheck + lint + packages suites; sidecar suite added in slices that touch surfaces): (1) `core/` contracts and schemas, (2) public surfaces and type sourcing (`public-types.ts`, `index.ts`, `effect.ts`, drift tests), (3) `registry/` + `providers/`, (4) `apis/` wire protocols, (5) `runtime/` (executor, tool loop, clients, structured output, schema adapter), (6) entry-point/consumer adaptations in `apps/sidecar` (only if FR-006 corrections require them) + architecture docs and coverage-matrix closure.
- **Rationale**: Core VI vertical-slice discipline; contracts stabilize before surfaces that mirror them, so duplication removal (R-01) lands once, in slice 2, against finished core types.
- **Alternatives considered**: (a) Big-bang single refactor — rejected: destroys the fixture oracle mid-flight and makes review impossible. (b) Per-invariant slices (all style first, then types) — rejected: fragments modules and re-opens the same files repeatedly.

### R-05 — Hand-written audit method (FR-004, SC-004)

- **Decision**: Two-layer verification: (1) automated scans — generated-marker/TODO/FIXME grep (currently zero), duplicated-type-name inventory diff, narrating-comment review during each slice; (2) a non-author reviewer applying the written hand-written checklist (clarify Q1/Q2 answers): naming/idiom consistency with repo conventions, intent-only comments, zero generated markers or placeholder scaffolding, repeated logic written once, no file-split without a clarified boundary.
- **Rationale**: Makes "looks hand-written" repeatable (spec Edge Cases) instead of subjective; automated layer catches mechanical traces, human layer catches idiom/narration judgment.
- **Alternatives considered**: (a) Automated-only — rejected: cannot judge comment intent or idiom consistency. (b) Owner-only review — rejected in clarification (Q1=A).

### R-06 — Baseline and performance rule (FR-006, NFR-003)

- **Decision**: Baseline recorded at audit: `packages/ai` 59/59 pass (515 expects, 21 files, 2026-12-12). Sidecar suite count is recorded at slice start in tasks. Performance regression rule is clarify Q3=A: existing suites and any recorded baselines passing unchanged is the pass rule; no new numeric budget.
- **Rationale**: The fixture suites are the constitution-mandated oracle (Core VI); a numeric budget without a named workload baseline would be false precision.
- **Alternatives considered**: (a) New numeric latency/throughput budget — rejected (clarify Q3). (b) Skip baseline recording — rejected: FR-006 evidence requires a pre-refactor reference.

### R-07 — Validation placement (FR-003, Core VIII trust boundaries)

- **Decision**: Runtime validation stays at ingress: Effect Schema decode in `core/schema-adapter.ts` (user-supplied Standard/JSON Schemas for structured output and tools) and protocol compile paths in `apis/`/`registry/`; downstream defensive re-parsing discovered during slices is removed only where an ingress schema already guarantees the shape, proven by existing fixtures.
- **Rationale**: Core VIII — validate once at the trust boundary, never duplicate downstream; FR-005 (clarify Q1=A) explicitly lists downstream defensive re-parsing for removal.
- **Alternatives considered**: (a) Add schemas in more layers for safety — rejected: downstream duplication is the violation being removed. (b) Remove schema-adapter decode — rejected: it is the mandated ingress for user schemas (Core II).

## T002 Baseline Record (recorded 2026-12-12, before any slice)

**Baseline git revision**: `e094ca9a7175efb11d867cc1e19ab248d231407760684e53380fb70468102509`

**Dirty-file list at baseline** (`git status --porcelain`, relative to repo root):

Modified (M):
- `.agents/skills/verify-openagent/features/chat-streaming-cancellation.md`
- `.specify/memory/constitution.md`
- `.specify/templates/overrides/checklist-template.md`
- `.specify/templates/overrides/plan-template.md`
- `.specify/templates/overrides/spec-template.md`
- `.specify/templates/overrides/tasks-template.md`
- `AGENTS.md`
- `apps/desktop/AGENTS.md`
- `apps/desktop/package.json`
- `apps/desktop/src/App.tsx`
- `apps/desktop/src/astryx-themes.ts`
- `apps/desktop/src/main.tsx`
- `apps/desktop/src/tokens.css`
- `apps/desktop/src/transport/sidecar-client.ts`
- `apps/desktop/src/transport/tauri-ipc.ts`
- `apps/desktop/test/agent-run.test.tsx`
- `apps/desktop/test/chat-session.test.tsx`
- `apps/desktop/test/chat-streaming.test.tsx`
- `apps/desktop/test/fixtures/perf-baseline-sidecar.ts`
- `apps/desktop/test/provider-ui.test.tsx`
- `apps/desktop/test/setup.ts`
- `apps/desktop/test/workbench-layout.test.tsx`
- `apps/sidecar/src/auth-workflows.ts`
- `bun.lock`
- `docs/architecture-coverage.md`
- `docs/architecture/ownership.json`
- `docs/brand-design-reference.md`
- `docs/frontend-architecture.md`
- `packages/ai/src/effect.ts`
- `packages/ai/src/runtime/ai-service.ts`
- `packages/ai/src/runtime/promise-client.ts`
- `packages/ai/src/testing/test-ai.ts`
- `packages/ai/src/testing/test-llm.ts`

Renamed/copied (R/RM): various `apps/desktop/src/*` relocations (desktop — out of scope for this feature)
Deleted (D): `apps/desktop/src/themes/openagent/*`, `specs/010-architecture-boundaries.zip`
Untracked (??): numerous `apps/desktop/src/features/*`, `apps/desktop/src/contracts/*`, `apps/desktop/src/platform/*`, `apps/sidecar/src/oauth-token-refresh.ts`, `packages/ai/src/runtime/{effect-client,stream-results,stream-transport,structured-output,tool-loop}.ts`, `specs/012-packages-constitution-refactor/`

**Baseline gates** (T002):
- `bun run --cwd packages/ai typecheck`: PASS (`tsc --noEmit` clean)
- `bun run lint`: PASS (153 TypeScript files checked)
- `bun test packages/ai`: **59 pass / 0 fail, 515 expect() calls, 21 files** (regression oracle, matches R-06)
- `bun --cwd apps/sidecar test`: **72 pass / 0 fail, 568 expect() calls, 8 files** (consumer oracle)
- Workspace root `bun run typecheck`: RED — pre-existing failures only in `scripts/architecture/graph.ts` and `scripts/architecture/resolve.ts` (the `tsconfig.scripts.json` project), unrelated to `packages/ai`; recorded as baseline, not fixed per spec Assumptions.

**SC-004 baseline note**: "changed files" for the hand-written review gate means files added or modified under `packages/ai/src/` relative to the revision/dirty list recorded above.

## T007 — Sidecar Consumer Import Inventory (recorded 2026-12-12)

**grep `@openagent/ai` in `apps/sidecar/src/`** (unique import specifiers, per `data-model.md` PublicSurface.consumers):

| Specifier | Imported bindings (representative) | Consumer files |
|-----------|------------------------------------|----------------|
| `@openagent/ai` | `AI`, `AIClient`, `ModelRecord`, `AIError`, `RequestInput`, `Secret`, `AssistantMessage`, `Finish`, `StreamEvent`, `Usage`, `Message`, `INVALID_TOOL_JSON_SYMBOL` | `apps/sidecar/src/server.ts`, `provider-manager.ts`, `plugin-registry.ts`, `model-resolver.ts`, `agent-runtime.ts`, `agent-tools.ts`, `agent-types.ts`, `model-discovery.ts`, `sse.ts`, `validation.ts` |
| `@openagent/ai/providers` | `anthropicCompatible`, `openaiCompatible` | provider/plugin registration files |
| `@openagent/ai/testing` | test fixtures/harness | `apps/sidecar` test files only |

**No deep `packages/ai/src/...` imports; no `@openagent/ai/internal` imports** — sidecar respects the public-surface boundary (contracts/public-surface.md rule 2, 3). Sidecar declares `@openagent/ai/effect` + `@openagent/ai/apis` as stable surfaces.

**Sidecar baseline test count** (`bun --cwd apps/sidecar test`, recorded at T002/T007): **72 pass / 0 fail, 568 expect() calls, 8 files**. This is the consumer oracle (SC-005) against which surface corrections (FR-006/T028) must remain green.

**T007 Status**: consumer import inventory recorded; sidecar baseline captured; any T028 surface adaptation limited to import-specifier/type adjustments on the above files, proven by re-running the 72-test oracle.

## T027 / T028 / T037 — Behavior Preservation, Consumer Boundary & Runtime Boundary Record

- **T027 Behavior-preservation subset run**: `bun test packages/ai/test/integration/promise-client.test.ts packages/ai/test/integration/tool-loop.test.ts packages/ai/test/unit/secret.test.ts packages/ai/test/unit/executor-middleware.test.ts packages/ai/test/integration/test-harness.test.ts` -> **13 pass / 0 fail, 84 expect() calls across 5 files** (covers `AI.make` dispose/abort/stream cancellation, multi-step tool loop & forced `toolChoice` scoping & invalid-JSON recovery, `Secret` redaction & lazy env resolution, `compileRequest` redaction, and `RequestExecutor`/`FetchMiddleware` origin isolation).
- **T028 Sidecar consumer boundary**: **No consumer change required.** All six declared `@openagent/ai` entry points and their exported symbols remain intact; `apps/sidecar` compiles and passes **72 pass / 0 fail, 568 expect() calls across 8 files** (`bun --cwd apps/sidecar test`) with zero sidecar edits.
- **T037 Runtime boundary fact**: No Tauri WebView2 / Desktop runtime run is required because this feature changes zero files under `apps/desktop/` or `apps/desktop/src-tauri/` and preserves all HTTP/SSE wire contracts, IPC commands, and observable sidecar behavior verbatim (verified by `git status` scope and the 72/72 sidecar suite).

## Closed items (previously open in plan/tasks)

- Per-file disposition list recorded in `specs/012-packages-constitution-refactor/concept-inventory.md` (T005/T008/T018/T023).
- Sidecar adaptation check resolved in T028: zero consumer edits needed.
