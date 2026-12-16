> **Historical record.** This specification documents work completed before the Phase 9 desktop cutover (2026-12-15). Any React/Astryx/Vite/Tauri desktop presentation it describes was removed from the repository; current governance lives in [AGENTS.md](../AGENTS.md), [docs/frontend-architecture.md](../docs/frontend-architecture.md), and `docs/architecture/*.json`. See [specs/README.md](../README.md) for what remains live.

# Feature Specification: OpenAgent Foundation 01 — Project Architecture and Layer Boundaries

**Feature Branch**: `010-architecture-boundaries`

**Created**: 2026-12-10

**Status**: Draft (Ready for Planning)

**Input**: User description: "Establish, formalize, and enforce a production-grade architectural foundation for OpenAgent before implementing the full coding agent harness. Strengthen the existing architecture rather than introduce an unnecessary architectural rewrite. Classify existing architectural findings with file-level evidence, define explicit owners for application-level responsibilities, and evaluate `apps/cli`, `packages/tools`, and `packages/sandbox` individually with an explicit architectural decision."

**Scope note**: This specification is the specification phase only. It records verified repository evidence, classifies every architectural finding, fixes the layer/dependency/ownership rules, and decides the three missing-component questions. It does not modify application source code, implement enforcement, extract packages, or begin harness work.

---

## 1. Current Architectural State and Gap Analysis

### 1.1 Method and Evidence Sources

Findings below were produced by inspecting the repository on 2026-12-10. A directory, interface, type, or placeholder is not treated as evidence of a working capability; each classification cites the implementation and, where available, the executed check.

| Evidence class | Inspected |
|---|---|
| Workspace topology and manifests | `package.json`, `bun.lock`, `packages/ai/package.json`, `apps/sidecar/package.json`, `apps/desktop/package.json` |
| AI SDK | `packages/ai/src/index.ts`, `packages/ai/src/effect.ts`, `packages/ai/src/internal.ts`, `packages/ai/src/testing.ts`, `packages/ai/src/apis.ts`, `packages/ai/src/providers.ts`, `packages/ai/src/core/**`, `packages/ai/src/runtime/**`, `packages/ai/test/types/root-no-effect.test.ts` |
| Sidecar execution and transport | `apps/sidecar/src/server.ts`, `apps/sidecar/src/main.ts`, `apps/sidecar/src/agent-routes.ts`, `apps/sidecar/src/agent-runtime.ts`, `apps/sidecar/src/agent-tools.ts`, `apps/sidecar/src/agent-types.ts`, `apps/sidecar/src/sse.ts`, `apps/sidecar/src/validation.ts`, `apps/sidecar/src/model-resolver.ts` |
| Sidecar state and providers | `apps/sidecar/src/storage.ts`, `apps/sidecar/src/secret-vault.ts`, `apps/sidecar/src/provider-manager.ts`, `apps/sidecar/src/plugin-registry.ts`, `apps/sidecar/src/auth-workflows.ts`, `apps/sidecar/src/model-discovery.ts` |
| Sandbox | `apps/sidecar/src/sandbox-backend.ts`, `apps/sidecar/src/sandbox-manager.ts`, `apps/sidecar/src/docker-sandbox-backend.ts`, `apps/sidecar/src/snapshot-source.ts`, `apps/sidecar/test/sandbox*.ts`, `specs/007-sandbox-remediation/verification-report.md` |
| Presentation and transport | `apps/desktop/src/App.tsx`, `apps/desktop/src/chat-session.ts`, `apps/desktop/src/transport/sidecar-client.ts`, `apps/desktop/src/transport/tauri-ipc.ts`, `apps/desktop/src/types/sidecar.ts` |
| Native shell | `apps/desktop/src-tauri/src/commands.rs`, `supervisor.rs`, `token.rs`, `keychain.rs`, `vault.rs`, `browser.rs`, `error.rs`, `capabilities/default.json`, `apps/desktop/src-tauri/tests/*.rs` |
| Governance and checks | `.specify/memory/constitution.md` (v1.3.0), `AGENTS.md`, `apps/desktop/AGENTS.md`, `docs/frontend-architecture.md`, `docs/architecture-coverage.md`, `scripts/lint.ts`, `tsconfig.base.json`, `specs/001-*` … `specs/009-*` |
| Executed baseline (2026-12-10) | `bun run lint` → exit 0 (122 files); `bun run typecheck` → exit 0 (three `tsc --noEmit` runs, no diagnostics); `packages/ai` `bun test` → 59 pass / 0 fail; `apps/sidecar` `bun test` → 63 pass / 0 fail; `apps/desktop` `bun test` → **22 pass / 15 fail** (recorded in [`evidence/baseline-desktop-tests.txt`](evidence/baseline-desktop-tests.txt)); root `bun test` → aborted after a provider UI failure and `memory allocation of 8589934592 bytes failed` |

There is no `.github/` directory, no remote CI workflow definition, and no task runner beyond the root `package.json` scripts. "Existing CI quality gates" therefore means the four local gates (`typecheck`, `build:types`, `lint`, `test`) plus the Rust gates documented in the constitution; no hosted pipeline currently enforces them.

### 1.2 Layer and Module Inventory

| Layer | Module | Evidence | Current responsibility | Authoritative owner today |
|---|---|---|---|---|
| AI SDK | `packages/ai` (`@openagent/ai`) | 6 public entries in `packages/ai/package.json`: `.`, `./effect`, `./internal`, `./testing`, `./apis`, `./providers` | Provider/API registry, protocol lowering, streaming events, message/media/tool-call schemas, error normalization, request execution | `packages/ai` itself; no workspace dependencies |
| Application/execution | `apps/sidecar` (`@openagent/sidecar`) | `server.ts` composes every runtime dependency; `main.ts` reads `OPENAGENT_SIDECAR_TOKEN` and prints a `ready` handshake | HTTP/SSE server, auth/origin gate, agent run execution, provider lifecycle, model discovery, plugin registry, secrets, non-secret persistence, sandbox module | `apps/sidecar` (no `exports` field, so it is an application, not a library) |
| Presentation | `apps/desktop` (`@openagent/desktop`) | `transport/sidecar-client.ts`, `transport/tauri-ipc.ts`, `chat-session.ts`, Astryx components | Rendering, local interaction state, authenticated HTTP/SSE consumption, typed IPC calls | `apps/desktop` |
| Native shell | `apps/desktop/src-tauri` | `commands.rs` exposes exactly `get_sidecar_connection`, `get_sidecar_status`, `restart_sidecar`, `open_external_url` | Child supervision, per-session token issuance, OS keychain/`SecretStore`, loopback vault bridge, HTTPS-only external launch, least-privilege capabilities | `src-tauri` |
| Sandbox (unintegrated) | `apps/sidecar/src/sandbox-*.ts` | `sandbox-manager.ts` is imported only by `apps/sidecar/test/sandbox*.ts`; no import from `server.ts`, `agent-runtime.ts`, or `agent-routes.ts` | Containerized command execution policy and lifecycle | `SandboxManager` / `SandboxBackend` (declared, not wired into run execution) |
| Tools | `apps/sidecar/src/agent-tools.ts` | `AgentToolRegistry`, `HostAgentTool`, `validateAndExecuteToolCall`, `fixtureEchoTool` | Tool registration, allowlist check, argument parsing, dispatch | `AgentToolRegistry` inside the sidecar |
| Transport contract | `apps/desktop/src/types/sidecar.ts` + sidecar route handlers | Duplicated event/error shapes across process boundary; no generated or shared contract artifact | Typed HTTP/SSE payloads, stream events, provider summaries, IPC types | Split: shapes re-declared per side (`apps/desktop/src/types/sidecar.ts`, `apps/sidecar/src/agent-types.ts`) |

