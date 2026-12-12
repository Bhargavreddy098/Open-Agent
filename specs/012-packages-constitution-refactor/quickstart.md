# Quickstart: Packages Constitution Refactor Validation

**Feature**: 012-packages-constitution-refactor
**Date**: 2026-12-12

Runnable validation for each delivery slice and for final closure. Run from the repository root unless noted. No live provider credentials are used at any step (Core Principle VI).

## Prerequisites

- Bun workspace installed (`bun install` from repo root if needed)
- Clean baseline recorded before slice work begins (Step 1)

## Step 1 — Record the baseline (once, before any slice)

```powershell
bun run typecheck          # workspace strict TS: packages/ai + sidecar + desktop + scripts
bun run lint               # constitution AST lint (no var/require/silent catch/nested .then, zero @opencode/ai, zero @openagent/ai in desktop)
bun test packages/ai       # expected at audit: 59 pass / 0 fail, 515 expects, 21 files
bun --cwd apps/sidecar test  # consumer oracle; record pass count as the slice baseline
```

Expected: typecheck and lint green; packages suite 59/59. Any pre-existing failure is recorded as baseline (spec Assumptions) — never silently fixed or hidden inside a slice.

## Step 2 — Per-slice validation loop (every slice, research R-04 order)

Slices: (1) `core/` → (2) public surfaces/types → (3) `registry/` + `providers/` → (4) `apis/` → (5) `runtime/` → (6) sidecar adaptations (only if required) + docs/matrix closure.

```powershell
bun run typecheck
bun run lint
bun test packages/ai
bun --cwd apps/sidecar test   # mandatory for slices 2 and 6 (surface-touching), recommended for all
```

Expected per slice: all green; packages suite still 59/59 (new drift/boundary tests added in slice 2 increase the count — record the new total, never a decrease without justification).

## Step 3 — Structural audits (slices 1–2, re-run at closure)

Duplicated type-name inventory — must trend to zero unjustified duplicates (FR-008 / SC-003):

```powershell
$pub = Select-String -Path packages/ai/src/public-types.ts -Pattern '^export (interface|type) (\w+)' | ForEach-Object { $_.Matches[0].Groups[2].Value }
$core = Get-ChildItem packages/ai/src/core/*.ts | ForEach-Object { Select-String -Path $_.FullName -Pattern '^export (interface|type) (\w+)' | ForEach-Object { $_.Matches[0].Groups[2].Value } }
$pub | Where-Object { $core -contains $_ }   # baseline: 39 names; target: only justified mirrors, each drift-tested
```

Machine-trace / style scan — expected zero findings (FR-002/FR-004):

```powershell
Select-String -Path (Get-ChildItem -Recurse packages/ai/src -Include *.ts) -Pattern '\.then\(|: any\b|as any|\<any\>|\bvar |require\(|TODO|FIXME|DO NOT EDIT|@generated'
```

Surface-leak check — root declarations stay Effect-free (Core II):

```powershell
bun run --cwd packages/ai build:types
bun test packages/ai/test/types   # includes root-no-effect boundary tests
```

## Step 4 — Hand-written review gate (SC-004, per slice)

A reviewer who is **not the author** of the change walks the changed files against the written checklist and records pass/fail per file:

1. Naming/idioms consistent with neighboring hand-written modules in the repo.
2. Comments intent-only: explain intent, non-obvious decisions, public-contract behavior; zero line-narrating comments (clarify Q2).
3. Zero generated markers, placeholder/TODO scaffolding, or copy-pasted blocks that should be written once (FR-004).
4. No file split without a clarified responsibility boundary (Core VIII).
5. Every advanced concept in changed files traces to a Core II/III/VIII mandate in the inventory, or is removed (FR-005).

Expected: 100% of changed files pass; failures return to the slice author before the slice closes.

## Step 5 — Closure checks (final slice)

```powershell
bun run typecheck; bun run lint; bun test packages/ai; bun --cwd apps/sidecar test
```

Plus: duplicated-type inventory shows only justified, drift-tested mirrors; `docs/architecture-coverage.md` 012 rows updated from `Planned` to delivered evidence with the exact revision, commands, and results (SC-006); architecture docs updated in the same slice as any boundary change (FR-009).

**Expected outcomes mapping**: Step 1–2 → SC-002/SC-005 (behavior oracle green); Step 3 → SC-001/SC-003 (constitution + concept/type inventories clean); Step 4 → SC-004 (hand-written gate); Step 5 → SC-006 (matrix evidence linked). No Tauri/Desktop runtime run is required: this feature changes no UI, IPC, or wire behavior (spec Frontend Architecture Impact).
