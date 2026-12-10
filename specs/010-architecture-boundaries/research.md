# Phase 0 Research: Foundation 01 - Architecture Boundaries

**Feature**: `010-architecture-boundaries` | **Date**: 2026-12-10 | **Spec**: [spec.md](spec.md)

All decisions below were resolved from repository evidence. No decision required a live provider, Docker, network access, or a new runtime dependency.

---

## R-01 - Architecture enforcement location and execution strategy (OD-01)

**Decision**: Implement a standalone, typed enforcement module at `scripts/architecture/` with a single entry point `scripts/architecture/check.ts`, and chain it from the existing gate:

```json
"lint": "bun run scripts/lint.ts && bun run scripts/architecture/check.ts"
```

The checker uses the TypeScript compiler API (`typescript` is already a root `devDependency`, `^5.9.3`) and no other library.

**Rationale**:

- `scripts/lint.ts` is a single 229-line AST pass with per-file conventions (`no-any`, `no-var`, `astryx-*`, `no-silent-catch`). Cross-file graph analysis (resolution, cycles, configuration manifests) is a different concern with different inputs and a different failure model.
- A separate entry point is independently testable. `scripts/lint.ts` has no test suite today; adding graph rules there would make the highest-risk logic the least testable.
- `bun run lint` stays the one command contributors and future CI invoke, so no new gate is introduced for humans.
- Keeping the rules in TypeScript (not JSON/YAML-only) allows typed rule definitions and typed violation records.

**Alternatives considered and rejected**:

| Alternative | Why rejected |
|---|---|
| Extend `scripts/lint.ts` in place | Mixes per-file style checks with project-graph analysis; makes `lint.ts` ~700+ lines; no isolated test surface; a bug in graph resolution can break style linting. |
| `eslint` + `eslint-plugin-boundaries` | New dependency tree, untyped config, duplicate parser pipeline, and the repo has no ESLint configuration today. Constitution VI forbids speculative tooling. |
| `dependency-cruiser` | New dependency; its rule model cannot express ownership/contract/readiness rules, so a second system would still be required. |
| `madge` | Cycle detection only; adds a dependency for one of five rule groups. |
| `ts-morph` | Adds a dependency over the already-present compiler API. |
| Custom script using regex only | Cannot resolve re-exports, type-only imports, or extensions; produces false negatives and false positives. |

**Constraint check**: No new runtime or dev dependency. The check runs offline. Windows and POSIX are handled by normalizing separators before comparison and by resolving real paths through `node:path`.

---

## R-02 - Import and module resolution model

**Decision**: Resolve every module reference to a classified target before applying rules. Resolution covers:

| Reference form | Handling |
|---|---|
| `import ... from "./x.ts"` / `"../x.ts"` | Resolve against the importing file's directory using the candidate order `.ts`, `.tsx`, `/index.ts`, `/index.tsx`. If the resolved real path escapes the repository root, emit `ARCH-RESOLVE-ESCAPE` as a fatal violation. |
| `import type { ... } from "..."` | Same resolution, tagged `kind: "type-only"`. Type-only edges still create compile-time coupling and are violations when prohibited (spec edge case). |
| `export ... from "./x.ts"` (re-export) | Same resolution, tagged `kind: "re-export"`. A prohibited re-export is as harmful as a direct import. |
| `await import("./x.ts")` / `import("...")` | Detect `CallExpression` with `ImportKeyword`, string-literal argument. Tagged `kind: "dynamic"`. Non-literal specifiers are reported as `ARCH-DYNAMIC-UNRESOLVED` (fail closed, not skipped). |
| `require("...")` | Detected for completeness and reported under `esm-only`-adjacent architecture rule `ARCH-CJS-EDGE`; it is already a lint error, but the graph must not silently lose the edge. |
| `@openagent/ai`, `@openagent/ai/<entry>` | Resolve through `packages/ai/package.json` `exports`. Unknown subpath -> `ARCH-UNKNOWN-ENTRY`. `./internal` is classified `advanced-unstable`. |
| `@openagent/sidecar`, `@openagent/desktop` | Resolve from each workspace `package.json` `name`. |
| `node:*`, `bun:*`, bare `fs`/`path`/`child_process` | Classified as `platform`. |
| `react`, `react-dom`, `@tauri-apps/*`, `@astryxdesign/*`, `effect`, `@effect/*`, other bare specifiers | Classified as `external` with a normalized package id (scope preserved). |