### 1.3 Classification of Architectural Findings

| ID | Finding | Classification | File-level evidence |
|---|---|---|---|
| A-01 | Bun workspaces with three members and no circular package manifests | Implemented and verified | `package.json` `workspaces`; only edge is `apps/sidecar` → `@openagent/ai` (`apps/sidecar/package.json:7`); `apps/desktop/package.json` has no workspace dependency |
| A-02 | AI SDK is UI-, DOM-, and Tauri-free | Implemented and verified | No `react`/`@tauri-apps/*` imports in `packages/ai/src`; `scripts/lint.ts` rule `ui-tauri-isolation`; `packages/ai/package.json` has only Effect dependencies |
| A-03 | AI SDK root surface leaks zero Effect types | Implemented and verified | `packages/ai/test/types/root-no-effect.test.ts` walks emitted `.d.ts` files and asserts no Effect imports |
| A-04 | AI SDK has no filesystem, sandbox, permission, persistence, session, or orchestration responsibilities | Implemented and verified | No `node:fs`/`node:child_process` in `packages/ai/src`; `packages/ai/src/core/tool.ts` models tool-call *representations* only; no sidecar import |
| A-05 | AI SDK public surface is distinguishable from internal implementation | Partially implemented | `src/internal.ts` exports `RequestExecutor` and middleware, yet is a published entry (`./internal`), so "internal" is not access-controlled; no contract inventory marks stable vs. internal exports |
| A-06 | Sidecar is the single authoritative AI/agent execution runtime | Implemented and verified | `apps/sidecar/src/server.ts` constructs `AI.make()`, `AgentRunManager`, provider manager, discovery; `apps/desktop` has zero `@openagent/ai` imports (lint rule `frontend-ai-sdk-isolation`); Rust executes no agent logic |
| A-07 | Agent runtime owns run lifecycle, abort scope, terminal status, and limits | Implemented and verified | `apps/sidecar/src/agent-runtime.ts` (`activeRuns`, `triggerAbort`, `finalizeRun`, `disposeAll`), `agent-types.ts` status unions; `apps/sidecar/test/agent.test.ts` |
| A-08 | Agent runtime emits a typed event stream over SSE with run identity | Implemented and verified | `agent-runtime.ts` `formatSseFrame`; `sse.ts`; `apps/desktop/src/transport/sidecar-client.ts` `parseSseBlock`/`consumeSseStream`; `apps/desktop/test/chat-streaming.test.tsx` |
| A-09 | Chat streaming endpoint and agent endpoint are separate execution paths | Implemented but unverified as an intentional boundary | `/v1/chat/stream` in `server.ts` and `/v1/agent/run` in `agent-routes.ts`; no test or document states why both exist or which one is authoritative for future harness work |
| A-10 | Tool registration and dispatch exist but only for a fixture tool | Partially implemented | `agent-tools.ts` registers `fixtureEchoTool` gated by `OPENAGENT_ENABLE_FIXTURE_TOOL` (`main.ts:22`); no real coding tools |
| A-11 | Tool definition, dispatch, permission decision, and sandbox enforcement are not separated | Partially implemented | `validateAndExecuteToolCall` (`agent-tools.ts:241`) performs authorization, argument validation, and execution in one module; no approval/policy module exists; `SandboxManager` is not reachable from tool execution |
| A-12 | Permission and approval policy is absent | Missing | No policy/approval module, route, event, or test anywhere in `apps/sidecar` or `apps/desktop` |
| A-13 | Sandbox policy, backend, and lifecycle manager are implemented and adversarially tested in isolation | Implemented and verified | `sandbox-backend.ts` (frozen host policy, digest-pinned image, `networkMode: "none"`), `sandbox-manager.ts`, `docker-sandbox-backend.ts`; `apps/sidecar/test/sandbox.test.ts`, `sandbox.hardening.test.ts`, `sandbox.remediation.test.ts`, `sandbox.adversarial.ts`; Feature 007 closed for Windows + Kiri with Linux runtime open (`specs/007-sandbox-remediation/verification-report.md`) |
| A-14 | Sandbox is not integrated into agent-run or tool execution | Partially implemented | `rg "SandboxManager" apps/sidecar/src` matches only `sandbox-manager.ts`; `server.ts`/`agent-runtime.ts` never construct or call it |
| A-15 | Workspace runtime is absent; only sandbox snapshot staging exists | Missing (partial staging) | No workspace module; `snapshot-source.ts` and `ProvisionOptions.workspacePath` (`sandbox-backend.ts:110`) operate on a caller-supplied path |
| A-16 | Session lifecycle is per-run only; conversation sessions are not persisted | Partially implemented | `AgentRunManager` tracks runs with a bounded terminal cache (`MAX_TERMINAL_STATUS_CACHE`); desktop holds transcript in `chat-session.ts` memory; no session store |
| A-17 | Checkpoint coordination is absent | Missing | No checkpoint module, route, event, or persisted record |
| A-18 | Persistence has exactly one non-secret store and one secret store | Implemented and verified | `SidecarDataStore` (`storage.ts`) writes `providers.json`, `models-cache.json`, `plugins.json` atomically and strips `SENSITIVE_STORAGE_KEYS`; `secret-vault.ts` + Rust `vault.rs`/`keychain.rs` own secrets |
| A-19 | Transport enforces loopback binding, bearer token, origin allowlist, and schema validation | Implemented and verified | `server.ts` (`127.0.0.1`, `verifyBearerToken`, `isAllowedOrigin`), `validation.ts` parsers, `apps/sidecar/test/sidecar.test.ts`, `apps/sidecar/test/agent.test.ts` |
| A-20 | Presentation cannot reach execution directly | Implemented and verified | No `node:fs`, `node:child_process`, `Bun.spawn`, project-relative cross-app import, or `@openagent/ai` import in `apps/desktop/src`; all calls go through `transport/sidecar-client.ts` or `transport/tauri-ipc.ts` |
| A-21 | Tauri responsibilities are separated from agent execution | Implemented and verified | `commands.rs` exposes only connection/status/restart/URL commands; `supervisor.rs` owns child lifecycle; 14 Rust tests recorded in Feature 007 verification |
| A-22 | Static boundary enforcement exists for four rules only | Partially implemented | `scripts/lint.ts`: `ui-tauri-isolation`, `frontend-ai-sdk-isolation`, `astryx-no-competing-ui`/`astryx-subpath-import`, plus ESM/`any`/`catch`/`.then` rules; no rule for `apps/desktop` → sidecar source, `apps/sidecar` → desktop, `packages/ai` → sidecar, or `src-tauri` duplication |
| A-23 | Circular-dependency detection across architectural boundaries is absent | Missing | No graph check in `scripts/` or any test suite |
| A-24 | Sidecar exposes no explicit public module contract | Missing | `apps/sidecar/package.json` has no `exports`; the only de facto contract is the HTTP/SSE route surface plus `apps/desktop/src/types/sidecar.ts` |
| A-25 | A single machine-checkable owner registry for state categories is absent | Missing | Ownership is implicit in constructors (`server.ts` composition root); no registry or test asserts single ownership |
| A-26 | Future client reuse path exists only as an undocumented transport | Partially implemented | Authenticated HTTP/SSE is reusable in principle (`server.ts`), but token acquisition is Tauri-only (`tauri-ipc.ts`) and no client contract is versioned |
| A-27 | Future harness orchestration seam is implicit | Partially implemented | `AgentRunManager.startRun` is the only loop; `agent-routes.ts` comment claims "Feature 006" although `specs/006-*` does not exist |
| A-28 | MCP client capability is absent | Missing | No MCP module; only a constitution obligation |
| A-29 | Architecture documentation covers frontend concerns only | Partially implemented | `docs/frontend-architecture.md` (33 IDs) and `docs/architecture-coverage.md`; no system-architecture dependency rules, ownership matrix, or component decisions |
| A-30 | Baseline quality gates | Partially verified | `lint` pass, `typecheck` pass, AI 59/59, sidecar 63/63; desktop 22 pass / 15 fail; root `bun test` OOM (see §1.1) |
| A-31 | Feature numbering anomaly | Not applicable (documentation defect) | `specs/005-*` appears twice (`005-chat-auth-hardening`, `005-swiss-workbench-ui`); `specs/006-*` is missing while code cites "Feature 006"; next free number is `010` |

