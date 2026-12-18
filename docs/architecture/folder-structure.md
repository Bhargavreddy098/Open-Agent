# Repository folder structure

OpenAgent is three layers with a one-way dependency between them.

```
apps/desktop/native (frontend, Rust + GPUI Kit) ──HTTP/SSE loopback──▶ apps/sidecar (backend, Bun)
                                                                              │
                                                                              ▼
                                                                      packages/ai (AI SDK)
```

- **Frontend** `apps/desktop/native`: the only desktop application. It never imports `apps/sidecar` or `packages/ai`; it talks to the sidecar over authenticated loopback HTTP/SSE.
- **Backend** `apps/sidecar`: the Bun runtime. It consumes `@openagent/ai` public entries only, never `@openagent/ai/internal`.
- **SDK** `packages/ai`: UI-agnostic, schema-first AI SDK with zero workspace dependencies.

`bun run check:arch` (`scripts/architecture/`) enforces these boundaries, and `docs/architecture/{layers,ownership,contracts}.json` declare the layers, owners, and HTTP/SSE contracts the gate checks.

## Organizing rules

1. **Backend is sliced by domain, not by technical layer.** Each folder under `apps/sidecar/src/` owns its HTTP handler, its logic, its schemas, and nothing outside its domain lives there. There is no global `services/`, `models/`, or `routes/` folder.
2. **A file never repeats its folder name.** `agent/runtime.ts`, not `agent/agent-runtime.ts`. Import paths read as `sessions/store.ts`, `sandbox/manager.ts`, `gateway/connections/service.ts`.
3. **Only two files live at the backend source root.** `main.ts` is the process entry, `server.ts` is the composition root that wires services and dispatches requests. Everything else is in a domain folder.
4. **Frontend is a downward capability stack.** `main.rs → app.rs → features/* → {transport, platform} → contracts`. A module may use the layers below it and nothing above or beside it.
5. **A feature owns one folder with one surface.** `features/<name>/mod.rs` declares what the feature exposes; its other files are private to the feature and are split by responsibility, not by size.
6. **Tests mirror the source tree.** A test file's folder names the source folder it covers, so `test/gateway/` is the gateway suite and `test/sessions/` is the durable-state suite.
7. **Assets live by kind.** `assets/icons/` for UI icons, `assets/brand/` for the OpenAgent mark, `assets/providers/` for provider logos. Virtual asset paths match their folder (`brand/openagent-mark.svg` is embedded from `assets/brand/`).

## Top level

```
Open-Agent-main/
├── apps/
│   ├── desktop/native/       Native desktop crate (Cargo.toml, src/, assets/, tests/)
│   └── sidecar/              Bun backend (src/, test/)
├── packages/
│   └── ai/                   @openagent/ai SDK (src/, test/, dist/)
├── integrations/
│   ├── freehand/             Opt-in Freehand worker, fail-closed tool bridge client and loopback relay
│   └── hound/                Pinned Hound web-intelligence runtime manifest
├── scripts/
│   ├── architecture/         Layer, ownership, and contract gate
│   ├── skills/               Skill integrity gate
│   ├── lint.ts               TypeScript house-style rules
│   └── package-native-windows.ts  Release packaging into dist/native-windows/
├── docs/
│   ├── architecture/         layers.json, ownership.json, contracts.json, folder-structure.md
│   ├── adr/                  Architecture decision records
│   └── gpui-migration/       Component matrix and phase evidence
├── specs/                    Historical feature specs (records only)
├── .agents/skills/           Normative guides and project skills
├── AGENTS.md                 Repository-wide agent rules
└── package.json              Workspace root: typecheck, lint, test, desktop:test, desktop:package
```

## Backend: `apps/sidecar`

