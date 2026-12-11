# Contract: Sidecar Client Transport

**Feature**: `010-architecture-boundaries` | **Version**: 1 | **Canonical data**: `docs/architecture/contracts.json`

This is the single client-facing contract of `apps/sidecar`. Any present or future client (desktop WebView, future CLI, harness test driver) consumes these routes and events. The contract is produced by the sidecar and must not require importing `apps/sidecar/src/**`.

---

## 1. Transport Envelope

| Property | Value |
|---|---|
| Base URL | `http://127.0.0.1:<port>` (loopback only; port is dynamic and reported by the Tauri shell) |
| Authentication | `Authorization: Bearer <per-session token>` on every request, including `/health` |
| Origin | `Origin` is checked against a static allowlist (`tauri://localhost`, `http://tauri.localhost`, `http://localhost:1420`); an unknown origin returns `403 FORBIDDEN_ORIGIN` |
| Preflight | `OPTIONS` from an allowed origin returns `204` with CORS headers and requires no auth. The origin allowlist is still applied before the preflight response, so a disallowed origin gets `403`. |
| JSON error shape | `{ "error": { "code": string, "message": string, "details"?: unknown } }` |
| SSE error shape | `event: <event>\ndata: <json>` followed by a terminal event; stream errors carry `{ kind, message, isRetryable, status?, code? }` |
| Run identity | `POST /v1/agent/run` returns header `X-OpenAgent-Run-Id` and a `run-start` event with the same `runId` |
| Unknown route | `404 NOT_FOUND` |

`/health` returns `{ "status": "ok", "port": number, "uptimeMs": number }`.

---

## 2. Route Inventory

| Method | Path template | Response | Purpose |
|---|---|---|---|
| `GET` | `/health` | JSON | Liveness and bound port |
| `POST` | `/v1/chat/stream` | SSE | Single-shot chat streaming (legacy-compatible; retained) |
| `POST` | `/v1/agent/run` | SSE | Authoritative agent loop (turns, tools, limits) |
| `POST` | `/v1/agent/runs/:runId/cancel` | JSON | Cancel an active run; returns `{ runId, cancelled, status, alreadyTerminal? }` |
| `GET` | `/v1/providers` | JSON | Provider roster with connection status |
| `POST` | `/v1/providers/:providerId/connect` | JSON | Connect with API key |
| `POST` | `/v1/providers/:providerId/disconnect` | JSON | Disconnect and clear credentials |
| `POST` | `/v1/providers/:providerId/oauth/start` | JSON | Start OAuth PKCE flow |
| `GET` | `/v1/providers/:providerId/oauth/status?flowId=` | JSON | Poll OAuth flow |
| `POST` | `/v1/providers/:providerId/oauth/cancel` | JSON | Cancel OAuth flow |
| `POST` | `/v1/providers/:providerId/device/start` | JSON | Start device-code flow |
| `GET` | `/v1/providers/:providerId/device/status?flowId=` | JSON | Poll device-code flow |
| `POST` | `/v1/providers/:providerId/device/cancel` | JSON | Cancel device-code flow |
| `GET` | `/v1/providers/:providerId/models` | JSON | Cached/static model catalog |
| `POST` | `/v1/providers/:providerId/models/refresh` | JSON | Force remote discovery |
| `GET` | `/v1/plugins` | JSON | List declarative provider plugins |
| `POST` | `/v1/plugins` | JSON | Create/replace a plugin |
| `DELETE` | `/v1/plugins/:pluginId` | JSON | Delete a plugin |

`providerId` and `pluginId` are matched against `^[a-z0-9][a-z0-9._-]{0,63}$` on the path segment and then URI-decoded. `runId` is matched against `CANCEL_RUN_PATTERN` and URI-decoded.

---

## 3. Agent SSE Events (`POST /v1/agent/run`)

