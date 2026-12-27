# OpenAgent managed gateway backend (development-only)

> **Security notice:** This proxy is **development-only**. Do not expose it to
> untrusted networks or treat it as production authentication until real user
> authentication (OIDC/device flow), TLS, token expiry, revocation, per-tenant
> isolation, rate limiting, and quotas are implemented.

For local development with a self-hosted Bifrost container (for example on
`http://127.0.0.1:8080/v1`), OpenAgent Desktop now supports connecting directly
via the **Self-hosted Bifrost** preset in **Settings → Providers & Models**
(virtual key stored in the OS keychain, with strict loopback-only
`BIFROST_VIRTUAL_KEY` environment fallback).

This backend proxy is **opt-in**: the desktop app only connects to it when
`OPENAGENT_MANAGED_GATEWAY_URL` is explicitly set.

## Local development

1. Copy `backend/.env.example` to `backend/.env` and set `BIFROST_VIRTUAL_KEY`
   plus whichever provider keys Bifrost should use (`OPENAI_API_KEY`,
   `ANTHROPIC_API_KEY`, `GEMINI_API_KEY`, `OPENROUTER_API_KEY`).
2. Start Bifrost and the authenticated proxy:

   ```sh
   docker compose --env-file backend/.env up --build
   ```

3. Start the desktop app with `OPENAGENT_MANAGED_GATEWAY_URL=http://127.0.0.1:8787`
   set in the environment to opt in to this dev-only managed backend proxy.

The app fetches `GET /v1/models` on startup, refreshes periodically, retries
when the backend is temporarily unavailable, and re-enrolls when a device token
expires.

## Endpoints

| Endpoint | Auth | Purpose |
| --- | --- | --- |
| `GET /healthz` | none | Liveness probe for the proxy container. |
| `POST /v1/auth/device` | none | Issues a per-device bearer token (stored hashed in `DATA_DIR/tokens.json`). |
| `GET /v1/health` | bearer | Reports Bifrost availability without exposing its URL or key. |
| `GET /v1/models` | bearer | Proxies Bifrost model discovery for the desktop catalog. |
| `POST /v1/chat/completions` | bearer | Streams through Bifrost, adding the server-side virtual key. |
| `POST /v1/responses` | bearer | Same proxy for Responses-format requests. |
| `GET /v1/usage` | bearer | Server-side request and token usage ledger summary. |

Every proxied provider request appends a usage record to `DATA_DIR/usage.jsonl`
with model, token counts, status, and duration. Errors return structured JSON
(`upstream_unavailable`, `gateway_unavailable`, `unauthorized`) without echoing
the upstream virtual key.

## Tests

```sh
cd backend
node --test test/*.test.mjs
```
