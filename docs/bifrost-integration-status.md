  # Bifrost LLM Gateway Integration Status

  Date: 2026-12-16

  ## Verdict

  The Bifrost gateway integration is working end to end in the live desktop runtime. The desktop, Bun sidecar, real Bifrost v2.6.0 gateway, scoped virtual key, upstream TokenRouter provider, model discovery, and chat streaming all succeeded in this session.

  Status: **WORKING / LIVE VERIFIED** with two documented operational caveats:

  1. Bifrost is still operator-run. The desktop supervises the sidecar and vault, not Bifrost itself.
  2. The custom-provider Base URL field currently uses a misleading `https://api.example.com/v1` placeholder. Bifrost v2.6.0 custom OpenAI providers work with the origin URL. With a trailing `/v1`, model discovery failed with `Not found`; with the origin URL it succeeded.

  No source code fix was required for the live run because the connection-scoped gateway and lifecycle fixes were already present in the working tree. The working tree is still uncommitted on top of `a185ecd`.

  ## Architecture

  ```text
  Desktop (apps/desktop/native, Rust + GPUI Kit)
    Settings -> Providers / Connections
      -> sidecar loopback HTTP (Bearer session token)
      -> platform/vault.rs (loopback secret vault + OS keychain)

  Sidecar (apps/sidecar, Bun HTTP/SSE on 127.0.0.1:0)
    connection-routes.ts
      -> gateway/connection-service.ts
        -> gateway/connection-store.ts (SQLite provider_connections)
        -> gateway/bifrost/client.ts (Basic auth management API)
        -> secret-vault.ts -> desktop vault
    model-resolver.ts
      -> packages/ai bifrost provider (x-bf-vk header)

  External Bifrost v2.6.0 gateway
    /api/providers, /api/providers/:id/keys, /api/governance/virtual-keys,
    /api/models, /v1/chat/completions

  Upstream provider (for example TokenRouter)
    OpenAI-compatible /v1/models and /v1/chat/completions
  ```

  ## Where Things Live

  | Area | Files |
  | --- | --- |
  | Management API client and boundary validation | `apps/sidecar/src/gateway/bifrost/client.ts`, `schemas.ts`, `providers.ts`, `keys.ts`, `models.ts`, `virtual-keys.ts` |
  | Connection lifecycle, scoped virtual keys, recovery | `apps/sidecar/src/gateway/connection-service.ts`, `connection-contracts.ts`, `connection-schemas.ts` |
  | Connection persistence | `apps/sidecar/src/gateway/connection-store.ts` |
  | HTTP routes | `apps/sidecar/src/connection-routes.ts`, `provider-routes.ts`, `server.ts` |
  | Canonical server-side routing | `apps/sidecar/src/model-resolver.ts` |
  | AI SDK provider | `packages/ai/src/providers/bifrost.ts` |
  | Desktop provider UI | `apps/desktop/native/src/features/providers/connections_view.rs`, `connections.rs` |
  | Desktop secret vault and host | `apps/desktop/native/src/platform/vault.rs`, `host.rs`, `supervisor.rs` |
  | Governance and related docs | `.agents/skills/openagent-bifrost-gateway/SKILL.md`, `docs/provider-connections.md`, `docs/bifrost-integration-audit.md` |

  ## How the Integration Works

  ### Connection setup

  1. The desktop sends `POST /v1/provider-connections` with `providerId`, `displayName`, `apiKey`, optional `baseURL`, and optional `customBaseProvider`.
  2. `connection-schemas.ts` validates the payload once at the boundary, rejects unknown credential-carrying fields, validates the API key, and normalizes the provider identity.
  3. `connection-service.ts` writes a `connecting` record before any remote mutation.
  4. The sidecar registers or updates the provider in Bifrost through the management API.
  5. The sidecar creates an OpenAgent-owned upstream key named `openagent-<uuid>`, discovers models, rejects an empty model list, creates a connection-scoped virtual key with explicit `allowed_models` and `key_ids`, and stores only the virtual key secret in the desktop vault.
  6. The SQLite row becomes `connected` with the discovered `modelIds`. The upstream API key and virtual key never enter SQLite or the desktop preferences.

  ### Chat and agent inference

  1. The desktop sends `connectionId` and `model` only. It never builds Bifrost routing IDs or supplies provider credentials.
  2. `model-resolver.ts` rejects any `provider` or `baseURL` override, resolves the connection credential from the vault, and builds the canonical `${providerId}/${model}` routing ID server-side.
  3. `packages/ai/src/providers/bifrost.ts` sends the connection-scoped virtual key in the `x-bf-vk` header to `BIFROST_BASE_URL`.
  4. Bifrost proxies the request to the upstream provider and returns SSE or JSON responses to the sidecar.

  ### Failure and recovery model

  - Failed connect leaves the row in `recovery-required`, so partial gateway or vault writes can be cleaned by the `Recover` / `POST .../recover` path.
  - Failed model refresh keeps the previous `modelIds` and marks the connection `stale`; inference stays blocked until refresh succeeds.
  - Rotation stages a new key pair before switching and records `pending` cleanup references.
  - Disconnect revokes only OpenAgent-owned keys and leaves the Bifrost provider available for other clients.
  - Bifrost management errors are mapped to safe sidecar messages. Raw upstream error bodies and secrets are not forwarded to the desktop.

  ## Runtime Configuration

  The sidecar reads these environment variables from its trusted launch environment:

  - `BIFROST_MANAGEMENT_URL` - Bifrost management origin, for example `http://localhost:8080` for loopback development.
  - `BIFROST_MANAGEMENT_USERNAME`
  - `BIFROST_MANAGEMENT_PASSWORD`
  - `BIFROST_BASE_URL` - inference endpoint, for example `http://localhost:8080/v1`.

  The local `.env` in this workspace contains these values and is gitignored. Do not commit its secrets. The desktop inherits the launch environment when the sidecar is started. Without management credentials the catalog and connection routes fail closed with `GATEWAY_NOT_CONFIGURED`; when the gateway is unreachable they return `GATEWAY_UNAVAILABLE`.

  ## Live Verification Evidence

  Measured in this session:

  - Running Bifrost management endpoint reported version `v2.6.0`.
  - Live management catalog test passed with 7 configured providers and 24 assertions.
  - Desktop custom provider `TokenRouter` (`providerId: tokenrouter-api`) connected with 173 discovered models.
  - The Bifrost provider key for that connection reported `enabled: true` and `status: success`.
  - Bifrost request log recorded `provider=tokenrouter-api`, `model=deepseek/deepseek-v4.1-flash-1214-free`, `object=chat_completion_stream`, `status=success`.
  - Desktop chat selected `TokenRouter / deepseek/deepseek-v4.1-flash-1214-free` and returned `Hi there! 👋 How can I help you today?` with 64 tokens.

  Automated checks run in this session:

  | Command | Result |
  | --- | --- |
  | Targeted Bifrost and connection tests (6 files) | 27 pass, 0 fail, 129 expect() |
  | `bun run --cwd apps/sidecar test` | 152 pass, 7 skip, 0 fail, 1156 expect() |
  | `bun run --cwd packages/ai test` | 68 pass, 2 skip, 0 fail, 505 expect() |
  | `bun run typecheck` | passed for `packages/ai`, `apps/sidecar`, and `scripts` |
  | `bun run lint` | passed lint, skills check, and architecture check; architecture reported 0 fatal and 2 pre-existing advisory intra-layer cycles in `packages/ai` |
  | `bifrost-management.live.test.ts` with `BIFROST_RUN_LIVE_MANAGEMENT_TESTS=1` | 1 pass, 0 fail, 24 expect() |

  Skipped tests are opt-in live or environment-specific suites. The live management workflow test (`bifrost-management-workflow.live.test.ts`) remains opt-in behind `BIFROST_RUN_LIVE_WORKFLOW_TESTS=1` and needs `BIFROST_TEST_UPSTREAM_URL` and `BIFROST_TEST_UPSTREAM_API_KEY`; those variables are not set in the current `.env`.

  ## Debugging Notes

  ### Working custom provider setup

  Use the provider origin in the custom Base URL field, for example `https://api.tokenrouter.com/`. In the live desktop test, entering `https://api.tokenrouter.com/v1` made Bifrost return `Not found` during model discovery, while the origin URL discovered all 173 models and allowed chat.

  The Base URL placeholder in `connections_view.rs` still says `https://api.example.com/v1`. Treat this as a documentation and UX bug to fix in the UI copy and in `docs/provider-connections.md`. The sidecar validation permits a path; Bifrost applies its own OpenAI-compatible path rules.

  ### Quick local checks

  ```bash
  # Offline gateway and connection tests
  bun test apps/sidecar/test/bifrost-*.test.ts apps/sidecar/test/provider-*.test.ts

  # Live management catalog check (loads local .env first)
  bun test apps/sidecar/test/bifrost-management.live.test.ts

  # Type and architecture gates
  bun run typecheck
  bun run lint
  bun run check:arch
  ```

  When debugging a failed connection, inspect the `provider_connections` row in `~/.openagent/desktop/lifecycle/lifecycle.sqlite` for status, `modelIds`, `stale`, and `pending`; inspect the Bifrost provider key status and Bifrost request logs through the management API. Never print raw API keys or virtual key secrets while debugging.

  ## Coding Style From `.agents/skills`

  Before changing Bifrost integration code, load the relevant repo skills from `.agents/skills`:

  | Change area | Required skills |
  | --- | --- |
  | Bifrost management, catalog, discovery, keys, rotation, revocation | `openagent-bifrost-gateway` |
  | TypeScript architecture, contracts, errors, cancellation | `openagent-ts-architecture` |
  | Sidecar HTTP/SSE routes, outbound fetch, tests | `openagent-bun-runtime` |
  | Auth, vault boundaries, SSRF, redaction | `openagent-backend-security` |
  | SQLite connection metadata and recovery | `openagent-sqlite-durability` |
  | Regression tests and acceptance gates | `openagent-backend-verification` |

  The current Bifrost code follows the shared repo style defined in `AGENTS.md` and those skills:

  - Validate untrusted payloads once at the boundary with explicit runtime schemas in `connection-schemas.ts` and `bifrost/schemas.ts`; downstream code trusts the parsed typed records.
  - Keep route handlers flat in `connection-routes.ts`: parse and validate, call the service, map typed failures through `sendJson` / `sendError`, and never return raw upstream error bodies.
  - Use `async` / `await` with explicit `try` / `catch`, catch errors as `unknown`, narrow them before use, and avoid empty catch blocks and `.then()` chains.
  - Use early-return guards, clear `if` / `else` for two branches, and `switch` for three or more discrete modes. No nested ternaries.
  - Use descriptive names such as `connection`, `provider`, `error`, `record`, and `response`. No cryptic single-letter identifiers and no `any` or speculative wrapper layers.
  - Keep mutable state transitions explicit: `connecting`, `connected`, `recovery-required`, `disconnecting`, and `disconnected`, with `stale` and `pending` as recovery metadata.
  - Keep credential boundaries strict: wrap secrets in `Secret`, never store API keys or virtual keys in SQLite, preferences, logs, or error messages, and let only the sidecar talk to Bifrost management.
  - Inject collaborators such as fetch, vault, store, and clock in tests; use deterministic offline fixtures by default and keep live gateway tests opt-in behind environment flags.
  - Add a regression test at the owning boundary for every lifecycle or validation fix, and run typecheck, lint, architecture checks, and targeted tests before claiming completion.

  ## Remaining Recommendations

  1. Change the custom-provider Base URL placeholder and docs to show the provider origin without `/v1`, and optionally normalize or explain Bifrost custom-provider URL semantics.
  2. Decide whether Bifrost lifecycle stays operator-run with documented readiness failures or becomes supervised and health-probed by the desktop host.
  3. Add the missing live workflow test environment variables when automated live provider registration, discovery, virtual-key sync, and cleanup are required in CI or release rehearsals.
  4. Commit the existing container/provider work in the working tree once the full release gates are reviewed.
