# Revised implementation plan (agent-only architecture)

Amended 2026-12-17 by the product owner decision that OpenAgent is an agent-only application. This plan replaces the earlier optional-Freehand, Chat/Agent mode framing while preserving the Spec Kit feature numbers `013` to `022` from [the master roadmap](../implementation-roadmap.md). Slices are engineering milestones, not user-facing features.

**Implementation status (2026-12-17, after owner approval).**

- 014R offline closure: P-02 fixed in `packages/ai/test/integration/{bifrost,bifrost-tools}.test.ts` by selecting the verified served model `tokenrouter-api/deepseek/deepseek-v4.1-flash-1017-free` (override `BIFROST_TEST_MODEL`; assertions unchanged). `packages/ai` is 69 pass, 1 opt-in skip, 0 fail, and the opt-in live text test passes. P-04 re-run: SSRF runtime, managed Bifrost acceptance and the ignored Rust `gateway_container` live test passed (container test failed once at manual restart with a Docker published-port release race, then passed on re-run). P-01 is closed (owner approved commit and scratch cleanup; reviewed work committed and `apps/sidecar/.tmp-*` files removed). P-03 non-root Linux runtime remains open (`kiri` is root-only Alpine with no Freehand venv and the `Ubuntu` distro is absent). 014 live P, A, NAT and E checks fail with `WSL_E_DISTRO_NOT_FOUND` and stay open.
- 015A delivered: internal execution contract in `apps/sidecar/src/agent/engine.ts`; `AgentRunManager` keeps lifecycle, persistence, cancellation and terminal state; the SDK loop moved behind the contract with no observable behavior change; the engine is injected once at composition time in `server.ts`; tool definitions now declare structural execution capability metadata (`host-fixture`, `host-network`, `sandbox`) and the architecture gate replaces the literal `tool` exemption with metadata resolution plus negative fixtures; SSE sequence and persisted run row regression test added (`apps/sidecar/test/agent/execution-contract.test.ts`).

No Freehand production wiring, no Chat path removal, no engine selector and no new route were added in 015A.
- 015B offline delivered: `apps/sidecar/src/harness/freehand/engine-adapter.ts` (`createFreehandExecutionEngine`) implements the internal execution contract using the 014 harness (worker supervision, ACP, inference bridge) with text-only prompts, desktop SSE mapping, cancellation to ACP and bridge, bridge-pinned connection/model, and fail-closed input/binding checks. Fake-worker tests in `apps/sidecar/test/harness/freehand-engine-adapter.test.ts` drive the real bridge against the loopback mock Bifrost. Production composition in `server.ts` still injects only the SDK engine; `ARCH-HARNESS-PRODUCTION-ISOLATION` still covers `main.ts`, `server.ts`, `agent/runtime.ts`, `agent/routes.ts` and `agent/engine.ts`. Live text-only Freehand prompt acceptance remains blocked by P-03 (no non-root Linux runtime).
- 015C delivered: removed the obsolete Chat application paths (`POST /v1/chat/stream`, `handleChatStreamRoute`, `createSseResponseStream`, `parseChatStreamPayload`, stale `ChatStreamPayload` naming and the contract entry with legacy unused error codes). Route tests migrated to `/v1/agent/run` with equivalent canonical SSE assertions, and an authenticated request to the removed route returns 404. The opt-in managed Bifrost acceptance live test was re-run after migration and passed (1 pass, 94 expects). `/v1/agent/run` behavior is unchanged; `server.ts` still injects only the SDK engine; no production Freehand enablement.
- 016A delivered: `SandboxManager` is wired into agent run composition through `server.ts` (`createDockerSandboxManager`, optional `SidecarServerOptions.sandbox` or `OPENAGENT_SANDBOX_WORKSPACE` + `OPENAGENT_DOCKER_PATH` env); `AgentRunManager` provisions one sandbox per run before the engine starts, cancels it on abort/disconnect/timeout, disposes it in `finally`, surfaces cleanup failure in `run-finish`, and reaps leaks in `disposeAll`. `DockerSandboxBackend` now builds a verified immutable baseline snapshot, clones a host-owned writable working copy (mounted `rw` at `/workspace`; the host project is never mounted), verifies one writable bind mount plus nonce and isolation flags, and exposes diff inspection plus approved-digest apply. `PINNED_TOOLCHAIN_IMAGE` pins a Debian toolchain image built from `sandbox/toolchain.Dockerfile` (bash, git, python3, ripgrep, jq, sed, awk, coreutils, node, bun, UID/GID 1000) while `PINNED_ALPINE_IMAGE` stays intact. `layers.json` sets `sandboxIntegrated: true` and removes `sandbox-sole-authority-wired` from `requiredBeforeRealTools`; `realToolsEnabled` and `permissionEnginePresent` remain false. No Bash tool, permission engine or Freehand production wiring was added.

