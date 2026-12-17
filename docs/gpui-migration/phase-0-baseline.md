# Phase 0 — GPUI Kit Migration Baseline & Workflow Inventory

> **Status:** **`OPEN`** (Baseline inventory, offline test/build gates, and reproducible non-elevated Windows Tauri + UIA runtime evidence completed; required Phase 0 checks in Section 6.1 remain `OPEN` and incomplete per strict migration gates. **Authorized Limited Phase 0 Deferral (2026-12-14):** Owner authorized proceeding to Phase 1 under Section 6.4 binding conditions while keeping all unresolved checks `OPEN`.)  
> **Plan Reference:** [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](../OpenAgent-GPUI-Kit-Migration-Plan.md)  
> **Scope:** Phase 0 only (read-only audit, workflow inventory, baseline test/build/runtime capture, normative GPUI Kit guide mapping, and gap recording). Zero application code, backend (`apps/sidecar`), AI SDK (`packages/ai`), or default desktop runtime (`apps/desktop`) behavior was altered. Phase 0 existing evidence is preserved intact under the limited deferral in Section 6.4.

---

## 1. Phase Report Summary (Phase 0)

- **Phase Number & Status:** Phase 0 — **`OPEN`** (per [OpenAgent-GPUI-Kit-Migration-Plan.md](../OpenAgent-GPUI-Kit-Migration-Plan.md): required checks that are skipped, unavailable, or incomplete must be marked `OPEN`, never `PASS`).
- **Tested Revision:** `6b918c12b6b3bb3c8d632959abc050f4d5140f0b4de64fd67dcab7c417dee2b1` (`feature/freehand-integration`, plus pre-existing uncommitted working tree).
- **Pre-Existing Uncommitted Diff Scope (Ownership NOT Assumed, Preserved Untouched):**
  - `git status --short` pre-Phase-0 summary: `51` modified (`M`), `268` deleted (`D`), `65` untracked (`??`).
  - Modified (`M`): `AGENTS.md`, `CLAUDE.md`, `apps/desktop/AGENTS.md`, `apps/desktop/src/**` (`App.tsx`, `main.tsx`, `components/*`, `contracts/connections.ts`, `features/{chat,providers,settings}/*`, `platform/appearance.ts`, `transport/sidecar-client.ts`), `apps/sidecar/src/**`, `docs/architecture-coverage.md`, `docs/architecture/ownership.json`, `docs/freehand/feature-parity.md`, `integrations/freehand/{README.md,VERSION}`, `package.json`, `scripts/architecture/check.ts`, `scripts/lint.ts`, `skills-lock.json`.
  - Deleted (`D`): `268` deletions across legacy `.agents/skills/*` (including `verify-openagent`, `accessibility-compliance`, `frontend-design`, etc.), historical `artifacts/verification-output/*`, `gstack`, and `gstack-broken-old/*`.
  - Untracked (`??`): `.agents/skills/{gpui,gpui-component,gpui-kit,gpui-kit-design-guides,rust-*}`, `.gitattributes`, `apps/desktop/src/features/{chat,providers}/*` refactored helper/hook files, `apps/sidecar/src/harness/*`, `apps/sidecar/test/freehand-*`, `docs/OpenAgent-GPUI-Kit-Migration-Plan.md`, `docs/freehand/{baseline-5.0.md,implementation-roadmap.md}`, `integrations/freehand/*`, `scripts/architecture/{architecture.test.ts,rules.ts}`, `specs/013-foundation-gates-and-freehand-baseline/`, `specs/014-freehand-acp-and-inference-bridge/`.
- **Local Tool Versions Observed:**
  - `bun`: `1.4.4`
  - `cargo`: `1.100.1 (3acc79c0c 2026-11-05)`
  - `rustc`: `1.100.1 (20ddd0171 2026-11-25)`
  - `rustfmt`: `1.11.0-stable (20ddd01716 2026-11-25)`
  - `clippy`: `0.1.100 (20ddd01716 2026-11-25)`
  - `node`: `v24.19.0`
- **Normative Skills & Guides Read in Full:**
  - `.agents/skills/gpui-kit/SKILL.md` (`304` lines)
  - `.agents/skills/gpui-kit/references/coding-guides.md` (`911` lines — read completely, all sections from *Architecture at a glance* through *Implementation checklist*)
  - `.agents/skills/gpui-kit/references/conventions.md` (`68` lines — read completely)
  - `.agents/skills/gpui-kit/references/recipes.md` (`131` lines — read completely)
  - `.agents/skills/gpui-kit-design-guides/SKILL.md` (`60` lines)
  - `.agents/skills/gpui-kit-design-guides/references/design-guides.md` (`969` lines — read completely, all sections from *Design thesis* through *Design review checklist*)
  - `.agents/skills/rust-workspace/SKILL.md` (`471` lines)
  - Repo governance & architecture docs: `AGENTS.md`, `CLAUDE.md`, `apps/desktop/AGENTS.md`, `apps/desktop/GEMINI.md`, `apps/desktop/README.md`, `docs/frontend-architecture.md`, `docs/architecture-coverage.md`, `docs/architecture/{layers,ownership,contracts}.json`, `docs/provider-connections.md`, `docs/brand-design-reference.md`, `docs/freehand/baseline-5.0.md`, `specs/008-desktop-brand-foundation/baseline.md`, `apps/desktop/test/perf/README.md`.
- **Phase 0 Decisions:**
  - Keep existing React/Astryx/Tauri v2 desktop as default through Phase 8; do not modify `apps/sidecar` or `packages/ai` behavior.
  - Preserve all pre-existing uncommitted changes; Phase 0 writes only baseline documentation and reproducible evidence artifacts under `docs/gpui-migration/` plus the baseline record in `docs/architecture-coverage.md`.
  - Report Phase 0 status as **`OPEN`** until required Phase 0 gates (Section 6.1: elevated Windows ETW `p95` baseline and remaining live WebView2 accessibility/foreground checks) are executed or explicitly waived by the owner.
- **Changed Files (Phase 0 Only):**
  - `docs/gpui-migration/phase-0-baseline.md`
  - `docs/gpui-migration/evidence/mock-bifrost.ts`
  - `docs/gpui-migration/evidence/run-runtime-baseline.ps1`
  - `docs/gpui-migration/evidence/runtime-baseline.json`
  - `docs/architecture-coverage.md` (appended Phase 0 baseline record)
