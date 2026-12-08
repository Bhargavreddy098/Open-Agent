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

## 4. React Components & Hooks
- `ErrorBoundary`: Native React class component isolating unexpected UI rendering exceptions with reset/recovery UI.
- `StatusBadge`: Renders `SidecarStatus` (`starting`, `running`, `restarting`, `stopped`, `error`, optional `port`, `restartCount`) using `useState` to track local status/restarting UI state and a Restart button calling `restartSidecar()`.
- `ChatPanel`: Functional component using `useState` (for controlled prompt draft input), `useReducer` (for `ChatStreamState`), `useEffect` (aborts in-flight `AbortController` on unmount), and `useRef` (holds active `AbortController`), supporting prompt submission, incremental streaming delta rendering, Cancel button, and mid-stream error display.
- Styling: Utility-first Tailwind CSS v4 with centralized `@theme` tokens in `src/tokens.css`.
