# Bifrost LLM Gateway Integration Status

Date: 2026-12-16

## Verdict

The Bifrost gateway integration is live verified end to end on the managed desktop path. The desktop, Bun sidecar, real Bifrost v2.6.0 gateway, scoped virtual key, upstream TokenRouter provider, model discovery, and chat streaming all succeeded in live runs.

Status: **COMPLETE / LIVE VERIFIED through Slice 6 for the managed production path.** Slice 5 completed the opt-in live acceptance workflow against an isolated digest-pinned Bifrost v2.6.0 container (connect, discovery, streaming, cancellation, sidecar restart, credential rotation, crash recovery, cleanup recovery, reconnect, disconnect, delete, and Freehand inference bridge), made managed container startup deterministic with local pricing fixtures, fixed stale `TIME_WAIT` port probes during manual container restart, and passed the final packaging and governance gates. Slice 6 hardened the loopback HTTP CONNECT egress guard with a random per-launch HTTP Basic credential: missing or wrong credentials receive 407 before DNS resolution or dialing, Bifrost receives the credential through `proxy_config.username` / `proxy_config.password` (never embedded in the proxy URL), the credential is not persisted in connection SQLite or exposed in sidecar/management responses, and sidecar/guard restart rotates and re-applies it. The legacy `BIFROST_MANAGEMENT_*` external environment flow remains an operator-opt-in development compatibility path; it was not re-run with live third-party credentials in this session because `BIFROST_TEST_*` is not configured.

Current operational caveats:

1. Managed Bifrost container startup is implemented and live verified against pinned `maximhq/bifrost@sha256:5968d007ba4f74ee01bc4ceb071decb9927a0b7bb43dbb9072208f75e2d522e3` (`v2.6.0`). Managed startup now pins Bifrost pricing and model-parameter URLs to local empty JSON files in the gateway data directory so startup does not depend on a remote pricing fetch.
2. The custom-provider Base URL placeholder now shows the provider origin (`https://api.tokenrouter.com`) and the form explains that `/v1` must not be appended unless the provider documents it. Bifrost v2.6.0 constructs paths by trimming trailing `/` and appending `/v1/...`; both native and sidecar validate the URL with canonical parsers.

Slice 2 implemented and verified managed artifact provisioning, Docker ownership safety, keychain bootstrap credentials, dedicated restricted data directories, persistent gateway identity, connection binding to `OPENAGENT_GATEWAY_ID`, improved bounded HTTP probing, explicit cleanup-pending shutdown reporting, and release-package artifact staging. Real Docker verification passed for clean startup, health/version/management auth, crash recovery, manual restart, persistence, missing-key fail-closed behavior, occupied port handling, ownership rejection, and unrelated-container preservation.

Slice 3 implemented and verified the readiness/UI projection. Settings -> General -> Runtime now renders Host, Vault bridge, Sidecar, Gateway management, Gateway inference, and Provider connections as distinct states instead of treating sidecar `/health` as gateway readiness. Managed gateway readiness separately probes management (`/health`, `/api/version`, authenticated `/api/providers`) and inference (`/v1/models` virtual-key challenge), records `inferenceReady` alongside `gatewayId`, port, version, restart count, and last error, and renders secret-free gateway details plus restart diagnostics. Sidecar `/health` remains sidecar-only.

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

Managed Bifrost v2.6.0 container (default production mode)
  Rust GatewaySupervisor -> verified Docker container identity
  restricted data dir ~/.openagent/desktop/gateway/data (or OPENAGENT_DATA_DIR)
  persistent gateway identity + OS keychain bootstrap credentials
  loopback-only 127.0.0.1:<port> -> 8080/tcp
  host.docker.internal:host-gateway added for the sidecar egress guard
  /api/providers, /api/providers/:id/keys, /api/governance/virtual-keys,
  /api/models, /v1/chat/completions
  user-endpoint provider proxy_config -> sidecar HTTP CONNECT egress guard
    (per-launch Basic auth, connection-time DNS/address policy, public destinations only)

External Bifrost v2.6.0 gateway (development compatibility only)
  operator-managed via BIFROST_MANAGEMENT_* / BIFROST_BASE_URL

