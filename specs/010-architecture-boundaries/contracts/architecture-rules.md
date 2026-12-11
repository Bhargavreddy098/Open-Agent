# Contract: Architecture Rules and Checker Interface

**Feature**: `010-architecture-boundaries` | **Version**: 1 | **Canonical data**: `docs/architecture/layers.json`

This contract defines the inputs, outputs, and exit behavior of the architecture check. Rule IDs in this document are stable identifiers; renaming one is a breaking change to reports and tests.

---

## 1. Entry Point

```text
bun run scripts/architecture/check.ts [--json] [--root <path>]
```

| Flag | Behavior |
|---|---|
| none | Human-readable report to stdout/stderr, exit `0`/`1` |
| `--json` | `CheckReport` JSON to stdout, exit `0`/`1` |
| `--root <path>` | Analyze an alternate checkout (used only by fixture tests) |

Gate integration:

```json
"lint": "bun run scripts/lint.ts && bun run scripts/architecture/check.ts"
```

The check must not require network access, provider credentials, Docker, or a running sidecar.

---

## 2. Layer Contract (closed set)

| Layer ID | Members | Source roots | May import from |
|---|---|---|---|
| `ai` | `packages/ai` | `packages/ai/src`, `packages/ai/test` | external libraries only (`effect`, `@effect/*`); no workspace package |
| `sidecar` | `apps/sidecar` | `apps/sidecar/src`, `apps/sidecar/test` | `ai` layer, platform built-ins, own sources |
| `presentation` | `apps/desktop` | `apps/desktop/src`, `apps/desktop/test` | `react`, `react-dom`, `@astryxdesign/*`, `@tauri-apps/api`, build-time `@stylexjs/stylex`, own sources, native shell via IPC only |
| `native-shell` | `apps/desktop/src-tauri` | `apps/desktop/src-tauri/src` | Rust crates and local Rust modules; no TypeScript execution |

**Closed-set rule**: every workspace **package** resolved from the root `workspaces` globs must map to exactly one layer. An unmapped package is fatal (`ARCH-UNCLASSIFIED-MEMBER`). A layer may also declare one nested non-package member (`apps/desktop/src-tauri`); nested members are excluded from the glob enumeration and are accepted only when their source roots are disjoint from every other layer. A layer source root that overlaps another layer is fatal (`ARCH-OVERLAPPING-ROOT`).

**Optional members**: only `apps/cli` may be declared `optional: true`. It is not created by Feature 010. If it appears without a layer entry, the check fails closed rather than ignoring it.

---

## 3. Dependency Rules

### 3.1 Permitted edges (must be asserted, not merely unopposed)

| Rule | Assertion | Enforcement |
|---|---|---|
| `DEP-ALLOW-01` | `packages/ai/package.json` declares no `workspace:*` dependency | manifest |
| `DEP-ALLOW-02` | `apps/sidecar/package.json` workspace dependencies are a subset of `{@openagent/ai}` | manifest |
| `DEP-ALLOW-03` | `apps/desktop/package.json` declares no workspace dependency; its external dependencies are limited to `react`, `react-dom`, `@astryxdesign/*`, `@tauri-apps/api`, and build-time `@stylexjs/stylex` | manifest |
| `DEP-ALLOW-04` | Every sidecar HTTP call in `apps/desktop/src` originates in `transport/sidecar-client.ts`; every IPC call originates in `transport/tauri-ipc.ts` | fetch-origin + ast-call |
| `DEP-ALLOW-05` | `apps/desktop/src-tauri/src` contains no TypeScript imports and no command outside the documented inventory | ipc-inventory |

### 3.2 Prohibited edges (fatal)

| Rule | Prohibited target from source layer | Detection |
|---|---|---|
| `DEP-DENY-01` | `ai -> react`, `react-dom`, `@tauri-apps/*`, DOM globals (`document`, `window`, `navigator`, `localStorage`, `HTMLElement`) | import-edge + identifier scan |
| `DEP-DENY-02` | `ai -> sidecar`, `presentation`, `native-shell`, or any resolved path under `apps/` | import-edge |
| `DEP-DENY-03` | `sidecar -> presentation`, `native-shell`, `react`, `react-dom`, `@astryxdesign/*`, `@tauri-apps/*` | import-edge |
| `DEP-DENY-04` | `presentation -> @openagent/ai` (any entry), `@openagent/sidecar`, resolved `apps/sidecar/src/**`, `packages/ai/src/**` | import-edge |
| `DEP-DENY-05` | `presentation -> node:fs`, `node:child_process`, `node:net`, `node:http`, `bun:*`, `Bun.spawn`, `child_process` | import-edge + member-access scan |
| `DEP-DENY-06` | Any `fetch(`, `new EventSource(`, `new XMLHttpRequest(` in `apps/desktop/src` outside `transport/sidecar-client.ts`; any `invoke(` outside `transport/tauri-ipc.ts` | ast-call |
| `DEP-DENY-07` | Agent orchestration, provider calls, tool dispatch, or sandbox policy implemented in `apps/desktop/src-tauri/src` | ipc-inventory + forbidden-crate/symbol scan |

**Detection precision for `DEP-DENY-07`**: the scan looks for provider HTTP clients (`reqwest`, `hyper`), container APIs (`bollard`, `docker` command construction), and agent/tool/sandbox symbols in Rust. Child-process spawning via `std::process`/`tokio::process` in `supervisor.rs` and `browser.rs` is the approved supervision and HTTPS-launch path and is allowlisted by file; banning process spawning outright would produce a guaranteed false positive and is rejected.
| `DEP-DENY-08` | Any cycle spanning more than one layer or more than one workspace package | graph SCC |
| `DEP-DENY-09` | `@openagent/ai/internal` imported from `sidecar` or `presentation` layers | import-edge + entry stability |