## 1. Corrected target architecture and execution ownership

Execution flow:

`User prompt -> native GPUI interface -> OpenAgent run lifecycle -> Microsoft Freehand harness -> restricted inference bridge -> Bifrost -> selected upstream model`

When tools are needed:

`Freehand -> host-authorized tool bridge -> OpenAgent permission engine -> approved execution environment -> validated result -> Freehand`

One unified prompt path serves simple questions and multi-step tasks. The user selects a model, not a mode or harness. There is no Chat mode, Agent mode selector, Freehand mode, harness dropdown, user-facing Freehand flag, duplicate prompt input, or second production chat pipeline. Simple requests let the model answer without calling tools.

| Responsibility | Owner |
| --- | --- |
| Agent reasoning and execution orchestration | Freehand |
| Model request sequencing and agent prompt construction | Freehand |
| Tool-call decisions and model-facing context | Freehand |
| Editable transcript, compaction, overflow recovery, agent retry semantics | Freehand |
| Steering and agent-runtime session semantics | Freehand |
| Application run lifecycle, run identity, session association, budgets, terminal state | OpenAgent sidecar |
| Event delivery, durable persistence, error propagation, crash recovery | OpenAgent sidecar |
| Provider connections, credentials, Bifrost routing, gateway identity, model authorization | OpenAgent sidecar and native vault |
| Permission decisions, approval integrity, sandbox enforcement, filesystem authorization, workspace isolation | OpenAgent sidecar |
| Command execution and validated results | OpenAgent sandbox through the tool bridge |
| Host tools `web_search`, `web_fetch`, `web_crawl` | OpenAgent Hound integration behind the host-authorized tool boundary |
| Durable user-visible history | OpenAgent SQLite. Never model-editable |
| Native desktop presentation | OpenAgent GPUI Kit |

Freehand may request actions. It never grants itself permissions. OpenAgent diagnostics may name the runtime when technically necessary. It is not presented as a separate product feature.

## 2. Preconditions and ordering

