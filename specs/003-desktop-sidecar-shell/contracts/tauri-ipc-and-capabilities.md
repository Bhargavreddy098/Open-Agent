# Contract: Tauri v2 IPC Commands & Least-Privilege Capabilities (`apps/desktop/src-tauri`)

## 1. Typed IPC Commands

All commands return `Result<T, TypedError>` with zero `.unwrap()`, `.expect()`, or `panic!` in production paths.

### `get_sidecar_connection`
- **Arguments**: none
- **Returns on success (`Ok`)**:
  ```json
  {
    "baseUrl": "http://127.0.0.1:54321",
    "token": "<64-hex-char-session-token>"
  }
  ```
- **Returns on error (`Err(TypedError)`)**:
  - `NotRunning` / `StartupFailed` / `HealthCheckFailed` / `RestartFailed` / `LockPoisoned` with `message`.

### `get_sidecar_status`
- **Arguments**: none
- **Returns (`Ok(SidecarStatus)`)**:
  ```json
  {
    "state": "running",
    "port": 54321,
    "restartCount": 0,
    "lastError": null
  }
  ```
  (`state` is `"starting" | "running" | "restarting" | "stopped" | "error"`).

### `restart_sidecar`
- **Arguments**: none
- **Behavior**: Serializes via async mutex, terminates existing child cleanly, generates a fresh CSPRNG `OPENAGENT_SIDECAR_TOKEN`, spawns new sidecar, verifies stdout `ready` handshake + authenticated `/health`, resets `restartCount` to `0` on healthy startup, updates managed state, and returns updated `SidecarConnection`:
  ```json
  {
    "baseUrl": "http://127.0.0.1:54999",
    "token": "<newly-rotated-64-hex-char-token>"
  }
  ```

## 2. Least-Privilege Capabilities (`capabilities/default.json`)

- `windows`: `["main"]`
- `permissions`: `["core:default"]`
- **Explicitly Excluded**: No `shell:*`, no `fs:*`, no `http:*`, no `process:*` permissions exposed to the WebView.
