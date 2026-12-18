# Current OpenAgent architecture as built (audit 2026-12-17)

Reference record of the working tree inspected for the Freehand integration audit. Every statement below was read from source or measured by a command in this session. Historical reports are treated as claims to verify, not facts.

> **Post-015A correction (2026-12-17).** Sections 3 and 4 record the pre-015A snapshot. Current state: the model/tool loop moved unchanged into `apps/sidecar/src/agent/engine.ts` behind an internal execution contract injected once in `server.ts`; `AgentRunManager` owns only run lifecycle, tools declare capability metadata and the gate no longer exempts an argument named `tool`. No other route, SSE or schema behavior changed.
>
> **Post-015C correction (2026-12-17).** `POST /v1/chat/stream`, `handleChatStreamRoute`, `createSseResponseStream`, `parseChatStreamPayload` and the stale `ChatStreamPayload` naming are removed; tests now run against `/v1/agent/run` and an authenticated request to the removed route returns 404. `formatSseFrame` and `normalizeSseError` remain for the agent runtime. Contracts list no Chat route and no legacy unused error codes.
>
> **Post-016C correction (2026-12-17).** `apps/sidecar/src/permissions/index.ts` (`createApprovalGate`, `permissionPolicy`) is wired into run composition (`AgentRunManager`/`server.ts`) and consulted by `validateAndExecuteToolCall` for sandbox-capability tools before execution. `LifecycleStore` is at `user_version = 2` with `approvals.version`, one-shot `consumeApproval` and exact-action `approval_rules` (session/workspace scope with expiry). Approved requests are bound to run, tool, canonical arguments and tool version; pending approvals cancel on abort. `/v1/agent/run` emits `approval-requested`; the native desktop shows an official GPUI Kit `Dialog` with Approve once / Approve for session / Deny. `layers.json` sets `permissionEnginePresent: true` and `requiredBeforeRealTools: ["workspace-runtime"]`; `realToolsEnabled` stays false.
>
> **Post-016A correction (2026-12-17).** `SandboxManager` is wired into run composition through `server.ts` and `AgentRunManager`; configured runs provision a host-owned writable working copy over a verified baseline snapshot with diff inspection and approved-digest apply. `PINNED_TOOLCHAIN_IMAGE` pins the Debian toolchain image from `sandbox/toolchain.Dockerfile`. `layers.json` sets `sandboxIntegrated: true`; `realToolsEnabled` and `permissionEnginePresent` stay false until 016C. There is still no Bash tool.

## 1. Checkout state

| Item | Value |
| --- | --- |
| Branch | `feature/freehand-integration` |
| HEAD | `eeb0bff99c90a6839d82fa735a9b5537ee22fec7ae5d43149e1432e1ced96fcf` |
| Working tree | Uncommitted. 181 entries in `git status --porcelain` before this documentation pass: 110 tracked files modified or deleted, plus untracked new directories (`apps/sidecar/src/{agent,documents,web,http,sandbox,sessions,storage}`, new Rust modules, `integrations/hound`, `docs/web-intelligence`, `docs/gpui-migration/phase-10` and `phase-11`). |
| Diff shape | `git diff --stat HEAD` reports 2,694 insertions and 20,608 deletions across 110 files. Most deletions are files moved into domain folders (for example `agent-runtime.ts` moved to `agent/runtime.ts`, `lifecycle-store.ts` to `sessions/store.ts`). |
| Upstream Freehand | Git submodule `third_party/freehand` pinned at `67a968330f376e5b3791e2778caf27cd908c5781`, version `freehand-ai 0.1.5`, MIT. |
| Scratch files | Removed in P-01 cleanup (`apps/sidecar/.tmp-live-admin.ts`, `.tmp-probe-mcp.ts`, `.tmp-probe-retry.ts`, `.tmp-probe-shot.ts`, `.tmp-hound-admin.log`); reviewed work committed on `feature/freehand-integration`. |

## 2. Layers

