# Phase 1 Data Model: 013-foundation-gates-and-freehand-baseline

**Spec:** [spec.md](spec.md) | **Research:** [research.md](research.md)

This feature introduces zero SQLite schema migrations (`LifecycleStore` remains at `user_version = 1`) and zero runtime HTTP/SSE/IPC payload mutations. It defines governance, verification, and upstream-pinning records stored in versioned documentation and checked by scripts.

## Entities

### 1. `BaselineRecord` (`docs/freehand/baseline-5.0.md`)
- **Owner:** OpenAgent maintainers (`013` verification evidence)
- **Fields:**
  - `revision`: full Git commit SHA (`HEAD`) and branch (`feature/freehand-integration`)
  - `capturedAt`: ISO-8601 timestamp
  - `checks`: array of `{ gateId, command, exitCode, scope, passedCount, failedCount, skippedCount, status: "passed" | "failed" | "open-blocker", notes? }`
  - `regressionGates`: preserved identifiers (`sidecar.test.ts`, `agent.test.ts`, `chat-session.test.tsx`, `chat-streaming.test.tsx`, `agent-run.test.tsx`)
  - `openBlockers`: list of environmental blockers (e.g., Windows `0xc5585011` ETW profiling privilege, Linux `/proc/self/fd` qualification deferred to Linux host)
- **Validation Rules:** Every check result MUST cite the exact command, tested revision, and counts; mocked/filtered scopes and failing/skipped checks MUST NOT be reported as full passes (Constitution Frontend IX).

### 2. `PinnedUpstreamManifest` (`integrations/freehand/VERSION`, `requirements.lock.txt`)
- **Owner:** `integrations/freehand/`
- **Fields:**
  - `submodulePath`: `"third_party/freehand"`
  - `commit`: `"67a968330f376e5b3791e2778caf27cd908c5781"`
  - `packageVersion`: `"0.1.5"`
  - `acpProtocolVersion`: `1`
  - `pythonMinimum`: `">=3.10"` (verified `3.12.16` in WSL2 `~/freehand-venv`)
  - `license`: `"MIT"` (`LICENSE` + `THIRD_PARTY_NOTICES.md` present)
  - `lockSource`: `"third_party/freehand/uv.lock"` -> exported read-only to `integrations/freehand/requirements.lock.txt`
- **State Transitions:** `unverified` -> `verified` (passes `verify-freehand-env.sh`: submodule clean, lock matches, `freehand --version == 0.1.5`, `test_acp.py` passes, ACP `initialize` returns expected capabilities without credentials).

### 3. `PatchSeriesManifest` (`integrations/freehand/patch-series.json`)
- **Owner:** `integrations/freehand/`
- **Fields:**
  - `schemaVersion`: `1`
  - `upstreamCommit`: `"67a968330f376e5b3791e2778caf27cd908c5781"`
  - `integrationMode`: `"wrapper-first"`
  - `envGateVariable`: `"OPENAGENT_BRIDGE_MODE"`
  - `patches`: `Array<{ id: string; file: string; targetUpstreamFiles: string[]; rationale: string; status: "planned" | "applied" | "superseded" }>` (initially `[]` in `013`)
- **Invariants:** Submodule working tree (`third_party/freehand`) MUST remain clean (`git status --porcelain` empty inside submodule) across all `013` checks; patches are additive only in later specs (`014`+) if wrapper subclassing cannot reach a seam.

### 4. `CheckReport` (`scripts/architecture/report.ts` & `check.ts`)
- **Owner:** `scripts/architecture/`
- **Existing Schema:** `violations: ArchitectureViolation[]`, `skippedTargets: SkippedTarget[]`, `exceptionsApplied: ExceptionApplied[]`, `counts: { fatal, advisory, filesAnalyzed, edgesAnalyzed, cycles }`, `durationMs: number`, `exitCode: 0 | 1`
- **Invariants:** `filesAnalyzed > 0` on non-empty workspace; `exitCode === 1` iff `counts.fatal > 0`; fail closed on any unclassifiable workspace member, overlapping source root, or missing governance file.

### 5. `FoundationGateStatus` (`docs/architecture/layers.json` & `docs/architecture-coverage.md`)
- **Owner:** Architecture governance (`010` + `013`)
- **Invariants in `013`:**
  - `layers.json` `readiness.realToolsEnabled === false`, `sandboxIntegrated === false`, `permissionEnginePresent === false`, `fixtureToolsAllowed === true` (MUST remain closed in `013`!).
  - `ownership.json` keeps `harness-orchestration`, `permission-decisions`, and `workspace-runtime` as `deferred` until `014`–`016`.