### 1.4 Gap Analysis and Risk Register

| ID | Gap | Impact if unresolved | Severity |
|---|---|---|---|
| G-01 | No explicit permitted/prohibited dependency matrix; only four ad-hoc lint rules (`scripts/lint.ts`) | Harness work can introduce cross-layer imports that pass review | High |
| G-02 | No cycle detection between layers/modules | Refactors can create hidden cycles that break independent testability | High |
| G-03 | Permission/approval, workspace runtime, session lifecycle, checkpoints, and MCP are absent but not recorded as deferred dependencies | Harness features may grow ad-hoc, unowned implementations | High |
| G-04 | Sandbox is implemented but unwired (`A-14`) | First real tool may bypass the sandbox or duplicate its policy | High |
| G-05 | Tool authorization, dispatch, and execution share one module (`A-11`) | Approval and sandbox enforcement cannot be inserted without re-touching the dispatcher | High |
| G-06 | Sidecar has no public contract or exports (`A-24`) and event types are duplicated per side | Any alternative client must copy shapes; drift is undetectable | Medium |
| G-07 | No ownership registry (`A-25`) | Two components can claim the same state category | Medium |
| G-08 | `@openagent/ai/internal` is a published entry (`A-05`) | Consumers may depend on unstable internals, blocking SDK refactors | Medium |
| G-09 | Two chat execution paths (`/v1/chat/stream`, `/v1/agent/run`) with no stated precedence (`A-09`) | Harness integration may revive the non-agent path | Medium |
| G-10 | Architecture documentation covers only frontend concerns (`A-29`) | Rules live in chat, AGENTS prose, and reviewers' memory | Medium |
| G-11 | Desktop suite is red at baseline: 22 pass / 15 fail; root aggregate test run OOMs (`A-30`) | Regressions cannot be distinguished from pre-existing failures | High (verification integrity) |
| G-12 | No hosted CI; gates depend on local developer discipline (`§1.1`) | Enforcement is not guaranteed for contributions | Medium |
| G-13 | Documentation traceability defects: duplicate `005`, missing `006` (`A-31`) | Prior decisions are hard to audit; new specs may collide | Low |

### 1.5 Allowed and Prohibited Dependency Relationships

Rule IDs are stable and are the identifiers enforcement must report. `→` means "may import/consume".

**Permitted (must be asserted by the architecture check):**

| Rule | Permitted edge | Basis |
|---|---|---|
| DEP-ALLOW-01 | `packages/ai` → external libraries only (`effect`, `@effect/platform*`); no workspace package | `packages/ai/package.json`; Constitution II |
| DEP-ALLOW-02 | `apps/sidecar` → `@openagent/ai` public entries; Node/Bun built-ins; its own `src/**` modules; `apps/sidecar/test/**` → `src/**` and `@openagent/ai/testing` | `apps/sidecar/package.json`; existing test imports |
| DEP-ALLOW-03 | `apps/desktop` → `react`, `react-dom`, `@astryxdesign/*`, `@tauri-apps/api`, its own `src/**`, `src/**` → `test/**` | `apps/desktop/package.json`; Astryx governance |
| DEP-ALLOW-04 | `apps/desktop` → `apps/sidecar` **only** through authenticated HTTP/SSE at runtime, and → native shell **only** through `transport/tauri-ipc.ts` commands | `sidecar-client.ts`, `tauri-ipc.ts`; Constitution I/IV |
| DEP-ALLOW-05 | `apps/desktop/src-tauri` → OS/Tauri crates and local `src/**`; no TypeScript execution | `Cargo.toml`; `commands.rs` |

**Prohibited (must be detected and reported, never silently accepted):**

| Rule | Prohibited edge | Why |
|---|---|---|
| DEP-DENY-01 | `packages/ai` → `react`, `react-dom`, `@tauri-apps/*`, DOM-only APIs, `node:fs`/`node:child_process` | SDK must stay portable and UI-agnostic (Constitution II) |
| DEP-DENY-02 | `packages/ai` → `apps/sidecar`, `apps/desktop`, or any application module | SDK must not own orchestration, tools execution, sandbox, permissions, sessions, persistence |
| DEP-DENY-03 | `apps/sidecar` → `apps/desktop`, `@openagent/desktop`, `react`, `@astryxdesign/*`, `@tauri-apps/api` | Backend must not depend on presentation or the desktop shell |
| DEP-DENY-04 | `apps/desktop` → `@openagent/ai` (any entry), `@openagent/sidecar`, `apps/sidecar/src/**`, `packages/ai/src/**` | Presentation must not execute AI or reach backend internals |
| DEP-DENY-05 | `apps/desktop` → `node:fs`, `node:child_process`, `Bun.spawn`, unrestricted shell | WebView must not obtain filesystem/shell authority (Constitution V) |
| DEP-DENY-06 | Any file outside `apps/desktop/src/transport/` that performs HTTP `fetch` to the sidecar, or outside `src-tauri` that invokes IPC directly | One controlled transport boundary |
| DEP-DENY-07 | `apps/desktop/src-tauri` implementing agent orchestration, provider calls, tool dispatch, or sandbox policy in Rust | Single authoritative runtime (Constitution I) |
| DEP-DENY-08 | Any workspace module importing its own architectural layer transitively in a cycle (`ai → sidecar → ai`, `desktop → sidecar source → desktop`, `sidecar → desktop → sidecar`) | Independent testability and one-way flow |
| DEP-DENY-09 | Application or presentation code consuming `@openagent/ai/internal` | Internal surface is not a supported contract |

**Enforcement mapping (planned, not yet implemented):** `DEP-DENY-01/02` extend `scripts/lint.ts` `ui-tauri-isolation`; `DEP-DENY-03` and `DEP-DENY-09` are new; `DEP-DENY-04` extends `frontend-ai-sdk-isolation`; `DEP-DENY-05/06` are new; `DEP-DENY-07` is a Rust-side review + existing IPC inventory check; `DEP-DENY-08` is a new import-graph check.

### 1.6 Responsibility and Ownership Matrix

Every application-level responsibility and state category must have exactly one authoritative owner. "Declared" means the owner is fixed by this specification even though the capability is deferred.

