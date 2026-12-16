# Bifrost Lifecycle, Virtual Keys, and Reconciliation

Derived from `apps/sidecar/src/gateway/connection-service.ts`, `apps/sidecar/src/gateway/bifrost/`, and `docs/provider-connections.md`.

## 1. Scoped Virtual Key Contract (`virtual-keys.ts`)

Every connection-scoped virtual key payload enforces least privilege:

```typescript
// Matches apps/sidecar/src/gateway/bifrost/virtual-keys.ts
{
  name: `openagent-${keyId}`,
  is_active: true,
  allow_all_providers: false,
  provider_configs: [
    {
      ...(providerConfigId !== undefined ? { id: providerConfigId } : {}),
      provider,           // validated providerId
      weight: 1,
      allowed_models: modelIds,
      blacklisted_models: [],
      key_ids: [keyId],   // bound strictly to this connection's upstream key
    },
  ],
}
```

Inference requests attach the virtual key via the `x-bf-vk` header (`packages/ai/src/providers/bifrost.ts`), resolved lazily from `SidecarSecretVault` via `Secret.value(apiKey)`.

## 2. Failure & Reconciliation Matrix

| Operation | Failure Point | SQLite State After Failure | Recovery Path (`POST .../recover`) |
|---|---|---|---|
| `connect` | Before/during key or virtual-key creation | `status: "recovery-required"` + `pending` refs | Revokes partial Bifrost keys & vault entry, transitions to `disconnected` or cleans record |
| `models/refresh` | Discovery or permission sync fails | `stale: true`, previous `modelIds` retained | Re-run `POST /v1/provider-connections/:id/models/refresh`; inference stays blocked while `stale` |
| `rotate` | Staging new key pair fails | Old key pair stays active; `pending` holds staged refs | `recover` revokes staged keys; blocks another rotation until `pending` clears |
| `rotate` | Retiring old key pair fails after switch | New key pair active; `pending` holds retired refs | `recover` revokes retired keys and clears `pending` |
| `disconnect` | Bifrost revocation or vault delete fails | `status: "recovery-required"` + `pending` refs | `recover` finishes revoking owned keys and deleting vault secret |

## 3. Canonical Routing & Inference Gate (`model-resolver.ts`)

1. Reject `input.baseURL !== undefined || input.provider !== undefined` (`400 INVALID_REQUEST`).
2. Require `input.connectionId` and `input.model` (`400 MODEL_NOT_CONFIGURED`).
3. Verify connection exists, `status === "connected"`, `!stale`, and `modelIds.includes(model)` (`MODEL_NOT_ALLOWED` / `PROVIDER_NOT_CONNECTED`).
4. Fetch scoped virtual key from `SidecarSecretVault` at request time; rewrite model to `${providerId}/${model}` on the server.
