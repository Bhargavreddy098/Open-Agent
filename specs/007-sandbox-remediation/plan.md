# Implementation Plan: Sandbox Lifecycle, Root Pinning, and Runtime Enforcement Remediation

**Branch**: `007-sandbox-remediation` | **Date**: 2026-12-09 | **Spec**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/spec.md)

**Input**: Feature specification from [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/spec.md)

## Summary

Remediate all six verified High/Medium adversarial findings in the Feature 007 host-owned execution sandbox (`apps/sidecar/src/sandbox-backend.ts`, `apps/sidecar/src/docker-sandbox-backend.ts`, `apps/sidecar/src/sandbox-manager.ts`) without widening scope to HTTP routes, Tauri IPC, React UI, or `@openagent/ai`:

1. **Atomic run reservation & mid-provision cancellation (Finding 1)**: Reserve `runId` synchronously across the entire `provisionRun()` window, propagate cancellation `AbortSignal` into `ProvisionOptions`, and make `cancelRun()`/`disposeRun()` await in-flight provisioning settlement and destroy any resulting container before resolving.
2. **Fail-closed, retryable disposal & strict absence verification (Findings 2 & 4)**: Defer container retirement, active-run deletion, and snapshot purge until removal AND definitive "no such container" inspection succeed; keep leaked containers from failed provisioning owned, discoverable (`getLeakedContainers()`), and retryable (`backend.dispose()` / `manager.reapLeakedContainers()`) even without an active manager run; keep status non-`disposed` while unconfirmed/live.
3. **Pinned authorized workspace root identity & swap-and-restore protection (Finding 3)**: Capture `(configuredPath, canonicalRoot, dev, ino)` via `lstatSync(..., { bigint: true })` and `realpathSync` at `DockerSandboxBackend` construction (rejecting symlinks/junctions) and enforce `assertPinnedAuthorizedRoot()` before, continuously during (`O_NOFOLLOW` + per-entry `(dev, ino)` checks), and after snapshot staging to defeat swap-and-restore races.
4. **Live tmpfs bounds & `noexec` verification (Finding 5)**: Inspect `/proc/mounts` and `df -k /tmp /var/tmp` inside newly provisioned containers and inside `probeBoundedTmpfs()` to enforce `<= 64 MiB` (`/tmp`), `<= 32 MiB` (`/var/tmp`), and `noexec`/`nosuid`/`nodev`.
5. **Active overall sandbox lifetime enforcement (Finding 6)**: Record `provisionedAt` at provisioning completion, set `deadlineAt = provisionedAt + sandboxTimeoutMs` with zero grace window at/after `deadlineAt`, schedule a per-run lifetime timer + `AbortController` in `SandboxManager` (completing disposal within `<= 500 ms` post-deadline offline / `<= 3000 ms` live), and clean up timers deterministically.

## Technical Context