| Responsibility / state category | Authoritative owner | Persistence | Consumer contract | Current status |
|---|---|---|---|---|
| Provider abstractions, protocols, stream events, tool-call representations | `packages/ai` | none | `@openagent/` root and subpath exports | Implemented and verified |
| Agent run lifecycle, abort scope, terminal status, turn/tool budgets | `AgentRunManager` (`apps/sidecar/src/agent-runtime.ts`) | in-memory, bounded terminal cache | SSE `run-*`/`turn-*`/`tool-*` events | Implemented and verified |
| Harness orchestration (future) | Declared: `apps/sidecar` orchestration module layered on `AgentRunManager` | TBD by future foundation | Existing SSE event contract; additive only | Deferred |
| Tool registration and definitions | `AgentToolRegistry` + `HostAgentTool` (`agent-tools.ts`) | none (registration is process-local) | `tools` allowlist in `/v1/agent/run` payload | Partially implemented (fixture only) |
| Tool dispatch and argument validation | `validateAndExecuteToolCall` (`agent-tools.ts`) | none | tool-result events | Partially implemented |
| Permission and approval decisions | Declared: dedicated policy module in `apps/sidecar` (not `agent-tools.ts`) | future policy/audit store | future approval events; must precede dispatch | Missing (deferred) |
| Sandbox execution and container lifecycle | `SandboxManager` + `SandboxBackend` (`apps/sidecar/src/sandbox-*.ts`) | container + snapshot staging | `provisionRun`/`executeInRun`/`cancelRun`/`disposeRun` | Implemented and verified in isolation; not wired (A-14) |
| Workspace runtime (future) | Declared: `apps/sidecar` workspace module; sandbox receives a resolved workspace path | future workspace metadata | future workspace contract | Missing (deferred) |
| Session lifecycle (conversation sessions) | Declared: `apps/sidecar` session module; per-run lifecycle stays in `AgentRunManager` | future session store | future session routes; additive | Partially implemented (runs only) |
| Checkpoint coordination (future) | Declared: `apps/sidecar` checkpoint module | future checkpoint store | future checkpoint events | Missing (deferred) |
| Provider connection records | `ProviderManager` + `SidecarDataStore` (`providers.json`) | atomic JSON, secrets stripped | `/v1/providers*` JSON | Implemented and verified |
| Model discovery cache | `ModelDiscoveryService` + `SidecarDataStore` (`models-cache.json`) | atomic JSON | `/v1/providers/:id/models` | Implemented and verified |
| Declarative provider plugins | `PluginRegistry` + `SidecarDataStore` (`plugins.json`) | atomic JSON | `/v1/plugins*` | Implemented and verified |
| Credentials and OAuth tokens | `SidecarSecretVault` + Rust `vault.rs`/`keychain.rs` | OS keychain / loopback vault | opaque handles only | Implemented and verified |
| HTTP/SSE transport, auth, origin, request validation | `apps/sidecar/src/server.ts` + `validation.ts` | none | documented HTTP/SSE routes | Implemented and verified |
| Sidecar lifecycle supervision and session token | `src-tauri` (`supervisor.rs`, `token.rs`) | process memory | IPC commands | Implemented and verified |
| Draft text, transcript projection, execution mode, in-flight controller | `useChatSession` (`apps/desktop/src/chat-session.ts`) | in-memory only | component props | Implemented and verified |
| Provider aliases / UI preferences | `provider-aliases.ts` | `localStorage`, versioned, no secrets | hooks | Implemented and verified |
| Native filesystem/OS authority | `src-tauri` only | OS | typed IPC | Implemented and verified |

### 1.7 ARCH01–ARCH12 Concept Mapping

The twelve requested concepts are new system-level IDs. They must not duplicate or replace the existing 33 frontend IDs; each maps onto existing catalog entries (FE/AI) and adds only the cross-layer obligations those entries do not express.

| ARCH ID | Concept | Existing catalog coverage | Additional obligation introduced here |
|---|---|---|---|
| ARCH01 | Separation of Concerns | FE01, FE12, AI04 | Declare the three runtime layers plus native shell and the "one owner per responsibility" rule |
| ARCH02 | Dependency Direction and Dependency Graph | FE01, FE04 | Explicit permitted/prohibited edge table and cycle detection (`DEP-*`) |
| ARCH03 | Module Boundaries and Encapsulation | FE01, AI08 | Per-module public surface; sidecar internals not importable by clients |
| ARCH04 | Public Interfaces and Internal Contracts | FE06, FE17 | Contract inventory marking stable vs. internal exports; sidecar app contract |
| ARCH05 | Runtime Ownership and Lifecycle | AI04, AI07, FE13 | Owner matrix for runtime, sandbox, session, checkpoints |
| ARCH06 | Transport and Client Boundaries | FE06, AI01, AI04 | Single transport boundary; client-agnostic HTTP/SSE contract |
| ARCH07 | UI and Platform Independence | FE12, FE15, AI15 | SDK and backend independence from WebView/Tauri; IPC-only platform access |
| ARCH08 | Security and Execution Boundaries | FE15, AI08, AI14 | Distinct authorization, approval, dispatch, and sandbox enforcement responsibilities |
| ARCH09 | State Ownership and Persistence Boundaries | FE03, FE10, AI05, AI06, AI12 | Machine-checkable ownership registry; non-secret vs. secret stores |
| ARCH10 | Automated Architectural Enforcement | FE17, FE01 | Rules run inside existing gates with actionable, deterministic reports |
| ARCH11 | Extensibility and Future Harness Integration | AI07, AI08, AI13, FE01 | Reuse path for CLI/harness without duplicating provider, tool, sandbox, persistence |
| ARCH12 | Backward Compatibility and Migration Safety | FE10, FE17 | Additive-only change; recorded baseline; no behavior/security weakening |

### 1.8 Explicit Evaluation of Missing Physical Components

Each candidate is evaluated against the same eight criteria. Evidence and decisions are binding for Foundation 01.

#### 1.8.1 `apps/cli`

| Criterion | Assessment |
|---|---|
| Current implementation and ownership | No CLI exists. Execution capability lives in `apps/sidecar` and is reachable over authenticated loopback HTTP/SSE (`server.ts`); token acquisition is desktop-specific (`tauri-ipc.ts`, Rust `token.rs`) |
| Required before harness development | No. Harness work runs in the sidecar and does not need a second head |
| Benefits of a separate app | Scriptability, CI driving, headless testing of real flows |
| Drawbacks | A second client would duplicate transport/SSE parsing (`apps/desktop/src/transport/sidecar-client.ts`, 444 lines) unless a shared contract exists; it would also require a non-Tauri token/bootstrap path that does not exist |
| Dependency and isolation requirements | Would consume only the sidecar contract; must never import `apps/sidecar/src/**` or `@openagent/ai` orchestration |
| Independent testability and reusability | Testability would come from the sidecar contract, not from the CLI itself |
| Security boundary impact | Requires a second process-launch/token-issuance model; highest risk of weakening the per-session token boundary |
| Migration complexity / backward compatibility | Zero migration now; adding later is additive if the contract is fixed first |
| **Decision** | **Defer.** Do not create `apps/cli`. Foundation 01 must instead fix the *client-agnostic contract* (`ARCH06`, FR-012, FR-013) so a future CLI is a thin consumer. Revisit trigger: a named automation or headless-verification requirement. Accountable owner: sidecar maintainers. |

#### 1.8.2 `packages/tools`