- **Next Eligible Phase & Prerequisites:**
  - **Next Eligible Phase:** Phase 1 — Skills, agent instructions, checks (do **not** auto-start).
  - **Prerequisites:** Owner review of Phase 0 `OPEN` blockers (Section 6.1 — either run elevated ETW `capture-native-baseline.ps1` + interactive 200% DPI/screen-reader/pointer checks, or record an explicit owner waiver matching `specs/008-desktop-brand-foundation/baseline.md`), plus license/redistribution verification of `.agents/skills/gpui-kit*` in Phase 1.
- **Safe Rollback Steps (Preserves All Pre-Existing Uncommitted Changes):**
  - **WARNING:** **Never** run `git checkout -- docs/architecture-coverage.md`, `git reset`, or `git clean`, because `docs/architecture-coverage.md` and `50+` tracked files carry pre-existing uncommitted user edits (`013` and `014`).
  - To roll back Phase 0 changes safely:
    1. Delete only the newly created `docs/gpui-migration/` directory (`Remove-Item -Recurse -Force docs/gpui-migration`).
    2. Manually remove only the `### Phase 0 — GPUI Kit Migration Baseline` subsection at the end of `docs/architecture-coverage.md`, leaving lines `1–402` (including `013` and `014`) intact.

---

## 2. Normative GPUI Kit Guide Compliance Evidence (Phase 0 Audit)

Zero GPUI Kit Rust UI crates or files exist in Phase 0 (creation starts in Phase 2). Phase 0 compliance against the complete normative guides consists of: (a) verifying existing Rust host code in `apps/desktop/src-tauri`, and (b) mapping the normative constraints from `coding-guides.md` (`911` lines), `design-guides.md` (`969` lines), `conventions.md` (`68` lines), and `recipes.md` (`131` lines) directly into the Phase 2–7 native target architecture so no future agent invents patterns or APIs.

| Normative Rule & Source Section | Phase 0 Observed State / Evidence | Phase 2–7 Native Enforcement Target |
|---|---|---|
| Single `gpui-kit` dependency; `use gpui_kit::*;`; `gpui_kit::init(cx)` + `Root` per window (`coding-guides.md` §Bootstrap, `recipes.md`) | `apps/desktop/src-tauri` currently hosts Tauri v2 (`openagent-desktop`), not `gpui-kit`. Zero `gpui-kit` imports exist yet. | `apps/desktop/native` depends on `gpui-kit` alone (never standalone `gpui-component`), initializes once via `gpui_kit::init(cx)`, wraps each window in `Root`. |
| Capability-based modules, acyclic dependency direction, no global `views/models/modals` split (`coding-guides.md` §Architecture at a glance) | Existing desktop TS follows `App -> features/{chat,providers,settings} -> transport -> contracts` (`scripts/architecture/check.ts` 0 fatal). | `native/src/` keeps capability seams (`features/{chat,providers,settings}`, `transport/`, `contracts/`, `platform/`, `app.rs`, `main.rs`) with acyclic imports. |
| `RenderOnce` for stateless views vs `Entity<T>` for retained state/subscriptions (`coding-guides.md` §Choose the right unit, §State ownership) | Audited existing React owners (`useChatSession`, `useProviderConnections`, `useModelCatalogs`, `App` selection) in `WF-01`..`WF-18`. | Retained state (`InputState`, `ChatSession`, `ProviderStore`, `_subscriptions: Vec<Subscription>`) lives in owning `Entity<T>`; stateless rows implement `RenderOnce`. |
| Stable domain-derived `ElementId`s; never random or index IDs on reorderable items (`coding-guides.md` §Stable identity) | Existing React uses `message.id`, `${entry.turn}:${entry.id}`, `connection.id`, `provider.id`, `model.id`. | GPUI Kit controls use tuple/domain IDs such as `("delete-connection", connection.id)` or `(turn_ix, call.id)`, never list indices. |
| Theme tokens (`cx.theme()`), `rem`-based scale helpers, base font zoom (`Theme::update`, `window.set_rem_size`), zero raw hex/`rgb`/`px(...)` (`coding-guides.md` §Theme and styling, `design-guides.md` §Visual language) | Existing Astryx CSS uses `tokens.css` + `neutralTheme.ts`; `200%` text scaling remains `OPEN` in live WebView2. | Native UI reads `cx.theme()` semantic colors (`background`, `foreground`, `muted`, `primary`, `danger`, `border`) and `rem` helpers (`gap_2()`, `p_4()`, `text_sm()`); custom spacing/elevation scales if needed must be retained in app state per `coding-guides.md` caveat (`Theme::apply_semantic_tokens` does not store custom spacing/elevation). |
| Flex layout cross-axis (`h_flex().items_stretch()`), single `Scrollable` owner, `min_w_0()`/`min_h_0()` (`coding-guides.md` §Layout, measurement, and scrolling) | Mapped existing workbench panels (`Sidebar`, `ChatView`, `ProviderList` master-detail) to single-owner scroll regions. | Full-height sidebars/columns inside `h_flex()` explicitly use `.items_stretch()` / `.h_full()`; flex children shrinking around long text/lists use `.min_w_0()` / `.min_h_0()`. |
| `Button` for in-app commands (`ghost`/`outline` for quiet actions), `Link` strictly for external HTTPS URLs; `AlertDialog` copy naming object & verb; `…` on dialog-opening triggers; no leading-edge selection border (`design-guides.md` §Interaction states, §Interface language) | Existing React uses `Button` for commands and `Markdown` `onLinkClick` -> `open_external_url` (`https:` only); `Disconnect` uses `"Disconnect provider?"` inline panel. | Native UI uses `Button` for all commands, `Link` only for validated `https://` links, `AlertDialog` for disconnect (`Disconnect "<name>"?` with `Disconnect` / `Cancel`), `…` on triggers opening dialogs (`Settings…`), and surface fill/weight selection without leading-edge border bars. |
| Public API encapsulation (`#[non_exhaustive]` on public field structs, private behavioral fields + builders/readers) & Rust hygiene (`coding-guides.md` §Public API design, §File and naming conventions) | Existing `apps/desktop/src-tauri` passes `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test` (`14/14`), and `production_rust_sources_contain_no_unwrap_expect_or_panic`. | New Rust structs/enums preserve `clippy -D warnings`, `rustfmt`, zero `unwrap`/`expect`/`panic!` in prod paths, `#[non_exhaustive]` on public record structs, and `is_`/`has_` + `with_` conventions. |
| Testing & real-window UIA verification (`coding-guides.md` §Testing strategy, `design-guides.md` §Design review checklist) | Unit tests (`38/38` `happy-dom`) + live Windows Tauri UIA verification revealed `ComposerModelPicker` uses `ExpandCollapsePattern` (not `InvokePattern`), proving unit tests alone do not verify native UIA. | Phase 2+ combines pure unit tests, `#[gpui_kit::test]` / `VisualTestContext` tests, and real Windows window + UIA + visual verification (`gpui_kit::driver` / Windows UIA). |
| Local skill license/redistribution check | `.agents/skills/gpui-kit*` currently untracked (`??`) in checkout with no local `LICENSE` file verified (`OPEN`). | Must verify redistribution terms before committing guides to Git in Phase 1. |