| Layer | Path | Role | Size |
| --- | --- | --- | --- |
| AI SDK | `packages/ai` | Schema-first `@openagent/ai`, Effect internals behind a Promise root, Bifrost provider (`x-bf-vk`). No UI or platform imports. | n/a |
| Backend | `apps/sidecar` | Bun HTTP/SSE server on `127.0.0.1:0`. Owns runs, tools, sessions store, provider connections, egress guard, Hound web tools, documents, sandbox code. | 18,475 lines of TypeScript in `src` |
| Desktop | `apps/desktop/native` | Rust + GPUI Kit (`gpui-kit = "=1.0.0"`) sole desktop since Phase 9. No web files. | 22,090 lines of Rust in `src` |

Dependency gate: `scripts/architecture/check.ts` with `docs/architecture/{layers,ownership,contracts}.json`. Rules include `ARCH-HARNESS-PRODUCTION-ISOLATION` (forbids `main.ts`, `server.ts`, `agent/runtime.ts`, `agent/routes.ts` from importing `harness/freehand`), `ARCH-TOOL-AUTHORITY`, `ARCH-SANDBOX-AUTHORITY`, `ARCH-READINESS-REAL-TOOL`, and `ARCH-NATIVE-COMPONENT-POLICY`.

## 3. Sidecar composition

`apps/sidecar/src/server.ts` is the composition root. `createSidecarApp` enforces Origin allowlist, bearer token with `timingSafeEqual`, and dispatches in this order:

| Order | Domain | Routes | Owner files |
| --- | --- | --- | --- |
| 1 | Health | `GET /health` | `server.ts` |
| 2 | Web capability status | `GET /v1/web/capabilities` | `web/capabilities.ts` |
| 3 | Documents | `POST /v1/documents/extract` | `documents/routes.ts`, `documents/extract.ts` |
| 4 | Web admin | `/v1/web/cache/clear`, `/v1/web/screenshot`, `/v1/web/version` | `web/admin.ts` |
| 5 | Sessions, runs, checkpoints, approvals | `/v1/sessions`, `/v1/sessions/:id/{draft,state,events,checkpoints}`, `/v1/runs`, `/v1/runs/:id/{interrupt,recover}`, `/v1/checkpoints/:id`, `/v1/approvals`, `/v1/approvals/:id/decisions` | `sessions/routes.ts`, `sessions/store.ts` |
| 6 | Agent | `POST /v1/agent/run`, `POST /v1/agent/runs/:id/cancel` | `agent/routes.ts`, `agent/runtime.ts`, `agent/tools.ts` |
| 7 | Gateway | `GET /v1/providers/catalog`, `/v1/provider-connections` CRUD, models, refresh, rotate, recover, delete | `gateway/routes.ts`, `gateway/catalog.ts`, `gateway/connections/*`, `gateway/bifrost/*`, `gateway/egress-guard.ts` |

`startSidecarServer` wires:

- `LifecycleStore` on `<dataDir>/lifecycle/lifecycle.sqlite` (schema `user_version = 1`: `sessions`, `runs`, `messages`, `tool_executions`, `checkpoints`, `approvals`, `events`), approval HMAC key on disk, ACL-protected directory.
- `AgentRunManager` with one `AgentToolRegistry`.
- When Bifrost management env is present: `SqliteConnectionStore` on the same database, `ProviderConnectionService`, and the loopback HTTP CONNECT `EgressGuard` with a per-launch Basic credential.
- When Hound env is present: Hound MCP registration through Bifrost (virtual key + explicit tool allowlist), `web_search`, `web_fetch`, `web_crawl` tools registered into the same `AgentToolRegistry`.

Contracts: `docs/architecture/contracts.json` lists the mounted routes including the web and document routes. After 015C it no longer lists `POST /v1/chat/stream`, and the legacy unused error codes (`PLUGIN_NOT_FOUND`, `AUTH_FLOW_NOT_FOUND`, OAuth and device-flow codes) are removed.

## 4. Agent execution path as built