| Criterion | Assessment |
|---|---|
| Current implementation and ownership | `apps/sidecar/src/agent-tools.ts` holds `HostAgentTool`, `AgentToolRegistry`, `validateAndExecuteToolCall`, and the only tool (`fixtureEchoTool`), gated behind `OPENAGENT_ENABLE_FIXTURE_TOOL` |
| Required before harness development | No. The registry interface is the seam the harness needs; physical location is irrelevant to a single consumer |
| Benefits of a separate package | Would make tool contracts reusable by a future CLI/in-process harness and enforce dependency direction on tool code |
| Drawbacks | One consumer today; the package would need transport/event types or duplicate them; extraction would force churn in `agent-runtime.ts`, `server.ts`, and the `agent.test.ts` suite for zero new capability |
| Dependency and isolation requirements | If extracted later: depends on `@openagent/ai` types only, must not depend on `apps/sidecar` runtime, sandbox, or persistence |
| Independent testability and reusability | Already testable in place (`agent.test.ts` exercises registry, allowlist denial, invalid JSON, abort) |
| Security boundary impact | Neutral today; extraction risks implying tools are independently runnable outside the authorized sidecar |
| Migration complexity / backward compatibility | High churn for no behavioral gain; would break `fixtureEchoTool` imports across tests |
| **Decision** | **Defer; retain the sidecar module.** Foundation 01 must instead split responsibilities inside `agent-tools.ts` (definition vs. dispatch vs. policy vs. sandbox enforcement, FR-009/FR-010). Revisit trigger: a second runtime consumer (CLI or in-process harness) or ≥3 real tools. Accountable owner: sidecar maintainers. |

#### 1.8.3 `packages/sandbox`

| Criterion | Assessment |
|---|---|
| Current implementation and ownership | `apps/sidecar/src/sandbox-backend.ts` (policy + abstract backend), `sandbox-manager.ts` (lifecycle), `docker-sandbox-backend.ts` (1,667 lines), `snapshot-source.ts`; owned and tested in `apps/sidecar`, verified by Feature 007 for Windows + Kiri, Linux runtime open |
| Required before harness development | Not as a package. **Integration** is required before any real command-execution tool ships, but that is a later foundation |
| Benefits of a separate package | Strongest case of the three: high-risk code with a narrow interface, independent adversarial testing, and a security boundary worth isolating from general sidecar code |
| Drawbacks | The backend already imports `node:child_process`/`node:fs`; extraction does not add isolation (same process), would require moving a frozen host policy and five test suites, and risks suggesting the sandbox is a public library |
| Dependency and isolation requirements | Would need `@openagent/ai`-free, sidecar-free surface; policy objects must stay host-owned and non-overridable |
| Independent testability and reusability | Already independently testable in place (`sandbox.test.ts`, `sandbox.hardening.test.ts`, `sandbox.adversarial.ts`, `sandbox.remediation.test.ts`) |
| Security boundary impact | Extraction without process isolation changes no security property; a rushed move could regress the fail-closed policy enforced by `assertValidHostPolicy` |
| Migration complexity / backward compatibility | High: moving 2,300+ lines and four test suites, re-pointing imports, re-running Kiri qualification |
| **Decision** | **Defer; retain the sidecar module, and record integration debt explicitly.** Foundation 01 fixes `SandboxManager` as the sole execution authority (FR-011) and records the unwired state as a hard dependency for the tool-execution foundation. Revisit trigger: a requirement to run the sandbox out-of-process, a second consumer, or a security review demanding a separately audited artifact. Accountable owner: sandbox maintainers. |

### 1.9 Unresolved Architectural Decisions

| ID | Decision needed | Options | Default if unresolved |
|---|---|---|---|
| OD-01 | Where enforcement lives | (a) extend `scripts/lint.ts`; (b) add `scripts/architecture/` checker invoked by `bun run lint`; (c) both | (b) with a thin `lint` entry, to keep rules and reports reviewable without growing one 300-line AST pass |
| OD-02 | How the client-agnostic contract is expressed | (a) documented OpenAPI-style route + event spec; (b) shared `types` module; (c) generated schema | (a) now, (b) only if a second in-repo consumer appears; both are additive |
| OD-03 | Whether `@openagent/ai/internal` remains a published entry | (a) keep with documented "unsupported" status; (b) remove; (c) gate by package condition | (a) now; removing it would be a breaking change outside this feature's safety scope |
| OD-04 | Whether desktop event types remain hand-mirrored | (a) accept duplication with a drift test; (b) introduce shared contract types | (a) now, because introducing a package is out of scope; drift must be covered by a fixture test |
| OD-05 | Sandbox integration sequencing | (a) wire in the tool-execution foundation; (b) separate sandbox-integration foundation before tools | (a), because tools without execution have no sandbox need; must be recorded as a hard dependency |

---

## 2. Clarifications

No blocking clarification is required; repository evidence resolves the scope questions. The following defaults are recorded so planning cannot silently reinterpret them.

| ID | Question | Resolved default | Basis |
|---|---|---|---|
| D-01 | Does this feature create or extract packages/apps? | No. All three candidates are deferred with triggers (§1.8) | Zero second consumer; no isolation/security gain demonstrated; user scope constraints |
| D-02 | Does enforcement require a new runtime dependency? | No. Rules are implemented with the existing TypeScript compiler API and Bun test runner | `scripts/lint.ts` already uses `typescript`; constitution forbids speculative infrastructure |
| D-03 | Are the two streaming endpoints both retained? | Yes, behavior-preserving; the agent path is designated authoritative for harness work and the chat path is marked legacy-compatible (no removal) | Removing `/v1/chat/stream` would break accepted behavior; scope forbids reopening features without a defect |
| D-04 | Is a red desktop baseline in scope to fix? | No. The 15 pre-existing failures are recorded as open, and this feature must prove it adds zero new failures | Constitution IX (evidence-based completion); user scope forbids unrelated fixes |
| D-05 | Do ARCH01–ARCH12 replace the FE/AI catalog? | No. ARCH IDs are additional cross-layer entries that reference existing IDs (§1.7) | User instruction not to duplicate identifiers |

---

## 3. User Scenarios & Testing *(mandatory)*

### User Story 1 - A Contributor Can Verify Layering Without Reading Every Module (Priority: P1)

A contributor who adds a harness or tool feature can look up the permitted dependency edges and state owners, run the normal gates, and get a pass/fail verdict that matches the documented rules.

**Why this priority**: Without enforceable, documented direction rules, every subsequent foundation is free to erode the architecture.

**Independent Test**: Introduce a representative prohibited import in a scratch copy of the tree, run the architecture gate, and confirm a non-zero exit with an actionable message; run the same gate on the unmodified tree and confirm exit zero.

**Acceptance Scenarios**:

1. **Given** the unmodified repository, **When** the architecture gate runs, **Then** it reports zero violations and exits successfully within the recorded budget.
2. **Given** a file under `packages/ai` importing `react`, **When** the gate runs, **Then** it reports the rule, file, line, prohibited target, and remediation, and exits non-zero.
3. **Given** a file under `apps/desktop` importing `apps/sidecar/src/agent-runtime.ts`, **When** the gate runs, **Then** the cross-layer violation is reported with the same clarity.
4. **Given** a module graph that forms a cycle between layers, **When** the gate runs, **Then** the cycle path is reported and the gate fails.

### User Story 2 - The Sidecar Remains the Only Place Where Work Happens (Priority: P1)

A user of the desktop application continues to get identical behavior, and no presentation or native-shell code can execute AI, tools, an agent loop, filesystem operations, or sandbox commands.

