# Quickstart: Foundation 01 - Architecture Boundaries

**Feature**: `010-architecture-boundaries` | **Date**: 2026-12-10

Reproducible commands for implementing, verifying, and rolling back this feature. Every command runs offline on the development host (Windows or POSIX) with no Docker, provider credentials, or network access.

---

## 1. Preconditions

| Requirement | Check |
|---|---|
| Bun installed | `bun --version` |
| Dependencies installed | `bun install --frozen-lockfile` |
| Correct branch | `git rev-parse --abbrev-ref HEAD` -> `010-architecture-boundaries` |
| TypeScript available (already a devDependency) | `bunx tsc --version` |

No new dependency is installed by this feature.

---

## 2. Capture the baseline **before** changing anything

The baseline must be recorded against the exact revision being modified, including a dirty-tree marker, because in-progress Spec 009 UI work is uncommitted.

```powershell
# Revision and dirty state
git rev-parse HEAD
git status --porcelain

# Gates
bun run typecheck
bun run lint
bun run build:types

# Suites, per workspace (stable attribution)
bun run --cwd packages/ai test
bun run --cwd apps/sidecar test
bun run --cwd apps/desktop test

# Diagnostic only: aggregate run (order-dependent, may OOM)
bun test
```

Record the output in `specs/010-architecture-boundaries/evidence/baseline-failures.txt` as described in `data-model.md` §5.3: suite, command, pass/fail counts, and for each failure only `file`, `testName`, `errorClass`, and the first message line. Never paste full DOM dumps (they are the source of the 8 GiB allocation failure) and never include tokens or credentials.

Expected baseline at specification time (2026-12-10, dirty tree):

| Suite | Result |
|---|---|
| root `bun run typecheck` | exit 0 |
| root `bun run lint` | exit 0, 122 files |
| `packages/ai` | 59 pass / 0 fail |
| `apps/sidecar` | 63 pass / 0 fail |
| `apps/desktop` | 22 pass / 15 fail (pre-existing UI drift) |
| root `bun test` | 135 pass / 24 fail, or abort with an 8 GiB allocation failure |

A different count means the tree changed; re-capture before proceeding.

---

## 3. Attribute desktop failures without weakening anything

```powershell
# Full desktop suite (aggregate failures appear here)
bun run --cwd apps/desktop test

# One file in isolation (proves order dependence)
bun run --cwd apps/desktop test test/workbench-layout.test.tsx
```

Rules for this feature:

- Do **not** change assertions, skip tests, or narrow test discovery to make the suite green.
- Do **not** modify `apps/desktop/src` or any existing `apps/desktop/test/**` file as part of Feature 010. Creating exactly one new additive file, `apps/desktop/test/contract-drift.test.ts` (T043), is permitted; all existing desktop source files and existing desktop test files remain byte-identical. The redesign and its stale tests are separate, uncommitted user work.
- Compare the **failure-name set** before and after, not just the counts. Zero new names is the pass condition (FR-022, SC-007).

---

## 4. Run the architecture check

```powershell
# Human-readable
bun run scripts/architecture/check.ts

# Machine-readable (used by tests and future CI)
bun run scripts/architecture/check.ts --json
```

Expected on a clean tree: `fatal: 0`, `advisory: 0`, exit `0`, and a printed summary with `filesAnalyzed`, `edgesAnalyzed`, `cycles`, `durationMs`.

Expected on a violating fixture: exit `1`, at least one record with `ruleId`, `file`, `line`, `edge`, `message`, and `remediation`.

Gate integration (after Step 5 of the plan):

```powershell
bun run lint   # runs scripts/lint.ts then scripts/architecture/check.ts
```

---

## 5. Prove detection with fixtures (negative tests)

```powershell
bun test scripts/architecture
```

Each case in `contracts/architecture-rules.md` §7 must exist. A useful manual spot-check is to inject a violation into a throwaway copy of the tree and confirm both the rule ID and the exit code:

```powershell
# Fixture: bypass-off-transport-fetch (DEP-DENY-06)
$tmp = Join-Path $env:TEMP "arch-fixture-$(Get-Random)"
Copy-Item -Recurse apps/desktop/src $tmp
"export const x = () => fetch('http://127.0.0.1:1/health')" | Set-Content "$tmp/bypass-off-transport-fetch.ts"
bun run scripts/architecture/check.ts --root (Split-Path $tmp)
Remove-Item -Recurse $tmp
```

The check must report `DEP-DENY-06` and exit non-zero. Never inject fixtures into the real tree.

---

## 6. Verify the split of `agent-tools.ts` is behavior-preserving

```powershell
bun run --cwd apps/sidecar typecheck
bun run --cwd apps/sidecar test
```

The only permitted diff in `apps/sidecar/test/agent.test.ts` is an import path. Routes, SSE events, payload fields, terminal statuses, and error codes must be byte-identical. Confirm by diffing the contract artifacts, not by reading code:

```powershell
git diff --stat -- apps/sidecar/src
```

---

## 7. Verify the client contract

```powershell
bun run --cwd apps/sidecar test test/contract.test.ts
bun run --cwd apps/desktop test test/contract-drift.test.ts
bun run --cwd apps/desktop typecheck
```

`contract.test.ts` must exercise every route in `contracts/client-transport-contract.md` §2 and accept a request through each documented method/path. `contract-drift.test.ts` must fail if an agent event name or terminal status exists on one side only.

---

## 8. Verify ownership registry integrity

```powershell
bun run scripts/architecture/check.ts --json | ConvertFrom-Json | Select-Object -ExpandProperty counts
```

Then deliberately corrupt a copy of `docs/architecture/ownership.json` (duplicate an `id`, delete a `reviewTrigger`, point `ownerModule` at a missing file) and confirm `ARCH-OWNERSHIP-DUPLICATE`, `ARCH-OWNERSHIP-DEFERRED-INCOMPLETE`, and `ARCH-OWNERSHIP-UNKNOWN-MODULE` respectively. Restore the file; never commit a corrupted registry.

---

## 9. Full gate sequence before declaring completion

```powershell
bun run typecheck          # includes scripts typecheck (Step 5)
bun run build:types
bun run lint               # style lint + architecture check
bun run test               # per-workspace suites + architecture suite
```

Acceptance:

| Gate | Required result |
|---|---|
| `typecheck` | exit 0 |
| `build:types` | exit 0 |
| `lint` | exit 0, architecture check included |
| `packages/ai` | 59/59 |
| `apps/sidecar` | 63/63 (plus any additive contract tests) |
| `apps/desktop` | exactly the recorded 15 failures, zero new names |
| architecture fixtures | all pass |
| runtime | architecture check `<= 60 s` |

Anything less is recorded as an open item in the verification record. A red desktop suite is **not** a waiver for the rest of the gates.

---

## 10. Runtime and environment notes

| Topic | Note |
|---|---|
| Desktop runtime verification | Not applicable: this feature changes no UI, IPC, or runtime behavior (NFR-007). The existing baseline failures are recorded, not re-verified here. |
| Hosted CI | None exists. All gates are executed locally from `package.json` scripts; the architecture check is CI-ready because it needs only Bun and the repository. |
| Docker | Never required by the check. Sandbox integration remains out of scope; only the static readiness gate is added. |
| Secrets | The checker reads only source text and JSON manifests. It must never print environment values or credential files. |

---

## 11. Rollback

The feature is additive except for the `agent-tools.ts` split and two script entries in `package.json`.

1. Revert `package.json` scripts to `"lint": "bun run scripts/lint.ts"` and `"test": "bun test"`.
2. Restore `apps/sidecar/src/agent-tools.ts` from git and revert the import-path changes in `agent-runtime.ts`, `server.ts`, and `agent.test.ts`.
3. Delete `scripts/architecture/`, `docs/architecture/`, and the additive test files and spec documents.
4. Confirm `bun run typecheck`, `bun run lint`, `packages/ai`, and `apps/sidecar` return to the recorded baseline.

Rollback must not be used to hide a violation; a failing architecture check is resolved by fixing the edge or recording a reviewed exception.