---

## 3. Documentation, Specification, Architecture & Skill Gap Audit

| Referenced Item | Where Referenced | Status on Disk | Classification & Resolved Source of Truth |
|---|---|---|---|
| `.specify/memory/constitution.md` | `AGENTS.md`, `docs/frontend-architecture.md` | **MISSING** (`.specify/` absent) | **Historical / Doc Gap (`OPEN`):** Root `AGENTS.md`, `CLAUDE.md`, `apps/desktop/AGENTS.md`, `docs/frontend-architecture.md`, `docs/architecture/*.json`, and `scripts/{lint.ts,architecture/check.ts}` are the active on-disk governance authority until Phase 1 updates stale references. |
| `.specify/templates/overrides/` & `resolve-template.ps1` | `AGENTS.md` | **MISSING** (`.specify/` absent) | **Historical / Doc Gap (`OPEN`):** Spec Kit template resolver scripts are absent; architecture coverage is recorded directly in `docs/architecture-coverage.md`. |
| `.agents/skills/verify-openagent/SKILL.md` (and `verify-sidecar.ts`) | `AGENTS.md`, `apps/desktop/AGENTS.md`, `docs/freehand/baseline-5.0.md` | **MISSING** (`D` in `git status`) | **Historical / Doc Gap (`OPEN`):** Deleted in pre-existing checkout. Replaced in Phase 0 by `package.json` scripts, `apps/desktop/README.md`, `docs/OpenAgent-GPUI-Kit-Migration-Plan.md` checks, and reproducible `docs/gpui-migration/evidence/run-runtime-baseline.ps1`. |
| `docs/architecture/contracts.json` (`/v1/plugins`, legacy `/v1/providers/:id/{connect,disconnect,oauth/*,device/*}`) | `docs/architecture/contracts.json` | **DRIFT vs Runtime** | **Doc Drift (`OPEN`):** `apps/sidecar/src/server.ts` + `provider-routes.ts` + `connection-routes.ts` do **not** mount `/v1/plugins` or `/oauth/*`/`device/*`; active routes are `/v1/providers/catalog`, `/v1/provider-connections*`, legacy `GET /v1/providers`, `GET\|POST /v1/providers/bifrost/models(/refresh)`, `/v1/chat/stream`, `/v1/agent/*`, `/v1/sessions*`, `/v1/runs*`, `/v1/checkpoints*`, `/v1/approvals*`, `/health`. `docs/architecture/ownership.json` marks `plugin-registry` as `deferred` to `019`. |
| `apps/desktop/specs/010-architecture-boundaries/evidence/baseline-desktop-tests.txt` | `apps/desktop/specs/` | **HISTORICAL ONLY** | **Historical Artifact:** Records an outdated `22 pass / 15 fail` snapshot from `010` before `013`/4.8.2–4.8.8 updates. **Not treated as current evidence**; current `apps/desktop` suite passes `38/38`. |
| `skills-lock.json` vs `.agents/skills/gpui*` | `skills-lock.json`, `.agents/skills/` | **UNTRACKED / UNVERIFIED LICENSE** | **Pre-Phase-1 Gap (`OPEN`):** `rust-*` skills are locked in `skills-lock.json`, while `gpui`, `gpui-component`, `gpui-kit`, and `gpui-kit-design-guides` are untracked (`??`) without lockfile/license confirmation. |

---

## 4. Existing Desktop Workflow Inventory Matrix

Source files audited: `apps/desktop/src/App.tsx`, `apps/desktop/src/main.tsx`, `apps/desktop/src/features/{chat,providers,settings,plugins}/*`, `apps/desktop/src/contracts/*`, `apps/desktop/src/transport/*`, `apps/desktop/src/platform/*`, `apps/desktop/src/components/*`, `apps/desktop/test/*`, `apps/desktop/src-tauri/src/*`, `apps/desktop/src-tauri/tests/*`, `apps/sidecar/src/{server,provider-routes,connection-routes}.ts`.

### 4.1 Shell, Supervision, Vault & Platform Workflows

