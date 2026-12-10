---

description: "Task list for Foundation 01 — Project Architecture and Layer Boundaries"
---

# Tasks: Foundation 01 — Project Architecture and Layer Boundaries

**Feature**: `specs/010-architecture-boundaries` | **Branch**: `010-architecture-boundaries` (not yet created; work currently on `main` at `866a590` with a dirty tree) | **Plan**: [plan.md](plan.md) | **Spec**: [spec.md](spec.md)

**Input**: Design documents from `specs/010-architecture-boundaries/`

**Prerequisites**: `plan.md` (required), `spec.md` (required), `research.md`, `data-model.md`, `contracts/`, `adr/`, `quickstart.md`, `evidence/baseline-failures.txt`

**Tests & Verification**: Automated tests are **MANDATORY** for every applicable requirement (Constitution Core VII, Frontend Principle IX). The 19 fixture cases in `contracts/architecture-rules.md` §7, the two contract tests, and the independent baseline comparisons are required deliverables, not optional extras. Generic "add tests if needed" phrasing does not apply.

**Organization**: Tasks are grouped by user story (US1–US5 from `spec.md` §3) to enable independent implementation and verification. Phase 1 executes plan Step 1 and Step 2; Phase 2 executes plan Step 3; Phases 3–7 deliver plan Step 5 rule by rule with each rule's Step 6 fixture cases attached; Phase 8 executes plan Steps 6–8 as cross-cutting regression, documentation, and readiness.

## Format: `[ID] [P?] [Story?] Description`

- **[P]**: Can run in parallel (different files, no dependency on another incomplete task in the same batch)
- **[Story]**: `US1`–`US5`, required only for user-story phases
- Every task names exact repository-relative file paths and carries `deps:`, `verify:`, and `done:` so it is executable without extra context

## Path Conventions

- **Architecture tooling**: `scripts/architecture/`, `scripts/architecture/rules/`, `scripts/architecture/testing/`
- **AI SDK**: `packages/ai/src/`, `packages/ai/test/`
- **Sidecar Runtime**: `apps/sidecar/src/`, `apps/sidecar/test/`
- **Desktop Presentation**: `apps/desktop/src/`, `apps/desktop/test/`
- **Desktop Native Shell**: `apps/desktop/src-tauri/src/`
- **Governance data**: `docs/architecture/`, `docs/architecture-boundaries.md`, `docs/architecture-coverage.md`
- **Evidence**: `specs/010-architecture-boundaries/evidence/`

## Scope Guard (applies to every task)

Never create `apps/cli`, `packages/tools`, `packages/sandbox`, a real tool, a permission engine, a workspace runtime, session/checkpoint persistence, hosted CI configuration, or a new dependency. Never wire `SandboxManager` into the run composition. Never edit `apps/desktop/src/**`, `apps/desktop/test/workbench-layout.test.tsx`, `apps/desktop/test/agent-run.test.tsx`, `apps/desktop/test/chat-session.test.tsx`, `apps/desktop/test/chat-streaming.test.tsx`, `apps/desktop/test/provider-ui.test.tsx`, `apps/desktop/src-tauri/**`, `packages/ai/package.json`, `packages/ai/src/**`, `.specify/**`, or the rule semantics of `scripts/lint.ts`. Never reset, clean, stash, checkout, or discard the 73 uncommitted paths that carry in-progress Feature 009 work.

---

## Phase 1: Setup & Pre-Implementation Governance

**Purpose**: Plan Step 1 (baseline verification) and Step 2 (decision resolution). No user-story work may begin until this phase completes.

**⚠️ CRITICAL**: Every later regression claim is diffed against the evidence produced here.

**Evidence record layout** — `specs/010-architecture-boundaries/evidence/baseline-failures.txt` already contains §1–§6 (gates, suites, desktop failure names, aggregate diagnostic, observed anomalies, re-capture recipe). Implementation appends the remaining sections; every task below cites the section it writes, and no task may renumber a section already present:

| Section | Content | Written by |
|---|---|---|
| §1–§3 | Gates, suites, 15 desktop failure names | T002, T003, T004 |
| §4 | Aggregate diagnostic (abort / 135-24) | T005 |
| §5 | Pre-existing record anomalies | unchanged |
| §6 | Re-capture recipe | unchanged |
| §7 | Scope and ADR confirmation | T007 |
| §8 | Clean-tree gate counts and checker performance | T024, T025 |
| §9 | Execution-authority scan results | T037 |
| §10 | Reporting and skipped-target sample output | T051 |
| §11 | Independent gate/suite closeout results, appended by each of T052–T060 | T053, T054, T060 (explicit) and the remaining Phase 8 verification tasks |
| §12 | Open items and deferred dependencies | T067 |

- [x] T001 Verify repository state and protect unrelated work by running `git rev-parse --short HEAD`, `git branch --show-current`, `git status --porcelain`, and reading `.specify/feature.json` — deps: none; verify: recorded output in `specs/010-architecture-boundaries/evidence/baseline-failures.txt` header satisfies `data-model.md` `BaselineRecord.capturedAt` and `BaselineRecord.revision` (revision, branch, dirty path count) and names the in-progress Feature 009 paths (`apps/desktop/src/**`, `apps/desktop/test/workbench-layout.test.tsx`); done: evidence header records revision + dirty marker and no `git reset`, `clean`, `stash`, or `checkout` was executed.
- [x] T002 Re-capture the gate baseline at the current revision into `specs/010-architecture-boundaries/evidence/baseline-failures.txt` §1 by running `bun run typecheck`, `bun run lint`, and `bun run build:types` — deps: T001; verify: each command's exit code recorded (`0`, `0`, `0`; lint reports 122 files at the recorded revision); done: exit codes verified (typecheck 0/0/0 across 3 workspaces, lint 0 with 122 files, build:types 0); baseline matches recorded revision.
- [x] T003 Capture the per-workspace suite baseline into `evidence/baseline-failures.txt` §2 by running `bun run --cwd packages/ai test`, `bun run --cwd apps/sidecar test`, and `bun run --cwd apps/desktop test` — deps: T001; verify: `packages/ai` 59 pass / 0 fail, `apps/sidecar` 63 pass / 0 fail, `apps/desktop` 22 pass / 15 fail; done: counts verified (packages/ai 59/0 exit 0, apps/sidecar 63/0 exit 0, apps/desktop 22/15 exit 1 pre-existing).
- [x] T004 Capture exact desktop failure identities into `evidence/baseline-failures.txt` §3 by running the desktop suite with `--reporter=junit` into a temp file, extracting `file`, `testName`, `errorClass`, and first message line for each failure, and running `bun run --cwd apps/desktop test test/workbench-layout.test.tsx` in isolation — deps: T003; verify: exactly 15 failure records across `test/agent-run.test.tsx` (5), `test/chat-session.test.tsx` (1), `test/chat-streaming.test.tsx` (3), `test/provider-ui.test.tsx` (6), and `workbench-layout.test.tsx` 7/7 isolated; done: 15 failures confirmed (agent-run 5, chat-session 1, chat-streaming 3, provider-ui 6), isolated workbench-layout exits 0 (7/7) proving order dependence.
- [x] T005 Record the aggregate-run diagnostic status in `evidence/baseline-failures.txt` §4 by running root `bun test` at most twice and recording each outcome as `data-model.md` `BaselineRecord.note` — deps: T004; verify: outcomes recorded as "8/16 GiB allocation abort" and/or "135 pass / 24 fail, 159 tests, 34 files", with the 9 aggregate-only failures listed (`workbench-layout` 7/7 isolated vs 4/7 aggregate, duplicate `Settings`/`Navigation` region nodes); done: observed "memory allocation of 8589934592 bytes failed" (8 GiB abort, exit -1073740791) — matches the recorded diagnostic baseline; aggregate run documented as a diagnostic with pre-existing failures, not as a gate and not as a pass.
- [x] T006 Prove implementation will not overwrite unrelated work by diffing the planned write set against `git status --porcelain`, using the "New files", "Modified files", "New files from the seam split", and "Deleted file" lists in [plan.md](plan.md) §Project Structure — deps: T001; verify: no planned modified or deleted path appears in the dirty set except the three `apps/sidecar` import-only files and `package.json`, and `apps/desktop/src/**` / existing desktop test files are absent from the write set; done: collision list recorded = `package.json` (planned edit, allowed) and `docs/architecture-coverage.md` (pre-existing 009/010 matrix planning artifact; T062 updates only the 010 verification columns per the Scope Conflict Resolutions table); `apps/desktop/src/**` absent from the write set.
- [x] T007 Confirm the approved scope and resolved decisions by re-reading `adr/0001-enforcement-location.md` … `adr/0005-sandbox-sequencing.md`, `plan.md` §Deferred Scope, and `spec.md` §6 — deps: T006; verify: a recorded confirmation states OD-01 checker location, OD-02 documented contract, OD-03 `./internal` retained + prohibited in apps, OD-04 mirrored types + drift test, OD-05 static readiness gate with sandbox wiring deferred; done: confirmation recorded in `evidence/baseline-failures.txt` §7 (line 110) and no specification amendment is required.
- [x] T008 Create the checker project skeleton and `tsconfig.scripts.json` (strict, `noEmit`, includes `scripts/**/*.ts`, extends `tsconfig.base.json`), add the scripts project to the root `typecheck` script in `package.json`, and create placeholder modules `scripts/architecture/{check,config,resolve,graph,report}.ts` — deps: T007; verify: `bun run typecheck` exits 0 and confirms `scripts/lint.ts` (207 lines) already typechecks under the extended project; done: `bunx tsc -p tsconfig.scripts.json` included in root typecheck; full typecheck exits 0; checker CLI runs in human and `--json` modes.

