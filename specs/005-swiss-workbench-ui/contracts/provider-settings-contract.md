# Provider Settings Contract

**Feature**: `005-swiss-workbench-ui` | **Date**: 2026-12-08

**Applies to**: `apps/desktop/src/components/SettingsView.tsx`, `SettingsModelsTab.tsx`, `SettingsSidecarTab.tsx` (new), `PluginsPanel.tsx`, `provider-aliases.ts` (new), `App.tsx`.

This contract defines the Settings Workbench behavior against the existing provider, auth, model, plugin, and sidecar capabilities. It introduces no sidecar endpoint, field, or Tauri IPC change. Credentials never enter this feature's persistence.

---

## 1. Roster and Selection

```ts
export type ProviderSource = "builtin" | "compatible" | "plugin"

export interface ProviderRosterEntry {
  readonly providerId: string
  readonly canonicalName: string
  readonly displayName: string
  readonly source: ProviderSource
  readonly status: ProviderConnectionStatus
  readonly statusLabel: string
  readonly supportedAuthModes: ReadonlyArray<AuthMode>
  readonly authMode: AuthMode
  readonly baseURL?: string
  readonly defaultModel?: string
  readonly modelCount: number
  readonly lastError?: string
}
```

Derivation:

| Field | Rule |
|---|---|
| `source` | `plugin` when `ProviderSummary.source === "plugin"`; `compatible` when `providerId` is `openai-compatible` or `anthropic-compatible`; else `builtin`. |
| `displayName` | Valid alias for `providerId`, else `ProviderSummary.name`. |
| `supportedAuthModes` | DTO values minus `none`; used only for the switcher. If empty, show `Not supported` and no start action. |
| `authMode` | Stored credential mode, else `none`. |
| `statusLabel` | `Not configured`, `Connecting`, `Connected`, `Error`, `Expired`. |
| `modelCount` | `catalogs[providerId]?.catalog?.models.length ?? 0`; never triggers a fetch. |

Ordering: OpenAI, Anthropic, Google Gemini, OpenAI Compatible, Anthropic Compatible, then plugins by `displayName` then `providerId`. Unknown built-ins follow in stable `providerId` order.

| ID | Rule |
|---|---|
| PS-01 | On initial load of `Models`, select the first connected provider in roster order; if none, select the first roster entry. Manual selections via the Provider `Selector` dropdown are owned by `App` and survive Settings close/reopen without being overridden by auto-selection. |
| PS-02 | Selecting another provider resets key input, method override, reveal state, and inline draft errors, while App-owned active OAuth/Device Code polling sessions for any provider continue undisturbed. |
| PS-03 | Provider dropdown options show status dot + status text + display name + canonical ID + fetched model count. |
| PS-04 | A provider in `expired` state remains selectable and prompts re-authentication; it is never an effective Chat target. |
| PS-05 | The provider selector lists no controls that are out of scope (MCP, routing, permissions, history). |

---

## 2. Display Alias Persistence

**Module**: `provider-aliases.ts`

```ts
const STORAGE_KEY = "openagent.provider-aliases.v1"
const MAX_ALIAS_LENGTH = 80

interface AliasEnvelope {
  readonly version: 1
  readonly aliases: Readonly<Record<string, string>>
}

export function readAliases(): Readonly<Record<string, string>>
export function getAlias(providerId: string): string | undefined
export function setAlias(providerId: string, rawValue: string): void
export function validateAlias(rawValue: string): { ok: true; value: string } | { ok: false; message: string }
```

| ID | Rule |
|---|---|
| PA-01 | An alias is trimmed, must be ≤ 80 characters, and must contain no C0/C1 control characters. Invalid input shows a non-blocking inline message and is not persisted. |
| PA-02 | Empty after trim deletes the entry and restores the canonical name. |
| PA-03 | Aliases are keyed by canonical `providerId` and applied only to display surfaces: roster, detail heading, Chat specification chip, and picker group label. Canonical IDs remain visible in monospace identity rows. |
| PA-04 | Alias values are never sent to the sidecar in `connectApiKey`, `startOAuthPkce`, `startDeviceAuth`, `registerPlugin`, or any other payload. |
| PA-05 | Commit on `Save & Fetch Models` and on field blur. No per-keystroke writes. |
| PA-06 | Corrupt JSON, wrong version, unavailable storage, or quota failure falls back to canonical names and never blocks provider setup. Storage writes run outside React state updaters and surface a non-blocking warning banner when `saveProviderAliases()` returns `false`. |
| PA-07 | Orphaned aliases (provider absent) are retained and ignored until the provider returns. |
| PA-08 | The alias never changes `providerId`, credentials, connection status, base URL, model catalog, or any sidecar data. |

