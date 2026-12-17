# Remaining implementation plan, ownership and first slice

Reconciles the existing Spec Kit feature decomposition (`013` to `022` in `docs/freehand/implementation-roadmap.md`) against the working tree. Feature numbers are preserved. Scope moved between slices only where the current code already lives in a host domain (Hound web tools, documents, native desktop).

No production code changes until the owner accepts this plan.

## 1. Preconditions before slice work

| ID | Precondition | Why | Owner |
| --- | --- | --- | --- |
| P-01 | Commit or stash the reviewed working tree, and remove or gitignore the `apps/sidecar/.tmp-*` scratch files | 181 dirty entries block reproducible packaging and safe slicing | Repository owner |
| P-02 | Make `bun test packages/ai/test` deterministic when root `.env` points at a live Bifrost without the test model | A red live test hides regressions and blocks the "all suites green" gate | Backend agent |
| P-03 | Provide a non-root Linux runtime for the Freehand worker (WSL2 distro with a normal user, or the isolated worker container) | 014 live checks P, A, NAT, E cannot run on root-only WSL2; only `kiri` exists on this host | Owner and integration agent |
| P-04 | Re-run Bifrost live gates (SSRF runtime, acceptance, ignored container test) | They cover the bridge and gateway boundaries the Freehand engine will call | Verification agent |
| P-05 | Sync `docs/architecture/contracts.json` with the current route set and remove stale error codes | Contract gate drift masks new routes | Architecture agent |

## 2. Slice plan in dependency order

Each slice ends in a checkable state. Do not start the next slice while the current gate is red. Slices marked with `live` require P-03.

### 014R. Gate closure and baseline hygiene (finish 014)

Scope: P-01 to P-05, then run the five opt-in WSL2 checks with `OPENAGENT_TEST_FREEHAND_WSL=1` and record addresses and results in `specs/014-*/verification.md`. Update stale paths in `docs/freehand/*` and `docs/bifrost-integration-status.md`. Add a small script under `scripts/` that runs the offline Freehand harness suites plus the opt-in list and prints pass, skip and fail counts.

Acceptance criteria:

1. `bun run typecheck`, `bun run lint`, `bun test scripts/architecture/architecture.test.ts`, `bun test apps/sidecar/test`, `bun test packages/ai/test`, `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked` all exit 0 with explained skips.
2. Live checks P, A, NAT, E containment, E failure bounds pass once with recorded evidence, or remain explicitly open with the blocking environment named.
3. No route or test path in `contracts.json` drifts from `apps/sidecar/src`.
4. Scratch files removed and packaging from a clean commit records `workingTreeDirty: false`.

### 015. Harness engine boundary and prompt

Split into two checkpoints.

015A: Extract an engine seam inside `apps/sidecar/src/agent/`:

- `AgentRunManager` keeps run identity, limits, persistence, SSE framing, cancellation and terminal status.
- One `AgentExecutionEngine` contract with the existing SDK loop as the only engine and default.
- No route or client may choose the engine.
- Every existing sidecar and desktop test passes unchanged.

015B: Add `FreehandHarnessEngine` using `harness/freehand/index.ts` (worker, ACP client, inference bridge), behind a host-only selector that defaults to the SDK engine:

- ACP `session/new` for a new host session, `session/load` for a mapped session, `session/prompt` for a turn.
- Map `session/update` to the existing SSE shapes (`run-start`, `turn-start`, model deltas, `tool-call`, `turn-finish`, `run-finish`). Exactly one terminal event.
- Adapter prompt text derived from `third_party/freehand/src/freehand/prompt.md` with the sandbox-visible transcript path and true clamped timeouts. No host policy in prompt text.
- Model pinning: bridge grant per run bound to `connectionId` and model; worker rejects other routes (already enforced).
- Update `ARCH-HARNESS-PRODUCTION-ISOLATION` to permit one named engine file to import `harness/freehand/index.ts` while still forbidding `main.ts` and `server.ts`. Add positive and negative architecture fixtures.

Acceptance criteria:

1. Default engine unchanged; all existing sidecar, SDK and desktop suites pass with zero modified assertions.
2. Offline integration test with the fake worker (`test/fixtures/freehand-worker.ts`) through `/v1/agent/run` produces the same SSE event names the desktop already parses, one `run-finish`, and a `lifecycle` run row with terminal status.
3. Cancellation propagates from `/v1/agent/runs/:id/cancel` to ACP `session/cancel` and aborts the bridge request.
4. Architecture tests prove a forbidden import still fails.
5. Live (P-03): one text-only Freehand prompt over the bridge against the pinned worker records incremental deltas and reconciled usage in the ledger. Bash stays denied by the wrapper.
6. No production default flip.

