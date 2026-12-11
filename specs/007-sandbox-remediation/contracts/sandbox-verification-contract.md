# Contract: Root Pinning & Runtime Tmpfs Verification (`DockerSandboxBackend`)

**Feature**: `007-sandbox-remediation`  
**Date**: 2026-12-09

## 1. Authorized Workspace Root Pinning Contract

### Constructor Initialization (`new DockerSandboxBackend(dockerContext, options)`)

- `options.authorizedWorkspaceRoot` MUST be an absolute path without unsafe characters (`\0`, `,`, UNC/device prefixes, drive-relative paths).
- At construction, the backend synchronously inspects the configured path using `lstatSync(resolvedRoot, { bigint: true })` and `realpathSync(resolvedRoot)`:
  - Rejects with `SandboxErrorCode.PolicyViolation` if the path does not exist, is not a directory, or `isSymbolicLink()` is `true` (rejecting symlinks and Windows junctions/reparse points).
  - Records `pinnedRoot = { configuredPath, canonicalRoot, dev, ino }` and retains the matching directory handle so the filesystem cannot reuse its identity during the backend's lifetime.

### Continuous Snapshot & Swap-and-Restore Re-Verification (`assertPinnedAuthorizedRoot()`)

- Invoked:
  1. At the start of `provision()` before calling `authorizeWorkspaceDirectory()` / `stageWorkspaceSnapshot()`.
  2. Immediately before `copySnapshotTree()` inside `stageWorkspaceSnapshot()`.
  3. Before opening each workspace directory and file, and after copying each file.
  4. Immediately after `copySnapshotTree()` finishes (alongside target re-authorization) before `docker run`.
- Checks the current pathname against `pinnedRoot` to detect replacement:
  - `lstat(pinnedRoot.configuredPath, { bigint: true })` succeeds, `isDirectory() === true`, and `isSymbolicLink() === false`.
  - `realpath(pinnedRoot.configuredPath)` (stripped of `\\?\`) matches `pinnedRoot.canonicalRoot` under `normalizeForContainment`.
  - `stat.dev === pinnedRoot.dev` and `stat.ino === pinnedRoot.ino`.
- Source authorization comes from file and directory handles. Staging opens a directory handle matching the pin, keeps ancestor directory handles open, enumerates by handle, and opens each single child name relative to its verified parent. It reads bytes from that opened child handle. A pathname check alone cannot authorize a read.
- Windows opens descendant handles with reparse traversal disabled and with delete sharing disabled during staging. Linux uses anchored directory descriptors through `/proc/self/fd` and `O_NOFOLLOW` for child opens. Filesystems or platforms that cannot supply these primitives fail closed.
- Any verification failure throws `SandboxErrorCode.PolicyViolation`, purges the partial snapshot, and creates zero containers.

### Standalone `authorizeWorkspaceDirectory(requestedWorkspacePath, authorizedRootPath)`

- Checks `lstat(path.resolve(authorizedRootPath))` **before** calling `realpath()` on the root so standalone callers also reject a root that is itself a symlink or junction.

## 2. Live Tmpfs Bounds & `noexec` Verification Contract

### Post-Provision Verification (`verifyProvisionedContainer`)

In addition to `docker container inspect`, nonce echo, and `/proc/self/status` `Seccomp: 2`, provisioning executes inside the live container:

```sh
df -k /tmp /var/tmp && cat /proc/mounts
```

Provisioning FAILS CLOSED (and kills/removes the container) with `SandboxErrorCode.PolicyViolation` unless:
1. `/proc/mounts` contains a `tmpfs` entry mounted at `/tmp` whose mount options include `rw`, `noexec`, `nosuid`, and `nodev` (and if `size=...` is present, its parsed value is `> 0` and `<= 64 MiB`).
2. `/proc/mounts` contains a `tmpfs` entry mounted at `/var/tmp` whose mount options include `rw`, `noexec`, `nosuid`, and `nodev` (and if `size=...` is present, its parsed value is `> 0` and `<= 32 MiB`).
3. `df -k /tmp /var/tmp` reports positive 1K-block totals `<= 65536` for `/tmp` and `<= 32768` for `/var/tmp`.

### Runtime Capability Probe (`probeBoundedTmpfs`)

- Launches an isolated `--rm` probe container with both `--tmpfs /tmp:rw,noexec,nosuid,nodev,size=64m` and `--tmpfs /var/tmp:rw,noexec,nosuid,nodev,size=32m`.
- Executes `df -k /tmp /var/tmp && cat /proc/mounts && echo tmp-ok > /tmp/probe.txt && cat /tmp/probe.txt`.
- Returns `{ enforced: true }` **only** if exit code is `0`, `tmp-ok` was written/read back, AND the exact same `/proc/mounts` (`noexec`, `nosuid`, `nodev`, `rw`, `tmpfs`) + `df -k` (`<= 65536` KiB for `/tmp`, `<= 32768` KiB for `/var/tmp`) invariants hold.
