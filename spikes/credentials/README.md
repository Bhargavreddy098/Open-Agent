# Spike: OS credentials (`keyring` 3.6.3 on Windows Credential Manager) (Phase 0.3)

**Decision: GO for Windows Credential Manager via `keyring` 3.6.3 (`windows-native` feature) as the persistent credential service; migrate the legacy `provider-secrets.json` DPAPI envelope once, verify, then delete it.** 4/4 cases PASS on this machine (`pass=4 skip=0 fail=0`, `elapsed_ms=796`), no admin privileges required.

## Measured results

Run `cargo test -j 1 -- --nocapture` or `cargo run -j 1` inside this directory.

| Case | Result | Evidence |
| --- | --- | --- |
| `credential_manager_set_get_delete` | PASS | unique temp service `openagent-spike-<pid>-<nanos>`; set -> get returns exact value; overwrite replaces value; delete -> `get_password` returns `keyring::Error::NoEntry`; second delete also `NoEntry`; error text contains neither secret |
| `credential_size_limit` | PASS | 1000-char secret round-trips; 1500-char and 3000-char refused with `Attribute 'password encoded as UTF-16' is longer than platform limit of 2560 chars`; cleanup verified |
| `legacy_envelope_validation` | PASS | parser accepts `{"dpapi":true,"payload":"<base64>"}` only when the decoded blob starts with the DPAPI header; rejects `dpapi:false`, invalid base64, wrong header |
| `dpapi_envelope_synthesize_roundtrip` | PASS | PowerShell `ProtectedData.Protect(CurrentUser)` on a synthetic secret produced a 262-byte DPAPI blob with header `01 00 00 00 D0 8C 9D DF 01 15 D1 11 8C 7A 00 C0 4F C2 97 EB`; same-user `Unprotect` returned the synthetic secret; JSON envelope matches `provider-secrets.json` shape (`dpapi`, `payload`) |

No real user secret, `%APPDATA%` file, or provider key was read or written. Every Credential Manager entry created by the test is deleted and verified absent.

## Decision per OS

| OS | Backend | Crate feature | Status |
| --- | --- | --- | --- |
| Windows | Windows Credential Manager (generic credentials, per-user) | `keyring = { version = "3.6.3", features = ["windows-native"] }` | **GO** (measured here) |
| macOS | Keychain | `apple-native` | Not validated on this machine; advisory until a mac spike passes |
| Linux | Secret Service (or KWallet) | `sync-secret-service` / `async-secret-service` | Not validated on this machine; advisory until a Linux spike passes |

When the OS backend is unavailable, locked, or returns `PlatformFailure` / `NoStorageAccess`, the service must fail closed: deny persistent credential save with a clear state, allow only a session-memory entry with an explicit non-persistent warning, and never fall back to a plaintext file. Unit tests use an in-memory test backend; the OS integration test prints an explicit `SKIP` notice when the backend is unavailable (never a fake pass). The spike handles that path in `unavailable()`.

## Service/account key mapping

- Service: `openagent` (one generic credential per key).
- Account: the existing logical key from `SecretStore`, e.g. `provider:<id>`, `plugin:<id>:<ENV>`, `mcp:<id>:<ENV>`.
- Value: the raw secret UTF-8 string; never log or render it. Enforce the measured size limit (accept `<= 1000` chars, reject larger before calling the backend; the platform rejects ~1500+ chars).

## Migration plan from `provider-secrets.json`

Current legacy file (read-only inspection of `crates/openagent-runtime/src/secrets.rs`): `{ "dpapi": true, "payload": "<base64 DPAPI blob>" }`, produced by PowerShell `ProtectedData.Protect(CurrentUser)`, where the blob decrypts to a JSON map of `logical key -> secret`. The plan forbids PowerShell child processes for production secrets, so production migration must not shell out.

1. **Detect**: if `provider-secrets.json` exists and a migration marker (`credentials.migration.json`: `{version, source_sha256, migrated_count, completed_at}`) is absent, start migration before any credential read.
2. **Decrypt once** inside the future credential crate using Win32 `CryptUnprotectData` (`windows` crate, `CurrentUser` scope, no `CRYPTPROTECT_LOCAL_MACHINE`), isolated in the audited security leaf crate. Do not log plaintext or DPAPI error detail containing bytes. (This spike cannot call it because `unsafe` is forbidden here; PowerShell was only a test oracle on a synthetic blob.)
3. **Validate** envelope: `dpapi == true`, base64 decodes, DPAPI blob header matches; parse decrypted JSON map. On any failure, stop and report; keep the legacy file untouched.
4. **Import**: for each `(key, value)`, write to Credential Manager under service `openagent`, account `key`; then read back every entry and compare. Track written keys.
5. **Verify**: all keys read back identical and count matches. On any mismatch/failure, delete the entries written in this run, keep `provider-secrets.json`, fail closed.
6. **Backup**: copy the original file to `provider-secrets.json.migrated.bak` (still DPAPI-encrypted) and write the migration marker **before** deleting the original.
7. **Delete**: remove `provider-secrets.json` only after verification and backup exist. Keep the encrypted backup for manual recovery; never write a plaintext backup.
8. **Rollback**: a capability-probe switch can disable Credential Manager and re-read the encrypted backup until the next successful startup; afterwards the credential service is authoritative.

## Packaging, privileges, failure modes

- No admin rights needed; Credential Manager is part of Windows (`advapi32` via `windows-sys`). No extra installer or native DLL beyond the crate.
- Entries are per-user; they do not roam unless the enterprise configures Credential Roaming. A different Windows user cannot read them.
- Windows Credential Manager is not available in some service/sandbox sessions: handle `PlatformFailure`/`NoStorageAccess` as a fail-closed state (clear error to user, session-only secret allowed with warning).
- Platform blob limit measured: 1000 chars OK, 1500 refused (`2560`-char/byte UTF-16 attribute limit). Reject oversize secrets before write.
- `keyring` 4.2.0 exists (new `keyring-core` store architecture, Rust 1.88+); this spike pinned 3.6.3, the last v1-API release. Re-evaluate 4.x when Phase 2 adopts the crate.
- On Linux, `keyring` features can pull D-Bus/OpenSSL dependencies; enable them per target only after a Linux spike validates them. Windows CI does not need them.

## Reproduce

```powershell
cd spikes/credentials
cargo test -j 1 -- --nocapture
cargo run -j 1
```

## Versions and environment

- `keyring = "3.6.3"` (resolved `3.6.3`, `windows-native` feature), `serde 1`, `serde_json 1`, `base64 0.22`, Rust 1.100.1, Windows 11 user session, non-elevated.
- Standalone workspace (`[workspace]` in `Cargo.toml`); never joined to the root workspace.
