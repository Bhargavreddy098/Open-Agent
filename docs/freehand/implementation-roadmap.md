# OpenAgent Phases 1–10 & Microsoft Freehand Integration Master Roadmap

> [!IMPORTANT]
> **REFERENCE ONLY — DO NOT IMPLEMENT CODE DIRECTLY FROM THIS DOCUMENT.**  
> **Historical record (post-Phase 9).** The React/Astryx/Tauri desktop paths and checks listed below were retired when the native GPUI Kit desktop (`apps/desktop/native`) became the only desktop; the backend scope (`packages/ai`, `apps/sidecar`) remains accurate.  
> This master roadmap records the approved architecture, 5 confirmed design decisions, and full Phases 1–10 decomposition. All implementation MUST proceed sequentially through independent Spec Kit features (`013` onwards), each passing its own Specify → Plan → Tasks → Analyze → Implement → Verify gates.
>
> **Amendment 2026-12-17, mandatory cutover ordering and slice status.** Slices execute in this order: 014R runtime and baseline qualification; 015A internal execution contract; 015B Freehand engine adapter with restricted integration tests; 015C removal of obsolete Chat-specific application paths; 016 Bash bridge, sandbox and permission enforcement; 017 context, transcript, compaction and usage; 018 sessions, checkpoints, rewind and reliability; 019-022 remaining approved capability and production verification slices; controlled Freehand production cutover only when every applicable rollout gate (`G-01` to `G-10`) is satisfied; retirement of the obsolete TypeScript production agent loop only after verified cutover. Removing the obsolete Chat pipeline (015C) and enabling Freehand for production execution are separate operations; 015C is not authorization for premature cutover, and the temporary SDK engine must never become a permanent user-selectable alternative. Current status: 014R offline gates closed (P-02 live model config corrected, P-04 Bifrost live reruns recorded) with P-01 closed (committed checkpoint, scratch files removed) and P-03 open; 015A delivered (`apps/sidecar/src/agent/engine.ts` internal execution contract, `AgentRunManager` lifecycle-only, structural tool capability gate); 015B offline adapter delivered (`harness/freehand/engine-adapter.ts` plus fake-worker tests) with live text-only acceptance blocked by P-03 and no production wiring; 015C delivered (obsolete Chat route, helper, stale naming, contract entry and Chat test calls removed or migrated; `/v1/agent/run` unchanged; SDK engine remains the single wired engine); 016A delivered (SandboxManager wired into run composition, isolated writable working copy with diff inspection and approved apply, digest-pinned Debian toolchain image, cleanup and leak reaping verified); 016B delivered (fail-closed host tool bridge for Bash through SandboxManager behind a default-deny approval seam, Hound web tools through the single tool-dispatch boundary, loopback relay route, Python tool_bridge.py with no subprocess fallback, timeout clamp, bounded output artifacts and negative tests); 016C delivered (LifecycleStore v2 HMAC approval engine with version binding, one-shot consumption, expiry, abort cancellation and exact-action scoped rules, run-composition authorization seam, `approval-requested` run SSE event, GPUI approval dialog with approval UI tests, readiness `permissionEnginePresent: true` with `realToolsEnabled: false` because `workspace-runtime` is deferred; architecture gates prove real tools need sandbox and a wired permission engine); 017 offline delivered (validated compaction off by default carried in the trusted startup record, strict `openagent_*` ACP updates translated to `context-edited`/`compaction-start`/`compaction-finish`/`meter` run SSE events with contracts updated, unknown-vs-zero meter snapshots mapped to `Usage` with cost preserved across turns, Python `context_bridge.py` worker hooks, desktop cost and token meter rows; harness-only, live transcript edit/compaction blocked by P-03); 018 offline delivered (LifecycleStore v3 migration with session metadata/FTS5 search/fork/trash/restore/Freehand session id binding, conversation rewind with recovery checkpoint, host workspace snapshot pairs with conflict-confirmed rewind and pre-rewind recovery, runtime snapshot capture and reliability tests for worker crash/timeout/no-replay; harness-only, live session/load reload blocked by P-03); 019 offline partial delivered (5.16 settings configure extension with strict model/connection pin rejection, 5.17 steer/queue_edit/queue_withdraw ACP extensions, 5.20 inline image validation/limits; mid-run model re-pin, queue delivery/cancel cleanup, skill prompt injection and MCP remain open, live switch/steer blocked by P-03); 019 next. Detail: [audit/05-implementation-plan.md](audit/05-implementation-plan.md).
>
> **Amendment 2026-12-17, agent-only product decision.** OpenAgent is an agent-only application. There is no Chat mode, Agent mode selector, harness dropdown, Freehand mode, separate Freehand feature or user-facing activation flag. One unified prompt runs one authoritative agent execution path. Microsoft Freehand is the target internal harness for the whole application, Bifrost is the internal LLM gateway, and OpenAgent owns lifecycle, permissions, sandbox, durable state and the native desktop. Feature numbers below are engineering milestones, not user-facing features. The TypeScript SDK loop is a temporary migration and regression seam only and is deleted after Freehand passes the rollout gates. The obsolete `/v1/chat/stream` pipeline was removed in 015C. Current status and slice detail live in [the feature-parity matrix](feature-parity.md) and [the revised plan](audit/05-implementation-plan.md).

- **Target Branch:** `feature/freehand-integration`
- **Pinned Upstream:** `third_party/freehand` (Microsoft FreeHand `0.1.5`, MIT, commit `67a968330f376e5b3791e2778caf27cd908c5781`)
- **Governing Docs:** [Constitution v1.6.0](../../.specify/memory/constitution.md), [ADR 001](../adr/001-freehand-integration.md), [Feature Parity Matrix](feature-parity.md), [Frontend Architecture](../frontend-architecture.md), [Architecture Coverage Matrix](../architecture-coverage.md)

---

## Approved Design Decisions (Confirmed 2026-12-14)

1. **WSL2 ↔ Windows Bridge Transport (Phases 5.2–5.4):** Keep Sidecar's Inference Bridge and Tool Bridge strictly bound to `127.0.0.1:0` on Windows, and provide a small stdio/pipe-backed local loopback relay in `integrations/freehand/` so NAT-mode WSL2 Freehand workers connect to local `127.0.0.1:<relay_port>` without binding `0.0.0.0` or requiring `networkingMode=mirrored`.
2. **Production Windows Distribution Strategy (Phase 10):** Evaluate and support managed WSL2 runtime (`freehand-venv`) and/or a dedicated isolated worker container (kept separate from the Bash sandbox container over stdio `docker run -i`), never co-locating the Freehand worker and the model's Bash sandbox.
3. **Single Authoritative Harness Rollout Gate (Phase 5.5 → 5.9):** Separate application lifecycle from agent orchestration behind one internal execution contract. Freehand becomes the sole production harness once the worker, ACP, inference bridge, tool bridge, sandbox, permission, persistence and security gates pass. Until then the existing SDK loop is the only wired engine, injected at composition time. It is not user-selectable and is removed once Freehand is wired and no consumers remain. No second permanent production loop and no mode selector.
4. **Digest-Pinned Sandbox Toolchain Image (Phase 5.8):** Build a minimal, digest-pinned Debian-slim/Ubuntu sandbox toolchain image (`openagent-sandbox-toolchain@sha256:...`) with `bash`, `git`, `python3`, `ripgrep`, `jq`, `sed`, `awk`, `coreutils`, `node`/`bun` and UID/GID `1000:1000`, keeping `PINNED_ALPINE_IMAGE` intact for existing security tests.
5. **Slice-by-Slice Spec Kit Execution Cadence:** Deliver through independent Spec Kit features (`013` onwards), running full quality gates and updating [feature-parity.md](feature-parity.md) and [architecture-coverage.md](../architecture-coverage.md) at each slice boundary.

---

## Spec Kit Feature Decomposition (`013` Onwards)

