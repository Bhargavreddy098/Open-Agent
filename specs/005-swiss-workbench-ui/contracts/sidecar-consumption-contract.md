# Sidecar Consumption Contract

**Feature**: `005-swiss-workbench-ui` | **Date**: 2026-12-08

**Applies to**: `apps/desktop/src/transport/sidecar-client.ts`, `tauri-ipc.ts`, `types/sidecar.ts`, `App.tsx`, and every UI module that reads runtime/provider state.

This contract records exactly which existing Features 001–004 capabilities the workbench consumes and how. **No endpoint, field, IPC command, or runtime behavior is added or changed.** All listed shapes are already implemented; the UI must treat them as read-only contracts.

---

## 1. Non-Negotiable Boundaries

| ID | Rule |
|---|---|
| SC-01 | No file under `packages/ai`, `apps/sidecar`, or `apps/desktop/src-tauri` is modified. |
| SC-02 | `apps/desktop` imports no `@openagent/ai` module or type. Enforced by `scripts/lint.ts`. |
| SC-03 | The frontend talks to the runtime only through `SidecarClient` HTTP/SSE and to the native shell only through `SidecarIpcBridge` commands. |
| SC-04 | No direct `fetch` to a provider, no direct vault access, no keychain access, no filesystem access from the WebView. |
| SC-05 | No new dependency, endpoint, query parameter, header, or payload field is introduced by this feature. |
| SC-06 | Existing DTOs in `types/sidecar.ts` are consumed unchanged. If a field is absent, the UI degrades; it does not invent data. |

---

## 2. Tauri IPC (native shell)

| Command | Bridge method | Input | Output | Used by |
|---|---|---|---|---|
| `get_sidecar_connection` | `getSidecarConnection()` | none | `SidecarConnection { baseUrl, token }` | App bootstrap / restart |
| `get_sidecar_status` | `getSidecarStatus()` | none | `SidecarStatus { state, port?, restartCount, lastError? }` | App 2s poll, Sidecar tab |
| `restart_sidecar` | `restartSidecar()` | none | `SidecarConnection` | Sidecar tab |
| `open_external_url` | `openExternalUrl(url)` | `{ url }` | `void` | OAuth PKCE and Device Code launch |

**Rules**

| ID | Rule |
|---|---|
| IPC-01 | App polls `getSidecarStatus` every 2 seconds while mounted. The poll is single-flight and cleared on unmount. |
| IPC-02 | The poll does not run in browser preview (`isBrowserPreview === true`). |
| IPC-03 | Restart is serialized by App's `isRestarting` guard; a second activation while restarting is ignored. |
| IPC-04 | Restart aborts an active chat stream first, retains the transcript, then clears the cached connection and catalogs and reloads providers. |
| IPC-05 | `openExternalUrl` is only called with an absolute `https:` URL validated by the caller. The Rust shell re-validates. |
| IPC-06 | `IpcCommandError` is caught and rendered as readable text with its `code`; no uncaught rejection. |
| IPC-07 | In preview, no IPC method is called. The bridge's preview flag alone drives the offline notice. |

`SidecarConnection` contains a session token used by the HTTP client. It is never rendered, logged, or stored outside the client's in-memory connection.

---

## 3. HTTP/SSE Endpoints

All requests carry the authenticated connection. Existing client methods:

| Method | HTTP | Path | Consumed by |
|---|---|---|---|
| `listProviders()` | `GET` | `/v1/providers` | App, roster, Chat target |
| `connectApiKey(providerId, input)` | `POST` | `/v1/providers/{id}/connect` | Save & Fetch (API key) |
| `disconnectProvider(providerId)` | `POST` | `/v1/providers/{id}/disconnect` | Disconnect, OAuth cancel fallback |
| `startOAuthPkce(providerId, input?)` | `POST` | `/v1/providers/{id}/oauth/start` | PKCE |
| `getOAuthStatus(providerId, flowId)` | `GET` | `/v1/providers/{id}/oauth/status?flowId=` | PKCE poll |
| `startDeviceAuth(providerId, input?)` | `POST` | `/v1/providers/{id}/device/start` | Device Code |
| `getDeviceStatus(providerId, flowId)` | `GET` | `/v1/providers/{id}/device/status?flowId=` | Device Code poll |
| `cancelDeviceAuth(providerId, flowId?)` | `POST` | `/v1/providers/{id}/device/cancel` | Device cancel |
| `listProviderModels(providerId, refresh?)` | `GET` | `/v1/providers/{id}/models` or `/models/refresh` | Model list, Save & Fetch |
| `listPlugins()` | `GET` | `/v1/plugins` | Plugins tab |
| `registerPlugin(input)` | `POST` | `/v1/plugins` | Plugins tab |
| `unloadPlugin(pluginId)` | `DELETE` | `/v1/plugins/{id}` | Plugins tab |
| `streamChat(request, options)` | `POST` | `/v1/chat/stream` | Chat |

### 3.1 Chat stream

```ts
type ChatStreamRequest = {
  system?: string
  provider?: string
  model?: string
} & (
  | { prompt: string; messages?: never }
  | { prompt?: never; messages: ReadonlyArray<{ role: "user" | "assistant"; content: string }> }
)
```

- SSE events: `text-start`, `text-delta`, `text-end`, `reasoning-*`, `finish` with optional usage, `error` with `SidecarSseError`, plus unknown events ignored.
- Abort via `StreamChatOptions.signal`.
- No API key, token, or secret is included in the request; the sidecar owns credentials.
- The client refreshes the connection once on `401` using the existing internal path; the UI must not duplicate that logic.

### 3.2 Provider input shapes (existing)

