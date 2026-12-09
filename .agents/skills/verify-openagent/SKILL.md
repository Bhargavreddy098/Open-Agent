---
name: verify-openagent
description: "Project-local offline and live verification harness for OpenAgent (`packages/ai`, `apps/sidecar`, `apps/desktop`, and `apps/desktop/src-tauri`). Use to verify SDK protocol behavior, authenticated local sidecar HTTP/SSE flows with deterministic provider fixtures, React/Astryx workbench UI, cancellation, error handling, TypeScript/lint/Rust quality gates, and future agent runtime extensions."
---

# Verify OpenAgent

Run reproducible, offline-first verification across all four OpenAgent tiers without requiring live upstream API keys:

1. **SDK Core (`packages/ai`)** — schema-first request compilation, multi-protocol wire lowering, `TestLLM`/`TestAI` deterministic streaming, tool loop, error normalization, and zero-Effect root declarations.
2. **Sidecar Runtime (`apps/sidecar`)** — real `apps/sidecar/src/main.ts` subprocess lifecycle, loopback `127.0.0.1:0` `ReadyHandshake`, Origin/Bearer zero-trust enforcement, declarative plugin/provider connection, model discovery, `POST /v1/chat/stream` SSE delivery, `baseURL` override rejection, mid-stream cancellation, and structured SSE error handling driven against an isolated local mock upstream.
3. **Desktop Presentation (`apps/desktop`)** — React 19 + Astryx (`@astryxdesign/core/*`) layout/streaming/provider/auth-session tests and Vite dev/production verification.
4. **Desktop Shell (`apps/desktop/src-tauri`)** — Rust `cargo fmt`, `cargo clippy -- -D warnings`, `cargo test` (`lifecycle`, `provider_vault_ipc`, no-`unwrap`/`expect`/`panic!` check).

---

## Prerequisites

- **Runtime**: `bun` (`>= 1.4.x`), dependencies installed (`bun install` at repo root).
- **Rust toolchain (when Rust/Tauri code is in scope or changed)**: `cargo` and `rustc` (`apps/desktop/src-tauri`).
- **Live API keys**: **Not required.** All verification paths run offline against `TestLLM`, mock `fetch`, and the local loopback HTTP upstream inside `scripts/verify-sidecar.ts`.
- **Isolation rules**:
  - Always pass a disposable `OPENAGENT_DATA_DIR` when spawning `apps/sidecar` outside tests (`scripts/verify-sidecar.ts` creates a unique `mkdtempSync` directory automatically and cleans it up without touching `~/.openagent/desktop`).
  - Always invoke desktop unit tests with `--cwd apps/desktop` (`bun run --cwd apps/desktop test`) so `apps/desktop/bunfig.toml` preloads `./test/setup.ts`. Do **not** rely on bare root `bun test` for desktop tests.
  - Never double-drive an already-running Vite port or user sidecar instance; pick a free port (`--port 0` in sidecar, explicit `--strictPort` in Vite) owned by your verification run.

---

## 1. Launch

### A. Real Sidecar + Deterministic Mock Upstream (Isolated Process)

To start, doctor, drive, and cleanly tear down a real isolated `apps/sidecar/src/main.ts` child process (empty `OPENAGENT_DATA_DIR`, fresh `OPENAGENT_SIDECAR_TOKEN`, local mock OpenAI-compatible HTTP upstream on `127.0.0.1:0`):

```powershell
bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --out="$env:TEMP\openagent-verify-proof"
```

- **Readiness signal**: The helper parses the single JSON line `{"type":"ready","host":"127.0.0.1","port":<PORT>}` emitted by `apps/sidecar/src/main.ts` on stdout, then confirms `GET /health` returns HTTP `200` with `{"status":"ok"}`.
- **Standalone vault behavior**: Because `OPENAGENT_VAULT_URL` and `OPENAGENT_VAULT_TOKEN` are unset outside Tauri, `main.ts` uses `InMemorySecretVault` cleanly without touching OS keychain entries.