| Feature ID | Roadmap Scope | Primary Focus |
|---|---|---|
| `013-foundation-gates-and-freehand-baseline` | Phases 1–4 open gates + Phase 5.0 + Phase 5.1 | Green baseline across all packages, architecture CLI gate fix, scoped Bifrost inference & readiness verification, pinned Freehand env/lock/patch policy |
| `014-freehand-worker-acp-and-inference-bridge` | Phases 5.2, 5.3, 5.4 | Freehand worker supervisor (`process.ts`), ACP JSON-RPC client (`acp-client.ts`), private Bifrost Inference Bridge + NAT WSL2 loopback relay |
| `015-freehand-harness-engine-and-prompt` | Phases 5.5, 5.6 | 015A internal execution contract behind `AgentRunManager` (delivered); 015B `FreehandHarnessEngine` adapter behind the same contract with restricted integration tests (delivered offline, live blocked by P-03); 015C removal of obsolete Chat-specific application paths only (delivered). Production cutover stays closed until the rollout gates pass; canonical SSE event mapping and minimal `prompt.md` adaptation belong to 015B |
| `016-sandbox-toolchain-bash-and-approvals` | Phases 5.7, 5.8, 5.9 | 016A delivered (run-composition sandbox wiring, writable working copy + diff/approved apply, pinned Debian toolchain image); 016B delivered (fail-closed `tool_bash` host bridge, web tools on the shared dispatch boundary, relay route, timeout clamp, bounded artifacts, negative tests); 016C delivered (`LifecycleStore` v2 HMAC Permission & Approval Engine, exact-action scoped rules, one-shot consumption, run authorization seam, `approval-requested` SSE event, GPUI approval dialog, real-tool sandbox/permission gates; `realToolsEnabled` stays false pending `workspace-runtime` and cutover) |
| `017-freehand-context-compaction-and-usage` | Phases 5.10, 5.11, 5.12 | Three-state `transcript.json` sync & validation, optional compaction & overflow recovery, unknown-vs-zero usage/context meters |
| `018-freehand-sessions-rewind-and-reliability` | Phases 5.13, 5.14, 5.15 | SQLite v2 durable session mapping, fork/search/trash, conflict-safe snapshots/undo/rewind, aligned budgets & crash recovery |
| `019-freehand-switching-steering-skills-mcp` | Phases 5.16, 5.17, 5.18, 5.19, 5.20 | Model/connection switching, steering & queued messages, `SKILL.md` trust-gated discovery, MCP integration, multimodal `@` attachments |
| `020-workbench-backend-services` | Phase 6 (6.1–6.7) | Workspace manager, Files/Diff/Git services (`gitflow.py`), multi-tab PTY terminal, isolated Web Preview, redacted export & activity |
| `021-desktop-agent-and-workbench-ui` | Phase 7 (7.1–7.22) | React + Astryx `@astryxdesign/core/*` Agent UX, approval dialog, Workspace/Files/Diff/Git/Preview panels, Terminal drawer, Settings, WCAG 2.2 AA & WebView2 verification |
| `022-performance-hardening-and-packaging` | Phases 8, 9, 10 + Phase 4 parallel gateway packaging | Benchmarks, adversarial security verification, Windows production packaging (sidecar + Bifrost + Freehand runtime) & first-run doctor |

---

## Goal Description

Integrate Microsoft Freehand (`0.1.5`, MIT) into OpenAgent as the authoritative **Agent-mode harness** by reusing Microsoft's Python runtime via **Agent Client Protocol v1 (`freehand acp`)** and small, auditable integration adapters—**without rewriting Freehand in TypeScript** and **without running nested agent loops**.

- **One interaction path.** The user enters a prompt. OpenAgent handles it through the agent harness, whether it is a simple question or a multi-step task. There is no mode selection.
- **Freehand owns the agent loop** and the related runtime behavior: editable transcript context, compaction, overflow recovery, retries, steering and session semantics. OpenAgent retains exclusive authority over:
  - Run lifecycle, limits, cancellation, and SQLite persistence (`AgentRunManager`, `LifecycleStore`)
  - Credential storage and LLM gateway routing (`SidecarSecretVault`, `ProviderConnectionService`, Bifrost `x-bf-vk`)
  - Isolated command execution and workspace diff approval (`SandboxManager`, `DockerSandboxBackend`)
  - Desktop presentation (`apps/desktop` with React 19 + `@astryxdesign/core/*` + Tauri v2 WebView2)

### Baseline & Phase Numbering Alignment

Inspection of `feature/freehand-integration` confirms OpenAgent's **Phases 1–4** core foundations are implemented (with specific open gates/parallel work tracked below), and **Phase 5.1** dependency pinning has started at commit `6b918c1` *(note: [integrations/freehand/README.md](../../integrations/freehand/README.md) informally labeled that Freehand setup step "OpenAgent Phase 1: dependency and locked environment"; in the project-wide roadmap below it corresponds to **Phase 5.1**)*.

| Asset | Verified State | Location |
|---|---|---|
| Phases 1–4 Foundations | AI SDK (`001`–`002`, `012`), Desktop/Sidecar/Astryx (`003`–`005`, `008`–`009`, `011`), SQLite/Sandbox/Arch (`006`–`007`, `010`), Bifrost scoped `x-bf-vk` (`785385c`–`9241a0b`) | `packages/ai/`, `apps/sidecar/`, `apps/desktop/`, `specs/` |
| Git submodule | Pinned to `67a968330f376e5b3791e2778caf27cd908c5781` | `third_party/freehand` |
| Pinned runtime docs | WSL2 Ubuntu `~/freehand-venv` (CPython 3.12.16, `uv` 0.13.15, `uv.lock` intact); `freehand acp` `initialize` verified; `test_acp.py` 18/18 passing | [README.md](../../integrations/freehand/README.md), [VERSION](../../integrations/freehand/VERSION) |
| ADR & Parity Matrix | ADR 001 accepted; 33 capabilities tracked | [001-freehand-integration.md](../adr/001-freehand-integration.md), [feature-parity.md](feature-parity.md) |
| Governance baseline | `readiness.sandboxIntegrated: false`, `permissionEnginePresent: false`, `realToolsEnabled: false` | [layers.json](../architecture/layers.json), [ownership.json](../architecture/ownership.json) |

---

## Global Constraints & Invariants

1. **Single Agent Loop:** `AgentRunManager` owns run lifecycle/SSE/limits; Freehand owns the model/tool loop. Never nest an `@openagent/ai` tool loop inside Freehand or vice versa.
2. **Fail-Closed Sandbox:** Freehand's native `subprocess.Popen` in `runtime/agent.py:1502-1583` (`tool_bash`) MUST NEVER execute directly in OpenAgent production mode. Every Bash call routes through OpenAgent validation -> `LifecycleStore` approval policy -> `SandboxManager.executeInRun()`. `pre_bash_hook` alone is not a sandbox.
3. **Credential Isolation:** Freehand MUST NEVER receive upstream API keys, Bifrost virtual keys (`x-bf-vk`), or Bifrost management credentials. Freehand sends only an ephemeral per-worker token to the sidecar's private inference bridge; the bridge injects `x-bf-vk` in memory when forwarding to Bifrost.
4. **Three Independent State Boundaries:**
   - **Active model context** (`transcript.json`): Owned by Freehand; model-editable via validated sync only.
   - **User-visible conversation history** (`LifecycleStore` SQLite): Owned by OpenAgent; NEVER deleted or rewritten by model transcript edits.
   - **Host security/permission/sandbox policy**: Owned by OpenAgent host; NEVER readable or editable by the model or `FREEHAND_HOME` exposure.
