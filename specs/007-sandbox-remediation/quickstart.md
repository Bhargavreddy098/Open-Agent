# Quickstart Validation Guide: Feature 007 Sandbox Remediation

**Feature**: `007-sandbox-remediation`  
**Date**: 2026-12-09

## Prerequisites

- Bun `>= 1.x` installed and workspace dependencies installed (`bun install`).
- For live container integration and live repro reruns: Kiri `>= 0.3.2` / Docker CLI with active `kiri` context (`docker --context kiri version` succeeds).
- Original interrogation repro workspaces remain available in `%TEMP%\openagent-interrogate\adv-1` through `adv-4`.

## 1. Run Offline Quality Gates, Production Builds & Sandbox Suites

```powershell
# TypeScript, Constitution AST lint, and declaration build
bun run typecheck
bun run lint
bun run build:types

# Sidecar & Desktop production builds
bun build apps/sidecar/src/main.ts --outdir "$env:TEMP\openagent-sidecar-build" --target bun
bun run --cwd apps/desktop build

# Offline unit/integration suites (packages/ai, apps/sidecar, apps/desktop)
bun run --cwd packages/ai test
bun run --cwd apps/sidecar test
bun run --cwd apps/desktop test

# 13-probe adversarial harness (expects: 0 vulnerable / 13 blocked / 0 inconclusive)
bun run apps/sidecar/test/sandbox.adversarial.ts

# Rust Tauri shell gates
cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --check
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml
```

**Expected outcomes**:
- Every build, typecheck, lint, test, and Rust command exits `0`.
- `sandbox.test.ts`, `sandbox.hardening.test.ts`, and `sandbox.remediation.test.ts` pass offline with `0` failures.
- Adversarial harness reports `0 vulnerable / 13 blocked / 0 inconclusive`.

## 2. Verify Findings 1–6 Remediation Scenarios (Offline + Live)

1. **Finding 1 (Provision Races)**:
   - Concurrent `provisionRun(runId, ...)` calls for the same `runId` produce at most `1` container and reject duplicates with `POLICY_VIOLATION`.
   - `cancelRun(runId)` during an in-flight `provisionRun(runId, ...)` (including alongside two concurrent provision calls) awaits provision settlement and container removal before resolving, leaving `0` live containers and non-`"running"` status.
   - Reference contract: [sandbox-lifecycle-contract.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/contracts/sandbox-lifecycle-contract.md).
2. **Finding 2 & Finding 4 (Retryable Disposal, Leak Recovery & Strict Inspect)**:
   - Simulated `rm` failure adds the container to `getLeakedContainers()`, preserves retryability, keeps `getRunStatus` non-`"disposed"`, and clears the leak on a successful retry.
   - Failed provisioning where `removeContainerAfterFailure()` fails keeps the leaked container owned, discoverable via `backend.getLeakedContainers()` / `manager.getLeakedContainers()`, and retryable via `backend.dispose(containerId)` / `manager.reapLeakedContainers()` even with no active manager run.
   - Simulated non-"no such container" inspect failure during cleanup preserves the removal error and registers the container in `getLeakedContainers()`.
3. **Finding 3 (Pinned Authorized Root & Swap-and-Restore Defense)**:
   - Swapping `authorizedWorkspaceRoot` for a Windows junction/symlink or recreated directory after `DockerSandboxBackend` construction — as well as a mid-copy swap-and-restore race during snapshot traversal — fails closed with `POLICY_VIOLATION` before container creation, purging any partial snapshot.
   - Reference contract: [sandbox-verification-contract.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/contracts/sandbox-verification-contract.md).
4. **Finding 5 (Bounded & `noexec` Tmpfs)**:
   - Simulated engine stripping `size=` or `noexec` from `/tmp` or `/var/tmp` fails both `provision()` and `verifyCapabilities()`.
5. **Finding 6 (`sandboxTimeoutMs` Enforcement)**:
   - Lifetime starts at `provisionedAt` (provisioning completion) with `deadlineAt = provisionedAt + sandboxTimeoutMs` and `0 ms` execution grace at/after `deadlineAt`.
   - Under a `1000 ms` `sandboxTimeoutMs` policy, idle and actively-executing sandboxes complete termination, disposal, and run invalidation leaving `0` surviving containers within `<= 500 ms` after `deadlineAt` (`<= 1500 ms` total) offline and within `<= 3000 ms` after `deadlineAt` (`<= 4000 ms` total) on live Kiri.

## 3. Run Live Kiri Suite & Rerun Original Interrogation Repro Scripts

```powershell
# Live Kiri integration suite (existing 6 + new remediation tests)
bun test --cwd apps/sidecar ./test/sandbox.kiri.integration.ts

# Rerun original adversarial repro scripts for Findings 1-6 against remediated sidecar code
# (adv-1/repro/*, adv-2/interrogation/*, adv-3/adv-repro/*, adv-4/interrogation/*)
# Save post-fix transcripts to artifacts/verification-output/ and compare against pre-fix baselines in %TEMP%\openagent-interrogate\adv-1..adv-4

# Confirm zero leftover containers or snapshot directories
docker --context kiri ps -a --filter name=agent-run-
```

**Expected outcomes**:
- All live Kiri integration tests pass (`0` failures).
- Every Finding 1–6 reproduction script from `%TEMP%\openagent-interrogate\adv-1..adv-4` demonstrates remediation (0 duplicate containers, 0 post-cancel survivors, retryable leak tracking, root-swap blocked, tmpfs bounds enforced/verified, `1000 ms` overall lifetime enforced) and before/after evidence is captured in `artifacts/verification-output/` and `specs/007-sandbox-remediation/verification-report.md`.
- `docker --context kiri ps -a --filter name=agent-run-` is empty and `%TEMP%\openagent-sandbox-snapshots` contains `0` leftover snapshots.
