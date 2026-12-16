> **Historical record.** This specification documents work completed before the Phase 9 desktop cutover (2026-12-15). Any React/Astryx/Vite/Tauri desktop presentation it describes was removed from the repository; current governance lives in [AGENTS.md](../AGENTS.md), [docs/frontend-architecture.md](../docs/frontend-architecture.md), and `docs/architecture/*.json`. See [specs/README.md](../README.md) for what remains live.

# Feature Specification: Sandbox Lifecycle, Root Pinning, and Runtime Enforcement Remediation

**Feature Branch**: `007-sandbox-remediation`

**Created**: 2026-12-09

**Status**: Draft

**Input**: User description: "FEATURE-007-INTERROGATION-REPORT.md"

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Atomic Provisioning & Cancellation Race Protection (Priority: P1)

As a host runtime operator running isolated agent sessions, I want each agent run to be strictly limited to at most one isolated execution environment even under concurrent startup calls, and I want cancelling a run while its environment is still starting up to wait for and destroy that environment cleanly, so that no orphaned or untracked execution environments ever survive in the background.

**Why this priority**: Concurrent provisioning and mid-provision cancellation are high-severity lifecycle races reproduced by all four adversarial reviewers; both leave live, untracked execution environments running after the host believes the run has failed or been cancelled.

**Independent Test**: Can be fully tested in offline simulation and live container-engine verification by issuing simultaneous provision requests for the same run identifier and verifying at most one environment is ever created, and by triggering run cancellation while provisioning is still in progress and verifying cancellation does not report completion until zero live environments remain for that run.

**Acceptance Scenarios**:

1. **Given** an agent run with no existing environment, **When** two or more concurrent requests attempt to provision an environment for that same run identifier simultaneously, **Then** at most one isolated environment is created for that run, duplicate concurrent requests fail with a policy-conflict error (without overwriting or orphaning any active environment handle), and subsequent disposal leaves zero live environments.
2. **Given** an agent run whose environment provisioning is currently in flight, **When** the host cancels that run before provisioning completes, **Then** the cancellation operation does not resolve as complete until the in-flight provision finishes or aborts and any resulting environment is terminated and verified absent.
3. **Given** a run cancelled during in-flight provisioning, **When** cancellation completes, **Then** zero live environments exist for that run, subsequent command execution attempts for that run fail as cancelled/disposed, and the reported run status reflects cancellation or disposal rather than active execution.

---

### User Story 2 - Fail-Closed Disposal, Leak Tracking & Accurate Inspection Verification (Priority: P1)

As a host runtime operator responsible for resource cleanup and security auditing, I want failed environment removals during provisioning cleanup, cancellation, or disposal to always record surviving environments in the leaked-environments registry, remain retryable until verified absent, and never report an environment as disposed unless the engine definitively confirms it no longer exists.

**Why this priority**: Treating any inspection error as absence hides surviving containers after failed provisioning, and prematurely retiring a container whose removal failed creates a permanent false-success state where retries report success and status reads `disposed` while the container keeps running.

**Independent Test**: Can be fully tested with deterministic runtime failure fixtures by simulating removal failures followed by retries (verifying leak registration, error propagation, non-`disposed` status, and eventual cleanup on retry) and by simulating non-"not found" inspection errors (such as permission denied or daemon unreachable) during cleanup verification to confirm the environment is reported as leaked rather than absent.

**Acceptance Scenarios**:

2. **Given** an active execution environment whose removal fails during disposal or cancellation, or an environment whose provisioning failed and whose cleanup removal failed, **When** the failure occurs without confirmed absence, **Then** the environment identifier is retained as an owned, discoverable entry in the leaked-environments registry (even when no active manager run exists), the error propagates naming the surviving environment, the run status does not report `disposed`, and the environment remains eligible for retry.
2. **Given** an environment whose previous disposal failed and is recorded as leaked, **When** disposal is retried and succeeds with verified absence, **Then** the environment is removed from the leaked-environments registry, the run status transitions to `disposed`, and subsequent retries treat it as cleanly disposed.
3. **Given** an environment whose previous disposal failed, **When** disposal is retried and removal fails again, **Then** the retry fails with an explicit error rather than falsely succeeding, and the environment stays in the leaked-environments registry.
4. **Given** post-failure cleanup verification runs an inspection check after an attempted removal, **When** the inspection fails for any reason other than a definitive "no such environment" result (such as daemon outage, permission denial, or execution failure), **Then** the system treats presence as unconfirmed, preserves the original removal failure context, records the environment in the leaked-environments registry, and includes the leak details in the raised error.

---

### User Story 3 - Pinned Authorized Workspace Root Identity (Priority: P1)

