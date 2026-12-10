# Phase 1 Data Model: Foundation 01 - Architecture Boundaries

**Feature**: `010-architecture-boundaries` | **Date**: 2026-12-10

This feature adds no runtime data store, no database, and no migration. The entities below are **architecture-governance records** and **checker inputs/outputs**. All persisted artifacts are version-controlled JSON/Markdown under `docs/` and `specs/`.

---

## 1. Entity Overview

```text
LayersConfig 1 ──< Layer 1 ──< WorkspaceMember
     │                │
     │                └──< SourceRoot
     ├──< DependencyRule (DEP-ALLOW-* / DEP-DENY-*)
     ├──< PathAlias
     └──< ReadinessGate

ImportEdge * ──> ClassifiedTarget (Layer | ExternalClass | Platform | Unknown)
     └── evaluated by DependencyRule * ──> ArchitectureViolation *

OwnershipRegistry 1 ──< OwnershipCategory 1 ──> OwnerModule
     └──< DeferredObligation (accountableOwner, reviewTrigger)

ContractInventory 1 ──< PackageEntry
     ├──< HttpRoute ──< SseEventName
     ├──< TerminalStatus
     ├──< ErrorCode
     └──< IpcCommand

BaselineRecord 1 ──< SuiteResult * ──< FailureRecord *
ReadinessGate 1 ──< GateCondition *
```

Cardinality: `1` exactly one; `*` zero or more; `1 ──<` one-to-many.

---

## 2. Layer and Configuration Entities

### 2.1 `LayersConfig` (`docs/architecture/layers.json`)

| Field | Type | Rules |
|---|---|---|
| `schemaVersion` | `1` | Must equal `1`; unknown version fails closed. |
| `layers` | `Layer[]` | Exactly the four layer IDs below; unknown IDs fail. |
| `dependencyRules` | `DependencyRule[]` | Rule IDs unique; every `DEP-DENY-*` in the spec present. |
| `pathAliases` | `Record<string, string>` | Empty today; every alias must resolve inside the repository. |
| `cyclePolicy` | `{ fatalScopes: ["cross-layer", "cross-package"], advisoryScopes: ["intra-layer"] }` | Fixed by R-03. |
| `readiness` | `ReadinessGate` | See 2.6. |
| `ignoredPaths` | `string[]` | Only generated/vendored paths; every entry requires a `reason`. |

**Validation**: every package matched by the root `package.json` `workspaces` globs (`packages/*`, `apps/*`) must map to exactly one layer; an unmapped package produces `ARCH-UNCLASSIFIED-MEMBER` (fatal). A layer may additionally declare one nested non-workspace member (`apps/desktop/src-tauri` for the `native-shell` layer); nested members are excluded from the package-glob enumeration and are accepted only when their source roots do not overlap another layer. A declared member path that does not exist produces `ARCH-MISSING-MEMBER` (fatal), except a member explicitly marked `optional: true` (used only for the deferred `apps/cli`).

### 2.2 `Layer`

| Field | Type | Example |
|---|---|---|
| `id` | `"ai" \| "sidecar" \| "presentation" \| "native-shell"` | `"sidecar"` |
| `displayName` | `string` | `"Application / Execution"` |
| `members` | `string[]` | `["apps/sidecar"]` |
| `sourceRoots` | `string[]` | `["apps/sidecar/src", "apps/sidecar/test"]` |
| `manifestPaths` | `string[]` | `["apps/sidecar/package.json"]` |
| `optional` | `boolean` | `false` (only a future `apps/cli` may be `true`; not created by 010) |

**Invariant**: source roots are disjoint across layers; overlap produces `ARCH-OVERLAPPING-ROOT` (fatal). Disjointness makes layer attribution for a file unambiguous.

### 2.3 `DependencyRule`

| Field | Type | Rules |
|---|---|---|
| `id` | `string` matching `^DEP-(ALLOW|DENY)-\d{2}$` | Unique. |
| `from` | `LayerId` | Must exist. |
| `targets` | `string[]` | Normalized package ids, layer ids, platform classes, or glob paths. |
| `kind` | `"allow" \| "deny"` | — |
| `rationale` | `string` | Non-empty, references a constitution principle or spec FR. |
| `enforcement` | `"import-edge" \| "manifest" \| "fetch-origin" \| "ipc-inventory" \| "ast-call" \| "config"` | Determines which resolver output is consulted. |
| `exceptions` | `{ path: string, reason: string }[]` | Empty by default. Every exception is printed in check output. |