**Checkpoint**: Baseline is attributable and the gate extension is proven non-breaking. Step 1 and Step 2 of the plan are complete.

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Plan Step 3 — the three governance JSON authorities, the checker core (config/resolve/graph/report/pipeline), and the canonical narrative. Every user story consumes these.

**⚠️ CRITICAL**: No user-story phase may begin until T009–T017 complete.

- [ ] T009 [P] Author `docs/architecture/layers.json` with the four layers (`ai`, `sidecar`, `presentation`, `native-shell`), all 14 dependency rules (5 `DEP-ALLOW-*`, 9 `DEP-DENY-*`) with `rationale` + `enforcement`, `pathAliases: {}`, the fixed `cyclePolicy`, the fail-closed `readiness` block (`realToolsEnabled: false`, `sandboxIntegrated: false`, `permissionEnginePresent: false`, `fixtureToolsAllowed: true`, `requiredBeforeRealTools`), and an empty `ignoredPaths` — deps: T008; verify: JSON parses and every field satisfies `data-model.md` `LayersConfig.schemaVersion`, `LayersConfig.layers`, `LayersConfig.dependencyRules`, `LayersConfig.pathAliases`, `LayersConfig.cyclePolicy`, `LayersConfig.readiness`, `LayersConfig.ignoredPaths`, `Layer.id`, `Layer.displayName`, `Layer.members`, `Layer.sourceRoots`, `Layer.manifestPaths`, `Layer.optional`, `DependencyRule.id` (`^DEP-(ALLOW|DENY)-\d{2}$`), `DependencyRule.from`, `DependencyRule.targets`, `DependencyRule.kind`, `DependencyRule.rationale`, `DependencyRule.enforcement`, `DependencyRule.exceptions`, `ReadinessGate.realToolsEnabled`, `ReadinessGate.requiredBeforeRealTools`, `ReadinessGate.owner`, `ReadinessGate.reviewTrigger`; done: `apps/desktop/src-tauri` is the only nested member, `apps/cli` is the only `optional: true` member and is absent, and every rule ID from `spec.md` §1.5 exists.
- [ ] T010 [P] Author `docs/architecture/ownership.json` with all 18 required categories in an array, pre-split owner modules (`tool-registration` → `apps/sidecar/src/agent-tools.ts` with `AgentToolRegistry`, `tool-dispatch` → same module, `permission-decisions` → same module), `persistence`, `consumerContract`, `status`, `evidence`, and `deferred` obligations for the five deferred categories — deps: T008; verify: fields satisfy `data-model.md` `OwnershipRegistry.schemaVersion`, `OwnershipRegistry.categories` (array, not object), `OwnershipRegistry.requiredCategoryIds`, `OwnershipCategory.id` (kebab-case, unique), `OwnershipCategory.displayName`, `OwnershipCategory.ownerModule`, `OwnershipCategory.ownerSymbol`, `OwnershipCategory.ownerLayer`, `OwnershipCategory.persistence` (`future:*` only for deferred), `OwnershipCategory.consumerContract`, `OwnershipCategory.status` (`implemented|partial|missing|deferred`), `OwnershipCategory.evidence`, `OwnershipCategory.deferred`, `DeferredObligation.reason`, `DeferredObligation.accountableOwner`, `DeferredObligation.reviewTrigger`, `DeferredObligation.targetFoundation`; done: 18 IDs appear exactly once, every `implemented`/`partial` entry has a resolving evidence path, and every `missing`/`deferred` entry has a complete `deferred` block.
- [ ] T011 [P] Author `docs/architecture/contracts.json` with `schemaVersion: 1`, the 6 `packages/ai` entries derived from `packages/ai/package.json` (`./internal` = `advanced-unstable`, consumers `["ai"]`), all 18 HTTP routes with method/path/auth/responseKind/errorCodes, the 12 agent SSE event names, the 5 terminal statuses, the documented error codes, and the 4 IPC commands — deps: T008; verify: fields satisfy `data-model.md` `ContractInventory.schemaVersion`, `ContractInventory.packageEntries`, `ContractInventory.routes`, `ContractInventory.sseEvents`, `ContractInventory.terminalStatuses`, `ContractInventory.errorCodes`, `ContractInventory.ipcCommands`, `PackageEntry.specifier`, `PackageEntry.target`, `PackageEntry.stability`, `PackageEntry.consumers`, `HttpRoute.method`, `HttpRoute.pathTemplate`, `HttpRoute.auth`, `HttpRoute.responseKind`, `HttpRoute.sseEvents`, `HttpRoute.errorCodes`, `IpcCommand.name`, `IpcCommand.direction`, `IpcCommand.purpose`, `IpcCommand.allowedPayload`, and `TerminalStatus` (`completed`, `max_turns`, `timeout`, `cancelled`, `error`); done: entry set equals the manifest, `(method, pathTemplate)` pairs are unique, `/health` is recorded as bearer-authenticated, and `docs/TARGET_API.md` was not used as a source.
- [ ] T012 Implement `scripts/architecture/config.ts` to load the three governance JSON files, validate `schemaVersion`, resolve members from the root `workspaces` globs, reject overlapping source roots, and emit fatal `ARCH-UNCLASSIFIED-MEMBER`, `ARCH-MISSING-MEMBER`, `ARCH-OVERLAPPING-ROOT`, plus `ARCH-UNKNOWN-ALIAS` for undeclared aliases — deps: T009, T010, T011; verify: `bun run typecheck` exits 0 and a corrupted copy of each file produces the matching fatal code; done: an unreadable file, unknown `schemaVersion`, or unmapped member fails closed and is never silently skipped.
- [ ] T013 [P] Implement `scripts/architecture/resolve.ts` to turn each specifier into a `ClassifiedTarget`, covering named imports, `import type`, `export … from` re-exports, literal `await import()`, and `require`, resolving relative paths to real repository paths and classifying workspace entries by their `package.json` `exports` — deps: T012; verify: fields satisfy `data-model.md` `ImportEdge.fromFile`, `ImportEdge.fromLayer`, `ImportEdge.specifier`, `ImportEdge.kind` (`import|type-only|re-export|dynamic|require`), `ImportEdge.line`, `ImportEdge.toTarget`, `ImportEdge.resolution` (`resolved|external|unresolved`) and `ClassifiedTarget` variants (`layer`, `external`, `platform`, `entry`, `unknown`); done: unresolved relative/workspace specifiers produce `ARCH-UNRESOLVED-IMPORT`, repository escapes produce `ARCH-RESOLVE-ESCAPE`, non-literal dynamic imports produce `ARCH-DYNAMIC-UNRESOLVED`, and `require` produces `ARCH-CJS-EDGE`.
- [ ] T014 [P] Implement `scripts/architecture/graph.ts` with iterative Tarjan SCC over `ImportEdge[]` and deterministic shortest-path cycle reporting, fatal for `cross-layer`/`cross-package` scopes and advisory for `intra-layer` per `cyclePolicy` — deps: T012; verify: a synthetic 3-node cross-package cycle yields `ARCH-CYCLE-CROSS-BOUNDARY` with the ordered path, and an intra-layer cycle yields `ARCH-CYCLE-INTRA-LAYER` at `advisory` severity with exit 0; done: SCC traversal is iterative (no recursion depth risk) and output ordering is stable across repeated runs.
- [ ] T015 [P] Implement `scripts/architecture/report.ts` producing `ArchitectureViolation` and `CheckReport` with fatal-then-advisory sorting by `file`, `line`, `ruleId`, human output in the contract's `<file>:<line> [<ruleId>] <message>` form, `--json` output, printed `skippedTargets`, `exceptionsApplied`, `counts`, `durationMs`, and `exitCode: 0|1` — deps: T012; verify: fields satisfy `data-model.md` `ArchitectureViolation.ruleId`, `ArchitectureViolation.severity`, `ArchitectureViolation.file`, `ArchitectureViolation.line`, `ArchitectureViolation.edge`, `ArchitectureViolation.message`, `ArchitectureViolation.remediation` and `CheckReport.violations`, `CheckReport.skippedTargets`, `CheckReport.exceptionsApplied`, `CheckReport.counts`, `CheckReport.durationMs`, `CheckReport.exitCode`; done: no anonymous violation is representable, and identical inputs produce byte-identical output.
- [ ] T016 Implement `scripts/architecture/check.ts` as the CLI entry (`[--json] [--root <path>]`) wiring enumerate → resolve → classify → assert rules → detect cycles → validate governance → emit report — deps: T012, T013, T014, T015; verify: `bun run scripts/architecture/check.ts` prints `filesAnalyzed`, `edgesAnalyzed`, `cycles`, `durationMs` and exits 0 on the clean tree; `--root` analyzes an alternate checkout; done: no network, credential, Docker, or running-sidecar dependency exists.
- [ ] T017 Author `docs/architecture-boundaries.md` as the single canonical narrative: layer table, 14 dependency rules with rationale, ownership categories, export policy, client contract summary, readiness gate, and deferred capabilities — deps: T009, T010, T011; verify: every rule, category, and decision references its canonical JSON authority and no rule text is duplicated with a conflicting variant; done: the document names exactly one canonical location per rule/category/decision per NFR-006.