### 016. Sandbox, toolchain, Bash bridge, permissions

Split into three checkpoints.

016A: Wire `SandboxManager` into run composition for a writable working copy of an authorized workspace snapshot. Keep `--network none`, read-only rootfs, dropped capabilities, non-root user, resource limits, cleanup and reaping. Add the digest-pinned toolchain image with `bash`, `git`, `python3`, `ripgrep`, `jq`, `sed`, `awk`, coreutils, `node`, `bun`. Keep the existing Alpine image tests passing.

016B: Bash tool bridge. Replace the wrapper's unconditional deny with an env-gated forward path when the host configures a tool bridge. Bridge validates arguments against the upstream schema, clamps `timeout_s`, applies approval policy, executes through `SandboxManager.executeInRun`, streams bounded output, saves oversized output as a run artifact, returns bounded text. Missing config, bad auth, missing sandbox or denied approval returns an error string to the model and never falls back to Python execution.

016C: Permission engine. A pure `PermissionPolicy` decides allow, deny or ask for an action. Wire `ApprovalGate` to `LifecycleStore` HMAC binding `(runId, tool, canonical args, version)`, expiry, one-shot use, cancel on abort, scoped persistent rules with expiry, and audit history. Desktop approval dialog consumes `approval-requested` and posts a decision. Flip `layers.json` readiness only after all three checkpoints pass, with evidence.

Acceptance criteria:

1. Negative Bash tests: no bridge, bad bearer, no sandbox, unknown tool, oversized args, bad schema, denied approval, expired approval, replayed approval. Each produces a model-visible error and zero process creation outside the sandbox.
2. Sandbox exec test shows `--network none`, working copy mounted read-write only for the copy, host workspace unchanged until approved apply.
3. Approval fingerprint test reproduces the HMAC and rejects mutated args, other run, other session, replayed decision.
4. Cancellation during a Bash call stops the container exec and yields one terminal event.
5. Architecture gate `ARCH-READINESS-REAL-TOOL` no longer depends on a variable name, and a negative fixture proves a non-sandboxed real tool fails.
6. Live (P-03): Bash command through Freehand worker runs in the sandbox, returns exit code and output, and host workspace is untouched.

### 017. Context sync, compaction, usage and meters

- Expose the active transcript copy at the sandbox path, never `FREEHAND_HOME`. Sync edited transcript back, validate JSON, tool pairing and current-turn results; revert to last accepted on failure; emit `context-edited`. Never touch SQLite messages.
- Optional compaction off by default; archive pre-compaction context; emit `compaction-start` and `compaction-finish`; overflow recovery maps to `context_full`.
- Usage events: input, output, cached, cache write, reasoning tokens, context size and window, cost with `costSource`, elapsed and tool latency, budget remaining. Unknown stays `undefined`.
- Desktop: context and cost meter, compaction events, context edited indicator.

Acceptance criteria:

1. Tamper fixtures: corrupt JSON, orphan tool result, forged system message, deleted current-turn result. Host rejects or reverts and emits the documented event.
2. Compaction tests: threshold, preserved recent and tool pairs, failure restore, cancel, disabled by default.
3. Meter tests: unknown versus zero, cached and reasoning tokens, cost snapshot.
4. Desktop fixture tests render meters from recorded events without fabricating values.
5. Live (P-03): Freehand edits its transcript during a run and the next request reflects the edit without changing SQLite history.

### 018. Sessions v2, snapshots and rewind, reliability

- SQLite `user_version = 2` migration: durable mapping of host session to Freehand session directory, title, pin, archive, search, fork, trash and restore. Migrate from v1 with a fixture backup test.
- Desktop session list, restore on restart, fork, search, trash. Desktop starts sending `sessionId`.
- Snapshot host-owned working copy before and after each turn. Undo previous turn, rewind conversation only or conversation plus code, restore removed files, conflict detection and confirmation, pre-rewind safety snapshot, interrupted session recovery.
- Align retries and budgets: request, command, run timeouts, max model calls, cost and token budgets, Retry-After, bounded retries, stall and interruption, empty reply, invalid tool args, auth errors, refusal, worker and sidecar crash recovery with no automatic replay of uncertain side effects.