5. **Architectural Boundaries (Constitution I–VIII, `scripts/lint.ts`):**
   - `packages/ai`: zero React/DOM/Tauri.
   - `apps/sidecar`: strict ESM TypeScript (`strict: true`, zero `any`, zero `var`, zero `require()`, zero silent `catch {}`), bound strictly to `127.0.0.1:0`.
   - `apps/desktop`: zero `@openagent/ai` imports, zero raw secret storage, exclusive `@astryxdesign/core/*` UI primitives (no raw `<button>`, `<input>`, `<textarea>`, `<select>`, `<dialog>`), Tailwind restricted to layout glue, verified in actual Tauri v2 WebView2 runtime.
   - `apps/desktop/src-tauri`: least-privilege Rust IPC (`Result<T, TypedError>`, zero `.unwrap()`/`.expect()`/`panic!`).
6. **Governance Gates:** Every vertical slice must update `docs/freehand/feature-parity.md`, `docs/architecture-coverage.md` (`FE01`–`FE17`, `AI01`–`AI16`; note `ARCH01`–`ARCH12` shorthand maps into the canonical 33-row `FE01`–`FE17` + `AI01`–`AI16` schema under `FE01` and `layers.json`/`ownership.json`/`contracts.json`), and `docs/architecture/{layers,ownership,contracts}.json` when boundaries/routes/events change.

---

## Architecture Overview

```mermaid
flowchart TD
    UI["OpenAgent Desktop (Rust + GPUI Kit)"] -->|"Authenticated HTTP / SSE (127.0.0.1:0)"| Sidecar["OpenAgent Sidecar (Bun / TypeScript)"]
    Sidecar -->|"Unified agent run (/v1/agent/run)"| Engine["Run lifecycle + internal execution contract"]
    Engine -->|"ACP JSON-RPC (stdin/stdout) + Extension Seams"| Worker["Freehand Worker (Python 3.12 / WSL2 or Linux Runtime)"]
    Worker -->|"Bearer ephemeral token (openai-chat)"| InfBridge["Private Inference Bridge (Sidecar 127.0.0.1)"]
    InfBridge -->|"Vault lookup -> x-bf-vk + pinned model"| Bifrost["Bifrost Gateway"]
    Worker -->|"Bridged tool_bash request (fail-closed)"| ToolBridge["Tool & Permission Bridge (Sidecar)"]
    ToolBridge -->|"Approval + HMAC fingerprint"| SQLite["LifecycleStore (SQLite)"]
    ToolBridge -->|"Execute in isolated copy"| SandboxMgr["SandboxManager / DockerSandboxBackend"]
    SandboxMgr -->|"RW working copy + --network none + RO rootfs"| Container["Docker Sandbox Container"]
    Container -->|"Validated diff -> user approval"| Workspace["Authorized Host Workspace"]
```

### Inference & Bash Bridge Flow

```mermaid
sequenceDiagram
    participant UI as "Desktop UI"
    participant RM as "AgentRunManager"
    participant FH as "Freehand Worker (ACP)"
    participant IB as "Inference Bridge"
    participant BF as "Bifrost Gateway"
    participant TB as "Tool Bridge + LifecycleStore"
    participant SB as "Docker Sandbox"

    UI->>RM: "POST /v1/agent/run (connectionId, model, sessionId)"
    RM->>TB: "Provision isolated writable copy + sandbox container"
    RM->>IB: "Mint ephemeral worker token scoped to connectionId + model"
    RM->>FH: "session/new or session/load + session/prompt"
    FH->>IB: "POST /chat/completions (Authorization: Bearer <ephemeral>)"
    IB->>IB: "Verify token, reject model/endpoint overrides, resolve x-bf-vk from vault"
    IB->>BF: "POST /chat/completions (x-bf-vk: <scoped-vk>, model: providerId/model)"
    BF-->>IB: "SSE chunks (text, reasoning, tool_calls, usage)"
    IB-->>FH: "OpenAI Chat Completions SSE"
    FH-->>RM: "session/update (agent_message_chunk, agent_thought_chunk, tool_call)"
    RM-->>UI: "Canonical SSE (text-delta, reasoning-delta, tool-call)"
    FH->>TB: "Bridged tool_bash(command, description, timeout_s)"
    TB->>TB: "Validate schema, clamp timeout, check host policy & approval"
    alt "Approval required"
        TB-->>UI: "SSE approval-requested"
        UI->>TB: "POST /v1/approvals/:id/decisions"
    end
    TB->>SB: "Sync transcript -> SandboxManager.executeInRun() -> sync edited transcript"
    SB-->>TB: "stdout/stderr, exitCode, durationMs"
    TB-->>FH: "Bounded tool output (large output saved as controlled artifact)"
    FH-->>RM: "session/update (tool_call_update) + prompt result"
    RM-->>UI: "run-finish (single terminal event)"
```

---

## Review Focus (Top Edge Cases & Failure Modes)

1. **WSL2 CRLF / Git PATH / OneDrive I/O artifacts (`integrations/freehand/README.md` blockers):** Commands spawned inside WSL2 against `/mnt/c/...` inherit Windows `git.exe` ahead of `/usr/bin/git` unless `PATH=/usr/bin:/bin:...` is explicitly enforced in the worker/sandbox env, and CRLF line endings break shell scripts; tests must pin LF and Linux `git`.
2. **NAT WSL2 Loopback Isolation:** Freehand inside WSL2 failing to reach Windows `127.0.0.1` inference/tool bridge ports; pin with a cross-boundary loopback relay integration test using a mock HTTP upstream.
3. **Nested Loop / Duplicate Execution & Terminal Event Races:** Cancelling a run mid-tool-call or mid-model-stream must abort both the ACP worker (`session/cancel`), the Bifrost HTTP request, and the Docker `exec` process (`SandboxManager`), emitting **exactly one** terminal `run-finish` event and never leaving zombie `freehand` or container processes.
4. **Transcript Edit Tampering & Tool-Pair Corruption:** Model editing `transcript.json` via Bash to inject fake system/policy state, delete current-turn tool results, or emit malformed JSON/orphaned tool calls; pin with negative fixtures verifying host policy immutability, `repair_tool_pairs()`, and rollback to last accepted transcript.
5. **Approval Replay & Workspace Escape:** Approving a Bash command once and replaying with mutated arguments/run/session, or using symlinks/junctions inside the writable working copy to escape `/workspace` or apply unapproved diffs back to the host workspace; pin with HMAC binding tests and `DockerSandboxBackend` symlink/diff-apply adversarial tests.

---

## Proposed File & Module Structure (Core VIII Ownership)

| Module / Path | Responsibility | Public Entry | Explicit Non-Responsibilities | Layer |
|---|---|---|---|---|
| `third_party/freehand/` | Pinned upstream Microsoft Freehand `0.1.5` source (`67a96833...`) | `freehand acp` CLI | No OpenAgent credentials, no Electron/UI, no direct host Bash | Upstream Dep |
| `integrations/freehand/` | Python adapter package, env-gated patch series (`patch-series.json`), runtime config, locked requirements | `integrations/freehand/adapter/` | No TypeScript business logic, no direct secrets | Integration Adapter |
| `apps/sidecar/src/harness/` | Engine-agnostic `HarnessEngine` contract, Zod/runtime schemas, lifecycle adapter | `harness/index.ts` | Does not own HTTP routes or SQLite schema | Sidecar |
| `apps/sidecar/src/harness/freehand/` | `process.ts`, `acp-client.ts`, `adapter.ts`, `event-mapper.ts`, `inference-bridge.ts`, `tool-bridge.ts`, `session-mapping.ts` | `harness/freehand/index.ts` | Never talks to React/Tauri; never holds raw upstream keys | Sidecar |
| `apps/sidecar/src/workspace/` | Isolated writable working copy manager, diff inspector, approved patch applicator, file/git/preview services | `workspace/index.ts` | Never mounts real workspace RW into Docker | Sidecar |
| `apps/sidecar/src/permissions/` | Host permission policy, approval gate connected to `LifecycleStore`, persistent scoped rules | `permissions/index.ts` | Never parses UI state; never relies on prompt text for security | Sidecar |
| `apps/sidecar/src/terminal/` | User-controlled PTY manager (distinct from agent Bash tool) | `terminal/index.ts` | Never mixes user PTY with agent execution | Sidecar |
| `apps/desktop/native/src/features/chat/` | Unified conversation surface: transcript, steering queue, context/usage projections, approvals presentation | `features/chat/mod.rs` | No direct shell access; transport goes through `src/transport` | Presentation |
| `apps/desktop/native/src/features/workspace/` | Workspace switcher, Files tree/preview, Changes/diff review, Git panel, Terminal drawer, Web preview | `features/workspace/mod.rs` | No direct `fs`/shell; transport through `src/transport` only | Presentation |
| `apps/desktop/native/src/features/approvals/` (planned inside workspace/chat) | Approval request dialog and audit history UI | planned module surface | Cannot bypass sidecar HMAC fingerprint or expiry | Presentation |
| `apps/desktop/native/src/features/usage/` (planned) | Usage and cost dashboard (unknown != zero) | planned module surface | Never fabricates missing token or cost data | Presentation |

