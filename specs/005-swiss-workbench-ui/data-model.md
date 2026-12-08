# Phase 1 Data Model: Swiss Modernist Desktop Workbench UI

**Feature**: `005-swiss-workbench-ui` | **Date**: 2026-12-08

**Scope**: All entities are frontend view/state models derived from existing sidecar DTOs. No entity is persisted in the sidecar, and no entity changes an existing sidecar contract. The only persisted values are non-secret provider display aliases.

## Entity Overview

```text
AppViewState ──selects──> Chat Workspace | Settings Workbench
     │
     ├──owns──> ChatSessionState ──contains──> ChatMessage[] ──may contain──> TokenUsage
     │                │
     │                └──targets──> EffectiveChatTarget (ProviderRosterEntry + model id)
     │
     ├──derives──> ProviderRosterEntry[] <──joins── ProviderSummary + ProviderDisplayAlias + DiscoveredModelCatalog
     │
     ├──owns──> ProviderConfigurationDraft ──starts──> AuthFlowSession
     │
     ├──owns──> PluginRegistryEntry[]
     │
     └──derives──> SidecarRuntimeSnapshot <──derives── SidecarStatus + isPreview + isRestarting
```

## Enumerations

| Enum | Values | Notes |
|---|---|---|
| `Surface` | `chat`, `settings` | Exactly one rendered at a time |
| `SettingsTab` | `models`, `plugins`, `sidecar` | Models is the default and the target of Chat's empty-state route |
| `ProviderConnectionStatus` | `disconnected`, `connecting`, `connected`, `error`, `expired` | Mirrors the existing DTO |
| `ProviderSource` | `builtin`, `compatible`, `plugin` | `compatible` is derived for the built-in OpenAI/Anthropic-compatible entries |
| `AuthMode` | `apiKey`, `oauthPkce`, `deviceCode`, `none` | Existing DTO |
| `AuthFlowMode` | `oauthPkce`, `deviceCode` | Only interactive flows |
| `AuthFlowStatus` | `pending`, `authorized`, `failed`, `expired`, `cancelled` | Existing DTO |
| `ModelDiscoverySource` | `remote`, `cache`, `static-fallback` | Existing DTO |
| `ProvenanceLabel` | `Live`, `Cached`, `Static fallback` | Exactly one per catalog |
| `ChatStreamStatus` | `idle`, `streaming` | One in-flight stream maximum |
| `SidecarLifecycleState` | `starting`, `running`, `restarting`, `stopped`, `error` | Existing DTO |
| `SidecarDisplayState` | `Starting`, `Ready`, `Restarting`, `Stopped`, `Error`, `Browser preview` | Sentence-case user facing |

## Entities

### 1. AppViewState

The top-level navigation state owned by `App`.

| Field | Type | Required | Validation / Derivation |
|---|---|---|---|
| `surface` | `Surface` | yes | Defaults to `chat` |
| `settingsTab` | `SettingsTab` | yes | Defaults to `models`; retained while Settings is open |
| `isSidebarOpen` | `boolean` | yes | Defaults to `true`; Chat only |
| `selectedProviderId` | `string \| undefined` | no | Must match a roster entry; Settings only |

**Transitions**:

| From | Event | To |
|---|---|---|
| `chat` | `Settings` click, `Ctrl/Cmd+,` | `settings` |
| `settings` | `Back to Chat`, `Esc`, `Ctrl/Cmd+,` | `chat` |
| `settings` | Chat empty-state route | `settings` with `settingsTab = models` |
| any | `New Chat` | `chat` surface with `ChatSessionState` reset |

**Invariants**:
- `surface` is a single value; Chat and Settings are never both rendered.
- `settingsTab` never routes to an out-of-scope tab.
- Opening Settings does not mutate `ChatSessionState`.

**Chat-local UI state**: `isModelPickerOpen` (`boolean`, default `false`) is owned by `ChatPanel`, not `AppViewState`. It closes on surface change, model selection, and `Esc`.

### 2. ChatSessionState

Owned by the App-level `useChatSession` hook. Survives `ChatPanel` unmount while Settings is open.