Acceptance criteria:

1. v1 to v2 migration test and unknown version fail-closed test.
2. Fork, trash, restore, delete, search tests.
3. Snapshot tests: code-only undo, conversation-only rewind, both, unrelated user change preserved, conflict requires confirmation, restart recovery.
4. Reliability tests cover each listed failure mode with bounded time and one terminal event.
5. Live (P-03): second consecutive run on the same session resumes history through `session/load`.

### 019. Model switching, steering, skills, commands, MCP, trust, multimodal

- ACP extension methods `openagent/session/configure`, `openagent/session/steer`, `openagent/session/queue_edit`, `openagent/session/queue_withdraw` implemented in the wrapper without mutating `third_party/freehand`. Re-pin bridge grant on configure; reject stale model; clear reasoning state.
- Skills discovery from user dir and trusted project dirs, `/v1/skills` CRUD and trust toggle, no install scripts, duplicate resolution.
- User slash commands and built-ins.
- User MCP registry (stdio and streamable HTTP), session-scoped, credentials in vault, permission gating, crash recovery, allowlisted tool exposure. Decide how Hound web tools are exposed: keep as host tools only through host bridge, or expose through MCP. Record the decision in the ADR.
- Workspace trust store and prompt.
- Multimodal inputs: image blocks (`content()`), magic-byte sniff, cap of 8 images, size limits, `resource` and `resource_link`, desktop paste, drag and drop, `@file:line`, unsupported-vision warnings.

Acceptance criteria:

1. Extension tests: configure re-pins model, old model rejected, steering delivered at next step, withdraw works, cancel clears queue.
2. Skill, command and trust fixtures. Untrusted repo inputs excluded.
3. MCP tests: transport, discovery, invoke, cancel, crash recovery, credential isolation, denied by permission.
4. Image tests: accepted types, oversize, too many, provider strip recovery, accounting.
5. Live (P-03): steering a running turn and mid-run model switch.

### 020. Workbench backend services

Host services and routes for files (tree, search, preview types, download, reveal, attach range), changes and diffs (unified and side-by-side, per-file revert, approve changes), Git (status, stage, commit, history, branches, worktrees, fetch, fast-forward pull, push, no automatic force push, PR link), user PTY manager, isolated preview origin, export, usage stats, activity and diagnostics with redaction, project scripts behind trust, suggestions if retained.

Acceptance criteria:

1. Path escape, symlink and junction tests fail closed.
2. Git actions require approval where they mutate; no force push path exists.
3. PTY tests: spawn, resize, interrupt, exit, restart, bounded scrollback, separate from agent Bash.
4. Preview origin test proves no sidecar bearer and no file scheme.
5. Export redaction tests.

### 021. Desktop integration

Wire the new sidecar capabilities into GPUI Kit surfaces using official components only, per `docs/gpui-migration/component-matrix.md` and the design guides: approval dialog, session sidebar (list, search, fork, trash, restore), context and cost meters, steering queue, skills, commands, MCP and trust settings, workspace panels (files, changes, git, preview), terminal drawer, usage dashboard, diagnostics and export, image attachments and `@` mentions. Keep component budget and 200 percent zoom.

Acceptance criteria:

1. Every new surface has a GPUI Kit test and accessible names with click actions.
2. Real Windows window verification for each flow with evidence files.
3. No raw pointer primitives; `ARCH-NATIVE-COMPONENT-POLICY` passes.
4. Existing 197 Rust tests stay green.

### 022. Performance, adversarial security, Windows packaging

Benchmarks for warm worker reuse, bridge TTFB, 1000-delta burst, snapshot and working copy creation, large tree and diff. Adversarial suites: prompt injection into transcript policy, `FREEHAND_HOME` probing, bridge model and endpoint spoofing, approval replay and expiry, symlink escape, untrusted `AGENTS.md`, `SKILL.md` and MCP auto-execution, preview origin escape, canary secret scans. Windows packaging for sidecar, Bifrost, Freehand runtime and toolchain image with a first-run doctor that reports real remediation. Decide managed WSL2 versus isolated worker container with evidence.

Acceptance criteria:

1. Named benchmarks with repeat counts and limiter noted.
2. Adversarial suites run in CI or a documented opt-in job with recorded pass results.
3. Fresh release package rehearsed on a clean Windows profile and an existing profile, rollback drill, zero orphan processes.
4. Doctor output matches actual prerequisites on a machine without WSL or Docker.

