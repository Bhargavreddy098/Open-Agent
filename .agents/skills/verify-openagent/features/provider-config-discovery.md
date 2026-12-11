# Provider Config, Auth & Model Discovery

Verifies built-in and declarative plugin providers, API key persistence via the vault abstraction (with plaintext excluded from disk), remote/cached/fallback model discovery, OAuth PKCE & Device Code lifecycle cancellation, and provider disconnection.

## Sub-features

- `plugin-crud` registers declarative `openai-compatible` / `anthropic-compatible` providers (`POST /v1/plugins`) and unloads them (`DELETE /v1/plugins/:id`) while rejecting built-in ID collisions and invalid URLs.
- `provider-connect-vault` connects API key credentials without writing secrets into `providers.json`.
- `model-discovery` returns `Live` (`source: "remote"`), `Cached`, or `Static fallback` catalogs and honors `refresh=true`.
- `oauth-device-cancel` enforces `POST /v1/providers/:providerId/oauth/cancel` cleanup, closes loopback callback listeners (`410 Gone` on late callbacks), preserves prior vault secrets on re-auth cancel, and restores `priorStatus`.

## How to get to it (user POV)

- Desktop users manage providers, plugins, and credentials in `Settings -> Models` and `Settings -> Plugins`.
- Automated harnesses invoke `/v1/providers`, `/v1/plugins`, `/v1/providers/:id/connect`, `/oauth/*`, `/device/*`, and `/models`.

## Driving it with verify-sidecar & Sidecar Provider Suite

Preconditions:

- Authenticated loopback sidecar running against disposable `OPENAGENT_DATA_DIR` and mock upstream HTTP server (`Bun.serve` on `127.0.0.1:0`).

- **Drive live plugin -> connect -> discovery -> disconnect -> unload.** Run `bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --out="$env:TEMP\openagent-verify-proof"`. Proof records `pluginRegisteredStatus: 201`, `providerConnectedStatus: 200`, `discoveredModels: ["mock-gpt-1", "mock-gpt-2"]`, `disconnectStatus: 200`, and `unloadStatus: 200`, and asserts `providers.json` contains zero occurrences of `sk-fixture-not-a-real-secret`.
- **Verify OAuth PKCE loopback, Device Code, and `/oauth/cancel`.** Run `bun run --cwd apps/sidecar test`. Observe `test/providers.test.ts` verifies PKCE callback authorization, Device Code polling & cancel, single-flight caching (`300s` TTL / `60s` refresh), and `POST /v1/providers/:providerId/oauth/cancel` returning `410 Gone` for late callbacks while preserving existing secrets and restoring `priorStatus`.
- **Verify Desktop provider & auth UX.** Run `bun run --cwd apps/desktop test`. Observe `test/provider-ui.test.tsx` proves App-level per-provider auth tracking, `ProviderLoadStatus` retry `Banner`s, single-flight catalog deduplication, pure alias updates, and manual selection persistence.

## Gotchas

- Connecting without `skipValidation: true` issues a live validation request to the configured `baseURL`; offline fixtures use either a local mock HTTP server (`verify-compat` plugin) or `skipValidation: true`.
- Standalone `main.ts` runs without Tauri's `VaultServer` use `InMemorySecretVault`; restarting `main.ts` clears in-memory secrets while keeping `providers.json` metadata intact.
