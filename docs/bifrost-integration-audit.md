# Bifrost integration audit (end-to-end)

Date: 2026-12-16 · Base revision: `a185ecd` (plus the in-progress provider-connection work already in the tree) · Stack preserved: Rust + GPUI Kit desktop (`apps/desktop/native`), TypeScript + Bun sidecar (`apps/sidecar`), `@openagent/ai` (`packages/ai`), upstream MaximHQ Bifrost pinned at `transports/v2.6.0` (external process), Microsoft Freehand (external process + `integrations/freehand`), SQLite (`connection-store.ts`), OS keychain via the desktop vault server.

This audit treated prior "PASS" reports and green suites as hypotheses. Every claim below was re-established against source at `a185ecd` + working tree, the pinned upstream Bifrost Go source (sparse clone of `maximhq/bifrost` at tag `transports/v2.6.0`), and commands run in this session.

## 1. Architecture

```
 GPUI desktop (apps/desktop/native)          Sidecar (apps/sidecar, 127.0.0.1:0)              External processes
 ──────────────────────────────────          ─────────────────────────────────────             ──────────────────
 Chat / Agent UI  ──► transport/mod.rs ──►  server.ts ──► connection-routes.ts ──┐
 Providers UI     ──► (Bearer sidecarToken)  provider-routes.ts (catalog only)   │
                                             model-resolver.ts                    ▼
 platform/host.rs ─► platform/vault.rs       gateway/connection-service.ts ──► gateway/bifrost/client.ts (Basic mgmt auth)
   VaultServer (loopback, token)                │       │                              │
 platform/supervisor.rs                         │       ├─ gateway/connection-store.ts  ▼   Bifrost v2.6.0 (operator-run)
   spawns Bun sidecar                           │       │    (SQLite: ids, status,     /api/providers, /api/providers/{p}/keys,
   with OPENAGENT_SIDECAR_TOKEN,                │       │     public metadata, stale)  /api/governance/virtual-keys, /api/models
   OPENAGENT_VAULT_URL, OPENAGENT_VAULT_TOKEN   │       └─ secret-vault.ts ──► vault.rs (OS keychain dev.openagent.desktop)
                                                │
                                  harness/freehand/inference-bridge.ts ──► @openagent/ai (ChatCompletions, x-bf-vk)
                                                                               │
                                                                               ▼
                                                                    Bifrost /v1/chat/completions (per-connection VK)
 integrations/freehand/loopback_relay.py ──► Freehand bridge token ──► inference-bridge
```

- Bifrost management credentials (`BIFROST_MANAGEMENT_URL`, `BIFROST_MANAGEMENT_USERNAME`, `BIFROST_MANAGEMENT_PASSWORD`) are read only by the sidecar from its launch environment. The desktop never sees them and never talks to the gateway directly.
- The desktop is never given a provider secret, virtual key, or management password. `ConnectionInput.apiKey` travels desktop → sidecar over loopback with the sidecar bearer token, then sidecar → vault (OS keychain) and sidecar → Bifrost provider-key API; responses never include credential fields (`ProviderConnection` in `apps/desktop/native/src/transport/contracts/mod.rs` and sidecar `PublicConnection` both omit them).

## 2. Credential model (distinct secrets)

