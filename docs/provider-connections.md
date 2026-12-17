# Provider connections

Settings → Models & Providers reads the authenticated catalog. A configured catalog entry means the gateway has registered it. Only an application connection with a current model list can run inference. Search is local. Unsupported authentication modes remain visible with connection actions disabled. Custom providers require a unique lowercase identifier, an HTTPS endpoint and an OpenAI or Anthropic compatible API.

## Custom provider Base URL semantics

The Base URL field takes the provider origin, for example `https://api.tokenrouter.com` or `https://gateway.example.com/openai`. Pinned Bifrost v2.6.0 constructs provider URLs by trimming trailing `/` from `network_config.base_url` and appending its own protocol path (`/v1/models`, `/v1/chat/completions` for OpenAI-compatible custom providers; `/v1/models`, `/v1/messages` for Anthropic-compatible custom providers). A base URL ending in `/v1` therefore becomes `/v1/v1/...` for OpenAI-compatible providers and usually fails model discovery with `Not found`; the sidecar preserves legitimate path prefixes instead of stripping `/v1` automatically.

Both the desktop contract (`is_valid_custom_base_url` in `apps/desktop/native/src/contracts/mod.rs`) and the sidecar (`validateProviderBaseURL` in `apps/sidecar/src/gateway/bifrost/schemas.ts`) parse URLs with a canonical URL parser and reject unsupported schemes, embedded credentials, queries, fragments, malformed hosts, local/private-use hostnames, and prohibited IP literals. Provider Base URL overrides are routed through the sidecar egress guard regardless of whether the connection is custom or a built-in provider with an override.

## Runtime configuration

In managed production mode, the desktop supervisor starts the pinned digest-verified Bifrost v2.6.0 container on loopback with a persistent gateway identity, dedicated restricted data directory, and keychain-held bootstrap credentials. It passes `BIFROST_MANAGEMENT_URL`, `BIFROST_MANAGEMENT_USERNAME`, `BIFROST_MANAGEMENT_PASSWORD`, `BIFROST_BASE_URL`, and `OPENAGENT_GATEWAY_ID` to the Sidecar through the trusted launch environment with Bun `.env` loading disabled. The managed gateway writes empty local pricing and model-parameter JSON files and pins Bifrost to those file URLs so startup does not depend on a remote pricing fetch; its bootstrap `config.json` is removed after readiness.

The external development flow requires explicit opt-in with `OPENAGENT_GATEWAY_MODE=external` and operator-provided `BIFROST_MANAGEMENT_*` / `BIFROST_BASE_URL`. Managed mode is the default even when inherited `BIFROST_*` variables exist. Without management configuration the catalog and connection routes fail closed with `GATEWAY_NOT_CONFIGURED` (503); when the gateway is unreachable they return `GATEWAY_UNAVAILABLE` (502). A Sidecar HTTP 200 therefore never means the gateway is ready; only a successful catalog or connection response does. Use a single gateway per protected data directory. The native desktop host (`apps/desktop/native/src/platform/vault.rs`) provides the authenticated loopback vault. Without it, connection operations fail closed. The former global provider listing (`GET /v1/providers`) and `/v1/providers/bifrost/models` routes are retired; `GET /v1/providers/catalog` is the only provider route, and Bifrost is never listed as a provider. A global virtual key cannot authorize any run.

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
| POST | /v1/agent/run | The unified agent execution path. Supply connectionId and model alongside the conversation |

The Sidecar validates requests, rejects duplicates with HTTP 409 and never returns upstream error bodies. A lost mutation response triggers a read of current connections. Before trying again, inspect the resulting row. Recovery rolls back incomplete onboarding and finishes interrupted disconnects. During rotation it removes only the staged or retired key pair. The provider itself remains available for other clients.

## Outbound destination enforcement

The sidecar owns a local HTTP CONNECT egress guard and configures every user-endpoint Bifrost provider (custom providers and built-in providers with a Base URL override) with `proxy_config` pointing at it. Each sidecar launch generates a random HTTP Basic credential for the guard and exposes it only as an internal credential-bearing loopback URL (`http://openagent:<token>@<host>:<port>`). `parseEgressProxyUrl` validates that shape and `buildProxyConfig` splits it into Bifrost `proxy_config.url` without credentials, `proxy_config.username`, and `proxy_config.password`, so Bifrost sends `Proxy-Authorization: Basic ...` on every CONNECT. Missing or mismatched credentials receive `407 Proxy Authentication Required` before any DNS resolution or upstream dial. The credential is never stored in connection SQLite or returned in sidecar responses; Bifrost redacts provider proxy passwords in its management API. Bifrost's own `allow_private_network=false` is not sufficient on its own: pinned v2.6.0 always permits loopback and does not classify CGNAT, documentation, benchmarking, multicast, or reserved ranges, and its save-time `ValidateExternalURL` check is not the connection-time dial path. Bifrost v2.6.0 does honor a per-provider HTTP proxy and its username/password proxy credentials, so every dial resolves the destination hostname at connection time through the guard, rejects the attempt if the hostname is local/private-use or any resolved address is non-public, and only connects to validated public IP literals. This covers model discovery, model refresh, connection testing and inference, and re-applies the guard proxy and current per-launch credential to existing connections after sidecar or guard restart.