**Invariant**: an exception never changes `kind`; it only suppresses a specific `(rule, path)` pair and is reported as `EXCEPTION-APPLIED`.

### 2.4 `ImportEdge` (in-memory only)

| Field | Type | Source |
|---|---|---|
| `fromFile` | repo-relative path | File enumeration |
| `fromLayer` | `LayerId` | Source-root lookup |
| `specifier` | `string` | AST |
| `kind` | `"import" \| "type-only" \| "re-export" \| "dynamic" \| "require"` | AST |
| `line` | `number` | AST position |
| `toTarget` | `ClassifiedTarget` | Resolver |
| `resolution` | `"resolved" \| "external" \| "unresolved"` | Resolver |

**Validation**: `resolution: "unresolved"` for a relative or workspace specifier is fatal (`ARCH-UNRESOLVED-IMPORT`); it must never be silently dropped.

### 2.5 `ClassifiedTarget`

| Variant | Payload | Example |
|---|---|---|
| `layer` | `{ layerId, workspace, file? }` | `apps/sidecar/src/agent-runtime.ts` |
| `external` | `{ packageId }` | `react`, `@tauri-apps/api`, `effect` |
| `platform` | `{ module: "fs" \| "child_process" \| ... }` | `node:fs` |
| `entry` | `{ packageId, entry, stability }` | `@openagent/ai/internal` -> `advanced-unstable` |
| `unknown` | `{ raw }` | unresolved alias |

### 2.6 `ReadinessGate`

| Field | Type | Value at specification |
|---|---|---|
| `realToolsEnabled` | `boolean` | `false` |
| `sandboxIntegrated` | `boolean` | `false` |
| `permissionEnginePresent` | `boolean` | `false` |
| `fixtureToolsAllowed` | `boolean` | `true` |
| `requiredBeforeRealTools` | `string[]` | `["sandbox-sole-authority-wired", "permission-decision-seam", "workspace-runtime"]` |
| `owner` | `string` | `"sandbox + sidecar maintainers"` |
| `reviewTrigger` | `string` | `"first command-execution or file-editing tool"` |

**State transition**: `false -> true` is allowed only when every `requiredBeforeRealTools` entry is satisfied and evidence is linked; the checker requires the corresponding booleans to be `true` and fails otherwise. The gate cannot be flipped by changing one field.

---

## 3. Ownership Entities

### 3.1 `OwnershipRegistry` (`docs/architecture/ownership.json`)

| Field | Type | Rules |
|---|---|---|
| `schemaVersion` | `1` | Must equal `1`. |
| `categories` | `OwnershipCategory[]` | Array (not object) so duplicates are detectable. |
| `requiredCategoryIds` | `string[]` | Fixed list of 18 IDs (below); every one must appear exactly once. |

### 3.2 `OwnershipCategory`

| Field | Type | Rules |
|---|---|---|
| `id` | `string` (kebab-case) | Unique across the array. |
| `displayName` | `string` | Non-empty. |
| `ownerModule` | repo-relative path | Must exist; must be inside the declared `ownerLayer`. |
| `ownerSymbol` | `string` | Exported symbol name (e.g., `AgentRunManager`). |
| `ownerLayer` | `LayerId` | Must equal the layer of `ownerModule`. |
| `persistence` | `"none" \| "memory" \| "sidecar-json" \| "os-keychain" \| "future:<name>"` | `future:*` allowed only for deferred categories. |
| `consumerContract` | `string` | Non-empty; names the contract (SSE event, route, IPC command, props). |
| `status` | `"implemented" \| "partial" \| "missing" \| "deferred"` | Fixed enum. |
| `evidence` | `string[]` | Repo-relative paths that exist; required when `status` is `implemented` or `partial`. |
| `deferred` | `DeferredObligation?` | Required when `status` is `missing` or `deferred`; forbidden otherwise. |

### 3.3 `DeferredObligation`

| Field | Type | Rules |
|---|---|---|
| `reason` | `string` | Non-empty. |
| `accountableOwner` | `string` | Non-empty (team/role). |
| `reviewTrigger` | `string` | Non-empty, observable event. |
| `targetFoundation` | `string` | Non-empty. |