`AgentRunManager` (`apps/sidecar/src/agent/runtime.ts`) is still the TypeScript loop over `@openagent/ai` `client.stream()`:

1. `POST /v1/agent/run` parses payload, rejects `provider` or `baseURL` overrides, resolves a `connectionId` + `model` credential through `ProviderConnectionService.resolveCredential`, and builds a Bifrost SDK model.
2. `startRun` enforces `maxTurns` (default 8, cap 20) and `maxDurationMs` (default 60 s, cap 300 s). When `LifecycleStore` is present, a session row is created if `sessionId` is absent, then run, messages, tool executions, checkpoints and terminal status are written.
3. Per turn it streams model events, emits them as SSE with `runId` and `turn`, records a checkpoint, then executes tool calls through `validateAndExecuteToolCall` and emits `tool-result`. SSE event types: `run-start`, `turn-start`, model events, `turn-finish`, `tool-result`, `run-finish`. Terminal statuses: `completed`, `max_turns`, `timeout`, `cancelled`, `error`.
4. Cancellation: `POST /v1/agent/runs/:id/cancel`, client disconnect, or duration timeout abort the `AbortController`; a single `run-finish` is emitted.

Registered tools (non-test): only `web_search`, `web_fetch`, `web_crawl` when Hound is provisioned. `fixture_echo` is test-only behind `enableFixtureTools`. There is no Bash tool, no file tool, no Git tool. `layers.json` now declares `readiness.realToolsEnabled: false`, `sandboxIntegrated: true`, `permissionEnginePresent: true`; `requiredBeforeRealTools` lists `workspace-runtime`. `validateAndExecuteToolCall` consults the run-composition permission gate before executing any sandbox-capability tool; an approved request is consumed once and pending approvals cancel on abort. Configured runs provision a run sandbox through `AgentRunManager`; without sandbox configuration a run has no sandbox.

Obsolete Chat pipeline state after 015C:

- The desktop mode split is gone. `apps/desktop/native/tests/chat_ui.rs` asserts `mode-chat` and `mode-agent` controls do not render. Every desktop send uses `/v1/agent/run`.
- `POST /v1/chat/stream`, `handleChatStreamRoute`, `http/sse.ts:createSseResponseStream` and `parseChatStreamPayload` are removed. `formatSseFrame` and `normalizeSseError` remain shared SSE primitives for the agent runtime.
- `agent/request.ts` uses agent naming (`AgentInputMessage`, `AgentRunPayload`) and no longer exports a Chat payload parser.
- Route tests migrated to `/v1/agent/run` with canonical `turn-finish` and `run-finish` assertions; an authenticated request to the removed route returns 404.
- `docs/architecture/contracts.json` no longer lists the route or the legacy unused error codes.
- The native sidebar still uses the visible label `Chat` for the conversation entry (`features/workspace/sidebar.rs`). This is a label, not a mode or second pipeline, and belongs to the desktop slice.

AI SDK consumers in the sidecar today (value imports): `server.ts` (`AI.make`), `agent/runtime.ts` (`Message` and stream types), `agent/model.ts` (`Secret`, `bifrost`), `agent/request.ts` (`Message`), `agent/tools.ts` (tool schema types), `http/sse.ts` (`AIError`), `gateway/bifrost/client.ts` and `harness/freehand/inference-bridge.ts` (`Secret`). Type-only imports exist in several contracts and the Hound adapter. `packages/ai` public entries stay stable while the migration engine uses them. A consumer audit after the Freehand cutover decides what remains.

Unwired subsystems:

| Subsystem | Code | Consumer |
| --- | --- | --- |
| Docker sandbox | `sandbox/{backend,manager,docker,snapshot,working-copy}.ts` | Wired into `AgentRunManager` and `server.ts` in 016A when sandbox configuration is present. No tool executes commands in it yet; Bash tool bridge is 016B. |
| Approvals | `LifecycleStore.requestApproval/decideApproval/validateApproval`, routes in `sessions/routes.ts` | No code creates an approval request. `grep` for approval creation outside store and routes returns nothing. |
| Checkpoint restore | `LifecycleStore.recover`, checkpoint routes | No desktop or runtime caller restores workspace files; checkpoints are recorded data only. |
| Lifetime sessions | `/v1/sessions`, `/v1/runs`, `/v1/sessions/:id/events` | Desktop never calls them. Desktop sends its own transcript as `messages` and no `sessionId`. |
| Freehand harness | `harness/freehand/*` | None. No file outside the folder imports it; `ARCH-HARNESS-PRODUCTION-ISOLATION` forbids it. |