| Secret | Issuer / storage | Used by | Never exposed to |
| --- | --- | --- | --- |
| Upstream provider API key | User → vault (`provider:openagent-<uuid>`) + Bifrost key `value` | Sidecar writes, Bifrost applies upstream | Desktop UI/DTOs, logs, Freehand |
| Bifrost management Basic auth | Operator env | Sidecar `BifrostManagementClient` only | Desktop, Freehand, responses |
| Connection-scoped virtual key (`sk-bf-…`) | Bifrost `POST /api/governance/virtual-keys`, value stored in vault (`vk:<connectionId>`) | Sidecar resolves per request; desktop never receives it | Desktop, Freehand |
| Sidecar session token | Desktop supervisor generates, passes via env, held in memory | Desktop → sidecar `Authorization: Bearer` | Freehand, browser |
| Vault token | Desktop `VaultServer::rotate_token()` per sidecar spawn | Sidecar → loopback vault HTTP | Gateway, Freehand |
| Freehand bridge token | Sidecar harness | Freehand relay → `inference-bridge` | Gateway, desktop |
| Egress guard proxy credential | Sidecar random per-launch token, passed as Bifrost provider `proxy_config.username` / `proxy_config.password` | Bifrost CONNECT to sidecar egress guard | Desktop UI/DTOs, SQLite, logs, Freehand |

No global virtual key path remains for inference: `model-resolver.ts` `resolveSidecarModel` for `/v1/chat/stream` and `/v1/agent/run` requires `connectionId` and resolves that connection's VK. The legacy global-key provider routes were removed in this audit (BIF-02).

## 3. Request / credential flow (connect → chat)

Connect (`POST /v1/provider-connections`):
1. Sidecar validates `providerId` against catalog `isValidProviderId`, rejects duplicates (409), validates `baseURL` (HTTPS, no userinfo/query/fragment).
2. `connection-service.connect`: discovery precheck against Bifrost; vault stores upstream key (`provider:<uuid>`); Bifrost `POST /api/providers` (custom) + `POST /api/providers/{p}/keys`; `discoverModels` (`POST refresh-models`, checks redacted key `enabled && status === "success"`, then `GET /api/models?provider&keys&limit=0`); creates scoped VK (`allowed_models = discovered`, `key_ids = [upstreamKeyId]`, `allow_all_keys:false`); vault stores VK (`vk:<id>`); SQLite row becomes `connected`.
3. Failures roll back owned artifacts (keys/VK/provider) and leave `cleanupPending` for recovery; no secret is echoed in errors (mapped to safe messages).

Chat (`POST /v1/chat/stream`, `/v1/agent/run`):
1. Sidecar validates body: rejects `provider`/`baseURL` overrides, requires `connectionId` + `model`.
2. `resolveCredential(connectionId, model)` rejects stale/disabled/unknown/not-allowed models; loads VK from vault only (fail-closed).
3. `@openagent/ai` `bifrost` provider sends `x-bf-vk: <scoped VK>`, no `Authorization`, to `BIFROST_BASE_URL`; SSE text/reasoning/usage/tool-call and mid-stream error events are surfaced.

Freehand bridge: `harness/freehand/inference-bridge.ts` validates the request body against a fixed allowlist/forbidden-key set, rejects model overrides, routes only through the pinned connection list, enforces timeouts, watchdog and abort, and fails closed on unauthorized calls.

## 4. Upstream contract verification (pinned `transports/v2.6.0`)

Verified against the actual Go source at the tag (not memory):
- Providers/keys/refresh/models/virtual-key routes used by `apps/sidecar/src/gateway/bifrost/client.ts` match `transports/bifrost-http/handlers/{providers,governance}.go` route registration.
- `PUT /api/providers/{provider}` requires the full config and rejects `keys`; `providers.ts` spreads the existing config and omits `keys` — correct.
- `GET /api/models` defaults `limit` to 5, but the sidecar sends `limit=0` (`apps/sidecar/src/gateway/bifrost/models.ts:19`); Bifrost's `listManagementModels` only truncates when `Limit > 0` — full catalog returned. (Suspected truncation defect rejected.)
- Key discovery status: `schemas.Key.Status` (`core/schemas/account.go:165`) is set to `KeyStatusSuccess` by `core/providers/utils/utils.go` on list-models, persisted and returned by `GetProviderKeyRedacted`, so the sidecar's `status === "success"` gate matches real v2.6.0 behavior.
- `VirtualKey` `provider_configs[].allowed_models` is a Bifrost `WhiteList` where `[]` means deny-all and `["*"]` means all; the sidecar always syncs a concrete non-empty list (see BIF-01) and passes the exact `key_ids` — VK is deny-by-default and connection-scoped.
- Network hardening: `providers.ts:15` sets `allow_private_network: false`; Bifrost `NetworkConfig` defaults match the sidecar's explicit values.

