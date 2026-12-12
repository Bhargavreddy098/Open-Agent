# Advanced Concept Inventory: Packages Constitution Refactor

**Feature**: 012-packages-constitution-refactor
**Date**: 2026-12-12
**Governance**: `data-model.md` — AdvancedConceptInventory (`concept`, `location`, `justification`, `disposition`); spec SC-003.

**Rules**
- Every entry must have a `justification` (Core II/III/VIII clause it serves) or `disposition: remove`.
- Zero unmapped concepts (`justification: none` + `disposition: keep`) at delivery (SC-003).
- Inventory is produced during slices 1–2 and updated per slice; it is evidence, not shipped runtime code.
- `disposition: keep` only for Constitution-mandated advanced concepts (dual surface, Effect Schema contracts, `Provider.make`/`Api.make` composition, redacted `Secret`, explicit entry points, single ingress validation, pure state machines where transitions are non-trivial).
- `disposition: remove` for speculative abstractions, redundant wrappers, downstream defensive re-parsing, decorative complexity (FR-005).

## Seed findings (pre-slice audit, research R-01/R-03/R-07)

| # | concept | location | justification | disposition |
|---|---------|----------|---------------|-------------|
| 1 | Duplicated type names (hand-maintained mirrors vs. schema-derived `core/` types; 39 names at baseline) | `packages/ai/src/public-types.ts` vs `packages/ai/src/core/*.ts` | Core VIII — single contract source (FR-008 / R-01) | remove (root re-exports canonical core type) or retain only as drift-tested mirror |
| 2 | Best-effort cleanup catch (reader-cancel, iterator-return, error-body read) | `packages/ai/src/apis/shared/sse.ts`, `packages/ai/src/runtime/stream-transport.ts`, `packages/ai/src/apis/shared/error-map.ts` | Core III — deterministic cleanup, but provably no-op cleanup rejection is observable behavior (FR-006); recorded justified exception in `plan.md` Complexity Tracking | keep (justified exception, intent-only comment) |
| 3 | Promise↔Effect conversion-only code (client mapping between duplicated type copies) | `packages/ai/src/runtime/promise-client.ts`, `packages/ai/src/runtime/effect-client.ts` | redundant after T031 canonical re-sourcing (R-01) | remove |

## T005 — Duplicated-Type Inventory Detail (baseline 39 names; quickstart Step 39 / core)

Run `quick Checklist` to confirm 39 names exported from both surfaces. Per R-01 default disposition = re-export canonical `core/` type, remove hand copy from public-types; verify shape-identical before removal; genuine Promise-only input remains as drift-tested mirror.