As a security-conscious host operator, I want the authorized workspace root configured at sandbox initialization to have its underlying directory identity pinned and re-verified before every staging operation, so that replacing the configured root directory with a symbolic link or directory junction after startup can never expose files outside the intended host boundary.

**Why this priority**: If only subpath components inside the authorized root are checked for links/junctions while the root path string is re-resolved on every provision, swapping the root directory itself redirects every validation and snapshot operation to an arbitrary host directory.

**Independent Test**: Can be fully tested in both offline and live engine environments by initializing the sandbox backend with a valid non-link workspace root, swapping that root directory on disk for a junction or symbolic link pointing to an external canary directory, and verifying that subsequent provisioning fails closed with a policy violation before staging or mounting any files.

**Acceptance Scenarios**:

1. **Given** a sandbox backend initialized with an authorized host workspace root, **When** the root is initialized, **Then** the system rejects any root that is already a symbolic link, junction, or reparse point and pins the root directory's underlying filesystem identity.
2. **Given** an initialized sandbox backend whose configured root directory is later replaced on disk with a symbolic link, junction, or different directory pointing elsewhere — including a swap-and-restore race during snapshot creation — **When** provisioning runs for a workspace path, **Then** pre-snapshot, per-entry snapshot traversal, and post-snapshot verification detect the identity mismatch, link/reparse point, or descriptor change and fail closed with a policy-violation error, purging any partial snapshot without starting a container.
3. **Given** an intact, unswapped authorized workspace root, **When** provisioning runs for a valid subdirectory, **Then** root identity verification succeeds both before and after snapshot staging and normal isolated execution proceeds.

---

### User Story 4 - Live Temporary Storage Bounds & Non-Executable Enforcement Verification (Priority: P2)

As a host security verifier, I want provisioning checks and runtime capability probes to inspect the live environment's actual mounted temporary scratch filesystems for both capacity bounds and non-executable enforcement, so that an engine ignoring mount size or execution restrictions cannot silently pass security verification.

**Why this priority**: Currently, temporary storage verification only checks that a file can be written, allowing an engine that drops size or execution limits to pass provisioning and report all capability probes as enforced.

**Independent Test**: Can be fully tested offline with instrumented engine responses that strip size bounds or executable restrictions from temporary mounts (verifying provisioning fails closed and capability probes fail) and against the live container engine (verifying actual mounted limits pass).

**Acceptance Scenarios**:

1. **Given** a newly provisioned execution environment undergoing post-provision verification, **When** its live mounted temporary scratch areas are inspected, **Then** provisioning fails closed and removes the environment unless the primary temporary area has a mounted capacity at most 64 MiB, the secondary temporary area has a mounted capacity at most 32 MiB, and both enforce non-executable mount options.
2. **Given** the runtime capability probe suite executes against an engine, **When** the bounded temporary storage probe runs, **Then** it verifies actual mounted capacity limits (primary at most 64 MiB, secondary at most 32 MiB) and non-executable enforcement rather than merely testing file creation, failing the probe if bounds or execution restrictions are absent.

---

### User Story 5 - Active Overall Sandbox Lifetime Enforcement (Priority: P2)

As a host runtime operator, I want the configured overall sandbox lifetime limit to be actively enforced from the moment an agent run's environment is provisioned, so that long-lived or idle sandboxes automatically terminate, dispose their resources, and reject subsequent commands once their lifetime expires.

**Why this priority**: The overall sandbox lifetime policy is currently validated and compared at configuration time but never enforced at runtime, leaving expired sandboxes running and accepting commands indefinitely.

**Independent Test**: Can be fully tested in both offline fixture tests and live engine integration tests by provisioning an environment under a short overall lifetime limit, waiting past that deadline (including while idle and while an execution is active), and verifying automatic container disposal, run invalidation, rejection of subsequent commands, and clean timer teardown on earlier manual cancellation or disposal.

**Acceptance Scenarios**:

1. **Given** a provisioned execution environment operating under a configured overall sandbox lifetime limit measured from provisioning completion (`provisionedAt`, deadline `provisionedAt + sandboxTimeoutMs`), **When** the overall lifetime deadline elapses while the environment is idle, **Then** the system immediately stops accepting new commands, automatically disposes the environment, invalidates the run, and rejects any subsequent command executions for that run.
2. **Given** an execution environment whose overall sandbox lifetime deadline elapses while a command is actively executing, **When** the deadline triggers, **Then** the active command execution is terminated, the environment is disposed, and the run is invalidated.
3. **Given** a provisioned execution environment with an active overall lifetime timer, **When** the run is manually cancelled, disposed, or hits a command timeout before the overall deadline, **Then** the lifetime timer is cleared cleanly with no dangling background timers or double-disposal errors.

---

### Edge Cases