**Checkpoint**: Governance data and checker core exist and the clean tree exits 0. Foundation ready — user-story phases may begin.

---

## Phase 3: User Story 1 — A Contributor Can Verify Layering Without Reading Every Module (Priority: P1) 🎯 MVP

**Goal**: A contributor runs the normal gates and gets a pass/fail layering verdict that matches `layers.json`, with cycles and prohibited edges reported actionably.

**Independent Test**: Inject a representative prohibited import into a scratch copy, run the gate, and confirm non-zero exit with rule ID, `file:line`, edge, and remediation; run the same gate on the unmodified tree and confirm exit 0 within budget.

### Implementation

- [ ] T018 [US1] Implement `scripts/architecture/rules/dependencies.ts` asserting the permitted edges (`DEP-ALLOW-01` ai has no `workspace:*`; `DEP-ALLOW-02` sidecar workspace deps ⊆ `{@openagent/ai}`; `DEP-ALLOW-03` desktop has no workspace dep and only approved externals) and the fatal edges `DEP-DENY-01`, `DEP-DENY-02`, `DEP-DENY-03`, `DEP-DENY-04`, `DEP-DENY-09`, plus `ARCH-MANIFEST-EDGE` for manifest edges outside a layer allowlist — deps: T016; verify: each rule ID appears in output only when violated, and a clean tree produces none; done: manifest assertions and import-edge assertions are both implemented, not just unopposed edges.
- [ ] T019 [US1] Wire cycle evaluation into `scripts/architecture/check.ts` so `DEP-DENY-08`/`ARCH-CYCLE-CROSS-BOUNDARY` fail the gate with the path and `ARCH-CYCLE-INTRA-LAYER` stays advisory — deps: T018; verify: a cross-package cycle exits 1 and an intra-layer cycle exits 0; done: cycle severity follows `cyclePolicy` exactly and is not hard-coded per test.
- [ ] T020 [US1] Create `scripts/architecture/testing/build-fixture.ts` (synthesizes temporary repository trees with manifests, governance JSON, and source files) and `scripts/architecture/architecture.test.ts` (harness that runs the checker against a fixture root and asserts rule IDs, severities, exit codes, and record fields) — deps: T016; verify: `bun test scripts/architecture` runs and reports 0 tests failing on the harness baseline case; done: fixtures are generated in an OS temp directory and no violating source is ever committed to the real tree.
- [ ] T021 [US1] Add fixture cases to `scripts/architecture/architecture.test.ts` for the layering obligations: clean fixture tree (exit 0, zero fatal), prohibited named import (`DEP-DENY-04` with `file:line`), prohibited type-only import (same rule, `kind: "type-only"`), prohibited re-export (`kind: "re-export"`), prohibited dynamic import (`kind: "dynamic"`), and relative path crossing layers (same rule after resolution) — deps: T020; verify: `bun test scripts/architecture` passes all six cases; done: each case asserts the exact rule ID and the `kind` value, and the clean case asserts `fatal: 0`.
- [ ] T022 [US1] Add fixture cases for `ARCH-CYCLE-CROSS-BOUNDARY` with path, `ARCH-CYCLE-INTRA-LAYER` advisory, `ARCH-UNCLASSIFIED-MEMBER`, and the missing optional `apps/cli` case (exit 0 with a printed `skippedTargets` entry) — deps: T021; verify: all four assertions pass and the missing-optional case never disappears from output; done: the optional-member case proves "absent but declared" is distinct from "absent and silent".
- [ ] T023 [US1] Integrate the checker into the existing gates in `package.json`: `lint` becomes `bun run scripts/lint.ts && bun run scripts/architecture/check.ts`, `test` becomes `test:packages && test:sidecar && test:desktop && test:architecture` with the four sub-scripts from `research.md` R-10, and confirm no existing suite is dropped from the enumeration — deps: T022; verify: `bun run lint` runs both checks and exits 0; `bun run test` executes all four sub-scripts; done: exactly the same four workspaces/arch suites run as before plus the architecture suite, and `bun test` at the root stays an undocumented gate-free diagnostic.
- [ ] T024 [US1] Verify the clean-tree gate: `bun run scripts/architecture/check.ts` and `--json` both exit 0 with `fatal: 0`, `advisory: 0`, `cycles: 0`, printed `skippedTargets`, and a recorded `filesAnalyzed`/`edgesAnalyzed` — deps: T023; verify: exit codes and counts recorded in `evidence/baseline-failures.txt` §8; done: SC-001 evidence is recorded against the current revision.
- [ ] T025 [US1] Measure and record checker performance against NFR-002/SC-009 in `specs/010-architecture-boundaries/evidence/baseline-failures.txt` §8 — deps: T024; verify: `durationMs <= 60000`, and total `bun run lint` wall time `<= 2x` the T002 baseline; done: both measurements are recorded with command and revision; a miss is recorded as open, not rounded away.

**Checkpoint**: US1 is independently verifiable — clean tree passes, every listed violation fails actionably, and performance is measured.

---

## Phase 4: User Story 2 — The Sidecar Remains the Only Place Where Work Happens (Priority: P1)

**Goal**: No presentation or native-shell path can execute AI, tools, an agent loop, filesystem operations, or sandbox commands; tool definition/dispatch/policy/sandbox become distinct seams inside the sidecar.

**Independent Test**: Static inspection plus fixtures prove `apps/desktop` and `src-tauri` contain no AI imports, no execution loops, no direct filesystem/shell use, and that all network/IPC calls originate in the two designated transport modules; sidecar behavior is byte-identical.

### Implementation — responsibility separation (plan Step 4)

- [ ] T026 [P] [US2] Create `apps/sidecar/src/tool-registry.ts` holding `HostAgentTool`, the tool context type, `AgentToolRegistry`, and the SDK tool adapter currently in `apps/sidecar/src/agent-tools.ts` — deps: T017; verify: `bun run --cwd apps/sidecar typecheck` exits 0; done: the module exports exactly the symbols `agent-tools.ts` exported for registry concerns, with no duplicated logic left behind.
- [ ] T027 [P] [US2] Create `apps/sidecar/src/tool-policy.ts` with `authorizeToolCall` returning an allow/deny decision plus reason and performing no execution — deps: T017; verify: the module contains no `.execute(` call and no imports of `tool-registry`/`tool-dispatch`; done: the decision seam is importable and side-effect free.
- [ ] T028 [P] [US2] Create `apps/sidecar/src/tool-dispatch.ts` with `executeToolCall` performing JSON integrity checks, `parseInput`, the single `tool.execute` call site, and unchanged error mapping — deps: T026, T027; verify: `rg -n '\.execute\(' apps/sidecar/src` returns exactly one hit, in `tool-dispatch.ts`; done: the only execution entry is the authorized dispatch path.
- [ ] T029 [P] [US2] Create `apps/sidecar/src/tool-fixture.ts` with `fixtureEchoTool` and its `OPENAGENT_ENABLE_FIXTURE_TOOL` registration helper preserved verbatim in behavior — deps: T026; verify: fixture tool test expectations in `apps/sidecar/test/agent.test.ts` still describe the same payloads; done: no fixture behavior, payload, or error string changed.
- [ ] T030 [US2] Re-point every production consumer and delete the original module: edit only import paths in `apps/sidecar/src/agent-runtime.ts`, `apps/sidecar/src/server.ts`, and `apps/sidecar/test/agent.test.ts`, then delete `apps/sidecar/src/agent-tools.ts` — deps: T026, T027, T028, T029; verify: `rg -n 'agent-tools' apps packages` returns no hits and `git diff --stat` for those three files shows import-line changes only; done: exactly three consumer files changed, the old module is gone, and no behavior line was touched.
- [ ] T031 [US2] Re-point the three ownership categories in `docs/architecture/ownership.json` (`tool-registration` → `apps/sidecar/src/tool-registry.ts`, `tool-dispatch` → `apps/sidecar/src/tool-dispatch.ts`, `permission-decisions` → `apps/sidecar/src/tool-policy.ts`) with matching `ownerSymbol` values — deps: T030; verify: `bun run scripts/architecture/check.ts` still exits 0 and every `ownerModule` resolves; done: registry and code agree in the same change that created the modules.
- [ ] T032 [US2] Verify the split is behavior-preserving: `bun run --cwd apps/sidecar typecheck`, `bun run --cwd apps/sidecar test`, and a diff of the route/event contract against `docs/architecture/contracts.json` — deps: T030, T031; verify: 63/63 pass, exit 0, and zero differences in routes, payloads, SSE names, terminal statuses, and error codes; done: SC-007 sidecar evidence recorded; a changed assertion or a shifted baseline is treated as a defect.

