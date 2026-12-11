# Contract: Sidecar HTTP/SSE & Outbound AI Media-Type Security

**Feature**: `005-chat-auth-hardening` | **Date**: 2026-12-08

## 1. Media-Type & UTF-8 JSON Normalization

### Desktop → Sidecar (`apps/desktop/src/transport/sidecar-client.ts`)
- Every request with a JSON `body` (`POST /v1/chat/stream`, `POST /v1/providers/:providerId/connect`, `oauth/start`, `oauth/cancel`, `device/start`, `device/cancel`, `POST /v1/plugins`, `POST /v1/providers/:providerId/models/refresh`) MUST normalize request headers so exactly one `"Content-Type": "application/json"` header is sent (removing any case-insensitive `content-type` duplicates) alongside UTF-8 `JSON.stringify(payload)`.

### Sidecar → Upstream (`packages/ai`)
- `compileRequestBase()` and all outbound JSON `POST` API adapters (`ChatCompletions`, `Responses`, `Messages`, `Gemini`) MUST normalize compiled `headers` so any case-insensitive `content-type` entry is replaced by a single `"Content-Type": "application/json"` header, and `body` is serialized as valid UTF-8 JSON.

---

## 2. Credential Origin Security (`POST /v1/chat/stream`)

- When `provider` resolves to a stored provider connection (`runtimeAuth !== null` in `ProviderManager`), **any** non-undefined `baseURL` in the `POST /v1/chat/stream` request body MUST be rejected before credential lookup or upstream network I/O:
  - **HTTP Status**: `400`
  - **Body**: `{ "error": { "code": "INVALID_REQUEST", "message": "Per-request baseURL overrides are not permitted for stored provider connections" } }`
- Stored credential resolution (`runtimeAuth`) MUST use `runtimeAuth.record.baseURL` exclusively and NEVER apply `input.baseURL ?? runtimeAuth.record.baseURL`.

---

## 3. OAuth Cancellation Endpoint (`POST /v1/providers/:providerId/oauth/cancel`)

- **Authentication & Origin**: Protected by the sidecar's existing Bearer token check (`401 UNAUTHORIZED`) and loopback/Tauri `Origin` check (`403 FORBIDDEN`).
- **Path Parameters**: `providerId` matching `^[a-z0-9][a-z0-9._-]{0,63}$`. Unknown provider returns `404 PROVIDER_NOT_FOUND`.
- **Request Body** (optional JSON):
  ```json
  { "flowId": "optional-flow-id" }
  ```
- **Response** (`200 OK`):
  ```json
  {
    "cancelled": true,
    "provider": {
      "providerId": "openai",
      "status": "disconnected",
      "...": "..."
    }
  }
  ```
- **Behavioral Guarantees**:
  1. When `flowId` is provided, cancels the matching pending OAuth flow for `providerId`; when `flowId` is omitted, cancels any pending OAuth flow for `providerId`.
  2. Immediately sets session status to `"cancelled"`, clears timeout handles, and closes the loopback HTTP callback listener.
  3. Any late browser callback hitting `/callback` (or resolving after token exchange already started) sees `session.status !== "pending"`, receives a rejection response, and NEVER writes tokens to the OS vault or mutates provider state.
  4. Existing stored credentials in the OS vault are untouched (`vault.deleteSecret` is NOT called).
  5. Provider status is restored to `priorStatus` captured when the OAuth flow began (`"disconnected"`, `"connected"`, `"expired"`, or `"error"`).
  6. Calling cancel when no active pending flow exists (e.g., already completed, expired, or cancelled) is safe and idempotent (`200 { cancelled: false, provider }`) without mutating credentials or current provider state.