**Validation outcomes** (FR-018): `ARCH-OWNERSHIP-MISSING`, `ARCH-OWNERSHIP-DUPLICATE`, `ARCH-OWNERSHIP-UNKNOWN-MODULE`, `ARCH-OWNERSHIP-LAYER-MISMATCH`, `ARCH-OWNERSHIP-DEFERRED-INCOMPLETE`, `ARCH-OWNERSHIP-EVIDENCE-MISSING`.

### 3.4 Required category IDs (fixed list)

`provider-abstractions`, `agent-run-lifecycle`, `harness-orchestration`, `tool-registration`, `tool-dispatch`, `permission-decisions`, `sandbox-execution`, `workspace-runtime`, `session-lifecycle`, `checkpoint-coordination`, `provider-records`, `model-discovery-cache`, `plugin-registry`, `secrets`, `http-sse-transport`, `sidecar-supervision`, `desktop-presentation-state`, `desktop-native-authority`.

The first ten entries are the FR-009 responsibilities (agent runtime, harness orchestration, tool registration, tool dispatch, permission decisions, sandbox execution, workspace runtime, session lifecycle, checkpoint coordination, transport/event delivery). `provider-records`, `model-discovery-cache`, `plugin-registry`, and `secrets` split the FR-009 persistence obligation into its actual stores, and `http-sse-transport` is the delivery obligation. `provider-abstractions`, `sidecar-supervision`, `desktop-presentation-state`, and `desktop-native-authority` cover the SDK, native-shell, and presentation categories required by FR-014, FR-016, FR-017, and FR-019.

---

## 4. Contract Entities

### 4.1 `ContractInventory` (`docs/architecture/contracts.json`)

| Field | Type | Rules |
|---|---|---|
| `schemaVersion` | `1` | Must equal `1`. |
| `packageEntries` | `PackageEntry[]` | Exactly matches `packages/ai/package.json` `exports`. |
| `routes` | `HttpRoute[]` | Unique `(method, pathTemplate)`. |
| `sseEvents` | `SseEventName[]` | Unique names. |
| `terminalStatuses` | `string[]` | Unique; matches the sidecar and desktop unions. |
| `errorCodes` | `string[]` | Unique; documented route error codes. |
| `ipcCommands` | `IpcCommand[]` | Exactly matches Rust `#[tauri::command]` functions. |

### 4.2 `PackageEntry`

| Field | Type | Rules |
|---|---|---|
| `specifier` | `string` | e.g., `@openagent/ai/internal`. |
| `target` | `string` | Must equal the manifest target. |
| `stability` | `"stable" \| "advanced-unstable"` | `./internal` must be `advanced-unstable`. |
| `consumers` | `string[]` | Layer IDs. `apps` layers may not consume `advanced-unstable` entries. |

### 4.3 `HttpRoute`

| Field | Type | Rules |
|---|---|---|
| `method` | `"GET" \| "POST"` | Matches handler. |
| `pathTemplate` | `/health`, `/v1/...` with `:param` | Normalized; no query string. |
| `auth` | `"bearer"` | All routes except preflight; `/health` also requires the session token today (verified in `server.ts`). |
| `responseKind` | `"json" \| "sse"` | — |
| `sseEvents` | `string[]` | Required when `responseKind` is `sse`. |
| `errorCodes` | `string[]` | Documented codes. |

### 4.4 `IpcCommand`

| Field | Type | Rules |
|---|---|---|
| `name` | `string` | snake_case Rust function name. |
| `direction` | `"invoke"` | — |
| `purpose` | `string` | Non-empty. |
| `allowedPayload` | `string[]` | Field names. |

Current inventory (verified): `get_sidecar_connection`, `get_sidecar_status`, `restart_sidecar`, `open_external_url`.

### 4.5 `TerminalStatus`

Values: `completed`, `max_turns`, `timeout`, `cancelled`, `error`. Shared by `apps/sidecar/src/agent-types.ts` and `apps/desktop/src/types/sidecar.ts`; the drift test compares both sets.

---

## 5. Checker Output Entities

### 5.1 `ArchitectureViolation`

| Field | Type | Rules |
|---|---|---|
| `ruleId` | `string` | Stable, from `layers.json` or the reserved `ARCH-*` set. |
| `severity` | `"fatal" \| "advisory"` | Fatal exits non-zero. |
| `file` | repo-relative path | Present when the violation is file-local. |
| `line` | `number?` | 1-based. |
| `edge` | `{ fromLayer, toLayerOrClass, specifier, kind }?` | Present for import/manifest rules. |
| `message` | `string` | Human statement of what is wrong. |
| `remediation` | `string` | One actionable sentence. |

