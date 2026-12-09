# Sidecar Lifecycle & Zero-Trust Auth

Verifies that `apps/sidecar` (`@openagent/sidecar`) starts on loopback `127.0.0.1:0` with a per-session Bearer token, emits a single valid `ReadyHandshake` line without leaking secrets, enforces `Origin` + `Authorization` checks, and shuts down cleanly.

## Sub-features

- `sidecar-handshake` emits `{"type":"ready","host":"127.0.0.1","port":<N>}` once on stdout after binding to `127.0.0.1:0`.
- `sidecar-auth-origin` rejects missing/invalid `Bearer` tokens (`401 UNAUTHORIZED`) and non-allowlisted `Origin` headers (`403 FORBIDDEN_ORIGIN`) while permitting Tauri/localhost origins and `OPTIONS` preflight (`204`).
- `sidecar-health` responds `200` on authenticated `GET /health` with `{ status: "ok", port, uptimeMs }`.
- `sidecar-shutdown` terminates cleanly on `SIGINT`/`SIGTERM` after closing active HTTP/SSE handles.

## How to get to it (user POV)

- Tauri's Rust supervisor spawns `bun run apps/sidecar/src/main.ts` with `OPENAGENT_SIDECAR_TOKEN`.
- Verification harnesses spawn `main.ts` with `OPENAGENT_SIDECAR_TOKEN` and an isolated `OPENAGENT_DATA_DIR`.

## Driving it with verify-sidecar & Sidecar Tests

Preconditions:

- Bun installed; no port assumptions (binds `port: 0`).
- Disposable `OPENAGENT_DATA_DIR` for isolated storage.

- **Run sidecar unit/integration suite.** Run `bun run --cwd apps/sidecar test`. Observe `test/sidecar.test.ts` (`ReadyHandshake` CLI spawn + `401`/`403`/`204` checks) and `test/providers.test.ts` pass completely offline.
- **Boot real process & run doctor check.** Execute `bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --out="$env:TEMP\openagent-verify-proof"`. Observe `sidecar-smoke-proof.json` captures `handshake.host === "127.0.0.1"`, `handshake.port > 0`, `doctor.healthStatus === 200`, `doctor.unauthenticatedStatus === 401`, and `doctor.forbiddenOriginStatus === 403`.
- **Inspect running instance (doctor-only mode).** While holding an instance open under test, run `bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --mode=doctor --url="http://127.0.0.1:<PORT>" --token="<TOKEN>"`. Exit code `0` proves auth & health gates pass.

## Gotchas

- `apps/sidecar/src/main.ts` exits immediately with code `1` if `OPENAGENT_SIDECAR_TOKEN` is missing or blank.
- Never omit `OPENAGENT_DATA_DIR` during scripted drives; otherwise the sidecar writes to the user's `~/.openagent/desktop` directory.
- Future agent endpoints (`POST /v1/agent/run`, `POST /v1/agent/runs/:id/cancel`) must pass through the exact same Origin/Bearer guard in `createSidecarApp`.