- What happens when two concurrent provision calls race while a third call cancels the run mid-flight? Serialization/reservation ensures cancellation waits for the single in-flight provision to settle, disposes any created container, and both concurrent/subsequent execution attempts fail closed.
- What happens if an automatic overall-lifetime expiration triggers while a manual disposal or cancellation is already in progress? Disposal must be idempotent/serialized per run so concurrent triggers do not double-delete or falsely succeed while removal is still running.
- What happens if automatic overall-lifetime disposal itself fails to remove the container? The leaked-environments registry records the surviving container ID, and run status does not report `disposed`.
- What happens if the authorized workspace root directory is deleted and recreated as a regular directory (different directory identity) rather than a junction? Root identity pinning detects the changed directory identity and fails closed.
- What happens if the authorized root (or an intermediate directory inside it) is swapped with a junction/symlink during snapshot copying and then restored to the original directory before post-copy verification (swap-and-restore race)? Per-entry root identity verification and opened file-descriptor identity verification detect the mid-copy swap immediately, aborting and purging the partial snapshot before any container is created.
- What happens if a provisioning attempt creates a container, fails post-provision verification, and also fails removal — leaving no active run entry in the lifecycle manager? The leaked container remains owned by the backend, discoverable through the leaked-environments registry, and retryable for disposal directly or via manager leak-reaping.
- What happens if temporary mount inspection inside the container fails or returns unparseable output? Post-provision verification fails closed, destroys the container, and treats absence verification strictly per User Story 2.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001**: System MUST serialize or reserve each agent run identifier across the entire provisioning window so that at most one execution environment is ever created per run; any concurrent duplicate provision request for an already-pending or active run MUST be rejected with a policy violation before creating a second environment.
- **FR-002**: When a run cancellation request arrives while environment provisioning is in flight, System MUST record the cancellation immediately, wait for the in-flight provision attempt to settle or abort, dispose any resulting environment, verify its absence, and only then resolve the cancellation request.
- **FR-003**: After a run is cancelled (including cancellation during in-flight provisioning), System MUST guarantee zero live environments remain for that run, reject all subsequent executions as cancelled/disposed, and ensure run status accurately reflects cancellation/disposal (never `running`).
- **FR-004**: System MUST NOT mark an execution environment as retired or report run status as `disposed` unless removal has succeeded and absence has been definitively verified.
- **FR-005**: When environment removal fails during disposal, cancellation, timeout, or post-failure provisioning cleanup, System MUST keep the environment owned by the backend, record its identifier in the leaked-environments registry (discoverable even when no active run record exists), propagate an error naming the surviving environment, and preserve retryability for subsequent disposal calls.
- **FR-006**: On retry of a previously failed disposal (whether triggered for an active run or directly for a leaked provisioning container), System MUST re-attempt removal and verify absence; only upon verified absence may the environment be retired, removed from the leaked-environments registry, purged of any remaining snapshot, and reported as `disposed`.
- **FR-007**: During absence verification following a removal attempt, System MUST treat ONLY a definitive "environment/container does not exist" signal from the runtime engine as confirmation of absence; any other inspection failure (permission error, daemon unavailability, timeout, or unexpected failure) MUST preserve the original removal failure, record the environment in the leaked-environments registry, and surface the leak in the error.
- **FR-008**: System MUST reject any authorized workspace root at backend initialization that is a symbolic link, junction, or reparse point, and MUST capture and pin the root directory's underlying host filesystem identity at initialization time.
- **FR-009**: Before staging a workspace snapshot, before opening each directory and file during snapshot creation, and again after snapshot staging completes, System MUST verify that the configured authorized root resolves to the exact pinned filesystem identity and contains no symbolic-link, junction, or reparse-point components (and opened file descriptors match inspected file identities), defeating swap-and-restore races; any mismatch MUST fail closed with a policy violation, purge any partial snapshot, and start zero containers.
- **FR-010**: Post-provision verification MUST inspect the live container's mounted temporary scratch filesystems and fail closed (destroying the container) unless the primary temporary area is mounted at most 64 MiB, the secondary temporary area is mounted at most 32 MiB, and both enforce non-executable mount flags.
- **FR-011**: The runtime capability probe suite MUST directly measure and verify the mounted size limits (at most 64 MiB primary, at most 32 MiB secondary) and non-executable enforcement of temporary scratch storage rather than solely testing writability.
- **FR-012**: System MUST enforce the policy's overall sandbox lifetime limit (`sandboxTimeoutMs`) measured from provisioning completion (`provisionedAt`, deadline `provisionedAt + sandboxTimeoutMs`), rejecting any command requested at or after the deadline with zero grace window, automatically aborting any active command execution, disposing the environment, and invalidating the run when the overall deadline expires.
- **FR-013**: System MUST clean up overall sandbox lifetime timers deterministically whenever a run completes disposal, cancellation, or command-timeout invalidation, and MUST coordinate lifetime expiration with concurrent manual disposal/cancellation so removal is never skipped or falsely marked complete.
- **FR-014**: After remediation, all sandbox security guarantees MUST remain fail-closed with zero model-facing tool exposure, zero new runtime HTTP routes or desktop IPC commands, and zero modifications to the core AI SDK package.

