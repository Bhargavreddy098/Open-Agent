> **Historical record.** This specification documents work completed before the Phase 9 desktop cutover (2026-12-15). Any React/Astryx/Vite/Tauri desktop presentation it describes was removed from the repository; current governance lives in [AGENTS.md](../AGENTS.md), [docs/frontend-architecture.md](../docs/frontend-architecture.md), and `docs/architecture/*.json`. See [specs/README.md](../README.md) for what remains live.
>
> **Amended 2026-12-17 (agent-only).** Chat and Agent mode names in this spec are historical. OpenAgent now has one unified prompt path with no mode selector, and Freehand is the target sole internal agent harness. See [the parity matrix](../../docs/freehand/feature-parity.md).

# Feature Specification: Foundation Gates & Freehand Baseline

**Feature Branch**: `feature/freehand-integration` *(work runs on the active integration branch; feature directory `013-foundation-gates-and-freehand-baseline`)*

**Created**: 2026-12-14

**Status**: Draft

**Input**: Close open Foundation Phases 1–4 quality/architecture/runtime gates and complete Phase 5.0 (baseline preservation, scoped inference verification, verification harness alignment, ADR/governance alignment) and Phase 5.1 (pinned Microsoft Freehand `0.1.5` reproducible WSL2 runtime, dependency lock, offline suite verification, and upgrade/wrapper/patch policy) without altering production runtime behavior or starting Freehand execution adapters yet.

## User Scenarios & Testing *(mandatory)*

### User Story 1 - Capture and Stabilize the Multi-Layer Baseline (Priority: P1)

As an OpenAgent maintainer, I can run every workspace quality, build, and automated test suite cleanly and record a reproducible baseline before introducing the Freehand agent runtime, so any subsequent regression is immediately distinguishable from pre-existing issues.

**Why this priority**: Integrating an external agent runtime across four architectural layers is unsafe if existing desktop test assertions, type checks, or build gates are already red or unmeasured.

**Independent Test**: Run every layer's build, lint, typecheck, and automated test suite offline, inspect any failing desktop test assertions until all suites pass or have a documented open gate, and confirm existing Chat and legacy Agent workflows pass identically.

**Acceptance Scenarios**:

1. **Given** the repository on the integration branch prior to Freehand runtime code changes, **When** a maintainer runs the full set of workspace checks across AI core, local server, desktop UI, and native desktop shell, **Then** all checks produce a recorded, revision-attributed baseline report with zero unexplained failures.
2. **Given** pre-existing desktop presentation test failures noted in prior audits, **When** those test assertions or fixtures are reconciled without altering production user behavior, **Then** the desktop automated suite passes reliably and existing Chat and Agent regression flows remain preserved.

---

### User Story 2 - Close Architecture Enforcement & Scoped-Inference Foundation Gates (Priority: P1)

As a maintainer and security reviewer, I can execute automated architecture-boundary enforcement and verify connection-scoped inference and gateway readiness checks end to end, so later Freehand adapters inherit trustworthy boundaries and fail-closed defaults.

**Why this priority**: Phase 5 relies on working automated boundary checks, strict connection-scoped virtual-key routing with zero global-key fallback, and accurate gateway readiness reporting.

**Independent Test**: Run the architecture-boundary verification check on the repository and execute the deterministic sidecar smoke check using connection-scoped credentials, confirming rejection of unconfigured gateways, arbitrary endpoint overrides, and non-scoped fallback keys.

**Acceptance Scenarios**:

1. **Given** the repository's layer, ownership, and contract rules, **When** the automated architecture verification check runs, **Then** it analyzes all declared workspace sources cleanly with zero script crashes or false-green placeholders, and confirms real-tool readiness gates remain closed pending future sandbox and approval features.
2. **Given** a local server configured for connection-scoped gateway inference without a global fallback key, **When** the updated smoke verification exercises connection creation, model discovery, Chat inference, legacy Agent inference, cancellation, and connection disconnect, **Then** all flows succeed deterministically and revoked connections fail closed.
3. **Given** a gateway that is unconfigured or unreachable, **When** readiness or catalog queries occur, **Then** the system reports structured, redacted unavailable errors without leaking credentials or falling back to unauthorized endpoints.

---

### User Story 3 - Establish Reproducible Upstream Freehand Baseline & Patch Policy (Priority: P1)

As a maintainer, I can verify and reproduce the pinned upstream Freehand runtime environment (`0.1.5`), confirm its licensing and third-party notices, run its offline protocol tests, and execute a credential-free protocol handshake without modifying OpenAgent's production behavior or upstream source files.