---

## 3. Detail Pane Fields

| Field | Control | Visibility | Rules |
|---|---|---|---|
| `Provider Name` | `TextInput` | Always | Alias editor per §2. Placeholder shows canonical name. |
| Canonical provider ID | Monospace `Text` | Always | Read-only identity row; wraps if long. |
| Connection status | `StatusDot` + `Text` | Always | Text + color; includes last error when present. |
| `Base URL` | `TextInput` | Always | Trimmed; empty means provider default. Must be absolute `http:`/`https:` when present. Monospace. |
| Auth method | `SegmentedControl` | When ≥ 2 supported modes | Only `apiKey`, `oauthPkce`, `deviceCode` values the provider declares. Default = stored `authMode` if supported, else first supported. |
| `API Key` | `TextInput` (password) + `IconButton` reveal | Always when API-key auth is supported | Masked by default. Reveal toggles type only; value never persists after submission. |
| Vault indicator | `Text` + icon | After successful key save | "Stored in operating system vault" without value. |
| `Save & Fetch Models` | `Button` | Always | Primary ink button; disabled during in-flight auth/save. |
| `Disconnect` | `Button variant="destructive"` | When status is connected/expired | `AlertDialog` confirmation. |

| ID | Rule |
|---|---|
| PS-06 | `Provider Name`, `Base URL`, and `API Key` (when applicable) are directly visible; no accordion, collapsed section, or modal is required to reach them. |
| PS-07 | The API key input is cleared from React state immediately before the network call, whether it succeeds or fails. It is never rendered after submission and never written to storage or logs. |
| PS-08 | A stored credential may be reused without re-entering the key only when the base URL is unchanged. Changing the base URL requires a new key. |
| PS-09 | Inline validation errors appear next to the field; a failed save does not appear connected and does not retain the invalid key. |
| PS-10 | The detail pane never displays `oauthClientId`, `oauthTokenUrl`, access tokens, refresh tokens, or client secrets. |
| PS-11 | Auth method changes do not mutate the stored provider until an explicit save/start succeeds. |

---

## 4. Save & Fetch Models

Primary action sequence:

```text
onSaveAndFetch():
  1. Validate alias; commit alias if changed.
  2. Validate baseURL (empty or absolute http/https).
  3. Capture method = selected auth method.
  4. If method === "apiKey":
       if new apiKey present:
         key = apiKey; clear apiKey state;
         await connectApiKey(providerId, { authMode: "apiKey", apiKey: key,
                                            baseURL? })
       else if status is connected and baseURL unchanged:
         skip connect (reuse stored credential)
       else:
         inline error: "Enter an API key to connect this provider."
         return
  5. If method === "oauthPkce":
       validate authorize URL after start (https:); start flow; open externally;
       store flow; reload providers; return (models fetched on completion).
  6. If method === "deviceCode":
       start flow; store flow; reload providers; return (models on completion).
  7. await loadCatalog(providerId, refresh = true).
  8. Apply auto-selection rule (PS-13).
  9. Show "Models fetched" + provenance; inline errors otherwise.
```

| ID | Rule |
|---|---|
| PS-12 | `Save & Fetch Models` is single-flight. Repeated activation while saving, authenticating, or refreshing is ignored and the control is disabled. |
| PS-13 | Auto-select the first fetched model only when the effective Chat target was `undefined` before the fetch. If a usable target exists, never steal it. |
| PS-14 | The fetched catalog populates the shared App-level catalog state immediately; Chat sees it without reload, remount, or refetch. |
| PS-15 | Zero models is an explicit empty state; no model is auto-selected. |
| PS-16 | A discovery failure keeps any static fallback catalog visible with a non-blocking warning; the save itself may still have succeeded. |
| PS-17 | Errors are inline, actionable, and preserve already-entered non-secret fields. |
| PS-18 | The action never calls an endpoint outside `connectApiKey`, `startOAuthPkce`, `startDeviceAuth`, `listProviderModels`, or `get*Status`/`cancelOAuth`/`cancelDeviceAuth`. |

---

## 5. Authentication Flows