### Key Entities

- **Run Reservation & Lifecycle State**: Tracks an agent run's lifecycle progression (`pending` / `provisioning`, `running`, `cancelling`, `disposed`, `error`/`leaked`), ensuring mutually exclusive provisioning, in-flight cancellation synchronization, and accurate status reporting.
- **Leaked Environment Registry**: Tracks identifiers of execution environments whose removal failed or whose post-removal absence could not be definitively confirmed, enabling retryable cleanup and operator visibility.
- **Pinned Workspace Root Identity**: Immutable initialization-time fingerprint of the authorized host workspace directory (canonical path plus filesystem identity metadata / non-reparse verification) used to detect post-initialization directory swaps or junction attacks.
- **Temporary Scratch Mount Verification**: Measured capacity bounds and execution-restriction attributes for primary (<= 64 MiB, non-executable) and secondary (<= 32 MiB, non-executable) temporary storage inside a live sandbox environment.
- **Sandbox Lifetime Deadline**: Per-run expiration timer and deadline bound derived from the host policy's overall sandbox lifetime setting, responsible for terminating expired runs and cleaning up deterministically.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: 100% of concurrent provision race tests (at least 2 simultaneous requests for the same run ID) produce at most 1 created environment and leave 0 surviving environments after disposal, in both offline fixtures and live engine execution.
- **SC-002**: 100% of mid-provision cancellation tests leave 0 surviving environments when cancellation resolves, accurately report non-`running` run status, and reject subsequent execution attempts.
- **SC-003**: 100% of simulated removal-failure and ambiguous-inspection-failure scenarios surface the surviving environment identifier in both the thrown error and the leaked-environments registry, keep run status non-`disposed`, and succeed cleanly when a subsequent retry removes the environment.
- **SC-004**: 100% of post-initialization workspace-root swap attempts (replacing the configured root with a junction, symbolic link, or recreated directory, including mid-copy swap-and-restore races) fail closed with a policy violation before container creation, exposing 0 external host files in both offline and live engine tests.
- **SC-005**: Post-provision verification and capability probes reject 100% of simulated environments that exceed temporary storage bounds (> 64 MiB primary or > 32 MiB secondary) or omit non-executable enforcement, while passing 100% of compliant live engine environments.
- **SC-006**: Under a 1-second overall sandbox lifetime policy (`deadlineAt = provisionedAt + 1000 ms`), 100% of command attempts at or after `deadlineAt` are rejected immediately with zero grace window, and an idle or active sandbox completes termination, disposal, and run invalidation leaving 0 surviving containers within 500 ms after `deadlineAt` (`<= 1500 ms` from `provisionedAt`) in offline deterministic tests and within 3000 ms after `deadlineAt` (`<= 4000 ms` from `provisionedAt`) in live container-engine integration tests.
- **SC-007**: All original adversarial reproduction scripts for Findings 1–6 pass after remediation with before/after evidence, permanent regression tests cover all six findings, and zero regressions occur across the existing Feature 007 offline security suite (22 tests), the 13-probe adversarial harness (`0 vulnerable / 13 blocked`), the live container-engine integration suite, production build gates, and all repository quality gates.

## Assumptions

- **Concurrent Provision Resolution Policy**: When multiple callers concurrently request provisioning for the same `runId`, rejecting the duplicate concurrent request with a policy-violation error (matching existing sequential duplicate-run behavior) is preferred over coalescing onto a single shared call, because it keeps caller error semantics uniform whether calls overlap by 1 ms or 10 s.
- **Temporary Storage Policy Enforcement**: For Finding 5, enforcing and measuring the 64 MiB / 32 MiB size bounds and non-executable flag in both post-provision verification and capability probes is chosen over weakening documentation claims, preserving the stated security guarantee.
- **Overall Sandbox Lifetime Enforcement**: For Finding 6, actively enforcing `sandboxTimeoutMs` via a per-run deadline timer is chosen over deleting the configuration field, preserving the operator-facing maximum lifetime guarantee.
- **Scope Boundary**: Feature 007 remains strictly internal to the local runtime sandbox subsystem; model-facing tool exposure, HTTP routes, desktop IPC, and UI wiring remain deferred to Feature 008, and verification evidence will be captured under the feature directory and verification output artifacts rather than root-level Feature 007 markdown files.