Upstream provider (for example TokenRouter)
  OpenAI-compatible /v1/models and /v1/chat/completions
```

## Where Things Live

| Area | Files |
| --- | --- |
| Management API client and boundary validation | `apps/sidecar/src/gateway/bifrost/client.ts`, `schemas.ts`, `providers.ts`, `keys.ts`, `models.ts`, `virtual-keys.ts` |
| Connection-time egress guard | `apps/sidecar/src/gateway/egress-guard.ts`, `apps/sidecar/test/gateway/egress-guard.test.ts`, `apps/sidecar/test/gateway/ssrf-runtime.test.ts` |
| Connection lifecycle, scoped virtual keys, recovery | `apps/sidecar/src/gateway/connections/service.ts`, `connection-contracts.ts`, `connection-schemas.ts` |
| Connection persistence | `apps/sidecar/src/gateway/connections/store.ts` |
| HTTP routes | `apps/sidecar/src/gateway/routes.ts`, `provider-routes.ts`, `server.ts` |
| Canonical server-side routing | `apps/sidecar/src/agent/model.ts` |
| AI SDK provider | `packages/ai/src/providers/bifrost.ts` |
| Desktop provider UI | `apps/desktop/native/src/features/providers/connections_view.rs`, `connections.rs` |
| Desktop runtime readiness UI | `apps/desktop/native/src/features/workspace/mod.rs`, `apps/desktop/native/tests/ui.rs` |
| Desktop secret vault and host | `apps/desktop/native/src/platform/secrets/vault.rs`, `host.rs`, `supervisor.rs` |
| Managed gateway supervision | `apps/desktop/native/src/platform/gateway.rs`, `gateway/artifact.rs`, `gateway/container.rs`, `gateway/http.rs`, `gateway/state.rs`, `apps/desktop/native/gateway-artifact.json`, `apps/desktop/native/tests/gateway_container.rs` |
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

In managed production mode, `HostRuntime` resolves the pinned gateway artifact, starts the app-owned Bifrost container, and passes trusted loopback configuration to the sidecar with Bun `.env` auto-loading disabled (`--no-env-file`). The sidecar receives:

- `BIFROST_MANAGEMENT_URL` - managed loopback origin `http://127.0.0.1:<port>`.
- `BIFROST_MANAGEMENT_USERNAME` / `BIFROST_MANAGEMENT_PASSWORD` - generated gateway bootstrap credentials from the OS keychain.
- `BIFROST_BASE_URL` - managed inference endpoint `http://127.0.0.1:<port>/v1`.
- `OPENAGENT_GATEWAY_ID` - persistent identity binding connection-scoped credentials to this managed gateway.

Managed bootstrap credentials and the Bifrost encryption key live in the OS keychain under `dev.openagent.desktop` account `gateway:<gatewayId>`. The dedicated managed data directory is `~/.openagent/desktop/gateway/data` (override base with `OPENAGENT_DATA_DIR`). Bifrost `config.json` is written with restricted permissions only for bootstrap and removed after readiness. Missing keychain credentials with existing encrypted data fail closed with `GatewayEncryptionKeyMissing`; they are never silently regenerated.

The external development flow requires explicit opt-in with `OPENAGENT_GATEWAY_MODE=external` and still accepts operator-provided `BIFROST_MANAGEMENT_URL`, `BIFROST_MANAGEMENT_USERNAME`, `BIFROST_MANAGEMENT_PASSWORD`, and `BIFROST_BASE_URL`, for example `http://localhost:8080` and `http://localhost:8080/v1`. Managed mode is the default even when inherited `BIFROST_*` development variables are present. The local `.env` in this workspace contains those values and is gitignored. Without management credentials the catalog and connection routes fail closed with `GATEWAY_NOT_CONFIGURED`; when the gateway is unreachable they return `GATEWAY_UNAVAILABLE`.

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
| `bun run --cwd apps/sidecar test` | 154 pass, 7 skip, 0 fail, 1170 expect() |
| `bun run --cwd packages/ai test` | 68 pass, 2 skip, 0 fail, 505 expect() |
| `bun run typecheck` | passed for `packages/ai`, `apps/sidecar`, and `scripts` |
| `bun run lint` | passed lint, skills check, and architecture check; architecture reported 0 fatal and 2 pre-existing advisory intra-layer cycles in `packages/ai` |
| `bifrost-management.live.test.ts` with `BIFROST_RUN_LIVE_MANAGEMENT_TESTS=1` | 1 pass, 0 fail, 24 expect() |