**Why this priority**: Future phases depend on a deterministic, license-compliant, version-locked Freehand installation in WSL2 and a documented adapter/patch policy that keeps upstream upgrades clean.

**Independent Test**: Run the environment verification script in a fresh or existing WSL2 setup, verify exact version and dependency-lock alignment, execute the offline ACP test suite, and perform a credential-free `initialize` protocol handshake.

**Acceptance Scenarios**:

1. **Given** the pinned upstream submodule and exported dependency lock, **When** the environment verification routine runs inside WSL2, **Then** it confirms exact version parity (`0.1.5`), preserved MIT license and third-party notices, unmodified upstream lockfiles, and clean passing offline protocol tests.
2. **Given** a protocol-only handshake request with zero provider credentials and zero workspace access, **When** the Freehand protocol entrypoint receives `initialize`, **Then** it returns protocol version `1` and expected capability metadata cleanly without launching an agent turn or reading user credentials.
3. **Given** the documented wrapper/patch and upgrade policy, **When** a future integration phase extends Freehand behavior, **Then** upstream source files remain clean via an isolated integration wrapper or audited, version-guarded patch series.

---

### User Story 4 - Verify Native Desktop Baseline & Provider Acceptance Readiness (Priority: P2)

As a desktop user and release reviewer, I can verify that the existing native desktop application launches cleanly, meets approved visual/accessibility baselines, and completes provider connection, Chat inference, restart persistence, and disconnect flows cleanly before Agent-mode UI expansion begins.

**Why this priority**: Phase 7 will expand the desktop shell substantially; confirming the Phase 2/4 native desktop baseline first ensures visual tolerances and native vault behavior are trustworthy.

**Independent Test**: Launch the native desktop shell with an authenticated local server and isolated gateway fixture, complete connect → Chat inference → restart → Chat inference → disconnect by keyboard and pointer, and record native visual/performance observations.

**Acceptance Scenarios**:

1. **Given** the native desktop runtime connected to an authenticated local server and mock gateway, **When** a user connects a provider, runs Chat inference, restarts the desktop application, runs Chat inference again, and disconnects, **Then** credentials persist securely across restarts, clear on disconnect, and produce zero console/page errors or failed network requests (`>= 400`).
2. **Given** an environmental blocker preventing native desktop performance or visual capture on a developer machine, **When** verification concludes, **Then** the blocker is recorded explicitly as an open gate rather than masked as passing.

---

### Edge Cases

- **Windows/WSL2 Path & Line-Ending Mismatches**: Running upstream checks from a Windows-hosted checkout can fail if Windows executables shadow Linux tooling or if CRLF line endings affect shell/prompt fixtures; the verification routine must enforce Linux tool precedence and document line-ending handling.
- **OneDrive / Slow Mount Timing**: Timing-sensitive upstream tests may exceed short timeouts on `/mnt/c` OneDrive mounts; baseline records must distinguish environment latency artifacts from deterministic protocol failures.
- **Unmodified Production Behavior**: Running baseline verification or Freehand environment checks must not alter existing Chat or legacy Agent behavior, expose real credentials to the Freehand environment, or enable unguarded tool execution.
- **Corrupt or Missing Lock / Submodule Pin**: If the upstream submodule commit or exported dependency lock drifts from the pinned revision, environment verification must fail fast with an actionable mismatch error.

## Requirements *(mandatory)*

### Functional Requirements

