# Chat Streaming, Cancellation & Error Recovery

Verifies `POST /v1/chat/stream` HTTP/SSE execution, credential-field and `baseURL` override rejection, strict upstream `Content-Type: application/json` framing, mid-stream cancellation propagation, and structured error reporting without crashing the sidecar or desktop UI.

## Sub-features

- `chat-security-validation` rejects WebView credential fields (`FORBIDDEN_CREDENTIAL_FIELD`) and per-request `baseURL` overrides on connected providers (`400 INVALID_REQUEST`) before touching stored secrets.
- `chat-sse-streaming` emits ordered `text-start`, `text-delta`, `text-end`, and terminal `finish` frames (including normalized token `usage`) across multibyte UTF-8 payloads.
- `chat-cancellation` propagates client `AbortSignal` / SSE stream `cancel` promptly to upstream requests without leaving hung streams or polluting transcripts with false error banners.
- `chat-error-mapping` surfaces upstream HTTP errors inside SSE `event: error` frames (`normalizeSseError`) and flags abrupt/truncated streams missing `finish` as `STREAM_INTERRUPTED` in `apps/desktop/src/features/chat/session.ts`.

## How to get to it (user POV)

- Desktop users send prompts via `ChatPanel`, watch incremental tokens stream into `ChatView`, press `Stop` or `Esc` to cancel, or trigger `New Chat` / `Restart Sidecar`.
- Programmatic callers `POST /v1/chat/stream` with `Authorization: Bearer <TOKEN>`, `Content-Type: application/json`, and `AbortSignal`.

## Driving it with verify-sidecar & Chat Test Suites

Preconditions:

- Connected mock provider (in `verify-sidecar.ts` or mocked `fetch` in workspace tests).

- **Drive live SSE stream, baseURL rejection, abort, and error frames.** Run `bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --out="$env:TEMP\openagent-verify-proof"`. Confirm `sidecar-smoke-proof.json` shows:
  - `baseUrlOverrideRejectedStatus: 400` with zero extra upstream calls;
  - `chatStreamDeltas > 0` with strict upstream `Content-Type: application/json` enforcement;
  - `cancellationTriggered: true` after aborting `[SLOW]` stream;
  - `structuredErrorFrameCount >= 1` on `[FAIL_UPSTREAM]` followed by `postTestHealth.status === "ok"`.
- **Verify sidecar route validation tests.** Run `bun run --cwd apps/sidecar test`. Confirm `test/sidecar.test.ts` passes credential rejection (`400`), per-request `baseURL` rejection (`400`), HTTP 415 upstream check, mid-stream error forwarding, and `AbortSignal` propagation.
- **Verify Desktop session & streaming resilience.** Run `bun run --cwd apps/desktop test`. Confirm `test/chat-session.test.tsx` and `test/chat-streaming.test.tsx` cover `STREAM_INTERRUPTED`, disabled model picker while streaming, immutable `AssistantMessageMetadata` captions, stale-`401` reconnect retry, and `Stop`/`Esc`/`New Chat` abort.

## Gotchas

- `POST /v1/chat/stream` intentionally returns HTTP `200` once SSE headers open; downstream model/network failures arrive inside `event: error` frames rather than retroactive HTTP status codes.
- Intentional aborts (`Stop`, `Esc`, `New Chat`) must end cleanly (`finish` omitted on user abort) without emitting `STREAM_INTERRUPTED`.
- When future agent runs (`POST /v1/agent/run`) land, extend cancellation verification to confirm child shell process groups terminate alongside upstream LLM streams.
