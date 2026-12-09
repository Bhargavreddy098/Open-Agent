# Research: Sandbox Lifecycle, Root Pinning, and Runtime Enforcement Remediation

**Feature**: `007-sandbox-remediation`  
**Date**: 2026-12-09  
**Inputs**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/spec.md) and the six findings extracted from the Feature 007 interrogation report

## 1. Provision-Window Race & In-Flight Cancellation Synchronization (Finding 1)

- **Decision**: Introduce synchronous per-`runId` reservation (`pendingProvisions`) and serialized per-`runId` disposal (`pendingDisposals`) in `SandboxManager`, combined with optional `AbortSignal` propagation on `ProvisionOptions` and a mandatory post-`provision()` `invalidatedRuns` re-check.
- **Rationale**:
  - `SandboxManager.provisionRun()` currently checks `activeRuns.has(runId)` before `await this.backend.provision(options)` and only writes `activeRuns.set(runId, identity)` after provisioning finishes (~2.7s on live Kiri). Two concurrent calls both pass the guard and create two containers, overwriting the first handle.
  - Reserving `runId` synchronously before the first `await` guarantees mutual exclusion across the entire provisioning window and rejects concurrent duplicates with `SandboxErrorCode.PolicyViolation`.
  - Tracking the active `Promise` and `AbortController` in `pendingProvisions` allows `cancelRun(runId)` and `disposeRun(runId)` to signal cancellation immediately, await settlement of the in-flight provision, and dispose any created container before resolving.
  - Because external or custom `SandboxBackend` implementations may ignore `ProvisionOptions.signal` or settle concurrently with cancellation, `provisionRun()` must still re-check `invalidatedRuns.has(runId)` immediately after `backend.provision()` returns and dispose the container before throwing `SandboxErrorCode.Disposed`.
- **Alternatives Considered**:
  - *Coalescing concurrent `provisionRun()` calls onto one shared promise*: Rejected because existing sequential duplicate-run behavior throws `PolicyViolation`; rejecting concurrent duplicates keeps error semantics consistent regardless of overlap timing.
  - *Best-effort fire-and-forget cancellation during provision*: Rejected because it reproduces Finding 1b (returning success while a container starts and survives).

## 2. Fail-Closed, Retryable Disposal & Strict Absence Inspection (Findings 2 & 4)

- **Decision**:
  1. Split container invalidation (`invalidatedContainers`) from retirement (`retiredContainers`): mark a container invalidated immediately when disposal starts so `execute()` and `cancel()` refuse new work, but ONLY add to `retiredContainers`, remove from `activeContainers`/`activeRuns`, purge the snapshot, and clear `leakedContainers` once removal AND definitive absence verification both succeed.
  2. Retain leaked provisioning-failure containers as owned and retryable: when `removeContainerAfterFailure()` fails to confirm absence after a failed `provision()`, keep the container in `leakedContainers` and record its `OwnedContainer` metadata in `activeContainers` (without marking it in `retiredContainers`), so `getLeakedContainers()`, `status()`, and `dispose(containerId)` (as well as `SandboxManager.getLeakedContainers()` / `reapLeakedContainers()`) can inspect and retry disposal even though no active manager run exists.
  3. Replace generic `inspectRes.exitCode !== 0` absence assumptions in both `removeContainerAfterFailure()` and `dispose()` with `isDefinitiveMissingContainerInspect(result)`, which returns `true` only when `exitCode !== 0`, `!timedOut`, `!aborted`, `spawnError === undefined`, and stdout/stderr matches explicit "no such container" / "no such object" patterns.
  4. Update `DockerSandboxBackend.status()` so containers in `leakedContainers` (or failed-disposal active entries) inspect the live engine rather than returning `"disposed"` prematurely due to `invalidatedContainers.has(id)`.