**Language/Version**: TypeScript (`^5.9.3`, `strict: true`, ESM) on Bun (`v1.4.5`)  
**Primary Dependencies**: Node built-ins (`node:child_process`, `node:crypto`, `node:fs`, `node:os`, `node:path`) and Docker CLI (`29.9.2`) targeting Kiri (`0.3.2` / Docker Engine `27.5.1`, WSL2)  
**Storage**: Host filesystem staging directory (`%TEMP%\openagent-sandbox-snapshots`) for immutable workspace snapshots; in-memory lifecycle registries (`Map`/`Set`) inside `SandboxManager` and `DockerSandboxBackend`  
**Testing**: `bun test` (`apps/sidecar/test/sandbox.test.ts`, `sandbox.hardening.test.ts`, `sandbox.remediation.test.ts`, `FakeDocker` runner), adversarial harness (`sandbox.adversarial.ts`), original interrogation repro scripts in `%TEMP%\openagent-interrogate\adv-1`..`adv-4`, and live Kiri integration suite (`sandbox.kiri.integration.ts`), plus full sidecar (`bun build`) and desktop (`vite build`) production builds  
**Target Platform**: Windows 11 host running Bun sidecar + Kiri WSL2 Linux container engine (POSIX-compatible `lstatSync`/`realpathSync`/`O_NOFOLLOW` root pinning)  
**Project Type**: Monorepo backend library module inside `apps/sidecar` (`@openagent/sidecar`)  
**Performance Goals**: Synchronous pre-`await` concurrency reservation (`< 1 ms`); overall sandbox lifetime expiration triggers at `deadlineAt = provisionedAt + sandboxTimeoutMs` with `0 ms` execution grace and completes disposal within `<= 500 ms` post-deadline offline (`<= 1500 ms` total for `1000 ms` policy) and `<= 3000 ms` post-deadline live (`<= 4000 ms` total); single combined `df -k /tmp /var/tmp && cat /proc/mounts` check during provision verification  
**Constraints**: Zero HTTP routes or Tauri IPC commands added; zero model-facing tool exposure (Feature 008 deferred); zero changes to `packages/ai` or `apps/desktop`; fail-closed with zero host fallback; `strict: true`, zero `any`, zero silent `catch {}`  
**Scale/Scope**: 3 production source files (`sandbox-backend.ts`, `docker-sandbox-backend.ts`, `sandbox-manager.ts`), 4+ sidecar test/support files (`fake-docker.ts`, `sandbox.hardening.test.ts`, `sandbox.remediation.test.ts`, `sandbox.kiri.integration.ts`), plus `specs/007-sandbox-remediation/verification-report.md`

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Pre-Design Check | Post-Design Check | Status |
|---|---|---|---|
| **I. AI SDK Execution Environment** (Sidecar owns runtime/terminal/sandbox; zero React/Rust duplication) | Remediation stays strictly inside `apps/sidecar/src/` (`SandboxManager`, `DockerSandboxBackend`, `SandboxBackend`). Zero WebView routes or Tauri IPC commands added. | Confirmed across [sandbox-lifecycle-contract.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/contracts/sandbox-lifecycle-contract.md) and [sandbox-verification-contract.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/contracts/sandbox-verification-contract.md). | PASS |
| **II. AI SDK Core Invariants (`@openagent/ai`)** | `packages/ai` is untouched (`FR-014`). | Confirmed — zero edits planned in `packages/ai`. | PASS |
| **III. Modern ES6+, TypeScript & Async Error Handling** (`strict: true`, zero `any`, ESM, `async`/`await`, no silent `catch {}`, deterministic `finally` cleanup) | All new state maps, timers, `AbortController`s, and inspect parsers use strict TypeScript unions, explicit `SandboxError` propagation, and deterministic timer/handle cleanup. Notice existing `void cleanupErr` in `SandboxManager.provisionRun` line 104 will be fixed to surface cleanup failures rather than suppressing them. | Confirmed in [data-model.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/data-model.md) and contracts. | PASS |
| **IV. Native React, Astryx Design System & Tailwind CSS** | N/A — `apps/desktop` is untouched by Feature 007 remediation. | N/A — no `apps/desktop` files modified. | PASS |
| **V. Rust (Tauri v2) Desktop Shell Standards** | N/A — `apps/desktop/src-tauri` is untouched; existing `cargo fmt`, `clippy`, `test` gates remain green. | N/A — no Rust changes; full Rust gate remains part of verification. | PASS |
| **VI. Fixture-First Testing & Vertical-Slice Discipline** (Offline deterministic tests + separate live integration) | Offline `FakeDocker` extensions enable deterministic testing of all 6 findings (`sandbox.test.ts` / `sandbox.hardening.test.ts` / remediation suite), while `sandbox.kiri.integration.ts` verifies real Kiri behavior separately. Scope stays strictly on Feature 007 remediation (no Feature 008 wiring). | Confirmed in [quickstart.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/007-sandbox-remediation/quickstart.md). | PASS |

## Project Structure

### Documentation (this feature)

```text
specs/007-sandbox-remediation/
├── plan.md                                  # This file (/speckit-plan output)
├── research.md                              # Phase 0 output (/speckit-plan)
├── data-model.md                            # Phase 1 output (/speckit-plan)
├── quickstart.md                            # Phase 1 output (/speckit-plan)
├── contracts/
│   ├── sandbox-lifecycle-contract.md        # Provisioning concurrency, disposal retry, leak & lifetime contracts
│   └── sandbox-verification-contract.md     # Root pinning & live tmpfs verification contracts
├── checklists/
│   └── requirements.md                      # Spec validation checklist (/speckit-specify)
└── tasks.md                                 # Phase 2 output (/speckit-tasks - NOT created by /speckit-plan)
```

### Source Code (repository root)

```text
apps/sidecar/
├── src/
│   ├── sandbox-backend.ts                   # Optional ProvisionOptions.signal; policy/error contract
│   ├── docker-sandbox-backend.ts            # Pinned root identity, strict inspect absence, retryable dispose, live tmpfs bounds/noexec verify & probe
│   └── sandbox-manager.ts                   # Synchronous run reservation, in-flight cancel wait, serialized disposal, sandboxTimeoutMs watchdog & AbortController
└── test/
    ├── support/
    │   └── fake-docker.ts                   # Tmpfs mount parsing + df/proc-mounts simulation + run --rm probe support + inspect error injection
    ├── sandbox.test.ts                      # Existing 8 offline lifecycle/security tests (preserved green)
    ├── sandbox.hardening.test.ts            # Existing 14 F-01..F-13 regression tests (preserved green)
    ├── sandbox.remediation.test.ts          # New offline regression tests covering Findings 1–6
    ├── sandbox.adversarial.ts               # Existing 13-probe adversarial harness (preserved 0 vulnerable / 13 blocked)
    └── sandbox.kiri.integration.ts          # Live Kiri tests expanded with concurrent provision/cancel, root-swap, tmpfs, and sandboxTimeoutMs cases
```

**Structure Decision**: Keep all sandbox remediation strictly inside `apps/sidecar/src/` and `apps/sidecar/test/` (with post-verification evidence recorded in `artifacts/verification-output/` and `specs/007-sandbox-remediation/verification-report.md`), preserving complete isolation from `packages/ai`, `apps/desktop`, and `apps/sidecar/src/server.ts`.

## Complexity Tracking

> No Constitution violations; table intentionally empty.

| Violation | Why Needed | Simpler Alternative Rejected Because |
|---|---|---|
| None | — | — |
