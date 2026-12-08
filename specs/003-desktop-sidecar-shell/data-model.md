# Data Model & State Transitions: Feature 03 (`003-desktop-sidecar-shell`)

**Date**: 2026-12-08 | **Spec**: [spec.md](file:///c:/Users/bharg/OneDrive/Desktop/openagent/specs/003-desktop-sidecar-shell/spec.md)

## 1. Rust Supervisor & IPC Entities (`apps/desktop/src-tauri`)

### 1.1 `SidecarConnection`
- `baseUrl: string` (Rust: `base_url: String`, serialized camelCase; strictly `http://127.0.0.1:<port>`)
- `token: string` (64-char hex CSPRNG per-session bearer secret; rotated on every spawn/restart)

### 1.2 `SidecarLifecycleState` & `SidecarStatus`
- `SidecarLifecycleState`: `"starting" | "running" | "restarting" | "stopped" | "error"`
- `SidecarStatus`:
  - `state: SidecarLifecycleState`
  - `port?: number` (`u16` when bound; `null`/omitted when stopped/failed)
  - `restartCount: number` (`u32`, increments on automatic crash recovery; resets to `0` on healthy manual `restart_sidecar`)
  - `lastError?: string` (human-readable failure summary when `state === "error"` or recovering from crash)

### 1.3 `TypedError` & `TypedErrorCode`
- `TypedErrorCode`: `"NotRunning" | "StartupFailed" | "HealthCheckFailed" | "RestartFailed" | "MaxRestartsExceeded" | "LockPoisoned" | "ProcessSpawnFailed" | "InvalidHandshake" | "ShutdownFailed"`
- `TypedError`:
  - `code: TypedErrorCode`
  - `message: string`

### 1.4 `ReadyHandshake` (Sidecar stdout line)
- `type: "ready"` (literal `"ready"`)
- `host: "127.0.0.1"` (validated strictly equal to `"127.0.0.1"`)
- `port: number` (`1..=65535`)

## 2. Sidecar HTTP/SSE Entities (`apps/sidecar`)

### 2.1 `HealthResponse` (`GET /health`)
- `status: "ok"`
- `port: number`
- `uptimeMs: number`

### 2.2 `ChatStreamPayload` (`POST /v1/chat/stream`)
- `prompt?: string` (non-empty string; mutually exclusive with `messages`)
- `messages?: ReadonlyArray<ChatInputMessage>` (non-empty array; mutually exclusive with `prompt`)
  - `ChatInputMessage`: `{ role: "user" | "assistant" | "system"; content: string | Array<{ type: "text"; text: string }> }`
- `system?: string`
- `provider?: "openai" | "anthropic" | "google" | "openai-compatible" | "anthropic-compatible"`
- `model?: string`
- `baseURL?: string`
- **Forbidden fields** (rejected with HTTP `400` `FORBIDDEN_CREDENTIAL_FIELD`): `apiKey`, `authToken`, `secret`, `headers.authorization`, or `http.headers.authorization` (with case-insensitive header key matching) — WebView MUST NEVER transmit provider credentials.

### 2.3 `SidecarErrorResponse` (HTTP `400` / `401` / `403` / `404` / `500`)
- `error: { readonly code: string; readonly message: string; readonly details?: unknown }`

### 2.4 `SidecarSseError` (`event: error` frame)
- `kind: string` (normalized `AIError.details.kind` or `"provider"` / `"stream-error"`)
- `message: string`
- `isRetryable: boolean`
- `status?: number`
- `code?: string`

## 3. Frontend Presentation State (`apps/desktop`)

### 3.1 `ChatStreamState` (`useReducer` state)
- `status: "idle" | "connecting" | "streaming" | "error"`
- `messages: ReadonlyArray<ChatMessage>`
  - `ChatMessage`: `{ id: string; role: "user" | "assistant"; content: string; isStreaming?: boolean }`
- `error: { kind?: string; message: string; isRetryable?: boolean } | null`

### 3.2 Lifecycle Transitions
1. **Supervisor Startup**: `Stopped` -> `Starting` -> spawn child with `OPENAGENT_SIDECAR_TOKEN` -> read `ReadyHandshake` -> probe `GET /health` -> `Running` (stores `SidecarConnection`). On failure -> kill child -> `Error`.
2. **Crash Recovery**: `Running` + unexpected child exit -> `Restarting` (`restartCount += 1`) -> if `restartCount <= maxRestarts` sleep bounded exponential backoff -> rotate token -> spawn & verify -> `Running`; else -> `Error` (`MaxRestartsExceeded`).
3. **Manual Restart (`restart_sidecar`)**: Acquire serialized lifecycle lock -> terminate old child -> `Restarting` -> rotate token -> spawn & verify -> `Running` -> return new `SidecarConnection`.
4. **App Exit**: Acquire lifecycle lock -> terminate child -> `Stopped`.
5. **Frontend Stream**: `idle` -> `connecting` (`get_sidecar_connection` if uncached) -> `streaming` (append `text-delta`) -> `idle` on `finish` or Cancel (`AbortController.abort()`), or `error` on `event: error` / HTTP error.