### Implementation — execution-authority enforcement

- [ ] T033 [P] [US2] Add fixtures for `DEP-DENY-04` and `DEP-DENY-09` to `scripts/architecture/architecture.test.ts`: desktop importing `@openagent/ai` (any entry) and `apps/sidecar/src/agent-runtime.ts`, and `@openagent/ai/internal` imported from sidecar — deps: T022, T018; verify: each case reports the exact rule ID with the resolved target; done: the internal-entry case proves `advanced-unstable` classification is enforced, not just documented.
- [ ] T034 [P] [US2] Implement `DEP-DENY-05`, `DEP-DENY-06`, and `DEP-ALLOW-04` in `scripts/architecture/rules/dependencies.ts` (AST scans for `node:fs`/`node:child_process`/`bun:*` in `apps/desktop/src`, for `fetch(`/`invoke(` outside `apps/desktop/src/transport/sidecar-client.ts`/`transport/tauri-ipc.ts`, and for any second transport module per channel) and add their fixtures to `scripts/architecture/architecture.test.ts` — deps: T022, T018; verify: all three fixtures fail with the exact rule ID and remediation while the clean tree reports none; done: the `bypass-off-transport-fetch` fixture named in `quickstart.md` §5 implements the DEP-DENY-06 off-transport `fetch` case and matches `DEP-ALLOW-04` single-transport semantics.
- [ ] T035 [P] [US2] Implement `DEP-DENY-07` and `DEP-ALLOW-05` verification in `scripts/architecture/rules/dependencies.ts`: Rust `#[tauri::command]` inventory diff against `contracts.json` plus a crate/symbol scan for provider clients, container APIs, and agent/tool/sandbox logic, with `supervisor.rs` and `browser.rs` allowlisted for child-process spawning — deps: T018; verify: the four documented commands pass the inventory check and a fixture adding a `bollard` container call or an extra `#[tauri::command]` fails; done: the allowlist is path-scoped with a printed reason and no blanket process-spawn ban exists.
- [ ] T036 [US2] Implement the tool/sandbox authority checks (`ARCH-TOOL-AUTHORITY`, `ARCH-SANDBOX-AUTHORITY`) in `scripts/architecture/rules/readiness.ts` and add their fixture: `.execute(` reachable outside `tool-dispatch.ts`, and `docker-sandbox-backend.ts` imported outside the approved composition seam — deps: T032, T035; verify: both fixtures fail fatally and the clean tree reports none; done: authority is statically enforced at the single-seam level defined by `data-model.md` §8.
- [ ] T037 [US2] Verify the clean-tree execution-authority result: run the checker and record zero `@openagent/ai`, sidecar-source, filesystem, shell, off-transport network, and IPC-inventory violations in `apps/desktop`/`src-tauri` against the current revision — deps: T036; verify: counts recorded in `evidence/baseline-failures.txt` §9 with the revision; done: SC-004/SC-010 evidence recorded; desktop UI and existing tests remain unmodified (`git status --porcelain -- apps/desktop` shows no new modifications).

**Checkpoint**: US2 is independently verifiable — the sidecar keeps sole execution authority, seams are distinct, and sidecar behavior is unchanged.

---

## Phase 5: User Story 3 — Every Responsibility and State Category Has One Named Owner (Priority: P2)

**Goal**: A maintainer or agent finds exactly one owner for a run, session, sandbox container, provider record, secret, checkpoint, or transcript, and duplicates fail the gate.

**Independent Test**: Read the registry and confirm every category resolves to exactly one existing module; corrupt a copy (duplicate ID, missing trigger, missing module) and confirm each failure code.

### Implementation

- [ ] T038 [US3] Implement `scripts/architecture/rules/ownership.ts` with all six checks: `ARCH-OWNERSHIP-MISSING`, `ARCH-OWNERSHIP-DUPLICATE`, `ARCH-OWNERSHIP-UNKNOWN-MODULE`, `ARCH-OWNERSHIP-LAYER-MISMATCH`, `ARCH-OWNERSHIP-DEFERRED-INCOMPLETE`, `ARCH-OWNERSHIP-EVIDENCE-MISSING` — deps: T016; verify: each code has a distinct message that names the offending category and, for duplicates, both entries; done: the check validates module existence, layer agreement, `ownerSymbol` presence in the module, evidence existence, and deferral completeness per `data-model.md` §3.3 validation outcomes.
- [ ] T039 [US3] Add ownership fixture cases to `scripts/architecture/architecture.test.ts`: duplicate category ID, missing required ID, unknown `ownerModule`, layer mismatch, deferred category without `reviewTrigger`, and `implemented` category without evidence — deps: T038, T020; verify: all six cases assert their exact code and severity; done: each fixture also asserts the clean registry yields none of the six.
- [ ] T040 [US3] Verify registry completeness and deferral accounting: run the checker on the real `docs/architecture/ownership.json` and audit the five deferred capabilities (harness orchestration, permission decisions, workspace runtime, session lifecycle, checkpoint coordination) for `reason`, `accountableOwner`, `reviewTrigger`, and `targetFoundation` — deps: T039, T031; verify: 18/18 categories present exactly once, exit 0, and each deferred entry matches `spec.md` §6.1; done: SC-005 and FR-024 evidence recorded; no deferred item is described as implemented and no dead-code stub exists.

**Checkpoint**: US3 is independently verifiable — ownership completeness and deferral honesty are both machine-checked.

---

## Phase 6: User Story 4 — Future Clients and Harness Code Reuse Capabilities Instead of Copying Them (Priority: P2)

**Goal**: A future CLI or harness consumes the documented sidecar contract without importing sidecar internals, and contract drift fails the gate.

**Independent Test**: Review the contract inventory, confirm each capability has one implementation site plus a documented consumer path, and confirm the drift tests fail when a name exists on one side only.

### Implementation

- [ ] T041 [US4] Implement `scripts/architecture/rules/contracts.ts` with `ARCH-CONTRACT-EXPORT-DRIFT` (entries vs `packages/ai/package.json` `exports`), `ARCH-CONTRACT-ROUTE-DRIFT` (handler inventory vs `contracts.json` routes), `ARCH-CONTRACT-EVENT-DRIFT` (agent SSE names vs `apps/sidecar/src/agent-types.ts`), and `ARCH-CONTRACT-IPC-DRIFT` (`#[tauri::command]` inventory vs `contracts.json` `ipcCommands`) — deps: T016, T035; verify: each code fires when the corresponding set differs and none fires on the clean tree; done: `docs/TARGET_API.md` is never read as a source and `contracts.json` stays manifest-derived.
- [ ] T042 [US4] Add `apps/sidecar/test/contract.test.ts` exercising every documented route in `contracts/client-transport-contract.md` §2 (18 routes) through its documented method/path, asserting bearer-token rejection without a token, `OPTIONS` origin handling, the `404` for an undocumented literal path, and the `X-OpenAgent-Run-Id` header on agent runs — deps: T011; verify: `bun run --cwd apps/sidecar test test/contract.test.ts` passes and any undocumented route addition fails it; done: the test asserts the documented status codes (`TOKEN_REFRESH_FAILED` 502, `PROVIDER_NOT_CONNECTED` 400, `DISCOVERY_UNAVAILABLE` 400, `CONNECTION_VALIDATION_FAILED` 400/401) where the route can produce them.
- [ ] T043 [US4] Add `apps/desktop/test/contract-drift.test.ts` as a **new additive** file that extracts agent SSE event `type` literals and terminal statuses from `apps/sidecar/src/agent-types.ts` and `apps/desktop/src/types/sidecar.ts` and fails on any set difference — deps: T011; verify: `bun run --cwd apps/desktop test test/contract-drift.test.ts` passes and a one-sided name addition fails it; done: this is the only new file under `apps/desktop/test/`, no existing desktop test or `apps/desktop/src/**` file is touched, and desktop typecheck still exits 0.
- [ ] T044 [US4] Add contract-drift fixtures to `scripts/architecture/architecture.test.ts` for package export drift, SSE event drift, and IPC command drift — deps: T041, T020; verify: all three assert their exact `ARCH-CONTRACT-*` code and name the mismatched member; done: the export case also asserts `./internal` must be `advanced-unstable`.
- [ ] T045 [US4] Verify contract integrity and single-implementation-site claims: run both contract tests, `bun run --cwd apps/desktop typecheck`, and record the single implementation sites for provider calls, tool dispatch, sandbox execution, and persistence — deps: T042, T043, T044; verify: both tests pass, typecheck exits 0, and exactly one site is recorded for each of the four capabilities; done: SC-010 evidence recorded and the documented contract is confirmed sufficient for a non-desktop consumer without sidecar imports.

