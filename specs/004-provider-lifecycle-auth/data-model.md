# Data Model & State Transitions: Feature 04 (`004-provider-lifecycle-auth`)

**Date**: 2026-12-08 | **Spec**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/004-provider-lifecycle-auth/spec.md)

## 1. Rust Keychain, Vault & IPC Entities (`apps/desktop/src-tauri`)

### 1.1 `TypedErrorCode` Extensions (`error.rs`)
Extends Feature 03's `TypedErrorCode` with:
- `"KeychainError"`
- `"VaultStartupFailed"`
- `"InvalidExternalUrl"`
- `"BrowserOpenFailed"`

### 1.2 `VaultSecretPayload` (Rust `vault.rs` / OS Keychain Payload JSON)
Stored encrypted inside OS credential storage under `service = "dev.openagent.desktop"`, `account = "provider:{providerId}"`. Never returned via Tauri IPC to React.
- `apiKey?: string`
- `accessToken?: string`
- `refreshToken?: string`
- `expiresAt?: number` (epoch ms)
- `tokenType?: string`

### 1.3 `ExternalUrlRequest` (`commands.rs`)
- `url: string` (validated strictly to start with `https://`, valid non-empty host, zero whitespace/control characters, zero shell metacharacters)

## 2. Sidecar Provider Lifecycle, Auth, Plugins & Discovery (`apps/sidecar`)

### 2.1 Enumerations
- `ProviderConnectionStatus`: `"disconnected" | "connecting" | "connected" | "error" | "expired"`
- `AuthMode`: `"apiKey" | "oauthPkce" | "deviceCode" | "none"`
- `AuthFlowStatus`: `"pending" | "authorized" | "cancelled" | "failed" | "expired"`
- `ModelDiscoverySource`: `"remote" | "cache" | "static-fallback"`

### 2.2 `ProviderConnectionRecord` (Persisted non-secret JSON in `providers.json`)
- `providerId: string`
- `name: string`
- `source: "builtin" | "plugin"`
- `authMode: AuthMode`
- `supportedAuthModes: ReadonlyArray<AuthMode>`
- `status: ProviderConnectionStatus`
- `baseURL?: string`
- `defaultModel?: string`
- `connectedAt?: number` (epoch ms)
- `expiresAt?: number` (epoch ms)
- `oauthClientId?: string` (optional non-secret public OAuth client ID override retained for post-restart `60s` refresh)
- `oauthTokenUrl?: string` (optional non-secret OAuth token URL override retained for post-restart `60s` refresh)
- `lastError?: string`
- **Security invariant**: Zero `apiKey`, `accessToken`, `refreshToken`, or `clientSecret` properties may exist in `ProviderConnectionRecord` or `providers.json`.
- **Frontend projection**: `ProviderSummary` (in `apps/desktop/src/types/sidecar.ts`) matches `ProviderConnectionRecord` fields identically (read-only projection excluding internal server locks).

### 2.3 `ProviderAuthDescriptor`
- `oauthPkce?: { clientId?: string; authorizeUrl?: string; tokenUrl?: string; scopes?: ReadonlyArray<string>; envPrefix?: string }`
- `deviceCode?: { clientId?: string; deviceAuthorizationUrl?: string; tokenUrl?: string; scopes?: ReadonlyArray<string>; envPrefix?: string }`

### 2.4 `OAuthFlowSession` & `DeviceFlowSession` (In-memory `auth-workflows.ts`)
- `OAuthFlowSession`:
  - `flowId: string`
  - `providerId: string`
  - `state: string`
  - `codeVerifier: string` (kept strictly server-side, never returned to React)
  - `authorizeUrl: string` (`https://...`)
  - `redirectUri: string` (`http://127.0.0.1:<port>/callback`)
  - `status: AuthFlowStatus`
  - `error?: string`
  - `createdAt: number`
- `DeviceFlowSession`:
  - `flowId: string`
  - `providerId: string`
  - `userCode: string`
  - `verificationUri: string` (`https://...`)
  - `verificationUriComplete?: string` (`https://...`)
  - `intervalSec: number`
  - `expiresAt: number`
  - `status: AuthFlowStatus`
  - `error?: string`

### 2.5 `ProviderPluginDescriptor` & `PluginSummary` (`plugin-registry.ts`)
- `ProviderPluginDescriptor` (`PersistedDeclarativePlugin` subset persisted to `OPENAGENT_DATA_DIR/plugins.json` for `POST /v1/plugins` plugins):
  - `id: string`
  - `name: string`
  - `kind: "openai-compatible" | "anthropic-compatible" | "custom"`
  - `baseURL?: string`
  - `supportedAuthModes: ReadonlyArray<AuthMode>`
  - `authDescriptor?: ProviderAuthDescriptor`
  - `supportsDiscovery: boolean`
  - `staticModels: ReadonlyArray<DiscoveredModelRecord>`
  - `createModel: (modelId: string, credentials: VaultSecretPayload | null, baseURL?: string) => ModelRecord<"language", Record<string, unknown>>`
  - `initialize?: () => Promise<void> | void`
  - `discoverModels?: (credentials: VaultSecretPayload | null, baseURL?: string) => Promise<ReadonlyArray<DiscoveredModelRecord>>`
  - `dispose?: () => Promise<void> | void`
- `PluginSummary`: `{ readonly id: string; readonly name: string; readonly kind: string; readonly supportedAuthModes: ReadonlyArray<AuthMode>; readonly supportsDiscovery: boolean; readonly initialized: boolean }`

### 2.6 `DiscoveredModelRecord` & `DiscoveredModelCatalog` (`models-cache.json`)
- `DiscoveredModelRecord` (serializable `@openagent/ai` `ModelRecord` subset/shape):
  - `id: string`
  - `name?: string`
  - `provider: string`
  - `kind: "language"`
  - `contextWindow?: number`
- `DiscoveredModelCatalog`:
  - `providerId: string`
  - `models: ReadonlyArray<DiscoveredModelRecord>`
  - `fetchedAt: number` (epoch ms)
  - `source: ModelDiscoverySource`
  - `warning?: string`

### 2.7 Lifecycle Transitions & Refresh Invariants
1. **API Key Connect**: `disconnected | error | expired` -> `connecting` -> validate key against provider check -> store `VaultSecretPayload` in Rust vault + persist non-secret `ProviderConnectionRecord` -> `connected`. On failure -> `error` (`lastError` set; stale invalid secrets not persisted).
2. **OAuth PKCE / Device Code Connect**: `disconnected | error | expired` -> `connecting` -> complete token exchange -> store tokens + `expiresAt` in Rust vault -> `connected`. On cancellation -> restore previous non-error state (`disconnected`), close temporary listener/polling. On failure -> `error`.
3. **Proactive Refresh (`<= 60s` to `expiresAt`)**: Serialized single-flight lock per `providerId` -> refresh via `tokenUrl` -> update vault + `expiresAt` -> remain `connected`. If revocation (`400`/`401`/`invalid_grant`) -> clear active token & transition to `expired`. If transient `5xx`/network -> transition to `error` (or `expired` if `now >= expiresAt`).
4. **Disconnect**: Acquire per-provider lock -> abort active auth flow if any -> `DELETE` secret from Rust vault -> `status = "disconnected"`, clear `connectedAt`/`expiresAt`, persist non-secret metadata -> invalidate cached remote models.