**Serialization**: sorted by `file`, `line`, `ruleId` for deterministic output (NFR-001).

### 5.2 `CheckReport`

| Field | Type | Rules |
|---|---|---|
| `violations` | `ArchitectureViolation[]` | Fatal first, then advisory, each sorted. |
| `skippedTargets` | `{ path, reason }[]` | Never empty without a printed reason. |
| `exceptionsApplied` | `{ ruleId, path, reason }[]` | Printed. |
| `counts` | `{ fatal, advisory, filesAnalyzed, edgesAnalyzed, cycles }` | Printed. |
| `durationMs` | `number` | Compared to NFR-002. |
| `exitCode` | `0 \| 1` | `1` iff `fatal > 0`. |

### 5.3 `BaselineRecord`

| Field | Type | Source |
|---|---|---|
| `capturedAt` | ISO date | Verification run |
| `revision` | git SHA + dirty flag | `git rev-parse HEAD`, `git status --porcelain` |
| `suites` | `SuiteResult[]` | Per workspace + architecture |
| `note` | `string` | Explains dirty tree / in-progress work |

`SuiteResult`: `{ suite, command, pass, fail, skipped, durationMs, failures: FailureRecord[] }`.
`FailureRecord`: `{ file, testName, errorClass, firstMessageLine }` (no secrets, no full DOM dump).

---

## 6. State Transitions

| Entity | From | To | Trigger |
|---|---|---|---|
| `OwnershipCategory.status` | `missing` | `partial` | First implementation + evidence path added |
| `OwnershipCategory.status` | `partial` | `implemented` | Full contract + verification evidence |
| `OwnershipCategory.status` | any | `deferred` | Scope moved out with `DeferredObligation` |
| `ReadinessGate.realToolsEnabled` | `false` | `true` | All required capabilities satisfied + evidence linked |
| `ArchitectureViolation` | detected | reported | Always; no auto-suppression |
| `BaselineRecord` | captured | compared | Verification compares failure sets, not just counts |

No transition may remove a category, rule, or evidence path; removals require a specification amendment (FR-022, NFR-003).

---

## 7. Persistence Boundaries (unchanged)

- **Secrets**: OS keychain / loopback vault only (`apps/sidecar/src/secret-vault.ts`, `apps/desktop/src-tauri/src/keychain.rs`, `vault.rs`). The governance JSON files contain no secrets.
- **Non-secret runtime data**: `SidecarDataStore` (`providers.json`, `models-cache.json`, `plugins.json`) under the sidecar data directory. Unchanged by this feature.
- **Architecture governance data**: version-controlled files under `docs/architecture/`. No runtime write path, no user data.

---

## 8. Validation Summary

| Rule family | Fatal codes |
|---|---|
| Layer membership | `ARCH-UNCLASSIFIED-MEMBER`, `ARCH-MISSING-MEMBER`, `ARCH-OVERLAPPING-ROOT` |
| Import resolution | `ARCH-UNRESOLVED-IMPORT`, `ARCH-RESOLVE-ESCAPE`, `ARCH-DYNAMIC-UNRESOLVED`, `ARCH-UNKNOWN-ALIAS`, `ARCH-CJS-EDGE` |
| Dependency edges | `DEP-DENY-01` ... `DEP-DENY-09`, `ARCH-MANIFEST-EDGE` |
| Cycles | `ARCH-CYCLE-CROSS-BOUNDARY` (fatal), `ARCH-CYCLE-INTRA-LAYER` (advisory) |
| Ownership | `ARCH-OWNERSHIP-*` (six codes) |
| Contracts | `ARCH-CONTRACT-EXPORT-DRIFT`, `ARCH-CONTRACT-ROUTE-DRIFT`, `ARCH-CONTRACT-EVENT-DRIFT`, `ARCH-CONTRACT-IPC-DRIFT` |
| Tool/sandbox readiness | `ARCH-TOOL-AUTHORITY`, `ARCH-SANDBOX-AUTHORITY`, `ARCH-READINESS-REAL-TOOL`, `ARCH-READINESS-SANDBOX-UNWIRED` |
