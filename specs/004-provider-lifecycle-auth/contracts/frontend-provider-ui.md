# Contract: React Provider Management & Chat Selector UI (`apps/desktop`)

## 1. Security & Boundary Rules

- `apps/desktop` continues to have **zero** `@openagent/ai` imports or dependencies (enforced by `scripts/lint.ts`).
- Raw API keys typed into the connection input MUST exist only in local component form state briefly while submitting `POST /v1/providers/:id/connect` and be cleared immediately once submitted; zero tokens/keys are stored in React state, context, `localStorage`, or returned from `GET /v1/providers` / IPC.
- Launching an external browser for OAuth PKCE or Device Code verification URIs delegates strictly to `ipc.openExternalUrl(url)` (`open_external_url` Rust IPC command).

## 2. Transport Extensions

- **`tauri-ipc.ts` (`SidecarIpcBridge`)**:
  - Adds `openExternalUrl(url: string): Promise<void>` invoking `open_external_url`.
- **`sidecar-client.ts` (`SidecarClient`)**:
  - Adds authenticated methods reusing Feature 03's connection cache + single-retry stale-`401` refresh (`ProviderSummary` mirrors `ProviderConnectionRecord` fields identically with zero internal server lock state or secrets):
    - `listProviders(): Promise<ReadonlyArray<ProviderSummary>>`
    - `connectApiKey(providerId: string, payload: ApiKeyConnectInput): Promise<ProviderSummary>`
    - `disconnectProvider(providerId: string): Promise<ProviderSummary>`
    - `startOAuthPkce(providerId: string, options?: OAuthStartInput): Promise<OAuthFlowStartResult>`
    - `getOAuthStatus(providerId: string, flowId: string): Promise<OAuthFlowStatusResult>`
    - `startDeviceAuth(providerId: string, options?: DeviceStartInput): Promise<DeviceFlowStartResult>`
    - `getDeviceStatus(providerId: string, flowId: string): Promise<DeviceFlowStatusResult>`
    - `cancelDeviceAuth(providerId: string, flowId?: string): Promise<void>`
    - `listPlugins(): Promise<ReadonlyArray<PluginSummary>>`
    - `registerPlugin(input: RegisterPluginInput): Promise<PluginSummary>`
    - `listProviderModels(providerId: string, refresh?: boolean): Promise<DiscoveredModelCatalog>`
    - Extends `streamChat({ prompt, provider?, model?, system? }, options)` cleanly.

## 3. Native React + Tailwind CSS Components

- **`ProviderManager.tsx`**:
  - Functional component using `useState`, `useEffect` (with deterministic unmount / cancellation timer cleanup for OAuth/Device polling), and `useRef`:
    - Displays built-in & registered plugin providers with status badges (`disconnected`, `connecting`, `connected`, `error`, `expired`), auth mode labels, active `baseURL`, `defaultModel`, and `lastError`.
    - Connect flow tabs/selectors based on `supportedAuthModes`:
      - **API Key**: Masked password field (`type="password"`), optional `baseURL` & default model, cleared on successful connect.
      - **OAuth PKCE**: "Connect with Browser" button calling `startOAuthPkce` -> `ipc.openExternalUrl(authorizeUrl)` + polling `getOAuthStatus` until `"authorized"` / `"failed"` (cancellable on unmount).
      - **Device Code**: Displays `userCode` + verification link button calling `ipc.openExternalUrl(verificationUri)`, shows pending poll indicator, and provides a "Cancel Auth" button calling `cancelDeviceAuth`.
    - Connected provider controls: "Refresh Models" (`listProviderModels(id, true)` showing discovered model count + fallback warning if any) and "Disconnect" button calling `disconnectProvider(id)`.
- **`ChatPanel.tsx`**:
  - Adds accessible Provider `<select>` (connected providers) and Model `<select>` (populated from `listProviderModels(selectedProvider)`), automatically updating when `ProviderManager` connects/refreshes/disconnects a provider, and passing `{ provider, model }` to `client.streamChat(...)`.
- **`App.tsx`**:
  - Wrapped in `ErrorBoundary`, composes `StatusBadge`, collapsible/tabbed `ProviderManager`, and `ChatPanel` using Tailwind CSS v4 utilities and `tokens.css` variables.