## 5. Freehand harness code present

`apps/sidecar/src/harness/freehand/` (~5,000 lines) is self-contained and tested offline through `index.ts`:

| Module | Responsibility | Test file | Count |
| --- | --- | --- | --- |
| `process.ts`, `process-contracts.ts` | Trusted executable pins, WSL2 launch of `integrations/freehand/worker.py`, lease and single-owner lock, filtered environment, redacted stderr ring, handshake, teardown, state machine | `test/harness/freehand-process.test.ts` | 7 |
| `acp-client.ts`, `acp-contracts.ts`, `acp-schemas.ts` | Newline-delimited JSON-RPC 2.0, 16 MiB frame cap, request correlation, `initialize`, `session/new`, `session/load`, `session/prompt`, `session/cancel`, `session/update` variants, bounded notification queue | `test/harness/freehand-acp.test.ts` | 5 |
| `inference-bridge.ts` | Loopback inference server with per-worker grant bearer and host session binding, `timingSafeEqual`, body validation, model pinning, `x-bf-vk` injection from `resolveCredential`, SSE passthrough, run ledger, pricing snapshot, retries and watchdog, WSL relay adapter routing `/chat/completions` and `/openagent/tool/*` | `test/harness/freehand-inference-bridge.test.ts` | 6 |
| `tool-bridge.ts` | Per-run loopback host tool bridge (016B): bearer plus session auth, fail-closed Bash through the default-deny approval seam and `SandboxManager.executeInRun`, timeout clamp, middle-truncated output with bounded artifacts, Hound web tools through `validateAndExecuteToolCall` | `test/harness/freehand-tool-bridge.test.ts` | 16 |
| `context-sync.ts` | 017 host policy and translation: validated compaction settings (off by default) and startup record override, cumulative meter snapshot merge with unknown fields absent, `Usage` mapping including cost/native metadata | `test/harness/freehand-context-sync.test.ts` | 8 |

Python side:

- `integrations/freehand/worker.py`: reads a 4-byte length-prefixed startup record, sanitizes environment (strips provider keys, `BIFROST_*`, `DOCKER_*`, proxies), replaces `Agent.tool_bash` with a guard that forwards only to the configured loopback `tool_bridge.py` and otherwise raises `TOOL_DISABLED`, pins `Chat.send` to `openai-chat` + exact relay origin + pinned model + grant env var, denies `Responses.send` and `Anthropic.send`, rejects `mcpServers` in `session/open`, runs a self-check, then calls `freehand.acp.run(overrides=...)`.
- `integrations/freehand/tool_bridge.py`: stdlib-only fail-closed loopback HTTP client for the host tool bridge; validates arguments and the trusted endpoint/token, formats bounded bash results, and never imports `subprocess` or executes locally.
- `apps/sidecar/src/sessions/workspace-snapshots.ts`: host-owned bounded no-symlink workspace snapshot store used by 018 conversation-and-code rewind; captures pre/post run pairs, previews changes, requires `confirm=true` for overlapping edits, restores removed/modified files, preserves unrelated edits and stores a prefixed recovery snapshot.
- `integrations/freehand/context_bridge.py`: stdlib-only 017 bridge that validates and applies the host compaction override, hooks `Agent.observe`/`Agent.journal` and `Conversation.__init__`, and forwards bounded `openagent_context_edited`, `openagent_compaction_start`, `openagent_compaction_finish` and `openagent_usage` updates over the active ACP conversation (no archive or host paths, updates dropped while no conversation is active).
- `integrations/freehand/session_extensions.py`: stdlib-only 019 ACP session extension hook for `openagent/session/configure`, `openagent/session/steer`, `openagent/session/queue_edit` and `openagent/session/queue_withdraw`; validates configure fields, enforces startup-record model/connection pins, delegates steering/queue edits only during an active turn and bounds text/error lengths.
- `apps/sidecar/src/skills/index.ts`: host-owned Agent Skills catalog that reads bounded regular `SKILL.md` files from the user skills root and project `.agents/skills`/`.freehand/skills`, rejects symlinks/path escapes, resolves duplicate names deterministically, performs validated user-skill CRUD, and binds project-skill model eligibility to a content digest trust row in `LifecycleStore` v4; `skills/routes.ts` exposes `/v1/skills` CRUD and `/v1/skills/trust` with relative paths only.
- `apps/sidecar/src/sessions/store.ts` v4: adds `queued_messages` (steer/queue mode, queued/delivered/withdrawn state, session cascade) and `skill_trust` tables; `sessions/routes.ts` exposes `GET/POST/DELETE /v1/sessions/:sessionId/queue`.
- `apps/sidecar/src/workspace/files.ts`: root-confined workspace file panel service (bounded tree, text/line/image/PDF/binary previews, name/content search; rejects traversal, absolute paths, symlink/junction components and `.git`); `workspace/git.ts`: fixed-argv Git service with path/branch validation, sanitized env and no force push; `workspace/diff.ts` + `workspace/changes.ts`: changes list, unified/side-by-side diff parser and digest-bound conflict-safe single-file revert; `workspace/routes.ts` exposes `/v1/workspace/files/*`, `/v1/workspace/git/*` and `/v1/workspace/changes*` with fail-closed write approval; `workspace/report.ts` + `workspace/reports-routes.ts` provide secret-redacted Markdown/HTML session export, per-model usage statistics (unknown distinct from measured zero) and diagnostics counts with `/v1/sessions/:sessionId/export`, `/v1/stats/usage` and `/v1/diagnostics`. `workspace/preview.ts` runs an isolated localhost preview origin with random port-bound tickets, credential/cookie stripping, CSP headers and redirect guards, exposed via `POST /v1/preview/tickets`. `terminal/index.ts` + `terminal/routes.ts` provide backend-agnostic terminal tabs with workspace-confined cwd, bounded scrollback, resize/input/paste/interrupt/restart/exit status and private-by-default explicit output sharing via `/v1/terminals/*` (native PTY adapter injected). `workspace/activity.ts` + `workspace/activity-routes.ts` provide a persisted activity feed and unread state (`GET /v1/activity`, `POST /v1/activity/read`) recorded by run/approval/trash transitions in `LifecycleStore` v8. `workspace/doctor.ts` provides redacted prerequisite checks (`GET /v1/doctor`) for runtime, database schema, data-dir access, git, docker and sandbox configuration using fixed-argv probes. `workspace/comments.ts` + `workspace/comments-routes.ts` provide workspace-scoped inline review comments persisted in `LifecycleStore` v7. `workspace/apply.ts` provides an approval-gated HTTP seam (`/v1/runs/:runId/workspace/changes*`) to inspect and apply sandbox working-copy diffs only when the reviewed digest still matches. `workspace/manager.ts` + `workspace/manager-routes.ts` provide recent workspaces, explicit trust/pin, project groups, owner-bound active locks, bounded storage stats and user-owned project scripts backed by `LifecycleStore` v6, with an injected approval-gated runner seam for script execution.
- `integrations/freehand/loopback_relay.py` (418 lines): stdio-piped local relay for WSL2 NAT mode so the worker reaches Windows `127.0.0.1` bridge ports without binding `0.0.0.0`.
- `integrations/freehand/test_loopback_relay.py` (3 tests, WSL2 only).

The harness therefore delivers worker supervision, ACP transport, a private inference bridge, the offline 015B engine adapter and the 016B host tool bridge with its worker client. It does not deliver prompt injection, transcript synchronization, usage events, session mapping, the 016C approval engine/desktop dialog or production wiring.