**Why this priority**: Duplicate execution authority is the single most expensive architectural failure to unwind, and it is also a security regression.

**Independent Test**: Static inspection plus gate fixtures prove that `apps/desktop` and `src-tauri` contain no AI imports, no execution loops, no direct filesystem/shell use, and that every network call originates from the single transport module.

**Acceptance Scenarios**:

1. **Given** the desktop sources, **When** the dependency gate runs, **Then** zero `@openagent/ai`, `@openagent/sidecar`, sidecar-source, filesystem, or shell imports are found.
2. **Given** a desktop component that calls `fetch` directly instead of the transport module, **When** the gate runs, **Then** the bypass is rejected.
3. **Given** the Rust shell, **When** its command inventory is inspected, **Then** only supervision/status/restart/external-URL commands exist and no provider, tool, or sandbox logic is present.
4. **Given** the existing desktop flows (chat streaming, agent runs, provider/settings), **When** the feature is delivered, **Then** behavior is unchanged and the previously passing tests still pass.

### User Story 3 - Every Responsibility and State Category Has One Named Owner (Priority: P2)

A maintainer or agent needs to know which module owns a run, a session, a sandbox container, a provider record, a secret, a checkpoint, or the transcript, and must find exactly one answer.

**Why this priority**: The harness will add session and checkpoint state; without a fixed owner rule, that state will be split across layers.

**Independent Test**: Read the ownership registry and confirm every category resolves to exactly one module; run the uniqueness check and confirm duplicate/missing entries fail.

**Acceptance Scenarios**:

1. **Given** the ownership registry, **When** it is validated, **Then** every state category and responsibility appears exactly once and names an existing module.
2. **Given** a category listed under two owners, **When** the check runs, **Then** it fails and names both owners.
3. **Given** a deferred category (permission, workspace, checkpoint, session persistence), **When** the registry is read, **Then** the owner is declared, status is deferred, and an accountable owner and review trigger exist.

### User Story 4 - Future Clients and Harness Code Reuse Capabilities Instead of Copying Them (Priority: P2)

A future CLI or harness integration consumes the sidecar's documented contract and reuses provider, tool, sandbox, and persistence behavior rather than reimplementing it.

**Why this priority**: Copying execution logic is the most likely way the boundaries are lost once a second client exists.

**Independent Test**: Review the contract inventory and confirm that each capability has exactly one implementation site plus a documented consumer path; confirm the gate rejects client-side duplication.

**Acceptance Scenarios**:

1. **Given** a documented capability list (provider calls, tool dispatch, sandbox execution, persistence), **When** implementation sites are counted, **Then** each has exactly one.
2. **Given** a hypothetical CLI, **When** its required contract is identified, **Then** it needs only the transport contract and no sidecar internals.
3. **Given** an agent or harness feature that attempts to add a second provider or persistence path, **When** reviewed against the rules, **Then** the duplication is reported as a violation, not accepted as a variant.

### User Story 5 - Violations Are Visible and Blocks Are Honest (Priority: P3)

A reviewer can see exactly why a boundary exists, what is deferred, and which checks are unproven, instead of discovering that a rule was quietly skipped.

**Why this priority**: Enforcement without honest reporting becomes ceremonial.

**Independent Test**: Audit the architecture record against the repository and confirm every claim is either evidenced or explicitly marked open/deferred.

**Acceptance Scenarios**:

1. **Given** a check cannot run in an environment, **When** results are reported, **Then** it is recorded as open with the reason and is not counted as a pass.
2. **Given** a deferred capability, **When** the deferred matrix is read, **Then** it lists the current state, reason, accountable owner, and review trigger.
3. **Given** the pre-existing red desktop baseline, **When** this feature is verified, **Then** the report distinguishes pre-existing failures from new ones.

### Edge Cases

- A check target directory is absent (for example, a future `apps/cli`): the gate must skip it deterministically and visibly, never silently treat it as passing evidence.
- New source file extensions or generated `.d.ts` files appear: the gate must include them or explicitly exclude them with a stated reason.
- A type-only import crosses a prohibited boundary: it is still a violation, because it creates compile-time coupling.
- A dynamic `await import()` or relative path escapes the layer: it must be detected by resolved-path inspection, not just module-specifier text matching.
- A legitimate exception is required (for example, a test importing a fixture): the exception must be declared per rule with a reason, not by disabling the rule.
- The gate runs on Windows and on POSIX: path normalization must not change results.
- A package is renamed or a new workspace member appears: the gate must fail closed with an explicit "unclassified layer" error rather than skipping.
- Architecture documentation drifts from code: the owning document must be the single authority, and a check must fail when a declared rule references a missing module.

---

## 4. Requirements *(mandatory)*

### 4.1 Functional Requirements

**Layer definition and dependency direction**

- **FR-001**: The repository MUST define exactly four architectural layers — AI SDK (`packages/ai`), application/execution (`apps/sidecar`), presentation (`apps/desktop`), and native shell (`apps/desktop/src-tauri`) — and MUST map every workspace member to one layer, failing closed for unmapped members.
- **FR-002**: The architecture MUST publish permitted and prohibited import edges as stable rule IDs (`DEP-ALLOW-*`, `DEP-DENY-*`) with the layer, direction, and rationale for each, matching §1.5.
- **FR-003**: A static check MUST detect every prohibited edge in a fixture set that covers module specifiers, type-only imports, dynamic imports, and relative paths that resolve across layers.
- **FR-004**: A static check MUST detect cycles across layer and module boundaries and MUST report the cycle path; a fixture containing an injected cycle MUST fail the gate.
- **FR-005**: The check MUST fail closed when it encounters a workspace member, source root, or import form it cannot classify, reporting the unclassified item rather than skipping it.

**AI SDK independence**

- **FR-006**: `packages/ai` MUST declare no workspace dependency, and MUST contain zero imports of React, DOM-only APIs, Tauri APIs, filesystem/process APIs, application modules, sandbox, permission, session, persistence, or orchestration code; this MUST be verified by both the static check and the existing declaration-surface check.
- **FR-007**: The SDK's public contract inventory MUST distinguish stable entries (`.`, `./effect`, `./testing`, `./apis`, `./providers`) from the unsupported `./internal` entry, and application/presentation code MUST NOT import the unsupported entry.
- **FR-008**: The SDK MUST remain independently testable without a sidecar, desktop app, native shell, network, or provider credentials.

**Application/execution ownership**

- **FR-009**: Each of the following responsibilities MUST have exactly one named owner inside `apps/sidecar` and MUST be recorded in the ownership registry: agent runtime, harness orchestration, tool registration/definitions, tool dispatch/validation, permission and approval decisions, sandbox execution, workspace runtime, session lifecycle, checkpoint coordination, persistence, transport and event delivery.
- **FR-010**: Tool definitions, tool dispatch, authorization decisions, and sandbox enforcement MUST be distinct responsibilities with defined seams; tool execution MUST NOT be reachable except through the authorized dispatch path, and authorization MUST NOT be implemented inside an execution backend.
- **FR-011**: `SandboxManager`/`SandboxBackend` MUST be fixed as the sole authority for sandboxed command execution; no other module may construct containers or relax the host policy, and its current non-integration MUST be recorded as a dependency rather than hidden.
- **FR-012**: The sidecar's externally consumable contract (routes, auth requirements, request/response/event shapes, error codes, terminal statuses) MUST be documented as the single client contract; `apps/desktop` MUST remain a consumer of that contract and MUST NOT depend on sidecar source.
- **FR-013**: The architecture MUST permit a future CLI or harness client to consume the sidecar contract without duplicating provider, tool, sandbox, or persistence logic; this feature MUST NOT add such a client.