- **Rationale**:
  - Currently `DockerSandboxBackend.dispose()` writes `retiredContainers.add(containerId)` and deletes `activeContainers` before `docker container rm -f`, so a failed removal permanently short-circuits retries and hides the leak, while `SandboxManager.disposeRun()` deletes `activeRuns` in `finally` causing `getRunStatus()` to falsely return `"disposed"`.
  - Similarly, `removeContainerAfterFailure()` treats any nonzero `container inspect` exit (daemon outage, permission error, spawn failure) as "absent", discarding `removalError` and skipping `leakedContainers.add(containerId)`.
  - Preserving `activeContainers` / `activeRuns` until verified absent keeps `dispose()` / `disposeRun()` retryable, keeps `getLeakedContainers()` accurate, and ensures `getRunStatus()` reports `"running"` or `"failed"` until absence is confirmed.
- **Alternatives Considered**:
  - *Purging the host snapshot immediately in `finally` even on failed container removal*: Rejected because deleting the bind-mount host directory out from under a surviving container creates inconsistent state and prevents clean retry accounting; purging only upon confirmed removal (or retaining the leak record until retry succeeds) is safer.
  - *Matching generic `"not found"` on `container inspect`*: Rejected because `"docker: command not found"` or `"file not found"` from spawn/CLI errors would be misclassified as container absence.

## 3. Pinned Authorized Workspace Root Identity (Finding 3)

- **Decision**: Pin the authorized workspace root at `DockerSandboxBackend` construction using `lstatSync(resolvedRoot, { bigint: true })` and `realpathSync(resolvedRoot)`, storing `{ configuredPath, canonicalRoot, dev, ino }`, and defeat both persistent swaps and **swap-and-restore races** during snapshot staging by:
  1. Calling `assertPinnedAuthorizedRoot()` at `provision()` entry, before `copySnapshotTree()`, before opening every directory and every file inside `copySnapshotTree()`, and again after `copySnapshotTree()`;
  2. Opening each file via `fs.open(sourcePath, O_RDONLY | O_NOFOLLOW)` (when `O_NOFOLLOW` is defined) and verifying `fh.stat({ bigint: true })` matches the `lstat` `(dev, ino)` before copying bytes from the opened descriptor, plus re-checking `assertPinnedAuthorizedRoot()` immediately after reading;
  3. Fixing `authorizeWorkspaceDirectory()` to `lstat` the configured root before resolving `realpath`.
- **Rationale**:
  - Empirical verification on Windows 11 / Bun 1.4.5 confirmed two key facts:
    1. `fs.lstatSync(dir, { bigint: true })` distinguishes a physical directory (`isSymbolicLink: false`, `isDirectory: true`, `(dev, ino)`), an NTFS junction (`isSymbolicLink: true`, `isDirectory: false`, distinct `ino`), and a deleted-and-recreated directory (`isSymbolicLink: false`, distinct `ino`).
    2. `fs.open(dir, "r")` succeeds on Windows/Bun and yields `fh.stat({ bigint: true })`, **but `renameSync(dir, dir.bak)` still succeeds while a directory handle is open**. Therefore, holding an open directory handle alone cannot block a rename-swap-and-restore attack; continuous `assertPinnedAuthorizedRoot()` checks before/during/after traversal paired with `O_NOFOLLOW` descriptor-identity checks on files close the swap-and-restore window.
- **Alternatives Considered**:
  - *Holding an open OS file descriptor (`fs.open`) on the root across the backend lifetime*: On Windows, holding an open directory handle prevents users/tests from deleting temporary workspace roots cleanly on teardown unless an explicit `backend.close()` lifecycle is added everywhere. Checking `(canonicalRoot, dev, ino)` + `lstat().isSymbolicLink()` before and after snapshotting requires no breaking `close()` API and still detects every swap before `docker run`.
  - *Re-checking only `canonicalRoot` string equality*: Vulnerable if an attacker deletes and recreates the directory at the same path or swaps an ancestor; checking `(dev, ino)` catches directory replacement even at the same path.

## 4. Live Temporary Storage Bounds & `noexec` Verification (Finding 5)

