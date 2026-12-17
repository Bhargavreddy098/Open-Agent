# Gap analysis, Bifrost gate reconciliation and risk register

Evidence base: source read in this session, plus commands listed in [01-current-architecture.md](01-current-architecture.md#7-verification-measured-in-this-session). Historical reports are cited as claims only.

## 1. Gap analysis

### G1. Freehand runtime is not integrated (root gap)

The pinned runtime, its ACP surface and the CLI test base exist in `third_party/freehand`. The sidecar has worker supervision, ACP client and inference bridge modules. Nothing in production calls them.

Evidence: no file outside `apps/sidecar/src/harness/freehand/` imports `harness/freehand`; `scripts/architecture/rules.ts` raises `ARCH-HARNESS-PRODUCTION-ISOLATION` if `main.ts`, `server.ts`, `agent/runtime.ts` or `agent/routes.ts` import it.

Consequence: the mission objective (original Microsoft Freehand runtime as the Agent-mode harness) is unmet. Every row in groups A through E of the matrix except provider/tooling replacements is `planned`, `partial` or `primitives-built`.

### G2. Agent loop belongs to TypeScript, not Freehand

`docs/adr/001-freehand-integration.md` and the roadmap both require Freehand to own the loop and `AgentRunManager` to own lifecycle. Today `AgentRunManager.startRun` streams `@openagent/ai` and executes tools itself, and the desktop always uses this path (`/v1/agent/run`). Adopting Freehand requires an engine seam plus SSE deep-link parity (the desktop parses `run-start`, `turn-start`, model deltas, `tool-call`, `tool-result`, `turn-finish`, `run-finish`).

### G3. No Bash tool bridge, no tool bridge in the worker

The roadmap's fail-closed Bash bridge (Phase 5.7) does not exist. The worker wrapper denies `Agent.tool_bash` with `TOOL_DISABLED`, so a Freehand run today cannot execute any command. `integrations/freehand/worker.py` has no branch that forwards a bash request to a host tool bridge. Consequence: the model has no filesystem or Git capability until slice 016 lands.

### G4. Sandbox is unwired and not reachable from the runtime

`sandbox/{manager,docker,backend,snapshot}.ts` has no importer in `apps/sidecar/src` outside the folder. `layers.json` sets `sandboxIntegrated: false`. The sandbox tests pass offline, but no run provisions a container or working copy. Docker availability on the host was not checked in this session.

### G5. Permission engine exists as storage, not as policy

`LifecycleStore` implements `requestApproval`, `decideApproval`, `validateApproval` with an HMAC over `(id, runId, version, schemaVersion, payload, args)` and expiry. Routes expose create, read and decide. No producer calls `requestApproval`, and no dispatcher calls `validateApproval`. The desktop has no approval UI. `layers.json` sets `permissionEnginePresent: false`.

### G6. Checkpoints record data only

`AgentRunManager` writes a checkpoint per turn from `conversationMessages` and tool results. Nothing creates file snapshots, inspects diffs, restores files or rewinds conversation. The desktop never calls checkpoint routes. Upstream `snapshots.py` semantics (per-turn git repo, conflict detection, restore paths) have no equivalent.

### G7. Durable session lifecycle routes have no consumer

`/v1/sessions`, `/v1/runs`, `/v1/sessions/:id/events`, checkpoints and approvals are implemented and tested by `test/sessions/*`. The desktop never calls them: it keeps the transcript in Rust memory, sends `messages` per run and no `sessionId`. Every desktop run creates a new lifecycle session row. There is no restore after restart, no search, no fork, no trash, no title.

### G8. Model-managed context synchronization absent

There is no `transcript.json` exposure, no snapshot path inside a sandbox, no sync-back, no validation or revert, no context-edit event. The prompt does not exist because no Freehand engine runs.

### G9. Compaction, overflow, refusals, retries, steering, queued messages absent

None of these exist host-side or in an adapter. The inference bridge has its own retry/watchdog constants and ledger, which cover some transport reliability at the bridge layer only.

### G10. Inference bridge is complete offline but 014 live gate stays open

Offline: 6 bridge tests, 5 ACP tests, 7 worker tests pass. Opt-in WSL2 tests (`OPENAGENT_TEST_FREEHAND_WSL=1`) were skipped in this run. The only WSL2 distro visible was `kiri`; the Ubuntu distro named in `integrations/freehand/VERSION` was absent. The prior baseline recorded that Ubuntu ran only as `uid=0`, which the worker fails closed against. The 014 live acceptance gate (P, A, NAT, E containment, E failure bounds) therefore remains unverified, and no live Freehand prompt has been executed.

### G11. Session and model controls exposed by upstream but not ACP

Upstream ACP handles only initialize, new, load, prompt, cancel and updates. Model switching, effort, steering, queue withdrawal, usage events, compaction events and approvals need ACP extension methods (`openagent/session/*`) or host-side wrappers. None exist.

### G12. Skills, commands, MCP, trust, multimodal inputs absent

The sidecar has no `/v1/skills`, no user command registry, no user MCP registry, no trust store. Desktop supports one local document attachment (`POST /v1/documents/extract`), no image parts, no `@` file mentions, no `!shell`. Hound web tools are registered directly in the agent tool registry, which is a different mechanism from upstream's `freehand mcp` command path.

### G13. Workbench services absent

No file service, no Git service, no PTY, no preview origin, no export, no diagnostics export, no usage dashboard. The desktop has Settings pages, provider connections, model picker, attachments and a conversation surface.

### G14. Contracts and documentation drift

- `docs/architecture/contracts.json` omits `/v1/web/capabilities`, `/v1/web/cache/clear`, `/v1/web/screenshot`, `/v1/web/version` and `/v1/documents/extract`; `errorCodes` retains legacy codes.
- `docs/freehand/feature-parity.md`, `implementation-roadmap.md` and `baseline-5.0.md` point at moved files (`agent-runtime.ts`, `connection-routes.ts`, `model-resolver.ts`) and retired desktop paths.
- `docs/bifrost-integration-status.md` also cites old file names.
- `docs/architecture/ownership.json` marks `freehand-*` as `implemented` while the run path cannot reach them.
- `specs/013` and `specs/014` route tests at old test paths.

### G15. Architecture gate weakness around real tools

`ARCH-READINESS-REAL-TOOL` flags a `registry.register` call with any first argument except the literal identifiers `fixtureEchoTool` or `tool`. Hound web tools are registered in a loop with `tool`, so a network tool registers while `realToolsEnabled` is false and without sandbox wiring. The same literal-name exemption would let a future bash tool through if registered from a variable named `tool`. `ARCH-READINESS-SANDBOX-UNWIRED` also did not fire because `hasRealToolRegistration` stays false under the exemption.

### G16. Live verification gates not reproducible from a clean command

- `bun test packages/ai/test` fails 1 test on this host because root `.env` points live tests at the running Bifrost and model `tokenrouter/deepseek/deepseek-v4.1-flash-1017-free` returns 404.
- Sidecar live Bifrost and Hound suites skip without opt-in flags.
- Desktop `gateway_container` live test is ignored.
- Freehand WSL2 live checks skip.
- `cargo fmt --check` and `cargo clippy -D warnings` were not run in this session (they passed in earlier reports).

### G17. Working tree is uncommitted and contains scratch files

181 status entries, including temp probe scripts at `apps/sidecar/.tmp-*.ts`. Packaging from a dirty tree marks `workingTreeDirty: true`. Any slice must not destroy this work; the owner should commit or stash before slice work starts.

## 2. Bifrost release gate reconciliation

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

## 3. Integration and security risk register

Severity uses high, medium, low. Likelihood is for the remaining plan if mitigations are not built.

| ID | Risk | Severity | Likelihood | Evidence or mechanism | Mitigation | Owner |
| --- | --- | --- | --- | --- | --- | --- |
| R-01 | Two agent loops or duplicate tool execution when Freehand is wired | high | medium | TS `AgentRunManager` loop and Freehand loop coexist during migration | Engine seam with one active engine per run; `ARCH-HARNESS` rule updated only at the flip slice; regression test asserts one loop per run. | Sidecar architect |
| R-02 | Worker reaches native `subprocess.Popen` or upstream network | high | low | Wrapper patches `Agent.tool_bash` and provider `send`; upstream is a live submodule that can change | Pin bump procedure with wrapper self-check; negative tests; live E containment check before enabling. | Security agent |
| R-03 | Real tools register without sandbox readiness because the gate exempts a literal `tool` argument | high | medium | `scripts/architecture/rules.ts` `ARCH-READINESS-REAL-TOOL`; Hound tools already register while readiness is false | Replace name exemption with explicit allowlist of tool identifiers per readiness state; add negative test | Owner: architecture agent. |
| R-04 | Sandbox drift while unwired | medium | high | 1,788 line `docker.ts` with no consumer | Wire through `SandboxManager` in slice 016; add import check; keep tests running | Owner: sandbox agent. |
| R-05 | Freehand live runtime never verified on this host | high | high | 5 WSL2 tests skipped; only `kiri` distro present; earlier Ubuntu ran as root | Provision non-root Linux runtime or isolated worker container; record evidence; do not claim live parity until then | Owner: integration agent. |
| R-06 | Contract drift hides new routes from the gate | medium | high | `contracts.json` missing 5 routes and holding legacy error codes | Add route entries and negative drift tests; update docs with the slices | Owner: architecture agent. |
| R-07 | Secrets leak through traces, exports, diagnostics or model context | high | medium | Call trace holds removed context; export and diagnostics planned; worker holds only ephemeral grant | Keep `FREEHAND_HOME` and trace dir outside sandbox; redact on export; scan fixtures for canary secrets | Owner: security agent. |
| R-08 | Model tampers with transcript to inject policy or corrupt tool pairs | high | medium | Model owns `transcript.json` by design | Three-state boundary (host SQLite, Freehand transcript, host policy); validate and revert; `repair_tool_pairs`; host prompt and permissions never come from transcript | Owner: backend agent. |
| R-09 | Approval replay, expiry bypass or workspace escape through apply | high | medium | Approval HMAC exists; apply path not built | Bind approval to run, tool, canonical args and version; one-shot; expiry; symlink and junction checks; conflict confirmation | Owner: security and sandbox agents. |
| R-10 | Bridge pinning bypassed by new ACP extension methods | high | medium | Extensions for model switch and steering will carry model or config | Re-pin grant and ledger per switch; worker `assert_cfg_pinned`; negative tests for override attempts | Owner: bridge agent. |
| R-11 | Untrusted repository content steers the model or runs commands | medium | high | Upstream trust gating for AGENTS.md, skills, commands; hooks and MCP only from user settings | Host trust store; fail closed; no auto install scripts; tests with untrusted fixtures | Owner: backend and security agents. |
| R-12 | Live tests fail or skip silently and produce false green | medium | high | `packages/ai` live failure with `.env`; 10 skips in sidecar | Make skips explicit in CI summary; require opt-in live suites before claims; fix model id or skip condition | Owner: verification agent. |
| R-13 | Dirty tree and scratch files break reproducibility | medium | high | 181 status entries; `.tmp-*.ts` files | Owner commits or stashes before slicing; delete scratch files with owner approval; package from clean revision | Owner: coordinator. |
| R-14 | Resource exhaustion from output, logs, PTY, MCP or retries | medium | medium | Tool output, trace, PTY scrollback, MCP daemons, retry budgets | Bounded rings and caps; artifact quotas; per-run budgets; teardown tests | Owner: backend and desktop agents. |
| R-15 | Windows distribution depends on WSL2 or Docker for Freehand | high | high | Upstream has no native Windows execution | Decide managed Linux runtime packaging in slice 022 with evidence; do not promise before then | Owner: packaging agent. |
| R-16 | Prompt injection from web pages, documents or MCP outputs | medium | high | Hound tools return untrusted text; documents extracted into prompt | Host enforcement for all effects; label untrusted content; tests that instructions in tool output cause no unauthorized action | Owner: security agent. |
| R-17 | Removing or bypassing the TS loop breaks the desktop contract | high | medium | Desktop parses current SSE event names and fields | Keep SSE contract identical; engine emits same events; add desktop fixtures; run both suites before flip | Owner: backend and desktop agents. |
| R-18 | Orphaned worker or container after crash or restart | medium | medium | Leases exist in `process.ts`; live WSL teardown unverified | Lease recovery tests, stale-lock sweep, taskkill tree, container label ownership | Owner: integration agent. |
| R-19 | SQLite v1 to v2 migration loses or corrupts data | high | low | `user_version` checks in `LifecycleStore` | Expand and migrate test with old fixture; backup copy; fail closed on unknown version | Owner: persistence agent. |
| R-20 | Privacy: model-removed context and exports persist beyond user expectation | medium | medium | Journal, transcript last-good, call trace, exports | Document retention; provide delete and GC; redact on export | Owner: backend agent. |