| Workflow ID | Workflow & Current Behavior | Automated Tests | Native Target (GPUI Kit) | Error / Edge Cases | Evidence & Status |
|---|---|---|---|---|---|
| `WF-01` | **App Startup, Sidecar Spawn & Handshake:** `lib.rs` starts `VaultServer` (`127.0.0.1:0`), spawns `bun run apps/sidecar/src/main.ts` via `SidecarSupervisor`, validates `ready` JSON handshake (`127.0.0.1:port`), probes `GET /health` with 64-hex CSPRNG Bearer token; `App.tsx` polls `get_sidecar_status` every 2s. | `lifecycle.rs` (`8/8`), `provider_vault_ipc.rs` (`5/5`), `supervisor.rs` (`1/1`) | Direct Rust `SidecarSupervisor` + `VaultServer` inside `gpui_kit::application()`, updating an owning `Entity<RuntimeState>` without Tauri IPC polling. | Missing `bun`, handshake timeout (`10s`), non-loopback host/port `0` (`InvalidHandshake`), `/health` timeout (`5s`), `MaxRestartsExceeded` (`3` retries, `2000ms` cap). | `src-tauri/src/{lib,supervisor,state,token}.rs`; `runtime-baseline.json` (`windowMs: 813`, `sidecarReadyMs: 3719`). |
| `WF-02` | **OS Keychain & Loopback Vault Bridge:** `OsKeyringSecretStore` stores `VaultSecretPayload` under service `dev.openagent.desktop`, account `provider:<providerId>` via `VaultServer` (`GET/PUT/DELETE /secrets/:id`), rotating `OPENAGENT_VAULT_TOKEN` per spawn/restart. | `provider_vault_ipc.rs` (`in_memory_secret_store_round_trips_and_deletes`, `vault_server_enforces_auth_validation_and_crud`, `supervisor_injects_and_rotates_vault_env_on_spawn_and_restart`) | Preserve exact `SecretStore`, `dev.openagent.desktop` service, `provider:<id>` key mapping, and `VaultServer` loopback bridge; zero secrets in UI state/logs/prefs. | Unauthorized (`401`), invalid provider ID (`400`), oversized payload (`>256 KiB`), missing `VaultServer` fails closed on connection writes. | `src-tauri/src/{keychain,vault}.rs`; `runtime-baseline.json` restart + rotate + disconnect (`PASS`). |
| `WF-03` | **Graceful Exit & Sidecar/Vault Shutdown:** On `RunEvent::Exit`, `lib.rs` calls `supervisor.shutdown()` (`stop_tx` + `3s` wait + `kill_on_drop(true)`) and `vault.shutdown()`. | `lifecycle.rs` (`supervisor_spawns_restarts_rotates_token_and_recovers_from_crash`) | Window quit / close hook awaits bounded `supervisor.shutdown()` and `vault.shutdown()`, leaving 0 orphan child processes. | Force-kill fallback after `3s` timeout; `shutting_down` prevents crash recovery respawn. | `src-tauri/src/{lib,supervisor}.rs`; `runtime-baseline.json` (`orphansAfterFirstExit: 0`, `orphansAfterSecondExit: 0`). |
| `WF-04` | **Manual Sidecar Restart & Diagnostics:** `Settings -> Sidecar` shows `Endpoint` (`127.0.0.1:port`), `Transport`, `Restarts`, `Last error`, status pill, and serialized `Restart Sidecar` (aborts chat stream first, clears cached connection & catalogs, bumps `restartVersion`). | `provider-ui.test.tsx` (`US6`), `chat-streaming.test.tsx` (`US6`), `workbench-layout.test.tsx` (`D7`) | Native Sidecar settings panel & header status badge bound directly to supervisor snapshot; stops active run before restart. | Concurrent clicks serialized via `isRestartingRef`; restart error rendered inline; `Error` header pill opens Sidecar settings. | `App.tsx`, `SettingsSidecarTab.tsx`, `chatHelpers.ts`; `runtime-baseline.json` (`settingsAndSidebar: pass`). **Note:** live click of `Restart Sidecar` in UIA not exercised separately in Phase 0 (`OPEN` for live interactive trigger; covered in unit + Rust tests). |
| `WF-05` | **Validated External HTTPS Link Opening:** Markdown link click in `ChatView` parses URL, requires `https:`, and calls `open_external_url` (`OsExternalUrlOpener`). | `provider_vault_ipc.rs` (`external_url_validation_rejects_non_https_and_shell_metacharacters`) | Reuse `ExternalUrlOpener` directly in Rust; GPUI Kit `Link` used strictly for external URLs (`coding-guides.md` §Events). | Rejects `http:`, `file:`, `javascript:`, whitespace, control chars, shell metacharacters, length `>2048`. | `src-tauri/src/browser.rs`, `ChatView.tsx` (unit/Rust verified; live markdown link click in WebView2 not exercised -> `OPEN` if required). |
| `WF-06` | **Browser Preview Isolation (Legacy Web-Only Mode):** When `__TAURI_INTERNALS__` is absent, `App` disables IPC, polling, composer, and restart controls. | `provider-ui.test.tsx`, `chat-streaming.test.tsx` | **Retired in native GPUI Kit app** (native Rust app has no WebView/browser-preview fallback; kept on legacy path until Phase 9). | Zero IPC/network calls in preview mode. | `transport/tauri-ipc.ts`, `App.tsx`. |
| `WF-07` | **Workbench Layout, Sidebar Collapse, Keyboard Shortcuts & Error Isolation:** `Sidebar` (`240px`/`220px`/`52px`), `New Chat`, `Settings`, `Collapse/Expand sidebar`, `Ctrl+,` / `⌘,` Settings toggle, `Esc` dismissal & focus restoration, `ErrorBoundary`. | `workbench-layout.test.tsx` (`8/8`), `chat-streaming.test.tsx` (`ErrorBoundary`) | `gpui_kit::component::sidebar::Sidebar` / `Resizable` + `Root` overlays + `actions!`/`bind_keys` + explicit `FocusHandle` restoration. | Modal open blocks `Esc` closing Settings; `Esc` restores focus to `Settings` trigger. | `App.tsx`, `Sidebar.tsx`, `ErrorBoundary.tsx`; `runtime-baseline.json` + standalone UIA probe (`Ctrl+,` open `True`, `Esc` close `True`, `FocusedElement` = `Button | 'Settings'`). |

### 4.2 Providers, Models, Credentials & Plugin-Backed Workflows