| # | concept (duplicated name) | location | justification | disposition | slice |
|---|---------------------------|----------|---------------|-------------|-------|
| 1 | FetchMiddleware | public-types.ts / core/*.ts | Core VIII single source (FR-008/R-01) | re-export canonical core type; remove hand copy | US5/T031 |
| 2 | GenerationOptions | public-types.ts / core/*.ts | Core VIII single contract source | reexport canonical | US5/T031 |
| 3 | HttpTimeout | public-types.ts / core/*.ts | Core VIII single contract source | re-export canonical | US5/T031 |
| 4 | HttpOptions | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 5 | CacheHint | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 6 | CachePolicy | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 7 | CacheSetting | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 8 | MediaSource | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 9 | TextPart | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 10 | ReasoningPart | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 11 | MediaPart | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 12 | ToolCallPart | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 13 | ToolResultPart | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 14 | UserContentPart | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 15 | AssistantContentPart | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 16 | UserMessage | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 17 | AssistantMessage | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 18 | ToolMessage | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 19 | Message | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 20 | UserMediaInput | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 21 | Usage | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 22 | FinishReason | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 23 | Finish | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 24 | AIPartialResponse | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 25 | StandardSchemaIssue | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 26 | StandardJsonSchemaOptions | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 27 | StandardJsonSchemaConverter | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 28 | StandardTypedSchema | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 29 | ToolDefinition | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 30 | ToolExecuteContext | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 31 | PromiseTool | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 32 | ToolChoice | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 33 | StreamEvent | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 34 | ModelKind | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 35 | ProviderAuthConfig | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 36 | ApiDescriptor | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 37 | ModelRecord | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 38 | LLMRequest | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |
| 39 | RequestInput | public-types.ts / core/*.ts | Core VIII | re-export canonical | US5/T031 |

**T005 Status**: inventory complete — 39 duplicated names recorded; zero unjustified duplicates remain to reach by T033 (each deliberate mirror drift-tested under packages/ai/test/types/).

## T008 — Per-area audit findings: `core/` (US1 Slice 1, before editing)

**Audit scope**: `packages/ai/src/core/*.ts` (schemas.ts, message.ts, media.ts, options.ts, request.ts, stream-event.ts, errors.ts, secret.ts, tool.ts, transport.ts, schema-adapter.ts) against Core II/III/VIII + R-03 catch sites.

| Check | Result | Finding |
|-------|--------|---------|
| Core II UI-agnostic / schema-first / dual surface | PASS | `core/` owns Effect Schema canonical contracts; no UI/DOM/Tauri imports. |
| Core II Secret redaction / credential safety | PASS | `Secret` wraps raw values; `toString`/`toJSON`/`valueOf`/`Symbol.toPrimitive`/Node inspect all return `<redacted>` (secret.ts). |
| Core II fail-fast before network I/O | PASS | `buildLLMRequest` (request.ts) throws `AIError` on missing model, wrong kind, prompt+messages conflict, missing prompt/messages — before any compile/network. |
| Core II option layering portable→affinity→native→http; cache default | PASS | `layerRequestOptions` + `compileRequestBase` layer in order; `cache ?? "auto"`. |
| Core III modern ESM/TS, no `var`/`.then()`/`any`/callbacks | PASS | Zero legacy syntax; explicit discriminated unions (`AIErrorDetails`), zero `any` in public contracts. |
| Core III structured errors, unknown-narrowed, no silent swallowing | PASS | `decodeWithSchema`/`compileSchemaToJsonSchema` catch → `AIError` with `cause`; `toAIError` normalizes all failure shapes. |
| Core III `async`/`await` at Promise boundary | PASS | `decodeWithSchema` is `async`/`await`; Effect internals confined to Effect surface. |
| Core VIII single contract source / schema-derived | PARTIAL | 39 names duplicated in `public-types.ts` (tracked separately, US5/T031); `core/` is the canonical schema source. |
| Core VIII dependency direction (core = stable leaf) | OBSERVATION | `core/request.ts` imports `getApiCompileHandler` from `../registry/api.ts` and types from `../public-types.ts` — core depends on a more volatile layer. Documented; no change under FR-006 unless a surface correction requires it (behavior proof needed). |
| R-03 best-effort cleanup catches | NONE | No `.catch(() => ...)` cleanup sites in `core/` (sites are in apis/shared/sse.ts, runtime/stream-transport.ts — tracked as justified exceptions). |

**T008 Status (`core/`)**: `core/` audit complete — zero Core II/III violations; `resolveBaseCompileContext` unified in `core/request.ts` so `apis/shared/compile-helpers.ts` reuses it without duplicating auth-header/option-layering logic (`core/` remains leaf with zero imports from `apis/`); 39 duplicated types tracked under US5.

### `registry/` and `providers/` (US1 Slice 3)

| Check | Result | Finding |
|-------|--------|---------|
| Core II `Provider.make`/`Api.make`/`api.with`, plain serializable models | PASS | `registry/api.ts` keeps `with` non-enumerable and handlers in `WeakMap`; `registry/provider.ts` builds plain `ModelRecord`s; all 5 providers in `providers/*.ts` use data-driven `Provider.make`. |
| Core III modern ESM/TS, structured errors, zero `any` | PASS | Zero legacy syntax; `Api.make`/`Provider.make` throw `AIError` (`UnsupportedOperation`) on missing config/unsupported kind. |
| Core VIII / FR-004 repetition & boundaries | FIXED | Factored repeated optional-record merges and descriptor field picking in `registry/api.ts` (`mergeOptionalRecord`, `pickDescriptorFields`) and shared `KIND_METHOD_ENTRIES` + `mergeOptionalRecords` in `registry/provider.ts`. |
| R-03 best-effort cleanup catches | NONE | Zero `.catch(() => ...)` sites in `registry/` or `providers/`. |

### `apis/` and `apis/shared/` (US1 Slice 4)

| Check | Result | Finding |
|-------|--------|---------|
| Core II fail-fast capability checks, option precedence, caching, redaction | PASS | `compileChatCompletions`/`compileResponses`/`compileMessages`/`compileGemini` validate `topK`/penalties/`seed`/media refs/4-breakpoint cache cap before fetch and redact secrets when `redactSecrets !== false`. |
| Core III structured error handling & R-03 cleanup catches | FIXED | Replaced `.catch(() => undefined)` in `apis/shared/sse.ts` (`cancelReaderQuietly`) and `.catch(() => "")` in `apis/shared/error-map.ts` with explicit `try/catch` blocks and R-03 intent comments. |
| Core VIII / FR-004 shared logic & single contract source | FIXED | Removed duplicate `resolveBaseCompileContext`/`resolveAuthHeaderRecord` from `apis/shared/compile-helpers.ts` (re-exporting from `core/request.ts`); factored 4x duplicated HTTP POST + status check + SSE JSON frame parsing into `postSSEJsonFrames` in `apis/shared/sse.ts`. |

### `runtime/` and Entry Surfaces (US1 Slice 5 & T017)

| Check | Result | Finding |
|---|---|---|
| Core II dual surface (zero Effect leakage on root) & `AI`/`RequestExecutor` | PASS | `index.ts` + `promise-client.ts` expose Promise/`AsyncIterable` only (`root-no-effect.test.ts` green); `effect.ts` + `effect-client.ts` + `ai-service.ts` expose full Effect/`Stream` API; `internal.ts` exports `RequestExecutor` for package-internal use only. |
| Core III `async`/`await`, structured error handling, R-03 cleanup catches | FIXED | Replaced `.catch(() => undefined)` in `runtime/stream-transport.ts` with `closeIteratorQuietly` structured `try/catch`; factored `cleanupTimerAndListener` in `runtime/executor.ts`; added R-03 intent comments to concurrent teardown catches in `stream-transport.ts` and `promise-client.ts` and URL-origin catch in `ai-service.ts`. |
| Core VIII / FR-004 / FR-005 single source & no speculative scaffolding | FIXED | Removed unused `Chunk`/`Scope` imports and `void Chunk; void Scope` scaffolding in `runtime/promise-client.ts`; removed redundant manual type annotations and `as unknown as` casts on `Message`, `ToolCallPart`, `ToolResultPart`, `ToolDefinition`, `StreamEvent`, `collectStreamEvents`; factored 3x duplicated `stepFinish`+`finish` emission in `runtime/tool-loop.ts` into `emitTerminalStep`. |

## T018 — Machine-Trace & Style Scan (`packages/ai/src/`)

- Command: `Select-String -Path (Get-ChildItem -Recurse packages/ai/src -Include *.ts) -Pattern '\.then\(|\.catch\(|: any\b|as any|\<any\>|\bvar |require\(|TODO|FIXME|DO NOT EDIT|@generated'`
- Result: **0 violations** (the single case-insensitive match on `<any>` is the typed `AnyApiStreamFn` alias in `registry/api.ts:209`). Zero `.then(`, zero `.catch(`, zero `any`, zero `var`, zero `require(`, zero `TODO`/`FIXME`/`DO NOT EDIT`/`@generated`.

## T023 — Complete Advanced Concept Inventory (`packages/ai/src/`)

| # | concept | location | justification | disposition | slice |
|---|---------|----------|---------------|-------------|-------|
| 1 | Effect Schema canonical contracts (`Schema.Struct`, `Schema.Union`, `Schema.declare`, `Schema.Schema.Type`) | `packages/ai/src/core/*.ts` | Core II (schema-first canonical contracts) & Core VIII (single contract source, schema-derived types) | keep | US1/Slice 1 |
| 2 | Dual public surface & Effect `ManagedRuntime` / `Queue` / `Fiber` Promise bridge | `packages/ai/src/index.ts`, `effect.ts`, `runtime/promise-client.ts`, `runtime/effect-client.ts`, `runtime/stream-transport.ts` | Core II (dual surface: plain Promise/`AsyncIterable` root with zero Effect leakage vs `@openagent/ai/effect`) | keep | US1/Slice 5 |
| 3 | Effect `Context.Tag` & `Layer` DI ports (`AIServiceTag`, `RequestExecutorTag`, `TestLLMTag`) | `packages/ai/src/core/transport.ts`, `runtime/ai-service.ts`, `runtime/executor.ts`, `testing/test-llm.ts` | Core II (`AI` service + `RequestExecutor` architecture) & Core VIII (DI ports with deterministic fakes) | keep | US1/Slice 5 |
| 4 | Effect `FiberRef` scoped middleware & provider-origin isolation | `packages/ai/src/core/transport.ts`, `core/media.ts`, `runtime/executor.ts`, `runtime/ai-service.ts` | Core II (credential/middleware safety: call-scoped middleware must not leak to 3rd-party `Media.url`) | keep | US1/Slice 1,5 |
| 5 | `WeakMap` handler/metadata registries (`apiStreamRegistry`, `apiCompileRegistry`, `invalidToolInputMap`, `secretStore`) + `WeakSet` (`structuredOutputHandledRequests`) | `packages/ai/src/registry/api.ts`, `apis/shared/compile-helpers.ts`, `core/secret.ts`, `runtime/structured-output.ts` | Core II (plain serializable `ModelRecord`/`ApiDescriptor` without leaking handlers, redacted `Secret`, single-turn schema coordination) | keep | US1/Slice 1,3,4,5 |
| 6 | Non-enumerable `api.with` property & `Symbol.for` tags (`FETCH_MW_TAG`, `INVALID_TOOL_INPUT_SYMBOL`, `nodejs.util.inspect.custom`) | `packages/ai/src/registry/api.ts`, `core/media.ts`, `core/secret.ts`, `apis/shared/compile-helpers.ts` | Core II (plain serializable `ApiDescriptor`, `Secret` redaction across `inspect`, sidecar tool-JSON error contract) | keep | US1/Slice 1,3,4 |
| 7 | Data-driven `Provider.make` / `Api.make` / `api.with` composition & kind-gated accessors | `packages/ai/src/registry/provider.ts`, `registry/api.ts`, `providers/*.ts` | Core II (data-driven provider/API composition & compile-time kind safety) | keep | US1/Slice 3 |
| 8 | Standard Schema + Standard JSON Schema + Effect Schema + JSON Schema adapter (`compileSchemaToJsonSchema`, `decodeWithSchema`) | `packages/ai/src/core/schema-adapter.ts` | Core II (multi-schema tool & structured output support) & Core VIII (single ingress runtime validation) | keep | US1/Slice 1 |
| 9 | SSE incremental `AsyncGenerator` parser & `postSSEJsonFrames` | `packages/ai/src/apis/shared/sse.ts`, `apis/*.ts` | Core III (`for await...of` async streaming) & Core II (normalized stream events) | keep | US1/Slice 4 |
| 10 | Residual best-effort cleanup catches (`cancelReaderQuietly`, `closeIteratorQuietly`, unreadable HTTP error body, concurrent cancel/teardown) | `apis/shared/sse.ts`, `apis/shared/error-map.ts`, `runtime/stream-transport.ts`, `runtime/promise-client.ts` | Core III / FR-006 (structured `try/catch`; provably no-op cancel/teardown rejections must not surface as request failures; Complexity Tracking #1) | keep | US1/Slice 4,5 |
| 11 | 39 duplicated type names in `public-types.ts` vs `core/*.ts` | `packages/ai/src/public-types.ts` | Core VIII (single contract source, FR-008 / R-01) & Core II (zero Effect leakage onto root `MediaAsset`) | remove 26 identical hand copies (re-exported directly from `core/`); retain 13 dual-surface mirrors (9 `MediaAsset`-bearing contracts that keep Effect methods off root `MediaAsset`, plus 4 Promise-specific `PromiseTool`, `ToolChoice`, `LLMRequest`, `RequestInput`), all drift-tested via `Omit`/`Extract`/`Exclude` + `Equal` in `canonical-sourcing.test.ts` | US5/T030–T032 |
| 12 | Redundant `promise-client.ts` conversion casts/type mirrors & unused `Chunk`/`Scope` scaffolding | `packages/ai/src/runtime/promise-client.ts` | FR-005 / Core VIII (redundant after canonical re-sourcing; dead imports removed) | remove | US5/T032 |
| 13 | Duplicated `resolveBaseCompileContext` / `resolveAuthHeaderRecord` in `compile-helpers.ts` vs `core/request.ts` | `packages/ai/src/apis/shared/compile-helpers.ts`, `core/request.ts` | Core VIII / FR-004 (single implementation in `core/request.ts`, re-exported by `compile-helpers.ts`) | remove | US1/Slice 4 |
| 14 | 4x duplicated HTTP POST + status check + SSE JSON parse loop across `apis/*.ts` | `packages/ai/src/apis/{chat-completions,responses,messages,gemini}.ts` | FR-004 (repeated logic written once in `postSSEJsonFrames`) | remove | US1/Slice 4 |
| 15 | 3x duplicated `stepFinish` + `finish` emission in `tool-loop.ts` & repeated record-merge boilerplate in `registry/*.ts` | `packages/ai/src/runtime/tool-loop.ts`, `registry/api.ts`, `registry/provider.ts` | FR-004 (repeated logic factored into local helpers) | remove | US1/Slice 3,5 |
| 16 | Downstream defensive re-parsing check (`stream-transport.ts`, `structured-output.ts`, `compile-helpers.ts`) | `packages/ai/src/runtime/`, `packages/ai/src/apis/shared/` | Core VIII trust boundaries (R-07): verified all remaining parsing (`parseToolArgumentsSafe` at SSE ingress, `decodeWithSchema` on untrusted model output) is single-ingress only; zero downstream defensive re-parsing found | keep (ingress-only) | US3/T024 |

**Inventory closure check (SC-003)**: every row above has either a Core II/III/VIII `justification` with `disposition: keep`, or `disposition: remove` with the removal verified by `bun test packages/ai` green. Zero `justification: none` + `disposition: keep` rows remain at delivery.

## T035 — Final Closure Audits (2026-12-12)

- **Duplicated-type inventory (`quickstart.md` Step 3)**: reduced from 39 shared names at baseline to 13 justified dual-surface mirrors (`MediaPart`, `UserContentPart`, `AssistantContentPart`, `UserMessage`, `AssistantMessage`, `Message`, `UserMediaInput`, `AIPartialResponse`, `StreamEvent`, `PromiseTool`, `ToolChoice`, `LLMRequest`, `RequestInput`) — 9 exist to keep `MediaAsset` Effect-free on root `@openagent/ai` and 4 hold Promise-specific input/tool generics; 100% of re-exports (26) and retained mirrors (13 + `MediaAsset`, `PublicSchemaInput`, `InferPublicSchema`, `PromiseApiWithOptions`, `PromiseProviderSettings`, `PromiseModelSettings`, `LoopStep`, `CollectedResult`) are compile-time drift-tested in `packages/ai/test/types/canonical-sourcing.test.ts`.
- **Machine-trace & `.catch(` scan (`packages/ai/src/`)**: 0 violations (`.then(`, `.catch(`, `: any`, `as any`, `<any>`, `var`, `require(`, `TODO`, `FIXME`, `DO NOT EDIT`, `@generated`).
- **Surface-leak check**: `bun run build:types` + `packages/ai/test/types/root-no-effect.test.ts` pass; `bun run --cwd apps/sidecar typecheck` passes against the root `@openagent/ai` surface.