## 5. Issue register

| ID | Severity | Component | Location | Observed | Expected | Root cause | Reproduction | Fix | Regression test |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| BIF-01 | Medium (P1 correctness/authorization) | Sidecar connection lifecycle | `apps/sidecar/src/gateway/connections/service.ts:273-282` | `refreshModels` with zero discovered models called `syncVirtualKeyPermissions({modelIds: []})`, overwriting the VK `allowed_models` with `[]` (deny-all) and persisting an empty, non-stale catalog; the promise resolved | Reject the refresh like `connect` does, keep previous `modelIds` and VK permissions, mark connection `stale` | Empty-discovery guard existed only in the connect path (`connection-service.ts:197`), not in refresh | `provider-connections.test.ts` "a refresh that discovers no models keeps the previous catalog and permissions" — failed pre-fix (`Received promise that resolved`) | Throw `No accessible models` before syncing; catch marks `stale: true` | Same test, now passing |
| BIF-02 | Medium (P2 surface/hygiene) | Sidecar routes + model resolver | `apps/sidecar/src/gateway/routes.ts`, `apps/sidecar/src/agent/model.ts`, `apps/sidecar/src/server.ts` | `GET /v1/providers` (listed `bifrost` as a provider), `GET /v1/providers/bifrost/models`, `POST /v1/providers/bifrost/models/refresh` still mounted, backed by a global `BIFROST_VIRTUAL_KEY` via `gatewayConfig()`; dead helper `isSupportedProvider` | Bifrost is internal; no provider route may use a global VK; catalog route is the only provider surface | Legacy route module was kept during migration "for compatibility" after tests moved to connection routes | `providers.test.ts` rewritten to expect 404 on all retired paths + zero upstream fetches — failed pre-fix (`Received: 200`) | Removed the three legacy handlers, `gatewayConfig`, `isSupportedProvider`; simplified `handleProviderRoutes` to `GET /v1/providers/catalog` | `providers.test.ts`, updated `provider-catalog-routes.test.ts` and `bifrost-resolver.test.ts` |
| BIF-03 | Low (P3 docs drift) | Architecture contract | `docs/architecture/contracts.json` | Declared 14 routes that do not exist in the sidecar (legacy `GET /v1/providers`, `/v1/providers/:providerId/{connect,disconnect,oauth/*,device/*,models,models/refresh}`, `/v1/plugins*`) and omitted the new `POST /v1/provider-connections/:id/delete` | Contract lists only mounted routes | Contract updated for Phase 9 cutover but not reconciled with the actual route table | Compare `contracts.json` paths with `grep` in `apps/sidecar/src` | Removed 14 stale entries, added the delete route (31 routes total), fixed JSON trailing comma | `scripts/architecture/architecture.test.ts` 16 pass 0 fail |
| BIF-04 | Low (P3 docs) | Architecture ownership | `docs/architecture/ownership.json:174` | Consumer contract text still cited "legacy /v1/providers compatibility routes" | Describe the real surface | Doc not updated with BIF-02 | grep "legacy /v1/providers" | Updated to `/v1/provider-connections`, `/v1/provider-connections/:id/delete`, `/v1/providers/catalog` | `bun run check:arch` fatal=0 exitCode=0 |
| BIF-05 | Low (P3 hygiene) | Repo contents | tracked `__pycache__/*.pyc` (2 files from `a185ecd`) | Bytecode artifacts tracked and deleted in the working tree | No build artifacts tracked | `__pycache__` was not ignored before the Phase 9 commit; now ignored by `.gitignore:17-18` | `git status --porcelain` shows ` D` entries | Deletion staged in the working tree (pending commit) | `git status` |
| BIF-06 | High (P1 operational, RESOLVED in Slice 2) | Gateway lifecycle | `apps/desktop/native/src/platform/sidecar.rs`, `apps/sidecar/src/gateway/connections/service.ts` (`managementClient`) | Desktop supervises only the sidecar + vault; Bifrost is not started, restarted, or health-probed by the app; management env must come from the operator. Sidecar readiness is only its HTTP listener | Documented/decided gateway lifecycle with readiness signal | Bifrost is an external service pinned at `transports/v2.6.0`; app-managed bootstrap was never implemented | Start the app without Bifrost env → catalog returns 503 `GATEWAY_NOT_CONFIGURED`, connections 503/502; with env but gateway down → 502 `GATEWAY_UNAVAILABLE` | Not fixed (out of scope: no architecture expansion). Documented in `docs/provider-connections.md`: sidecar HTTP 200 never implies gateway readiness; only catalog/connection success does. Fail-closed behavior verified by existing tests | Existing route tests (`GATEWAY_NOT_CONFIGURED`/`GATEWAY_UNAVAILABLE`) |
| BIF-07 | Medium (P2 security, RESOLVED in Slice 4) | Custom base URL validation and outbound SSRF enforcement | `apps/sidecar/src/gateway/egress-guard.ts`, `gateway/bifrost/schemas.ts`, `providers.ts`, `connection-service.ts`, native `contracts/mod.rs` | Pinned Bifrost v2.6.0 `allow_private_network=false` always allows loopback and does not classify CGNAT/documentation/benchmarking/multicast/reserved ranges; save-time `ValidateExternalURL` is not connection-time enforcement | Connection-time destination policy must block prohibited ranges/hostnames on every dial, including discovery/refresh/inference | No connection-time policy existed outside Bifrost's partial checker and sidecar validated URL shape only | Verified against pinned source and live container probe; runtime suite `ssrf-runtime.test.ts` against isolated Bifrost container | Sidecar-owned HTTP CONNECT egress guard configured as per-provider `proxy_config`; canonical URL validation in native and sidecar; reject absolute `request_path_overrides`; connection record gateway identity binding | `egress-guard.test.ts` (11 pass), `ssrf-runtime.test.ts` opt-in runtime (1 pass, zero canary connections), `provider-connections.test.ts` gateway identity/legacy recovery tests, native `connections.rs` URL tests |
| BIF-08 | Medium (P2 security, RESOLVED in Slice 6) | Loopback egress guard authentication | `apps/sidecar/src/gateway/egress-guard.ts`, `gateway/bifrost/schemas.ts`, `providers.ts`, `server.ts`, `apps/sidecar/test/gateway/egress-guard.test.ts` | Loopback HTTP CONNECT guard accepted any same-user local CONNECT and could be used to reach public destinations without the managed gateway | Only the sidecar-managed Bifrost provider proxy configuration with a per-launch credential may use the guard | Guard bound `127.0.0.1` with no proxy authentication | Unit test missing/wrong `Proxy-Authorization` returns 407 before DNS/dial; live acceptance restart rotates credential and verifies redaction/no leak | Generated random per-launch Basic credential, validated with timing-safe compare, split into Bifrost `proxy_config.username` / `proxy_config.password`, re-applied on restart | `egress-guard.test.ts` credential tests (11 pass), `provider-connections.test.ts` proxy re-application/validation, `bifrost-custom-provider.test.ts` proxy config/URL validation, live acceptance 91 expect |
| ENV-01 | Info (external) | Skill governance | `.agents/skills/THIRD_PARTY_NOTICES.md`, untracked `.agents/skills/*` | During this session an external skills install modified the notice file and added skill directories, so `scripts/skills/check.ts` now reports `SKILL-HASH-MISMATCH` (1 violation) and two `scripts/skills/skills.test.ts` cases fail | Unmodified installer state | External tooling, not this audit | `bun run lint` | Not touched (out of scope, user-owned files) | — |
| ENV-02 | Info (external) | Live test env | repo-root `.env` (created 2026-12-16 10:04, gitignored by `.env*`) | Root `bun test` loads live `BIFROST_BASE_URL`/`BIFROST_VIRTUAL_KEY`, so `packages/ai/test/integration/bifrost-tools.test.ts` runs and fails HTTP 404 against the configured gateway model | Env-gated live tests run only when a matching gateway/model is configured | Environment file created after the cutover commit; gateway does not serve that model | `bun test packages/ai/test/integration/bifrost-tools.test.ts` → AIError 404 | Not touched; package-scoped `bun run --cwd packages/ai test` skips both live tests (2 skip) | — |