**Presentation and platform boundaries**

- **FR-014**: `apps/desktop` MUST contain zero `@openagent/ai`, `@openagent/sidecar`, `apps/sidecar/**`, and `packages/ai/**` imports, zero direct filesystem/shell/process access, and zero agent orchestration logic.
- **FR-015**: All sidecar communication from the presentation layer MUST originate in the designated transport module, and all native-platform operations MUST go through typed IPC commands; a second channel MUST be rejected by the check.
- **FR-016**: Tauri responsibilities MUST be documented separately from agent execution: child supervision/health, per-session token issuance, keychain/`SecretStore` access, vault bridging, least-privilege capabilities, and HTTPS-only external launch. No agent, provider, tool, or sandbox logic may live in Rust.

**State ownership and persistence**

- **FR-017**: The repository MUST contain one machine-checkable ownership registry in which every state category and responsibility appears exactly once with an owner module path, persistence location, and current status (implemented, partial, missing, deferred).
- **FR-018**: The ownership check MUST fail when a category is missing, duplicated, or names a non-existent module, and MUST fail when a deferred category lacks an accountable owner or review trigger.
- **FR-019**: Secrets MUST remain exclusively owned by the OS keychain/loopback vault path, and non-secret persistence MUST remain exclusively owned by the sidecar data store with sensitive keys stripped; the feature MUST NOT add a new persistence location.

**Enforcement, reporting, and compatibility**

- **FR-020**: Architecture rules MUST run inside the existing quality gates (`bun run typecheck`, `bun run lint`, `bun run test`, `bun run build:types`) without adding a new runtime dependency, and the full architecture check MUST run offline.
- **FR-021**: Every violation MUST report the rule ID, layer/edge, file and line, the offending target, a short remediation, and exit non-zero; checks MUST NOT be silently skipped, and a skipped target MUST be stated in output.
- **FR-022**: The change MUST be additive and behavior-preserving: no route, payload, event, exported type, security control, sandbox policy, or accepted feature behavior may be removed or weakened; the pre-existing test baseline (`packages/ai` 59/59, `apps/sidecar` 63/63, `apps/desktop` 22 pass/15 fail) MUST be recorded and MUST not gain new failures.
- **FR-023**: Architecture documentation MUST be consolidated so that each rule, ownership category, and component decision has exactly one canonical location, cross-referenced from `docs/architecture-coverage.md`, without duplicating ARCH IDs into the existing FE/AI catalog.
- **FR-024**: Missing capabilities that belong to later foundations (harness orchestration, permissions/approvals, workspace runtime, session persistence, checkpoints, MCP, real tools) MUST be recorded as deferred dependencies with an owner and review trigger, and MUST NOT be represented as implemented or stubbed with dead code.

### 4.2 Mapping to Mandated Architecture Requirements

| Mandated requirement | Covered by |
|---|---|
| 1. Explicitly permitted dependency direction | FR-001, FR-002, FR-005 |
| 2. Prohibited cross-layer imports detectable | FR-003, FR-014, FR-015, FR-021 |
| 3. Circular dependencies prevented | FR-004 |
| 4. AI providers independent of orchestration | FR-006, FR-007, FR-008 |
| 5. Presentation cannot bypass execution | FR-014, FR-015, FR-016 |
| 6. Tool definition/execution/permission/sandbox distinct | FR-010, FR-011 |
| 7. Single authoritative owner per state category | FR-009, FR-017, FR-018 |
| 8. Public contracts distinguished from internals | FR-007, FR-012 |
| 9. Future harness reuses instead of duplicating | FR-012, FR-013, FR-024 |
| 10. Automated tests and existing CI gates | FR-020, FR-021 |
| 11. Existing behavior/security/features compatible | FR-011, FR-019, FR-022 |
| 12. Violations reported, never silently accepted | FR-005, FR-021, FR-023, FR-024 |

### 4.3 Non-Functional Requirements

- **NFR-001 (Determinism and Offline Execution)**: Every architecture check MUST be deterministic and offline (no network, no provider credentials, no Docker requirement), and MUST produce identical results on Windows and POSIX paths.
- **NFR-002 (Check Performance)**: The complete architecture check MUST finish within 60 seconds on the development machine for the current tree size (122 linted TypeScript files plus Rust inventory) and MUST NOT increase the existing `bun run lint` runtime by more than 2×.
- **NFR-003 (Compatibility and Migration Safety)**: All changes MUST be additive; existing exports, routes, event names, payload fields, error codes, and security controls MUST remain valid. Any unavoidable change requires a documented migration note and a compatibility test.
- **NFR-004 (Security Preservation)**: The feature MUST NOT weaken loopback binding, bearer-token verification, origin allowlisting, request validation, secret redaction, host-owned sandbox policy, or least-privilege Tauri capabilities. Diagnostics MUST NOT print secrets or raw credentials.
- **NFR-005 (Testability and Isolation)**: Each module MUST remain testable in isolation with deterministic fakes; `packages/ai` MUST be testable with no sidecar, `apps/sidecar` with in-memory vault/store and fake Docker, and `apps/desktop` with the transport seam mocked.
- **NFR-006 (Documentation Governance)**: Each architectural rule and ownership category MUST have exactly one canonical statement, stable IDs, and a traceability link to the enforcing check; conflicting duplicates are a defect.
- **NFR-007 (Frontend Non-Impact)**: No visual, interaction, accessibility, token, or layout change is permitted; the frontend matrix classifications must reflect that no UI surface changes.
- **NFR-008 (Evidence Integrity)**: Every claimed pass MUST cite the revision, command, scope, and result; unavailable or failing checks (including the pre-existing desktop failures) MUST be recorded as open.

### 4.4 Key Entities

- **Layer**: One of the four architectural layers, with a member path set and an allowed/denied edge set. Authoritative source: the architecture record.
- **Dependency Rule**: A stable-ID statement (`DEP-ALLOW-*` / `DEP-DENY-*`) with source layer, target, rationale, and enforcing check.
- **Module Contract**: The supported surface of a module (entry points, route/event shapes) plus its explicitly unsupported surface.
- **Ownership Category**: A responsibility or state slice with exactly one owner module, persistence location, consumer contract, and status.
- **Architecture Violation**: Rule ID, offending file/line, source and target, remediation, severity, and gate exit behavior.
- **Foundation Decision Record**: A component or capability decision (implement now / defer / retain) with evidence, owner, and revisit trigger.
- **Baseline Record**: The recorded gate results (commands, counts, failures) that later verification must compare against.

---

## 5. Success Criteria *(mandatory)*

### Measurable Outcomes

