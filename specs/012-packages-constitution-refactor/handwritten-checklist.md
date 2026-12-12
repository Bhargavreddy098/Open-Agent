# Hand-Written Review Checklist: Packages Constitution Refactor

**Feature**: 012-packages-constitution-refactor
**Source**: `quickstart.md` Step 4 (SC-004)
**Reviewer rule**: The reviewer MUST NOT be the author of the change under review. A reviewer who is not the author walks each changed file and records pass/fail per file in `handwritten-review.md`.

**Scope**: 100% of changed files under `packages/ai/src/` (added or modified relative to the T002 baseline revision/dirty list in `research.md`).

## Checklist (applied per file)

1. [ ] **Naming/idiom consistency** — names, idioms, and file organization match neighboring hand-written modules in the repo and the repository's established human conventions.
2. [ ] **Intent-only comments** — comments explain intent, non-obvious decisions, and public-contract behavior only; comments that merely restate what the next line of code obviously does are removed (no line narration, no generated headers, no placeholder scaffolding).
3. [ ] **Zero machine-production traces** — no "do not edit"/generated headers, no TODO/FIXME scaffolding left behind, no `@generated`/`DO NOT EDIT` markers, no copy-pasted blocks that a human author would have written once and reused (FR-004).
4. [ ] **No unjustified file split** — no file was split without a clarified responsibility boundary, owner, public entry point, and dependency direction (Core VIII; relocation alone is not modularization).
5. [ ] **Advanced-concept traceability** — every advanced concept in the changed file traces to a Core II/III/VIII mandate in `concept-inventory.md`, or is marked `disposition: remove` and removed (FR-005).

## Per-file review record

| File | Reviewer (not author) | C1 naming/idiom | C2 intent-only comments | C3 zero machine traces | C4 no unjustified split | C5 concept traceable | Result |
|------|-----------------------|-----------------|-------------------------|------------------------|-------------------------|----------------------|--------|
| | | | | | | | |
| | | | | | | | |

**Gate**: 100% of changed files pass all five criteria before US2 closes (T022/T036). Any failure returns the file to the slice author (T019–T021) before the slice closes.