**Checkpoint**: US4 is independently verifiable — the client contract is documented, falsifiable, and drift-tested.

---

## Phase 7: User Story 5 — Violations Are Visible and Blocks Are Honest (Priority: P3)

**Goal**: A reviewer sees why a boundary exists, what is deferred, and which checks are unproven; a static gate is never described as runtime enforcement.

**Independent Test**: Audit the architecture record against the repository and confirm every claim is evidenced or explicitly marked open/deferred.

### Implementation

- [ ] T046 [US5] Implement the readiness gate in `scripts/architecture/rules/readiness.ts`: `ARCH-READINESS-REAL-TOOL` (any non-fixture tool registered while `readiness.realToolsEnabled` is false) and `ARCH-READINESS-SANDBOX-UNWIRED` (non-fixture tool with no `SandboxManager` in the run composition), plus the `ReadinessGate` invariant that flipping `realToolsEnabled` to `true` requires `sandboxIntegrated` and `permissionEnginePresent` to be `true` with every `requiredBeforeRealTools` entry linked to evidence — deps: T036; verify: fields satisfy `data-model.md` `ReadinessGate.sandboxIntegrated`, `ReadinessGate.permissionEnginePresent`, `ReadinessGate.fixtureToolsAllowed`; done: the gate cannot be flipped by editing one field, and `fixtureEchoTool` remains allowed.
- [ ] T047 [US5] Add readiness fixtures: a simulated real tool registered in `apps/sidecar/src` while the gate is closed, and a non-fixture tool with no sandbox in the composition — deps: T046, T020; verify: both fail fatally with their exact code and remediation; done: a fixture asserting the gate-open path also verifies that a single-field flip is rejected.
- [ ] T048 [US5] Record the static-versus-runtime limitation explicitly in `docs/architecture-boundaries.md` and in `docs/architecture/layers.json` `readiness`: the gate is **static analysis only**, no runtime tool-execution enforcement is implemented by Feature 010, `SandboxManager` is **not** wired into the run composition, and wiring it (with a permission decision seam and a runtime test) is a hard prerequisite for `realToolsEnabled: true` — deps: T046; verify: the wording contains no claim of runtime enforcement and names the owning foundation and review trigger; done: a reviewer reading only that section knows exactly what is and is not enforced.
- [ ] T049 [US5] Prove no runtime wiring or unauthorized execution path was introduced: confirm `apps/sidecar/src/{server,agent-runtime,agent-routes,main}.ts` contain no `sandbox-manager`/`docker-sandbox-backend` import, that only `fixtureEchoTool` is registrable and only behind `OPENAGENT_ENABLE_FIXTURE_TOOL=1`, and that routes/events/payloads are unchanged versus `contracts.json` — deps: T032, T048; verify: `rg -n 'sandbox-manager|docker-sandbox-backend' apps/sidecar/src` returns no hits, and the contract diff is empty; done: the record states the runtime limitation as an open, load-bearing dependency rather than a completed integration.
- [ ] T050 [US5] Add the diagnostics-quality and determinism tests in `scripts/architecture/architecture.test.ts`: sample at least three real violations and assert every record carries `ruleId`, `file`, `line`, `edge`, `message`, and `remediation`; run the checker twice and assert byte-identical output; assert an advisory-only tree exits 0 — deps: T041, T046; verify: the three assertions pass; done: SC-008 evidence recorded and no violation can be emitted without a rule ID.
- [ ] T051 [US5] Verify reporting completeness and honesty of skipped work: confirm `skippedTargets` is printed with a reason for the absent optional `apps/cli`, `exceptionsApplied` printing works for a declared exception, and the human format matches the contract's `<file>:<line> [<ruleId>] <message>` layout — deps: T050; verify: sample output recorded in `evidence/baseline-failures.txt` §10; done: no skipped target is omitted and no exception is silent.

**Checkpoint**: US5 is independently verifiable — reporting is actionable, and static versus runtime enforcement is unambiguous.

---

## Phase 8: Verification, Documentation & Evidence-Based Closeout

**Purpose**: Plan Steps 6–8 — full regression and negative-suite run, independent baseline comparison, canonical documentation, and final readiness with every open item recorded.

**Tests are mandatory here**: this phase is the independent verification of all five stories, not a re-run of the implementer's claims.

### Independent verification (Step 6)

- [ ] T052 [P] Run `bun run typecheck` and record exit code, revision, and scope (`packages/ai`, `apps/sidecar`, `apps/desktop`, `scripts/**`) — deps: T043; verify: exit 0; done: SC-007 typecheck evidence recorded against the delivered revision.
- [ ] T053 [P] Run `bun run build:types` (emits declarations to `packages/ai/dist`) and record the exit code plus the emitted declaration-surface note in `evidence/baseline-failures.txt` §11 — deps: T043; verify: exit 0 and no new React/DOM/Tauri reference in the emitted `packages/ai/dist/**/*.d.ts` root declarations (reusing the existing declaration check); done: SC-003 build evidence recorded.
- [ ] T054 [P] Run `bun run lint` (which executes `scripts/lint.ts` then `scripts/architecture/check.ts`) and confirm both run — deps: T023; verify: exit 0, style lint reports its file count, architecture check reports `fatal: 0`; done: SC-001/SC-007 lint evidence recorded in `evidence/baseline-failures.txt` §11 with the combined runtime.
- [ ] T055 [P] Run `bun run --cwd packages/ai test` and confirm 59 pass / 0 fail — deps: T043; verify: exact counts, exit 0; done: FR-008/SC-007 evidence recorded; any new failure blocks closeout.
- [ ] T056 [P] Run `bun run --cwd apps/sidecar test` and confirm 63 pass / 0 fail plus the additive `contract.test.ts` results reported separately — deps: T042; verify: counts recorded with the additive suite called out separately from the preserved baseline; done: FR-022 evidence recorded; new counts are never used alone to claim regression-free status.
- [ ] T057 Run the desktop baseline comparison: `bun run --cwd apps/desktop test` with the JUnit reporter, then diff the failure-name set against T004 — deps: T043, T002; verify: exactly the 15 recorded names, zero new names, `contract-drift.test.ts` passing and reported separately; done: any new failure name blocks closeout; the 15 pre-existing failures and the 9 aggregate-only failures stay recorded as open under `D-04`.
- [ ] T058 [P] Run the complete architecture fixture suite `bun test scripts/architecture` and confirm all 19 cases from `contracts/architecture-rules.md` §7 execute and pass — deps: T047, T044, T039, T022; verify: 19/19 cases present and passing, 0 false positives on the clean tree; done: SC-002/SC-006 evidence recorded.
- [ ] T059 [P] Re-run both contract suites together (`bun run --cwd apps/sidecar test test/contract.test.ts`, `bun run --cwd apps/desktop test test/contract-drift.test.ts`) and record results — deps: T045; verify: both pass; done: FR-012 evidence recorded and desktop typecheck still exits 0.
- [ ] T060 [P] Re-measure checker performance and record `durationMs`, `filesAnalyzed`, `edgesAnalyzed`, `cycles` in `evidence/baseline-failures.txt` §11 — deps: T025; verify: `<= 60000 ms` and total lint `<= 2x` the T002 baseline; done: SC-009 evidence recorded with command and revision; a miss is recorded open.

### Documentation integrity (Step 7)