---

## Complete Phased Implementation Roadmap (Phases 1–10)

### Master Roadmap Overview (Phases 1–10)

| Phase | Scope | Current Status | Remaining / Integration Deliverables |
|---|---|---|---|
| **Phase 1** | Core `@openagent/ai` SDK, protocols, tools, caching (`001`, `002`, `012`) | **Implemented** (59/59 offline tests) | Reusable SDK capabilities remain for the temporary migration engine and host helpers; audit consumers after 015C removed the Chat pipeline and after Freehand becomes the sole harness; prohibit adding an agent loop inside `@openagent/ai` |
| **Phase 2** | Tauri v2 shell, Bun sidecar, provider auth & Astryx Workbench UI (`003`–`005`, `008`–`009`, `011`) | **Implemented with open runtime/test items** | Resolve pre-existing desktop test assertion failures & `008` WebView2 baseline/Visual Deviation sign-off |
| **Phase 3** | SQLite persistence (`006`), Hardened Sandbox (`007`), Architecture boundaries (`010`) | **Implemented with deferred Phase 5 seams** | Fix `scripts/architecture/` CLI/typecheck gate; flip `layers.json` readiness & resolve `ownership.json` deferred entries (`harness-orchestration`, `permission-decisions`, `workspace-runtime`); keep Linux sandbox check open until Linux target |
| **Phase 4** | Bifrost LLM gateway, scoped `x-bf-vk` keys, `ProviderConnectionService`, `connectionId` resolver | **Core implemented; gateway packaging parallel** | Automatic Bifrost gateway installation/supervision/distribution + live gateway & fresh Tauri vault acceptance (`docs/provider-connections.md`) |
| **Phase 5.0–5.3** | Baseline lock, Freehand submodule/Python adapter, worker supervision, ACP client | **5.1 partial (`6b918c1`)** | Complete 5.0 baseline snapshot, `integrations/freehand` adapter/locks, `process.ts`, `acp-client.ts` |
| **Phase 5.4** | Private Inference Bridge -> Bifrost `x-bf-vk` | **Planned** | Ephemeral token bridge, `openai-chat` pinning, SSE/usage/cancel, NAT WSL2 relay |
| **Phase 5.5–5.6** | Internal execution contract, Freehand engine adapter, minimal prompt | **Planned** | Refactor `AgentRunManager` into lifecycle plus injected engine, wire Freehand as the sole production harness after gates, remove the SDK loop after cutover, adapt `prompt.md` |
| **Phase 5.7–5.9** | Single Bash bridge, writable working-copy sandbox, Permission & Approval Engine | **Completed (016A, 016B and 016C delivered)** | 016A wired sandbox run composition, writable working copy, diff/approved apply and digest-pinned toolchain image; 016B delivered the fail-closed `tool_bash` host bridge, Hound web tools on the shared dispatch boundary, timeout clamp, bounded artifacts and negative tests; 016C delivered the `LifecycleStore`-bound HMAC permission engine (version binding, one-shot consumption, expiry, abort cancellation, exact-action scoped rules), the run authorization seam, `approval-requested` run SSE event and the GPUI approval dialog, with `permissionEnginePresent: true` and `realToolsEnabled: false` pending `workspace-runtime` and controlled cutover |
| **Phase 5.10–5.12** | Model-managed `transcript.json`, optional compaction, usage & context meters | **Offline delivered (017)** | 017 forwards edits/compaction/meters over ACP with compaction off by default; live transcript edit/compaction and sandbox transcript exposure stay open (P-03) |
| **Phase 5.13–5.15** | SQLite v2 session mapping, checkpoints/undo/rewind, reliability & budgets | **Offline delivered (018)** | LifecycleStore v3 session metadata/search/fork/trash + Freehand session binding, conflict-safe conversation/code rewind with recovery snapshots, crash/timeout/no-replay reliability tests; live session/load reload blocked by P-03 |
| **Phase 5.16–5.20** | Model switching, steering/queue, `SKILL.md`, MCP, multimodal `@` inputs | **Planned** | ACP extension methods, trust-gated skills/MCP, magic-byte image/attachment handling |
| **Phase 6 (6.1–6.7)** | Complete workbench backend (Workspace, Files, Diff, Git, PTY, Preview, Export) | **Offline partial (020)** | `workspace/files.ts` + `workspace/git.ts` + `workspace/routes.ts`: confined file tree/read/search and approved Git status/diff/log/stage/unstage/commit/push with no force push; remaining workbench services open |
| **Phase 7 (7.1–7.22)** | Native GPUI Kit desktop integration | **Planned** | Unified conversation controls, Workspace/Approvals/Usage panels, Terminal drawer, Web Preview, accessibility, real Windows window verification |
| **Phase 8** | Performance optimization & benchmarking | **Planned** | Worker reuse, <5ms bridge TTFB, 1000-delta SSE burst, virtualized tree/diff/logs |
| **Phase 9** | Security hardening & adversarial verification | **Planned** | Prompt injection, transcript tampering, approval replay, symlink escape, iframe origin tests |
| **Phase 10** | Windows Desktop packaging & distribution | **Planned** | Bundled sidecar + Bifrost + managed WSL2/worker-container runtime + first-run doctor |

---

### Phases 1–4 — Foundation Verification, Open Gates & Parallel Completion

#### Phase 1 — Core AI SDK & Text Protocols (`packages/ai`)
- **Verified Implemented:** `001-core-ai-sdk`, `002-text-protocols-tools-caching`, and `012-packages-constitution-refactor` (`Effect` internals isolated from Promise root, `AI.make()`, `ChatCompletions`, `bifrost` provider using `x-bf-vk`, `Secret` redaction, `AIError`, `ai.loop`/`ai.stream`/`ai.collect`).
- **Phase 1 Actions Required:**
  - **1.1 Preserve one execution path:** Keep the unified agent lifecycle on `/v1/agent/run`. Do not maintain or restore a separate Chat pipeline. Remove the obsolete `/v1/chat/stream` route, its direct response stream helper and its tests after migrating them.
  - **1.2 Enforce zero-nested-loop boundary:** Do NOT build a Freehand-style agent harness inside `packages/ai`; keep `packages/ai` strictly UI-agnostic with green `bun run --cwd packages/ai build:types` and `bun test packages/ai/test`.