| Field | Type | Required | Validation / Derivation |
|---|---|---|---|
| `messages` | `ChatMessage[]` | yes | Ordered user/assistant messages; may be empty |
| `draft` | `string` | yes | Preserved across surface switches; cleared only by send or reset |
| `usage` | `TokenUsage \| undefined` | no | Set only from a `finish` event; cleared on send/reset |
| `status` | `ChatStreamStatus` | yes | `streaming` iff exactly one request is active |
| `activeRequestId` | `string \| undefined` | no | Present iff `status === "streaming"` |
| `controller` | `AbortController \| undefined` | no | Internal; never rendered |
| `activeAssistantMessageId` | `string \| undefined` | no | Present iff `status === "streaming"` |

**Actions**:
- `setDraft(value)` — updates the draft; no network.
- `send(target, prompt)` — no-op unless `target` is usable, `prompt.trim()` is non-empty, and `status === "idle"`.
- `stop(reason)` — aborts the active controller; marks the assistant message non-streaming; no error for user abort.
- `reset()` — aborts, clears messages/draft/usage/status; retains the App-owned model selection.

**Invariants**:
- At most one active request and one streaming assistant message.
- History is built from non-empty prior messages, excluding the in-flight assistant placeholder.
- The request includes `provider` and `model` from the target; it uses `prompt` for the first turn and `messages` for multi-turn once history exists.
- Stale events from a replaced/aborted request are discarded by comparing the active controller/request identifier.
- Errors are structured `SidecarSseError` values attached to the affected assistant message.
- No AI SDK type, raw secret, or token enters this state.
- `reset` is the only explicit clear; surface navigation never resets.

**Transitions**:

| State | Event | Next state |
|---|---|---|
| `idle` | valid `send` | `streaming`; append user message + assistant placeholder |
| `streaming` | `text-delta` | `streaming`; append delta to the placeholder |
| `streaming` | `finish` with usage | `idle`; store usage; mark placeholder complete |
| `streaming` | structured error | `idle`; attach error to placeholder |
| `streaming` | `stop` / `Esc` / `New Chat` / App unmount | `idle`; aborted request; no stale chunks |
| `streaming` | transport failure | `idle`; attach transport error |
| `idle` | `reset` | `idle`; empty messages/draft/usage |

### 3. ChatMessage

| Field | Type | Required | Validation |
|---|---|---|---|
| `id` | `string` | yes | UUID generated by the frontend |
| `role` | `"user" \| "assistant"` | yes | Only these two roles are rendered |
| `content` | `string` | yes | User content is trimmed and non-empty; assistant content may be empty while streaming or after an immediate error |
| `isStreaming` | `boolean` | no | True only for the active assistant placeholder |
| `error` | `SidecarSseError` | no | Structured, readable; mutually compatible with partial `content` |

**Display rules**:
- User messages render as right-aligned pane blocks with a `1px` hairline and `2px` radius.
- Assistant messages render in the reading column; partial content remains visible if an error arrives.
- Error banners use `role="alert"`, include a readable title, message, optional code/status, and retryability text.
- A streaming placeholder shows a spinner plus text (`Waiting for reply` / `Streaming reply`).

### 4. TokenUsage

| Field | Type | Required | Validation |
|---|---|---|---|
| `inputTokens` | `number` | no | Non-negative integer |
| `outputTokens` | `number` | no | Non-negative integer |
| `totalTokens` | `number` | no | Non-negative integer |

**Derivation**:
- If `totalTokens` is present, display it with tabular numbers.
- Else if both input and output are present, display their sum.
- Else display whichever components are present as `X in / Y out`.
- Never fabricate usage when the finish event does not report it.

### 5. ModelSelection and EffectiveChatTarget

`ModelSelection` is the explicit choice owned by `App`:

| Field | Type | Required | Validation |
|---|---|---|---|
| `provider` | `string` | yes | Canonical provider ID |
| `model` | `string` | yes | Model ID |

`EffectiveChatTarget` is derived by `App`, never persisted:

| Field | Type | Required | Derivation |
|---|---|---|---|
| `provider` | `ProviderRosterEntry` | yes | Explicit selection if connected; else first connected provider in roster order |
| `model` | `string` | yes | Selected model if present in the catalog/default; else catalog first; else `defaultModel` |
| `catalog` | `DiscoveredModelCatalog \| undefined` | no | Loaded catalog for the provider |

**Rules**:
- A disconnected, errored, or expired provider is never a valid target.
- If no connected provider or model exists, the target is `undefined`; the composer is disabled and the empty state routes to `Settings → Models`.
- Fetching another provider's models never replaces a usable explicit selection.
- `Save & Fetch Models` auto-selects the first fetched model only when the current target is not usable.
- Disconnecting the selected provider clears its catalog and allows fallback to another connected provider or the empty state.
- `Use in Chat` sets an explicit selection and returns to Chat.
- `App` owns `ModelSelection` and derives `EffectiveChatTarget`; `ChatPanel` receives the derived target and never computes its own.

### 6. ProviderDisplayAliases

The only persisted frontend entity.

**Storage**:
- Key: `openagent.provider-aliases.v1`
- Envelope: `{ "version": 1, "aliases": { "<providerId>": "<alias>" } }`

| Field | Type | Required | Validation |
|---|---|---|---|
| `version` | `1` | yes | Any other version is ignored |
| `aliases` | `Record<string, string>` | yes | Keys are canonical provider IDs; values are trimmed strings |

**Alias rules**:
- Trim surrounding whitespace.
- Empty after trim deletes the entry and restores the canonical name.
- Maximum 80 characters; longer values are rejected with an inline, non-blocking message.
- Control characters are rejected.
- Alias never changes `providerId`, `authMode`, credentials, connection status, base URL, or any sidecar data.
- Alias is applied to display surfaces (roster, detail heading, Chat chip, picker group) but canonical IDs remain visible in monospace identity rows.
- Aliases for unknown provider IDs are retained but ignored until the provider returns.
- Unreadable, corrupt, or unavailable storage falls back to canonical names and does not block provider setup.
- Alias commit occurs on `Save & Fetch Models` and on field blur; no per-keystroke persistence.

### 7. ProviderRosterEntry

Derived from `ProviderSummary`, aliases, and catalogs for Settings and Chat.

| Field | Type | Required | Derivation |
|---|---|---|---|
| `providerId` | `string` | yes | Canonical ID |
| `canonicalName` | `string` | yes | `ProviderSummary.name` |
| `displayName` | `string` | yes | Alias if valid, else canonical name |
| `source` | `ProviderSource` | yes | `builtin` / `compatible` / `plugin` |
| `status` | `ProviderConnectionStatus` | yes | Existing DTO |
| `statusLabel` | `string` | yes | `Not configured`, `Connecting`, `Connected`, `Error`, `Expired` |
| `supportedAuthModes` | `AuthMode[]` | yes | Existing DTO filtered to non-`none` modes for the switcher |
| `authMode` | `AuthMode` | yes | Existing stored credential mode, or `none` |
| `baseURL` | `string \| undefined` | no | Existing DTO |
| `defaultModel` | `string \| undefined` | no | Existing DTO |
| `modelCount` | `number` | yes | Loaded catalog count, else `0`; no background fetch just for the count |
| `lastError` | `string \| undefined` | no | Existing DTO |

**Ordering**:
1. OpenAI
2. Anthropic
3. Google Gemini
4. OpenAI Compatible
5. Anthropic Compatible
6. Plugins, sorted by display name then provider ID

**Auto-selection & Manual Persistence**:
- Before any manual selection (`!hasManualSelection`), select the first connected provider in ordered list, or the first entry if none is connected.
- Once the user manually chooses a provider in `Models` (`hasManualSelection = true`), App-owned `SettingsSelectionState` preserves `selectedProviderId` across provider refreshes and Settings close/reopen while that provider exists.
- Never leave the detail pane stranded empty when at least one provider exists; show an explicit error `Banner` + `Retry` action if `providerLoadStatus === "error"`.
- A provider with `expired` status remains visible and prompts re-authentication; it is not a valid Chat target.

### 8. ProviderConfigurationDraft

Transient form state in the Settings detail pane.