### OAuth 2.0 PKCE

| Step | Behavior |
|---|---|
| Start | `startOAuthPkce(providerId, { baseURL? })` → `OAuthFlowStartResult`. |
| Validate | `authorizeUrl` must parse as an absolute `https:` URL before launching. |
| Launch | `ipc.openExternalUrl(authorizeUrl)`; if the bridge is absent, show an inline error with the URL selectable. |
| Progress | Panel shows `Waiting for browser approval`, provider name, and a `Cancel` action. No token is shown. |
| Poll | `getOAuthStatus(providerId, flowId)` every ~400 ms while pending; one timer at a time. |
| Success | Status `authorized` → reload providers, refresh catalog once, clear flow, vault indicator. |
| Failure/expiry | Inline message; provider not shown connected; flow cleared. |
| Cancel | Call `POST /v1/providers/:providerId/oauth/cancel` (with `flowId`), stop polling, clear local flow, and reload providers so the sidecar closes the callback listener, rejects late callbacks, preserves stored credentials, and restores prior connection status. |

### Device Code

| Step | Behavior |
|---|---|
| Start | `startDeviceAuth(providerId, { baseURL? })` → `DeviceFlowStartResult`. |
| Display | `userCode` and `verificationUri` in monospace; `verificationUriComplete` used for the external launch when present. |
| Launch | Validate `https:` then `ipc.openExternalUrl(...)`. |
| Poll | `getDeviceStatus(providerId, flowId)` at `max(1, intervalSec) * 1000` ms; stop at `expiresAt`. One timer at a time. |
| Success | Reload providers, refresh catalog once, clear flow, vault indicator. |
| Cancel | `cancelDeviceAuth(providerId, flowId)`, stop polling, clear flow, reload providers. |
| Expiry | Inline `Code expired` message and a `Start again` action. |

| ID | Rule |
|---|---|
| PSA-01 | The switcher shows only modes in `supportedAuthModes`; `none` is never offered. |
| PSA-02 | Both flows show explicit `Cancel`; cancellation never displays an error or a token. |
| PSA-03 | Completion updates the roster and shared catalogs exactly once; no duplicate completion calls after cancel or unmount. |
| PSA-04 | Active OAuth/Device Code polling is owned by `App` (`useProviderAuthSession()`) keyed per `providerId` so closing Settings or switching providers preserves polling; timers are cleaned up only on completion, explicit cancellation, disconnect/plugin unload, sidecar restart, or App unmount. |
| PSA-05 | Browser launch is `https:` only and goes through `SidecarIpcBridge.openExternalUrl`; no `window.open` fallback in Tauri, no `http:` launch. |
| PSA-06 | No access token, refresh token, client secret, device code secret, or authorization code is stored in React state or rendered. The user code is not a secret and may be displayed. |
| PSA-07 | If the flow finishes after the user navigated to another provider or closed Settings, the roster/catalog update still occurs once; reopening Settings reflects the completed connection immediately. |

---

## 6. Model List

| ID | Rule |
|---|---|
| PM-01 | Each row shows the model ID in tabular monospace and its display name when present. |
| PM-02 | Exactly one provenance tag is rendered per catalog: `remote → Live`, `cache → Cached`, `static-fallback → Static fallback`. |
| PM-03 | Provenance is neutral text/tag styling, not emerald/amber health color. |
| PM-04 | `Refresh` always calls `listProviderModels(providerId, true)` and is single-flight for that provider. |
| PM-05 | `Use in Chat` sets the explicit selection and returns to Chat. |
| PM-06 | Loading, empty, error, and fallback-warning states are explicit; the stale list is not silently blanked during refresh. |
| PM-07 | Disconnecting a provider clears its catalog from shared state; the detail list shows the disconnected empty state. |
| PM-08 | Model IDs and warnings wrap or scroll inside the pane; no ellipsis truncation of the ID. |
| PM-09 | Model count in the roster reflects only loaded catalogs; no background fetch is triggered by rendering the roster. |

---

## 7. Disconnect

| Step | Behavior |
|---|---|
| Trigger | `Disconnect` (destructive) opens `AlertDialog` naming the display name. |
| Confirm | Stop any active stream if the provider is the Chat target; `disconnectProvider(providerId)`; clear catalog; reload providers. |
| Result | Status returns to `Not configured`; Chat target reconciles per CS-19; vault indicator disappears. |
| Cancel | No network call; focus returns to the Disconnect control. |