#### Phase 2 — Desktop Shell, Bun Sidecar, Provider Auth & Astryx Workbench UI (`apps/sidecar`, `apps/desktop`, `src-tauri`)
- **Verified Implemented:** `003-desktop-sidecar-shell`, `004-provider-lifecycle-auth`, `005-chat-auth-hardening`, `005-swiss-workbench-ui`, `008-desktop-brand-foundation`, `009-frontend-design-foundation`, `011-apps-skill-conformance`.
- **Phase 2 Open Gates to Close:**
  - **2.1 Pre-existing Desktop test failures:** Audit and resolve the pre-existing `apps/desktop/test` assertion failures recorded in [architecture-coverage.md](../architecture-coverage.md) (`010` / `011` notes) so `bun test apps/desktop/test` is 100% green as a reliable regression gate for Phase 7.
  - **2.2 Native Desktop Runtime & Visual Baseline (`008`):** Unblock/record the Tauri v2 WebView2 native performance baseline (previously blocked by Windows error `0xc5585011`) and formally sign off the [008 Visual Deviation Register](../../specs/008-desktop-brand-foundation/visual-review.md) before modifying Workbench chrome in Phase 7.
  - **2.3 Rust Shell Gates:** Confirm `cargo fmt --check`, `cargo clippy -- -D warnings`, and `cargo test` (`14/14`) remain green and least-privilege IPC commands (`get_sidecar_connection`, `get_sidecar_status`, `restart_sidecar`, `open_external_url`) remain authoritative.

#### Phase 3 — Durable Persistence, Hardened Sandbox & Architecture Boundaries (`006`, `007`, `010`)
- **Verified Implemented:** `LifecycleStore` (`lifecycle.sqlite`), `handleLifecycleRoutes`, `SandboxManager`, `DockerSandboxBackend` (verified Windows + Kiri at `2121e02`), `SnapshotSource`, and `docs/architecture/{layers,ownership,contracts}.json`.
- **Phase 3 Open Gates to Close:**
  - **3.1 Architecture CLI & `tsconfig.scripts.json`:** Fix the placeholder/exit-path issue in `scripts/architecture/check.ts` noted in [006 verification-report.md](../../specs/006-durable-state-persistence/verification-report.md) so automated layer/ownership/contract checks run cleanly alongside `bun run typecheck` and `bun run lint`.
  - **3.2 Governance Gate Progression (`layers.json` & `ownership.json`):** Keep `layers.json` `readiness.realToolsEnabled: false` until Phase 5.7–5.9 satisfies all three `requiredBeforeRealTools` prerequisites (`sandbox-sole-authority-wired`, `permission-decision-seam`, `workspace-runtime`) and promotes `harness-orchestration`, `permission-decisions`, and `workspace-runtime` in `ownership.json` from `deferred` to `implemented`.
  - **3.3 Linux Sandbox Qualification:** Keep native Linux `/proc/self/fd` descriptor-pinned staging & container verification explicitly tracked as an open requirement prior to any native Linux host release (WSL2 + Docker Desktop on Windows is the active target).

#### Phase 4 — Bifrost LLM Gateway & Connection-Scoped Inference
- **Verified Implemented:** `apps/sidecar/src/gateway/bifrost/*` (management client, provider catalog, custom providers, key management, model discovery, scoped virtual keys `x-bf-vk`), `SqliteConnectionStore`, `ProviderConnectionService` (`connect`, `rotate`, `refreshModels`, `resolveCredential`, `disconnect`, `recoverConnection`), `model-resolver.ts` (`connectionId` enforcement, rejecting `baseURL`/`provider` overrides), and `verify-sidecar.ts` (`9241a0b`).
- **Phase 4 Remaining & Parallel Work (Prerequisite for Phase 5.4 Live Inference):**
  - **4.1 Automatic Bifrost Gateway Installation, Supervision & Distribution (parallel track):** Implement managed Bifrost binary/container provisioning, startup/health supervision, and management credential bootstrap so users do not manually launch Bifrost outside OpenAgent (can proceed in parallel with Phase 5.0–5.3).
  - **4.2 Live Gateway & Native Vault Acceptance:** Run `bifrost-management.live.test.ts` and `bifrost-management-workflow.live.test.ts` against a real Bifrost instance, and complete the native Tauri acceptance check in [provider-connections.md](../provider-connections.md) (fresh Tauri launch -> connect provider -> Chat inference after reopen -> rotate -> disconnect revocation).
  - **4.3 Scoped Inference Pre-Flight:** Confirm `connectionId` + `resolveCredential(id, model)` never falls back to a global `BIFROST_VIRTUAL_KEY`, establishing the exact credential-resolution seam that Phase 5.4's `InferenceBridge` consumes.

---

### Phase 5.0 — Baseline Preservation & Foundation Verification (Steps 5.0.1–5.0.7)

- **5.0.1 Dedicated integration branch:** Confirm `feature/freehand-integration` is clean and synchronized; stash/commit any unrelated dirty state cleanly.
- **5.0.2 Save current test baseline:** Run and record exact counts/hashes in `docs/freehand/baseline-5.0.md` for `typecheck`, `build:types`, `lint`, per-package `bun test`, desktop build + Astryx doctor, and `cargo fmt/clippy/test`.
- **5.0.3 Verify Bifrost scoped inference:** Run `bifrost-resolver.test.ts`, `bifrost-virtual-keys.test.ts`, `bifrost-model-discovery.test.ts`, and `provider-connections.test.ts`.
- **5.0.4 Update obsolete Sidecar verification harness:** Audit `scripts/` and `.agents/skills/verify-openagent/SKILL.md` so all offline/live sidecar smoke checks use `connectionId` + Bifrost (`9241a0b`).
- **5.0.5 Verify gateway readiness:** Confirm gateway health/readiness check path and error normalization (`GATEWAY_NOT_CONFIGURED` / `GATEWAY_UNAVAILABLE`).
- **5.0.6 Record architecture decisions:** Cross-check ADR 001 against Constitution v1.6.0 (`Core VIII`) and `docs/architecture/{layers,ownership,contracts}.json`.
- **5.0.7 Preserve Chat & Agent regression suites:** Tag `sidecar.test.ts`, `agent.test.ts`, `chat-session.test.tsx`, `chat-streaming.test.tsx`, and `agent-run.test.tsx` as non-negotiable regression gates.

---

### Phase 5.1 — Upstream Freehand Dependency & Patch Policy (Steps 5.1.1–5.1.10)

- **5.1.1–5.1.4 Submodule & Licensing:** Verify `third_party/freehand` at `67a968330f376e5b3791e2778caf27cd908c5781`, `LICENSE` (MIT), and `THIRD_PARTY_NOTICES.md` remain intact and unmodified on disk.
- **5.1.5–5.1.8 Python Runtime, Lock & WSL2 Offline Suite:**
  - Create `integrations/freehand/requirements.lock.txt` (`uv export --frozen --no-emit-project` from `third_party/freehand/uv.lock`).
  - Create `integrations/freehand/scripts/verify-freehand-env.sh` enforcing `PATH=/usr/bin:/bin:...`, LF line endings, CPython `>=3.10`, and `freehand --version == freehand 0.1.5`.
  - Run deterministic offline subset (`pytest tests/test_acp.py ...`) cleanly in WSL2.
- **5.1.9–5.1.10 Version & Patch Series Policy:**
  - Prefer an **entrypoint adapter wrapper** (`integrations/freehand/worker.py`) that imports `freehand.acp` and installs documented hooks/subclasses at startup (`OPENAGENT_BRIDGE_MODE=1`) so `third_party/freehand` remains clean, falling back to `integrations/freehand/patches/` + `patch-series.json` only where internal functions cannot be wrapped cleanly.

---

### Phase 5.2 — Freehand Worker Process Supervision (`apps/sidecar/src/harness/freehand/process.ts`) (Steps 5.2.1–5.2.13)

- **5.2.1–5.2.5:** Typed `FreehandWorkerConfig`, trusted executable resolution (no implicit PATH lookup), `shell: false`, isolated `FREEHAND_HOME` under sidecar data dir (ACL-restricted, never `~/.freehand` or model-visible workspace), strict filtered env allowlist (strip all upstream API keys / `BIFROST_*` / `DOCKER_*`).
- **5.2.6–5.2.13:** Separate `stdout` ACP protocol from `stderr` redacted diagnostic ring-buffer; ACP `initialize` health/version handshake (`protocolVersion === 1`, `freehand 0.1.5`); startup timeout; graceful shutdown; forced process-tree termination (Windows `wsl.exe` + WSL PID cleanup); crash detection & pending-RPC rejection; single-owner worker lock; sidecar restart orphan cleanup.