| Field | Type | Required | Validation |
|---|---|---|---|
| `providerId` | `string` | yes | Immutable canonical ID for the selected provider |
| `displayName` | `string` | yes | Alias rules; may be cleared to restore canonical name |
| `baseURL` | `string` | yes | Trimmed absolute `http:` or `https:` URL; empty means use provider default |
| `authMethod` | `AuthMode` | yes | Must be one of the provider's supported interactive modes |
| `apiKey` | `string` | conditional | Transient; required when API-key auth is selected and no stored credential exists; optional when a stored credential exists and the base URL is unchanged; required again if the base URL changes |
| `priorStatus` | `ProviderConnectionStatus` | yes | Snapshot used to restore state after cancel |
| `priorAuthMode` | `AuthMode` | yes | Snapshot used to determine whether cancellation may disconnect |

**Lifecycle**:
- Selecting a different provider resets `apiKey`, method override, reveal state, and local form errors; active OAuth/Device flows persist independently per `providerId` in `useProviderAuthSession()`.
- Submitting clears `apiKey` from React state before awaiting the network call.
- API key is never written to aliases, logs, DOM after submission, or any storage.
- The form remains directly visible while an auth flow is active; inputs/Save are disabled during the flow.
- `Provider Name`, `Base URL`, and (when API-key auth is supported) `API Key` are always visible; no accordion.
- API key is masked with an icon-only reveal toggle.
- Base URL and provider ID use tabular monospace.

**Save & Fetch algorithm**:
1. Validate alias and base URL.
2. Commit the alias if changed.
3. If auth method is `apiKey`:
   - If a new key is present, call `connectApiKey` with `{ authMode: "apiKey", apiKey, baseURL? }`; clear the key before the call.
   - If a credential exists and no new key is present, skip connect and refresh models; if the base URL changed, require a new key.
4. If auth method is `oauthPkce`, call `startOAuthPkce`, store the flow, reload providers, validate the authorize URL is `https:`, and open it through IPC.
5. If auth method is `deviceCode`, call `startDeviceAuth`, store the flow, and reload providers.
6. On success, call `loadCatalog(providerId, true)`, import the catalog into shared state, and auto-select the first model only if no usable target exists.
7. Errors are inline, actionable, and never retain an invalid credential.

### 9. DiscoveredModelCatalog

Consumes the existing DTO.

| Field | Type | Required | Validation |
|---|---|---|---|
| `providerId` | `string` | yes | Must match the selected provider |
| `models` | `DiscoveredModelRecord[]` | yes | May be empty; each ID is unique within the catalog |
| `fetchedAt` | `number` | yes | Unix timestamp from the sidecar |
| `source` | `ModelDiscoverySource` | yes | `remote`, `cache`, or `static-fallback` |
| `warning` | `string` | no | Non-fatal discovery warning |

**Derived display**:
- `provenance`: `remote → Live`, `cache → Cached`, `static-fallback → Static fallback`.
- Exactly one provenance label is rendered per catalog.
- `modelCount = models.length`.
- Model IDs render in tabular monospace.
- Loading, empty, error, and fallback-warning states are explicit.
- Manual refresh always forces remote discovery.
- A disconnected provider's catalog is cleared and never presented as usable in Chat.
- Empty catalogs do not auto-select a nonexistent model.

### 10. AuthFlowSession

Transient state for OAuth PKCE or Device Code.

| Field | Type | Required | Validation |
|---|---|---|---|
| `mode` | `AuthFlowMode` | yes | `oauthPkce` or `deviceCode` |
| `flowId` | `string` | yes | Existing sidecar flow ID |
| `providerId` | `string` | yes | Flow belongs to exactly one provider |
| `status` | `AuthFlowStatus` | yes | `pending` while active |
| `authorizeUrl` | `string` | PKCE | Absolute `https:` URL |
| `userCode` | `string` | Device | Rendered in monospace |
| `verificationUri` | `string` | Device | Absolute `https:` URL |
| `verificationUriComplete` | `string` | Device, optional | Absolute `https:` URL |
| `intervalSec` | `number` | Device | Poll interval; minimum 1 second |
| `expiresAt` | `number` | Device | Unix timestamp |
| `priorStatus` | `ProviderConnectionStatus` | yes | Used for cancellation restoration |
| `priorAuthMode` | `AuthMode` | yes | Used to decide whether OAuth cancellation may disconnect |
| `startedAt` | `number` | yes | Frontend timestamp |