Skipped tests are opt-in live or environment-specific suites. The live management workflow test (`bifrost-management-workflow.live.test.ts`) remains opt-in behind `BIFROST_RUN_LIVE_WORKFLOW_TESTS=1` and needs `BIFROST_TEST_UPSTREAM_URL` and `BIFROST_TEST_UPSTREAM_API_KEY`; those variables are not set in the current `.env`.

## Debugging Notes

### Working custom provider setup

Use the provider origin in the custom Base URL field, for example `https://api.tokenrouter.com`. In the live desktop test, entering `https://api.tokenrouter.com/v1` made Bifrost return `Not found` during model discovery, while the origin URL discovered all 173 models and allowed chat. Bifrost v2.6.0 trims trailing `/` from `base_url` and appends its protocol path (`/v1/models`, `/v1/chat/completions` for OpenAI-compatible, `/v1/messages` for Anthropic-compatible), so a `/v1` suffix becomes `/v1/v1/...`.

### Quick local checks

```bash
# Offline gateway and connection tests
bun test apps/sidecar/test/bifrost-*.test.ts apps/sidecar/test/provider-*.test.ts

# Live management catalog check (loads local .env first)
bun test apps/sidecar/test/gateway/bifrost-management.live.test.ts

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

## Slice 4 Verification Evidence (URL security, egress enforcement, gateway identity)

- Custom provider URL guidance uses the provider origin and preserves legitimate path prefixes; native and sidecar validators use canonical URL parsing and reject credentials, queries, fragments, malformed hosts, local/private-use hostnames and prohibited IP literals. Sidecar provider updates reject absolute `request_path_overrides`.
- Every user-endpoint Bifrost provider (custom or Base URL override) receives `proxy_config` pointing at the sidecar-owned HTTP CONNECT egress guard. The guard resolves every hostname at connection time, validates every answer, blocks loopback/private/link-local/unspecified/reserved/CGNAT/documentation/multicast/IPv4-mapped IPv6 and local hostnames, and only dials validated public IP literals. It is re-applied before credential resolution after a restart and fails closed when unavailable.
- Managed connection records persist `gatewayId = OPENAGENT_GATEWAY_ID`; another managed gateway cannot authorize inference, refresh, rotation, recovery or mutation with them. External scope cannot read or mutate managed records, active external records cannot be reused by a managed gateway, and legacy records lacking `gatewayId` are marked `recovery-required` until explicit recovery cleans up owned keys.
- Real isolated-container runtime test (`OPENAGENT_RUN_SSRF_RUNTIME_TESTS=1 bun test apps/sidecar/test/gateway/ssrf-runtime.test.ts`) passed against digest-pinned Bifrost v2.6.0: prohibited loopback, mixed DNS, rebind-style and literal loopback destinations produced zero canary connections, an authorized public fixture tunnel discovered models (including prefix preservation `/proxy/v2/v1/models`), and a redirect to a prohibited destination produced zero canary connections.

Slice 4 verification runs:

| Command | Result |
| --- | --- |
| `bun test apps/sidecar/test/gateway/egress-guard.test.ts` | 9 pass, 0 fail, 87 expect |
| `OPENAGENT_RUN_SSRF_RUNTIME_TESTS=1 bun test apps/sidecar/test/gateway/ssrf-runtime.test.ts` | 1 pass, 0 fail, 16 expect |
| `bun run --cwd apps/sidecar test` | 170 pass, 8 skip, 0 fail, 1292 expect |
| `bun run --cwd packages/ai test` | 68 pass, 2 skip, 0 fail, 505 expect |
| `bun run typecheck` | passed |
| `bun run lint` | passed lint (144 files), skills (0 violations), architecture (0 fatal, 2 advisory cycles) |
| `cargo fmt --manifest-path apps/desktop/native/Cargo.toml --check` | passed |
| `cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -- -D warnings` | passed |
| `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --jobs 2` | 156 passed, 0 failed, 1 ignored (opt-in live container test) |
| `OPENAGENT_RUN_GATEWAY_CONTAINER_TESTS=1 cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --test gateway_container -- --ignored --test-threads=1` | 1 passed, 0 failed on retry; first run hit Bifrost's network pricing bootstrap timeout (see residual risks) |

## Slice 5 Verification Evidence (full live workflow, deterministic startup, release gates)

Opt-in acceptance workflow (`OPENAGENT_RUN_BIFROST_ACCEPTANCE_TESTS=1 bun test apps/sidecar/test/gateway/bifrost-acceptance.live.test.ts`) passed against an isolated digest-pinned Bifrost v2.6.0 container with temp storage, controlled DNS answers, a local TLS upstream fixture trusted by the container through `SSL_CERT_FILE`, and the real sidecar HTTP routes, egress guard, secret vault, SQLite connection store, and Freehand inference bridge. It verified:

- Custom provider connect, model discovery, cached model listing and remote refresh through the egress guard.
- Streaming chat through the real gateway with scoped virtual key auth and no upstream key or virtual key in sidecar responses.
- Mid-stream client cancellation propagated through the sidecar and Bifrost to the upstream fixture; `apps/sidecar/src/http/sse.ts` now closes the aborted SSE stream cleanly without closing an already-cancelled controller.
- Sidecar restart against the same gateway identity preserved the connection and re-applied a new egress guard port before inference.
- Credential rotation removed the old upstream key and virtual key (old virtual key returned 404/401 and the provider key list stayed at one OpenAgent-owned key) while subsequent upstream requests used the rotated key.
- Freehand inference bridge dispatch through the real gateway reconciled 10 tokens in the run ledger and used the rotated upstream key.
- Bifrost container kill/restart recovered while preserving connection metadata and inference; a disconnect during a gateway outage left `disconnecting`, then explicit recovery after restart revoked owned credentials and returned `disconnected`.
- Reconnect, normal disconnect cleanup, and delete cleanup removed all OpenAgent-owned provider keys, virtual keys, vault secrets, and the custom provider registration.

Managed container startup now writes empty local `pricing.json` and `model-parameters.json` files in the managed data directory and configures Bifrost to read those file URLs, removing the remote pricing bootstrap from the startup path. The loopback port availability check now ignores stale `TIME_WAIT` sockets when no listener is accepting connections, so manual container restart no longer fails with a false port-in-use error. Bifrost's own pricing/model-cost metadata stays empty; desktop and Freehand accounting use their own snapshots.

Release packaging (`bun run desktop:package`) staged `dist/native-windows` with `openagent-native.exe`, bundled `sidecar/main.js`, `gateway/artifact.json`, `LAUNCH.txt`, and `manifest.json`; the staged gateway manifest SHA-256 matched the repository manifest (`4b8453c360d03ad083370cd71d2c1f94c0beed73336b90690490b2620986fcf5`). The staged package manifest recorded `workingTreeDirty: true` because Slices 1-5 remain uncommitted until review.

Slice 5 verification runs:

| Command | Result |
| --- | --- |
| `OPENAGENT_RUN_BIFROST_ACCEPTANCE_TESTS=1 bun test apps/sidecar/test/gateway/bifrost-acceptance.live.test.ts` | 1 pass, 0 fail, 87 expect; ~11.2s |
| `OPENAGENT_RUN_SSRF_RUNTIME_TESTS=1 bun test apps/sidecar/test/gateway/ssrf-runtime.test.ts` | 1 pass, 0 fail, 16 expect |
| `bun run --cwd apps/sidecar test` | 170 pass, 9 skip, 0 fail, 1292 expect |
| `bun run --cwd packages/ai test` | 68 pass, 2 skip, 0 fail, 505 expect |
| `bun run typecheck` | passed for `packages/ai`, `apps/sidecar`, and `scripts` |
| `bun run lint` | passed lint (145 files), skills (0 violations), architecture (0 fatal, 2 advisory cycles) |
| `cargo fmt --manifest-path apps/desktop/native/Cargo.toml --check` | passed |
| `cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -- -D warnings` | passed |
| `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --jobs 2` | 156 passed, 0 failed, 1 ignored (opt-in live container test) |
| `OPENAGENT_RUN_GATEWAY_CONTAINER_TESTS=1 cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --test gateway_container -- --ignored --test-threads=1` | 1 passed, 0 failed; 17.47s, no retry, no pricing bootstrap timeout |
| `bun run desktop:package` | staged `dist/native-windows` with matching gateway artifact SHA-256 and manifest hashes |

## Slice 6 Verification Evidence (authenticated loopback egress guard)

The loopback egress guard now requires a random per-launch HTTP Basic credential generated at sidecar startup. `EgressGuardHandle.proxyUrl(host)` returns an internal credential-bearing URL `http://openagent:<token>@<host>:<port>`; `parseEgressProxyUrl` validates it and `buildProxyConfig` splits it into Bifrost `proxy_config.url` (credential-free), `proxy_config.username`, and `proxy_config.password`. CONNECT requests without the matching `Proxy-Authorization` receive `HTTP/1.1 407 Proxy Authentication Required` before hostname resolution or upstream dialing. The credential is never stored in connection SQLite or returned in sidecar responses, Bifrost redacts provider proxy passwords in management responses, and sidecar/guard restart rotates the credential and re-applies the new proxy configuration before inference.

