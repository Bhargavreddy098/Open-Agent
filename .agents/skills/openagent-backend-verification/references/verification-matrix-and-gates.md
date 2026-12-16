# OpenAgent Backend Verification Matrix & Gates

## 1. Authoritative Verification Commands (`package.json`)

| Gate | Command | What It Verifies |
|---|---|---|
| Static style & native isolation | `bun run scripts/lint.ts` | TS AST rules (`no-any`, `no-nested-ternary`, `async-await-boundary`, `no-silent-catch`, `esm-only`, `no-var`, `no-nested-parameters-type`, `ui-isolation`), `native-no-web-files` |
| Skill provenance & integrity | `bun run check:skills` | `skills-lock.json`, `skills-manifest.json`, SHA-256-LF hashes, licenses, frontmatter, references, instruction matrices |
| Architecture boundaries | `bun run check:arch` | `DEP-ALLOW-*`, `DEP-DENY-*`, `ARCH-OWNERSHIP-*`, `ARCH-CONTRACT-*`, cycle detection |
| Full lint gate | `bun run lint` | Runs all 3 gates above in sequence |
| Type checking | `bun run typecheck` | `packages/ai`, `apps/sidecar`, and `tsconfig.scripts.json` (`tsc --noEmit`) |
| Declaration emit | `bun run build:types` | `packages/ai/tsconfig.build.json` (`dist/*.d.ts`) |
| Test suite | `bun test` | Unit, type, architecture, skill, sidecar, sandbox, Bifrost, and Freehand suites |
| Release packaging | `bun run desktop:package` | Bundles `dist/native-windows/sidecar/main.js` + native binary |

## 2. Profiling & Query-Plan Discipline

- Measure baseline p50/p95 latency or memory over repeated fixed-input runs before optimizing.
- Inspect SQLite queries with `EXPLAIN QUERY PLAN <sql>` to verify index usage (`events_session_position`, `approvals_pending_expiry`) instead of guessing.
- Profile Bun hot paths with `bun --cpu-prof` / `bun --heap-prof` on representative payloads and revert changes that do not beat run-to-run noise.

## 3. Fault-Injection Checklist

- Split SSE frames mid-UTF-8 and mid-line (`parseSSEStream`).
- Race `AbortSignal` / `POST /v1/agent/runs/:runId/cancel` against stream completion (`run-finish` emitted exactly once).
- Simulate lost Bifrost response after `connect` / `rotate` / `disconnect` and verify `recover` reconciles cleanly.
- Inject symlink/junction paths and `DOCKER_HOST` overrides into sandbox tests and verify fail-closed rejection.
