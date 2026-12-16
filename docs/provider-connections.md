# Provider connections

Settings → Models & Providers reads the authenticated catalog. A configured catalog entry means the gateway has registered it. Only an application connection with a current model list can run inference. Search is local. Unsupported authentication modes remain visible with connection actions disabled. Custom providers require a unique lowercase identifier, an HTTPS endpoint and an OpenAI or Anthropic compatible API.

## Runtime configuration

Supply BIFROST_MANAGEMENT_URL (server origin), BIFROST_MANAGEMENT_USERNAME, BIFROST_MANAGEMENT_PASSWORD and BIFROST_BASE_URL (inference endpoint) to the Sidecar through the trusted launch environment. The Bifrost process is deployed and operated outside OpenAgent: the desktop supervisor starts only the Sidecar and vault, and does not bootstrap, restart or probe the gateway. Without management credentials the catalog and connection routes fail closed with GATEWAY_NOT_CONFIGURED (503); with credentials that cannot reach the gateway they return GATEWAY_UNAVAILABLE (502). A Sidecar HTTP 200 therefore never means the gateway is ready; only a successful catalog or connection response does. Use a single gateway per protected data directory. The native desktop host (`apps/desktop/native/src/platform/vault.rs`) provides the authenticated loopback vault. Without it, connection operations fail closed. The former global provider listing (`GET /v1/providers`) and `/v1/providers/bifrost/models` routes are retired; `GET /v1/providers/catalog` is the only provider route, and Bifrost is never listed as a provider. A global virtual key cannot authorize Chat or Agent.

## Authenticated HTTP

All routes use the session bearer token and the existing origin checks. Connection IDs are local opaque identifiers. Never build routing IDs in the desktop UI.

| Method | Path | Body or result |
| --- | --- | --- |
| GET | /v1/providers/catalog | providers with id, displayName, kind and configured |
| GET | /v1/provider-connections | connections with id, providerId, displayName, kind, status, modelIds and optional stale or cleanupPending |
| POST | /v1/provider-connections | providerId, displayName, apiKey, optional baseURL and customBaseProvider. Returns a public connection |
| GET | /v1/provider-connections/:id/models | Cached connection models |
| POST | /v1/provider-connections/:id/models/refresh | Discover models, synchronize permissions and return the updated list |
| POST | /v1/provider-connections/:id/rotate | apiKey. Stage the replacement before switching |
| POST | /v1/provider-connections/:id/recover | Retry cleanup of incomplete or retired credentials |
| DELETE | /v1/provider-connections/:id | Revoke owned credentials and clear models; refused with 409 while cleanup is pending |
| POST | /v1/provider-connections/:id/delete | Delete a connection row that is already disconnected (after cleanup or recovery) |
| POST | /v1/chat/stream and /v1/agent/run | Supply connectionId and model alongside the conversation |

The Sidecar validates requests, rejects duplicates with HTTP 409 and never returns upstream error bodies. A lost mutation response triggers a read of current connections. Before trying again, inspect the resulting row. Recovery rolls back incomplete onboarding and finishes interrupted disconnects. During rotation it removes only the staged or retired key pair. The provider itself remains available for other clients.

## Storage and recovery

The protected lifecycle SQLite database holds connection metadata, endpoint identity and generated ownership references. Upstream keys go to the gateway. Each scoped virtual key uses a separate OS keychain entry. The credential field is transient and clears on submission; the native host stores keys in the OS keychain under `dev.openagent.desktop`. Neither local preferences nor the model picker store secrets.

Connecting → connected, or recovery-required on failure. Interrupted connecting and disconnecting records remain disabled. Choose **Retry credential cleanup** after restoring gateway and keychain access. Failed refresh retains the previous catalog as stale and blocks inference until refresh succeeds. A refresh that discovers no accessible models is treated as a failure: the previous model list and virtual-key permissions are kept and the connection becomes stale rather than silently losing its permissions. A failed replacement leaves the old connection usable. If cleanup is pending, retry cleanup before rotating again.

## Verification

Run the connection service and route tests in `apps/sidecar/test` and the desktop provider suites (`cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --test connections --test connections_ui --test providers_ui`). Native acceptance requires a fresh `openagent-native.exe` process after connecting, successful inference after reopening (credential continuity from the OS keychain), and clean shutdown. The Phase 8 rehearsal (`docs/gpui-migration/evidence/run-phase-8-rehearsal.py`) drives exactly that cycle; its last record is `docs/gpui-migration/phase-8-report.md`.