### 3.3 Exceptions

An exception is a `(ruleId, path, reason)` tuple in `layers.json`. Applying one prints `EXCEPTION-APPLIED`. An exception may not target a whole rule, a whole layer, or a wildcard. A new exception requires a code review and a recorded reason; it is never a "disable the check" switch.

---

## 4. Violation Record

```json
{
  "ruleId": "DEP-DENY-04",
  "severity": "fatal",
  "file": "apps/desktop/src/components/Example.tsx",
  "line": 12,
  "edge": {
    "fromLayer": "presentation",
    "toLayerOrClass": "ai",
    "specifier": "@openagent/ai",
    "kind": "import"
  },
  "message": "Presentation code imports the AI SDK directly.",
  "remediation": "Call the sidecar through transport/sidecar-client.ts instead."
}
```

**Output line format** (non-JSON mode):

```text
<file>:<line> [<ruleId>] <message>
  edge: <fromLayer> -> <toLayerOrClass>
  import: "<specifier>" (<kind>)
  remediation: <remediation>
```

**Guarantees**:

- Every violation has a `ruleId`; there is no anonymous violation.
- Skipped paths are listed under `skippedTargets` with a reason.
- Output is sorted by `file`, `line`, `ruleId`; identical inputs produce identical output.
- Exit code is `1` if any fatal violation exists, `0` otherwise (advisories alone do not fail).

---

## 5. Reserved Checker Codes

| Code | Severity | Meaning |
|---|---|---|
| `ARCH-UNCLASSIFIED-MEMBER` | fatal | Workspace member not mapped to a layer |
| `ARCH-MISSING-MEMBER` | fatal | Declared member path absent (and not optional) |
| `ARCH-OVERLAPPING-ROOT` | fatal | Two layers claim the same source root |
| `ARCH-UNRESOLVED-IMPORT` | fatal | Relative/workspace specifier cannot be resolved |
| `ARCH-RESOLVE-ESCAPE` | fatal | Resolution escapes the repository root |
| `ARCH-DYNAMIC-UNRESOLVED` | fatal | Non-literal dynamic import |
| `ARCH-UNKNOWN-ALIAS` | fatal | Alias not declared in `pathAliases` |
| `ARCH-CJS-EDGE` | fatal | `require()` edge |
| `ARCH-MANIFEST-EDGE` | fatal | Manifest dependency outside the layer allowlist |
| `ARCH-CYCLE-CROSS-BOUNDARY` | fatal | Cross-layer or cross-package cycle |
| `ARCH-CYCLE-INTRA-LAYER` | advisory | Cycle inside one layer |
| `ARCH-OWNERSHIP-*` | fatal | See `ownership-registry.md` |
| `ARCH-CONTRACT-*` | fatal | See `data-model.md` §4 (`ContractInventory` / `PackageEntry` / `HttpRoute` / `IpcCommand`) and `contracts/client-transport-contract.md` |
| `ARCH-TOOL-AUTHORITY` | fatal | `.execute(` reachable outside `tool-dispatch.ts` |
| `ARCH-SANDBOX-AUTHORITY` | fatal | Sandbox backend imported outside the approved seam |
| `ARCH-READINESS-REAL-TOOL` | fatal | Non-fixture tool while readiness gate is closed |
| `ARCH-READINESS-SANDBOX-UNWIRED` | fatal | Real tool with no sandbox in the run composition |

---

## 6. Performance and Determinism Budget

| Property | Bound |
|---|---|
| Files analyzed | current tree (122 linted TS/TSX files plus Rust inventory); no hard-coded count |
| Runtime | `<= 60 s` complete check on the development host |
| Lint impact | `bun run lint` total `<= 2x` its pre-feature runtime |
| Network | none |
| Platform parity | identical violations on Windows and POSIX for the same tree |

The check prints `filesAnalyzed`, `edgesAnalyzed`, `cycles`, and `durationMs` so the budget is measured, not asserted.

---

## 7. Positive and Negative Test Obligation

`scripts/architecture/architecture.test.ts` must cover, at minimum:

| Case | Expected |
|---|---|
| Clean fixture tree | exit `0`, zero fatal |
| Prohibited named import | `DEP-DENY-04` with file:line |
| Prohibited type-only import | same rule, `kind: "type-only"` |
| Prohibited re-export | same rule, `kind: "re-export"` |
| Prohibited dynamic import | same rule, `kind: "dynamic"` |
| Relative path crossing layers | same rule after resolution |
| Off-transport `fetch` | `DEP-DENY-06` |
| `@openagent/ai/internal` from sidecar | `DEP-DENY-09` |
| Injected cross-layer cycle | `ARCH-CYCLE-CROSS-BOUNDARY` with path |
| Intra-layer cycle | advisory only, exit `0` |
| Unclassified workspace member | `ARCH-UNCLASSIFIED-MEMBER` |
| Missing optional `apps/cli` | exit `0`, `skippedTargets` entry, never silently absent |
| Duplicate ownership category | `ARCH-OWNERSHIP-DUPLICATE` |
| Deferred category without trigger | `ARCH-OWNERSHIP-DEFERRED-INCOMPLETE` |
| Package export drift | `ARCH-CONTRACT-EXPORT-DRIFT` |
| SSE event drift | `ARCH-CONTRACT-EVENT-DRIFT` |
| IPC command drift | `ARCH-CONTRACT-IPC-DRIFT` |
| Simulated real tool | `ARCH-READINESS-REAL-TOOL` |
| `execute` outside dispatch | `ARCH-TOOL-AUTHORITY` |
