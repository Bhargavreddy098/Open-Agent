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

## 3. Native React + Astryx UI Components

All UI controls under `apps/desktop` MUST compose strictly from `@astryxdesign/core/<ComponentName>` imports inside the root Astryx `<Theme>` (`@astryxdesign/core/reset.css`, `@astryxdesign/core/astryx.css`, and `defineTheme` definitions in `src/astryx-themes.ts`). Raw HTML UI primitives (`<button>`, `<input>`, `<textarea>`, `<select>`, custom badges/alerts/tabs/cards) and competing UI libraries are forbidden; Tailwind CSS classes are permitted solely for layout glue, spacing, and light `className` overrides on Astryx components (`astryx swizzle` allowed only when props, `defineTheme`, or `className` are insufficient).

| Component | Astryx Primitives & Hooks Behavior |
|---|---|
| `App.tsx` | Wrapped in Astryx `<Theme>` (`src/astryx-themes.ts`) + `ErrorBoundary`, composes Astryx header/navigation controls (`Button`), `StatusBadge`, collapsible/tabbed `ProviderManager`, and `ChatPanel` using Tailwind CSS exclusively for layout glue. |
| `ProviderManager.tsx` | Functional component (`useState`, `useEffect` with deterministic polling timer cleanup, `useRef`) rendering built-in & plugin providers with Astryx `Badge`/`Alert`/`Tabs`/`Card`, masked `Input` (API key cleared immediately on submit) + `Button`, OAuth PKCE `Button` (`ipc.openExternalUrl(authorizeUrl)` + polling), Device Code `Card`/`Button` (`userCode`, verification link, `Cancel Auth`), declarative plugin `Input`/`Select`/`Button` form, and `Refresh Models` / `Disconnect` actions. |
| `ChatPanel.tsx` | Composes Astryx `Select` controls for connected `Provider` and `Model` (`listProviderModels(selectedProvider)`), Astryx prompt input + `Send`/`Cancel` `Button`s, and `Alert` error banner, automatically refreshing options when `ProviderManager` updates connections. |