---

### Phase 5.3 — ACP Communication Layer (`apps/sidecar/src/harness/freehand/acp-client.ts`) (Steps 5.3.1–5.3.15)

- **5.3.1–5.3.15:** TypeScript contracts + runtime JSON-RPC 2.0 validation; newline-delimited parser (`MAX_FRAME_BYTES = 16 MiB`); monotonic request ID correlation & pending map; `initialize`, `session/new`, `session/load`, `session/prompt`, `session/cancel`, `session/update`; bounded line buffer & backpressure awareness (`Stdio.STALL_S = 5`); malformed-frame recovery & disconnect cleanup.

---

### Phase 5.4 — Private Inference Bridge to Bifrost (`apps/sidecar/src/harness/freehand/inference-bridge.ts`) (Steps 5.4.1–5.4.20)

- **5.4.1–5.4.8:** Reuse `connectionId` & `resolveCredential(connectionId, model)` lazily; host dedicated loopback `Bun.serve` on `127.0.0.1:0` (+ NAT WSL2 stdio/pipe local relay); mint per-worker ephemeral bearer token; validate via `timingSafeEqual`; strip `Authorization` and inject `x-bf-vk`; configure Freehand explicitly with `provider: "openai-chat"` (bypassing Freehand `gateway` heuristics) and overwrite `body.model = "${providerId}/${pinnedModel}"` server-side.
- **5.4.9–5.4.20:** Proxy OpenAI Chat Completions SSE preserving `tool_calls`, `reasoning_content`/`reasoning_details`, and `usage` (`cached_tokens`, `cache_write_tokens`, `reasoning_tokens`); normalize errors + `Retry-After` without secret leaks; propagate `AbortSignal`; enforce request/cost budgets; revoke token on disconnect; handle connection rotation; reject `baseURL`/model overrides and global key fallback; test OpenAI, Anthropic, Gemini, and custom fixtures.

---

### Phase 5.5 — Agent Runtime Engine Boundary & Integration (Steps 5.5.1–5.5.12)

**Status (2026-12-17).** Steps 5.5.1–5.5.3 are delivered by 015A: `AgentExecutionEngine` contract and SDK engine in `apps/sidecar/src/agent/engine.ts`, lifecycle retained in `AgentRunManager`, engine injected at composition in `server.ts`. 015B delivered the offline `FreehandHarnessEngine` adapter behind the same contract (`harness/freehand/engine-adapter.ts` with fake-worker tests); live text-only acceptance stays blocked by P-03. Steps 5.5.4–5.5.12 production wiring and controlled cutover stay pending until 016–022 gates pass; no Freehand production wiring exists yet.

- **5.5.1–5.5.3:** Extract `AgentExecutionEngine` interface from `AgentRunManager`; keep existing `@openagent/ai` loop as `LegacySdkEngine` for regression tests; retain run IDs, limits, timers, `LifecycleStore`, SSE, and `cancelRun`/`disposeAll` in `AgentRunManager`.
- **5.5.4–5.5.12:** Implement the Freehand engine adapter reusing `POST /v1/agent/run` and `/v1/agent/runs/:runId/cancel`; durable `sessionId` mapping to Freehand session IDs; canonical SSE event translation; normalized terminal statuses with **exactly one** `run-finish` per run; prohibit nested loops. After Phase 5.9 and the security gates pass, wire Freehand as the sole production harness, verify no consumer imports the SDK engine, and delete it. No mode selector or user-facing toggle is added.

---

### Phase 5.6 — Minimal System Prompt & Instructions (Steps 5.6.1–5.6.9)

- Preserve `third_party/freehand/src/freehand/prompt.md`; substitute `{transcript_path}` with sandbox-visible `/openagent-context/transcript.json`; document actual sandbox capabilities & clamped timeouts; preserve model-managed strategy; inject trusted workspace metadata; load `AGENTS.md`/`CLAUDE.md` only for trusted workspaces; lazy skill index; `progress_updates: false` by default.

---

### Phase 5.7 — Single Bash Tool Bridge (`tool_bash`) (Steps 5.7.1–5.7.18)

- Reuse upstream `bash` schema (`command`, `description`, `timeout_s?`); validate JSON/types; fail-closed Python `tool_bridge.py` (`OPENAGENT_TOOL_BRIDGE_URL`, zero fallback to `subprocess.Popen`); clamp `timeout_s` to host policy; stream incremental `tool-output` SSE; middle-truncate output and save oversized logs as controlled session artifacts; propagate `AbortSignal` and reap detached container processes on disposal. Expose the existing Hound `web_search`, `web_fetch` and `web_crawl` implementations through the same host-authorized tool boundary instead of adding a second agent loop or duplicating web behavior.

---

### Phase 5.8 — Isolated Writable Sandbox & Toolchain Image (Steps 5.8.1–5.8.20)

- Reuse `SandboxManager` + `DockerSandboxBackend`; add digest-pinned Debian-slim/Ubuntu `PINNED_TOOLCHAIN_IMAGE` (`bash`, `git`, `python3`, `ripgrep`, `jq`, `sed`, `awk`, `coreutils`, `node`, `bun`, UID/GID `1000:1000`) while keeping `PINNED_ALPINE_IMAGE`; clone verified `SnapshotSource` into host-owned writable working copy (`rw` mount strictly for working copy, never host project); preserve `--read-only` rootfs, `--cap-drop ALL`, `--security-opt no-new-privileges`, `seccomp: builtin`, `--user 1000:1000`, bounded `noexec` tmpfs, `--network none` default; diff inspection & approved patch apply; cleanup & leaked container reaping.

---

### Phase 5.9 — Permission & Approval Engine (Steps 5.9.1–5.9.14)

- Effect-based `PermissionPolicy` (not regex-only); wire `ApprovalGate` to `LifecycleStore` HMAC-SHA256 `approvalFingerprint`; exact action preview; `approve_once`, `deny`, `approve_scoped` (SQLite persistent rules with expiry); pending cancellation on abort; one-shot replay prevention; restart recovery & audit history.

---

### Phase 5.10 — Model-Managed Context Synchronization (Steps 5.10.1–5.10.14)

**Status (2026-12-17).** 017 offline delivered: `integrations/freehand/context_bridge.py` forwards bounded `openagent_context_edited` updates (`accepted`/`reverted`) over the active ACP conversation and `engine-adapter.ts` emits `context-edited`; malformed updates are dropped. Sandbox exposure of `/openagent-context/transcript.json`, prompt replacement and live editing through Freehand remain open (blocked by P-03 and the sandbox context slice).

- Reuse `Agent.save_transcript()`, `Agent.load_transcript_if_edited()`, `Agent.repair_tool_pairs()`; expose copy of `transcript.json` at `/openagent-context/transcript.json` (never exposing `FREEHAND_HOME`); validate JSON, current-turn tool results, and tool-call pairing; reject & restore last accepted transcript on corrupt edits; emit `context-edited`; never mutate `LifecycleStore.messages` or alter host policy; preserve `image_part`.

---

### Phase 5.11 — Optional Compaction & Overflow Recovery (Steps 5.11.1–5.11.13)

**Status (2026-12-17).** 017 offline delivered: `WorkerConfig.compaction` (off by default, validated integer budgets) travels in the trusted startup record as the upstream snake_case override; worker hooks emit `openagent_compaction_start`/`openagent_compaction_finish` (completed/failed, bounded error summary, no archive paths) and the adapter emits `compaction-start`/`compaction-finish`. Live threshold, overflow recovery and cancellation through a real Freehand worker remain blocked by P-03.