Full review in [04-gap-analysis-and-risk-register.md](04-gap-analysis-and-risk-register.md#2-precondition-review-p-01-to-p-07).

| ID | Issue | Before 015A? | Before 015B / production enablement? | Resolution owner |
| --- | --- | --- | --- | --- |
| P-01 | Dirty tree (181 entries) and `.tmp-*` scratch files | Yes | Yes for clean packaging | **Closed.** Owner approved commit and scratch removal; reviewed work committed and `.tmp-*` files deleted |
| P-02 | `packages/ai` live test 404 from stale `.env` model id | Yes for the green-suite gate | No further | Correct stale live config, keep offline assertions unchanged |
| P-03 | No non-root Linux runtime; Ubuntu distro absent, only `kiri` present | No, 015A is offline TS | Yes for live 014 checks, 015B live acceptance and cutover | Owner authorizes a runtime choice. Do not install OS distributions without approval |
| P-04 | Bifrost live gates not re-run this session | No | Yes before 015B calls the bridge | Verification agent runs SSRF runtime, acceptance and ignored container tests |
| P-05 | Gate exempts literal `tool` argument; route contract drift | Yes. Structural gate fix inside 015A | Yes | Architecture agent replaces name matching with tool capability metadata. Contract route additions are done; chat entry removed in 015C |
| P-06 | Obsolete Chat pipeline in sidecar | No | Yes before sole-harness cutover | Backend agent migrates tests then removes route and helper in 015C |
| P-07 | AI SDK consumer audit | No | After cutover and engine removal | Backend agent records consumers before deleting dead code |

## 3. Revised slice sequence

| Slice | Scope | Gate to pass before next slice |
| --- | --- | --- |
| 014R | Close 014 live gate (P-03), correct live test config (P-02), rerun Bifrost live checks (P-04), update stale paths and verification evidence | Offline suites green with explained skips. Live result recorded or environment blocker named. No OS install without owner approval. **Status: P-02 and P-04 closed; P-03 / 014 live gate blocked on owner runtime decision** |
| 015A | Internal harness execution contract. Lifecycle stays in `AgentRunManager`. Current SDK loop moves unchanged behind the contract. Structural tool capability gate replaces the `tool` name exemption. No Freehand import, no selector, no public API change | All existing suites green with unchanged assertions. Recorded SSE sequence regression test. Gate negative fixture proves a `tool`-named variable cannot bypass. **Status: delivered** |
| 015B | Freehand engine adapter using `harness/freehand/index.ts` plus fake worker tests. Adapter executes through the contract with the bridge and text-only prompts. Bash still denied by wrapper | Offline adapter tests green. Live text-only Freehand prompt through the pinned worker and bridge once P-03 and P-04 clear. No production enablement. **Status: offline adapter delivered and verified; live text-only acceptance blocked by P-03; production wiring intentionally absent** |
| 015C | Removal of obsolete Chat-specific application paths only: `/v1/chat/stream`, `createSseResponseStream`, stale payload naming, contract entry and migrated tests. The temporary SDK engine stays wired through the execution contract; 015C is not production enablement | No `/v1/chat/stream` route, helper, contract entry or unconverted test consumer; `/v1/agent/run` SSE contract unchanged; exactly one wired engine remains the SDK engine until the controlled cutover. **Status: delivered and verified** |
| 016A | Wire `SandboxManager` into run composition with isolated writable working copy and pinned toolchain image | Sandbox tests, host workspace untouched until approved apply. **Status: delivered and verified** |
| 016B | Fail-closed Bash tool bridge. Expose existing Hound web tools through the same host-authorized tool boundary without a second loop | Negative bridge tests, timeout clamp, bounded output artifacts, no `subprocess.Popen` |
| 016C | Permission engine and approval gate bound to `LifecycleStore` HMAC, expiry, one-shot, scoped rules, desktop dialog. Flip readiness flags only after evidence | Deny, expire, replay tests; approval UI tests; architecture gate proves real tools need sandbox |
| 017 | Transcript sync and validation, optional compaction and overflow events, usage and cost meters with unknown distinct from zero | Tamper, revert, compaction, meter tests; live transcript edit through Freehand |
| 018 | SQLite v2 session mapping, fork, search, trash, restore; snapshots, undo, rewind, conflict confirmation; aligned budgets and recovery | Migration, session, rewind, failure-mode tests; live second consecutive prompt via `session/load` |
| 019 | Model and effort switching, steering and queue, skills, commands, trust, MCP, multimodal inputs | Extension, trust, MCP isolation, image tests; live switch and steer |
| 020 | Workbench backend: files, changes and diffs, Git, PTY, preview origin, export, stats, diagnostics, project scripts | Path escape, approval, PTY, preview origin, redaction tests |
| 021 | Native GPUI desktop integration for approvals, sessions, meters, queue, skills, MCP, trust, workspace panels, terminal, usage, diagnostics, images, mentions, copy cleanup | GPUI tests, accessibility, 200 percent zoom, real window evidence, existing Rust tests green |
| 022 | Performance benchmarks, adversarial security suites, Windows packaging and first-run doctor; decide WSL2 or worker container distribution with evidence | Named benchmarks, adversarial pass record, fresh and existing profile release rehearsals, zero orphan processes |

Mandatory cutover ordering (owner decision). Removing the obsolete Chat pipeline and enabling Freehand for production are separate operations: 1. 014R runtime and baseline qualification; 2. 015A internal execution contract; 3. 015B Freehand engine adapter with restricted integration tests; 4. 015C removal of obsolete Chat-specific application paths; 5. 016 Bash bridge, sandbox and permission enforcement; 6. 017 context, transcript, compaction and usage; 7. 018 sessions, checkpoints, rewind and reliability; 8. 019-022 remaining approved capability and production verification slices; 9. controlled Freehand production cutover only when every applicable rollout gate below is satisfied; 10. retirement of the obsolete TypeScript production agent loop only after verified cutover. 015C does not authorize production cutover, and the temporary SDK engine must never become a permanent user-selectable alternative.

Rollout gate before production enablement (controlled Freehand production cutover, not 015C):

- G-01 Worker supervision, ACP and inference bridge offline suites pass and 014 live checks P, A, NAT, E have recorded evidence on a non-root runtime.
- G-02 Freehand engine adapter runs a text-only prompt through the real worker and bridge with incremental deltas, single terminal event, usage reconciliation and cancellation.
- G-03 Bash tool bridge and `SandboxManager` are wired and negative tests prove no native shell fallback and no host workspace mutation.
- G-04 Permission engine, approval HMAC binding, expiry and one-shot rules are wired and tested.
- G-05 Transcript sync validation and revert, persistence mapping and recovery are tested.
- G-06 The obsolete Chat pipeline is removed and no intermediate TypeScript agent loop exists in production.
- G-07 Bifrost live gates pass and bridge pinning rejects model, endpoint and credential overrides.
- G-08 Every suite, typecheck, lint, architecture, skills and native Rust gate is green with explained skips only.
- G-09 Independent security review and architecture review sign off on the delivered revision.
- G-10 Feature-parity matrix and coverage docs are updated with real test evidence.

## 4. Revised 015A scope

Status: delivered and verified. Evidence: `apps/sidecar/src/agent/{engine,runtime,tools}.ts`, `apps/sidecar/src/server.ts`, `scripts/architecture/{rules,architecture.test}.ts`, `apps/sidecar/test/agent/execution-contract.test.ts`; suite results are recorded in section 2 and in the owner report.

Goal: separate OpenAgent application run lifecycle from agent-loop orchestration behind one internal contract. The contract exists for migration safety, ownership and testability. It does not expose a user-selectable harness.

In scope:

1. Define the internal execution contract in `apps/sidecar/src/agent/`. Inputs: resolved model, messages, system prompt, allowed tool names, run identity and abort signal. Output: the existing typed SSE event sequence. `AgentRunManager` keeps run creation, limits, timers, persistence, cancellation and terminal status.
2. Move the current `client.stream` loop, tool execution call, usage merge, checkpoint write and assistant-message reconstruction into an engine module with no behavior change.
3. Inject the engine at composition time in `server.ts`. No request field, environment flag, route or desktop control selects an engine. The SDK engine is the only engine wired in 015A.
4. Replace the literal-name `ARCH-READINESS-REAL-TOOL` exemption with declared tool execution capability on tool definitions (host fixture, host network, sandbox). The gate enforces sandbox readiness from that metadata and rejects unknown or unclassified tools. Add negative fixtures that prove a variable named `tool` cannot bypass.
5. Add a regression test that captures the full SSE sequence and persisted run row for a deterministic run and fails when a field, order or terminal event changes.
6. Confirm no file in `packages/ai`, `apps/desktop/native`, `third_party/freehand` or `integrations/freehand` changes.

Out of scope: Freehand import or adapter, ACP calls, inference bridge calls, prompt injection, Bash tool, sandbox wiring, approval UI, Chat route removal, engine selection controls, new endpoints, mode controls, feature flags.

Acceptance criteria:

1. `bun run typecheck`, `bun run lint`, `bun test scripts/architecture/architecture.test.ts`, `bun test apps/sidecar/test`, `bun test packages/ai/test` (after P-02), `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked` all exit 0 with skips explained.
2. Sidecar test count stays at 256 passes or grows only by the new regression and gate fixtures.
3. No public HTTP route, SSE field, terminal status or persisted schema changes.
4. Architecture tests include a negative case where a sandbox tool declared from a variable named `tool` fails while readiness is false, and a positive case for the declared network tools.
5. Independent review confirms the recorded SSE test fails when a field or order changes and confirms the production path still has exactly one loop.

## 5. Existing code that must be preserved

- Bifrost Slices 1 to 6: managed container supervision, gateway identity binding, connection CRUD and scoped virtual keys, model discovery, rotation, recovery, disconnect, revocation, authenticated egress guard and SSRF controls.
- Native desktop: GPUI Kit component policy, chat conversation surface, provider connections, Settings pages, accessibility contract, managed Hound runtime supervision, packaging script.
- Hound web implementation and contracts: `web_search`, `web_fetch`, `web_crawl` validation, normalization, capability status, Bifrost MCP registration and allowlist.
- Document extraction route and desktop single-document attachment.
- Freehand harness modules and tests: `process.ts`, `acp-client.ts`, `inference-bridge.ts`, `integrations/freehand/worker.py` guards, `loopback_relay.py`, lease helper.
- Sandbox module and tests, `LifecycleStore` schema v1 and approval HMAC logic, snapshot source.
- `packages/ai` supported public contracts and offline tests. Keep reusable SDK pieces after the consumer audit.
- Governed skills and architecture checks. No valid gate is bypassed.

## 6. Obsolete Chat-specific code removed in 015C

Removed in 015C after migrating tests to `/v1/agent/run`:

| Item | Location | 015C result |
| --- | --- | --- |
| Chat route handler and dispatch | `apps/sidecar/src/server.ts` (`handleChatStreamRoute`, `/v1/chat/stream`) | Removed; authenticated `POST /v1/chat/stream` returns 404 `NOT_FOUND` |
| Direct chat response stream helper | `apps/sidecar/src/http/sse.ts` (`createSseResponseStream`, chat-only `AIClient` use) | Removed; `formatSseFrame` and `normalizeSseError` kept |
| Chat payload parser export and stale name | `agent/request.ts` (`parseChatStreamPayload`; rename shared payload type away from `ChatStreamPayload`) | Removed parser; renamed to `AgentInputTextPart`, `AgentInputMessage`, `AgentRunPayload`; SDK input helper internal |
| Route contract entry | `docs/architecture/contracts.json` (`POST /v1/chat/stream`) and legacy unused error codes | Removed route entry and nine unused legacy error codes |
| Route tests | `test/sidecar.test.ts`, `test/agent/providers.test.ts`, `test/gateway/provider-connection-routes.test.ts`, `test/documents/documents.test.ts`, `test/gateway/bifrost-acceptance.live.test.ts` | Migrated to `/v1/agent/run`; SSE assertions mapped to `turn-finish`/`run-finish`; 404 regression test added |
| Visible label wording | `apps/desktop/native/src/features/workspace/sidebar.rs` (`Chat` label and accessibility name) in the desktop slice | Not changed in 015C; remains a desktop-slice item |

Keep `formatSseFrame` and `normalizeSseError`, which the agent runtime uses. Keep the internal `features/chat` module name until a separate rename if ever. Do not restore any Chat UI.

## 7. Acceptance criteria for each remaining slice

- 014R: offline suites green with explained skips; live P, A, NAT, E recorded or blocked with named environment; corrected `.env` live config; Bifrost live gates recorded; stale paths fixed.
- 015A: criteria in section 4.
- 015B: fake-worker adapter emits the exact desktop SSE contract with one terminal event; cancellation propagates to ACP and bridge; bridge pins connection and model; worker still denies Bash; live text-only prompt verified when P-03 and P-04 clear.
- 015C: Chat route, helper, stale naming and contract entry deleted; tests migrated to `/v1/agent/run` with unchanged route behavior and a 404 regression test; no production Freehand enablement and the SDK engine stays wired through the 015A contract. (Production Freehand-only composition, SDK engine deletion after zero-consumer proof and the AI SDK consumer audit belong to the controlled cutover and retirement gates.)
- 016A: sandbox wired, writable copy mount only, network none, toolchain image pinned, cleanup and reaping verified.
- 016B: Bash bridge negative tests for missing bridge, bad auth, no sandbox, denied approval, timeout, oversized output; host workspace unchanged; Hound tools reachable through host-authorized tool boundary without a second loop.
- 016C: approval binding to run, tool, canonical args and version; expiry, replay and cancel tests; desktop approval dialog; readiness flags updated with evidence.
- 017: transcript edit accept and revert tests; tamper fixtures; compaction off by default, threshold, failure restore, cancel; meter tests for unknown versus zero, cached and reasoning tokens, cost snapshot.
- 018: v1 to v2 migration test and fail-closed unknown version; session fork, trash, restore, search; snapshot undo and rewind conflict tests; reliability matrix tests; live session reload.
- 019: configure extension re-pins model and rejects old model; steering and withdraw; trust, skills, command tests; MCP transport, isolation and permission tests; image limits and provider strip recovery; live switch and steer.
- 020: file path escape, Git approval and no force push, PTY lifecycle and scrollback cap, preview origin isolation, export and diagnostics redaction, stats tests.
- 021: every new surface has GPUI Kit tests with accessible names and click actions; real Windows window evidence; 200 percent zoom; existing 197 Rust tests stay green; component policy passes.
- 022: benchmarks with repeat counts and limiter; adversarial suites recorded; clean and existing profile release rehearsals; doctor matches actual prerequisites.

## 8. Ownership matrix

Pi without a subagent tool runs these roles sequentially. With subagents, keep one writer per zone and never run competing mutating tests against one database, vault, gateway or workspace.

| Role | Owns | Must not touch |
| --- | --- | --- |
| Coordinator | Plan, ADR, acceptance, final integration, owner report | Files a specialist is writing in the active slice |
| Repository audit | Read-only baseline reports | Any source file |
| Upstream research | Read-only inventory and parity rows | `third_party/freehand` edits, ever |
| Architecture | `docs/architecture/*`, `scripts/architecture/*`, fixtures | Runtime logic in `agent/`, `sessions/` |
| Backend | `apps/sidecar/src/{agent,sessions,storage,http,web,documents}` slice files | Desktop, `integrations/freehand` |
| Freehand integration | `apps/sidecar/src/harness/freehand`, `integrations/freehand`, engine adapter file | `third_party/freehand`, unrelated agent files |
| Security | Read-only review plus security tests | Production source without coordinator approval |
| Native desktop | `apps/desktop/native/**` | Sidecar, `packages/ai` |
| Testing | `apps/sidecar/test/**`, `apps/desktop/native/tests/**` | Production source |
| Independent verification | Read-only claims check, runs gates, reports failures | Any edit |

## 8a. 015B delivered scope

Implemented: `createFreehandExecutionEngine` in `apps/sidecar/src/harness/freehand/engine-adapter.ts` behind the 015A contract; one host turn per accepted Freehand prompt mapped onto the existing SSE event names (`turn-start`, text/reasoning start-delta-end, `tool-call-start`, `tool-call`, `tool-result`, `turn-finish`); text-only prompt validation that rejects media/tool messages fail-closed; bridge-pinned `connectionId`/`pinnedModel` binding passed into worker bridge mode; ACP update to SSE translation for `agent_message_chunk`, `agent_thought_chunk`, `tool_call` and `tool_call_update`; cancellation passes the run signal into `sessionPrompt`, which sends ACP `session/cancel` and triggers the bridge out-of-band abort; worker stopped and bridge revoked after every run; optional `session/load` resume seam. Not included: production wiring, engine selection, usage/cost reconciliation from the bridge ledger (unknown usage is omitted, never zero), host maxTurns enforcement inside the Freehand loop, transcript edit sync, and Bash tool bridging.

## 8b. 015C delivered scope

Removed: `handleChatStreamRoute` and its dispatch in `server.ts`; `createSseResponseStream` in `http/sse.ts`; `parseChatStreamPayload` and `toSdkInputFields` export in `agent/request.ts`; stale Chat input/payload names; `POST /v1/chat/stream` and the unused legacy error codes in `docs/architecture/contracts.json`. Migrated tests: `test/sidecar.test.ts` (validation, streaming, abort, UTF-8, CORS preflight plus a new removed-route 404 test), `test/agent/providers.test.ts`, `test/gateway/provider-connection-routes.test.ts`, `test/documents/documents.test.ts` and the opt-in `test/gateway/bifrost-acceptance.live.test.ts` (now driving `/v1/agent/run` and asserting canonical `turn-finish`/`run-finish` events). Unchanged: `/v1/agent/run` SSE contract, the single wired SDK engine in `server.ts`, `formatSseFrame`, `normalizeSseError`, and the desktop sidebar label (desktop slice). Verification: `bun run typecheck`, `bun run lint` (arch fatal 0), `scripts/architecture` 19 pass, `apps/sidecar/test` 266 pass / 10 opt-in skip / 0 fail, `packages/ai/test` 69 pass / 1 skip / 0 fail, and `OPENAGENT_RUN_BIFROST_ACCEPTANCE_TESTS=1` live managed Bifrost test 1 pass / 94 expects.

## 8c. 016A delivered scope

Wired: `AgentRunManager` accepts `sandbox: { manager, workspacePath }`; `createSidecarApp` forwards it and `startSidecarServer` builds it from explicit options or sandbox env configuration (`OPENAGENT_SANDBOX_WORKSPACE` plus absolute `OPENAGENT_DOCKER_PATH`, optional `OPENAGENT_DOCKER_CONTEXT`/`OPENAGENT_SANDBOX_STAGING_ROOT`). Wiring evidence: `apps/sidecar/test/agent/sandbox-run.test.ts` (provisioning before model call, host workspace untouched, cancellation cleanup, cleanup-failure `run-finish` error plus shutdown leak reaping, unavailable-engine fail-closed). Working copy: `DockerSandboxBackend` stages an immutable baseline snapshot then a writable host-owned copy, mounts only the copy `rw`, and verifies mount source/`RW=true`/nonce/security flags; `SandboxManager.inspectWorkingCopyDiff`/`applyApprovedWorkingCopyChanges` allow host changes only after an approved digest matches and reject symlink entries and host conflicts with no partial writes (`apps/sidecar/test/sandbox/working-copy.test.ts`). Toolchain: `sandbox/toolchain.Dockerfile` was built with Docker context `kiri` and smoke-tested for UID/GID 1000 and all required tools; `PINNED_TOOLCHAIN_IMAGE` pins its digest. Verification: `typecheck` 0, `lint` 0 (`fatal=0`, 2 pre-existing advisory cycles), `scripts/architecture` 19 pass, `apps/sidecar/test` 294 pass / 10 skip / 0 fail, `packages/ai/test` 69 pass / 1 skip / 0 fail, adversarial sandbox probe 13 blocked / 0 vulnerable, and real Docker Kiri live integration 11 pass / 0 fail with the toolchain image and writable working copy. Not included: Bash tool bridge (016B), permission engine/approvals/desktop dialog (016C), checkpoint-integrated diff/apply UI, and Freehand production cutover.

## 9. Remaining blockers and owner decisions

1. Approve this revised plan and the agent-only constraints. (Approved; 014R and 015A authorized.)
2. Resolve P-01. Commit or stash the current working tree and approve removal of `apps/sidecar/.tmp-*` scratch files. **Closed: owner approved the checkpoint commit and scratch removal; reviewed work committed and `.tmp-*` files deleted.**
3. Approve P-02 fix. Correct the stale local `.env` model id or live fixture selection. Offline assertions stay unchanged. **Closed: live fixture model selection corrected to the verified served model.**
4. Name the non-root Linux runtime for live Freehand checks (P-03). Options are a new WSL2 distro with a normal user or an isolated worker container. No OS distribution is installed or replaced without explicit owner authorization. **Open and blocking: `kiri` is root-only Alpine without Python or a Freehand venv, and `Ubuntu` is absent; 014 live P/A/NAT/E checks and pinned Freehand pytest remain blocked.**
5. Approve 015A as the first implementation slice, with P-05 gate correction inside it. **Delivered.**
6. Acknowledge that 015C removes the obsolete Chat endpoint and migrates its tests. No Chat UI or mode returns. **Acknowledged; 015C is not production cutover.**