| Event | Payload keys | Terminal |
|---|---|---|
| `run-start` | `type, runId, status ("running_model"), maxTurns, maxDurationMs, startedAt, tools[]` | no |
| `turn-start` | `type, runId, turn` | no |
| `text-start` / `text-delta` / `text-end` | SDK stream event plus `runId, turn` | no |
| `reasoning-start` / `reasoning-delta` / `reasoning-end` | SDK stream event plus `runId, turn` | no |
| `tool-call` | `type, runId, turn, id, name, input, providerExecuted?` | no |
| `tool-result` | `type, runId, turn, id, name, output, isError` | no |
| `turn-finish` | `type, runId, turn, finish { reason, detail? }, usage?` | no |
| `run-finish` | `type, runId, status, turns, durationMs, finish?, usage?, message?, error?` | yes |

Terminal statuses: `completed`, `max_turns`, `timeout`, `cancelled`, `error`.

The cancel route never emits events; it changes the run's abort cause and the active stream emits `run-finish` with the resulting terminal status. A run that is already terminal returns `alreadyTerminal: true` and the prior status.

---

## 4. Chat SSE Events (`POST /v1/chat/stream`)

The chat path forwards SDK `StreamEvent` frames (`text-*`, `reasoning-*`, `media`, `tool-call`, `finish`) and a normalized `error` event. It does not run the agent loop, does not execute tools, and does not emit `run-*` events.

**Precedence decision (`D-03`)**: `/v1/agent/run` is authoritative for agent/harness work. `/v1/chat/stream` is retained for compatibility and existing chat behavior; it must not gain tool execution or orchestration. A future change that makes the chat path execute tools is a contract violation.

---

## 5. Error Codes

| Code | Typical status | Meaning |
|---|---|---|
| `INVALID_REQUEST` | 400 | Payload/shape/path parameter invalid |
| `INVALID_JSON` | 400 | Body is not valid JSON |
| `UNAUTHORIZED` | 401 | Missing/invalid bearer token |
| `FORBIDDEN_ORIGIN` | 403 | Origin not allowlisted |
| `NOT_FOUND` | 404 | Unknown route |
| `RUN_NOT_FOUND` | 404 | Unknown run ID |
| `PROVIDER_NOT_FOUND` | 404 | Unknown provider |
| `PLUGIN_NOT_FOUND` | 404 | Unknown plugin |
| `AUTH_FLOW_NOT_FOUND` | 404 | Unknown OAuth/device flow |
| `MODEL_NOT_CONFIGURED` | 400 | No model resolved |
| `PROVIDER_NOT_CONNECTED` | 400 | Provider not connected |
| `PROVIDER_AUTH_EXPIRED` | 401 | Stored credential expired |
| `UNSUPPORTED_AUTH_MODE` | 400 | Requested auth mode not supported |
| `CONNECTION_VALIDATION_FAILED` | 400 / 401 | Credential validation failed |
| `OAUTH_NOT_CONFIGURED` | 400 | Provider lacks OAuth configuration |
| `DEVICE_AUTH_FAILED` | 400 | Device flow failed |
| `TOKEN_REFRESH_FAILED` | 502 | Refresh failed |
| `DISCOVERY_UNAVAILABLE` | 400 | Model discovery unavailable |
| `INTERNAL_ERROR` | 500 | Unexpected sidecar failure |

New error codes are additive. Removing or renaming a code is a breaking contract change.

---

## 6. Desktop Mirror Obligation

`apps/desktop/src/types/sidecar.ts` mirrors these shapes. The mirror is not a second authority:

- `apps/desktop/test/contract-drift.test.ts` extracts agent event `type` literals and terminal statuses from both `apps/sidecar/src/agent-types.ts` and `apps/desktop/src/types/sidecar.ts` and fails on any set difference.
- The desktop `StreamEvent` mirror may keep a generic `{ type: string }` member for forward compatibility; the drift test compares only the documented agent event names and terminal statuses.
- `apps/sidecar/test/contract.test.ts` exercises every documented route (method + path) with deterministic fakes and asserts it is not `404 NOT_FOUND`, and asserts undocumented literal paths are `404`.

---

## 7. Versioning

- The contract version is integer `1`, recorded in `contracts.json`.
- Additive changes (new route, new event, new optional field, new error code) keep version `1` and require a contract test update.
- Removing a route/event/field/code, changing a status code, or changing auth/origin behavior requires version `2` and a migration note.
- This feature changes no route, payload, event, status, or auth behavior.
