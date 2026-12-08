# Phase 1 Data Model: Chat Stream Reliability, Credential Origin Security, OAuth Cancellation, App-Level Auth/Catalog Hardening, and UI Contract Alignment

**Feature**: `005-chat-auth-hardening` | **Date**: 2026-12-08

## 1. Sidecar & Core AI Models

### 1.1 Outbound JSON Header Normalization (`packages/ai` & `apps/desktop`)
- Every outbound JSON `POST` request (`CompiledRequest.headers` in `packages/ai` and `SidecarClient` request helper in `apps/desktop`) MUST normalize headers by stripping any case-insensitive `content-type` keys and setting `"Content-Type": "application/json"`.
- Body payloads MUST be serialized with `JSON.stringify(...)` as valid UTF-8 JSON.

### 1.2 Chat Stream Origin Validation (`apps/sidecar`)
- `ModelResolutionInput`:
  - `provider?: string`
  - `model?: string`
  - `baseURL?: string`
- **Invariant**: When `providerManager.resolveRuntimeAuth(requestedProvider)` returns a non-null `runtimeAuth` (an authenticated stored provider connection), `input.baseURL !== undefined` MUST throw `SidecarRequestError(400, "INVALID_REQUEST", ...)` prior to credential consumption or model construction.
- Effective base URL for stored connections MUST come strictly from `runtimeAuth.record.baseURL` (never `input.baseURL ?? runtimeAuth.record.baseURL`).

### 1.3 OAuth Cancellation & Prior Status Snapshot (`apps/sidecar`)

```ts
export interface OAuthCancelRequest {
  readonly flowId?: string
}

export interface OAuthCancelResult {
  readonly cancelled: boolean
  readonly provider: ProviderConnectionRecord
}
```