Slice 6 verification runs:

| Command | Result |
| --- | --- |
| `bun test apps/sidecar/test/gateway/egress-guard.test.ts` | 11 pass, 0 fail, 99 expect |
| `bun run --cwd apps/sidecar test` | 174 pass, 9 skip, 0 fail, 1320 expect |
| `bun run --cwd packages/ai test` | 68 pass, 2 skip, 0 fail, 505 expect |
| `bun run typecheck` | passed for `packages/ai`, `apps/sidecar`, and `scripts` |
| `bun run lint` | passed lint (145 files), skills (0 violations), architecture (0 fatal, 2 advisory cycles) |
| `bun test scripts/architecture/architecture.test.ts scripts/skills/skills.test.ts` | 24 pass, 0 fail, 98 expect |
| `OPENAGENT_RUN_SSRF_RUNTIME_TESTS=1 bun test apps/sidecar/test/gateway/ssrf-runtime.test.ts` | 1 pass, 0 fail, 16 expect; ~7.3s |
| `OPENAGENT_RUN_BIFROST_ACCEPTANCE_TESTS=1 bun test apps/sidecar/test/gateway/bifrost-acceptance.live.test.ts` | 1 pass, 0 fail, 91 expect; ~10.9s |
| `cargo fmt --manifest-path apps/desktop/native/Cargo.toml --check` | passed |
| `cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -- -D warnings` | passed |
| `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --jobs 2` | 156 passed, 0 failed, 1 ignored (opt-in live container test) |
| `bun run desktop:package` | staged `dist/native-windows` with updated sidecar bundle (`main.js` sha256 `5f9592b8ee97…`) and matching gateway artifact SHA-256 |

