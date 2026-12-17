# Current OpenAgent architecture as built (audit 2026-12-17)

Reference record of the working tree inspected for the Freehand integration audit. Every statement below was read from source or measured by a command in this session. Historical reports are treated as claims to verify, not facts.

## 1. Checkout state

| Item | Value |
| --- | --- |
| Branch | `feature/freehand-integration` |
| HEAD | `eeb0bff99c90a6839d82fa735a9b5537ee22fec7ae5d43149e1432e1ced96fcf` |
| Working tree | Uncommitted. 181 entries in `git status --porcelain`: 110 tracked files modified or deleted, plus untracked new directories (`apps/sidecar/src/{agent,documents,web,http,sandbox,sessions,storage}`, new Rust modules, `integrations/hound`, `docs/web-intelligence`, `docs/gpui-migration/phase-10` and `phase-11`). |
| Diff shape | `git diff --stat HEAD` reports 2,694 insertions and 20,608 deletions across 110 files. Most deletions are files moved into domain folders (for example `agent-runtime.ts` moved to `agent/runtime.ts`, `lifecycle-store.ts` to `sessions/store.ts`). |
| Upstream Freehand | Git submodule `third_party/freehand` pinned at `67a968330f376e5b3791e2778caf27cd908c5781`, version `freehand-ai 0.1.5`, MIT. |
| Scratch files | `apps/sidecar/.tmp-live-admin.ts`, `.tmp-probe-mcp.ts`, `.tmp-probe-retry.ts`, `.tmp-probe-shot.ts`, `.tmp-hound-admin.log` are untracked leftovers at the sidecar root. |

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
| 5 | Chat | `POST /v1/chat/stream` | `http/sse.ts`, `agent/request.ts`, `agent/model.ts` |
| 6 | Sessions, runs, checkpoints, approvals | `/v1/sessions`, `/v1/sessions/:id/{draft,state,events,checkpoints}`, `/v1/runs`, `/v1/runs/:id/{interrupt,recover}`, `/v1/checkpoints/:id`, `/v1/approvals`, `/v1/approvals/:id/decisions` | `sessions/routes.ts`, `sessions/store.ts` |
| 7 | Agent | `POST /v1/agent/run`, `POST /v1/agent/runs/:id/cancel` | `agent/routes.ts`, `agent/runtime.ts`, `agent/tools.ts` |
| 8 | Gateway | `GET /v1/providers/catalog`, `/v1/provider-connections` CRUD, models, refresh, rotate, recover, delete | `gateway/routes.ts`, `gateway/catalog.ts`, `gateway/connections/*`, `gateway/bifrost/*`, `gateway/egress-guard.ts` |

`startSidecarServer` wires:

- `LifecycleStore` on `<dataDir>/lifecycle/lifecycle.sqlite` (schema `user_version = 1`: `sessions`, `runs`, `messages`, `tool_executions`, `checkpoints`, `approvals`, `events`), approval HMAC key on disk, ACL-protected directory.
- `AgentRunManager` with one `AgentToolRegistry`.
- When Bifrost management env is present: `SqliteConnectionStore` on the same database, `ProviderConnectionService`, and the loopback HTTP CONNECT `EgressGuard` with a per-launch Basic credential.
- When Hound env is present: Hound MCP registration through Bifrost (virtual key + explicit tool allowlist), `web_search`, `web_fetch`, `web_crawl` tools registered into the same `AgentToolRegistry`.

Contracts drift: `docs/architecture/contracts.json` lists 31 routes. It does not list `/v1/web/capabilities`, the three `/v1/web/*` admin routes, or `/v1/documents/extract`. `errorCodes` still carries legacy entries (`PLUGIN_NOT_FOUND`, `AUTH_FLOW_NOT_FOUND`, OAuth and device-flow codes) for routes that no longer exist.

## 4. Agent execution path as built

`AgentRunManager` (`apps/sidecar/src/agent/runtime.ts`) is still the TypeScript loop over `@openagent/ai` `client.stream()`:

1. `POST /v1/agent/run` parses payload, rejects `provider` or `baseURL` overrides, resolves a `connectionId` + `model` credential through `ProviderConnectionService.resolveCredential`, and builds a Bifrost SDK model.
2. `startRun` enforces `maxTurns` (default 8, cap 20) and `maxDurationMs` (default 60 s, cap 300 s). When `LifecycleStore` is present, a session row is created if `sessionId` is absent, then run, messages, tool executions, checkpoints and terminal status are written.
3. Per turn it streams model events, emits them as SSE with `runId` and `turn`, records a checkpoint, then executes tool calls through `validateAndExecuteToolCall` and emits `tool-result`. SSE event types: `run-start`, `turn-start`, model events, `turn-finish`, `tool-result`, `run-finish`. Terminal statuses: `completed`, `max_turns`, `timeout`, `cancelled`, `error`.
4. Cancellation: `POST /v1/agent/runs/:id/cancel`, client disconnect, or duration timeout abort the `AbortController`; a single `run-finish` is emitted.

