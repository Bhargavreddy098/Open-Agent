# Phase 0 Research: Chat Stream Reliability, Credential Origin Security, OAuth Cancellation, App-Level Auth/Catalog Hardening, and UI Contract Alignment

**Feature**: `005-chat-auth-hardening` | **Date**: 2026-12-08

## Research Findings & Technical Decisions

### 1. Root Cause of `HTTP 415 Unsupported Media Type` on Chat Requests
- **Investigation**:
  - `apps/desktop/src/transport/sidecar-client.ts` (`executeWithRefresh`) sets `headers["Content-Type"] = "application/json"` when `init.body !== undefined`, though it does not guard against duplicate/mixed-case header keys if callers pass headers or charset variants.
  - `packages/ai/src/core/request.ts` (`compileRequestBase`, lines 373–377) constructs `headers` from `authHeaders`, `model.headers`, and `layered.http.headers`, **never setting `Content-Type: application/json`**.
  - `packages/ai/src/apis/chat-completions.ts`, `responses.ts`, `messages.ts`, and `gemini.ts` call `fetch(fullUrl, { method: "POST", headers: compiled.headers, body: JSON.stringify(compiled.body), signal })`. Under the Fetch standard, a `POST` with a string `body` and no `Content-Type` header defaults to `Content-Type: text/plain;charset=UTF-8`.
  - Strict `openaiCompatible` gateways and reverse proxies reject `text/plain;charset=UTF-8` with `HTTP 415 Unsupported Media Type`.
- **Decision**:
  - Normalize headers in a shared helper so any JSON POST request (in `packages/ai` compiled requests / outbound API streams and in `apps/desktop` sidecar transport) deletes case-insensitive `content-type` variants and sets a single canonical `"Content-Type": "application/json"`, paired with explicit `JSON.stringify(...)` UTF-8 JSON serialization.
  - Keep `apps/sidecar/src/server.ts` tolerant of `application/json` (with or without `; charset=utf-8`) while enforcing valid JSON parsing.
- **Alternatives Considered**:
  - Setting `Content-Type` only inside `chat-completions.ts`: rejected because `responses.ts`, `messages.ts`, `gemini.ts`, and `compileRequest()` snapshots would remain inconsistent. Centralizing in `compileRequestBase` + outbound JSON request helper fixes all APIs uniformly.

### 2. Credential Origin Security on `POST /v1/chat/stream`
- **Investigation**:
  - `apps/sidecar/src/model-resolver.ts` lines 184 and 209 currently resolve base URL as `input.baseURL ?? runtimeAuth.record.baseURL` for both plugin providers and built-in/compatible providers when `runtimeAuth` is present.
  - `apps/sidecar/src/validation.ts` (`parseChatStreamPayload`) accepts an optional `baseURL` string and `apps/sidecar/src/server.ts` passes it straight to `resolveSidecarModel`.
- **Decision**:
  - In `resolveSidecarModel`, when `runtimeAuth !== null` (an authenticated stored provider connection exists in `ProviderManager`), any `input.baseURL !== undefined` MUST throw `SidecarRequestError(400, "INVALID_REQUEST", ...)` immediately—even if the string equals the stored URL—before constructing any model or dispatching credentials.
  - Remove `input.baseURL ??` fallback on stored-credential paths (`runtimeAuth.record.baseURL` alone is used). Environment-only fallback (`readProviderEnvKey`) without a stored connection continues to work as before when no stored connection exists.
- **Alternatives Considered**:
  - Comparing origins (`new URL(input.baseURL).origin === new URL(stored.baseURL).origin`): rejected per clarification (Q2: categorical rejection of any per-request `baseURL` on stored connections prevents normalization bypasses).

### 3. Backend OAuth Cancellation Endpoint & Flow Integrity
- **Investigation**:
  - `apps/sidecar/src/provider-routes.ts` exposes `/oauth/start`, `/oauth/status`, `/device/start`, `/device/status`, and `/device/cancel`, but lacks `POST /v1/providers/:providerId/oauth/cancel`.
  - `apps/desktop/src/components/SettingsModelsTab.tsx` currently handles OAuth cancellation by calling `disconnectProvider(id)` when `priorAuthMode === "none"` or doing nothing on the backend otherwise—leaving the loopback callback server listening and allowing late callbacks to complete.
  - `apps/sidecar/src/auth-workflows.ts` does not track the provider's prior `ProviderConnectionStatus` before transitioning it to `"connecting"`, so cancellation cannot restore `"connected"` or `"expired"` or `"error"`.
