# Phase 3 — Rust Host, Vault, Bun Lifecycle

> **Status:** **`PASS`** (Phase 3 deliverables implemented and verified on `05c2c7a` working tree; **Phase 0 remains `OPEN`** under the owner-authorized limited deferral recorded in [phase-0-baseline.md](phase-0-baseline.md#64-authorized-limited-phase-0-deferral-2026-12-14). **Phase 5 has NOT been started.**)  
> **Plan Reference:** [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](../OpenAgent-GPUI-Kit-Migration-Plan.md)  
> **Scope:** Phase 3 only — the native Rust host that supervises the existing Bun sidecar, owns the loopback credential vault, preserves the `dev.openagent.desktop` keychain service and the validated `https:`-only URL opener, and shuts both down cleanly. `apps/sidecar`, `packages/ai`, `apps/desktop/src`, and `apps/desktop/src-tauri` are unmodified; the existing desktop app remains the default.

---

## 1. Phase Report Summary (Phase 3)

- **Phase Number & Status:** Phase 3 — **`PASS`**
- **Tested Revision:** `05c2c7a4f197ea5ec2fe8029b51dd24e91e00943d8130702a01f85ee093eb5ef` plus the uncommitted Phase 3 working-tree diff described in §3.
- **Phase 0 Limited Deferral Preserved:** All unresolved Phase 0 items remain explicitly marked **`OPEN`**.
- **Normative Skills, Guides & Dependencies Read in Full:**
  - `.agents/skills/gpui-kit-design-guides/SKILL.md` & `references/design-guides.md`
  - `.agents/skills/gpui-kit/SKILL.md`, `references/coding-guides.md`, `references/conventions.md`, `references/recipes.md`, `references/usage.md`
  - `rust-module-layout`, `rust-style-clippy`, `rust-testing`, `rust-code-review`, `rust-cargo-build`, `rust-dependencies`, `rust-stable`, `rust-concurrency`, `rust-http-client`, `rust-api-design`
  - Legacy reference: `apps/desktop/src-tauri/src/{lib,commands,supervisor,state,token,vault,keychain,browser,error}.rs`
  - Pinned crate sources: `gpui-kit 1.0.0`, `gpui 0.3.0`

---

## 2. Host, Vault & Lifecycle Decisions

- **One background host owns the runtime.** `platform/host.rs` (`HostRuntime`) owns its own Tokio runtime (2 worker threads) so no sidecar, vault, or health work ever blocks the GPUI thread. The UI only reads a `HostStatus` snapshot, which excludes the session token and every raw credential.
- **Sidecar supervision.** `platform/supervisor.rs` resolves the launch plan without embedding a developer machine path (walks up from the running executable for the dev entry; looks next to the executable for release entries; explicit `OPENAGENT_SIDECAR_ENTRY` / `OPENAGENT_SIDECAR_WORKDIR` / `OPENAGENT_BUN_PATH` overrides). The child is spawned with `kill_on_drop(true)`, so a crashed host cannot leave an orphan.
- **Handshake and health.** The supervisor reads the single stdout `ready` JSON line, validates it (`type == "ready"`, `host == "127.0.0.1"`, `port != 0`), then performs an authenticated `GET /health` probe with the session token. An invalid handshake or a failed probe kills the child and records a typed error.
- **Bounded restart.** `compute_backoff_duration` doubles from the base and caps at 2000 ms; the restart budget spans consecutive crashes (`max_restarts = 3`), so a child that keeps dying stops being restarted and the status becomes `Error` with `MaxRestartsExceeded`.
- **Vault bridge.** `platform/vault.rs` binds `127.0.0.1:0`, requires its own bearer token, rotates that token on every child spawn, and never exposes a route that returns the token itself. `platform/keychain.rs` keeps the legacy service `dev.openagent.desktop` and the `provider:<id>` account mapping, so previously saved credentials keep working.
- **Validated URL opener.** `platform/browser.rs` accepts only strictly `https://` URLs with a sane host and no shell metacharacters; the mock opener records only validated URLs.
- **Secrets never leak.** `contracts::sanitize_detail` redacts long hex runs; `SidecarConnection` and `VaultSecretPayload` redact secrets in `Debug`; the status snapshot carries no token. `production_rust_sources_contain_no_unwrap_expect_or_panic` guards the production paths.
- **Bounded shutdown.** `HostRuntime::shutdown_blocking` stops the child and the vault listener with timeouts inside the GPUI quit observer (which only allows 200 ms), so no orphan child or listener survives exit.

---

## 3. Changed & Created Files (Phase 3 Only)

- `apps/desktop/native/src/platform/host.rs` — `HostRuntime`: runtime ownership, status watch, connection cache, `restart_sidecar`, `shutdown_blocking`, `ConnectionProvider` impl, `fetch_provider_catalog`.
- `apps/desktop/native/src/platform/supervisor.rs` — `SidecarSupervisor`, `SidecarLaunchConfig` resolution, handshake validation, `probe_health`, bounded restart/backoff, shutdown.
- `apps/desktop/native/src/platform/vault.rs` — `VaultServer` loopback bridge with per-spawn token rotation.
- `apps/desktop/native/src/platform/keychain.rs` — `SecretStore`, `OsKeyringSecretStore`, `InMemorySecretStore`, `KEYRING_SERVICE = "dev.openagent.desktop"`, `account_key`, `VaultSecretPayload`.
- `apps/desktop/native/src/platform/token.rs` — `generate_session_token`.
- `apps/desktop/native/src/platform/browser.rs` — `ExternalUrlOpener`, `MockExternalUrlOpener`, `validate_external_https_url`.
- `apps/desktop/native/src/platform/mod.rs` — module registration + window options.
- `apps/desktop/native/src/contracts/mod.rs` — `HostStatus`, `SidecarStatus`, `VaultStatus`, `TypedError`/`TypedErrorCode`, `ReadyHandshake`, `HealthResponse`, `validate_ready_handshake`, `sanitize_detail`.
- `apps/desktop/native/src/app.rs` — launches the host, wires `on_app_quit` to `shutdown_blocking`, opens the shell window.
- `apps/desktop/native/tests/lifecycle.rs` — `6` lifecycle tests.
- `apps/desktop/native/tests/platform.rs` — `12` platform tests.
- `docs/gpui-migration/phase-3-report.md` — this report.
- `docs/gpui-migration/evidence/phase-3-runtime.png` — real-window runtime screenshot.
- `docs/architecture-coverage.md` — appended Phase 3 record.

**Not modified:** `apps/sidecar/**`, `packages/ai/**`, `apps/desktop/src/**`, `apps/desktop/src-tauri/**`, `scripts/**`, `package.json`, `skills-lock.json`.

---

## 4. Verification Evidence (Executed on `2026-12-15`)

| Gate / Suite | Command | Exit | Observed Result | Status |
|---|---|---:|---|---|
| Platform tests | `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --test platform` | `0` | `12 passed; 0 failed` | **PASS** |
| Lifecycle tests | `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked --test lifecycle` | `0` | `6 passed; 0 failed` | **PASS** |
| Keychain continuity | `cargo test ... --test platform keychain_round_trip -- --nocapture` | `0` | `1 passed`; no skip message — exercised the real OS keychain (`dev.openagent.desktop`) | **PASS** |
| Driver build | `cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --features driver` | `0` | `Finished dev profile` | **PASS** |
| Full native suite | `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked` | `0` | `50 passed, 0 failed` (`1` lib unit + `6` lifecycle + `12` platform + `6` providers_ui + `16` transport + `9` ui) | **PASS** |

### Lifecycle tests (`tests/lifecycle.rs`, `6/6`)

| Test | Proves |
|---|---|
| `supervisor_launches_the_real_sidecar_and_stops_it_cleanly` | Real Bun sidecar launches, emits a valid handshake, passes authenticated `/health`, rejects a wrong token, and leaves no listener after shutdown. |
| `supervisor_rejects_an_invalid_ready_handshake` | A non-loopback handshake is rejected with `InvalidHandshake`; status becomes `Error`. |
| `supervisor_recovers_from_a_single_child_crash` | A crashed child is restarted and the connection is restored. |
| `supervisor_stops_after_the_restart_limit` | A child that keeps crashing stops being restarted at `max_restarts`; status becomes `Error`. |
| `host_runtime_publishes_ready_state_and_leaves_no_listener` | The host publishes vault + sidecar ready and leaves no listener after shutdown. |
| `host_runtime_surfaces_missing_bun_and_supports_manual_restart` | A missing Bun is surfaced as a typed error; manual restart works. |

### Platform tests (`tests/platform.rs`, `12/12`)

| Test | Proves |
|---|---|
| `rejects_invalid_ready_handshakes` | Malformed JSON, wrong type, non-loopback host, port 0 → `InvalidHandshake`; a valid handshake is accepted. |
| `accepts_only_validated_https_urls` | Only strictly `https://` URLs with a sane host pass; `http:`, `javascript:`, `file:`, spaces and shell metacharacters are rejected. |
| `mock_opener_records_only_validated_urls` | The opener records only validated URLs. |
| `resolves_dev_entry_from_the_executable_ancestors` | The dev sidecar entry is discovered by walking up from the executable; no developer path is embedded. |
| `reports_missing_bun_and_missing_entry_as_typed_errors` | Missing Bun → `BunMissing`; missing entry → `StartupFailed`. |
| `keychain_round_trip_uses_the_legacy_service_and_account` | `KEYRING_SERVICE == "dev.openagent.desktop"`, `account_key("x") == "provider:x"`, and a real round-trip through the OS keychain. |
| `vault_requires_its_bearer_token_and_serves_secrets` | The vault rejects an unauthenticated request and serves a secret with its token. |
| `vault_failures_are_reported_without_leaking_secrets` | A vault failure message never contains the secret. |
| `vault_reports_an_unbindable_address_as_startup_failure` | An unbindable address is a typed `VaultStartupFailed`. |
| `sanitized_status_text_never_contains_a_session_token` | `sanitize_detail` redacts long hex runs. |
| `connection_and_secret_payload_debug_redact_secrets` | `Debug` output for the connection and secret payload redacts secrets. |
| `production_rust_sources_contain_no_unwrap_expect_or_panic` | Production Rust sources contain no `.unwrap()`, `.expect()`, or `panic!`. |

### Real Windows window (GPUI Kit driver, `GPUI_KIT_DRIVER=stdin`, `GPUI_KIT_DRIVER_SIZE=1000x700`)

- `windows` → real window opened (`1000×700`).
- `click label:Settings` → `find role:status` → `"Vault bridge Ready on 127.0.0.1:62272. Sidecar Running on 127.0.0.1:62273."` — vault and sidecar both ready.
- `screenshot` → `docs/gpui-migration/evidence/phase-3-runtime.png`.
- `click label:'Restart sidecar'` → `find role:status` → `"Vault bridge Ready on 127.0.0.1:62272. Sidecar Running on 127.0.0.1:62275."` — the sidecar restarted on a new port while the vault stayed on the same port.
- `quit` → clean exit; `Get-Process bun,openagent-native` → `0` — no orphan child or listener survives.

**Harness status (`OPEN`, non-blocking):** `docs/gpui-migration/evidence/run-phase-3-runtime.ps1` exists and encodes the full crash-recovery + restart scenario, but its `cmd.exe` batch launch produced no driver output in this environment (`Timed out waiting for driver reply #1`). The evidence above was captured by invoking the same driver binary directly with the same stdin script. The harness needs its launch quoting fixed before it can be re-run; the scenario itself is covered by `tests/lifecycle.rs` (`6/6`) and the direct driver run.

**Backend diff:** none — `apps/sidecar`, `packages/ai`, and the legacy desktop are untouched.

---

## 5. Design & Coding Checklist Review

- **State ownership?** `HostRuntime` owns the runtime, supervisor, vault, connection cache, and status watch. The UI reads a snapshot only.
- **No UI-thread blocking?** Sidecar, vault, health, and request work run on the host runtime; the UI polls an in-memory snapshot.
- **Secrets?** Never in `HostStatus`, logs, or `Debug`; the vault token is rotated per spawn and never returned by a route.
- **Failure states?** Missing Bun, invalid handshake, health failure, vault failure, crash recovery, restart limit, and unbindable vault address all map to typed errors and visible status.
- **Shutdown?** Bounded child + vault shutdown inside the quit observer; no orphan child or listener.
- **Tests?** `6` lifecycle + `12` platform tests, plus a real-window driver run.

---

## 6. Remaining Issues, Rollback & Next Eligible Phase

- **Remaining issues:** None blocking Phase 3. Phase 0 `OPEN` items remain `OPEN` under the limited deferral.
- **Safe Rollback:** Delete `apps/desktop/native/src/platform/{host,supervisor,vault,keychain,token,browser}.rs`, the Phase 3 additions to `contracts/mod.rs` and `app.rs`, `apps/desktop/native/tests/{lifecycle,platform}.rs`, the Phase 3 append in `docs/architecture-coverage.md`, and `docs/gpui-migration/phase-3-report.md` + `docs/gpui-migration/evidence/phase-3-runtime.png`. No legacy, sidecar, AI SDK, or script files were modified. Do **not** run `git reset`/`git clean` — pre-existing uncommitted user changes must be preserved.
- **Next Eligible Phase:** **Phase 5 — Providers, models, settings** (connect/rotate/disconnect, model catalog/search/selection, custom names, settings redesign, first-launch defaults, validated non-secret preferences persistence). **NOT started automatically.** Prerequisites: Phase 3 `PASS` (met) and Phase 4 `PASS` (met); Phase 5 requires reading this report, the Phase 4 report, `apps/desktop/src/features/{providers,settings}`, `apps/desktop/src/platform/appearance*`, and the provider UI tests.