## 6. Root-cause analysis

- **BIF-01** is a parity gap: onboarding and refresh both discover models and sync VK permissions, but only onboarding rejected an empty result. Because Bifrost interprets an empty `allowed_models` whitelist as deny-all, the failure mode was silent loss of authorization plus an empty catalog that looked healthy. The correct invariant — "never sync an empty permission set; fail and retain previous state as stale" — now holds on both paths.
- **BIF-02** is unfinished retirement: when connection-scoped credentials replaced global-key access, the old provider listing/model routes were left mounted "for compatibility" and continued to read a global `BIFROST_VIRTUAL_KEY`. They contradicted two guarantees (no global VK fallback for user traffic; Bifrost not user-visible) and had no remaining consumer in the desktop. Removing them also removed dead resolver code.
- **BIF-03/04** are documentation drift: the architecture contract described a route table from the pre-connection-scoped era and missed the route added by the in-progress delete-connection work.
- **BIF-06/07/08** were deliberate gaps at audit time: the gateway was operator-run, its network policy was gateway-enforced, and the loopback guard had no authentication. They were closed by Slices 2, 4, and 6 respectively (managed container supervision, connection-time egress policy, and per-launch guard authentication).

## 7. Changes made (minimal)

Modified:
- `apps/sidecar/src/gateway/connections/service.ts` — reject empty discovery in `refreshModels` before VK sync.
- `apps/sidecar/src/gateway/routes.ts` — catalog-only route handler; removed legacy global-key handlers.
- `apps/sidecar/src/server.ts` — updated `handleProviderRoutes` call.
- `apps/sidecar/src/agent/model.ts` — removed `gatewayConfig` and `isSupportedProvider`.
- `apps/sidecar/test/gateway/provider-connections.test.ts` — regression test for BIF-01.
- `apps/sidecar/test/agent/providers.test.ts` — rewritten to assert retired routes are 404 with zero upstream calls and no secret echo.
- `apps/sidecar/test/gateway/provider-catalog-routes.test.ts` — legacy endpoint test now asserts 404 under management env.
- `apps/sidecar/test/gateway/bifrost-resolver.test.ts` — removed `isSupportedProvider` test/import.
- `docs/architecture/contracts.json` — 14 stale routes removed, `POST /v1/provider-connections/:id/delete` added.
- `docs/architecture/ownership.json` — consumer contract text corrected.
- `docs/provider-connections.md` — documents retired provider routes, gateway lifecycle/readiness semantics, `/delete`, and the empty-refresh rule.
- `docs/bifrost-integration-audit.md` — this report.