- [ ] T061 Finalize `docs/architecture-boundaries.md`: layer map, all 14 rules with rationale and enforcing check, 18 ownership categories with status, 6 SDK entries with stability, client-contract summary, readiness gate with the static-only limitation, deferred capabilities, and the open-item register — deps: T048, T040, T045; verify: a duplicate-ID audit finds zero duplicate rule/category statements and every statement has one canonical location; done: NFR-006/FR-023 satisfied; the document is the single authority and the JSON files remain the machine-readable authority.
- [ ] T062 Update `docs/architecture-coverage.md` `### 010-architecture-boundaries`: fill the verification-status and evidence columns for the 33 FE/AI rows (9 Applicable, 2 Already Satisfied, 22 Not Applicable) and the 12 ARCH rows with task IDs, commands, and results — deps: T052, T053, T054, T055, T056, T057, T058, T059, T060; verify: 33/33 and 12/12 rows carry a status, a criterion, and a check; zero duplicate ARCH/FE/AI identifiers; classifications unchanged — done: SC-011 evidence recorded; no new classification is invented during verification.
- [ ] T063 Create `specs/README.md` as the canonical specification index, recording the two `005-*` directories (`005-chat-auth-hardening` from `ff045d5`, `005-swiss-workbench-ui` from `ac10519`) and the absent original `006-*` — deps: none; verify: every existing spec directory is listed with its link and the anomaly note; done: no directory is renamed and no historical link is rewritten.
- [ ] T064 Create `specs/006-agent-runtime/README.md` marked **"Reconstructed historical record — not an original specification"**, citing implementation commit `dc7f1e6`, `apps/sidecar/test/agent.test.ts`, `apps/sidecar/src/agent-routes.ts:41`, and the delivered routes — deps: T063; verify: every claim resolves to a real commit, file, or route; done: no requirement, acceptance criterion, or approval is fabricated.
- [ ] T065 Record the aspirational status of `docs/TARGET_API.md` in `docs/architecture-boundaries.md` and in the `specs/README.md` index entry: it describes target APIs (including `@openagent/ai/experimental`, which is not exported) and is not the current SDK contract — deps: T061, T063; verify: `docs/architecture/contracts.json` remains derived from `packages/ai/package.json` and no rule reads `TARGET_API.md`; done: the document is clearly labelled and no code change is made to it beyond the label.
- [ ] T066 Resolve both planning-record inconsistencies in one documentation pass: (a) clarify `quickstart.md` §3 and §7 so that Feature 010 adds exactly one **new** file `apps/desktop/test/contract-drift.test.ts` while `apps/desktop/src/**` and all existing desktop test files remain untouched; (b) correct the dangling cross-reference in `contracts/architecture-rules.md` §5, where `ARCH-CONTRACT-*` points to a non-existent `module-exports.md` — re-point it to `data-model.md` §4 (`ContractInventory` / `PackageEntry` / `HttpRoute` / `IpcCommand`) and `contracts/client-transport-contract.md`, changing no rule ID or severity — deps: T043; verify: link audit of `contracts/*.md` finds zero references to files that do not exist; the clarified `quickstart.md` text matches [plan.md](plan.md) §Project Structure; no requirement, rule, ID, or severity changed. The `git status --porcelain -- apps/desktop` cross-check against T037 is deferred to Phase 8 verification (T037 has not yet run); done: documentation corrections (a) and (b) are complete and recorded here; T037-dependent cross-check remains open for implementation.
- [ ] T067 Record all unresolved dependencies as open items in `docs/architecture-boundaries.md` and `evidence/baseline-failures.txt` §12: desktop 15 pre-existing failures + 9 aggregate-only failures + intermittent allocation abort (`D-04`), Linux sandbox runtime qualification (Feature 007), absence of hosted CI, and the sandbox/permission/workspace/session/checkpoint wiring assigned to later foundations — deps: T048, T057; verify: each item has a reason, an owner, and a review trigger; done: NFR-008/SC-012 satisfied and nothing is reported as passed while open.

### Final readiness (Step 8)

- [ ] T068 Rehearse and record the rollback path from `quickstart.md` §11 on a scratch copy: revert the two `package.json` script entries, restore `agent-tools.ts`, revert the three import lines, delete `scripts/architecture/`, `docs/architecture/`, the additive tests and docs, then re-run the gates — deps: T067; verify: the restored tree reproduces the T002/T003 baseline; done: rollback is proven to be additive-only and is explicitly **not** a way to suppress a real violation.
- [ ] T069 Close out with the evidence table and scope-restriction proof: assemble the SC-001…SC-012 results with revision, command, scope, and result; prove no `apps/cli`/`packages/tools`/`packages/sandbox`/real tool/permission engine/workspace runtime/session/checkpoint/hosted CI was added, no dependency or lockfile entry changed, `apps/desktop/src/**` is byte-identical, `apps/sidecar/src/secret-vault.ts` and the `apps/desktop/src-tauri` keychain code are byte-identical, and the test enumeration still covers all four suites — deps: T068; verify: `git diff --stat` and `git status --porcelain` confirm the write set matches [plan.md](plan.md) §Project Structure exactly, and `package.json` differs only in `scripts`; done: FR-022/FR-024/NFR-003/NFR-004/NFR-007 evidence recorded, every open item listed, and the feature is declared ready for `/speckit.analyze` — **not** declared complete.

**Checkpoint**: All five stories verified, documentation canonical, open items recorded, Foundation 01 ready for `/speckit.analyze`.

---

## Dependencies & Execution Order

### Phase dependencies

- **Phase 1 (T001–T008)** → blocks everything. T002–T005 depend on T001; T006 and T007 depend on T001; T008 depends on T007.
- **Phase 2 (T009–T017)** → blocks Phases 3–7. T009/T010/T011 are mutually independent (different files) and depend only on T008. T012 depends on T009–T011. T013/T014/T015 depend on T012 and are mutually independent. T016 depends on T012–T015. T017 depends on T009–T011.
- **Phase 3 (US1, T018–T025)** → depends on Phase 2. T019 → T018; T020 → T016; T021 → T020; T022 → T021; T023 → T022; T024 → T023; T025 → T024.
- **Phase 4 (US2, T026–T037)** → depends on Phase 2 (T017). T026/T027/T029 are mutually independent; T028 → T026+T027; T030 → T026–T029; T031 → T030; T032 → T030+T031. T033/T034 depend on T018+T022 (both US1). T035 → T018. T036 → T032+T035. T037 → T036.
- **Phase 5 (US3, T038–T040)** → depends on T016 and T020. T039 → T038+T020; T040 → T039+T031.
- **Phase 6 (US4, T041–T045)** → depends on T016 and T035. T042/T043 depend only on T011 (independent of Phases 3–5). T044 → T041+T020; T045 → T042+T043+T044.
- **Phase 7 (US5, T046–T051)** → depends on T036. T047 → T046+T020; T048 → T046; T049 → T032+T048; T050 → T041+T046; T051 → T050.
- **Phase 8 (T052–T069)** → depends on the phases it verifies: T052–T056 on T043; T057 on T043+T002; T058 on T047+T044+T039+T022; T059 on T045; T060 on T025; T061–T067 on their named deps; T068 → T067; T069 → T068.

### Critical path

`T001 → T002 → T007 → T008 → T009 → T012 → T016 → T018 → T019 → T020 → T021 → T023 → T024 → T030 → T032 → T036 → T046 → T047 → T058 → T069`

### Story completion order

US1 (P1) → US2 (P1) → US3 (P2) → US4 (P2) → US5 (P3). US2's responsibility separation (T026–T032) is file-independent of US1's checker work and may start as soon as Phase 2 completes; US4's two contract tests (T042, T043) depend only on the governance JSON and may also start immediately after Phase 2.

### Parallel execution examples

- **Phase 2**: `T009`, `T010`, `T011` in parallel (three different JSON files); then `T013`, `T014`, `T015` in parallel (three different modules).
- **Phase 4**: `T026`, `T027`, `T029` in parallel (three new sidecar modules); `T033`, `T034` in parallel (independent fixture blocks in the same test file — coordinate by appending non-overlapping `describe` blocks).
- **Phase 6**: `T042` and `T043` in parallel (different workspaces, different files).
- **Phase 8**: `T052`–`T056` and `T058`–`T060` in parallel (independent commands, no shared writes).

### MVP scope

**Phases 1–3 (T001–T025)** are the minimum shippable increment: the enforceable layering gate, its fixture suite, and the gate integration. This satisfies US1 end-to-end and is safe to stop at, because no other story depends on Phases 4–7 to run its own verification.

---

## Eight-Step Sequence Preservation

The plan mandates eight ordered steps. Phases map to them as follows, and no rule module is implemented before Phase 2 (Steps 1–4) completes.