- `InternalOAuthSession` and `InternalDeviceSession` extend their state with:
  - `priorStatus: ProviderConnectionStatus` (captured before setting `"connecting"`; if the provider was already `"connecting"` due to a superseded pending flow, inherit that flow's `priorStatus` or fall back to stored credential presence: `"connected"` if stored secret exists, else `"disconnected"`).
  - `priorLastError?: string`
- **State Transitions for OAuth PKCE (`AuthWorkflowManager`)**:
  - `pending` → `authorized` (only if `session.status === "pending"` before AND after token exchange, before `completeTokenConnection`)
  - `pending` → `failed` (callback error or token exchange failure while still `pending`)
  - `pending` → `expired` (timeout elapsed while still `pending`)
  - `pending` → `cancelled` (`POST /v1/providers/:providerId/oauth/cancel` or `disconnect` or `disposeAll`):
    1. Set `session.status = "cancelled"`.
    2. Invoke `session.closeListener()` (clears timeout, stops loopback `Bun.serve`).
    3. Do NOT delete or alter vault credentials.
    4. Restore `providerManager.updateStatus(providerId, session.priorStatus, priorLastError?)`.
  - Any late `/callback` arrival when `session.status !== "pending"` MUST return an HTTP `410` (`410 Gone`) rejection and MUST NOT write to vault or mutate provider status.

---

## 2. Desktop Presentation State Models (`apps/desktop`)

### 2.1 `AssistantMessageMetadata` & `ChatMessage`

```ts
export interface AssistantMessageMetadata {
  readonly providerId: string
  readonly modelId: string
  readonly requestId: string
  readonly startedAt: number
}

export interface ChatMessage {
  readonly id: string
  readonly role: "user" | "assistant"
  readonly content: string
  readonly isStreaming?: boolean
  readonly error?: SidecarSseError
  readonly metadata?: AssistantMessageMetadata
}
```

- **Capture rule**: Created immutably at `useChatSession().send(target, prompt)` start and never mutated by subsequent delta, finish, error, or model-picker changes.
- **Render rule**: `ChatView` renders a quiet `provider / model` provenance caption on assistant messages using `message.metadata` (resolving `providerId` to current display alias if present, else `providerId`).

### 2.2 Stream Completion Tracking (`useChatSession`)
- Per-request local flags inside `send()`:
  - `receivedFinish: boolean` (true iff `"finish"` SSE event arrives for `requestId`)
  - `receivedStreamError: boolean` (true iff `"error"` SSE event arrives for `requestId`)
- **Terminal rule**:
  - If `streamChat` resolves without throwing, `isCurrentRequest()` is still true (not aborted by user/reset/restart/unmount), and `!receivedFinish && !receivedStreamError`:
    - Attach `SidecarSseError`:
      - `kind: "transport"`
      - `code: "STREAM_INTERRUPTED"`
      - `message: "Response stream ended unexpectedly before completion"`
      - `isRetryable: true`
    - Preserve any accumulated partial `content`.
  - If `streamChat` throws while `!controller.signal.aborted` and `!receivedFinish && !receivedStreamError`:
    - For `SidecarHttpError`: attach `kind: "sidecar"` with HTTP `status`/`code`.
    - For any post-response SSE read failure (after HTTP `200` headers arrive, even with `0` text deltas): attach `kind: "transport"` with `code: "STREAM_INTERRUPTED"`, `message: "Response stream ended unexpectedly before completion"`, and `isRetryable: true`, preserving any partial `content`.
    - Reserve `"Could not reach the local runtime"` (`kind: "transport"`, `isRetryable: true`) strictly for pre-response transport/connection failures before HTTP `200` headers are received.

### 2.3 `ProviderAuthSession` (`apps/desktop/src/provider-auth-session.ts`)

```ts
export type ProviderAuthSession =
  | {
      readonly mode: "oauthPkce"
      readonly providerId: string
      readonly flowId: string
      readonly authorizeUrl: string
      readonly redirectUri: string
      readonly status: AuthFlowStatus
      readonly priorStatus: ProviderConnectionStatus
      readonly priorAuthMode: AuthMode
      readonly error?: string
    }
  | {
      readonly mode: "deviceCode"
      readonly providerId: string
      readonly flowId: string
      readonly userCode: string
      readonly verificationUri: string
      readonly verificationUriComplete?: string
      readonly intervalSec: number
      readonly expiresAt: number
      readonly status: AuthFlowStatus
      readonly priorStatus: ProviderConnectionStatus
      readonly priorAuthMode: AuthMode
      readonly error?: string
    }
```

- Stored in `App`-mounted `useProviderAuthSession()` as `Readonly<Partial<Record<string, ProviderAuthSession>>>` keyed by `providerId`.
- Survives Settings close (`Back to Chat`), tab switches, and switching `selectedProviderId`.
- Independent polling timer per active `providerId` (`status === "pending"`).
- `cancelSession(providerId)`:
  - If `mode === "oauthPkce"`: calls `client.cancelOAuth(providerId, flowId)`, clears session entry, reloads providers.
  - If `mode === "deviceCode"`: calls `client.cancelDeviceAuth(providerId, flowId)`, clears session entry, reloads providers.

### 2.4 `ProviderLoadStatus` (`apps/desktop/src/App.tsx`)

```ts
export type ProviderLoadStatus = "idle" | "loading" | "success" | "error"
```

- Paired with `providerLoadError: string | undefined`.
- **Transitions**:
  - `idle` → `loading` (on `reloadProviders` start)
  - `loading` → `success` (on `listProviders` success; clears `providerLoadError`)
  - `loading` → `error` (on `listProviders` rejection; sets readable `providerLoadError`)
  - Reset/re-run on sidecar restart or user clicking `Retry`.

### 2.5 Single-Flight Model Catalog State (`apps/desktop/src/model-catalogs.ts`)

```ts
interface InFlightCatalogRequest {
  readonly token: symbol
  readonly promise: Promise<DiscoveredModelCatalog | undefined>
}
```

- Tracked state:
  - `runtimeGeneration: number` (incremented on `clearAllCatalogs()`)
  - `providerEpochs: Map<string, number>` (incremented on `clearCatalog(providerId)` and when `refresh === true` supersedes an older flight)
  - `inFlight: Map<string, InFlightCatalogRequest>`
- **Guard**: A settled request mutates `catalogs` and returns `catalog` **only if** `(runtimeGeneration === capturedRuntimeGen && providerEpoch === capturedEpoch && inFlight.get(providerId)?.token === token)`. Otherwise it returns `undefined` without mutating state.

### 2.6 Pure Provider Alias State & App-Owned Settings Selection

```ts
export interface SettingsSelectionState {
  readonly selectedProviderId: string | undefined
  readonly hasManualSelection: boolean
  readonly hasAppliedConnectedDefault: boolean
}
```

- `useProviderAliases()` exposes `{ aliases, persistenceWarning, commitAlias, clearPersistenceWarning }`.
- `commitAlias` computes `next` outside `setAliases`, writes via `saveProviderAliases(next)` outside the updater, and sets `persistenceWarning` if `saveProviderAliases` returns `false`.
- `SettingsSelectionState` lives in `App.tsx` so closing/reopening Settings never resets `hasManualSelection` or overrides a manual selection with auto-selection.
