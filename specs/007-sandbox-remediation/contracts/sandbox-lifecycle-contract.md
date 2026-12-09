# Contract: Sandbox Lifecycle, Ownership & Cleanup (`SandboxManager` & `DockerSandboxBackend`)

**Feature**: `007-sandbox-remediation`  
**Date**: 2026-12-09  
**Boundary**: Internal trusted sidecar contract (`apps/sidecar/src/sandbox-backend.ts`, `sandbox-manager.ts`, `docker-sandbox-backend.ts`). No HTTP routes, WebView IPC, or model-facing tools.

## 1. Provisioning & Concurrency Contract

### `SandboxManager.provisionRun(runId, workspacePath, policy?)`

- **Pre-conditions (synchronous before first `await`)**:
  - `runId` matches `^[a-zA-Z0-9_-]{1,64}$`.
  - `engineAvailable === true` (else `SandboxErrorCode.EngineUnavailable`).
  - `!invalidatedRuns.has(runId)` (else `SandboxErrorCode.Disposed`).
  - `!activeRuns.has(runId) && !pendingProvisions.has(runId)` (else `SandboxErrorCode.PolicyViolation`: `"Agent run <runId> already has an active or pending sandbox container"`).
  - `enforceHostPolicy(policy)` succeeds before reserving `runId`.
- **Reservation**:
  - Inserts a `PendingProvisionEntry` into `pendingProvisions` synchronously before calling `backend.provision({ policy, runId, workspacePath, signal })`.
- **Post-Provision Cancellation Check**:
  - If `invalidatedRuns.has(runId)` became `true` while `backend.provision()` was in flight:
    - Any returned container MUST be disposed via `backend.dispose(identity.containerId)` before `provisionRun` settles.
    - If disposal fails, the disposal error propagates (and container remains in `leakedContainers`); otherwise `provisionRun` throws `SandboxErrorCode.Disposed`.
- **Lifetime Activation**:
  - Upon registration in `activeRuns`, schedules the overall sandbox lifetime timer for `effectivePolicy.sandboxTimeoutMs`.

## 2. Cancellation & Disposal Contract

### `SandboxManager.cancelRun(runId)` & `SandboxManager.disposeRun(runId)`

- Immediately adds `runId` to `invalidatedRuns` and clears any active lifetime timer.
- If a `PendingProvisionEntry` exists for `runId`:
  - Triggers `pending.abortController.abort()`.
  - Awaits settlement of `pending.promise` (including any post-cancel disposal performed by `provisionRun`) before checking `activeRuns.get(runId)` or returning.
- If an `ActiveRunEntry` exists for `runId` (or an active disposal is already running in `pendingDisposals`):
  - Serializes disposal per `runId` so concurrent `cancelRun` / `disposeRun` / timeout expirations share the same disposal attempt rather than double-deleting or prematurely reporting success.
  - Calls `backend.cancel(containerId)` (for `cancelRun`) and `backend.dispose(containerId)`.
  - **Only if `backend.dispose` resolves cleanly**: deletes `runId` from `activeRuns`.
  - **If `backend.dispose` throws**: retains `runId` in `activeRuns` with `disposalFailed = true` so subsequent `disposeRun(runId)` / `cancelRun(runId)` calls retry removal, and propagates the `SandboxError`.

### `SandboxManager.getRunStatus(runId)`

- If `pendingProvisions.has(runId)`:
  - Returns `{ status: "provisioned", lastActivityAt: 0 }` when not invalidated, or `{ status: "failed", lastActivityAt: 0 }` if cancellation is awaiting in-flight teardown (never `"running"` once invalidated).
- If `activeRuns.has(runId)`:
  - Queries `backend.status(entry.identity.containerId)`.
  - If `entry.disposalFailed` and `backend.status()` returns `"disposed"`, normalizes to `"failed"` (unless absence has been confirmed).
- Only when neither `pendingProvisions` nor `activeRuns` holds `runId` does `getRunStatus` return `{ status: "disposed", lastActivityAt: 0 }`.