| ID | Rule |
|---|---|
| PD-01 | Disconnect is confirmed and never fires from a single click. |
| PD-02 | Disconnect removes the stored credential through the existing sidecar capability; the UI never handles the secret. |
| PD-03 | Disconnect clears only that provider's catalog and never mutates another provider. |
| PD-04 | Chat never targets the disconnected provider after reconciliation. |

---

## 8. Plugins Tab

Table columns: Name, Identifier (monospace), Kind, Auth modes, Discovery (`Yes`/`No`), State (dot + `Loaded`/`Registered`), Actions (Remove).

Registration form fields: ID, Display name, Kind (`OpenAI-compatible` | `Anthropic-compatible`), Base URL, Discovery (`CheckboxInput`). No free-form code, headers, scripts, or MCP configuration.

| ID | Rule |
|---|---|
| PP-01 | Empty registry shows the registration form inline instead of a dead end. |
| PP-02 | With plugins present, the form remains available in a collapsible `Register a plugin` section. |
| PP-03 | Validation: ID, name, and base URL required after trim; ID matches `^[a-z0-9][a-z0-9-]*$` and is ≤ 48 characters; name ≤ 80; base URL absolute `http:`/`https:`; duplicate ID rejected inline. |
| PP-04 | Submit calls `registerPlugin({ id, name, kind, baseURL, supportsDiscovery })`, then reloads plugins and providers so the roster and Chat see the new provider. |
| PP-05 | Remove uses `AlertDialog`, calls `unloadPlugin(id)`, reloads plugins and providers, and reconciles Chat selection. |
| PP-06 | Long identifiers, kinds, and auth mode lists wrap inside the cell; no ellipsis. |
| PP-07 | No plugin field accepts executable code and no UI path evaluates plugin input. |
| PP-08 | Failures are inline, actionable, and do not leave a half-registered row. |

---

## 9. Sidecar Tab

Diagnostics table rows: Status (`Starting`/`Ready`/`Restarting`/`Stopped`/`Error`/`Browser preview`), Endpoint (`127.0.0.1:{port}` or `Unavailable`), Transport (`HTTP + SSE · loopback` or `Unavailable in browser preview`), Restart count, Last error (wrapped).

| ID | Rule |
|---|---|
| PSI-01 | Status is text + dot; raw lifecycle tokens are never displayed. |
| PSI-02 | `Restart Sidecar` is available in Tauri when not already restarting, including from stopped/error; it is disabled during restart and in preview. |
| PSI-03 | Restart is serialized through App's existing `isRestarting` guard; double activation is ignored. |
| PSI-04 | Before restart, App stops any active chat stream while retaining the transcript. On success, it clears the cached connection and catalogs, reloads providers, and reconciles the Chat target. |
| PSI-05 | In browser preview, show the notice, an offline snapshot, disable native actions, and perform zero IPC/HTTP calls. |
| PSI-06 | Errors from `restartSidecar` render with their typed code/message and leave the tab usable. |
| PSI-07 | No log viewer, shell, or out-of-scope diagnostic is added. |

---

## 10. Cross-Surface Invariants

| ID | Rule |
|---|---|
| PX-01 | Settings never mutates the Chat transcript, draft, or usage. It only updates providers, catalogs, aliases, plugins, and explicit selection where specified. |
| PX-02 | Opening Settings mid-stream does not abort the stream and does not issue a second request. |
| PX-03 | `Back to Chat` and `Esc` return without a reload and restore Chat exactly as left. |
| PX-04 | Saving or disconnecting while the sidecar is not running is blocked with a readable notice; no optimistic "connected" state is shown. |
| PX-05 | Settings remains navigable while the sidecar is starting, stopped, or errored; unavailable actions are disabled with explanations. |
| PX-06 | No provider list, duplicate provider action, or out-of-scope navigation entry is introduced in Chat. |

---

## 11. Test Obligations

`provider-ui.test.tsx` covers: roster ordering and auto-selection; alias commit/clear/corrupt-storage fallback; save/fetch with key clearing and vault indicator; first-model auto-selection only when no target; selection stealing prevention; provenance labels; refresh; `Use in Chat`; disconnect confirmation and catalog clearing; OAuth/Device start, poll, success, cancel, and HTTPS validation; plugin table, registration validation, duplicate rejection, removal; sidecar diagnostics and serialized restart; preview zero-call behavior.