Registered tools (non-test): only `web_search`, `web_fetch`, `web_crawl` when Hound is provisioned. `fixture_echo` is test-only behind `enableFixtureTools`. There is no Bash tool, no file tool, no Git tool. Real tool registration passes `ARCH-READINESS-REAL-TOOL` only because the gate exempts a registration whose argument text is `tool`; `layers.json` still declares `readiness.realToolsEnabled: false`, `sandboxIntegrated: false`, `permissionEnginePresent: false`.

Unwired subsystems:

| Subsystem | Code | Consumer |
| --- | --- | --- |
| Docker sandbox | `sandbox/{backend,manager,docker,snapshot}.ts` | None outside `sandbox/` and its tests. `agent/runtime.ts` and `server.ts` never import `SandboxManager`. |
| Approvals | `LifecycleStore.requestApproval/decideApproval/validateApproval`, routes in `sessions/routes.ts` | No code creates an approval request. `grep` for approval creation outside store and routes returns nothing. |
| Checkpoint restore | `LifecycleStore.recover`, checkpoint routes | No desktop or runtime caller restores workspace files; checkpoints are recorded data only. |
| Lifetime sessions | `/v1/sessions`, `/v1/runs`, `/v1/sessions/:id/events` | Desktop never calls them. Desktop sends its own transcript as `messages` and no `sessionId`. |
| Freehand harness | `harness/freehand/*` | None. No file outside the folder imports it; `ARCH-HARNESS-PRODUCTION-ISOLATION` forbids it. |

## 5. Freehand harness code present

`apps/sidecar/src/harness/freehand/` (4,700 lines) is self-contained and tested offline through `index.ts`:

| Module | Responsibility | Test file | Count |
| --- | --- | --- | --- |
| `process.ts`, `process-contracts.ts` | Trusted executable pins, WSL2 launch of `integrations/freehand/worker.py`, lease and single-owner lock, filtered environment, redacted stderr ring, handshake, teardown, state machine | `test/harness/freehand-process.test.ts` | 7 |
| `acp-client.ts`, `acp-contracts.ts`, `acp-schemas.ts` | Newline-delimited JSON-RPC 2.0, 16 MiB frame cap, request correlation, `initialize`, `session/new`, `session/load`, `session/prompt`, `session/cancel`, `session/update` variants, bounded notification queue | `test/harness/freehand-acp.test.ts` | 5 |
| `inference-bridge.ts` | Loopback inference server with per-worker grant bearer and host session binding, `timingSafeEqual`, body validation, model pinning, `x-bf-vk` injection from `resolveCredential`, SSE passthrough, run ledger, pricing snapshot, retries and watchdog, WSL relay adapter | `test/harness/freehand-inference-bridge.test.ts` | 6 |

Python side:

- `integrations/freehand/worker.py` (321 lines): reads a 4-byte length-prefixed startup record, sanitizes environment (strips provider keys, `BIFROST_*`, `DOCKER_*`, proxies), replaces `Agent.tool_bash` with a fail-closed raise (`TOOL_DISABLED`), pins `Chat.send` to `openai-chat` + exact relay origin + pinned model + grant env var, denies `Responses.send` and `Anthropic.send`, rejects `mcpServers` in `session/open`, runs a self-check, then calls `freehand.acp.run(overrides=...)`.
- `integrations/freehand/loopback_relay.py` (418 lines): stdio-piped local relay for WSL2 NAT mode so the worker reaches Windows `127.0.0.1` bridge ports without binding `0.0.0.0`.
- `integrations/freehand/test_loopback_relay.py` (3 tests, WSL2 only).

The harness therefore delivers worker supervision, ACP transport and a private inference bridge. It does not deliver an agent engine adapter, prompt injection, Bash tool bridge, transcript synchronization, usage events, session mapping or UI.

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

## 8. Drift and hygiene findings

1. `docs/freehand/feature-parity.md`, `docs/freehand/implementation-roadmap.md`, `docs/freehand/baseline-5.0.md` and `specs/014-*` describe the tree before the domain-folder refactor, before Hound web tools, documents, the unified conversation lifecycle, and the GPUI desktop redesign. Path names in those documents are stale (`agent-runtime.ts`, `connection-routes.ts`, `model-resolver.ts`, `apps/desktop/src`).
2. `docs/architecture/ownership.json` marks `freehand-*` entries `implemented`, but the harness is disconnected from the run path. `permission-decisions` and `workspace-runtime` remain `deferred`, which matches the code.
3. `ARCH-READINESS-REAL-TOOL` exempts a tool registration whose argument text is `tool`, and Hound web tools are registered through `for (const tool of webTools) registry.register(tool)`. Network-only tools therefore register while `realToolsEnabled` is false and without sandbox wiring.
4. `apps/sidecar/src/sandbox/docker.ts` (1,788 lines) and the rest of `sandbox/` have no production importer. Sandbox tests exercise the module directly.
5. `packages/ai/test` is not green on this machine while the root `.env` points live tests at the running Bifrost and the model is missing there.
6. The desktop keeps chat sessions in memory and has no session restore. `/v1/sessions` and run history are durable in the sidecar but unreadable from the product.
