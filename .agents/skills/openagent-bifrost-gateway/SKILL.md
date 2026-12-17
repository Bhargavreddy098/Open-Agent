---
name: openagent-bifrost-gateway
description: Use when modifying Bifrost management APIs, provider catalog, custom providers, upstream keys, scoped virtual keys, model discovery, permission sync, canonical routing IDs, inference resolution, key rotation, revocation, or recovery/reconciliation in apps/sidecar/src/gateway/ or model-resolver.ts.
license: OpenAgent-Internal
---

# OpenAgent Bifrost Gateway Integration

## Scope and Non-Scope

- **In scope:** `apps/sidecar/src/gateway/` (`catalog-service.ts`, `connection-service.ts`, `connection-contracts.ts`, `connection-schemas.ts`, `connection-store.ts`, `bifrost/*`), `apps/sidecar/src/model-resolver.ts`, `apps/sidecar/src/connection-routes.ts`, and `packages/ai/src/providers/bifrost.ts`.
- **Out of scope:** OS keychain storage mechanics (`apps/desktop/native/src/platform/vault.rs` & `keychain.rs`), SQLite PRAGMA/transaction fundamentals (`openagent-sqlite-durability`), and Freehand relay/budget ledger (`openagent-freehand-acp`).

## Core Engineering Concepts

1. **Single Gateway Authority:** Bifrost (`BIFROST_MANAGEMENT_URL` + `BIFROST_MANAGEMENT_USERNAME` + `BIFROST_MANAGEMENT_PASSWORD` + `BIFROST_BASE_URL`) is the sole inference gateway. `BifrostManagementClient` authenticates over HTTPS or loopback HTTP only (`localhost`, `127.0.0.1`, `[::1]`) with clean origin URLs (no embedded credentials, query, or hash).
2. **Scoped Virtual Keys (`x-bf-vk`):** Every OpenAgent provider connection provisions an owned upstream key (`openagent-<uuid>`) in Bifrost and a **connection-scoped** virtual key (`allow_all_providers: false`, `provider_configs` pinned to `provider`, `key_ids: [keyId]`, and explicit `allowed_models`). Global `BIFROST_VIRTUAL_KEY` cannot authorize Chat or Agent runs when connections are active.
3. **Canonical Routing IDs (Server-Side Only):** Clients pass opaque `connectionId` + `model`. The desktop UI never constructs routing IDs or supplies `baseURL`/`provider` overrides (`resolveSidecarModel` rejects `input.baseURL` or `input.provider`). The sidecar builds `${providerId}/${model}` only after verifying the connection is `connected`, non-`stale`, and `model` is in `modelIds`.
4. **Stage-Before-Switch Rotation & Explicit Recovery:** Connection lifecycle states (`connecting`, `connected`, `recovery-required`, `disconnected`) and `pending` cleanup metadata survive crashes and uncertain network writes.

## Mandatory Architectural Rules

- **Fail-closed storage:** Without the authenticated Rust loopback vault (`HttpSecretVault` or test `SidecarSecretVault`), provider connection operations fail closed. Never store upstream API keys or virtual keys in SQLite (`connections.sqlite`/`lifecycle.sqlite`), logs, or desktop preferences.
- **Exclusive per-connection mutations:** Serialize `connect`, `rotate`, `refresh`, `recover`, and `disconnect` per `connectionId` via `runExclusive` (returning `409 CONNECTION_CONFLICT` on overlap).
- **Never leak upstream error bodies:** Validate Bifrost management responses via `gateway/bifrost/schemas.ts`; surface sanitized `SidecarRequestError` codes (`GATEWAY_UNAVAILABLE`, `CONNECTION_CONFLICT`, etc.) without forwarding raw upstream bodies or secrets.
- **Custom providers:** Require a unique lowercase identifier (`validateCustomProviderId`), HTTPS (or loopback HTTP) `baseURL`, and OpenAI or Anthropic compatible `customBaseProvider`.

See [references/bifrost-lifecycle-and-reconciliation.md](references/bifrost-lifecycle-and-reconciliation.md) for the full connect, model-discovery, rotation, uncertain-write reconciliation, and disconnect state transitions.

## Implementation Workflow

1. **Validate inputs & origin:** Reject duplicate provider connections (`409`), forbidden credential fields, or untrusted `baseURL` values before any gateway call.
2. **Persist intent first:** Write `connecting` / `pending` metadata to `SqliteConnectionStore` before mutating Bifrost or the vault so lost responses remain recoverable.
3. **Execute gateway + vault sequence:** Register provider (builtin or custom) -> create upstream key -> discover models -> create scoped virtual key (`syncVirtualKeyPermissions`) -> store virtual key in Rust vault -> mark `connected`.
4. **Verify permissions:** Assert discovered models match virtual key permissions (`assertModelsAccessible`, `assertModelPermissionsMatch`) before allowing inference.

## Security & Failure Recovery

- **Uncertain write outcomes:** If a mutation response is lost or times out, clients re-read `GET /v1/provider-connections` before retrying; `connecting` and `disconnecting` records remain disabled for inference.
- **Refresh failure:** Retain the previous `modelIds` with `stale: true` and block inference until `POST /v1/provider-connections/:id/models/refresh` succeeds.
- **Rotation failure:** Stage the new upstream key + virtual key first; if staging fails, keep the existing key pair active and record `pending` cleanup for `POST /v1/provider-connections/:id/recover`.
- **Disconnect / recovery:** Revoke only OpenAgent-owned keys (`openagent-*`), leaving the Bifrost provider itself intact for other clients.

## Production Acceptance Checklist

- [ ] Canonical `${providerId}/${model}` routing built exclusively server-side from verified `connected` + non-`stale` records.
- [ ] `allow_all_providers: false` and explicit `allowed_models` enforced on every virtual key.
- [ ] `connecting` / `stale` / `cleanupPending` / `recovery-required` states block unsafe inference and recover deterministically.
- [ ] Gateway unit tests (`bifrost-*.test.ts`, `provider-connections.test.ts`, `provider-*-routes.test.ts`) pass offline; live tests stay opt-in behind `BIFROST_RUN_LIVE_MANAGEMENT_TESTS=1`.

## Authoritative References

- [references/bifrost-lifecycle-and-reconciliation.md](references/bifrost-lifecycle-and-reconciliation.md)
- Architecture & specs: `docs/provider-connections.md`, `apps/sidecar/src/gateway/`, `apps/sidecar/src/model-resolver.ts`
- Bifrost documentation: https://docs.getbifrost.ai/