```
apps/sidecar/src/
├── main.ts                   Process entry: reads env, starts the server, prints the ready handshake
├── server.ts                 Composition root: wires services, owns auth, dispatches to domain handlers
├── http/                     Protocol primitives shared by every domain
│   ├── respond.ts            sendJson, sendError, readJsonObject, SidecarErrorResponse
│   ├── errors.ts             SidecarRequestError: the one typed request failure routes map to HTTP
│   └── sse.ts                SSE frame formatting and error normalization
├── agent/                    Unified agent run lifecycle and engine seam
│   ├── routes.ts             /v1/agent/run, /v1/agent/runs/:id/cancel
│   ├── runtime.ts            AgentRunManager: run lifecycle, abort scope, budgets; delegates the loop to an injected engine
│   ├── tools.ts              AgentToolRegistry: the single tool dispatch seam
│   ├── types.ts              Run events, terminal statuses, runtime limits
│   ├── request.ts            Request payload schemas and parsers
│   └── model.ts              Resolves a request into an SDK model; trusted URL validation
├── permissions/              Host permission policy and LifecycleStore-bound approval gate
│   └── index.ts              PermissionPolicy, createApprovalGate, TOOL_PERMISSION_VERSION
├── sessions/                 Durable sessions, runs, checkpoints, approvals, workspace snapshots
│   ├── routes.ts             /v1/sessions (+fork/trash/restore/rewind), /v1/runs, /v1/checkpoints, /v1/approvals, SSE replay
│   ├── store.ts              SQLite v3 store (LifecycleStore, FTS5 session search, checkpoints, snapshots metadata)
│   └── workspace-snapshots.ts Host workspace snapshot capture, conflict preview and restore (018)
├── gateway/                  Bifrost and provider connections
│   ├── routes.ts             /v1/providers/catalog and /v1/provider-connections/*
│   ├── catalog.ts            Provider catalog projection
│   ├── contracts.ts          Shared gateway contracts
│   ├── egress-guard.ts       Per-launch egress proxy and SSRF guard
│   ├── connections/          Provider connection slice
│   │   ├── service.ts        Connection lifecycle, rotation, recovery
│   │   ├── store.ts          SQLite connection store
│   │   ├── contracts.ts      Connection contracts
│   │   └── schemas.ts        Connection input schemas
│   └── bifrost/              Bifrost management client: keys, models, providers, MCP, virtual keys
├── sandbox/                  Sandboxed workspace execution
│   ├── backend.ts            SandboxBackend interface, pinned images, working-copy types
│   ├── manager.ts            SandboxManager and compose factory: sole backend composition/lifecycle owner
│   ├── docker.ts             Docker implementation (imported only by the manager)
│   ├── working-copy.ts       Working-copy diff inspection and approved apply safety
│   ├── toolchain.Dockerfile  Build recipe for the digest-pinned Debian toolchain image
│   └── snapshot.ts           TOCTOU-safe workspace snapshot reader
├── storage/                  Process-level storage and credential access
│   ├── data-dir.ts           Resolves the sidecar data directory
│   └── vault.ts              Bridge to the desktop keychain vault and its in-memory test double
├── web/                      Web intelligence (Hound)
│   ├── index.ts              Domain barrel
│   ├── admin.ts, capabilities.ts, tools.ts, limiter.ts
│   ├── validation.ts, schemas.ts, contracts.ts
│   └── hound/                Adapter, config, normalization, proxy config, registration
├── documents/                Local document extraction
│   ├── routes.ts             POST /v1/documents/extract
│   └── extract.ts            Path validation and Hound-venv extraction
└── harness/freehand/         Freehand worker, ACP client, inference bridge, host tool bridge and context/compaction/meter sync; wired only through the agent engine seam after rollout gates
```

Dependency direction inside the backend: `main.ts → server.ts → domain routes → domain logic → {http/, storage/}`. A domain never imports `server.ts` or another domain's route handler, and `harness/freehand` is reachable only through its `index.ts` entry.

```
apps/sidecar/test/
├── sidecar.test.ts           Server-level auth, routing, and shutdown
├── agent/                    agent.test.ts, providers.test.ts
├── sessions/                 lifecycle-store.test.ts, lifecycle-runtime.test.ts, lifecycle-sessions.test.ts, workspace-rewind.test.ts
├── gateway/                  Bifrost suite, egress guard, SSRF runtime, provider route contracts, fixtures
├── sandbox/                  Sandbox behavior, hardening, remediation, working copy, live Kiri, adversarial harness
├── web/                      Web tools, admin, contracts, live Hound
├── harness/                  Freehand ACP, process supervision, inference bridge, host tool bridge
├── documents/                Document extraction
├── fixtures/                 Shared Freehand fakes and golden data
└── support/                  Shared test doubles
```

## Frontend: `apps/desktop/native`