Deleted: none in source. Working-tree deletions of two tracked `__pycache__/*.pyc` files (BIF-05) remain staged for commit. No file under `packages/ai`, `apps/desktop/native`, or `integrations/freehand` was modified.

## 8. Verification evidence (commands run in this session)

| Command | Result |
| --- | --- |
| Targeted tests before fixes (`provider-connections`, `providers`, `provider-catalog-routes`, `bifrost-resolver`) | 16 pass, **3 fail** (expected red state for BIF-01/02) |
| Same targeted tests after fixes | **19 pass, 0 fail**, 95 expect() |
| `bun run --cwd apps/sidecar test` | **152 pass, 7 skip** (2 live Bifrost, 5 opt-in WSL2 Freehand), **0 fail**, 1156 expect(), 24 files |
| `bun run --cwd packages/ai test` | **68 pass, 2 skip**, **0 fail**, 505 expect(), 25 files |
| `bun test scripts/architecture/architecture.test.ts` | **16 pass, 0 fail** |
| `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked -j 2` | **110 passed, 0 failed**, exit 0 |
| `bun run typecheck` | exit 0 (ai + sidecar + scripts) |
| `bun run scripts/lint.ts` | Lint passed (141 TypeScript files) |
| `bun run check:arch` | fatal=0 advisory=2 filesAnalyzed=141 edgesAnalyzed=685 cycles=2 exitCode=0 |
| `bun run lint` | fails only at `scripts/skills/check.ts` (ENV-01 external drift, 1 violation); lint and arch portions pass |
| `bun test` (repo root) | 240 pass, 8 skip, **3 fail** = 2× ENV-01 skills fixtures + 1× ENV-02 live-gateway 404; all sidecar/packages-ai tests embedded in that run pass |

