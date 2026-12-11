# Contract: Rust Keychain Vault Bridge & Safe Browser IPC (`apps/desktop/src-tauri`)

## 1. Internal Authenticated Vault HTTP Bridge (`127.0.0.1:0`)

Managed solely by the Rust desktop shell and exposed exclusively to the Bun sidecar via per-session environment variables (never exposed to the React WebView or persisted to disk):

- `OPENAGENT_VAULT_URL`: `http://127.0.0.1:<vault_port>`
- `OPENAGENT_VAULT_TOKEN`: 64-char hex CSPRNG bearer secret rotated cleanly on every sidecar spawn/restart (or per vault boot bound strictly to that session).
- **Security**: Every vault HTTP request requires `Authorization: Bearer <OPENAGENT_VAULT_TOKEN>` verified in constant time; missing/invalid auth returns `401 Unauthorized` (`{"error":{"code":"UNAUTHORIZED","message":"..."}}`).

### Endpoints

- `GET /secrets/:providerId`
  - Reads JSON `VaultSecretPayload` from `SecretStore` (`service = "dev.openagent.desktop"`, `account = "provider:<providerId>"`).
  - Returns `200 OK` with `{ "secret": VaultSecretPayload | null }`.
  - Validates `providerId` strictly matches `^[a-z0-9][a-z0-9._-]{0,63}$` (`400 Bad Request` otherwise).
- `PUT /secrets/:providerId`
  - Validates JSON body (`VaultSecretPayload`) and writes serialized secret JSON to `SecretStore`.
  - Returns `200 OK` `{ "stored": true }`.
- `DELETE /secrets/:providerId`
  - Deletes secret entry from `SecretStore` (idempotent if already absent).
  - Returns `200 OK` `{ "deleted": true }`.

## 2. Safe Tauri v2 IPC Commands (`commands.rs`)

All IPC commands return `Result<T, TypedError>` with zero `.unwrap()`, `.expect()`, or `panic!` in production paths. Zero Tauri IPC commands ever read, return, or accept raw provider secrets.

### `open_external_url`
- **Arguments**: `{ url: String }`
- **Validation**:
  1. Trimmed length `1..=2048`.
  2. Must start with `"https://"` (case-insensitive prefix normalized; strictly rejects ALL `http://` including `http://127.0.0.1`, plus `file://`, `javascript:`, `data:`, and custom URI schemes — whereas sidecar server-side HTTP exchanges accept loopback `http://127.0.0.1`/`http://localhost` exclusively for deterministic offline tests).
  3. Host segment after `"https://"` up to `/`, `?`, `#`, or `:` must be non-empty and contain valid hostname characters.
  4. Must contain NO ASCII control chars (`\r`, `\n`, `\0`), whitespace, quotes, or shell metacharacters (`&`, `|`, `;`, `$`, `<`, `>`, `` ` ``, `\`).
- **Behavior**: Invokes `ExternalUrlOpener` (`rundll32.exe url.dll,FileProtocolHandler` on Windows without `cmd.exe`, `open` on macOS, `xdg-open` on Linux) and returns `Ok(())`.
- **Errors**: `TypedError { code: InvalidExternalUrl | BrowserOpenFailed, message }`.

## 3. Capabilities (`capabilities/default.json`)

- Retains Feature 03's least-privilege policy (`windows: ["main"]`, `permissions: ["core:default"]`).
- Zero `shell:*`, `fs:*`, or `http:*` plugin permissions added to the WebView.