| Workflow ID | Workflow & Current Behavior | Automated Tests | Native Target (GPUI Kit) | Error / Edge Cases | Evidence & Status |
|---|---|---|---|---|---|
| `WF-08` | **Provider Catalog & Connected Roster Load:** On `running`, `App` fetches `GET /v1/provider-connections`; `Settings -> Models & Providers` fetches `GET /v1/providers/catalog`. Groups into `Connected providers`, `Available providers` (`supportsKey()`), and collapsible `Additional setup required`. Local search filters by `displayName` or `providerId`. | `provider-ui.test.tsx`, `provider-catalog-routes.test.ts` (`6/6`), `bifrost-catalog.test.ts` (`7/7`), `provider-connection-routes.test.ts` | Native `List` / master-detail provider panel backed by typed ingress schemas; domain-keyed `ElementId`s. | `ProviderLoadStatus === "error"` renders alert + `Retry`; stale generations discarded via `generationRef`; catalog failure renders `Retry provider catalog`. | `useProviders.ts`, `providerHelpers.ts`, `ProviderList.tsx`, `contracts/connections.ts`; `runtime-baseline.json` + UIA inspection (`Additional setup required (27)`). |
| `WF-09` | **Connect Built-in or Custom Provider:** `ProviderConnectionForm` validates `providerId`, `displayName`, `apiKey`, HTTPS `baseURL`, clears `apiKey` on submit, serializes via `lockedRef`, posts `POST /v1/provider-connections`, and reloads connections without auto-replaying lost writes. | `provider-ui.test.tsx` (`never replays a lost creation response`), `provider-connections.test.ts` (`5/5`), `bifrost-custom-provider.test.ts` (`6/6`), `bifrost-provider-config.test.ts` (`6/6`), `bifrost-keys.test.ts` (`6/6`) | GPUI Kit `Input` (masked) + `Form` + `Button`; clear secret buffer on submit/cancel; reload roster on ambiguous outcome without replaying `POST`. | Duplicate `409 CONNECTION_CONFLICT`, invalid `400`, missing gateway `503`, lost write shows `"Connection status unknown. Reload providers before retrying."`. | `ProviderConnectionForm.tsx`, `CustomProviderForm.tsx`, `sidecar-client.ts`; `runtime-baseline.json` (`providerConnect: pass`). |
| `WF-10` | **Connection-Scoped Model Discovery & Refresh:** `useModelCatalogs` fetches `GET /v1/provider-connections/:id/models` and `POST .../models/refresh` with single-flight coalescing per `providerId`, epoch invalidation on refresh, and ID deduplication. | `provider-ui.test.tsx`, `bifrost-model-discovery.test.ts` (`7/7`), `bifrost-virtual-keys.test.ts` (`8/8`) | Native async task (`cx.spawn`) with per-connection epoch & in-flight map; displays provenance (`Live`/`Cached`/`Static fallback`) and disables stale catalogs. | Stale/errored catalog disables model selection (`resolveEffectiveChatTarget` returns `undefined`). | `useModelCatalogs.ts`, `ProviderDetails.tsx`, `contracts/connections.ts`; `runtime-baseline.json`. |
| `WF-11` | **Key Rotation, Recovery & Disconnect:** `ProviderDetails` supports `Rotate key` (`POST .../rotate`), `Retry credential cleanup` (`POST .../recover`), and two-step `Disconnect` -> `Confirm disconnect` (`DELETE .../id`). | `provider-connections.test.ts` (`5/5`), `provider-connection-routes.test.ts` | `AlertDialog` confirmation (`Disconnect "<name>"?` + `Disconnect` / `Cancel` per `design-guides.md`), masked key input cleared on submit/cancel, recovery button on `recovery-required`/`cleanupPending`. | Failed rotation keeps old key; failed disconnect flags `cleanupPending` and blocks inference until recovered. | `ProviderDetails.tsx`, `connection-service.ts`; `runtime-baseline.json` (`keyRotationAndDisconnect: pass`). |
| `WF-12` | **Model Selection & `ComposerModelPicker`:** Selects model via `ProviderDetails` (`Show models` -> row click) or `ComposerModelPicker` (`Ctrl+/` / `⌘/`, searchable, single-match `Enter` selects). Selection is session-scoped (`useState(undefined)` in `App.tsx`) and resets on restart. | `chat-streaming.test.tsx`, `provider-ui.test.tsx` (cross-connection same-name isolation) | GPUI Kit `Popover` / `Combobox` + `Button` trigger (`Ctrl+/`), bound to opaque `connectionId`. | Disabled when runtime not ready, streaming, or 0 connected providers. **UIA Finding (Section 7):** WebView2 exposes `ExpandCollapsePattern` (not `InvokePattern`); foreground mouse-click test remains `OPEN`. | `ComposerModelPicker.tsx`, `chatHelpers.ts`, `App.tsx`; `runtime-baseline.json` (`composerModelPickerUia` + post-restart `ExpandCollapsePattern` pass). |
| `WF-13` | **Plugin-Backed Provider Workflows (Current State Inventory):** `apps/desktop/src/features/plugins/` is **empty (`0` files)** and `apps/sidecar/src/server.ts` mounts **zero `/v1/plugins` routes** (`plugin-registry` deferred in `ownership.json`). `contracts/sidecar.ts` retains `ProviderSummary.source: "builtin" \| "plugin"`, `AuthMode = "apiKey" \| "oauthPkce" \| "deviceCode" \| "none"`, and `oauth*` fields; `providerHelpers.ts` exports `ProviderSource = "builtin" \| "compatible" \| "plugin"` and places non-API-key catalog providers (`27` observed) into disabled rows under `Additional setup required`. | `provider-catalog-routes.test.ts` (catalog response); zero active plugin UI tests remain (legacy `010` plugin/OAuth tests removed in `013`). | Preserve `source`/`authMode` contract compatibility and disabled `"Additional setup required"` group in Phase 5; **do NOT add a new plugin manager**. Live plugin-backed / OAuth execution remains **`OPEN`**. | Non-key providers stay visible and disabled so unsupported auth flows cannot be triggered. | `apps/desktop/src/features/plugins/` (empty), `contracts/sidecar.ts`, `providerHelpers.ts`, `ProviderList.tsx`, `ownership.json`. |

### 4.3 Chat, Agent Mode & Preferences Workflows

