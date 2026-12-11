# Contract: Sidecar Provider, Auth, Plugin & Discovery HTTP API (`apps/sidecar`)

All routes share Feature 03's strict middleware: Tauri/loopback `Origin` allowlist (`403 FORBIDDEN_ORIGIN`, `204` `OPTIONS` preflight) and constant-time `OPENAGENT_SIDECAR_TOKEN` Bearer authentication (`401 UNAUTHORIZED`). Invalid JSON/bodies return `400` (`INVALID_JSON` / `INVALID_REQUEST`). Never echo raw API keys, OAuth tokens, refresh tokens, or `codeVerifier` in any HTTP response or log.

## 1. Provider Connection Endpoints

- `GET /v1/providers`
  - Returns `200 OK`: `{ "providers": ProviderConnectionRecord[] }` combining built-ins (`openai`, `anthropic`, `google`, `openai-compatible`, `anthropic-compatible`) and registered plugins.
- `POST /v1/providers/:id/connect`
  - Auth mode `"apiKey"`: body `{ authMode: "apiKey", apiKey: string, baseURL?: string, defaultModel?: string, skipValidation?: boolean }`.
  - Validates credentials via provider adapter / `/models` probe (unless `skipValidation` or plugin allows validation override in offline tests), persists `VaultSecretPayload` to Rust vault (`Secret` wrapped in memory), saves non-secret `ProviderConnectionRecord` to `providers.json`, returns `200 OK` `{ "provider": ProviderConnectionRecord }`.
  - On credential validation failure -> sets `status: "error"`, does NOT persist invalid secret, returns `400` or `401` (`CONNECTION_VALIDATION_FAILED`) with structured `SidecarErrorResponse`.
- `POST /v1/providers/:id/disconnect`
  - Cancels active auth flows for `:id`, deletes secret from Rust vault, resets `ProviderConnectionRecord` to `status: "disconnected"`, invalidates remote cache, returns `200 OK` `{ "provider": ProviderConnectionRecord }`.

## 2. OAuth 2.0 PKCE & Device Authorization Endpoints

- `POST /v1/providers/:id/oauth/start`
  - Optional body `{ clientId?: string, authorizeUrl?: string, tokenUrl?: string, scopes?: string[], baseURL?: string, defaultModel?: string }` (server-side sidecar OAuth/device HTTP exchanges — `tokenUrl`, `deviceAuthorizationUrl`, local `/callback`, and offline test `authorizeUrl` — accept `https://` OR loopback `http://127.0.0.1` / `http://localhost` for deterministic offline tests, whereas Rust `open_external_url` always enforces `https://` only and rejects loopback HTTP). Never accepts `clientSecret`; non-secret `oauthClientId`/`oauthTokenUrl` persist on `ProviderConnectionRecord` for post-restart `60s` refresh.
  - Starts temporary loopback `127.0.0.1:0` `/callback` HTTP listener, generates PKCE verifier + `S256` challenge + `state`, returns `200 OK` `{ "flowId": string, "authorizeUrl": string, "redirectUri": string, "status": "pending" }`.
  - Callback handler validates `state`, exchanges `code` at `tokenUrl`, stores tokens (`VaultSecretPayload`) + `expiresAt` in Rust vault, updates `ProviderConnectionRecord` (`oauthClientId`, `oauthTokenUrl`) to `"connected"`, closes loopback server in `finally`, and renders safe HTML confirmation page.
- `GET /v1/providers/:id/oauth/status?flowId=<id>`
  - Returns `200 OK` `{ "flowId": string, "providerId": string, "status": AuthFlowStatus, "error"?: string, "provider"?: ProviderConnectionRecord }`.
- `POST /v1/providers/:id/device/start`
  - Optional body `{ clientId?: string, deviceAuthorizationUrl?: string, tokenUrl?: string, scopes?: string[], baseURL?: string, defaultModel?: string }`.
  - Calls device authorization endpoint, starts bounded background polling loop respecting `intervalSec`/`slow_down`/`expiresAt` (cancellable cleanly), returns `200 OK` `{ "flowId": string, "providerId": string, "userCode": string, "verificationUri": string, "verificationUriComplete"?: string, "intervalSec": number, "expiresAt": number, "status": "pending" }`.
- `GET /v1/providers/:id/device/status?flowId=<id>`
  - Returns current `DeviceFlowSession` status + `provider` once `"authorized"`.
- `POST /v1/providers/:id/device/cancel`
  - Body `{ flowId?: string }`. Cancels active device polling loop via `AbortController`, restores `"disconnected"` status, returns `200 OK` `{ "cancelled": true }`.

## 3. Plugin Lifecycle & Model Discovery Endpoints

- `GET /v1/plugins`
  - Returns `200 OK`: `{ "plugins": PluginSummary[] }`.
- `POST /v1/plugins`
  - Declarative HTTP registration of a custom compatible plugin: `{ id: string, name: string, kind: "openai-compatible" | "anthropic-compatible", baseURL: string, supportedAuthModes?: AuthMode[], supportsDiscovery?: boolean, staticModels?: DiscoveredModelRecord[] }`. Zero executable code/scripts accepted. Persists non-secret plugin metadata into `OPENAGENT_DATA_DIR/plugins.json` and auto-reloads on sidecar startup. Returns `201 Created` `{ "plugin": PluginSummary }`.
- `DELETE /v1/plugins/:id`
  - Unloads custom declarative/registered plugin, removes declarative entry from `OPENAGENT_DATA_DIR/plugins.json`, runs its `dispose()` hook in `finally`, returns `200 OK` `{ "unloaded": true }`.
- `GET /v1/providers/:id/models?refresh=<bool>`
  - Serves `DiscoveredModelCatalog` (`source: "cache" | "remote" | "static-fallback"`, `300s` default TTL). `refresh=true` bypasses cache, queries provider `/models` (or plugin `discoverModels`) using lazily resolved `Secret`-wrapped credentials, falls back gracefully to `staticModels` with `warning` on error.
- `POST /v1/providers/:id/models/refresh`
  - Forces immediate remote discovery refresh and returns `200 OK` `DiscoveredModelCatalog`.

## 4. `POST /v1/chat/stream` Integration

- When `provider` is passed and matches a `connected` (or refreshable OAuth) connection:
  - Sidecar lazily fetches secret from `SidecarSecretVault`, refreshes proactively if `<= 60s` to `expiresAt` (single-flight), wraps credential via `@openagent/ai` `Secret.make(...)`, resolves `@openagent/ai` provider/plugin `ModelRecord` (`defaultModel` fallback if `model` omitted), and streams `StreamEvent` frames.
  - When targeting a disconnected or `expired` provider without sidecar env credentials, fails with `400` (`PROVIDER_NOT_CONNECTED` / `PROVIDER_AUTH_EXPIRED`) before network AI execution.