**No path aliases exist today**: every `tsconfig.json` extends `tsconfig.base.json` (`moduleResolution: "bundler"`, `module: "ESNext"`) and declares no `paths`. The resolver therefore does not need alias support now, but `docs/architecture/layers.json` includes an empty `pathAliases` map so a future alias must be declared explicitly or resolution fails closed (`ARCH-UNKNOWN-ALIAS`).

**Evidence**: `tsconfig.base.json`, `packages/ai/tsconfig.json`, `apps/sidecar/tsconfig.json`, `apps/desktop/tsconfig.json`, `packages/ai/package.json` (`exports` has six entries).

---

## R-03 - Cycle detection algorithm

**Decision**: Build a directed graph of resolved edges within the repository and run Tarjan's strongly connected components (SCC) algorithm in `scripts/architecture/rules/cycles.ts`.

- Fatal (`ARCH-CYCLE-CROSS-BOUNDARY`) when an SCC with more than one node, or a self-loop, contains nodes from more than one layer **or** more than one workspace package.
- Advisory (`ARCH-CYCLE-INTRA-LAYER`) for cycles entirely inside one layer. They are printed with their path but do not fail the gate, because the specification's requirement is "no circular cross-boundary dependencies" (FR-004) and hard-failing on pre-existing intra-layer cycles would be an unplanned behavior change.
- The reported path is the deterministic shortest cycle inside the SCC (sorted node order, then BFS from the lexicographically smallest node).

**Rationale**: Tarjan is linear, dependency-free, and reports every SCC in one pass. An advisory/fatal split prevents the check from inventing a new blocker the specification did not authorize while still reporting the evidence.

**Alternatives considered**: DFS back-edge detection (reports only the first cycle, order-dependent); `madge` (dependency); topological sort (does not enumerate cycles).

---

## R-04 - Canonical architecture configuration and ownership registry

**Decision**: Machine-checkable canonical data lives in three versioned JSON documents, with one human narrative that references them:

| Artifact | Contents | Validated by |
|---|---|---|
| `docs/architecture/layers.json` | Layer IDs, workspace members, source roots, permitted dependency edges (`DEP-ALLOW-*`), prohibited edges (`DEP-DENY-*`), path alias map, cycle policy, readiness gate flags | `scripts/architecture/check.ts` |
| `docs/architecture/ownership.json` | Ordered array of ownership categories (one entry per responsibility/state category) | `scripts/architecture/rules/ownership.ts` |
| `docs/architecture/contracts.json` | Package entries with stability, HTTP routes, SSE event names, terminal statuses, error codes, IPC commands | `scripts/architecture/rules/contracts.ts` + `apps/sidecar/test/contract.test.ts` |
| `docs/architecture-boundaries.md` | Canonical narrative: layer map, rule catalog, ownership summary, decisions, deferred matrix, readiness gate | Reviewed; references the JSON as the single machine source |

**Why JSON and not a TypeScript module**: the data must be readable by the checker, by a future CLI client, and by documentation tooling without importing application code. JSON cannot execute, cannot create a dependency cycle, and is diff-reviewable. A TypeScript module would make the configuration part of the program under test.

**Why an array for ownership**: JSON objects silently collapse duplicate keys at parse time, which would hide the exact defect FR-018 requires to be detected. An array with a uniqueness check makes duplicates observable.

**Single-source rule (NFR-006)**: the narrative may summarize but must not restate rule tables as a second authority. `docs/architecture-boundaries.md` links to `layers.json` for exact rules. The existing `docs/frontend-architecture.md` (FE/AI catalog) remains untouched; ARCH IDs are added only to `docs/architecture-coverage.md`.

---

## R-05 - Client-agnostic application contract representation (OD-02)

**Decision**: Express the sidecar contract as a documented route/event inventory in `docs/architecture/contracts.json` plus `contracts/client-transport-contract.md`, and enforce it with two tests:

1. `apps/sidecar/test/contract.test.ts` builds `createSidecarApp` with in-memory fakes and asserts every documented route with the documented method is reachable (not `404 NOT_FOUND`) and that the documented auth/origin rules still reject unauthorised calls.
2. `scripts/architecture/rules/contracts.ts` compares `contracts.json` against `packages/ai/package.json` exports and against the Rust `#[tauri::command]` inventory. The desktop event mirror is covered by `apps/desktop/test/contract-drift.test.ts`, which extracts the agent event `type` literals and terminal statuses from `apps/sidecar/src/agent-types.ts` and `apps/desktop/src/types/sidecar.ts` and compares the sets.

**Rationale**: The contract already exists de facto in `apps/desktop/src/types/sidecar.ts` (248 lines) and in the route handlers, but it is not versioned or tested for drift. A documented route/event inventory is the minimum artifact a future CLI can consume without importing sidecar internals. Generating OpenAPI would add tooling and would not describe SSE frames or Tauri IPC; a shared types package is explicitly deferred (OD-04).

**Alternatives rejected**: shared `packages/contracts` (new package, forbidden by scope and a second consumer does not exist); schema generation (new dependency, no consumer); leaving desktop types as the only contract (violates FR-012 and hides drift).

**Evidence**: route literals in `apps/sidecar/src/server.ts` (`/health`, `/v1/chat/stream`), `apps/sidecar/src/agent-routes.ts` (`/v1/agent/run`, `/v1/agent/runs/:id/cancel`), `apps/sidecar/src/provider-routes.ts` (`/v1/providers*`, `/v1/plugins*`); the desktop client calls exactly these paths in `apps/desktop/src/transport/sidecar-client.ts`.

---

## R-06 - `@openagent/ai/internal` policy (OD-03)

**Decision**: **Keep** the `./internal` export, classify it as `advanced-unstable` in `contracts.json`, document it as unsupported for applications, and prohibit application/presentation consumption with `DEP-DENY-09`.

**Evidence**:

- `packages/ai/package.json` exports `./internal` -> `src/internal.ts`.
- `packages/ai/src/internal.ts` exports `RequestExecutor`, `makeRequestExecutorLayer`, `withMiddleware`, `withProviderOrigin`.
- Feature 001 explicitly approved this entry (`specs/001-core-ai-sdk/spec.md`, `tasks.md` T022, `contracts/internal-executor-api.md`).
- `docs/TARGET_API.md` documents `RequestExecutor` from `@openagent/ai/internal` as an advanced surface.
- No application or test currently imports `@openagent/ai/internal`; `@openagent/ai/effect` is the supported Effect surface.

**Why not remove it**: removing a published entry approved by Feature 001 is a breaking change outside this feature's additive-only mandate (FR-022) and would require an SDK major-version decision. It also does not improve enforcement: the risk is consumption by application code, which `DEP-DENY-09` detects directly.

**Why not gate it behind a package condition**: `exports` conditions still allow any consumer to select the condition; it adds configuration complexity without preventing the import. It would also make `@openagent/ai/effect`'s internal use harder to reason about.

**Relates to**: FR-007, FR-012, SC-003, SC-010.

---

## R-07 - Desktop mirrored transport types (OD-04)

**Decision**: Accept the existing duplication in `apps/desktop/src/types/sidecar.ts` and add a **drift test** rather than a shared package. Record the duplication in the ownership matrix as one contract with two renderings (sidecar producer, desktop consumer).

**Rationale**: A shared package is a new workspace member; the specification defers package extraction and the user instruction forbids creating packages. A drift test gives most of the safety at near-zero structural cost. The test is narrow: agent event discriminants, terminal statuses, and error shape keys.

**Revisit trigger**: a second non-desktop client (future CLI) is approved, or a third drift bug is found. Owner: sidecar maintainers.

---

## R-08 - Sandbox integration sequencing and readiness gate (OD-05)

**Decision**: Feature 010 does **not** wire `SandboxManager` into `AgentRunManager`. It:

1. fixes `SandboxManager`/`SandboxBackend` as the sole sandbox execution authority (documented + config-enforced);
2. traces and records the actual current execution path;
3. defines a fail-closed readiness gate in `docs/architecture/layers.json` (`readiness.realToolsEnabled: false`) that the architecture check enforces; and
4. assigns the wiring to the tool-execution foundation.

**Execution path trace (current, verified)**:

```text
POST /v1/agent/run
  -> handleAgentRoutes (apps/sidecar/src/agent-routes.ts:43)
  -> parseAgentRunPayload (apps/sidecar/src/validation.ts:271)
  -> AgentRunManager.startRun (apps/sidecar/src/agent-runtime.ts:191)
  -> client.stream(...) (agent-runtime.ts:310)
  -> Message.toolCalls(...) (agent-runtime.ts:392)
  -> validateAndExecuteToolCall (agent-runtime.ts:427 -> agent-tools.ts:241)
  -> tool.parseInput + tool.execute (agent-tools.ts:260-266)   <-- in-process, no sandbox
  -> SSE tool-result (agent-runtime.ts:438)
```

`SandboxManager` is imported only by `apps/sidecar/test/sandbox*.ts` and `apps/sidecar/test/support/fake-docker.ts`; `server.ts`, `agent-runtime.ts`, `agent-routes.ts`, and `main.ts` never import it. `buildAgentToolRegistry` (`server.ts:141`) registers only `fixtureEchoTool` behind `OPENAGENT_ENABLE_FIXTURE_TOOL=1`, plus caller-supplied `agentTools` (test seam).

**Readiness gate definition** (enforced statically, no runtime behavior change):

| Gate condition | Enforcement |
|---|---|
| `readiness.realToolsEnabled` is `false` | Config invariant. |
| Any registered tool identifier other than `fixtureEchoTool` exists in `apps/sidecar/src` | `ARCH-READINESS-REAL-TOOL` fatal: "real tool execution requires sandbox + permission integration". |
| A non-fixture tool exists while `SandboxManager` is not imported by the run composition (`server.ts` / `agent-runtime.ts`) | `ARCH-READINESS-SANDBOX-UNWIRED` fatal. |
| A module outside the sandbox modules imports `docker-sandbox-backend.ts` | `ARCH-SANDBOX-AUTHORITY` fatal unless listed as an approved composition seam. |
| Any module other than `tool-dispatch.ts` calls `HostAgentTool.execute` | `ARCH-TOOL-AUTHORITY` fatal. |

The gate is proven by a fixture that adds a fake `run_command` tool and must fail. The gate does not claim sandbox integration is complete.

**Rationale**: The user instruction forbids implementing sandbox integration here, and the specification records it as a hard dependency. A static readiness gate is the only mechanism that prevents a future real tool from shipping silently while preserving current runtime behavior.

**Revisit trigger**: first command-execution or file-editing tool. Owner: sandbox + sidecar maintainers.

---

## R-09 - Tool responsibility split (FR-010 alignment)

**Decision**: Perform a behavior-preserving split of `apps/sidecar/src/agent-tools.ts` into three modules:

| Module | Contents | May call `execute`? |
|---|---|---|
| `tool-registry.ts` | `HostAgentTool`, `HostAgentToolContext`, `AgentToolRegistry`, `AgentSdkToolDefinition` | No |
| `tool-policy.ts` | `authorizeToolCall(call, allowedToolNames)` -> allow/deny decision with reason | No |
| `tool-dispatch.ts` | `executeToolCall(call, registry, authorization, signal)`; JSON-integrity check, argument parsing, single `tool.execute` call site | Yes, exactly once |

`agent-runtime.ts`, `server.ts`, and `agent.test.ts` import from the new modules. `fixtureEchoTool` moves to `tool-fixture.ts` (or stays in `tool-registry.ts`; planning selects `tool-fixture.ts` to keep the registry generic). No route, event, payload, error code, or observable behavior changes; existing tests must pass unchanged except for import paths.

**Rationale**: FR-010 requires distinct responsibilities with defined seams; `validateAndExecuteToolCall` currently authorizes, validates, and executes in one function. The split creates a single call site the readiness rule can assert, without introducing an abstraction that has no current consumer.

**Alternatives rejected**: a full plugin/tool framework (speculative); a sandbox gateway interface with no implementation (placeholder module, forbidden); leaving the module intact and only documenting seams (not machine-checkable, fails FR-010).

---

## R-10 - Test execution strategy and baseline integrity

**Decision**: Change the root `test` script from a single-process `bun test` to deterministic per-workspace execution in separate processes, plus the architecture suite:

```json
"test": "bun run test:packages && bun run test:sidecar && bun run test:desktop && bun run test:architecture",
"test:packages": "bun run --cwd packages/ai test",
"test:sidecar": "bun run --cwd apps/sidecar test",
"test:desktop": "bun run --cwd apps/desktop test",
"test:architecture": "bun test scripts/architecture"
```