```
apps/desktop/native/
├── Cargo.toml / Cargo.lock / build.rs
├── gateway-artifact.json     Digest-pinned managed gateway manifest
├── assets/
│   ├── icons/                icon.ico (Windows resource) and Lucide UI icons
│   ├── brand/                openagent-mark.svg (embedded) and source logo art
│   └── providers/            Provider logos and their license
├── src/
│   ├── main.rs               Binary entry
│   ├── lib.rs                Crate index and module list
│   ├── app.rs                Composition root only: window bootstrap, host startup, theming
│   ├── contracts/mod.rs      Sidecar HTTP/SSE payloads and typed error codes (leaf)
│   ├── transport/            Authenticated loopback HTTP/SSE client
│   │   ├── mod.rs            Requests, auth headers, error normalization
│   │   ├── sse.rs            SSE frame decoder
│   │   └── stream.rs         Stream assembly into transcript deltas
│   ├── platform/             OS and host capabilities (no feature views)
│   │   ├── mod.rs            Window geometry, titles, module surface
│   │   ├── host.rs           HostRuntime: composes vault bridge, sidecar, gateway, Hound
│   │   ├── sidecar.rs        Sidecar child process supervision and launch config
│   │   ├── gateway.rs        Managed gateway supervision lifecycle
│   │   ├── gateway/          artifact.rs, container.rs, http.rs, state.rs
│   │   ├── hound.rs          Local Hound MCP runtime supervision
│   │   ├── secrets.rs        Credential boundary module
│   │   ├── secrets/          keychain.rs (OS keychain), vault.rs (loopback vault bridge), token.rs (session secrets)
│   │   ├── preferences.rs    Non-secret preferences: appearance, zoom, motion, aliases
│   │   ├── browser.rs        https:-only external URL opener
│   │   └── assets.rs         Embedded icons, brand mark, provider logos
│   └── features/             One folder per user-facing feature, each with a mod.rs surface
│       ├── chat/             Conversation feature
│       │   ├── mod.rs        Public surface
│       │   ├── session.rs    Transcript state machine (only writer of the transcript)
│       │   ├── chat_view.rs  Composer, message list, scroll, attachments
│       │   ├── actions.rs    ChatActions seam (sidecar-backed and test implementations)
│       │   ├── events.rs     Typed UI events
│       │   ├── turn.rs       Assistant turn and tool-call rendering
│       │   ├── activity.rs   Activity and progress rows
│       │   ├── sources.rs    Link sources and hover cards
│       │   ├── markdown.rs   Markdown rendering
│       │   └── presentation.rs  Pure derivation from session state
│       ├── providers/        Provider roster, connections, and model picker
│       │   ├── mod.rs, panel.rs, connections.rs, connections_view.rs, brand.rs
│       └── workspace/        Application shell and settings
│           ├── mod.rs        WorkspaceView: state, construction, lifecycle, render
│           ├── sidebar.rs    Sidebar navigation and conversation status
│           ├── settings.rs   Settings dialog pages (general, web, shortcuts)
│           ├── runtime.rs    Pure host-snapshot readiness projection and its unit tests
│           └── accessibility.rs  WCAG contrast contract for theme tokens
└── tests/                    Cargo integration tests per boundary
    a11y.rs, chat_document.rs, chat_research.rs, chat_session.rs, chat_ui.rs,
    connections.rs, connections_ui.rs, gateway.rs, gateway_container.rs, lifecycle.rs,
    platform.rs, preferences.rs, providers_ui.rs, transport.rs, ui.rs
```

Rules the frontend enforces:

- No web frontend files (`.ts`, `.js`, `.html`, `.css`, `package.json`) inside `apps/desktop/native`.
- `contracts` imports nothing from the crate; `transport` and `platform` import only `contracts`; `features/*` never import `app` or a sibling feature's internals; `app` composes feature entry points.
- `platform.rs`-style modules (`platform/gateway.rs` + `platform/gateway/*`, `platform/secrets.rs` + `platform/secrets/*`) group one capability family per folder.
- User-facing surfaces compose `gpui_kit::component` modules. `ARCH-NATIVE-COMPONENT-POLICY` tracks the component modules each surface must keep using; add a surface entry in `scripts/architecture/rules.ts` when a new UI file is added.
- Feature submodules are private to their feature (`mod runtime; mod settings; mod sidebar;` inside `workspace/mod.rs`) and expose only what the feature entry needs.