## 3. Recommended subagent ownership matrix

This session ran in Pi without a subagent tool, so each role ran sequentially. When subagents are available, keep one writer per zone and never run competing mutating tests against one database, vault, gateway or workspace.

| Role | Owns | Must not touch | Loads skills | Model per pstack when available |
| --- | --- | --- | --- | --- |
| Coordinator | Plan, ADR, slice acceptance, final integration, owner report | Any file a specialist is writing in the active slice | poteto-mode, architecture guides | parent model |
| Repository audit | Read-only baseline reports | Any source file | code-review-and-quality | parent model |
| Upstream research | Read-only inventory and parity rows | `third_party/freehand` edits (never patch upstream) | source-driven-development | parent model |
| Architecture | `docs/architecture/*`, `scripts/architecture/rules.ts`, fixtures | Runtime logic in `agent/`, `sessions/` | openagent-ts-architecture, api-and-interface-design | parent model |
| Backend | `apps/sidecar/src/{agent,sessions,storage,http}` plus slice domain folder | `apps/desktop/native`, `integrations/freehand` | openagent-ts-architecture, openagent-bun-runtime, openagent-sqlite-durability, openagent-effect-ai-sdk | parent model |
| Freehand integration | `apps/sidecar/src/harness/freehand`, `integrations/freehand` | `third_party/freehand`; `agent/runtime.ts` beyond the agreed seam | openagent-freehand-acp, openagent-backend-security, openagent-bun-runtime | parent model |
| Security | Read-only review plus security test files in `test/**` | Production source without coordinator approval | openagent-backend-security, security-and-hardening | parent model |
| Native desktop | `apps/desktop/native/**` | Sidecar code, `packages/ai` | gpui-kit, gpui-kit-design-guides, rust-module-layout, rust-style-clippy, rust-testing, rust-code-review | parent model |
| Testing | `apps/sidecar/test/**`, `apps/desktop/native/tests/**` | Production source | openagent-backend-verification, test-driven-development, rust-testing | swarm workers model |
| Independent verification | Read-only claims check, runs gates, reports failures | Any edit | verification-before-completion, prove-it-works | swarm workers model |

Rules: read-only roles never edit. Backend and desktop never write the same slice concurrently. Shared files (`server.ts`, `docs/architecture/*`, `sessions/store.ts`) move only under the coordinator. Every agent kickoff opens with the goal, the read-only or write boundary, and the exact files it owns.

## 4. First implementation slice proposal

Proposed first slice: **015A, harness engine seam with no behavior change**, plus 014R gate closure as a parallel verification track. Rationale: the seam is the smallest change that makes Freehand reachable without risking the working agent path, it is verifiable offline with existing suites, and it removes no current capability. It follows the roadmap order (`015` before `016`) and does not enable real tools.

Scope for 015A:

1. Add an engine contract in `apps/sidecar/src/agent/` (for example `engine.ts`) with one method that starts execution given the resolved model, messages, system prompt, allowed tools, run identity and abort signal, and yields the existing SSE event shapes.
2. Move the current `client.stream` loop into an SDK engine module with no behavior change, including usage merge, checkpoints, tool validation, abort causes and terminal statuses.
3. `AgentRunManager` selects the SDK engine only. No request field, environment flag or desktop change selects another engine yet.
4. Add architecture fixtures proving the harness import rule still fails for `agent/runtime.ts`, `agent/routes.ts`, `server.ts` and `main.ts`.
5. Add a regression test that replays a recorded run and compares the full SSE event sequence before and after the extraction.

Out of scope for 015A: any Freehand adapter, prompt injection, ACP call, Bash tool, sandbox wiring, approval UI, default flip.

Acceptance for 015A:

- `bun run typecheck`, `bun run lint`, `bun test apps/sidecar/test`, `bun test scripts/architecture/architecture.test.ts`, `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked` exit 0.
- Existing sidecar test count stays at 256 pass or grows only by the new regression test.
- No diff in `packages/ai`, `apps/desktop/native`, `third_party/freehand`, or `integrations/freehand`.
- Independent verification reviews the diff and confirms the recorded event sequence test fails when a field or order changes.

Open owner decisions before 015A starts:

1. Commit or stash the current working tree, and confirm removal of the `.tmp-*` scratch files.
2. Choose the first slice: 015A as proposed, or 014R gate closure only.
3. Name the non-root Linux runtime for live Freehand checks (WSL2 distro or isolated worker container).
