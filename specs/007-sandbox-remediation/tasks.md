# Tasks: Sandbox Lifecycle, Root Pinning, and Runtime Enforcement Remediation

**Input**: Design documents from `/specs/007-sandbox-remediation/`  
**Prerequisites**: [plan.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/plan.md) (required), [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/spec.md) (required), [research.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/research.md), [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/data-model.md), [contracts/](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/contracts/), [quickstart.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/quickstart.md)

**Tests**: Deterministic offline fixtures, live Kiri integration, and permanent defensive regressions derived from the original Finding 1–6 reproduction scripts. The acceptance report records the historical observations and fresh test results.

**Organization**: Tasks are grouped by user story in priority order (`P1` stories first, then `P2` stories) so each increment can be implemented and verified independently. Parallel markers `[P]` are strictly restricted to tasks modifying disjoint files with zero shared-file write races.

## Format: `[ID] [P?] [Story] Description`

- **[P]**: Can run in parallel (strictly disjoint files, no dependencies on incomplete tasks)
- **[Story]**: User story label (`[US1]`–`[US5]`) for story phases only
- Exact repository-relative file paths are included in every task

---

## Phase 1: Setup (Shared Infrastructure)

**Purpose**: Verify the baseline gates and initialize the dedicated offline remediation test file.

