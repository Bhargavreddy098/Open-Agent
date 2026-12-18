# Gap analysis, Bifrost gate reconciliation and risk register

Evidence base: source read in this session, plus commands listed in [01-current-architecture.md](01-current-architecture.md#7-verification-measured-in-this-session). Historical reports are cited as claims only.

> **Status update (2026-12-17, after owner approval and 015A delivery).** G15 is closed: the `tool` name exemption is replaced by declared tool execution capability metadata resolved structurally by the gate, with negative fixtures. G19 is closed: `AgentRunManager` owns lifecycle and the SDK loop moved unchanged behind `apps/sidecar/src/agent/engine.ts`. G16 is closed for the stale `packages/ai` live model (69 pass, 1 opt-in skip, 0 fail; opt-in live text passes) and P-04 live reruns are recorded (SSRF runtime, managed Bifrost acceptance, `gateway_container` passed on re-run after one Docker published-port release race). 015C delivered: `POST /v1/chat/stream`, `handleChatStreamRoute`, `createSseResponseStream`, `parseChatStreamPayload` and the stale `ChatStreamPayload` naming are removed; tests migrated to `/v1/agent/run` without weakening assertions and a 404 regression test guards the removed route; contracts.json drops the route and legacy unused error codes. The opt-in managed Bifrost acceptance live test was re-run on `/v1/agent/run` after migration and passed (1 pass, 94 expects). 016A delivered: `SandboxManager` wired into run composition, isolated writable working copy with diff/approved apply, digest-pinned Debian toolchain image, cleanup/reaping verified offline and through real Kiri Docker integration (11 pass). P-01 is closed: owner approved the checkpoint commit and scratch removal; reviewed work is committed on `feature/freehand-integration` and the `apps/sidecar/.tmp-*` probe files are deleted. P-03 non-root Linux runtime and P-04's native-runtime-dependent live Freehand checks remain open. Risk R-03 is mitigated by the 015A metadata gate; R-12 is reduced by explicit opt-in skips. 015B offline adapter delivered (`harness/freehand/engine-adapter.ts`, `test/harness/freehand-engine-adapter.test.ts`): contract execution through the real 014 harness and inference bridge with fake worker, text-only prompts, SSE mapping, bridge-pinned connection/model and cancellation to ACP and bridge. G1 remains open until production wiring and rollout gates; live text-only Freehand acceptance remains blocked by P-03. 016B delivered: fail-closed host tool bridge (`harness/freehand/tool-bridge.ts`) with per-run bearer token plus host session header auth, Bash only through `SandboxManager.executeInRun` behind a default-deny approval seam, timeout clamped to the sandbox policy, middle-truncated output with bounded per-run artifacts, and Hound `web_search`/`web_fetch`/`web_crawl` exposed through the single `validateAndExecuteToolCall` boundary; `integrations/freehand/tool_bridge.py` never imports `subprocess`, and `worker.py` `guarded_tool_bash` falls back to `TOOL_DISABLED` when no bridge is configured. Harness-only: readiness flags stay false and 016C wires the HMAC approval engine.

## 1. Gap analysis

### G1. Freehand runtime is not integrated (root gap)

The pinned runtime, its ACP surface and the CLI test base exist in `third_party/freehand`. The sidecar has worker supervision, ACP client and inference bridge modules. Nothing in production calls them.

Evidence: no file outside `apps/sidecar/src/harness/freehand/` imports `harness/freehand`; `scripts/architecture/rules.ts` raises `ARCH-HARNESS-PRODUCTION-ISOLATION` if `main.ts`, `server.ts`, `agent/runtime.ts` or `agent/routes.ts` import it.

Consequence: the product objective (original Microsoft Freehand runtime as the sole internal agent harness for every prompt) is unmet. Every row in groups A through E of the matrix except provider/tooling replacements is `planned`, `partial` or `primitives-built`.

### G2. Agent loop belongs to TypeScript, not Freehand

OpenAgent is agent-only. Freehand must own the sole production loop, and `AgentRunManager` must own only application lifecycle. Today `AgentRunManager.startRun` streams `@openagent/ai` and executes tools itself, and the desktop always uses this path (`/v1/agent/run`). Adopting Freehand requires an internal execution contract plus SSE parity (the desktop parses `run-start`, `turn-start`, model deltas, `tool-call`, `tool-result`, `turn-finish`, `run-finish`). The existing TypeScript loop becomes a temporary regression engine inside that contract, never a user-selectable alternative.

### G3. No Bash tool bridge, no tool bridge in the worker (closed in 016B, harness-only)

016B delivers the fail-closed bridge. `integrations/freehand/tool_bridge.py` is a stdlib-only loopback client (no `subprocess` import, no shell fallback) and `worker.py` `guarded_tool_bash` forwards to it only when the trusted startup record configured a loopback URL and token; otherwise it raises `TOOL_DISABLED` exactly as before. The host side (`harness/freehand/tool-bridge.ts`) authenticates the request, requires an explicit approval decision (default deny), requires a provisioned sandbox and calls only `SandboxManager.executeInRun`, clamps `timeout_s` to the sandbox policy, middle-truncates output and saves bounded per-run artifacts. The existing Hound `web_search`, `web_fetch` and `web_crawl` tools are exposed through the same loopback endpoint by reusing `validateAndExecuteToolCall`; no second agent loop exists. Remaining before real tool enablement: 016C `LifecycleStore` HMAC approval engine and desktop dialog, and production wiring/cutover.

### G4. Sandbox is unwired and not reachable from the runtime (closed in 016A)

`SandboxManager` is wired into `AgentRunManager`/`server.ts`; configured runs provision a writable working copy of a verified snapshot with the digest-pinned toolchain image, inspect diffs and reject unapproved or conflicting applies. `layers.json` sets `sandboxIntegrated: true`; `permissionEnginePresent` became `true` in 016C while `realToolsEnabled` stays false. Live Kiri Docker integration passed 11 tests including capability probes, writable working copy and host-untouched checks. Bash tool bridging is delivered harness-only in 016B and the permission engine landed in 016C (`permissionEnginePresent: true`); `realToolsEnabled` stays false pending `workspace-runtime` and controlled cutover.

### G5. Permission engine is policy and gate (closed in 016C)

`LifecycleStore` v2 binds approvals with HMAC-SHA256 over `(workspaceId, sessionId, runId, toolCallId, toolName, version, canonical args)` and expiry, adds one-shot `consumeApproval`, and stores exact-action scoped rules in `approval_rules`. `apps/sidecar/src/permissions/index.ts` (`createApprovalGate`, `permissionPolicy`) is the producer for sandbox-capability tools: it creates the approval, emits `approval-requested` on the run stream, waits for a decision, cancels pending approvals on abort, denies on expiry/mismatch/replay and honours unexpired exact-action scoped rules. `validateAndExecuteToolCall` consults the run-composition authorization seam before executing a tool; `AgentRunManager` and `server.ts` compose the gate. The desktop opens a GPUI Kit approval dialog and posts approve-once, approve-for-session and deny decisions. `layers.json` sets `permissionEnginePresent: true` and `ownership.json` promotes `permission-decisions` to `implemented`; `realToolsEnabled` stays false until `workspace-runtime` (deferred) is satisfied and the controlled cutover is authorized.

### G6. Checkpoints record data only (018 offline rewind delivered)

018 adds conversation rewind with a pre-rewind recovery checkpoint, host workspace snapshot pairs, conflict preview requiring `confirm=true`, removed-file restore, unrelated-edit preservation and a pre-rewind recovery snapshot through `sessions/workspace-snapshots.ts` and `POST /v1/sessions/:id/rewind`. Still open: desktop consumer (021), per-turn snapshots captured inside a live Docker run beyond the configured runtime hooks, and upstream git-history parity (blocked by P-03/020).

### G7. Durable session lifecycle routes have no consumer (018 offline session management delivered)

018 extends `/v1/sessions` with title/auto-title, pin, archive, FTS5 search, fork, soft trash/restore, confirmed permanent delete and rewind, and binds Freehand session ids through `LifecycleStore` v3. Still open: the desktop keeps the transcript in Rust memory, sends `messages` per run and no `sessionId`, so restore after restart and session search/fork/trash UI remain a 021 desktop item; live Freehand session files remain blocked by P-03.

### G8. Model-managed context synchronization absent (017 offline forwarding delivered)

017 forwards bounded `context-edited` (`accepted`/`reverted`) events from the worker through `context_bridge.py` and the ACP update contract to `/v1/agent/run`. Still open: sandbox exposure of `/openagent-context/transcript.json`, prompt replacement and live edit/revert/repair acceptance through a real Freehand worker (blocked by P-03).

### G9. Compaction, overflow, refusals, retries, steering, queued messages absent (017 compaction offline delivered)

017 adds host-validated compaction settings (off by default) carried in the trusted startup record and forwards `compaction-start`/`compaction-finish` events through the adapter; live threshold, overflow recovery and cancellation through a real Freehand worker remain blocked by P-03. Refusals, steering and queued messages remain open (019). The inference bridge has its own retry/watchdog constants and ledger, which cover some transport reliability at the bridge layer only.

### G10. Inference bridge is complete offline but 014 live gate stays open

Offline: 6 bridge tests, 5 ACP tests, 7 worker tests pass. Opt-in WSL2 tests (`OPENAGENT_TEST_FREEHAND_WSL=1`) were skipped in this run. The only WSL2 distro visible was `kiri`; the Ubuntu distro named in `integrations/freehand/VERSION` was absent. The prior baseline recorded that Ubuntu ran only as `uid=0`, which the worker fails closed against. The 014 live acceptance gate (P, A, NAT, E containment, E failure bounds) therefore remains unverified, and no live Freehand prompt has been executed.

### G11. Session and model controls exposed by upstream but not ACP

Upstream ACP handles only initialize, new, load, prompt, cancel and updates. Model switching, effort, steering, queue withdrawal, usage events, compaction events and approvals need ACP extension methods (`openagent/session/*`) or host-side wrappers. None exist.

### G12. Skills, commands, MCP, trust, multimodal inputs absent

The sidecar has no `/v1/skills`, no user command registry, no user MCP registry, no trust store. Desktop supports one local document attachment (`POST /v1/documents/extract`), no image parts, no `@` file mentions, no `!shell`. Hound web tools are registered directly in the agent tool registry, which is a different mechanism from upstream's `freehand mcp` command path.

### G13. Workbench services absent

No file service, no Git service, no PTY, no preview origin, no export, no diagnostics export, no usage dashboard. The desktop has Settings pages, provider connections, model picker, attachments and a conversation surface.

### G14. Contracts and documentation drift

Reconciliation on 2026-12-17 updated the ADR, roadmap, feature-parity matrix, specs 013 and 014, `docs/frontend-architecture.md`, `docs/provider-connections.md`, `docs/architecture/folder-structure.md`, `ownership.json` wording, and `contracts.json` route entries for the five web and document routes. Remaining drift after 015C:

- `docs/bifrost-integration-status.md` still cites old file names (`connection-routes.ts`, `model-resolver.ts`).
- `baseline-5.0.md` and `docs/gpui-migration/phase-*` are historical records with retired paths and Chat references.
- `specs/003-desktop-sidecar-shell` is a historical spec that still describes the removed Chat route.

### G15. Architecture gate weakness around real tools

`ARCH-READINESS-REAL-TOOL` flags a `registry.register` call with any first argument except the literal identifiers `fixtureEchoTool` or `tool`. Hound web tools register through a loop variable named `tool`, so a network tool registers while `realToolsEnabled` is false and without sandbox wiring. The same literal-name exemption would let a future bash tool through if registered from a variable named `tool`. `ARCH-READINESS-SANDBOX-UNWIRED` also did not fire because `hasRealToolRegistration` stays false under the exemption. Fix is part of 015A: declare tool execution capability on each tool definition and let the gate enforce readiness from that metadata instead of matching identifier text.

### G16. Live verification gates not reproducible from a clean command

- `bun test packages/ai/test` fails 1 test on this host because root `.env` points live tests at the running Bifrost and model `tokenrouter/deepseek/deepseek-v4.1-flash-1017-free` returns 404. Fix by correcting the stale live configuration to a served model or another explicit fixture. Do not weaken or delete the offline regression assertions.
- Sidecar live Bifrost and Hound suites skip without opt-in flags.
- Desktop `gateway_container` live test is ignored.
- Freehand WSL2 live checks skip.
- `cargo fmt --check` and `cargo clippy -D warnings` were not run in this session (they passed in earlier reports).

### G17. Working tree is uncommitted and contains scratch files (closed in P-01)

The tree (181 status entries at the pre-015A documentation pass, later 54 entries including the 015A-015C changes) was committed on `feature/freehand-integration` and the temp probe scripts at `apps/sidecar/.tmp-*` were deleted with owner approval, so packaging runs from a clean revision.

### G18. Obsolete Chat pipeline remains in the sidecar (closed in 015C)

The desktop mode was removed earlier. `POST /v1/chat/stream`, `http/sse.ts:createSseResponseStream`, `parseChatStreamPayload`, the stale `ChatStreamPayload` naming, the `contracts.json` route entry and the old Chat-specific test calls were removed in 015C. Tests moved to `/v1/agent/run` with equivalent assertions mapped to the canonical SSE contract, and a new regression test asserts the removed route returns 404. The temporary SDK engine remains wired through the 015A contract; production cutover stays a separate later step.

### G19. Lifecycle and orchestration are mixed in one class

`AgentRunManager` owns run identity, persistence, limits, cancellation and SSE, and also owns the model call loop, tool loop and transcript reconstruction. The target requires lifecycle in OpenAgent and loop in Freehand. 015A separates these behind one internal contract without changing observable behavior.

### G20. AI SDK consumer audit is pending

After the Chat route is removed, `packages/ai` is still used by the temporary SDK engine (`server.ts`, `agent/runtime.ts`, `agent/request.ts`, `agent/tools.ts`, `http/sse.ts`) and by host helpers (`Secret` in gateway, bridge and Hound code; `bifrost` provider in `agent/model.ts`). The SDK public contracts stay supported. Dead application code is removed only after the Freehand cutover and a recorded consumer check.

### G21. User-facing Chat wording remains in one label

`apps/desktop/native/src/features/workspace/sidebar.rs` uses `Chat` as a button label and accessibility name, and the desktop feature module is named `chat`. There is no mode or separate pipeline behind either. Copy and naming cleanup belongs to the desktop slice and must not change behavior.

## 2. Precondition review (P-01 to P-07)

| ID | Issue | Classification | Blocks 015A? | Blocks 015B or production enablement? | Resolution |
| --- | --- | --- | --- | --- | --- |
| P-01 | Uncommitted tree and scratch `.tmp-*` files | Repository hygiene, owner action | Yes | Yes, for reproducible packaging | **Closed.** Owner approved the checkpoint commit and scratch removal; reviewed work committed and `.tmp-*` files deleted. |
| P-02 | `packages/ai` live test returns 404 from stale `.env` model id | Test configuration | Yes, because every slice reports full suite status | No further | Correct the stale local `.env` model id or live fixture selection. Keep the offline assertions unchanged. |
| P-03 | Documented Ubuntu WSL2 runtime absent; only `kiri` present; earlier host ran WSL2 as root | Environment and verification | No. 015A is an offline TypeScript refactor | Yes, before 014 live checks and before 015B live acceptance and production enablement | Owner authorizes a non-root Linux runtime choice (WSL2 distro or isolated worker container). Do not install or replace an OS distribution without explicit authorization. |
| P-04 | Bifrost live gates not re-run this session | Verification | No | Yes, before 015B wires the inference bridge | Re-run `OPENAGENT_RUN_SSRF_RUNTIME_TESTS=1`, `OPENAGENT_RUN_BIFROST_ACCEPTANCE_TESTS=1` and the ignored container test. |
| P-05 | Architecture gate exempts a literal `tool` argument; contracts drift | Structural architecture enforcement | Yes. The gate fix belongs in 015A so tool registration is honest before the engine seam lands | Yes | Replace identifier matching with declared tool execution capability metadata and negative fixtures. Add missing contract routes (done in this pass); remove the chat route entry when the route is removed. |
| P-06 | Obsolete Chat pipeline (`/v1/chat/stream`, direct response stream helper, tests) remains | Obsolete second model path | No. 015A preserves behavior | Yes, before Freehand becomes the sole production path | **Closed in 015C.** Tests migrated to `/v1/agent/run`; route, helper, stale request naming and contract entry removed. |
| P-07 | AI SDK consumer audit pending | Dead code management | No | Before deleting any SDK consumer code after cutover | 015C removed the Chat pipeline; record remaining consumers after the SDK engine is removed. Keep supported `packages/ai` public contracts. |

## 3. Bifrost release gate reconciliation

Source: `docs/bifrost-integration-status.md` (dated 2026-12-16) plus this session's live check that Bifrost v2.6.0 answers `/health` at `localhost:8080` and the `packages/ai` live test failure.

| Gate | Claimed state | This session | Remaining action before Freehand changes touch it |
| --- | --- | --- | --- |
| Slice 1 to 3: container, identity, readiness UI | Live verified | Not re-run. Offline sidecar and Rust suites pass. | Re-run the ignored `gateway_container` live test when the gateway changes. |
| Slice 4: egress guard, SSRF, identity binding | Live verified with isolated container | Offline `gateway/*` tests pass. Live SSRF suite skipped. | Re-run `OPENAGENT_RUN_SSRF_RUNTIME_TESTS=1` before any bridge or provider change. |
| Slice 5: full live acceptance including inference bridge | Passed against isolated container | Skipped here. | Re-run `OPENAGENT_RUN_BIFROST_ACCEPTANCE_TESTS=1` before wiring the Freehand engine to the bridge. |
| Slice 6: authenticated egress guard | Live verified | Offline pass. | No change needed for Freehand slices unless egress or proxy config changes. |
| Live management workflow with third-party upstream | Not run (`BIFROST_TEST_UPSTREAM_*` unset) | Not run. | Optional for Freehand; keep out of claims. |
| `packages/ai` suite green | Report says 68 pass 0 fail | **Red: 84 pass, 1 fail, 1 skip** caused by local `.env` plus missing model at the running gateway. | Fix the live test gate: skip when the configured model is absent, or update `.env` to a model that exists. Do not weaken the offline tests. |
| Packaging from clean revision | Open | Tree dirty. | Commit reviewed work before building a release package. |
| External development gateway flow | Not re-run | Bifrost is running locally and answers `/health`; management credentials unknown here. | Keep external mode opt-in only. |

Bifrost conclusion: the integration boundaries (scoped virtual keys, bridge grant, egress guard, model pinning) are verified enough to build on, with two open prerequisites: make the `packages/ai` live test deterministic on a developer machine, and treat the live acceptance and SSRF suites as required re-checks before the first slice that changes bridge wiring.

## 4. Integration and security risk register

Severity uses high, medium, low. Likelihood is for the remaining plan if mitigations are not built.

| ID | Risk | Severity | Likelihood | Evidence or mechanism | Mitigation | Owner |
| --- | --- | --- | --- | --- | --- | --- |
| R-01 | Two agent loops or duplicate tool execution when Freehand is wired | high | medium | TS `AgentRunManager` loop and Freehand loop coexist during migration | Engine seam with one active engine per run; `ARCH-HARNESS` rule updated only at the flip slice; regression test asserts one loop per run. | Sidecar architect |
| R-02 | Worker reaches native `subprocess.Popen` or upstream network | high | low | Wrapper patches `Agent.tool_bash` and provider `send`; upstream is a live submodule that can change | Pin bump procedure with wrapper self-check; negative tests; live E containment check before enabling. | Security agent |
| R-03 | Real tools register without sandbox readiness because the gate exempts a literal `tool` argument | high | medium | `scripts/architecture/rules.ts` `ARCH-READINESS-REAL-TOOL`; Hound tools already register while readiness is false | 015A replaces the name exemption with declared tool execution capability metadata and negative fixtures | Owner: architecture agent. |
| R-04 | Sandbox drift while unwired | medium | high | **Closed in 016A**: `SandboxManager` wired into run composition, writable working copy + approved apply, digest-pinned toolchain image, cleanup/reaping and live Kiri integration verified | Keep tests running; Bash tool and approvals stay gated until 016B/016C | Owner: sandbox agent. |
| R-05 | Freehand live runtime never verified on this host | high | high | 5 WSL2 tests skipped; only `kiri` distro present; earlier Ubuntu ran as root | Provision non-root Linux runtime or isolated worker container; record evidence; do not claim live parity until then | Owner: integration agent. |
| R-06 | Contract drift hides new routes from the gate | medium | high | `contracts.json` missing 5 routes and holding legacy error codes | Add route entries and negative drift tests; update docs with the slices | Owner: architecture agent. |
| R-07 | Secrets leak through traces, exports, diagnostics or model context | high | medium | Call trace holds removed context; export and diagnostics planned; worker holds only ephemeral grant | Keep `FREEHAND_HOME` and trace dir outside sandbox; redact on export; scan fixtures for canary secrets | Owner: security agent. |
| R-08 | Model tampers with transcript to inject policy or corrupt tool pairs | high | medium | Model owns `transcript.json` by design | Three-state boundary (host SQLite, Freehand transcript, host policy); validate and revert; `repair_tool_pairs`; host prompt and permissions never come from transcript | Owner: backend agent. |
| R-09 | Approval replay, expiry bypass or workspace escape through apply | high | medium | Approval HMAC exists; apply path not built | Bind approval to run, tool, canonical args and version; one-shot; expiry; symlink and junction checks; conflict confirmation | Owner: security and sandbox agents. |
| R-10 | Bridge pinning bypassed by new ACP extension methods | high | medium | Extensions for model switch and steering will carry model or config | Re-pin grant and ledger per switch; worker `assert_cfg_pinned`; negative tests for override attempts | Owner: bridge agent. |
| R-11 | Untrusted repository content steers the model or runs commands | medium | high | Upstream trust gating for AGENTS.md, skills, commands; hooks and MCP only from user settings | Host trust store; fail closed; no auto install scripts; tests with untrusted fixtures | Owner: backend and security agents. |
| R-12 | Live tests fail or skip silently and produce false green | medium | high | `packages/ai` live failure with `.env`; 10 skips in sidecar | Make skips explicit in CI summary; require opt-in live suites before claims; fix model id or skip condition | Owner: verification agent. |
| R-13 | Dirty tree and scratch files break reproducibility | medium | high | **Closed in P-01**: reviewed work committed on the feature branch; `apps/sidecar/.tmp-*` files removed; package from clean revision | Keep slices committed before packaging | Owner: coordinator. |
| R-14 | Resource exhaustion from output, logs, PTY, MCP or retries | medium | medium | Tool output, trace, PTY scrollback, MCP daemons, retry budgets; 016B adds middle-truncated model output and bounded per-run artifacts (2 MiB each, 4 MiB / 16 per run) with negative tests | Bounded rings and caps; artifact quotas; per-run budgets; teardown tests | Owner: backend and desktop agents. |
| R-15 | Windows distribution depends on WSL2 or Docker for Freehand | high | high | Upstream has no native Windows execution | Decide managed Linux runtime packaging in slice 022 with evidence; do not promise before then | Owner: packaging agent. |
| R-16 | Prompt injection from web pages, documents or MCP outputs | medium | high | Hound tools return untrusted text; documents extracted into prompt | Host enforcement for all effects; label untrusted content; tests that instructions in tool output cause no unauthorized action | Owner: security agent. |
| R-17 | Removing or bypassing the TS loop breaks the desktop contract | high | medium | Desktop parses current SSE event names and fields | Keep SSE contract identical; engine emits same events; add desktop fixtures; run both suites before flip | Owner: backend and desktop agents. |
| R-18 | Orphaned worker or container after crash or restart | medium | medium | Leases exist in `process.ts`; live WSL teardown unverified | Lease recovery tests, stale-lock sweep, taskkill tree, container label ownership | Owner: integration agent. |
| R-19 | SQLite v1 to v2 migration loses or corrupts data | high | low | `user_version` checks in `LifecycleStore` | Expand and migrate test with old fixture; backup copy; fail closed on unknown version | Owner: persistence agent. |
| R-20 | Privacy: model-removed context and exports persist beyond user expectation | medium | medium | Journal, transcript last-good, call trace, exports | Document retention; provide delete and GC; redact on export | Owner: backend agent. |
| R-21 | Obsolete `/v1/chat/stream` path bypasses the Freehand bridge, ledger and future permission rules | high | medium | **Closed in 015C**: route, helper and contract entry removed; tests on `/v1/agent/run`; 404 regression test present | No Chat UI or route restoration | Owner: backend agent. |
| R-22 | Dead SDK engine and remaining SDK helpers linger after Freehand cutover | medium | medium | 015C removed Chat helpers; SDK engine still wired until cutover | P-07 consumer audit; delete only with a failing-import proof or grep evidence | Owner: backend agent. |
| R-23 | User-facing wording suggests a Chat/Agent split or Freehand product | low | medium | Sidebar label `Chat`; feature module name `chat` | Rename visible copy in a desktop slice; keep internal module rename separate from behavior | Owner: native desktop agent. |