- **FR-001 (Baseline Snapshot & Regression Preservation)**: The project MUST capture and store a revision-scoped baseline report covering typechecks, lint, package builds, all package test suites, and native desktop shell checks, while preserving existing Chat and legacy Agent regression behaviors unchanged.
- **FR-002 (Pre-Existing Desktop Test Reconciliation)**: Pre-existing failing assertions in the desktop automated test suite MUST be diagnosed and resolved at the test/fixture boundary (or explicitly traced if a genuine defect exists) so the suite serves as an accurate regression gate without breaking production behavior.
- **FR-003 (Automated Architecture Gate)**: The repository's architecture verification command MUST execute cleanly without typecheck errors or placeholder no-ops, validating layer dependencies, ownership uniqueness, and public/internal contract rules while keeping real-tool readiness gates closed.
- **FR-004 (Scoped Inference & Gateway Readiness Verification)**: Automated sidecar verification MUST confirm connection-scoped virtual-key inference with zero global-key fallback, reject arbitrary endpoint or provider overrides, surface structured gateway readiness errors when unconfigured or unreachable, and verify complete credential revocation on disconnect.
- **FR-005 (Pinned Upstream Dependency & Legal Compliance)**: The upstream Freehand dependency MUST remain pinned to the reviewed commit with its MIT license and third-party notices intact, accompanied by a reproducible dependency lock exported from upstream without mutating upstream lockfiles.
- **FR-006 (Reproducible Environment & Handshake Verification)**: A reproducible verification routine MUST validate the pinned WSL2 Python environment, confirm exact runtime version parity, execute the offline ACP protocol test subset cleanly, and verify a credential-free `initialize` handshake.
- **FR-007 (Upgrade, Wrapper & Patch Policy)**: The integration directory MUST codify a binding upgrade and adaptation policy that keeps upstream source untouched by preferring an isolated runtime wrapper for future extensions and gating any unavoidable patch through an audited, version-locked patch manifest.
- **FR-008 (Governance & Documentation Sync)**: ADR 001, the Freehand feature parity matrix, the architecture coverage ledger, and the architecture governance files MUST accurately reflect the verified baseline and keep deferred runtime/sandbox/permission items explicitly marked until their respective features land.
- **FR-009 (Native Desktop & Visual Baseline Gate)**: Native desktop acceptance (connect, Chat inference, restart persistence, disconnect) and visual/performance baseline evidence MUST be executed on the supported desktop shell and recorded, or any environmental blocker documented explicitly as an open gate.

### Non-Functional Requirements *(include applicable frontend, accessibility, performance & security constraints)*

- **NFR-001 (Design System & Component Governance)**: Any test-fixture or visual-baseline work touching desktop presentation MUST preserve the single Astryx theme authority (`astryx-themes.ts` + ejected Neutral fork `neutralTheme.ts`), dedicated `@astryxdesign/core/*` imports, shared icons, and zero dead UI controls.
- **NFR-002 (Accessibility — WCAG 2.2 AA)**: Native desktop acceptance and visual baseline verification MUST confirm keyboard-only completion, visible focus indicators, contrast conformance (`>= 4.5:1` normal text, `>= 3:1` UI/focus boundaries), `200%` text scaling without clipping, and `prefers-reduced-motion: reduce` support on existing surfaces.
- **NFR-003 (Security, Isolation & Runtime Boundaries)**: Baseline verification MUST NOT expose real provider API keys, gateway management credentials, or unrestricted host workspaces to the Freehand environment; Freehand remains strictly limited to a credential-free protocol handshake in this feature, and native desktop acceptance MUST verify real Tauri WebView2 + authenticated local server + OS vault behavior rather than browser preview alone.

### Key Entities

- **Baseline Record**: Revision-attributed snapshot of all workspace typecheck, lint, build, test, Rust, and Freehand environment verification outcomes, plus any open environmental blockers.
- **Pinned Upstream Artifact**: Immutable submodule commit reference, preserved MIT license and third-party notices, frozen dependency lock, and patch-series manifest governing future integration phases.
- **Foundation Gate Status**: Machine-checkable and human-reviewed readiness state across architecture rules, desktop test health, gateway readiness, and native desktop verification.

## Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001**: 100% of workspace offline verification gates (typechecks, lint, declaration builds, AI core suite, local server suite, desktop suite, production desktop bundle, design-system check, architecture check, and native shell checks) execute cleanly with deterministic pass outcomes on the target revision (or any remaining native blocker explicitly isolated and documented).
- **SC-002**: The connection-scoped inference verification suite passes 100% of negative and positive checks—including zero global-key fallback, endpoint override rejection, mid-stream cancellation, and post-disconnect access denial—without live provider keys.
- **SC-003**: The WSL2 Freehand environment check reproduces exact version `0.1.5` parity from the locked dependencies, passes 100% of offline ACP protocol checks, and completes a credential-free `initialize` handshake with zero modifications to upstream files or lockfiles.
- **SC-004**: Native desktop acceptance completes connect, Chat inference, application restart, post-restart Chat inference, and disconnect with zero console/page errors, zero failed network requests (`>= 400`), and keyboard-only navigability, with results (or documented environmental blockers) recorded in the coverage ledger.

## Scope Boundaries & Assumptions