- **SC-001 (Dependency direction)**: Every permitted and prohibited edge in §1.5 has at least one enforcing check, and the clean tree reports **0 violations** with the gate exiting successfully.
- **SC-002 (Detection completeness)**: A fixture suite of **at least 12** prohibited-edge cases (module specifier, type-only, dynamic import, relative cross-layer path, client-side fetch bypass, internal-entry import, Rust duplication inventory, cycle injection) is detected with **0 false negatives** and **0 false positives** on the clean tree.
- **SC-003 (AI SDK independence)**: `packages/ai` reports **0** forbidden imports and **0** workspace dependencies, and the emitted declaration surface contains **0** React/DOM/Tauri/Effect-in-root references (reusing the existing declaration check).
- **SC-004 (Presentation cannot bypass execution)**: `apps/desktop` reports **0** AI/SDK, sidecar-source, filesystem, shell, and off-transport network accesses; a bypass fixture is rejected.
- **SC-005 (Ownership completeness)**: **100%** of the responsibilities/state categories in §1.6 appear exactly once in the ownership registry; a duplicate, a missing category, and a deferred category without owner/trigger each fail with a specific message.
- **SC-006 (Cycles)**: The module graph reports **0** layer-crossing cycles, and an injected cycle fixture is detected and reported with its path.
- **SC-007 (Gate preservation)**: `bun run typecheck`, `bun run build:types`, and `bun run lint` exit successfully; `packages/ai` maintains **59/59** and `apps/sidecar` **63/63** passing tests; `apps/desktop` gains **0 new failures** relative to the recorded 22 pass / 15 fail baseline.
- **SC-008 (Actionable reporting)**: **100%** of sampled violations (at least 3) include rule ID, file:line, edge, and remediation; no violation is reported without a rule ID, and no skipped target is omitted from output.
- **SC-009 (Performance)**: The complete architecture check completes in **≤ 60 seconds** offline and does not more than double `bun run lint`.
- **SC-010 (Harness readiness)**: Repository inspection shows exactly **one** implementation site each for provider calls, tool dispatch, sandbox execution, and persistence, and the documented client contract is sufficient for a non-desktop consumer without importing sidecar internals.
- **SC-011 (Documentation completeness)**: **33/33** FE/AI concepts and **12/12** ARCH concepts are classified for this feature with an owner, a criterion, and a planned check; **0** duplicate ARCH/FE/AI identifiers exist.
- **SC-012 (Honest baseline)**: The verification record distinguishes pre-existing failures (desktop 15, aggregate OOM) from new results, and lists the Linux sandbox qualification and hosted-CI absence as open items.

---

## 6. Scope Boundaries & Assumptions

- **In Scope**: Architectural discovery and evidence; layer and dependency rules; ownership registry; public/internal contract inventory; sidecar client contract documentation; architecture enforcement checks and their fixture tests inside the existing gates; coverage-matrix and architecture documentation updates; explicit decisions for `apps/cli`, `packages/tools`, and `packages/sandbox`.
- **Explicitly Excluded / Absent (must not be fabricated or stubbed)**: Full agent harness; harness orchestration; `apps/cli`; real coding tools; new workspace runtime; permission/approval UI or engine; session persistence; checkpoint/resume; MCP client; sandbox integration into tool execution; sandbox replacement or new backend; desktop UI redesign; package extraction; new runtime dependencies; hosted CI pipeline; fixes for pre-existing desktop test failures.
- **Allowed changes**: Documentation under `docs/` and `specs/`, new architecture check scripts and tests, additions to `scripts/lint.ts`/`package.json` scripts, and the ownership registry artifact selected during planning. No application behavior change.
- **Assumptions**: Windows 11 + Bun 1.4.5 development host; Tauri v2 WebView2 desktop runtime available for any later runtime verification; Docker/Kiri available for sandbox work in the later foundation but not required here; the existing HTTP/SSE topology is correct and preserved; the constitution (v1.3.0) remains in force; accepted features 001–009 are not reopened absent a concrete defect.
- **Dependency**: The tool-execution foundation depends on `FR-011` (sandbox as sole authority) and must wire `SandboxManager` before any real command tool ships. The session/checkpoint foundation depends on `FR-009`/`FR-017` ownership decisions.

### 6.1 Foundation Scope and Deferred Capability Matrix

| Capability | Current state (evidence) | Foundation 01 action | Deferred to | Accountable owner | Review trigger |
|---|---|---|---|---|---|
| Harness orchestration | Missing; `AgentRunManager` seam only (`agent-runtime.ts`) | Declare owner and seam; forbid duplication | Harness foundation | Sidecar maintainers | First multi-step harness plan |
| Permission/approval | Missing (no module/route/event) | Declare owner; separate policy seam from dispatch (`FR-010`) | Permission foundation | Sidecar maintainers + security reviewer | First tool with external effect |
| Workspace runtime | Missing; only sandbox `workspacePath`/`snapshot-source.ts` | Declare owner and non-overlap with sandbox | Workspace foundation | Sidecar maintainers | First file-editing tool |
| Session lifecycle/persistence | Per-run only; transcript in memory (`chat-session.ts`) | Declare owner; keep current behavior | Session foundation | Sidecar maintainers | First multi-session requirement |
| Checkpoints/resume | Missing | Declare owner; no stub | Checkpoint foundation | Sidecar maintainers | First long-running task requirement |
| Sandbox integration | Implemented in isolation, unwired (`A-14`) | Fix sole-authority rule and record debt | Tool-execution foundation | Sandbox maintainers | First command-execution tool |
| Real coding tools | Missing; fixture tool only | Retain module; split responsibilities | Tool foundation | Sidecar maintainers | First real tool |
| MCP discovery | Missing | Record as deferred; no placeholder | MCP foundation | Sidecar maintainers | First external-tool requirement |
| `apps/cli` | Missing | Defer; fix client contract (`FR-012`) | Later client foundation | Sidecar maintainers | Named headless/automation requirement |
| `packages/tools` | In `apps/sidecar` | Defer; keep in place | Revisit on second consumer or ≥3 tools | Sidecar maintainers | Second runtime consumer |
| `packages/sandbox` | In `apps/sidecar` | Defer; keep in place | Revisit on out-of-process/second consumer/security review | Sandbox maintainers | Security review or second consumer |
| Hosted CI | Missing (`.github` absent) | Record as open gap; enforcement stays script-based | Platform/CI foundation | Repository maintainers | First external contributor |
| Desktop test baseline | 22 pass / 15 fail; aggregate OOM | Record and compare; do not fix | Frontend quality foundation | Desktop maintainers | Next desktop feature |

---

## 7. Frontend Architecture Impact *(mandatory for every feature, including backend-only work)*

- **Impact Summary**: This feature changes no React component, style, token, layout, interaction, accessibility behavior, or transport payload. Boundaries examined to establish zero frontend impact: `apps/desktop/src/App.tsx` and `components/**` (render-only composition), `chat-session.ts` (presentation state owner), `transport/sidecar-client.ts` (sole HTTP/SSE boundary), `transport/tauri-ipc.ts` (sole IPC boundary), `types/sidecar.ts` (mirrored payload types), and `src-tauri/src/*` (supervision, token, keychain, vault, URL launch). The only frontend-relevant obligation is preservation: desktop must continue to consume the sidecar exclusively through these two transports. Per `D-04`, the 15 pre-existing desktop test failures are out of scope and are recorded as an open baseline.
- **Coverage Matrix Entry**: [010-architecture-boundaries](../docs/architecture-coverage.md#010-architecture-boundaries) — 33 concepts classified (9 Applicable, 2 Already Satisfied, 22 Not Applicable) plus the ARCH01–ARCH12 cross-layer table.
- **Reuse & Exclusions**: Reuses the existing 33-concept catalog and matrix (`docs/frontend-architecture.md`, `docs/architecture-coverage.md`), existing boundary lint rules (`scripts/lint.ts`), existing fixture-first test practices, and the existing owner modules listed in §1.6. No new UI component, no new theme token, no new frontend state, no speculative abstraction, and no unshipped control is introduced.
