# Data Model: Sandbox Lifecycle, Root Pinning, and Runtime Enforcement Remediation

**Feature**: `007-sandbox-remediation`  
**Date**: 2026-12-09  
**Source**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/spec.md), [research.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/research.md)

## 1. Entities & State Transitions

### 1.1 `PendingProvisionEntry` (`SandboxManager`)

Represents an in-flight provisioning reservation keyed by `runId` before a container is registered in `activeRuns`.

| Field | Type | Constraints / Invariants |
|---|---|---|
| `runId` | `string` | Matches `^[a-zA-Z0-9_-]{1,64}$`; unique across `pendingProvisions` and `activeRuns` |
| `abortController` | `AbortController` | Triggered immediately if `cancelRun(runId)` or `disposeRun(runId)` arrives mid-provision |
| `promise` | `Promise<void>` | Settles only after `backend.provision()` settles AND any post-cancel cleanup/disposal completes |

**Validation & State Rules**:
- Synchronously inserted into `pendingProvisions` before any `await` in `provisionRun()`.
- Any concurrent `provisionRun(runId, ...)` finding `runId` in `pendingProvisions` or `activeRuns` rejects immediately with `SandboxErrorCode.PolicyViolation`.
- Deleted from `pendingProvisions` only in `finally` after either `activeRuns` registration or post-failure/post-cancel disposal finishes.

---

### 1.2 `ActiveRunEntry` (`SandboxManager`)

Replaces raw `SandboxContainerIdentity` storage in `activeRuns` with lifetime and cancellation metadata.

| Field | Type | Constraints / Invariants |
|---|---|---|
| `identity` | `SandboxContainerIdentity` | `containerId` non-empty, `runId` matches map key; `status` maps spec states (`"provisioned"` for pending/provisioning, `"running"` while active, `"failed"` for error/leaked or cancelling awaiting teardown, `"disposed"` only after verified removal) |
| `policy` | `SandboxSecurityPolicy` | Frozen policy captured at provision time |
| `provisionedAt` | `number` | Epoch ms recorded when provisioning completes and the run registers in `activeRuns` |
| `deadlineAt` | `number` | Epoch ms (`provisionedAt + policy.sandboxTimeoutMs`); zero grace window after this timestamp |
| `lifetimeTimer` | `ReturnType<typeof setTimeout> \| undefined` | Cleared deterministically on disposal, cancel, command timeout, or expiration |
| `lifetimeAbortController` | `AbortController` | Aborted when `deadlineAt` expires so active `executeInRun` calls terminate immediately |
| `disposalFailed` | `boolean` | `true` when a prior `dispose` / `cancel` removal failed; keeps entry retryable and prevents `"disposed"` status |

**Status Mapping Note**: Spec conceptual progression (`pending / provisioning`, `running`, `cancelling`, `disposed`, `error/leaked`) maps directly onto `SandboxContainerIdentity["status"]` (`"provisioned"`, `"running"`, `"failed"` while cancelling awaiting teardown or when leaked/errored, and `"disposed"` only after confirmed absence).

**Run Lifecycle State Transitions**:
```text
[unseen]
  ──(provisionRun starts)──> [pendingProvisions]
  ──(provision ok & !invalidated)──> [activeRuns (running)]
  ──(cancelRun / disposeRun / lifetime expired / command timeout)──> [pendingDisposals]
      ├──(backend.dispose succeeds & absence confirmed)──> [disposed / invalidatedRuns]
      └──(backend.dispose fails)──> [activeRuns (disposalFailed=true) + leakedContainers]
                                       └──(retry disposeRun / cancelRun succeeds)──> [disposed]

[pendingProvisions]
  ──(cancelRun / disposeRun during provision)──> [invalidatedRuns + abortController.abort()]
      ├──(provision rejects before create)──> [disposed]
      └──(provision resolves with container)──> [backend.dispose(id)]
          ├──(dispose succeeds)──> [disposed]
          └──(dispose fails)──> [activeRuns (disposalFailed=true) + leakedContainers]
```