- [X] T001 Verify baseline offline quality gates (`bun run typecheck`, `bun run lint`, `bun run --cwd apps/sidecar test`, `bun run apps/sidecar/test/sandbox.adversarial.ts`) pass before remediation edits across `apps/sidecar/src/` and `apps/sidecar/test/` — **closed by approved exception (2026-12-09)**
  - Approved acceptance exception (2026-12-09): no single attributable pre-remediation Git checkout exists (`ff045d5` lacks a tracked sandbox backend; `dc7f1e6` already includes remediation), so the pre-edit four-gate baseline was not executed; archived reviewer observations are accepted as historical baseline context. See [T001 historical baseline](verification-report.md#t001-historical-baseline).
- [X] T002 Create offline remediation regression test scaffold with shared temp/cleanup helpers in `apps/sidecar/test/sandbox.remediation.test.ts` (depends on T001)

---

## Phase 2: Foundational (Blocking Prerequisites)

**Purpose**: Shared backend contract extensions and offline test-fixture instrumentation required across multiple user stories.

**⚠️ CRITICAL**: Complete before implementing User Stories 1–5.

- [X] T003 [P] Add optional `readonly signal?: AbortSignal` to `ProvisionOptions` and default `getLeakedContainers(): ReadonlyArray<string>` method on `SandboxBackend` in `apps/sidecar/src/sandbox-backend.ts`
- [X] T004 [P] Extend `FakeDocker` in `apps/sidecar/test/support/fake-docker.ts` to parse `--tmpfs` mount flags (defaulting omitted `size=` to host RAM), answer `df -k /tmp /var/tmp` and `cat /proc/mounts` in `exec`, execute non-detached `run --rm` capability probes, and inject custom `container inspect` error responses

**Checkpoint**: Shared `SandboxBackend` contract and `FakeDocker` instrumentation ready — user story work can begin.

---

## Phase 3: User Story 1 - Atomic Provisioning & Cancellation Race Protection (Priority: P1) 🎯 MVP

**Goal**: Guarantee at most one container per `runId` under concurrent `provisionRun()` calls and block `cancelRun()` / `disposeRun()` until any in-flight `provisionRun()` settles and its container is destroyed.

**Independent Test**: Offline and live tests issue concurrent `provisionRun()` calls for the same `runId` (verifying `<= 1` created container and `0` survivors after `disposeRun()`), issue `cancelRun()` mid-provision (verifying `cancelRun()` awaits teardown, leaves `0` containers, rejects subsequent `executeInRun()`, and never reports `"running"`), and exercise two concurrent `provisionRun()` calls racing with a third mid-flight `cancelRun()`.

### Tests for User Story 1

- [X] T005 [US1] Write failing-first offline tests for concurrent `provisionRun()` rejection, mid-provision `cancelRun()`/`disposeRun()` waiting and cleanup, two concurrent provisions racing with a third mid-flight `cancelRun()`, and non-`"running"` status in `apps/sidecar/test/sandbox.remediation.test.ts` (depends on T002, T004)

### Implementation for User Story 1

- [X] T006 [P] [US1] Implement `PendingProvisionEntry` (`PendingProvisionEntry.runId`, `PendingProvisionEntry.abortController`, `PendingProvisionEntry.promise` per `specs/007-sandbox-remediation/data-model.md`) with synchronous pre-`await` reservation, post-`provision()` `invalidatedRuns` re-check, and non-swallowed mismatched-identity cleanup errors in `apps/sidecar/src/sandbox-manager.ts` (depends on T003, T005)
- [X] T007 [P] [US1] Honor optional `ProvisionOptions.signal` checkpoints (aborting before `docker run`, triggering failure cleanup if aborted after container creation) in `apps/sidecar/src/docker-sandbox-backend.ts` (depends on T003, T005)
- [X] T008 [US1] Update `cancelRun()`, `disposeRun()`, and `getRunStatus()` to abort and await `PendingProvisionEntry.promise`, serialize per-run disposal via `pendingDisposals`, and report non-`"running"` status for invalidated pending provisions per `specs/007-sandbox-remediation/contracts/sandbox-lifecycle-contract.md` in `apps/sidecar/src/sandbox-manager.ts` (depends on T006, T007)

**Checkpoint**: User Story 1 offline tests pass — concurrent provisioning and mid-provision cancellation races are eliminated.

---

## Phase 4: User Story 2 - Fail-Closed Disposal, Leak Tracking & Accurate Inspection Verification (Priority: P1)

**Goal**: Ensure failed removals (during disposal, cancellation, or failed provisioning) keep leaked containers owned, discoverable, and retryable without false `"disposed"` status, and treat only definitive "no such container" `inspect` errors as proof of absence.

**Independent Test**: Offline tests simulate `container rm` failure followed by retry (verifying leak registration, error propagation, non-`"disposed"` status, and cleanup on retry), simulate failed `provision()` where `removeContainerAfterFailure()` fails (verifying the leaked container stays owned, discoverable via `getLeakedContainers()`, and retryable via `backend.dispose()` / `manager.reapLeakedContainers()` with no active manager run), and simulate non-"no such container" `container inspect` errors during cleanup verification.

### Tests for User Story 2

- [X] T009 [US2] Write failing-first offline tests for failed `disposeRun()`/`cancelRun()` leak tracking, retryable disposal recovery, leaked provisioning container ownership/discovery/retry without an active manager run, non-`"disposed"` status while live, and ambiguous `container inspect` failure leak preservation in `apps/sidecar/test/sandbox.remediation.test.ts` (depends on T005)

### Implementation for User Story 2

- [X] T010 [US2] Implement `isDefinitiveMissingContainerInspect()` (`\bno such container\b|\bno such object\b`, nonzero exit, not timedOut/aborted, no `spawnError`), preserve original removal and inspect errors in `removeContainerAfterFailure()`, retain failed-provision containers as owned/retryable in `BackendContainerRegistry.activeContainers` and `BackendContainerRegistry.leakedContainers` (deferring snapshot purge and withholding `BackendContainerRegistry.retiredContainers`), defer `BackendContainerRegistry.retiredContainers` / `BackendContainerRegistry.activeContainers` removal in `dispose()` until absence is verified, and keep `status()` inspecting `BackendContainerRegistry.leakedContainers` (updating `BackendContainerRegistry.invalidatedContainers` on disposal start) per `specs/007-sandbox-remediation/data-model.md` in `apps/sidecar/src/docker-sandbox-backend.ts` (depends on T007, T009)
- [X] T011 [P] [US2] Update `disposeRun()`, `cancelRun()`, and `getRunStatus()` to retain `ActiveRunEntry` (`ActiveRunEntry.identity`, `ActiveRunEntry.disposalFailed` per `specs/007-sandbox-remediation/data-model.md`) in `activeRuns` on failed `backend.dispose()`, keep retries enabled, prevent `"disposed"` status while `disposalFailed` is `true`, and expose `getLeakedContainers()` / `reapLeakedContainers()` for leaked provisioning containers in `apps/sidecar/src/sandbox-manager.ts` (depends on T008, T010)

**Checkpoint**: User Story 2 offline tests pass — no failed disposal, failed-provision leak, or ambiguous inspect can hide or orphan a surviving container.

---

## Phase 5: User Story 3 - Pinned Authorized Workspace Root Identity (Priority: P1)

**Goal**: Pin the canonical filesystem identity of `authorizedWorkspaceRoot` at backend construction and reject any post-construction replacement with a symlink, junction, or recreated directory — including mid-copy swap-and-restore races — before container creation.

**Independent Test**: Offline tests construct `DockerSandboxBackend` on a physical directory, reject symlink/junction roots at construction, swap the constructed root for a Windows junction/symlink or recreated directory, simulate a mid-copy swap-and-restore race during snapshot traversal, and confirm `provision()` fails with `SandboxErrorCode.PolicyViolation`, purges partial snapshots, and creates zero containers.

### Tests for User Story 3

- [X] T012 [US3] Write failing-first offline tests for construction-time junction/symlink rejection, post-construction root junction swap rejection, delete-recreate root replacement rejection, and mid-copy swap-and-restore race rejection in `apps/sidecar/test/sandbox.remediation.test.ts` (depends on T009)

### Implementation for User Story 3

- [X] T013 [P] [US3] Capture `PinnedAuthorizedRoot` (`PinnedAuthorizedRoot.configuredPath`, `PinnedAuthorizedRoot.canonicalRoot`, `PinnedAuthorizedRoot.dev`, `PinnedAuthorizedRoot.ino` per `specs/007-sandbox-remediation/data-model.md`) in `DockerSandboxBackend` constructor, enforce `assertPinnedAuthorizedRoot()` at `provision()` entry, before `copySnapshotTree()`, before opening every directory/file during traversal (paired with `O_RDONLY | O_NOFOLLOW` descriptor `stat()` `(dev, ino)` matching and post-read `assertPinnedAuthorizedRoot()`), and after `copySnapshotTree()`, and check `lstat()` on `authorizedRootPath` before `realpath()` in `authorizeWorkspaceDirectory()` per `specs/007-sandbox-remediation/contracts/sandbox-verification-contract.md` in `apps/sidecar/src/docker-sandbox-backend.ts` (depends on T010, T012)

**Checkpoint**: User Story 3 offline tests pass — persistent and swap-and-restore root attacks fail closed before container creation.

---

## Phase 6: User Story 4 - Live Temporary Storage Bounds & Non-Executable Enforcement Verification (Priority: P2)

**Goal**: Verify actual kernel-mounted temporary scratch capacity (`<= 64 MiB` `/tmp`, `<= 32 MiB` `/var/tmp`) and `noexec`/`nosuid`/`nodev`/`rw` flags inside newly provisioned containers and in `probeBoundedTmpfs()`.

**Independent Test**: Offline tests with `FakeDocker` stripping `size=` or `noexec` from `--tmpfs` fail both `provision()` (`SandboxErrorCode.PolicyViolation`, container removed) and `verifyCapabilities()` (`probeBoundedTmpfs` returns `enforced: false`), while compliant configs pass.

### Tests for User Story 4

- [X] T014 [US4] Write failing-first offline tests verifying `provision()` and `verifyCapabilities()` fail closed when an engine drops `size=` or `noexec` on `/tmp` or `/var/tmp` in `apps/sidecar/test/sandbox.remediation.test.ts` (depends on T012)

### Implementation for User Story 4

- [X] T015 [P] [US4] Implement live `df -k /tmp /var/tmp && cat /proc/mounts` parsing and validation against `TmpfsMountSpec` (`TmpfsMountSpec.mountPoint`, `TmpfsMountSpec.fstype`, `TmpfsMountSpec.maxCapacityKiB`, `TmpfsMountSpec.requiredOptions` per `specs/007-sandbox-remediation/data-model.md`) inside `verifyProvisionedContainer()` and `probeBoundedTmpfs()` (mounting both `/tmp` and `/var/tmp` in the probe) per `specs/007-sandbox-remediation/contracts/sandbox-verification-contract.md` in `apps/sidecar/src/docker-sandbox-backend.ts` (depends on T013, T014)

**Checkpoint**: User Story 4 offline tests pass — unverified or unbounded tmpfs mounts are rejected at provision and capability-probe time.

---

## Phase 7: User Story 5 - Active Overall Sandbox Lifetime Enforcement (Priority: P2)

**Goal**: Enforce `sandboxTimeoutMs` measured from `provisionedAt` (`deadlineAt = provisionedAt + sandboxTimeoutMs`) with zero execution grace at/after `deadlineAt`, automatically aborting active commands, disposing expired sandboxes within timing bounds (`<= 500 ms` post-deadline offline, `<= 3000 ms` live), and cleaning up timers deterministically.

**Independent Test**: Offline tests provision runs under a `1000 ms` `sandboxTimeoutMs` policy, verify idle expiration completes disposal within `<= 1500 ms` from `provisionedAt` and rejects subsequent `executeInRun()` with `SandboxErrorCode.TimeoutExceeded`, verify active `executeInRun()` aborts at `deadlineAt`, verify `0 ms` grace at/after `deadlineAt`, verify expiration racing manual `disposeRun()`, verify failed automatic lifetime disposal records the leak without `"disposed"` status, and verify manual `disposeRun()`/`cancelRun()` clears timers cleanly.

### Tests for User Story 5

- [X] T016 [US5] Write failing-first offline tests for `provisionedAt`-based `sandboxTimeoutMs` idle expiration (`<= 500 ms` post-deadline), active command abort at `deadlineAt`, `0 ms` grace at/after `deadlineAt`, expiration racing manual `disposeRun()`, failed automatic expiration disposal leak tracking, and deterministic timer teardown on manual disposal/cancellation in `apps/sidecar/test/sandbox.remediation.test.ts` (depends on T014)

### Implementation for User Story 5

- [X] T017 [P] [US5] Enforce `ActiveRunEntry.policy`, `ActiveRunEntry.provisionedAt`, `ActiveRunEntry.deadlineAt`, `ActiveRunEntry.lifetimeTimer`, and `ActiveRunEntry.lifetimeAbortController` (per `specs/007-sandbox-remediation/data-model.md`) in `SandboxManager`: record `provisionedAt` on `activeRuns` registration, schedule overall deadline timer for `sandboxTimeoutMs`, enforce `0 ms` grace via `Date.now() >= deadlineAt` and compose `lifetimeAbortController.signal` in `executeInRun()`, serialize automatic expiration disposal with manual `disposeRun()`/`cancelRun()`, throw `SandboxErrorCode.TimeoutExceeded` after expiration, and clear timers in all exit paths in `apps/sidecar/src/sandbox-manager.ts` (depends on T011, T016)

**Checkpoint**: User Story 5 offline tests pass — all 6 interrogation findings are remediated and covered offline.

---

## Phase 8: Live Kiri Integration, Adversarial Regression Tests, Builds & Documentation

**Purpose**: Verify the remediations against Kiri and the archive-derived regression tests, run all production builds and quality gates, confirm zero container and snapshot leaks, and record the evidence.

- [X] T018 Add live Kiri integration tests covering concurrent `provisionRun()`, mid-provision `cancelRun()`, post-construction root junction swap + swap-and-restore verification, live `/tmp`+`/var/tmp` bounds/`noexec`, and `1000 ms` `sandboxTimeoutMs` expiration (`<= 4000 ms` total from `provisionedAt`) in `apps/sidecar/test/sandbox.kiri.integration.ts` (depends on T008, T011, T013, T015, T017)
- [X] T019 Run all offline quality, test, adversarial, Rust, and production build gates (`bun run typecheck`, `bun run lint`, `bun run build:types`, `bun build apps/sidecar/src/main.ts --outdir "$env:TEMP\openagent-sidecar-build" --target bun`, `bun run --cwd apps/desktop build`, `bun run --cwd packages/ai test`, `bun run --cwd apps/sidecar test`, `bun run --cwd apps/desktop test`, `bun run apps/sidecar/test/sandbox.adversarial.ts`, and Rust `cargo fmt --check` / `cargo clippy --all-targets -- -D warnings` / `cargo test`) per `specs/007-sandbox-remediation/quickstart.md` (depends on T018)
- [X] T020 Run live Kiri integration suite (`bun test --cwd apps/sidecar ./test/sandbox.kiri.integration.ts`) and verify `docker --context kiri ps -a --filter name=agent-run-` and `%TEMP%\openagent-sandbox-snapshots` are empty per `specs/007-sandbox-remediation/quickstart.md` (depends on T019)
- [X] T021 Review the original reproduction scripts and historical observations in the four supplied archives, translate Findings 1–6 into permanent defensive regressions, and run them in isolation against the remediated sidecar. Record historical and fresh evidence and verify cleanup (depends on T020).
  - Approved acceptance alternative (2026-12-09): source review of the 30 archived scripts was translated into 22 permanent defensive regression tests in `apps/sidecar/test/sandbox.remediation.test.ts` (22/22 passed offline using synthetic workspaces and an in-memory Docker runner); the original archive reproduction scripts were not executed directly. See [T021 archive-derived regression evidence](verification-report.md#t021-archive-derived-regression-evidence).
- [X] T022 Write post-remediation verification summary in `specs/007-sandbox-remediation/verification-report.md` recording remediated invariants, historical adversarial observations, fresh regression evidence, production build gates, and observed test/live Kiri verification results (depends on T021).
  - Feature 007 closed for the verified **Windows + Kiri** development scope on 2026-12-09; **Linux runtime verification** remains retained as a separate outstanding requirement. See [Acceptance decision & scope closure](verification-report.md#acceptance-decision--scope-closure).

---

## Dependencies & Execution Order

### Phase Dependencies

- **Setup (Phase 1)**: `T001` baseline check → `T002` test scaffold.
- **Foundational (Phase 2)**: Depends on Phase 1 — `T003` (`sandbox-backend.ts`) and `T004` (`fake-docker.ts`) run in parallel (`[P]`).
- **Single-Writer Ordering on Test File (`apps/sidecar/test/sandbox.remediation.test.ts`)**: `T002` → `T005` → `T009` → `T012` → `T014` → `T016` (never concurrently edited).
- **Single-Writer Ordering on `apps/sidecar/src/sandbox-manager.ts`**: `T006` → `T008` → `T011` → `T017`.
- **Single-Writer Ordering on `apps/sidecar/src/docker-sandbox-backend.ts`**: `T007` → `T010` → `T013` → `T015`.
- **Verification & Docs (Phase 8)**: `T018` → `T019` → `T020` → `T021` → `T022`.

### Parallel Opportunities (Strictly Disjoint Files Only)

- `T003` (`apps/sidecar/src/sandbox-backend.ts`) ∥ `T004` (`apps/sidecar/test/support/fake-docker.ts`).
- `T006` (`apps/sidecar/src/sandbox-manager.ts`) ∥ `T007` (`apps/sidecar/src/docker-sandbox-backend.ts`) after `T003` and `T005`.
- `T011` (`apps/sidecar/src/sandbox-manager.ts`) ∥ `T013` (`apps/sidecar/src/docker-sandbox-backend.ts`) after `T008`, `T010`, and `T012`.
- `T015` (`apps/sidecar/src/docker-sandbox-backend.ts`) ∥ `T017` (`apps/sidecar/src/sandbox-manager.ts`) after `T011`, `T013`, `T014`, and `T016`.

---

## Implementation Strategy

### MVP First (User Story 1 Only)

1. Complete Phase 1 (`T001`–`T002`) and Phase 2 (`T003`–`T004`).
2. Complete Phase 3 (`T005`–`T008`, User Story 1).
3. **STOP and VALIDATE**: Run `bun test --cwd apps/sidecar ./test/sandbox.remediation.test.ts` + `bun run --cwd apps/sidecar test` to confirm provision-window races are closed without regressions.

### Incremental Delivery

1. Deliver **US1** (`T005`–`T008`) — closes Finding 1 (concurrent provision & mid-provision cancel races).
2. Deliver **US2** (`T009`–`T011`) — closes Findings 2 & 4 (retryable disposal, leaked provisioning recovery without active run, strict inspect absence).
3. Deliver **US3** (`T012`–`T013`) — closes Finding 3 (pinned authorized root identity & swap-and-restore defense).
4. Deliver **US4** (`T014`–`T015`) — closes Finding 5 (live tmpfs bounds & `noexec` verification).
5. Deliver **US5** (`T016`–`T017`) — closes Finding 6 (`provisionedAt`-anchored `sandboxTimeoutMs` enforcement with `0 ms` grace).
6. Execute **Phase 8** (`T018`–`T022`) — live Kiri integration, all offline/Rust/production build gates, permanent regressions derived from the archived findings, and the verification report.