| Plan step | Delivered by | Note |
|---|---|---|
| 1. Baseline verification | T001–T005 | Recorded before any edit; T006 proves the write set does not collide. |
| 2. Decision resolution | T007 | ADR-0001…0005 confirmed frozen; no amendment needed. |
| 3. Dependency and ownership contracts | T009–T011, T017 | Three JSON authorities + canonical narrative. |
| 4. Interface/boundary remediation | T026–T032 | The only source change in `apps/sidecar`; behavior-preserving. |
| 5. Enforcement implementation | T018–T019, T033–T036, T038, T041, T046 (and the checker core T012–T016) | Delivered as five rule-module increments. |
| 6. Regression and negative testing | T020–T022, T039, T044, T047, T050, T052–T060 | Fixture cases are written with their rule (Constitution IX: tests alongside implementation) and re-run as a whole in Phase 8 **before** Step 7 begins. |
| 7. Documentation | T061–T067 | Canonical docs + historical reconstruction + coverage evidence. |
| 8. Final readiness | T068–T069 | Rollback rehearsal, SC evidence table, scope proof. |

**Documented interpretation**: plan Steps 5 and 6 are interleaved per slice so that every rule ships with its negative test (mandatory under Constitution Frontend Principle IX). The global order is preserved: Step 4 (T026–T032) completes before Step 5 rule work in Phases 3–7, and the consolidated Step 6 run (T058) completes before Step 7 documentation (T061–T067) and Step 8 readiness (T068–T069).

---

## Requirement Traceability

### Functional requirements (24/24)

| FR | Tasks |
|---|---|
| FR-001 four layers, fail-closed mapping | T009, T012, T024 |
| FR-002 stable `DEP-*` rule IDs | T009, T018 |
| FR-003 prohibited edges (specifier/type-only/dynamic/relative) | T013, T018, T021 |
| FR-004 cycles with path | T014, T019, T022 |
| FR-005 fail closed on unclassifiable input | T012, T013, T022 |
| FR-006 SDK zero workspace deps and forbidden imports | T018, T053, T055 |
| FR-007 stable vs `./internal` | T011, T018, T033, T044 |
| FR-008 SDK independently testable | T055 |
| FR-009 one named owner per responsibility | T010, T038, T040 |
| FR-010 distinct definition/dispatch/policy/sandbox seams | T026–T032, T036 |
| FR-011 sandbox sole authority; non-integration recorded | T036, T046, T048, T049 |
| FR-012 single documented client contract | T011, T041, T042, T043 |
| FR-013 future client reusable; none added | T009, T017, T022 |
| FR-014 desktop zero AI/sidecar/fs/shell/orchestration | T018, T033, T037 |
| FR-015 single transport per channel | T018, T034, T037 |
| FR-016 Tauri responsibilities separated | T035, T037 |
| FR-017 one machine-checkable ownership registry | T010, T038 |
| FR-018 ownership failure modes | T038, T039 |
| FR-019 secrets/non-secret persistence unchanged | T010, T040, T069 |
| FR-020 runs in existing gates, offline | T008, T016, T023, T054 |
| FR-021 actionable violation output | T015, T050, T051 |
| FR-022 additive, baseline preserved | T001–T006, T032, T057, T069 |
| FR-023 single canonical documentation location | T007, T017, T061, T062, T063, T064, T065, T066 |
| FR-024 deferred capabilities with owner + trigger | T010, T040, T067 |

### Non-functional requirements (8/8)

| NFR | Tasks |
|---|---|
| NFR-001 determinism and offline | T013, T014, T050, T016 |
| NFR-002 check performance | T025, T060 |
| NFR-003 compatibility and migration safety | T032, T045, T056, T059 |
| NFR-004 security preservation | T037, T049, T069 |
| NFR-005 testability and isolation | T020, T042, T043 |
| NFR-006 documentation governance | T061, T062 |
| NFR-007 frontend non-impact | T057, T069 |
| NFR-008 evidence integrity | T001–T005, T067, T069 |

### Success criteria (12/12)

| SC | Tasks |
|---|---|
| SC-001 dependency direction, 0 violations | T024, T054 |
| SC-002 ≥12 prohibited-edge cases, 0 FN/0 FP | T021, T022, T033, T034, T058 |
| SC-003 SDK independence | T018, T053, T055 |
| SC-004 presentation cannot bypass execution | T033, T037 |
| SC-005 ownership completeness | T038, T039, T040 |
| SC-006 zero layer-crossing cycles | T014, T019, T022 |
| SC-007 gate preservation, 0 new desktop failures | T023, T054, T055, T056, T057 |
| SC-008 actionable reporting | T050, T051 |
| SC-009 performance | T025, T060 |
| SC-010 harness readiness, single implementation sites | T036, T037, T042, T045 |
| SC-011 documentation completeness (33/33, 12/12) | T062, T069 |
| SC-012 honest baseline | T004, T057, T067 |

---

## Architecture Rule Coverage

| Rule | Tasks |
|---|---|
| `DEP-ALLOW-01` ai no `workspace:*` | T018, T055 |
| `DEP-ALLOW-02` sidecar workspace deps ⊆ `{@openagent/ai}` | T018 |
| `DEP-ALLOW-03` desktop no workspace dep, approved externals only | T018 |
| `DEP-ALLOW-04` single transport per channel | T034 |
| `DEP-ALLOW-05` Tauri no TS imports, inventory only | T035 |
| `DEP-DENY-01` ai → react/DOM/Tauri | T018 |
| `DEP-DENY-02` ai → apps | T018 |
| `DEP-DENY-03` sidecar → presentation/native/UI | T018 |
| `DEP-DENY-04` presentation → ai/sidecar source | T018, T033, T037 |
| `DEP-DENY-05` presentation → fs/child_process/bun | T034, T037 |
| `DEP-DENY-06` off-transport fetch/invoke | T034, T037 || `DEP-DENY-07` Rust duplication | T035, T037 |
| `DEP-DENY-08` cross-layer/cross-package cycles | T014, T019 |
| `DEP-DENY-09` `./internal` from apps | T033, T044 |

Reserved `ARCH-*` codes (from `contracts/architecture-rules.md` §5 and `data-model.md` §8):

| Code family | Tasks |
|---|---|
| `ARCH-UNCLASSIFIED-MEMBER`, `ARCH-MISSING-MEMBER`, `ARCH-OVERLAPPING-ROOT` | T012, T022 |
| `ARCH-UNRESOLVED-IMPORT`, `ARCH-RESOLVE-ESCAPE`, `ARCH-DYNAMIC-UNRESOLVED`, `ARCH-UNKNOWN-ALIAS`, `ARCH-CJS-EDGE` | T012, T013 |
| `ARCH-MANIFEST-EDGE` | T018 |
| `ARCH-CYCLE-CROSS-BOUNDARY`, `ARCH-CYCLE-INTRA-LAYER` | T014, T019, T022 |
| `ARCH-OWNERSHIP-MISSING`, `-DUPLICATE`, `-UNKNOWN-MODULE`, `-LAYER-MISMATCH`, `-DEFERRED-INCOMPLETE`, `-EVIDENCE-MISSING` | T038, T039 |
| `ARCH-CONTRACT-EXPORT-DRIFT`, `-ROUTE-DRIFT`, `-EVENT-DRIFT`, `-IPC-DRIFT` | T041, T042, T044 |
| `ARCH-TOOL-AUTHORITY`, `ARCH-SANDBOX-AUTHORITY` | T036 |
| `ARCH-READINESS-REAL-TOOL`, `ARCH-READINESS-SANDBOX-UNWIRED` | T046, T047 |

---

## Nineteen Required Fixture Cases

| # | Case (`contracts/architecture-rules.md` §7) | Task |
|---|---|---|
| 1 | Clean fixture tree: exit 0, zero fatal | T021 |
| 2 | Prohibited named import → `DEP-DENY-04` with `file:line` | T021 |
| 3 | Prohibited type-only import → same rule, `kind: "type-only"` | T021 |
| 4 | Prohibited re-export → same rule, `kind: "re-export"` | T021 |
| 5 | Prohibited dynamic import → same rule, `kind: "dynamic"` | T021 |
| 6 | Relative path crossing layers → same rule after resolution | T021 |
| 7 | Off-transport `fetch` → `DEP-DENY-06` | T034 |
| 8 | `@openagent/ai/internal` from sidecar → `DEP-DENY-09` | T033 |
| 9 | Injected cross-layer cycle → `ARCH-CYCLE-CROSS-BOUNDARY` with path | T022 |
| 10 | Intra-layer cycle → advisory only, exit 0 | T022 |
| 11 | Unclassified workspace member → `ARCH-UNCLASSIFIED-MEMBER` | T022 |
| 12 | Missing optional `apps/cli` → exit 0 with printed `skippedTargets` | T022 |
| 13 | Duplicate ownership category → `ARCH-OWNERSHIP-DUPLICATE` | T039 |
| 14 | Deferred category without trigger → `ARCH-OWNERSHIP-DEFERRED-INCOMPLETE` | T039 |
| 15 | Package export drift → `ARCH-CONTRACT-EXPORT-DRIFT` | T044 |
| 16 | SSE event drift → `ARCH-CONTRACT-EVENT-DRIFT` | T044 |
| 17 | IPC command drift → `ARCH-CONTRACT-IPC-DRIFT` | T044 |
| 18 | Simulated real tool → `ARCH-READINESS-REAL-TOOL` | T047 |
| 19 | `execute` outside dispatch → `ARCH-TOOL-AUTHORITY` | T036 |