## Remaining Recommendations

1. Keep the opt-in acceptance, SSRF runtime, and live container suites in release verification whenever the pinned gateway image, container run arguments, egress guard, or managed gateway lifecycle changes.
2. To exercise the external development flow against a third-party provider, set `BIFROST_RUN_LIVE_WORKFLOW_TESTS=1` with `BIFROST_TEST_UPSTREAM_URL`, `BIFROST_TEST_UPSTREAM_API_KEY`, and `BIFROST_TEST_EGRESS_PROXY_URL` in the credential-bearing guard form `http://openagent:<token>@<host>:<port>`; those variables are not configured in this workspace.
3. Build the final release package from a clean committed revision after review; the staged package currently records `workingTreeDirty: true`.
4. Recheck the residual risk list below if the managed container runtime is extended beyond the Windows Docker Desktop artifact target (for example native Linux Docker Engine where `host-gateway` is the bridge address rather than a host-loopback route).

### Residual risks

- The egress guard requires the random per-launch Basic credential generated by the sidecar. Same-user local processes without that credential receive 407; a process able to read the managed gateway data or its management credentials could still configure a provider inside Bifrost, which is within the managed gateway trust boundary.
- External development mode uses `127.0.0.1:<guardPort>` as the proxy address, so a manually containerized external Bifrost cannot reach the host guard unless configured for host networking/loopback forwarding; user-endpoint operations then fail closed.
- The managed container artifact manifest targets Windows x64. On native Linux Docker Engine, `host.docker.internal:host-gateway` resolves to the Docker bridge address rather than host loopback, so the guard would be unreachable and user-endpoint operations would fail closed until a platform-specific guard bind/route is added.
- Existing manually created providers in Bifrost with absolute `request_path_overrides` are rejected only when the sidecar updates them; a provider created outside OpenAgent management without the sidecar is outside the managed enforcement boundary.
- Managed startup pins Bifrost pricing and model-parameter URLs to local empty JSON files so startup is deterministic and offline-safe. Bifrost's own model-cost metadata is therefore empty; desktop and Freehand accounting use their own pricing snapshots.
- The acceptance workflow uses a controlled TLS upstream fixture published as a public hostname through the guard; it verifies gateway mechanics but does not exercise a third-party provider account.