Live runtime caveat superseded in Slice 5: the managed path now has live evidence against the real pinned Bifrost v2.6.0 container, including the isolated-container acceptance workflow in `apps/sidecar/test/gateway/bifrost-acceptance.live.test.ts` and the SSRF runtime suite in `apps/sidecar/test/gateway/ssrf-runtime.test.ts`. See `docs/bifrost-integration-status.md` for commands, results, and residual risks.

## 9. Remaining blockers (OPEN)

BIF-06, BIF-07, and BIF-08 were closed by Slice 2, Slice 4, and Slice 6 respectively; the managed production path is verified through Slice 6. See `docs/bifrost-integration-status.md` for evidence and residual risks.

1. **External development live credentials** — the operator-opt-in external workflow test still needs `BIFROST_RUN_LIVE_WORKFLOW_TESTS=1` with `BIFROST_TEST_UPSTREAM_URL`, `BIFROST_TEST_UPSTREAM_API_KEY`, and `BIFROST_TEST_EGRESS_PROXY_URL` in the credential-bearing guard form `http://openagent:<token>@<host>:<port>`; those variables are not configured in this workspace.
2. **ENV-01** — reconcile `.agents/skills/THIRD_PARTY_NOTICES.md` and the new skill directories with `scripts/skills/skills-manifest.json` if the external installer state drifts again; the current `bun run lint` passes with 0 skill violations.
3. **ENV-02** — remove or correct the stale model in the local `.env` if live tests are expected to pass at repo root.
4. **Pending commit** — Slices 1-6, docs, and the staged release package are uncommitted working-tree changes on top of `49f9474`; the staged package records `workingTreeDirty: true` until review/commit.

## 10. Verdict

**VERIFIED for the managed production path through Slice 6.**

Verified with observed evidence: upstream API contract conformance against pinned Bifrost `transports/v2.6.0`; credential separation and fail-closed behavior; connection-scoped VK routing with no global-key fallback; the original audit code/contract defects reproduced, fixed, and covered by regression tests; managed gateway lifecycle/readiness (BIF-06), runtime SSRF enforcement (BIF-07), authenticated per-launch egress guard credential (BIF-08), and the full opt-in acceptance workflow for connect, discovery, streaming, cancellation, restart, rotation, crash recovery, cleanup, and Freehand inference against real Bifrost v2.6.0 containers; deterministic managed startup and stale `TIME_WAIT` port handling; full sidecar, `packages/ai`, architecture, desktop Rust, live container, SSRF runtime, packaging, typecheck, and lint gates green.

Not verified in this session: a third-party external provider account through the operator-opt-in external development flow (credentials not configured). External development mode is not the managed production path.