| Workflow ID | Workflow & Current Behavior | Automated Tests | Native Target (GPUI Kit) | Error / Edge Cases | Evidence & Status |
|---|---|---|---|---|---|
| `WF-14` | **Chat Streaming (`POST /v1/chat/stream`):** `useChatSession` sends `{ connectionId, model, prompt \| messages }`, streams SSE `text-start`, `text-delta`, `text-end`, `finish`, `error`, excludes `reasoning-*` from visible text, records immutable `AssistantMessageMetadata`, renders Markdown + provenance, auto-scrolls until user scrolls up (`64px`). | `chat-session.test.tsx` (`4/4`), `chat-streaming.test.tsx` (`7/7`) | GPUI Kit `MessageScroller` / `Message` / `TextView::markdown` + Rust SSE parser handling split UTF-8 frames and immutable provenance. | Duplicate sends blocked while streaming; IME `isComposing` guard; `401` single connection refresh; abrupt EOF / missing `finish` surfaces `STREAM_INTERRUPTED`; stale `controllerRef` events dropped. | `session.ts`, `chatHelpers.ts`, `ChatPanel.tsx`, `ChatView.tsx`, `sidecar-client.ts`; `runtime-baseline.json` (`chatFirstResponse: 528 ms`, `longTranscript: 942 ms` / `120` chunks). |
| `WF-15` | **Agent Mode & Tool Execution (`POST /v1/agent/run`, `.../cancel`):** `SegmentedControl` switches `Chat` vs `Agent` (locked while streaming). Handles `run-start`, `turn-start`, `tool-call`, `tool-result`, `turn-finish`, `run-finish` (`completed`, `max_turns`, `timeout`, `cancelled`, `error`), turn separators, and `ChatToolCalls`. | `agent-run.test.tsx` (`6/6`), `apps/sidecar/test/agent.test.ts` (`9/9`) | GPUI Kit segmented control / `Toggle` + `Message` + collapsible tool cards; `Stop`/`Esc`/`New Chat`/close aborts stream and posts `/v1/agent/runs/:runId/cancel`. | Same tool `id` across turns disambiguated by `(turn, id)`; in-flight tools finalized on Stop/timeout/error; abrupt EOF before `run-finish` surfaces `STREAM_INTERRUPTED`. | `session.ts`, `ChatView.tsx`, `agent-runtime.ts`; `runtime-baseline.json` (`agentToolRun: pass`). |
| `WF-16` | **Stop, Escape, New Chat & Unmount Cleanup:** `Stop` button, `Esc` (when picker closed & streaming), `New Chat`, or unmount aborts `AbortController`, resets refs, marks non-terminal `agentRun` `cancelled`, and calls `cancelAgentRun(runId)`. | `agent-run.test.tsx`, `chat-streaming.test.tsx` | Single session owner drops/cancels async task & posts server cancel for active `runId`; restores focus to composer on Stop/`Esc`. | Idempotent when idle; `reason === "restart"` attaches restart error banner. | `session.ts`, `ChatPanel.tsx` (unit verified; live mid-stream `Stop`/`Esc` cancel in WebView2 not exercised separately in Phase 0 -> `OPEN`). |
| `WF-17` | **Appearance Mode & Non-Secret Preferences:** `Settings -> Appearance` selects `light`/`dark`/`system` under `openagent.appearance.v1` in WebView2 `localStorage`; `Keyboard shortcuts` lists static platform bindings. | `workbench-layout.test.tsx` (`Neutral` preset, `system` fallback), `premium-ui.test.tsx` (`4/4`) | **Fresh start:** native app starts with GPUI Kit default theme & canonical provider names (never reads/migrates WebView2 `localStorage`), then persists validated non-secret native preferences. | Corrupt storage falls back to `"system"`; storage write failure sets non-blocking `persistenceWarning`. | `platform/{appearance,appearance-contract,design-tokens}.ts`, `SettingsPanels.tsx`, `settingsData.ts`. |
| `WF-18` | **Provider Brand Assets & Display Aliases:** `ProviderLogo` maps `24` catalog IDs to `23` local SVG assets (`src/assets/providers/`), falling back to initials for custom/unknown IDs (never keyed by alias, zero remote URLs). `useProviderAliases` validates aliases (`<=80` chars, no control chars). | `premium-ui.test.tsx` (`4/4`), `provider-ui.test.tsx` | Bundle audited local provider SVGs via `gpui_kit::assets` / Rust assets; key branding by `providerId`; fresh start uses canonical names until user edits natively. | Control chars or `>80` length rejected inline; storage failure shows non-blocking warning. | `ProviderLogo.tsx`, `src/assets/providers/`, `useProviderAliases.ts`. |

---

## 5. Verification Baseline & Reproducible Runtime Evidence

### 5.1 Automated Build, Lint, Architecture & Test Gates (Executed `2026-12-14`)

| Check | Command | Exit | Observed Counts & Notes | Phase 0 Status |
|---|---|---:|---|---|
| TypeScript check | `bun run typecheck` | `0` | `packages/ai`, `apps/sidecar`, `apps/desktop`, `tsconfig.scripts.json` (`0` errors) | **PASS** |
| SDK declaration build | `bun run build:types` | `0` | `packages/ai` (`tsconfig.build.json`) | **PASS** |
| Repo lint & architecture | `bun run lint` | `0` | `scripts/lint.ts`: `199` TS files, `0` violations. `scripts/architecture/check.ts`: `202` files, `1032` edges, `0` fatal, `2` advisory intra-layer cycles (`packages/ai/src/core/{errors,request}.ts`), `apps/cli` skipped (optional absent), `5` `DEP-DENY-07` exceptions applied. | **PASS** |
| Architecture checker tests | `bun test scripts/architecture/architecture.test.ts` | `0` | `11` pass, `0` fail (`58` assertions) | **PASS** |
| AI SDK suite | `bun run --cwd packages/ai test` | `0` | `68` pass, `2` skip (live Bifrost), `0` fail (`505` assertions across `25` files) | **`OPEN`** (`2` env-dependent skips) |
| Sidecar suite | `bun run --cwd apps/sidecar test` | `0` | `148` pass, `7` skip (`2` live Bifrost + `5` opt-in WSL2 Freehand), `0` fail (`1135` assertions across `24` files) | **`OPEN`** (`7` env-dependent skips) |
| Desktop React/TS suite | `bun run --cwd apps/desktop test` | `0` | `38` pass, `0` fail (`467` assertions across `8` files) | **PASS** |
| Desktop Vite build | `bun run --cwd apps/desktop build` | `0` | `2987` modules bundled to `apps/desktop/dist` (`>500 kB` Vite chunk advisory) | **PASS** |
| Astryx bundle doctor | `.\apps\desktop\node_modules\.bin\astryx.exe doctor --built apps/desktop/dist` | `0` | `4` pass, `0` warn, `0` fail, `5` info | **PASS** |
| Rust formatting | `cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --all -- --check` | `0` | `apps/desktop/src-tauri` | **PASS** |
| Rust Clippy | `cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --locked --all-targets -- -D warnings` | `0` | Zero warnings | **PASS** |
| Rust unit & integration tests | `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --locked` | `0` | `14` pass (`1` unit + `8` `lifecycle.rs` + `5` `provider_vault_ipc.rs`), `0` fail | **PASS** |
| Tauri debug binary build | `bun run --cwd apps/desktop tauri build --debug --no-bundle` | `0` | Built `apps/desktop/src-tauri/target/debug/openagent-desktop.exe` | **PASS** |

