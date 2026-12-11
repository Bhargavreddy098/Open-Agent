# Contract: React Frontend Transport & Streaming UI (`apps/desktop`)

## 1. Boundary Rule
- `apps/desktop` MUST have **zero** imports or package dependencies on `@openagent/ai` (enforced by `scripts/lint.ts`).

## 2. Typed Tauri IPC Adapter (`src/transport/tauri-ipc.ts`)
- Interface `SidecarIpcBridge`:
  - `getSidecarConnection(): Promise<SidecarConnection>`
  - `getSidecarStatus(): Promise<SidecarStatus>`
  - `restartSidecar(): Promise<SidecarConnection>`
- Default production implementation delegates to `@tauri-apps/api/core` `invoke(...)`; tests inject mock `SidecarIpcBridge`.

## 3. Authenticated HTTP/SSE Client (`src/transport/sidecar-client.ts`)
- Fetches `{ baseUrl, token }` from `getSidecarConnection()`, caches it, and issues `POST ${baseUrl}/v1/chat/stream` with `Authorization: Bearer ${token}` and `signal`.
- If the request receives `401` or a network connection failure (indicating background sidecar crash/restart rotated port/token), refreshes `{ baseUrl, token }` once via `getSidecarConnection()` and retries before emitting a failure.
- Parses SSE frames (`event:` + `data:`) incrementally from `response.body`, dispatching typed events (`text-delta`, `finish`, `error`) until completion or `AbortController.abort()`.

## 4. React + Astryx Components & Styling

All presentation controls under `apps/desktop` MUST compose strictly from `@astryxdesign/core/<ComponentName>` imports wrapped at the root by Astryx `<Theme>` (with `@astryxdesign/core/reset.css` and `@astryxdesign/core/astryx.css` imported in `src/main.tsx` and custom themes defined via `defineTheme` in `src/astryx-themes.ts`). Hand-rolling raw HTML UI controls (`<button>`, `<input>`, `<textarea>`, `<select>`, custom badges/alerts/cards) or adding competing UI libraries is forbidden; Tailwind CSS utilities are restricted to layout glue, spacing, and light `className` overrides on Astryx components.

| Unit | Implementation & Responsibilities |
|---|---|
| `App.tsx` + `main.tsx` | Imports `@astryxdesign/core/reset.css` & `astryx.css`, wraps tree in Astryx `<Theme>` (using `src/astryx-themes.ts`) + native class `ErrorBoundary`. |
| `ErrorBoundary.tsx` | Native React class component isolating unexpected UI rendering exceptions; renders Astryx `Alert`/`Button` reset recovery UI. |
| `StatusBadge.tsx` | Displays `SidecarStatus` (`starting`, `running`, `restarting`, `stopped`, `error`, optional `port`, `restartCount`) using `useState` and Astryx status indicator / `Button` (`Restart Sidecar` calling `restartSidecar()`). |
| `ChatPanel.tsx` | Functional component using `useState` (controlled prompt draft), `useReducer` (`ChatStreamState`), `useEffect` (aborts active `AbortController` on unmount), and `useRef` (holds active `AbortController`), composed with Astryx `TextArea`/`Input`, `Button` (`Send`/`Cancel`), and `Alert` (mid-stream errors). |