```ts
ApiKeyConnectInput  = { authMode: "apiKey"; apiKey: string; baseURL?; defaultModel?; skipValidation? }
OAuthStartInput     = { clientId?; authorizeUrl?; tokenUrl?; scopes?; baseURL?; defaultModel? }
DeviceStartInput    = { clientId?; deviceAuthorizationUrl?; tokenUrl?; scopes?; baseURL?; defaultModel? }
RegisterPluginInput = { id; name; kind: "openai-compatible" | "anthropic-compatible"; baseURL; supportedAuthModes?; supportsDiscovery? }
```

The UI sends only `authMode`, `apiKey`, and `baseURL` for API keys. OAuth/Device calls send at most `baseURL` from this UI. `defaultModel` and `skipValidation` are not used.

---

## 4. Response Handling

| Status | Handling |
|---|---|
| `2xx` | Parse typed DTO; update only the relevant state. |
| `401` | Let the client's existing single refresh path run; on failure surface a readable "Session expired" banner. No credential prompt loop. |
| `4xx` with `SidecarErrorResponse` | Show `error.code` and `error.message` inline; keep the form usable. |
| `5xx` | Show a retryable runtime error; do not mark provider connected. |
| Network failure | "Could not reach the local runtime"; restart guidance in Settings/Sidecar. |
| Malformed body | Treat as a runtime error; never crash the React tree. |
| SSE `error` event | Attach structured error to the assistant message per [chat-session-contract.md](./chat-session-contract.md). |

All error handling uses `async`/`await` with `try`/`catch`/`finally`, narrows `unknown`, preserves `cause` where rethrown, and never logs request bodies or credentials.

---

## 5. Browser Preview (zero-call mode)

When `SidecarIpcBridge.isBrowserPreview === true`:

| ID | Rule |
|---|---|
| PREV-01 | App makes zero IPC calls and zero HTTP calls, including status polling and provider listing. |
| PREV-02 | Chat renders the offline shell with a preview notice; composer is disabled; `New Chat` and Settings navigation remain operable. |
| PREV-03 | Settings renders the rail and tabs; provider/config controls are disabled with the preview explanation; no "connected" state is fabricated. |
| PREV-04 | Sidecar tab shows `Browser preview`, `Unavailable`, and no restart control. |
| PREV-05 | `openExternalUrl` is never called. |
| PREV-06 | Preview detection uses the existing `isBrowserPreview` flag; no probe request is attempted to confirm availability. |

---

## 6. State Ownership from Runtime Data

| Runtime input | App state | Notes |
|---|---|---|
| `SidecarStatus` | `sidecarStatus`, `isRestarting` | Polled every 2s; drives readiness and status dot |
| `SidecarConnection` | Client construction only | Never rendered or persisted |
| `ProviderSummary[]` | `providers` | Reloaded after connect, OAuth/device completion, disconnect, plugin change, restart |
| `DiscoveredModelCatalog` | Shared catalogs | Imported on save/fetch and manual refresh; cleared on disconnect/restart |
| `PluginSummary[]` | `plugins` | Loaded in Plugins tab; reloaded after register/unload |
| Auth flow results | Transient flow state | Cleared on completion/cancel/unmount |
| `StreamEvent` | Chat session | See chat-session contract |

| ID | Rule |
|---|---|
| SYNC-01 | `listProviders` is reloaded after any provider mutation and after a successful restart. |
| SYNC-02 | Only one provider-list request is in flight at a time; a newer reload may replace an older result, but stale failures never overwrite newer state. |
| SYNC-03 | Catalog loads are keyed per provider and single-flight; manual refresh forces `refresh = true`. |
| SYNC-04 | No runtime data is written to `localStorage` except non-secret provider aliases. |
| SYNC-05 | On sidecar error/stopped, cached catalogs are not presented as usable; Chat readiness derives from live status. |

---

## 7. Sidecar Status Mapping

| `SidecarLifecycleState` | Label | Chat readiness | Restart |
|---|---|---|---|
| `starting` | Starting | Not ready | Enabled |
| `running` | Ready | Ready when a target exists | Enabled |
| `restarting` | Restarting | Not ready | Disabled |
| `stopped` | Stopped | Not ready | Enabled |
| `error` | Error | Not ready | Enabled |
| preview | Browser preview | Not ready | Hidden |

`Restart count` is displayed as-is (non-negative integer). `lastError` is wrapped and shown in the diagnostics table.

---

## 8. Prohibited Consumption

The UI must not call or display:

- `/v1/chat` non-streaming or any alternate completion route.
- Any MCP, tool-registry, permissions, routing, history/SQLite, compaction, or multi-agent endpoint.
- Provider model mutation beyond refresh; no model add/delete/update.
- Vault contents, keychain entries, raw tokens, or `SidecarConnection.token`.
- Sidecar logs beyond `lastError`.

If a capability is absent from the client and DTOs, it is out of scope and must not be stubbed, faked, or hidden behind a placeholder control.

---

## 9. Verification Obligations

| Check | Command / test |
|---|---|
| No AI SDK import | `bun run lint` (`frontend-ai-sdk-isolation`) |
| No sidecar/runtime contract change | `git diff --stat` shows no `packages/ai`, `apps/sidecar`, `apps/desktop/src-tauri` changes |
| Type safety | `bun run --cwd apps/desktop typecheck` |
| HTTP/SSE behavior | `bun test` with mocked `fetch` streams |
| IPC behavior | `bun test` with mocked `SidecarIpcBridge` |
| Preview zero-call | `provider-ui.test.tsx` asserts no fetch/IPC invocations |
| Production build | `bun run --cwd apps/desktop build` |