---

### 1.3 `PinnedAuthorizedRoot` (`DockerSandboxBackend`)

Immutable initialization-time identity of `authorizedWorkspaceRoot`.

| Field | Type | Constraints / Invariants |
|---|---|---|
| `configuredPath` | `string` | Absolute normalized path without Windows extended `\\?\` prefix |
| `canonicalRoot` | `string` | Resolved `realpathSync(configuredPath)` at construction |
| `dev` | `bigint` | Filesystem device ID from `lstatSync(configuredPath, { bigint: true })` |
| `ino` | `bigint` | Directory inode / NTFS File Reference Number from `lstatSync(configuredPath, { bigint: true })` |

**Validation Rules**:
- At construction, `lstatSync(configuredPath, { bigint: true })` MUST succeed with `isDirectory() === true` and `isSymbolicLink() === false`.
- At `provision()` entry, before `copySnapshotTree()`, before opening every directory and file during `copySnapshotTree()` (paired with `O_NOFOLLOW` file handle `stat` matching `(dev, ino)` and post-read re-check), and after `copySnapshotTree()`, `assertPinnedAuthorizedRoot()` re-stats `configuredPath` and `realpathSync(configuredPath)` and throws `SandboxErrorCode.PolicyViolation` (purging any partial snapshot) if:
  - the path is missing, not a directory, or `isSymbolicLink() === true` (symlink or NTFS junction/reparse point);
  - `realpathSync(configuredPath)` differs from `canonicalRoot`; or
  - `stat.dev !== dev` or `stat.ino !== ino`.

---

### 1.4 `BackendContainerRegistry` (`DockerSandboxBackend`)

Tracks container ownership, invalidation, leak discovery, and retirement inside `DockerSandboxBackend` (including leaked containers from failed provisioning when no active `SandboxManager` run exists).

| Field | Type | Constraints / Invariants |
|---|---|---|
| `activeContainers` | `Map<string, OwnedContainer>` | Holds `{ createdAt, policy, snapshotDir }` for every provisioned container AND any provisioning-failure container whose absence could not be confirmed; retained until `rm -f` AND definitive "no such container" inspect both succeed |
| `invalidatedContainers` | `Set<string>` | Added at start of `cancel()`, `dispose()`, or failure cleanup; blocks `execute()` and `cancel()` |
| `leakedContainers` | `Set<string>` | Added whenever removal fails OR post-removal inspect is not a definitive "no such container" result (both during `dispose()` and `removeContainerAfterFailure()`); exposed via `getLeakedContainers()`; deleted only when a retry confirms absence |
| `retiredContainers` | `Set<string>` | Added ONLY after removal AND definitive absence verification succeed; never populated for leaked containers |

---

### 1.5 `TmpfsMountSpec` (Post-Provision & Probe Verification)

Defines the measured constraints enforced against `/tmp` and `/var/tmp` inside every provisioned container and capability probe.

| Field | Type | Constraints / Invariants |
|---|---|---|
| `mountPoint` | `"/tmp" \| "/var/tmp"` | Both mount points MUST be present in `/proc/mounts` and `df -k /tmp /var/tmp` |
| `fstype` | `"tmpfs"` | Exact filesystem type in `/proc/mounts` |
| `maxCapacityKiB` | `65536 \| 32768` | Measured `df -k` 1K-blocks MUST be `> 0` and `<= 65536` (`64 MiB`) for `/tmp`, `<= 32768` (`32 MiB`) for `/var/tmp` (and any `/proc/mounts` `size=` value must not exceed the same bound) |
| `requiredOptions` | `ReadonlyArray<"rw" \| "noexec" \| "nosuid" \| "nodev">` | All four mount options MUST be present in `/proc/mounts` for both `/tmp` and `/var/tmp` |
