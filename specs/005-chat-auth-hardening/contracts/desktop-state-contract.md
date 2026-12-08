# Contract: Desktop App State, Hooks & Error/Provenance Hardening

**Feature**: `005-chat-auth-hardening` | **Date**: 2026-12-08

## 1. `useProviderAuthSession()` (`apps/desktop/src/provider-auth-session.ts`)
- Mounted once in `App.tsx` above surface switches.
- State keyed per `providerId` (`sessions: Readonly<Record<string, ProviderAuthSession>>`).
- Supports `startOAuthPkce`, `startDeviceAuth`, `cancelAuth(providerId)`, `clearProviderSession(providerId)`, and `clearAllSessions()`.
- Polling runs independently per pending `providerId` and survives `Settings` close (`Back to Chat`) and provider selection changes.
- On `"authorized"`, updates providers (`reloadProviders()`), force-refreshes models (`loadCatalog(providerId, true)`), notifies `onModelsImported(providerId, catalog)`, and clears the pending flow state.
- Cancelling OAuth calls `client.cancelOAuth(providerId, flowId)` (never `disconnectProvider`), clears the session entry, and reloads providers.

## 2. `useChatSession()` (`apps/desktop/src/chat-session.ts`)
- **Provenance**: On `send(target, prompt)`, stamps `metadata: { providerId: target.providerId, modelId: target.model, requestId, startedAt: Date.now() }` on the assistant `ChatMessage`.
- **Stream Completion & Interruption**:
  - Tracks `receivedFinish` and `receivedStreamError` per `requestId`.
  - Intentional `stop()` (`user`, `navigation`, `reset`, `restart`, `unmount`) clears active request identity and aborts `AbortController`; never attaches `STREAM_INTERRUPTED`.
  - If `streamChat` resolves (or throws a non-abort stream disconnect) without `receivedFinish` and without `receivedStreamError` while still current, attaches `error: { kind: "transport", code: "STREAM_INTERRUPTED", message: "Response stream ended unexpectedly before completion", isRetryable: true }` while preserving partial `content`.

## 3. `ChatView` & `ComposerModelPicker` (`apps/desktop/src/components/`)
- `ChatView` renders a quiet `provider / model` caption on each assistant message using `message.metadata` (resolving display alias when available, falling back to `message.metadata.providerId`).
- `ComposerModelPicker` is disabled whenever `!isRuntimeReady || session.status === "streaming"`, and `ChatPanel` blocks opening the picker via `Ctrl+/` (and closes it if open) while streaming.

## 4. `ProviderLoadStatus` & Retry UX (`App.tsx`, `ChatView.tsx`, `SettingsModelsTab.tsx`)
- `App.tsx` tracks `providerLoadStatus: "idle" | "loading" | "success" | "error"` and `providerLoadError?: string`.
- When `providerLoadStatus === "error"`, both `ChatView` empty state and `SettingsModelsTab` render an Astryx `Banner status="error" elevation="none"` with a Retry `Button` invoking `reloadProviders()`, rather than presenting zero connected providers.

## 5. `useModelCatalogs()` (`apps/desktop/src/model-catalogs.ts`)
- Concurrent non-forced `loadCatalog(providerId, false)` calls share the active `inFlight` Promise for `providerId`.
- Forced `loadCatalog(providerId, true)` bumps the provider epoch, supersedes any prior in-flight Promise, and executes immediately.
- Stale requests (after forced supersession, `clearCatalog(providerId)`, or `clearAllCatalogs()`) return `undefined` and perform zero state writes on both resolve and reject.

## 6. Pure `useProviderAliases()` & App-Owned Settings Selection
- `commitAlias` builds `next` outside `setAliases`, invokes `saveProviderAliases(next)` outside any state updater, and surfaces `persistenceWarning` via an Astryx `Banner status="warning" elevation="none"` if `saveProviderAliases` returns `false`.
- `App.tsx` owns `selectedProviderId`, `hasManualProviderSelection`, and `hasAppliedConnectedDefault` so closing/reopening Settings preserves manual provider selection.