**State transitions**:

| From | Event | To |
|---|---|---|
| none | Start PKCE / Device | `pending` |
| `pending` | status `pending` | `pending`; schedule next poll |
| `pending` | status `authorized` | `authorized`; reload providers + refresh catalog; clear flow |
| `pending` | status `failed` / `expired` | terminal; inline error; reload providers |
| `pending` | `Cancel` | Cancel backend OAuth flow via `POST /v1/providers/:providerId/oauth/cancel` (for active OAuth/Device flows); stop timer; restore prior state |
| `pending` | Settings/tab/provider switch | Flow and App-level polling continue per `providerId` until completion, explicit cancel, or App unmount |
| `any terminal` | — | Flow removed; no background polling |

**Rules**:
- OAuth polling approximately every `400ms`; Device polling at `max(1, intervalSec) * 1000ms`.
- One timer per `providerId` at a time in App-level `useProviderAuthSession()`; no duplicate completion updates.
- Completion refreshes the provider list and catalog once.
- Cancel displays no error and no token.
- No access token, refresh token, or client secret is displayed or stored in UI state.
- Browser launch validates `https:` before calling `openExternalUrl`; the Rust shell validates again.

### 11. PluginRegistryEntry

Consumes the existing `PluginSummary` DTO.

| Field | Type | Required | Validation |
|---|---|---|---|
| `id` | `string` | yes | Canonical plugin/provider ID; unique |
| `name` | `string` | yes | Display name |
| `kind` | `string` | yes | UI offers `openai-compatible` and `anthropic-compatible` |
| `supportedAuthModes` | `AuthMode[]` | yes | Rendered as labels or `None` |
| `supportsDiscovery` | `boolean` | yes | Rendered as `Yes` / `No` text |
| `initialized` | `boolean` | yes | Rendered as dot + `Loaded` / `Registered` |

**Registration validation**:
- ID, name, and base URL are required after trimming.
- ID MUST match `^[a-z0-9][a-z0-9-]*$` and be at most 48 characters; duplicate IDs are rejected inline.
- Name is limited to 80 characters.
- Base URL must be an absolute `http:` or `https:` URL.
- Kind must be one of the two supported declarative kinds.
- No field accepts executable code, scripts, custom headers, or MCP configuration.
- On success: reload plugins and providers, then reconcile Chat selection.
- On removal: unload, reload both, and remove the provider from Chat availability.

### 12. SidecarRuntimeSnapshot

Derived for the Sidecar tab and the Chat status dot.

| Field | Type | Required | Derivation |
|---|---|---|---|
| `isPreview` | `boolean` | yes | `SidecarIpcBridge.isBrowserPreview === true` |
| `state` | `SidecarLifecycleState \| "preview"` | yes | Existing status, or `preview` outside Tauri |
| `label` | `SidecarDisplayState` | yes | Sentence-case map |
| `port` | `number \| undefined` | no | Existing status |
| `endpoint` | `string \| undefined` | no | `127.0.0.1:{port}` when available |
| `transport` | `string` | yes | `HTTP + SSE · loopback` or `Unavailable in browser preview` |
| `restartCount` | `number` | yes | Existing status; non-negative |
| `lastError` | `string \| undefined` | no | Existing status or restart error |
| `canRestart` | `boolean` | yes | `!isPreview && !isRestarting` |

**Ownership note**: `isRestarting` is App-owned transient state (`boolean`, default `false`) indicating that a restart IPC call is in flight. It is not a `SidecarRuntimeSnapshot` field; `canRestart` and runtime readiness derive from it.

**Rules**:
- Status is communicated by text as well as a colored dot.
- Emerald/amber status colors are reserved for these dots.
- Restart is serialized; it aborts an active chat stream first and preserves the transcript.
- On restart success: clear cached sidecar connection and catalogs, reload providers, reconcile Chat target.
- In preview: show the notice, an offline snapshot, disable/hide native actions, and make zero IPC/HTTP calls.