`bun test` at the root remains a diagnostic command and is not the gate.

**Rationale (measured)**:

| Command | Result (2026-12-10) |
|---|---|
| `packages/ai` `bun test` | 59 pass / 0 fail |
| `apps/sidecar` `bun test` | 63 pass / 0 fail |
| `apps/desktop` `bun test` | 22 pass / 15 fail |
| `apps/desktop` `bun test test/workbench-layout.test.tsx` | 7 pass / 0 fail |
| root `bun test` (run 1) | aborted at a provider UI failure with `memory allocation of 8589934592 bytes failed` |
| root `bun test` (run 2) | 135 pass / 24 fail across 34 files (132.76s) |

The aggregate run adds **9** desktop failures that do not occur when the same file is run in isolation (`workbench-layout.test.tsx` 7/7 isolated vs 4/7 aggregate, with duplicate `Settings`/`Navigation` element errors). This is cross-file DOM/global pollution, not an architecture regression. The 8 GiB failure is nondeterministic and appears when large failure DOM snapshots accumulate; the second aggregate run completed.

**Consequence**: Per-workspace execution gives stable attribution. The desktop suite remains red at 15 pre-existing failures until the in-progress Spec 009 UI work and its stale tests are reconciled; that reconciliation is a separate feature (`D-04`). Feature 010 must prove it adds zero new failures by comparing the failure-name list recorded in `evidence/baseline-failures.txt`.

**Alternatives rejected**: `bun test --bail` (hides later results); excluding desktop from `test` (waives failures, forbidden); increasing Bun's heap limit (masks the leak, does not fix isolation); `--parallel`/`--isolate` flags alone (do not explain the 15 UI-drift failures and leave attribution ambiguous).

---

## R-11 - Documentation integrity remediation

**Decision**:

1. Add `specs/README.md` as the canonical specification index, recording the historical anomaly: two `005-*` directories (`005-chat-auth-hardening` added in `ff045d5`, `005-swiss-workbench-ui` added in `ac10519`) and the absence of an original `006-*` directory even though Feature 006 (agent runtime) was implemented in `dc7f1e6` and is referenced by `apps/sidecar/src/agent-routes.ts:41` and `apps/sidecar/test/agent.test.ts:157`.
2. Add `specs/006-agent-runtime/README.md` marked **"Reconstructed historical record - not an original specification"**, listing the implementation commit, the test file, and the routes it delivered. This restores numbering coherence without fabricating requirements or rewriting history.
3. Do **not** rename the two `005-*` directories: links in `docs/architecture-coverage.md`, `docs/frontend-architecture.md`, and prior specs are relative and would break; renaming would also rewrite accepted history.
4. Record `docs/TARGET_API.md` as a **target/aspirational** document, not the current SDK contract. It references `@openagent/ai/experimental` and `@openagent/ai/apis`-era APIs that `packages/ai/package.json` does not export. `contracts.json` is derived from `package.json`, never from `TARGET_API.md`.

**Rationale**: Preserve history, correct the record, and prevent the next feature from resolving traceability from a stale target document.

---

## R-12 - Public interface classification

**Decision**: Classify `packages/ai` entries as:

| Entry | Stability | Consumer |
|---|---|---|
| `@openagent/ai` | stable | sidecar, future clients |
| `@openagent/ai/effect` | stable | Effect consumers, SDK internals |
| `@openagent/ai/testing` | stable (test-only) | SDK and sidecar tests |
| `@openagent/ai/apis` | stable | provider/API authors |
| `@openagent/ai/providers` | stable | sidecar provider registry, model resolver |
| `@openagent/ai/internal` | advanced / unsupported for applications | SDK Effect surface only; prohibited in `apps/sidecar/src` and `apps/desktop/src` |

`apps/sidecar` has **no** `exports` field and is an application, not a library: its public contract is HTTP/SSE, documented in `contracts/client-transport-contract.md`. This is recorded as a decision, not a defect to fix in 010 (adding `exports` would change how tests import `../src/*`).

**Evidence**: `packages/ai/package.json`; `apps/sidecar/package.json` (name, dependencies, no `exports`); sidecar test imports use `../src/*`, which internal module boundaries allow.