- **In Scope**:
  - Closing Phase 1–4 open verification/test/architecture gates (`apps/desktop/test` assertions, `scripts/architecture/` CLI check, `008` visual/native baseline recording, Phase 4 gateway readiness & native vault acceptance checks).
  - Phase 5.0 baseline verification, `verify-sidecar.ts` / `SKILL.md` verification alignment, ADR/governance cross-check, and baseline recording.
  - Phase 5.1 Freehand dependency lock export, environment verification script, offline ACP test verification, and wrapper/patch series policy scaffolding under `integrations/freehand/`.
- **Explicitly Excluded / Absent**:
  - Spawning or supervising `freehand acp` from the production Bun sidecar (`014`).
  - Inference Bridge, NAT WSL2 loopback relay, or `HarnessEngine` refactoring (`014`–`015`).
  - `tool_bash` bridge, writable sandbox working copy, toolchain Docker image, or Permission/Approval Engine (`016`).
  - Transcript sync, compaction, usage meters, SQLite v2 sessions, rewind, switching, steering, skills, MCP, or new Desktop UI panels (`017`–`022`).
  - Automatic Bifrost binary/container installer & production Windows packaging (`022` / parallel Phase 4 track).
- **Assumptions**:
  - Development runs on Windows 11 with Bun, Rust/Cargo, Docker/Kiri, and WSL2 Ubuntu (`~/freehand-venv` / `uv` 0.13.15) available as documented in [integrations/freehand/README.md](../../integrations/freehand/README.md).
  - Existing `third_party/freehand` submodule commit `67a968330f376e5b3791e2778caf27cd908c5781` remains the pinned upstream target.

## Frontend Architecture Impact *(mandatory for every feature, including backend-only work)*

- **Impact Summary**: This feature introduces **zero new production UI surfaces, routes, or state changes** in `apps/desktop/src/`. Its frontend impact is strictly limited to: (1) reconciling pre-existing assertion mismatches in `apps/desktop/test/` so the desktop regression suite is truthful, and (2) executing/recording native Tauri WebView2 acceptance and `008` visual/performance baseline verification on existing Chat and Settings views. Examined boundaries: `apps/desktop/src/App.tsx`, `src/features/chat/`, `src/features/providers/`, `src/features/settings/`, `src/transport/sidecar-client.ts`, `src/transport/tauri-ipc.ts`, and `src-tauri/src/commands.rs` remain functionally unchanged.
- **Coverage Matrix Entry**: [013-foundation-gates-and-freehand-baseline](../../docs/architecture-coverage.md#feature-013-foundation-gates-and-freehand-baseline)
- **Reuse & Exclusions**: Reuses existing Chat/Settings Astryx views, `useChatSession`, `sidecar-client.ts`, `tauri-ipc.ts`, `LifecycleStore`, `SandboxManager`, `ProviderConnectionService`, and `verify-openagent` verification scripts. Introduces zero new UI libraries, zero `@openagent/ai` frontend imports, zero speculative abstractions, and zero dead UI controls.

### RADIO Design Evidence *(baseline & gate verification)*

| Dimension | Specification Evidence |
|---|---|
| **Requirements** | Reconcile `apps/desktop/test/` failures, confirm `008` visual/runtime baseline and `docs/provider-connections.md` native acceptance on existing surfaces without altering production UX. |
| **Architecture** | Preserve `App -> features -> transport -> contracts` and sidecar/Tauri isolation; fix `scripts/architecture/` CLI so automated `DEP-ALLOW-*`/`DEP-DENY-*` enforcement runs cleanly. |
| **Data Model** | No schema or entity mutations; `LifecycleStore` (`v1`), `SqliteConnectionStore`, and `contracts.json` remain unchanged. |
| **Interface Design** | No new UI states or controls; existing Chat/Settings keyboard, focus, contrast, scaling, and error states are verified as-is in Tauri WebView2. |
| **Optimizations** | Capture or confirm baseline `008` native rendering/streaming timing on unmodified Desktop views before Phase 7 workbench additions. |

### Core VIII Module & Boundary Assessment

- **`scripts/architecture/`**: Owns static layer, ownership, and contract enforcement; fixes CLI exit/typecheck bugs without altering layer rules.
- **`integrations/freehand/`**: Owns pinned Python lockfiles, verification scripts, and wrapper/patch manifest; non-responsibility: zero TypeScript business logic, zero direct credentials, zero sidecar process ownership.
- **`apps/desktop/test/`**: Owns deterministic presentation tests; fixes must align stale test assertions to verified production contracts rather than weakening assertions or altering production UI behavior without an approved finding.