## 6. Desktop native architecture

`apps/desktop/native/src` follows `main.rs -> app.rs -> features/* -> {transport, platform} -> contracts`:

| Module | Responsibility |
| --- | --- |
| `contracts/` | Sidecar payload shapes, typed errors, document attachment format. |
| `transport/` | Authenticated loopback HTTP/SSE client, SSE frame parser, stale-401 retry once. |
| `platform/host.rs` | Host runtime composition. |
| `platform/sidecar.rs` | Supervised Bun sidecar, unbuffered bundle, ready handshake, restart, shutdown. |
| `platform/gateway.rs`, `gateway/` | Managed Bifrost v2.6.0 Docker container: pinned artifact manifest and hash, ownership labels, keychain bootstrap credentials, bounded HTTP probes, readiness and inference probe, crash recovery, manual restart. |
| `platform/hound.rs` | Managed Hound 12.4.1 MCP runtime resolution, manifest validation including profiles, isolated env, loopback launch, taskkill tree shutdown. |
| `platform/secrets/` | Keychain (`dev.openagent.desktop`), loopback vault bridge with rotating per-spawn token, vault server. |
| `platform/preferences.rs` | Appearance, text zoom, reduced motion, provider aliases. |
| `platform/browser.rs` | HTTPS-only external URL opener. |
| `features/chat/` | `session.rs` owns draft, transcript, target resolution, cancellation; `presentation.rs`, `turn.rs`, `activity.rs`, `sources.rs`, `markdown.rs` derive and render; `chat_view.rs` composes the surface. One pending local document attachment. No image attachment surface. |
| `features/providers/` | Provider catalog, connection lifecycle UI, aliases, custom provider form, model picker data. |
| `features/workspace/` | Shell, shortcuts, sidebar, Settings pages (General, Providers, Connections, Web, Shortcuts), runtime readiness, accessibility contrast patch. |

Desktop sidecar endpoints observed in source: `/v1/providers/catalog`, `/v1/provider-connections*`, `/v1/web/capabilities`, `/v1/documents/extract`, `/v1/agent/run`, `/v1/agent/runs/:id/cancel`. The conversation always uses `/v1/agent/run` (mode selector removed in the "unified conversation lifecycle" change). `/v1/chat/stream` remains in the sidecar with no desktop consumer.

## 7. Verification measured in this session

Commands run on this working tree, Windows host, Bun 1.4.4, cargo 1.100.1:

| Command | Result |
| --- | --- |
| `bun run typecheck` | Exit 0 |
| `bun run lint` (lint + skills + architecture) | Exit 0. 169 TS files, 811 edges, `fatal=0`, `advisory=2` (pre-existing `packages/ai` cycles). Skills: 46 skills, 8 custom, 47 guides, 8 licenses, violations 0. |
| `bun test --timeout 60000 apps/sidecar/test` | 256 pass, 10 skip, 0 fail, 1,660 expects, 35 files, 20.07 s |
| `bun test packages/ai/test` | 84 pass, 1 skip, 1 fail. The failure is the live Bifrost tool-calling test in `bifrost-tools.test.ts`: HTTP 404 (`Not found`) for model `tokenrouter/deepseek/deepseek-v4.1-flash-1017-free` against the locally running Bifrost at `localhost:8080`. Root `.env` supplies the live variables, so this test is not skipped. |
| `bun test scripts/architecture/architecture.test.ts` | 16 pass, 72 expects |
| `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked -j 2` | 197 pass, 0 fail, 1 ignored (Docker-only `gateway_container` live test) |

Skipped tests in the sidecar run: 4 live Bifrost suites (no live opt-in flags), 1 live Hound suite, 5 opt-in WSL2 Freehand checks (`P WSL2 worker lifecycle`, `A WSL2 local session`, `NAT WSL2 real Freehand`, `E pinned worker containment`, `E pinned worker failure bounds`). The only WSL2 distro visible from this host is `kiri` (version 2). The Ubuntu distro referenced by `integrations/freehand/README.md` and `VERSION` was not present when checked, so the 014 live gate could not be reproduced in this session.