### B. Desktop Browser Preview (Static/Vite UI)

When verifying the rendered React/Astryx UI in a browser (outside Tauri):

```powershell
bun run --cwd apps/desktop dev -- --port 5173 --host 127.0.0.1 --strictPort
```

Wait until stdout prints `VITE ... ready` and `Local: http://127.0.0.1:5173/`.

---

## 2. Doctor

Run the read-only sidecar security + liveness check against any active test instance:

```powershell
bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --mode=doctor --url="http://127.0.0.1:<PORT>" --token="<TOKEN>"
```

Confirms all three baseline security & liveness invariants before driving features:
1. `GET /health` with `Authorization: Bearer <TOKEN>` -> `200` (`status: "ok"`).
2. `GET /v1/providers` without `Authorization` -> `401` (`UNAUTHORIZED`).
3. `GET /v1/providers` with `Origin: https://untrusted.example` -> `403` (`FORBIDDEN_ORIGIN`).

---

## 3. Drive

### Feature Map

Read [`features/README.md`](./features/README.md) first, then follow the matching feature file:

- [`features/sdk-protocol-loop.md`](./features/sdk-protocol-loop.md) — `@openagent/ai` schema validation, wire lowering, HTTP 415 normalization, streaming, tool loop, errors.
- [`features/sidecar-lifecycle-auth.md`](./features/sidecar-lifecycle-auth.md) — sidecar startup handshake, Bearer + Origin rejection, `/health`, clean shutdown.
- [`features/provider-config-discovery.md`](./features/provider-config-discovery.md) — declarative compatible plugin lifecycle, API key connect, secret redaction on disk, model discovery, OAuth/Device cancel, disconnect.
- [`features/chat-streaming-cancellation.md`](./features/chat-streaming-cancellation.md) — `POST /v1/chat/stream` SSE deltas, `baseURL` override rejection, mid-stream abort, structured `event: error`.
- [`features/agent-runs.md`](./features/agent-runs.md) — `POST /v1/agent/run` multi-turn observe–reason–act SSE, host tool validation, limits, `POST /v1/agent/runs/:runId/cancel`, and Desktop agent UI.
- [`features/desktop-workbench-preview.md`](./features/desktop-workbench-preview.md) — Chat & Settings workbench rendering, `Provider` selector, Astryx compliance, browser-preview notice, Vite production build, and Rust shell tests.

### Full Mandatory Quality Gate Sequence

Run from repository root (`packages/ai`, `apps/sidecar`, `apps/desktop`, and `apps/desktop/src-tauri`):

```powershell
# 1. Strict TypeScript typechecking across all JS/TS workspaces + declaration build check
bun run typecheck
bun run build:types

# 2. Constitution AST lint (ESM, zero @opencode/ai, zero any, Astryx exclusive UI, zero @openagent/ai in desktop)
bun run lint

# 3. Offline deterministic workspace test suites
bun run --cwd packages/ai test
bun run --cwd apps/sidecar test
bun run --cwd apps/desktop test

# 4. Desktop production bundle (Vite + StyleX/Astryx + Tailwind)
bun run --cwd apps/desktop build

# 5. Live isolated sidecar HTTP/SSE verification run (leaves proof JSON outside repo)
bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --out="$env:TEMP\openagent-verify-proof"

# 6. Rust / Tauri desktop shell gates (mandatory whenever apps/desktop/src-tauri or IPC contracts change)
cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --check
cargo clippy --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml
```

---

## 4. Evidence

Proof artifacts **must** be saved outside cleaned temporary runtime dirs (`$env:TEMP\openagent-verify-proof` or `--out=<dir>`):