## SDK: `packages/ai`

Root files are the public entry points declared in `package.json` exports; everything else is grouped by role.

```
packages/ai/src/
├── index.ts, effect.ts, apis.ts, providers.ts, testing.ts   Public entries
├── internal.ts               advanced-unstable entry (never imported by the sidecar)
├── public-types.ts           Shared public type surface
├── core/                     Messages, media, tools, options, schemas, errors, stream events, transport
├── apis/                     Wire protocols: chat-completions, responses, messages, gemini (+ shared/)
├── registry/                 API and provider registries
├── providers/                Provider bindings (bifrost)
├── runtime/                  AI service, Effect and Promise clients, tool loop, structured output
└── testing/                  Echo API, test LLM, test AI harness
```

Tests follow the same split: `test/unit/`, `test/integration/`, `test/types/`.

## Where new code goes

| Adding… | Place it in |
|---|---|
| A new HTTP endpoint for an existing domain | `routes.ts` in that domain folder; wire it in `server.ts`; add the contract to `docs/architecture/contracts.json` |
| A new backend domain | New folder under `apps/sidecar/src/<domain>/` with `routes.ts` and its own logic files |
| A shared request helper or error | `apps/sidecar/src/http/` |
| A new agent tool | `apps/sidecar/src/agent/tools.ts` (the single dispatch seam) |
| A new durable store or migration | The owning domain folder (`sessions/store.ts`, `gateway/connections/store.ts`) |
| A new sandbox capability | `apps/sidecar/src/sandbox/` behind `SandboxManager` |
| A new Bifrost operation | `apps/sidecar/src/gateway/bifrost/` |
| A new desktop feature | `apps/desktop/native/src/features/<feature>/` with a `mod.rs` surface |
| A settings page | `apps/desktop/native/src/features/workspace/settings.rs`; state in `mod.rs` |
| Sidebar navigation | `apps/desktop/native/src/features/workspace/sidebar.rs` |
| A host readiness row | `apps/desktop/native/src/features/workspace/runtime.rs` (pure function plus a unit test) |
| A platform or OS capability | `apps/desktop/native/src/platform/` (never in a feature) |
| A new secret holder | `apps/desktop/native/src/platform/secrets/` (the credential boundary) |
| A sidecar payload shape | `apps/desktop/native/src/contracts/mod.rs` and the matching sidecar schema |
| An AI protocol or provider | `packages/ai/src/apis/` or `packages/ai/src/providers/` |
| A repository gate | `scripts/architecture/` or `scripts/lint.ts` |

## Paths that move together

The gates name a few files explicitly. If one of these files moves, update all of these in the same change:

| File moved | Also update |
|---|---|
| `apps/sidecar/src/agent/tools.ts` | `ALLOWED_TOOL_DISPATCH` in `scripts/architecture/rules.ts` |
| `apps/sidecar/src/sandbox/manager.ts`, `sandbox/docker.ts` | `ALLOWED_SANDBOX_OWNER` and `ARCH-SANDBOX-AUTHORITY` in `rules.ts` |
| `apps/sidecar/src/agent/types.ts`, `agent/runtime.ts`, `agent/routes.ts` | contract-drift and harness-isolation checks in `rules.ts` |
| `apps/sidecar/src/**` handlers that own gate rules | `scripts/architecture/architecture.test.ts` fixture tree |
| `apps/desktop/native/src/features/workspace/{mod,sidebar,settings,runtime}.rs` | `NATIVE_COMPONENT_POLICY_SURFACES` in `rules.ts` |
| `apps/desktop/native/src/platform/sidecar.rs` (and other spawn paths) | `DEP-DENY-11` exceptions in `docs/architecture/layers.json` |
| Anything owned in `docs/architecture/ownership.json` | `ownerModule` and `evidence` entries |

## Verification

```powershell
bun run typecheck
bun run lint            # lint.ts + check:skills + check:arch
bun test                # workspace suites
cargo fmt --manifest-path apps/desktop/native/Cargo.toml --all -- --check
cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/native/Cargo.toml --locked
```

`bun run lint` fails on a cycle across layers, an undeclared workspace dependency, a missing ownership owner, a contract drift, or a forbidden native import. Treat a gate failure as a structure error, not a formatting nit.