## 3. Overall Sandbox Lifetime Contract (`sandboxTimeoutMs`)

- **Start Point & Deadline**: `provisionedAt = Date.now()` is recorded when `backend.provision()` succeeds and the run registers in `activeRuns`. The authoritative deadline is `deadlineAt = provisionedAt + effectivePolicy.sandboxTimeoutMs`.
- **Enforcement & Zero Grace Window**:
  1. Calling `executeInRun(runId, ...)` when `Date.now() >= entry.deadlineAt` is rejected immediately (`0 ms` grace window) with `SandboxErrorCode.TimeoutExceeded`, after triggering/awaiting serialized disposal.
  2. When the `sandboxTimeoutMs` watchdog fires at `deadlineAt`:
     - Marks `runId` in `invalidatedRuns` and `expiredRuns`.
     - Aborts `entry.lifetimeAbortController` (terminating any active `executeInRun` child process).
     - Invokes serialized disposal for `runId`.
- **Cleanup Timing Acceptance Criterion**: Under a `1000 ms` `sandboxTimeoutMs` policy, automatic termination, disposal, run invalidation, and `0` surviving containers complete within `500 ms` of `deadlineAt` (`<= 1500 ms` from `provisionedAt`) in deterministic offline tests, and within `3000 ms` of `deadlineAt` (`<= 4000 ms` from `provisionedAt`) in live container-engine integration tests.
- Calling `disposeRun`, `cancelRun`, or command-timeout disposal clears `lifetimeTimer` in all paths.

## 4. Backend Disposal & Absence Verification Contract

### `DockerSandboxBackend.dispose(containerId)`

- If `!CONTAINER_ID_PATTERN.test(containerId)` -> returns immediately.
- If `retiredContainers.has(containerId)` -> returns immediately (already verified absent).
- If `!activeContainers.has(containerId)` -> throws `SandboxErrorCode.PolicyViolation` (unowned).
- Marks `invalidatedContainers.add(containerId)` immediately, then attempts `docker container rm -f <containerId>` followed by `docker container inspect <containerId>`.
- **Success gate**: ONLY when `rm -f` succeeds (or reports missing/stopped) AND `inspect` satisfies `isDefinitiveMissingContainerInspect(verifyRes)`:
  - removes `containerId` from `activeContainers` and `leakedContainers`;
  - adds `containerId` to `retiredContainers`;
  - purges `owned.snapshotDir`.
- **Failure gate**: If `rm -f` fails OR `verifyRes.exitCode === 0` OR `!isDefinitiveMissingContainerInspect(verifyRes)`:
  - adds `containerId` to `leakedContainers`;
  - does **NOT** add `containerId` to `retiredContainers` and does **NOT** remove `containerId` from `activeContainers`;
  - throws `SandboxError(SandboxErrorCode.ExecutionFailed, ...)` naming `containerId` and the underlying removal/inspect reason.

### `removeContainerAfterFailure(containerId)` & Leaked Provisioning Recovery

- Runs `kill` + `rm -f` + `container inspect`.
- Returns `undefined` **only** when `isDefinitiveMissingContainerInspect(inspectRes)` is `true` (nonzero exit, not timedOut/aborted, no `spawnError`, and stderr/stdout matches `\bno such container\b|\bno such object\b`); in that case, adds `containerId` to `retiredContainers` and purges the snapshot.
- On `inspectRes.exitCode === 0` OR any ambiguous inspect error (permission denied, daemon down, timeout, spawn error):
  - keeps `containerId` in `leakedContainers` and records/retains its `OwnedContainer` entry in `activeContainers` (without adding it to `retiredContainers`) and defers snapshot purge until retry succeeds;
  - returns a non-empty leak reason string combining any `removalError` and the inspect failure so `provision()` surfaces the leak in the thrown error;
  - ensures `backend.getLeakedContainers()`, `backend.status(containerId)`, and `backend.dispose(containerId)` (as well as `SandboxManager.getLeakedContainers()` and `SandboxManager.reapLeakedContainers()`) can discover, inspect, and retry disposal of the leaked container even when no active manager run exists.