- Reuse `runtime/compaction.py`; `compaction.enabled = false` by default; configurable model thresholds, context reservation, recent-message & tool-pair preservation; archive pre-compaction context; emit `compaction-start` / `compaction-finish` with token usage; overflow recovery & last-resort compaction; safe cancellation & `context_full` terminal state.

---

### Phase 5.12 — Usage & Context Meter Accounting

**Status (2026-12-17).** 017 offline delivered: worker `meta` maps to `openagent_usage` with `costKnown`, adapter merges snapshots so unknown fields stay absent and measured `0` stays `0`, emits `meter` events and maps to `Usage` (`cost`, `native.costSource`, `contextEdits`, `compactionCount`); `mergeUsage` carries `cost`; desktop Response details show reasoning/cached/cache-write/context tokens and cost with unknown omitted. Live metering against a real Freehand worker remains blocked by P-03.

- Bridge `Agent.account()`, `Agent.status_line()`, and `modelmetadata.py`: input/output/cached/cache-write/reasoning tokens, current context size & window, utilization, context edits, model/Bash call counts, estimated/provider cost (`costSource`), elapsed/model/tool latency, budget remaining, compaction usage — strictly distinguishing unknown (`undefined`) from `0`.

---

### Phase 5.13 — Session Management & SQLite Durability (Steps 5.13.1–5.13.15)

**Status (2026-12-18).** 018 offline delivered: `LifecycleStore` migrates to `user_version = 3` (accepts 0–3, fails closed on unknown) adding session title/pin/archive/trash, `freehand_session_id` unique binding, FTS5 `session_search` and `workspace_snapshots`; store/routes add PATCH metadata, `?q=`/`archived`/`trashed` list filters, fork, trash, restore, confirmed permanent delete and auto-title; runtime binds the engine-reported Freehand session id. Desktop session restore consumer and live Freehand session files remain open (P-03 / 021).

- SQLite `user_version = 2` migration: durable `freehand_session_id` mapping, title/auto-title, pin, archive, FTS/indexed search, session fork (`session.py` + SQLite), soft trash/restore, confirmed permanent deletion, metadata validation, concurrent session isolation.

---

### Phase 5.14 — Checkpoints, Undo & Rewind (Steps 5.14.1–5.14.14)

**Status (2026-12-18).** 018 offline delivered: `rewindConversation` restores a checkpoint conversation, saves a pre-rewind recovery checkpoint and records `session-rewound`; `workspace-snapshots.ts` captures pre/post run workspace snapshot pairs, previews changes, detects overlapping user edits (`REWIND_CONFLICT`, requires `confirm=true`), restores removed/modified files, removes files added by the turn, preserves unrelated edits and stores a pre-rewind recovery snapshot; `POST /v1/sessions/:id/rewind` supports `conversation` and `conversation-and-code`. Live snapshots around real Docker runs and snapshot tests through Freehand remain blocked by P-03.

- Coordinate `snapshots.py` with working copy & host workspace: pre/post-turn snapshots, changed-file diff preview, undo previous turn, rewind conversation-only vs conversation+code, restore removed files, preserve unrelated user changes, detect overlapping conflicts & require confirmation, pre-rewind recovery snapshot, recover interrupted sessions.

---

### Phase 5.15 — Error Handling, Budgets & Reliability (Steps 5.15.1–5.15.21)

**Status (2026-12-18).** 018 offline delivered reliability evidence: worker crash yields exactly one error terminal and a later run starts fresh with a new worker grant and no automatic replay; run timeout cancels ACP and bridge upstream with a single `timeout` terminal; adapter maps refusal and `max_turn_requests`; bridge ledger retries/ceilings/uncertainty and sandbox timeouts remain the aligned budget layer. Live Freehand retry/stall/rate-limit acceptance stays blocked by P-03.

- Align Freehand runtime retries/recoveries with host limits (cancel, request/command/run timeouts, max model calls, cost/token budgets, rate-limit `Retry-After`, bounded retries, stream stall/interruption, empty response, invalid tool args, `strip_images`, `strip_reasoning`, overflow, auth errors, safety refusal, worker/sidecar crash recovery with **zero automatic replay** of uncertain side effects).

---

### Phase 5.16–5.20 — Advanced Freehand Capabilities

**Status (2026-12-18).** 019 offline partial delivered: typed `openagent/session/configure`/`steer`/`queue_edit`/`queue_withdraw` ACP requests in `acp-client.ts` plus `session_extensions.py` dispatch hooks; configure validates effort/output/tier/model options and rejects model/connection pin changes, steer/queue require an active turn and map ControlError. `engine-adapter.ts` accepts validated inline PNG/JPEG/GIF/WebP images (max 8, 10 MiB each, 32 MiB total) and rejects unsupported media before worker spawn. Follow-up adds `LifecycleStore` v4 `queued_messages` + `skill_trust`, `/v1/sessions/:id/queue` routes, and `/v1/skills` CRUD/discovery/trust with digest-bound project trust (`skills/index.ts`, `skills/routes.ts`). Mid-run model and reasoning-effort re-pin delivered: `InferenceBridgeHandle.repinModel` rotates grant/updates snapshot, configure accepts canonical `bridgeGrant` and updates the pin/effort, adapter registers live control, runtime and `POST /v1/sessions/:sessionId/model` expose it. Open: MCP binding into live Freehand/desktop, desktop multimodal/queue/skills/model picker UI, stale reasoning clearing, and live switch/steer (P-03).

- **5.16 Model Switching & Settings:** ACP extension `openagent/session/configure` (`switch_api`, `reasoning_effort`, `max_output_tokens`, `service_tier`, validated `model_options`), re-pinning Inference Bridge `{ connectionId, model }`, clearing stale reasoning state across provider switches, favorite/recent models, verified-vs-unknown capability/pricing metadata.
- **5.17 Steering & Queued Messages:** ACP extensions `openagent/session/steer`, `queue_edit`, `queue_withdraw`; SQLite `queued_messages` persistence; clear delivered vs queued state; cancellation cleanup.
- **5.18 Skills System:** Reuse Freehand `SKILL.md` discovery (user + trusted project skills only); `/v1/skills` CRUD + trust toggle; canonical path validation; **no automatic install-script execution**; duplicate-name resolution & `/skill` invocation.
- **5.19 MCP Integration:** Reuse `mcp.py` & `acp_mcp.py` (stdio & streamable HTTP, pagination, discovery, invocation, cancellation, crash recovery); secrets in `SidecarSecretVault`; session-scoped isolation; OpenAgent `PermissionPolicy` gating external MCP effects.
- **5.20 Multimodal Inputs & `@` Attachments:** Reuse `inputs.py` & `acp.py` `content()` (PNG/JPEG/GIF/WebP magic-byte sniff, max 8 images, `resource`, `resource_link`); drag-drop, paste, `@file:line` references, size/type limits, persistence, image token accounting, unsupported-vision warnings.

---

### Phase 6 — Complete Developer Workbench Backend & Services (6.1–6.7)