- **Decision**:
  1. In `verifyProvisionedContainer()`, execute an inspection command inside the newly provisioned container (`df -k /tmp /var/tmp && cat /proc/mounts`) and enforce:
     - `/tmp` and `/var/tmp` both appear in `/proc/mounts` with filesystem type `tmpfs` and mount options containing `rw`, `noexec`, `nosuid`, and `nodev`.
     - `df -k` reports positive 1K-block capacity `<= 65536` (64 MiB) for `/tmp` and `<= 32768` (32 MiB) for `/var/tmp`.
     - If `/proc/mounts` includes a `size=` option, validate it is likewise within `64 MiB` / `32 MiB`.
  2. Update `probeBoundedTmpfs()` in `verifyCapabilities()` to pass both `/tmp:rw,noexec,nosuid,nodev,size=64m` and `/var/tmp:rw,noexec,nosuid,nodev,size=32m`, run the same `df -k` + `/proc/mounts` + write verification, and report failure if either mount is unbounded or executable.
  3. Extend `FakeDocker` in `apps/sidecar/test/support/fake-docker.ts` to parse `--tmpfs` arguments (defaulting to host-RAM `2097152` KiB if `size=` is omitted by a simulated non-compliant engine) and serve accurate `df -k` + `/proc/mounts` responses for both `exec` and `run --rm` probes.
- **Rationale**:
  - `docker container inspect` `.Mounts` does not expose kernel-enforced tmpfs size limits or `noexec` flags, and `HostConfig.Tmpfs` only echoes requested strings. Measuring `/proc/mounts` and `df -k` from inside the container proves actual kernel enforcement, consistent with how `Seccomp: 2` is already verified via `/proc/self/status`.
- **Alternatives Considered**:
  - *Dropping the "bounded" claim from docs and leaving tmpfs unverified*: Rejected in [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/spec.md) because bounded non-executable scratch storage is a stated DoS/execution-prevention control.

## 5. Active Overall Sandbox Lifetime Enforcement (`sandboxTimeoutMs`) (Finding 6)

- **Decision**: Enforce `hostPolicy.sandboxTimeoutMs` in `SandboxManager` starting from provisioning completion (`provisionedAt` = `Date.now()` when `backend.provision()` succeeds and the run is registered in `activeRuns`), setting `deadlineAt = provisionedAt + effectivePolicy.sandboxTimeoutMs`, a per-run `AbortController` wired into every `executeInRun` call, and a scheduled timer (`setTimeout`) that triggers serialized expiration (`invalidate + abort active exec + dispose container`). Zero grace window is permitted at or after `deadlineAt`; expiration disposal completes within `<= 500 ms` post-deadline in offline tests and `<= 3000 ms` post-deadline in live engine tests.
- **Rationale**:
  - Checking `Date.now() >= entry.deadlineAt` synchronously at the start of `executeInRun()` prevents boundary-window execution even if the JS event loop hasn't fired the timer callback yet.
  - Linking a run-level `AbortController` into `ExecuteOptions.signal` (composed with any caller `AbortSignal` via `AbortSignal.any(...)` or coordinated listeners) ensures an active long-running command is killed immediately when the overall sandbox lifetime expires.
  - Storing the timer handle on the run lifecycle entry and clearing it in a unified `clearRunLifetimeTimer(entry)` helper upon `disposeRun()`, `cancelRun()`, command-timeout disposal, or expiration prevents dangling timers and double-disposal races.
- **Alternatives Considered**:
  - *Setting `sleep <sandboxTimeoutMs>` as the container entrypoint instead of `while true; do sleep 60; done`*: Container self-exit would leave dead container metadata behind (`docker ps -a`), would not purge the host snapshot, and would not invalidate `SandboxManager` state or abort in-flight `exec` processes reliably.
  - *Removing `sandboxTimeoutMs` from `SandboxSecurityPolicy`*: Rejected because operators rely on bounded maximum container lifetime.