### 13. WorkbenchLayout (design contract)

Not runtime data; a shared constant contract in `design-tokens.ts` used by the theme and tests.

| Field | Value | Source |
|---|---|---|
| `chatSidebarWidth` | `232px` | FR-004 |
| `settingsRailWidth` | `220px` | FR-010 |
| `providerRosterWidth` | `220px` (legacy token exported in `design-tokens.ts`; `Models` uses inline `Provider` dropdown `Selector`) | FR-010 |
| `transcriptWidth` | `768px` | FR-006 |
| `settingsFormWidth` | `640px` | FR-010 |
| `spacingUnit` | `4px` with `8px` steps | FR-024 |
| `minRadius` | `0px` | FR-021 |
| `maxRadius` | `2px` | FR-021 |
| `shadows` | none | FR-021 |
| `canvas` | `#FFFFFF` | FR-021 |
| `pane` | `#F6F6F6` | FR-021 |
| `hairline` | `#E4E4E7` | FR-021 |
| `ink` | `#09090B` | FR-022 |
| `secondary` | `#52525B` | FR-022 |
| `metadata` | `#71717A` | FR-022 |
| `signal` | `#D92D20` | FR-022 |

## Readiness Derivations

| Value | Rule |
|---|---|
| `isChatRuntimeReady` | `!isPreview && sidecar.state === "running" && !isRestarting` |
| `hasUsableTarget` | Connected provider exists and a model ID resolves from catalog/default |
| `isComposerEnabled` | `isChatRuntimeReady && hasUsableTarget` |
| `isSettingsReadOnly` | `isPreview` or sidecar is not running/restarting for provider mutations |
| `canRestart` | `!isPreview && !isRestarting` |

## State Ownership and Persistence

| State | Owner | Survives Settings switch | Survives App restart | Storage |
|---|---|---|---|---|
| `surface`, `settingsTab` | `App` | Yes | No | None |
| Chat transcript/draft/usage/stream | `useChatSession` in `App` | Yes | No | None |
| Explicit model selection | `App` | Yes | No | None |
| Model picker open (`isModelPickerOpen`) | `ChatPanel` | No | No | None |
| Provider aliases | `provider-aliases.ts` | Yes | Yes | `localStorage` (non-secret) |
| Provider list / connection state | `App` from sidecar | Yes | Yes (sidecar) | Existing sidecar metadata |
| Model catalogs | `useModelCatalogs` in `App` | Yes | No | Existing sidecar cache |
| Configuration draft / API key | `SettingsModelsTab` | No | No | None (key transient only) |
| Auth flow sessions (per provider) | `useProviderAuthSession` in `App` | Yes | No | None |
| Plugin list | `PluginsPanel` | No (reloaded) | Yes (sidecar) | Existing sidecar metadata |
| Sidecar snapshot | `App` | Yes | Yes (runtime) | None |
| Restart in flight (`isRestarting`) | `App` | Yes | No | None |

## Validation Summary

| Requirement | Validation |
|---|---|
| FR-001 / SC-006 | One `surface` value; conditional render; no hidden Chat |
| FR-002 | Chat session hook at App level; navigation never resets/aborts |
| FR-003 | OS-aware modifier; `isComposing` guard; visible keycaps use `Kbd` |
| FR-004 / FR-005 | Exact sidebar/top-bar regions; no provider list or duplicate provider action |
| FR-006 / FR-007 | 768px reading column; composer picker + Send/Stop; disabled without target |
| FR-008 | Ordered deltas, structured errors, usage, multi-turn, prompt abort |
| FR-009 | `New Chat` aborts and clears while retaining selection |
| FR-010 to FR-013 | Exact Settings columns, auto-selection, visible fields, masked key |
| FR-014 / FR-015 | Save/fetch imports shared state; alias persistence and fallback |
| FR-016 / FR-017 | Strict provenance, explicit refresh/use, destructive disconnect |
| FR-018 / SC-005 | Supported auth modes only; HTTPS launch; cancellation; no token display |
| FR-019 / FR-027 to FR-030 | Declarative plugins, preview zero-call, error isolation, offline tests |