Blocked destinations include IPv4/IPv6 loopback, private/RFC 1918, link-local, unspecified, multicast, documentation, benchmarking, CGNAT, Teredo/6to4/IPv4-mapped IPv6 and other reserved ranges, Docker host aliases and bridge gateways, host-local services, sidecar/vault/gateway loopback endpoints, and cloud metadata addresses. Mixed DNS answers are rejected if any address is prohibited, and a changed answer on a later connection is re-checked. Bifrost v2.6.0 OpenAI and Anthropic providers do not follow redirects; any provider that did would create a new CONNECT and pass through the guard again. Sidecar-side provider updates reject absolute `request_path_overrides` values because Bifrost treats scheme+dotted-host overrides as complete URLs.

The guard binds `127.0.0.1` and is reached by the managed container as `host.docker.internal`; the managed container run arguments pin `host.docker.internal:host-gateway`. In external development mode the guard is addressed as `127.0.0.1`, so an external gateway must run on the host to use user-supplied endpoints. If the guard or its proxy configuration is unavailable, user-endpoint operations fail closed.

## Gateway identity and connection binding

Every connection record persisted by a managed gateway is bound to the gateway's persistent `OPENAGENT_GATEWAY_ID`. A restarted instance with the same identity keeps its connection metadata and scoped credentials. A record bound to a different gateway identity cannot authorize inference, model refresh, rotation, recovery, or mutation from another managed gateway. In external mode only unbound records are visible; external scope cannot read, disconnect or delete managed records, and an active external record cannot be reused by a managed gateway. Legacy managed records that lack `gatewayId` are marked `recovery-required` (stale/disabled) until explicit recovery cleans up their owned upstream and virtual keys; the local record stays intact and no external gateway data is auto-deleted or modified. Disconnecting or deleting a record owned by another managed gateway clears only local secrets and the local row/status and does not revoke resources on the other gateway's Bifrost.

## Storage and recovery

The protected lifecycle SQLite database holds connection metadata, endpoint identity and generated ownership references. Upstream keys go to the gateway. Each scoped virtual key uses a separate OS keychain entry. The credential field is transient and clears on submission; the native host stores keys in the OS keychain under `dev.openagent.desktop`. Neither local preferences nor the model picker store secrets.

Connecting → connected, or recovery-required on failure. Interrupted connecting and disconnecting records remain disabled. Choose **Retry credential cleanup** after restoring gateway and keychain access. Failed refresh retains the previous catalog as stale and blocks inference until refresh succeeds. A refresh that discovers no accessible models is treated as a failure: the previous model list and virtual-key permissions are kept and the connection becomes stale rather than silently losing its permissions. A failed replacement leaves the old connection usable. If cleanup is pending, retry cleanup before rotating again.

## Verification

Run the connection service, egress guard and route tests in `apps/sidecar/test`, including the opt-in real container suites:

```bash
OPENAGENT_RUN_BIFROST_ACCEPTANCE_TESTS=1 bun test apps/sidecar/test/bifrost-acceptance.live.test.ts
OPENAGENT_RUN_SSRF_RUNTIME_TESTS=1 bun test apps/sidecar/test/ssrf-runtime.test.ts
```

The acceptance suite starts an isolated digest-pinned Bifrost v2.6.0 container with temp storage, controlled DNS answers, a TLS upstream fixture trusted through `SSL_CERT_FILE`, and the real sidecar routes, egress guard, SQLite connection store, vault, and Freehand inference bridge. It verifies connect, discovery/cache/refresh, streaming, cancellation, sidecar restart with a new guard port and rotated per-launch guard credential, rotation, crash recovery, cleanup recovery, reconnect, disconnect/delete cleanup, and Freehand inference accounting; it also asserts the guard credential is absent from sidecar connect responses and redacted in Bifrost management provider responses. The SSRF suite verifies blocked loopback, mixed DNS, rebind-style answers and literal loopback destinations receive zero canary connections through the real gateway, an authorized public fixture tunnel still discovers models (including path prefixes), and a redirect to a prohibited destination sends nothing to the canary. The egress guard unit suite verifies 407 rejection without DNS lookup or dial for missing or wrong credentials, unique per-launch proxy URLs, destination policy, and malformed CONNECT handling.

Run the desktop provider suites (`cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --test connections --test connections_ui --test providers_ui`). Managed container lifecycle acceptance is opt-in: `OPENAGENT_RUN_GATEWAY_CONTAINER_TESTS=1 cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --test gateway_container -- --ignored --test-threads=1`. Native acceptance requires a fresh `openagent-native.exe` process after connecting, successful inference after reopening (credential continuity from the OS keychain), and clean shutdown. The Phase 8 rehearsal (`docs/gpui-migration/evidence/run-phase-8-rehearsal.py`) drives exactly that cycle; its last record is `docs/gpui-migration/phase-8-report.md`.