- **Sidecar smoke proof**: `<evidenceDir>/sidecar-smoke-proof.json` (records PID, `ReadyHandshake`, doctor HTTP statuses, plugin registration `201`, connection `200`, discovered model IDs, `baseURL` override `400`, UTF-8 SSE delta count, cancellation observation, structured error count, multi-turn `fixture_echo` run + cancel, `fixtureDisabledWithoutFlag` `400 INVALID_REQUEST` check, unload `200`, and post-test `/health`) plus `<evidenceDir>/sidecar-stderr.log` if non-empty.
- **Desktop / UI proof**: Command output from `bun run --cwd apps/desktop test` + `bun run --cwd apps/desktop build` and, when a browser session runs, screenshots (`Chat` + `Settings`) plus DOM assertions (`mains === 1`, `scrollWidth <= clientWidth`, `consoleErrors.length === 0`, `pageErrors.length === 0`).
- **Quality gate proof**: Exit code `0` and printed test counts from `typecheck`, `lint`, workspace tests, and Rust `cargo` gates.

Proof standards:
- Exercise real HTTP/SSE endpoints (`scripts/verify-sidecar.ts` or workspace integration suites), not private internal mutators.
- Verify disk non-leakage (`providers.json` never contains `apiKey`/secrets) alongside HTTP responses.
- Never claim Rust gates passed without running `cargo fmt`, `cargo clippy`, and `cargo test` against `apps/desktop/src-tauri/Cargo.toml`.

---

## 5. Cleanup

- `scripts/verify-sidecar.ts` sends `SIGTERM` (and `SIGKILL` fallback after `2000ms`) to the child PID it spawned, stops its `Bun.serve` mock upstream, and deletes its disposable `OPENAGENT_DATA_DIR` in a `finally` block **without deleting `<evidenceDir>`**.
- If you started a background Vite dev server (`bun run --cwd apps/desktop dev`), terminate only that spawned server task/PID after browser verification completes. Never kill unrelated `bun` or browser processes by name.

---

## 6. Helpers

- [`scripts/verify-sidecar.ts`](./scripts/verify-sidecar.ts): Zero-dependency Bun verification driver.
  - Full smoke pass (includes `fixtureDisabledWithoutFlag` check): `bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --out=<evidenceDir>`
  - Doctor only: `bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --mode=doctor --url=<URL> --token=<TOKEN>`
  - Persistent mock upstream for native desktop verification: `bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --mode=mock-upstream --port=4010`

---

## 7. Native Desktop Tauri WebView-to-Sidecar Verification

For Feature 006 (Core Agent Runtime), the native desktop verification ensures proper WebView-to-sidecar communication through the actual Tauri application.

### 7.1 Prerequisites for Native Desktop Verification

- **Rust toolchain** with Tauri v2 support (`cargo`, `rustc`)
- **Bun runtime** for sidecar spawning (`bun run`)
- **No live API keys required** - uses mock upstream

### 7.2 Running Native Desktop Verification

The Rust test `supervisor_respected_enable_fixture_tool_env_var` in `apps/desktop/src-tauri/tests/lifecycle.rs` verifies that:

1. The Tauri sidecar supervisor passes `OPENAGENT_ENABLE_FIXTURE_TOOL=1` to spawned sidecar processes
2. The fixture_echo tool is registered and available for agent runs
3. Tool validation rejects unknown tools with `INVALID_REQUEST`
4. Tool validation accepts fixture_echo and fails at model resolution with `MODEL_NOT_CONFIGURED`

To run the native desktop verification:

```powershell
# Run Rust lifecycle tests including fixture tool verification
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml -- lifecycle
```

The test internally sets `OPENAGENT_ENABLE_FIXTURE_TOOL=1` before spawning the sidecar and verifies the fixture_echo tool is properly registered.

### 7.3 Production Configuration Verification

Confirm that `fixture_echo` remains disabled in normal production configuration:

1. By default, `OPENAGENT_ENABLE_FIXTURE_TOOL` is NOT set in the supervisor (`apps/desktop/src-tauri/src/supervisor.rs` only forwards it when `OPENAGENT_ENABLE_FIXTURE_TOOL=1`).
2. `scripts/verify-sidecar.ts` spawns an isolated sidecar without `OPENAGENT_ENABLE_FIXTURE_TOOL` and verifies `POST /v1/agent/run` with `tools: ["fixture_echo"]` returns `400` `INVALID_REQUEST` (`Unknown tool "fixture_echo"`), recorded under `fixtureDisabledWithoutFlag` in `sidecar-smoke-proof.json`.
3. `apps/sidecar/test/agent.test.ts` test 9 (`main.ts registers fixture_echo only when OPENAGENT_ENABLE_FIXTURE_TOOL=1`) asserts `INVALID_REQUEST` when disabled vs. `MODEL_NOT_CONFIGURED` when enabled.
4. `supervisor_spawns_restarts_rotates_token_and_recovers_from_crash` in `apps/desktop/src-tauri/tests/lifecycle.rs` verifies normal sidecar startup without fixture tools.

The fixture_echo tool is explicitly a **test-only fixture** and is disabled unless `OPENAGENT_ENABLE_FIXTURE_TOOL=1` is set.

### 7.4 Native Tauri Desktop UI Verification (Persistent Mock Upstream + Manual or UIA Check)

For end-to-end UI testing through the native Tauri WebView (`http://localhost:1420` via `apps/desktop/vite.config.ts`):

1. Start the persistent deterministic mock upstream from `verify-sidecar.ts`:
   ```powershell
   bun run .agents/skills/verify-openagent/scripts/verify-sidecar.ts --mode=mock-upstream --port=4010
   ```
   Wait for `{"type":"mock-upstream-ready",...,"baseURL":"http://127.0.0.1:4010/v1","models":["mock-gpt-1","mock-gpt-2"]}`.