Not run in this session: `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, live Bifrost acceptance and SSRF suites, live Docker gateway container test, GPUI real-window UIA rehearsals. Those results appear in earlier reports (`docs/gpui-migration/phase-*.md`, `docs/bifrost-integration-status.md`) and remain unverified here.

## 8. Target execution ownership (agent-only decision)

| Responsibility | Owner | Notes |
| --- | --- | --- |
| Agent reasoning and execution orchestration | Freehand | Sole authoritative production loop |
| Model request sequencing and agent prompt construction | Freehand | Prompt adapter supplies real capabilities and transcript path only |
| Tool-call decisions and model-facing context | Freehand | Model requests actions, never permissions |
| Editable transcript, compaction, agent retries, steering | Freehand | Transcript edits validated and synced by host adapter |
| Application run lifecycle, run identity, budgets, terminal state | OpenAgent sidecar | `AgentRunManager`; one internal execution contract |
| Provider connections, credentials, Bifrost routing, model authorization | OpenAgent sidecar and native vault | Bifrost is the only gateway; bridge pins connection and model |
| Permission decisions, approval integrity, sandbox and workspace isolation | OpenAgent sidecar | Host-enforced. No prompt or hook is a security control |
| Command execution and validated results | OpenAgent sandbox via tool bridge | Native Python shell disabled in wrapper |
| Host tools `web_search`, `web_fetch`, `web_crawl` | OpenAgent Hound integration | Exposed to the harness only through the host-authorized tool boundary. No second TypeScript loop |
| Durable application history and persistence | OpenAgent SQLite | User-visible history never model-editable |
| Native desktop presentation | OpenAgent GPUI Kit | Unified prompt, no mode selection, no Freehand branding or feature surface |

No user-selectable harness, mode selector or Freehand activation flag exists. The TypeScript SDK loop is a temporary migration and regression seam inside the execution contract. It is removed after Freehand passes the rollout gates and no consumers remain.

## 9. Drift and hygiene findings

1. `docs/freehand/feature-parity.md`, `docs/freehand/implementation-roadmap.md`, `docs/freehand/baseline-5.0.md` and `specs/014-*` describe the tree before the domain-folder refactor, before Hound web tools, documents, the unified conversation lifecycle, and the GPUI desktop redesign. Path names in those documents are stale (`agent-runtime.ts`, `connection-routes.ts`, `model-resolver.ts`, `apps/desktop/src`).
2. `docs/architecture/ownership.json` marks `freehand-*` entries `implemented`, but the harness is disconnected from the run path. `permission-decisions` is `implemented` after 016C; `workspace-runtime` remains `deferred`; `sandbox-execution` is `implemented` and wired after 016A.
3. Corrected in 015A: `ARCH-READINESS-REAL-TOOL` resolves declared tool capability metadata structurally and no longer exempts an argument named `tool`.
4. Corrected in 016A: `apps/sidecar/src/sandbox/docker.ts` is imported by `sandbox/manager.ts`, and `SandboxManager` is wired into run composition through `server.ts` and `AgentRunManager`.
5. `packages/ai/test` is not green on this machine while the root `.env` points live tests at the running Bifrost and the model is missing there.
6. The desktop keeps chat sessions in memory and has no session restore. `/v1/sessions` and run history are durable in the sidecar but unreadable from the product.


Desktop native transport consumes the activity feed (`fetch_activity`/`mark_activity_read`) workspace manager (`fetch_workspaces`/`open_workspace`/`set_workspace_trust`/`set_workspace_pinned`/`fetch_workspace_storage`), workspace groups (`/v1/workspace-groups*`) project scripts (`/v1/workspaces/{id}/scripts*`), file tree/search, Git status/log/branches changes list/diff/revert, terminals and preview tickets with bounded validation; desktop UI panels for these remain pending.