### 5.2 Reproducible Windows Tauri Runtime Baseline & Sanitized Logs

- **Reproducible Harness Scripts (Zero Secrets):**
  - Mock gateway: [`docs/gpui-migration/evidence/mock-bifrost.ts`](evidence/mock-bifrost.ts)
  - Windows UIA runner: [`docs/gpui-migration/evidence/run-runtime-baseline.ps1`](evidence/run-runtime-baseline.ps1)
  - Captured sanitized JSON log: [`docs/gpui-migration/evidence/runtime-baseline.json`](evidence/runtime-baseline.json)
- **Reproduction Command (from repo root):**
  ```powershell
  powershell -ExecutionPolicy Bypass -File "docs\gpui-migration\evidence\run-runtime-baseline.ps1" -OutLog "docs\gpui-migration\evidence\runtime-baseline.json"
  ```
- **Observed Sanitized Measurements (`runtime-baseline.json`, captured `2026-12-14T18:08:57Z`):**
  - Cold window creation (`windowMs`): `813 ms`; startup to sidecar `Ready` (`sidecarReadyMs`): `3719 ms`; child `bun.exe` verified (`sidecarSpawned: true`); initial UIA tree: `45` nodes.
  - Sidebar toggle (`ExpandCollapsePattern` on `Collapse sidebar` -> `Expand sidebar`) & Settings panels (`Models & Providers`, `Sidecar`, `Appearance`, `Keyboard shortcuts`): `pass` (`49` Settings UIA nodes).
  - Custom provider connect (`phase0-custom`), model discovery/selection (`phase0-custom-chat-model`): `pass`.
  - `ComposerModelPicker` UIA verification: `patterns: "ExpandCollapsePattern,ScrollItemPattern"`, `expandCollapse: "pass"`.
  - Chat first response (`"Hello Phase 0"`): `528 ms`, `18` tokens (`pass`).
  - Long transcript (`"LONG_TRANSCRIPT"`, `120` streamed chunks): `942 ms` to terminal `"Ready"` (`pass`).
  - Agent mode + `fixture_echo` tool run (`"TOOL_ECHO"`): `pass` (`"phase0-echo complete."`, `"Completed"`).
  - Clean exit #1: `orphansAfterFirstExit: 0`; restart persistence (`OPENAGENT_DATA_DIR` + Windows Credential Manager `dev.openagent.desktop`): `pass` (re-selected via `ComposerModelPicker` `ExpandCollapsePattern` and sent `"Post restart check"`).
  - Key rotation + disconnect + exit #2: `pass` (`orphansAfterSecondExit: 0`).
  - Sanitized `sanitizedBifrostRequests`: `5` `/v1/chat/completions` calls logged with `model`, `hasTools`, `hasToolResult`, `promptPreviewLen` only — **zero secrets or prompts stored**.
- **Separate Standalone UIA Keyboard/Focus Probe (`task-300`, `2026-12-14T18:07:30Z`):**
  - `ComposerModelPicker` `ExpandCollapsePattern.Expand()`: `Collapsed -> Expanded`, `Search models` visible (`True`).
  - `ComposerModelPicker` `SetFocus()` + `Space` (`0x20`): opened (`True`).
  - `Ctrl+/` (`task-296`): opened (`True`), exposing `Window | 'Select model and provider'`, `Edit | 'Search models'`, `ListItem | 'phase0-probe-chat-model'`, `Button | 'Close popover'`.
  - `Ctrl+,` Settings open (`True`), `Esc` close (`True`), post-close `AutomationElement.FocusedElement` = `Button | 'Settings'` (`True`).
  - Foreground synthetic mouse click (`SetCursorPos` + `SendInput` after `SetForegroundWindow` from background console): **`False`** (Windows denied background `SetForegroundWindow` -> recorded `OPEN` in Section 6.1).
- **Elevated ETW Native Performance Capture:** **`OPEN` / NOT RUN** (`whoami /priv` confirms `SeSystemProfilePrivilege` is absent in this non-elevated session; `wpr -start GPU` fails with `0xc5585011` per `specs/008-desktop-brand-foundation/baseline.md`).

---

## 6. Classification of Open Items (`OPEN` — Never Marked `PASS`)

### 6.1 Required Phase 0 Completion Blockers (`OPEN`)

These items belong directly to Phase 0's pass bar in [OpenAgent-GPUI-Kit-Migration-Plan.md](../OpenAgent-GPUI-Kit-Migration-Plan.md) and keep overall Phase 0 status **`OPEN`** until executed or explicitly waived by the project owner:

1. **Elevated Windows ETW `p95` Input-to-Presented-Frame Baseline:** **`OPEN`** — `whoami /priv` shows `SeSystemProfilePrivilege` is absent in the current non-elevated session (`0xc5585011` documented in `specs/008-desktop-brand-foundation/baseline.md` and `docs/freehand/baseline-5.0.md`). Running `.\apps\desktop\test\perf\capture-native-baseline.ps1 -Phase baseline` from an Administrator PowerShell is required to populate `p50`/`p95`/`max`.
2. **Incomplete Live WebView2 Accessibility & Visual Checks:** **`OPEN`** — Automated `200%` text scaling visual/clipping verification, live screen-reader speech/live-region narration, and WebView2 DevTools console/network error attachment were not instrumented in this session.
3. **Interactive Foreground Pointer Activation of `ComposerModelPicker`:** **`OPEN`** — While UIA `ExpandCollapsePattern`, `Space`, and `Ctrl+/` opened `ComposerModelPicker` cleanly, background-session synthetic mouse-click testing returned `False` when Windows prevented `SetForegroundWindow`; interactive foreground pointer verification by a human reviewer remains open.
4. **Targeted Live Trigger Coverage (`Restart Sidecar`, mid-stream `Stop`/`Esc`, markdown `https://` link):** **`OPEN`** in live WebView2 automation (verified in `happy-dom` unit tests and `cargo test`, not yet driven live in `run-runtime-baseline.ps1`).

