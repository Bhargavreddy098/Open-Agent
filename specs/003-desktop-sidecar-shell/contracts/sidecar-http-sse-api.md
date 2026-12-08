# Contract: Bun Local Sidecar HTTP & SSE API (`apps/sidecar`)

## 1. Process Startup & Handshake

- Binds strictly to `127.0.0.1` on port `0` (OS-assigned dynamic port; configurable in tests).
- Reads session secret strictly from `process.env.OPENAGENT_SIDECAR_TOKEN` (never CLI flags).
- Emits one JSON line to `stdout` upon listening:
  ```json
  {"type":"ready","host":"127.0.0.1","port":54321}
  ```
- Never prints `OPENAGENT_SIDECAR_TOKEN` to stdout, stderr, or HTTP responses.

## 2. Origin / CORS & Authentication Middleware

1. **Origin validation**:
   - Allowed when `Origin` header is absent (Rust `/health` probe, CLI/test calls) OR matches:
     - `tauri://localhost`
     - `http://tauri.localhost`
     - `https://tauri.localhost`
     - `http://localhost` or `http://localhost:<port>`
     - `http://127.0.0.1` or `http://127.0.0.1:<port>`
   - Disallowed `Origin`: immediately responds `403 Forbidden`:
     ```json
     {"error":{"code":"FORBIDDEN_ORIGIN","message":"Origin is not allowed"}}
     ```
2. **CORS preflight (`OPTIONS`)**:
   - For allowed `Origin`, returns `204 No Content` with `Access-Control-Allow-Origin: <origin>`, `Access-Control-Allow-Methods: GET, POST, OPTIONS`, `Access-Control-Allow-Headers: Authorization, Content-Type`, `Vary: Origin`.
3. **Bearer Authentication (all non-`OPTIONS` routes)**:
   - Parses `Authorization: Bearer <token>` and compares against session secret using `timingSafeEqual`.
   - Missing/malformed/mismatched token returns `401 Unauthorized` before parsing request body or invoking `@openagent/ai`:
     ```json
     {"error":{"code":"UNAUTHORIZED","message":"Missing or invalid session token"}}
     ```

## 3. Endpoints

### `GET /health`
- Requires valid Bearer token.
- Returns `200 OK`:
  ```json
  {"status":"ok","port":54321,"uptimeMs":120}
  ```

### `POST /v1/chat/stream`
- Requires valid Bearer token and `application/json` body.
- Request body schema:
  ```json
  {
    "prompt": "Hello",
    "system": "Optional system prompt",
    "provider": "openai",
    "model": "gpt-4o-mini",
    "baseURL": "https://..."
  }
  ```
  Or `"messages": ChatInputMessage[]` instead of `"prompt"`, where each `ChatInputMessage` is `{ "role": "user" | "assistant" | "system", "content": string | Array<{ "type": "text", "text": string }> }`:
  ```json
  {
    "messages": [
      { "role": "user", "content": [{ "type": "text", "text": "Hello" }] }
    ]
  }
  ```
  (The frontend UI maps streamed turns into `ChatMessage`: `{ id: string, role: "user" | "assistant", content: string, isStreaming?: boolean }`.)
- Validation errors (`400 Bad Request`):
  - Invalid JSON (`INVALID_JSON`)
  - Forbidden credential fields (`apiKey`, `authToken`, `secret`, `headers.authorization`, `http.headers.authorization`, with case-insensitive header key check) -> `FORBIDDEN_CREDENTIAL_FIELD`
  - Both or neither of `prompt` / `messages` -> `INVALID_REQUEST`
  - Unknown `provider` -> `INVALID_REQUEST`
  - No `provider`/`model` and no sidecar-configured default client/model -> `MODEL_NOT_CONFIGURED`
- Success (`200 OK`, `Content-Type: text/event-stream; charset=utf-8`, `Cache-Control: no-cache`):
  - Emits each `StreamEvent` from `@openagent/ai` `ai.stream(...)`:
    ```text
    event: text-delta
    data: {"type":"text-delta","id":"text-0","text":"Hello"}

    event: finish
    data: {"type":"finish","finish":{"reason":"stop"},"usage":{"inputTokens":5,"outputTokens":2,"totalTokens":7}}
    ```
  - On mid-stream `AIError` or unexpected runtime error:
    ```text
    event: error
    data: {"kind":"provider","message":"...","isRetryable":true,"status":503,"code":"overloaded"}
    ```
  - Client disconnect cancels `ReadableStream`, triggering `AbortController.abort()` passed to `ai.stream(..., { signal })`.