- **Decision**:
  - Capture `priorStatus` (and `priorLastError` if relevant) on both `InternalOAuthSession` and `InternalDeviceSession` before updating the provider status to `"connecting"` (reusing the provider's existing status if not already `"connecting"`).
  - Add `AuthWorkflowManager.cancelOAuth(providerId, flowId?)` and route `POST /v1/providers/:providerId/oauth/cancel` (authenticated + Origin-checked via `server.ts` middleware, accepting optional `{ flowId }`).
  - On cancel: mark matching pending OAuth flow(s) `"cancelled"`, immediately invoke `closeListener()` (clearing timeout and closing `Bun.serve` loopback server), guard the callback handler (`if (session.status !== "pending") return 409/410` both on entry AND after async `fetchImpl(tokenUrl)` before `completeTokenConnection` and vault writes), preserve existing vault secrets, and restore `priorStatus` (without calling `disconnect`). Return `{ cancelled: boolean, provider }` idempotently with HTTP `200`.
  - Update `SidecarClient` with `cancelOAuth(providerId, flowId?)` and update frontend OAuth cancellation to call it instead of `disconnectProvider`.
- **Alternatives Considered**:
  - Returning `404` when `flowId` is already completed/cancelled: rejected in favor of idempotent `200 { cancelled: false, provider }` (matching `/device/cancel` semantics and avoiding spurious UI errors when a callback races with user clicking Cancel).

### 4. App-Level Per-Provider Auth Session Tracking
- **Investigation**:
  - `SettingsModelsTab.tsx` currently owns `const [flow, setFlow] = useState<AuthFlow>()` and its polling `useEffect`, plus `setFlow(undefined)` whenever `selectedProviderId` changes or `SettingsView` unmounts on `Back to Chat`.
- **Decision**:
  - Extract `apps/desktop/src/provider-auth-session.ts` exporting `useProviderAuthSession({ client, ipc, reloadProviders, loadCatalog, onModelsImported })` mounted once in `App.tsx`.
  - Store `sessionsByProvider: Readonly<Record<string, ProviderAuthSession>>` keyed by `providerId` (per clarification Q1). Maintain one polling timer/abort guard per active flow; clean up all timers on App unmount or cancellation/completion; update providers + force-refresh catalog + call `onModelsImported` once when `status === "authorized"` even if Settings is closed or another provider is selected.
  - Clear a provider's active session entry if `disconnectProvider` or `restartSidecar` runs.
- **Alternatives Considered**:
  - Global singleton `AuthFlow`: rejected per clarification Q1 so multiple providers can authenticate or be inspected independently without clobbering active polling.

### 5. Interrupted Stream Detection Without `finish`
- **Investigation**:
  - `apps/desktop/src/chat-session.ts` (`useChatSession().send`) clears `status` to `"idle"` and sets `isStreaming: false` in `finally`, regardless of whether a `finish` event arrived. If the SSE stream closes prematurely (HTTP 200 followed by abrupt EOF without `finish` and without `event: error`), `streamChat` resolves normally and the UI silently marks the partial message complete!
- **Decision**:
  - Track `let receivedFinish = false` and `let receivedStreamError = false` inside `send()` for the specific `requestId`.
  - In `streamChat`'s `try` completion path (after `await activeClient.streamChat(...)` resolves): if `isCurrentRequest()` and `!receivedFinish && !receivedStreamError`, synthesize a `SidecarSseError` with `code: "STREAM_INTERRUPTED"`, `kind: "transport"`, `message: "Response stream ended unexpectedly before completion"`, `isRetryable: true`, attach it to the assistant message while preserving partial `content`, and invoke `onStreamErrorRef.current?.(interruptedError)`.
  - Intentional `stop()` (`user`, `navigation`, `reset`, `restart`, `unmount`) clears `controllerRef.current` / aborts `controller.signal` before or during `streamChat`, so `isCurrentRequest()` is false and no `STREAM_INTERRUPTED` error is emitted.
- **Alternatives Considered**:
  - Putting `STREAM_INTERRUPTED` detection inside `sidecar-client.ts` by throwing on missing `finish`: keeping it in `chat-session.ts` (or checking `receivedFinish` in `chat-session.ts`) keeps `SidecarClient.streamChat` as a pure SSE event transport while allowing `chat-session.ts` to distinguish `event: error`, `finish`, intentional `AbortController` abort, and abrupt EOF cleanly. (Note: if `reader.read()` rejects due to mid-stream network disconnect, `catch` in `useChatSession` already attaches a `transport` error; we can also preserve `STREAM_INTERRUPTED` or transport error consistently—let's ensure network disconnect after partial SSE or mid-stream rejection clearly sets `STREAM_INTERRUPTED` when `streamChat` throws/terminates mid-stream without `finish` or `event: error`, or check exact `STREAM_INTERRUPTED` code for unexpected stream termination without `finish`!)

### 6. Assistant Message Provenance & Mid-Stream Model Safety
- **Investigation**:
  - `ChatMessage` in `apps/desktop/src/types/sidecar.ts` has `id`, `role`, `content`, `isStreaming`, `error`, with no provenance metadata.
  - `ChatPanel.tsx` passes `isDisabled={!isRuntimeReady}` to `ComposerModelPicker`, allowing the user to open the picker and change `selection` while `isStreaming` is true.
- **Decision**:
  - Define `AssistantMessageMetadata` (`providerId`, `modelId`, `requestId`, `startedAt`) as an optional readonly field `metadata?: AssistantMessageMetadata` on `ChatMessage`, populated immutably when creating the assistant placeholder in `useChatSession.send()`.
  - Render a quiet `provider / model` caption on each assistant message in `ChatView.tsx` using `message.metadata` (resolving `providerId` via the current provider display name/alias lookup with fallback to `providerId`) per clarification Q5.
  - Disable `ComposerModelPicker` when `!isRuntimeReady || isStreaming` and close/block the `Ctrl+/` shortcut while `isStreaming` (clarification Q4).
- **Alternatives Considered**:
  - Allowing picker edits mid-stream: rejected per clarification Q4.

### 7. Explicit `ProviderLoadStatus` & Retry UX
- **Investigation**:
  - `App.tsx` lines 96–110 set `hasLoadedProviders = true` inside `catch` and ignore the error (`void error`). Thus a failed `listProviders()` looks identical to having zero connected providers.
- **Decision**:
  - Introduce `export type ProviderLoadStatus = "idle" | "loading" | "success" | "error"` in `App.tsx` (or `chat-session.ts`). Track `providerLoadStatus` and `providerLoadError: string | undefined`.
  - In `reloadProviders`: set `"loading"` (clearing prior `providerLoadError` or preserving until resolved), `"success"` on resolution, and `"error"` with the extracted message on rejection.
  - Surface `<Banner status="error" elevation="none" title="Could not load providers" description={providerLoadError} endContent={<Button size="sm" variant="secondary" label="Retry" onClick={() => void onRetryProviders()} />} />` in **both** `ChatView.tsx` empty state (when `providerLoadStatus === "error"`, replacing the "Set up a provider" empty state) and `SettingsModelsTab.tsx` (per clarification Q3).
- **Alternatives Considered**:
  - Replacing only Settings error state: rejected per clarification Q3 because Chat is the landing surface.

### 8. Single-Flight Model Catalogs & Stale Request Guard
- **Investigation**:
  - `apps/desktop/src/model-catalogs.ts` line 33 skips forced refreshes (`if (requests.current.has(providerId)) return undefined`) instead of superseding, and returns `rawCatalog` even when superseded (line 52 returns `catalog` unconditionally!) or after disconnect/removal/restart.
- **Decision**:
  - Track `runtimeGenerationRef` (incremented in `clearAllCatalogs()`), per-provider `providerEpochsRef` (incremented in `clearCatalog(providerId)` and when `refresh === true` supersedes an active entry), and `inFlightRef = Map<string, { promise: Promise<DiscoveredModelCatalog | undefined>; token: symbol }>`.
  - When `!refresh` and `inFlightRef.has(providerId)`, return the existing shared `promise`.
  - When `refresh` is true, increment `providerEpochsRef` for `providerId`, replace `inFlightRef` with the new request's `{ promise, token }`, and start the fresh fetch.
  - Inside `try`/`catch`/`finally`, validate `runtimeGenerationRef.current === capturedRuntimeGen && providerEpochsRef.get(providerId) === capturedProviderEpoch && inFlightRef.get(providerId)?.token === token`. If invalidated (superseded, disconnected, plugin unloaded, or sidecar restarted), do **not** mutate `catalogs` state and return `undefined`.
- **Alternatives Considered**:
  - `AbortController` cancellation on `listProviderModels`: `SidecarClient.listProviderModels` has no `signal` param currently; generation + epoch guarding handles all races cleanly without breaking `SidecarClient`'s public signature (and can be tested synchronously/deterministically with deferred mock promises).

### 9. Pure Alias Persistence & App-Owned Manual Selection
- **Investigation**:
  - `apps/desktop/src/provider-aliases.ts` line 96 calls `saveProviderAliases(next)` inside `setAliases((previous) => { ... })`. React StrictMode invokes state updaters twice in dev and expects updaters to be pure. Additionally, the `boolean` return of `saveProviderAliases` is ignored.
  - `apps/desktop/src/components/SettingsModelsTab.tsx` lines 115–116 store `hasUserSelected` and `hasAppliedConnectedDefault` locally in component state, which resets every time Settings closes and unmounts `SettingsModelsTab`.
- **Decision**:
  - Maintain an `aliasesRef` (or compute `next` directly from current `aliases` + `setAliases(next)` outside the updater), call `const saved = saveProviderAliases(next)` outside `setAliases`, track `aliasPersistenceWarning: string | undefined`, and render a non-blocking `<Banner status="warning" ... />` in `SettingsModelsTab` when `saved === false` (cleared on next successful save or dismissal).
  - Lift `hasManualProviderSelection` and `hasAppliedConnectedDefault` into App-owned state in `App.tsx` (resetting only if the selected provider disappears completely and a fallback selection is needed, or preserving manual choice across Settings open/close).
- **Alternatives Considered**:
  - Keeping `hasUserSelected` in `SettingsView`: unmounts when switching back to Chat; must live in `App.tsx`.

### 10. UI Surface Contract & Documentation Alignment (`specs/005-swiss-workbench-ui/`)
- **Investigation**:
  - `specs/005-swiss-workbench-ui/contracts/ui-surface-contract.md` (`SET-L02`, `SET-L06`, §3 ASCII diagram, §5.2 Component Mapping, §7) still specifies a 3-column Settings Models layout with a `220px` provider roster (`List` + `ListItem`), whereas the intentional implemented UI (commit `bde1243`) uses a 2-column Settings Models layout (`220px` rail + fluid detail pane capped at `640px` with an Astryx `Selector` Provider Dropdown).
  - `specs/005-swiss-workbench-ui/spec.md`, `data-model.md`, `contracts/provider-settings-contract.md`, `plan.md`, `tasks.md`, and `quickstart.md` also contain references to the `220px` roster / three-column grid.
- **Decision**:
  - Update `ui-surface-contract.md` (specifically replacing `SET-L02` `220px` provider roster with the two-column layout + Provider Dropdown `Selector` rule, updating `SET-L06`, §3 diagram, §5.2 mapping) and align the companion Feature 05 documents (`spec.md`, `data-model.md`, `contracts/provider-settings-contract.md`, `contracts/chat-session-contract.md`, `quickstart.md`, `plan.md`, `tasks.md`) so the documentation matches the implemented two-column workbench without reverting the UI.
- **Alternatives Considered**:
  - Re-adding a 220px roster column: explicitly forbidden by prompt item 10.
