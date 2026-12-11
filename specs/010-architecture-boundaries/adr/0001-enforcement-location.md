# ADR 0001 - Architecture enforcement lives in a separate checker

**Status**: Accepted (2026-12-10) | **Resolves**: OD-01 | **Feature**: `010-architecture-boundaries`

## Context

The repository needs cross-file rules (prohibited edges, cycles, ownership, contract drift, readiness). Today only `scripts/lint.ts` enforces architecture-adjacent rules, as per-file AST checks. Some lint targets are silently skipped when missing (`ENOENT`), imports are read only from `ImportDeclaration` string literals, and there is no graph analysis or test suite.

## Decision

Add `scripts/architecture/check.ts` as an independent, typed checker using the TypeScript compiler API (already a root devDependency), and chain it from the existing gate:

```json
"lint": "bun run scripts/lint.ts && bun run scripts/architecture/check.ts"
```

Analysis, rule evaluation, and reporting live in `scripts/architecture/`; `scripts/lint.ts` keeps its per-file conventions and rule semantics.

## Consequences

- `bun run lint` remains the single command for contributors and future CI; no new human-facing gate.
- Graph logic gains its own test surface (`bun test scripts/architecture`) instead of becoming untested code inside a style linter.
- One extra process per lint run; measured against a `<= 60 s` bound and a `<= 2x` total-lint bound.
- A resolver bug cannot break style linting, and vice versa.

## Alternatives rejected

Extending `scripts/lint.ts` in place, ESLint + boundaries plugin, `dependency-cruiser`, `madge`, `ts-morph`, regex-only scanning. Reasons and trade-offs: [research.md](../research.md) R-01.