Additional cases beyond the obligation (T039 layer mismatch + evidence missing; T047 gate-flip rejection; T050 determinism and diagnostics sampling) strengthen the same suites without replacing any required case.

---

## Baseline Protection Strategy

| Protection | Mechanism | Task |
|---|---|---|
| Attributable baseline | Revision + branch + dirty-path count + per-suite counts recorded before any edit | T001–T003 |
| Exact failure identities | JUnit export → 15 `(file, testName, errorClass, first message line)` records, no DOM dumps | T004 |
| Isolation proof | `workbench-layout.test.tsx` run alone (7/7) vs in aggregate | T004 |
| Aggregate honesty | 8/16 GiB abort and 135/24 outcomes both recorded as diagnostics | T005 |
| No collision | Planned write set diffed against the 73 dirty paths | T006 |
| Failure-set comparison | After-change names diffed against T004; zero new names required | T057 |
| No weakening | No assertion edit, no skip, no discovery narrowing, no heap flag, no rename, no deletion | Scope Guard; T057, T069 |
| Separate accounting | Additive contract tests and architecture fixtures reported apart from preserved counts | T055–T059 |
| Structured execution | Root `test` runs per-workspace in separate processes + architecture suite | T023 |
| Explicit open items | 15 desktop failures, 9 aggregate-only failures, OOM, Linux sandbox, no CI | T067 |

---

## Scope Conflict Resolutions

| Apparent conflict | Resolution | Basis |
|---|---|---|
| Adding `apps/desktop/test/contract-drift.test.ts` vs "do not modify `apps/desktop/test`" | Resolved: exactly one **new additive** file is created; `apps/desktop/src/**` and all existing desktop test files stay byte-identical. | [plan.md](plan.md) §Project Structure lists the drift test under **New files** and the must-not-modify list names `apps/desktop/src/**` and `apps/desktop/test/workbench-layout.test.tsx`; NFR-007 forbids visual/interaction/token changes, not a new test file. |
| `quickstart.md` §3 wording ("Do not modify `apps/desktop/src` or `apps/desktop/test`") | Resolved by clarifying the wording; the intent is "no edits to existing desktop files, no fixing the 15 failures". | T066 records the clarification; the conflict is closed before implementation. |
| `contracts/architecture-rules.md` §5 points `ARCH-CONTRACT-*` at a non-existent `module-exports.md` | Resolved: corrected cross-reference to `data-model.md` §4 and `contracts/client-transport-contract.md`; the four contract-drift codes and their severities are unchanged and remain fully specified. | T066(b); the 4 drift codes are enumerated in `data-model.md` §8 and implemented by T041/T044. |
| Root `test` script change vs "do not weaken failing tests" | Resolved: same four suites execute, in separate processes, plus the architecture suite; no test is excluded and desktop stays red. This is a reliability change, not a relaxation. | `research.md` R-10; T023, T057, T069. |
| Static `realToolsEnabled: false` vs "runtime enforcement" | Resolved: the gate is explicitly **static analysis only**; runtime enforcement is deferred and wiring is a hard prerequisite. No runtime claim is made. | T048, T049. |
| `docs/TARGET_API.md` documents non-existent entries | Resolved: reclassified as target/aspirational; `contracts.json` derives from `package.json`; no code change. | T065. |
| `docs/architecture-coverage.md` already modified | Resolved: that diff is the specification-stage matrix rows for 009 and 010, a planning artifact, not application source. T062 updates only the 010 verification columns. | T062. |

No conflict requires a specification amendment. No contradiction between spec, plan, contracts, and these tasks blocks implementation.

---

## Deferred Capabilities (not implemented by any task)

| Deferred | Recorded by | Owner / trigger |
|---|---|---|
| Sandbox wiring into the run path | T048, T049, T067 | sandbox + sidecar maintainers / first command or file tool |
| Permission/approval engine | T010, T040, T067 | sidecar maintainers + security reviewer / first tool with external effect |
| Workspace runtime | T010, T040, T067 | sidecar maintainers / first file-editing tool |
| Session persistence | T010, T040, T067 | sidecar maintainers / first multi-session requirement |
| Checkpoints/resume | T010, T040, T067 | sidecar maintainers / first long-running task |
| Harness orchestration | T010, T040, T067 | sidecar maintainers / first multi-step plan |
| Real coding tools | T046, T048 | sidecar maintainers / after readiness gate flips |
| MCP client | T010, T067 | sidecar maintainers / first external-tool requirement |
| `apps/cli` | T009, T022, T069 | sidecar maintainers / named headless requirement |
| `packages/tools` | T017, T069 | sidecar maintainers / second consumer or ≥3 tools |
| `packages/sandbox` | T017, T069 | sandbox maintainers / out-of-process need or security review |
| `packages/contracts` | T017, T067 | sidecar + desktop maintainers / second client or third drift bug |
| Hosted CI | T067 | repository maintainers / CI provider decision |
| Desktop test/UI reconciliation (`D-04`) | T057, T067 | desktop maintainers / Spec 009 completion |

---

## Architecture Traceability and Closeout

Every applicable matrix row (`docs/architecture-coverage.md`) must carry implementation, automated test, runtime verification status, and documentation evidence.

| Concept ID | Criterion | Slice | Implementation | Automated test / runtime | Doc closeout |
|---|---|---|---|---|---|
| FE01 | SC-001 | US1 | T009, T018 | T021, T024 | T062 |
| FE03 | SC-005 | US3 | T010, T038 | T039, T040 | T062 |
| FE04 | SC-004 | US2 | T018, T034 | T034, T037 | T062 |
| FE06 | SC-010 | US4 | T011, T041 | T042, T043, T045 | T062 |
| FE10 | SC-005 | US3 | T010 | T040, T056 | T062 |
| FE12 | SC-004 | US2 | T018, T035 | T034, T037 | T062 |
| FE13 | SC-007 | US2 | T026–T032 | T032, T056 | T062 |
| FE15 | SC-004, SC-012 | US2, US5 | T035, T046 | T037, T049, T067 | T062 |
| FE17 | SC-002, SC-007 | US1 | T016, T023 | T024, T052–T059 | T062 |
| AI04 | SC-005, SC-010 | US3 | T010 | T040, T045 | T062 |
| AI08 | SC-005, SC-010 | US2 | T026–T032, T036 | T035, T039 | T062 |
| ARCH01 | SC-001, SC-005 | US1, US3 | T009, T010 | T039, T058 | T062 |
| ARCH02 | SC-001, SC-002, SC-006 | US1 | T014, T018 | T021, T022 | T062 |
| ARCH03 | SC-002, SC-010 | US1, US2 | T018, T033 | T033, T037 | T062 |
| ARCH04 | SC-003, SC-010 | US4 | T011, T041 | T044, T059 | T062 |
| ARCH05 | SC-005 | US3 | T010, T038 | T040 | T062 |
| ARCH06 | SC-004, SC-010 | US4 | T011, T041 | T042, T045 | T062 |
| ARCH07 | SC-003, SC-004 | US2 | T018, T035 | T037, T053, T055 | T062 |
| ARCH08 | SC-004, SC-005, SC-012 | US2, US5 | T036, T046 | T037, T047, T049 | T062 |
| ARCH09 | SC-005 | US3 | T010, T038 | T040 | T062 |
| ARCH10 | SC-002, SC-008, SC-009 | US1, US5 | T015, T018 | T050, T051, T060 | T062 |
| ARCH11 | SC-010 | US4 | T041 | T045 | T062 |
| ARCH12 | SC-007, SC-012 | US1, US5 | T023, T048 | T057, T069 | T062 |

**Runtime verification**: not applicable. Feature 010 changes no UI, IPC, route, or runtime behavior (NFR-007). The record states this explicitly rather than treating it as a silent skip, and the pre-existing desktop failures remain open under `D-04`.

**Before implementation**: run read-only `/speckit.analyze` and resolve every CRITICAL finding (unmapped criteria, conflicting contracts, missing tests, missing runtime-verification plans) prior to starting T009.