## Slice 2 Live Verification Evidence (Managed Container)

Executed against real Docker daemon (Kiri, Docker server 27.5.1) and pinned image `maximhq/bifrost@sha256:5968d007ba4f74ee01bc4ceb071decb9927a0b7bb43dbb9072208f75e2d522e3` (`v2.6.0`):

- Managed container starts with digest-pinned image, loopback-only port publishing, restricted data mount, read-only rootfs, dropped capabilities, and `no-new-privileges`.
- `/health`, `/api/version` (`v2.6.0`), and authenticated `/api/providers` succeed; bootstrap `config.json` is removed after readiness.
- Clean shutdown stops and removes only the verified OpenAgent-owned container; `Stopped` is reported only after container termination/removal is confirmed.
- Forced container kill triggers bounded crash recovery with the same persistent gateway identity and keychain credentials.
- Manual restart replaces the owned container while preserving identity and encrypted data.
- Removing the keychain entry with existing `config.db` fails closed with `GatewayEncryptionKeyMissing`, without generating a new key or starting a container.
- Occupied loopback port fails with `GatewayStartupFailed` and leaves the unrelated listener bound.
- A same-name container without OpenAgent ownership labels is rejected with `GatewayOwnershipConflict` and left untouched.
- Existing unrelated container `openagent-bifrost` and an additional unrelated fixture container remain unchanged and running/created as before the run.
- Windows ACLs for managed identity/config paths are restricted to the current user; the fixture and all test containers were removed after verification while `openagent-bifrost` remained healthy.

## Slice 3 Verification Evidence (Readiness/UI)

Automated checks run after the readiness/UI slice:

| Command | Result |
| --- | --- |
| `cargo fmt --manifest-path apps/desktop/native/Cargo.toml --check` | passed |
| `cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -- -D warnings` | passed |
| `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --jobs 2` | 153 passed, 0 failed, 1 ignored (opt-in live container test) |
| `OPENAGENT_RUN_GATEWAY_CONTAINER_TESTS=1 cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --test gateway_container --jobs 2 -- --ignored --nocapture --test-threads=1` | 1 passed, 0 failed (126.10s); managed gateway started with `inferenceReady: true`, crash recovery and cleanup passed, only `openagent-bifrost` remained running |
| `bun run typecheck` | passed for `packages/ai`, `apps/sidecar`, and `scripts` |
| `bun run lint` | passed lint (141 TypeScript files), skills check (0 violations), and architecture check (0 fatal, 2 pre-existing advisory cycles in `packages/ai`) |
| `bun test scripts/architecture/architecture.test.ts` | 16 passed, 0 failed |
| `bun run --cwd apps/sidecar test` | 154 passed, 7 skipped, 0 failed |
| `bun run --cwd packages/ai test` | 68 passed, 2 skipped, 0 failed |

The readiness UI test opens the production `WorkspaceView` at 720x520, verifies distinct Host, Vault bridge, Sidecar, Gateway management, Gateway inference, and Provider connections rows, checks secret-free gateway details and restart diagnostics, and scrolls the settings content to the About action. The host/gateway tests also assert the new inference readiness clears on stop and failure and never appears in status secrets.