2. Launch the Tauri desktop app from `apps/desktop` with `OPENAGENT_ENABLE_FIXTURE_TOOL=1` (after confirming port `1420` is either free or already served by OpenAgent's Vite dev server):
   ```powershell
   $env:OPENAGENT_ENABLE_FIXTURE_TOOL="1"; bun run --cwd apps/desktop tauri dev
   ```
3. In the native `OpenAgent` window (`cua-driver` `list_windows` -> `get_window_state` -> `run_steps`), verify sidecar connectivity and connect the mock provider:
   - Open **Settings** -> **Sidecar** and confirm **Status** is `Ready` with a loopback `127.0.0.1:<PORT>` endpoint and `HTTP + SSE · loopback` transport.
   - To avoid overwriting an existing `openai-compatible` keychain connection, open **Settings** -> **Plugins** and register `verify-compat` (`Verify Mock Compat`, `OpenAI-compatible`, Base URL `http://127.0.0.1:4010/v1`, discovery enabled), then open **Settings** -> **Models**, select **Verify Mock Compat** (`verify-compat`), enter API key `sk-fixture-not-a-real-secret`, and click **Save & Fetch Models**.
   - Confirm `mock-gpt-1` and `mock-gpt-2` load (`Live`), then click **Use in Chat** on `mock-gpt-1`.
4. Verify Chat, Agent, two-turn `fixture_echo`, completion, and cancellation in the native UI:
   - **Normal Chat**: keep **Execution mode** on **Chat**, send `Hello`, and confirm `Fixture reply: café 🚀` renders.
   - **Agent two-turn `fixture_echo`**: switch **Execution mode** to **Agent**, send `[AGENT_FIXTURE] run echo tool`, and confirm the `fixture_echo` tool row renders **Input** (`{"text":"verify-agent"}`) and **Output** (`{"echoed":"verify-agent","length":12}`), intermediate `turn-finish` does not end the run, and final text `Agent fixture complete` completes with `Completed · Turn 2/8` status.
   - **Agent cancellation**: still in **Agent** mode, send `[AGENT_SLOW_CANCEL] sleep and cancel`, wait for the running `fixture_echo` row (`delayMs: 4500`), then click **Stop** or press `Esc`; confirm the run terminates with `Cancelled` status and settles the tool row (`Error: Cancelled`).
5. **Confirm fixture tools unavailable without the flag**:
   - Launch or test an `openagent-desktop` instance without `OPENAGENT_ENABLE_FIXTURE_TOOL` (`Remove-Item Env:OPENAGENT_ENABLE_FIXTURE_TOOL -ErrorAction SilentlyContinue; bun run --cwd apps/desktop tauri dev`), send `[AGENT_FIXTURE] run echo tool` in **Agent** mode, and confirm `fixture_echo` fails with `Tool "fixture_echo" is unknown or not permitted for this run`.
   - Clean up the temporary `verify-compat` connection and plugin via **Disconnect** and **Remove** when finished.

> **Automation note**: `cua-driver` drives the native Tauri WebView2 window directly via UIA `run_steps` (`set_value` + `click`, escalating to `delivery_mode: "foreground"` for custom ComboBox popovers). Do not claim native verification passed based on browser preview (`isPreview === true`) or executable startup alone.

---

## 8. Known Limitations

1. **Browser preview vs. Tauri WebView boundary**: Launching `apps/desktop` via `vite dev` runs with `isPreview === true` because `__TAURI_INTERNALS__` is absent. Native IPC (`get_sidecar_connection`, `restart_sidecar`, `open_external_url`) and WebView-to-sidecar live streaming are therefore verified separately via `apps/desktop/test/*` (mocked IPC/fetch) + `cargo test` (`lifecycle`, `provider_vault_ipc`) + `scripts/verify-sidecar.ts` (real sidecar HTTP/SSE).
2. **In-memory vault outside Tauri**: Standalone `apps/sidecar/src/main.ts` runs without `OPENAGENT_VAULT_URL`/`OPENAGENT_VAULT_TOKEN` use `InMemorySecretVault`; secrets do not persist across sidecar restarts unless supervised by Rust `VaultServer`.
3. **Offline fixture scope**: Recorded live-provider cassette tests (`*.recorded.test.ts`, when present) require explicit opt-in and real credentials, and are excluded from default offline verification.
4. **Native desktop Tauri verification**: Requires Rust toolchain with Tauri v2 support. `scripts/verify-sidecar.ts --mode=mock-upstream --port=4010` provides the persistent deterministic upstream for native UI runs, and `fixtureDisabledWithoutFlag` in `scripts/verify-sidecar.ts` verifies `fixture_echo` is rejected when `OPENAGENT_ENABLE_FIXTURE_TOOL` is unset. Automated driving of the native WebView2 window requires enabled `cua-driver` window/input tools (or a WebDriver/UIA harness in the interactive desktop session); otherwise steps 3–5 in §7.4 are executed manually.

---

## 9. Extensibility Guide (Upcoming Agent Runtime)

As Freehand-style agent capabilities are implemented in `apps/sidecar` and `apps/desktop`, extend `verify-openagent` by adding matching feature maps in `features/` and scenario blocks in `scripts/verify-sidecar.ts`:

| Future Capability | Planned Feature Map | Verification Additions |
|---|---|---|
| **Sandbox execution** | `features/sandbox-execution.md` | Spawn bounded commands inside temp `workspaceRoot`, reject `cwd` traversal (`..`), verify sanitized child env strips provider secrets, test `timeoutMs` clamp & kill. |
| **Self-managed context editing** | `features/context-management.md` | Verify model edits to `$OPENAGENT_CONTEXT` validate atomic `[assistant, tool]` pairing, handle malformed edit rollback, and materialize image `attachments` into `MediaPart`s. |
| **Resource accounting** | `features/resource-accounting.md` | Assert per-turn `turn-meter` SSE/message metadata tracks `inputTokens`, `outputTokens`, `cachedTokens`, `turnElapsedMs`, and `runElapsedMs` monotonically without fabricating missing usage. |