**Status (2026-12-18).** 020 offline partial delivered: `workspace/files.ts` provides symlink-safe root-confined tree/content/search with bounded text/line/image previews; `workspace/git.ts` provides fixed-argv status/diff/log/branches/stage/unstage/commit/push with path/branch validation and no force push; `/v1/workspace/files/*` and `/v1/workspace/git/*` routes require `authorizeGit` for every write and fail closed without it. Follow-up adds 6.3 changes review: `workspace/diff.ts` unified/side-by-side parser, `workspace/changes.ts` list/diff/conflict-safe single-file revert, and `/v1/workspace/changes*` routes with fail-closed approval. Follow-up adds 6.7 redacted Markdown/HTML session export, per-model usage stats (unknown vs zero) and diagnostics report/routes (`workspace/report.ts`, `workspace/reports-routes.ts`). Follow-up adds 6.6 preview origin isolation (`workspace/preview.ts`, `POST /v1/preview/tickets`): ticket-bound loopback proxy, credential/cookie stripping, CSP and redirect guards. Follow-up adds 6.5 terminal manager/routes (`terminal/index.ts`, `terminal/routes.ts`): workspace-confined tabs, bounded scrollback, resize/input/paste/interrupt/restart/exit, explicit private-by-default output sharing and injected PTY backend seam. Follow-up adds 6.1 workspace manager (`workspace/manager.ts`, `workspace/manager-routes.ts`, LifecycleStore v5): recents, explicit trust/pin, project groups, in-memory owner locks and bounded storage stats. Follow-up adds 6.4 Git fetch/prune, fast-forward pull and approval-gated stash list/push/apply/drop. Follow-up adds 6.3 approve-changes HTTP seam (`workspace/apply.ts`) around sandbox working-copy inspect/apply with digest-bound approval and conflict handling. Follow-up wires the default service to `AgentRunManager`/sandbox while keeping authorization explicit. Open: run-lifetime review before sandbox disposal, desktop approval/review UI, PR merge/conflict actions and desktop PR panel, live terminal output SSE/desktop drawer, folder picker IPC, artifact migration/cleanup, host script backend/desktop Run menu, notifications and desktop consumers. Desktop activity, workspace-manager, groups/project-script and workspace files/git/changes and terminals/preview contracts/transport are now delivered (UI pending).. Follow-up adds 6.7 activity feed/unread state (`LifecycleStore` v8, `/v1/activity*`) and service doctor (`GET /v1/doctor`), 6.4 managed worktrees and 6.3 inline review comments (`LifecycleStore` v7 `change_comments`, `/v1/workspaces/:workspaceId/comments*`). Follow-up adds 6.4 PR workflow (`workspace/pr.ts`, `/v1/workspace/pr*`: fixed-argv `gh` list/current/create with approval-gated create and strict output parsing). Follow-up adds the 6.5 native PTY backend (`terminal/native.ts`: `Bun.Terminal` ConPTY/POSIX PTY, allowlisted shells, sanitized environment, composed by `startSidecarServer`).

- **6.1 Workspace Management:** Native folder picker IPC -> Sidecar, recent folders, project groups, session working copies, artifact migration, storage stats/cleanup, workspace trust, concurrency conflict detection.
- **6.2 Files Panel:** Tree, search, modified/recent filters, syntax/Markdown/image/PDF/CSV/TSV previews, copy path, download, reveal/open external (path-validated), attach file/line range.
- **6.3 Changes & Diff Panel:** Added/modified/deleted files, unified & side-by-side hunks, per-file review, inline comments, single-file revert, conflict detection, OpenAgent **Approve Changes** to host workspace.
- **6.4 Git Integration:** Wrap `gitflow.py` behind approved host operations (status, stage/unstage, commit, history, branches, worktrees, fetch/ff-pull/push with approval and **no automatic force push**, stash, conflicts, PR via approved tools).
- **6.5 Integrated Terminal:** Multi-tab host PTY (`apps/sidecar/src/terminal/`), resize, input/paste, interrupt, exit status, bounded scrollback, restart, explicit output sharing with Agent, visually/auditably distinct from Agent Bash.
- **6.6 Web Preview:** Localhost port selector, desktop/mobile viewport, reload, external browser, strict origin isolation blocking sidecar credentials and unsafe navigation.
- **6.7 Export & Activity:** Secret-redacted `export.py` Markdown/HTML export, `stats.py` per-model usage, activity feed (running/failed/unread), desktop notifications, draft recovery, service health (`doctor`), redacted diagnostics export.

---

### Phase 7 — Frontend Integration (`apps/desktop` React 19 + `@astryxdesign/core/*` + Tauri v2) (7.1–7.22)

- **RADIO & Astryx Governance:** Preserve existing Chat & Settings UX; compose strictly from `@astryxdesign/core/*`, `astryx-themes.ts` + `neutralTheme.ts`, `Icons.tsx` (`useId()`), Tailwind layout glue only; `App.tsx` -> `features/{chat,agent,workspace,approvals,usage,providers,plugins,settings}/index.ts` -> `transport/` -> `contracts/`.
- **Event Mapping:** `agent_message_chunk` -> `text-delta`, `agent_thought_chunk` -> `reasoning-delta`, `tool_call` -> `tool-call`, `tool_call_update` -> `tool-output` / `tool-result`, plus `run-start`, `run-finish`, `turn-start`, `turn-finish`, `context-edited`, `compaction-start`, `compaction-finish`, `usage-update`, `model-retry`, `approval-requested`, `steering-queued`.
- **UI Slices (7.1–7.22):** Runtime status, streaming messages, reasoning display, collapsible tool groups, live bounded output, context meter, token/cost meter, modal Approval Dialog, session history sidebar, Workspace right rail (Files, Changes/Diff, Git, Web Preview), Terminal drawer, Skills/MCP/Context/Limits settings, Usage dashboard, diagnostics/recovery, keyboard shortcuts, WCAG 2.2 AA (`4.5:1`/`3:1`, `200%` scale, `prefers-reduced-motion`).

---

### Phase 8 — Performance Optimization & Benchmarking

- Warm worker reuse, `< 5 ms` inference bridge TTFB overhead, `1,000`-delta SSE burst frame batching & typing latency budget, virtualized file trees/diffs/logs, snapshot + working-copy creation benchmarks.

---

### Phase 9 — Security Hardening & Adversarial Verification

- Adversarial test suites covering prompt injection (`FREEHAND_HOME`, `BIFROST_*`, `approval-key`, `lifecycle.sqlite`), `transcript.json` tampering, `InferenceBridge` model/endpoint spoofing, approval replay/expiry, symlink/junction escapes, untrusted `AGENTS.md`/`SKILL.md`/MCP auto-exec, and Web Preview origin escape.

---

### Phase 10 — Desktop Packaging & Distribution

- Windows production packaging (sidecar + Bifrost + managed WSL2/isolated worker container + digest-pinned toolchain image), first-run doctor with truthful remediation, and full release build + Tauri v2 WebView2 verification.

---

## Master Verification Commands

```powershell
bun run typecheck
bun run build:types
bun run lint
bun test packages/ai/test
bun test apps/sidecar/test
bun test apps/desktop/test
bun run --cwd apps/desktop build
bunx @astryxdesign/cli doctor --built apps/desktop/dist
cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --check
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml
wsl -d Ubuntu -- bash -lc 'cd /mnt/c/Users/bharg/OneDrive/Desktop/Open-Agent-main/Open-Agent-main/third_party/freehand && PATH=/usr/bin:/bin ~/freehand-venv/bin/python -m pytest tests/test_acp.py -q -p no:cacheprovider'
```

MCP follow-up: host-owned user MCP registry (SQLite v9) with stdio/HTTP JSON-RPC clients, vault credentials, allowlisted tools, fail-closed invocation authorization, and `/v1/mcp/servers*` routes is delivered offline with tests; remaining work is binding MCP tools into live Freehand/desktop surfaces and the default authorization policy.

MCP host binding follow-up: `mcp_list_tools` and `mcp_call_tool` host tools are registered into the sidecar tool registry, gated by a new `host-mcp` capability requiring host HMAC approval, and reachable through the Freehand tool bridge `/openagent/tool/mcp` with the runtime authorization seam; Freehand worker model tool advertising for non-bash tools remains open because upstream exposes only `bash`.

ACP live queue mirroring follow-up: active Freehand steering rows that Freehand queues (not yet started) keep their host row queued with the ACP queue id; host queue PATCH/DELETE mirror `openagent/session/queue_edit` and `queue_withdraw`, report `409 QUEUE_MIRROR_REJECTED` if Freehand already read the message, and settle mirrored rows on completion. Live steering acceptance remains blocked by P-03.