### 6.2 Optional / Environment-Dependent Tests (`OPEN` / Skipped Offline)

1. **`packages/ai` Live Bifrost Integration Tests (`2` skipped):** Require a live Bifrost Docker container; offline suite passes `68/68`.
2. **`apps/sidecar` Live Bifrost Management Tests (`2` skipped):** Require a live Bifrost gateway; connection-scoped mock Bifrost tests pass offline.
3. **`apps/sidecar` Opt-In WSL2 Freehand Tests (`5` skipped):** Require `OPENAGENT_TEST_FREEHAND_WSL=1` with a non-root WSL2 user; host `Ubuntu` distro currently runs as `uid=0` (`root`) per `docs/architecture-coverage.md`.

### 6.3 Historical & Pre-Phase-1 Documentation / Skill Gaps (`OPEN`)

1. **Missing `.specify/` Directory & `.agents/skills/verify-openagent/SKILL.md`:** Absent on disk (referenced in `AGENTS.md` / `apps/desktop/AGENTS.md` / `docs/frontend-architecture.md`). Resolved to active root/desktop instructions, `docs/architecture/*.json`, and `package.json` checks until Phase 1 updates documentation.
2. **`docs/architecture/contracts.json` Legacy Route Drift:** Still lists unmounted `/v1/plugins` and `/v1/providers/:providerId/{connect,disconnect,oauth/*,device/*}` routes.
3. **Untracked GPUI Kit Skills & Unverified License Metadata:** `.agents/skills/{gpui,gpui-component,gpui-kit,gpui-kit-design-guides}` are untracked (`??`) and absent from `skills-lock.json` (Phase 1 deliverable).
4. **Historical `010` Desktop Failure Log:** `apps/desktop/specs/010-architecture-boundaries/evidence/baseline-desktop-tests.txt` (`22 pass / 15 fail`) is historical only and superseded by current `38/38`.

### 6.4 Authorized Limited Phase 0 Deferral (2026-12-14)

- **Authorization:** Project owner explicitly authorized proceeding to **Phase 1** on `2026-12-14` with a limited, explicit Phase 0 deferral.
- **Unresolved Checks Kept `OPEN` (Never Marked `PASS`):** All items in Sections 6.1, 6.2, and 6.3 remain explicitly **`OPEN`** (`elevated Windows ETW p95 baseline`, `200%` text scaling visual check, live screen-reader speech narration, WebView2 DevTools console/network attachment, interactive foreground pointer activation of `ComposerModelPicker`, live UIA triggers for `Restart Sidecar` / mid-stream `Stop` / `Esc` / external `https://` link, plus environment-dependent skips). All existing Phase 0 measurements (`runtime-baseline.json`, `run-runtime-baseline.ps1`, `mock-bifrost.ts`, and Section 5.1–5.2 counts) are preserved unmodified.
- **Mandatory Deferral Obligations:**
  1. **Complete legacy baseline before retirement:** Outstanding legacy baseline measurements (specifically elevated Windows ETW `p95` via `apps/desktop/test/perf/capture-native-baseline.ps1` and remaining live WebView2 checks) MUST be completed before the old React/Astryx/Tauri v2 frontend becomes unavailable (prior to Phase 9 cutover/cleanup).
  2. **Require full native verification before final cutover:** Full native GPUI Kit accessibility (WCAG 2.2 AA, keyboard-only operation, focus restoration, `200%` text scale, screen reader/UIA tree, reduced motion) and native performance verification (`p50`/`p95`/`max` + responsiveness) MUST pass before final cutover in Phases 7–9.

---

## 7. `ComposerModelPicker` UIA Investigation Summary

- **Observed Symptom:** In an earlier Phase 0 script pass (`task-231`), invoking `Select model` (`ComposerModelPicker.tsx`) via UIA `InvokePattern` (with fallback `SetFocus()` + `Enter` without window activation) did not open the model picker popover.
- **Root Cause (Verified in Installed `@astryxdesign/core` Source + Live WebView2):**
  1. `ComposerModelPicker` wraps `<Button label="Select model">` inside Astryx `<Popover>` (`apps/desktop/src/features/chat/components/ComposerModelPicker.tsx:214-237`).
  2. Astryx `Popover` (`apps/desktop/node_modules/@astryxdesign/core/dist/Popover/Popover.js:543-544`) programmatically sets `aria-haspopup="dialog"` and `aria-expanded` on the inner `<button>`.
  3. Chromium/WebView2's Windows UIA bridge maps `<button aria-haspopup="dialog" aria-expanded="...">` to **`ExpandCollapsePattern`** (plus `ScrollItemPattern`) rather than `InvokePattern`. Calling `InvokePattern` throws `Unsupported Pattern`.
  4. Testing directly in live WebView2 confirmed:
     - `ExpandCollapsePattern.Expand()` transitions `Collapsed -> Expanded` and opens `Window | 'Select model and provider'` (`Edit | 'Search models'`, `ListItem` + `Button` model rows, `Button | 'Close popover'`).
     - Focusing `Select model` and pressing `Space`, or pressing `Ctrl+/`, also opens the picker (`True`).
- **Implication for Verification & Migration:** Unit tests in `apps/desktop/test/chat-streaming.test.tsx` (`happy-dom`) exercise DOM click/keyboard handlers and **do not** expose or test Windows UIA pattern semantics (`ExpandCollapsePattern` vs `InvokePattern`). Future GPUI Kit `Popover`/`Combobox` work in Phases 2–7 MUST verify real Windows UIA roles/patterns and interactive foreground pointer/keyboard behavior in live windows rather than relying on headless unit tests alone.
