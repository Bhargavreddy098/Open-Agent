# Persistence, secrets, context, and git (`openagent-runtime`)

Reference for five supporting modules inside `crates/openagent-runtime/src/`: `store.rs`, `trust.rs`, `secrets.rs`, `context.rs`, and `git.rs`.

## Local store (`store.rs`)

`LocalStore` persists non-secret workspace state to `<data_dir>/store.json` (`%APPDATA%\openagent` on Windows, `$HOME/.openagent` on POSIX, fallback `.openagent`).

### `PersistedData` schema (`camelCase` JSON)

All fields use `#[serde(default)]`. Raw API keys and plugin tokens are never stored here.

`settings`, `workspaces`, `sessions`, `messages`, `providers` (masked metadata only), `models`, `allowRules`, `usage`, `mcpServers`, `disabledSkills`, `activeSkills`, `hooks`, `installedPlugins`, `pluginPermissions`, `checkpoints`, `automations`, and `workspaceTrust` (normalized absolute workspace path → trust record).

### Integrity and recovery

- `atomic_write_file(path, bytes)` writes to a unique PID/counter temp file, calls `sync_all()`, renames into place, and deletes temp files on error.
- `LocalStore::open()` backs up unreadable or corrupt `store.json` files to `store.corrupt.<unix_ts>.json` and records warnings in `startup_warnings()`.
- `validate_session_id()` rejects empty values, leading/trailing dots or whitespace, `..`, separators, `:`, and control characters.
- `freehand_session_dir()` validates containment and rejects symlinks.
- `delete_session()` / `delete_session_with_files()` deletes the session, messages, checkpoints, and contained `<data_dir>/freehand/<session_id>/` directory.
- `add_checkpoint()` retains at most **25** checkpoints per session.
- `reconcile_on_startup()` transitions active sessions to `Interrupted`, cancels active subagents, syncs legacy token/cost fields, and reports orphaned Freehand directories without deleting them.

## Workspace trust store (`trust.rs`)

Trust records persist inside `store.json` as `workspaceTrust`, a map from the normalized absolute workspace path to a `WorkspaceTrust` record (`level`, `grantedAtMs`, optional `note`; never secrets). The module knows nothing about sandboxes: the pure policy resolver maps a record to an effective ceiling, and `LocalStore::save()` is the only way mutations reach disk.

### Keys and matching

- Every path is validated through `WorkspaceRoot::new()`: relative paths, `..` components, and bare filesystem roots (`C:\`, `/`) are rejected with an error.
- Records are stored under the normalized absolute path string; intermediate `.` components are removed.
- On Windows (`std::env::consts::OS == "windows"`) keys match ASCII case-insensitively, because the Windows filesystem is case-insensitive; elsewhere matching is exact.
- A missing record means untrusted; lookups never invent trust. Corrupted entries fail closed: a value that fails to deserialize fails the whole store parse (backup + empty state via `LocalStore::open()`), and unaddressable keys can never be matched by the validating API.

### API (free functions over `PersistedData`, no IO)

- `normalize_key(path)` → the normalized key string.
- `lookup(data, path)` → `Option<&WorkspaceTrust>`; `None` means never recorded.
- `trust_level(data, path)` → `TrustLevel`, defaulting to `Untrusted`.
- `set_trusted(data, path, note)` → records trust at `now_ms()`; an existing record is updated in place (Windows: matched case-insensitively) without duplicating the key.
- `set_untrusted(data, path)` → stores an explicit untrusted record.
- `clear(data, path)` → removes the record (Windows: matched case-insensitively) and returns it; later lookups fall back to `Untrusted`.
- `records(data)` → all stored records keyed by normalized path.

All operations error on invalid paths instead of guessing. Callers own persistence: after a mutation, call `LocalStore::save()`.

## Secret storage and redaction (`secrets.rs`)

`SecretStore` persists secrets in the operating system keychain through `keyring` 3.6.3 (Windows Credential Manager, macOS Keychain, Linux Secret Service; per-OS features in `crates/openagent-runtime/Cargo.toml`). No PowerShell child process is ever spawned for secrets.

- **Probe on open:** `open(data_dir)` probes the keychain once (`reload()`); a successful probe with no index entry still counts as available (`is_keychain_active()`), while a locked or absent keychain sets the store to session-only memory and `storage_warning()` explains that credentials will not persist after exit. Every `set_*` save returns an explicit error in session-only mode; nothing is written in plaintext as a fallback.
- **Index entry:** an `__openagent_index__` account lists the scoped account names; each secret is one keychain entry under service `openagent`. `reload()` re-registers loaded values with the redaction registry.
- **Legacy DPAPI file:** a pre-existing `<data_dir>/provider-secrets.json` is detected (`legacy_dpapi_present`) and left untouched. There is no automatic import yet, and no PowerShell decryption path; `storage_warning()` tells the user to re-enter those keys so they are stored in the OS keychain.
- **`Debug` safety:** Custom `fmt::Debug` prints `path`, `service`, `key_count`, `persisted_key_count`, `keychain_state`, and `legacy_dpapi_present` only (never raw secret values).
- **Unvalidated platforms:** the Phase 0.3 credential spike validated Windows Credential Manager only; macOS Keychain and Linux Secret Service behavior is unverified on this machine, so an unavailable backend fails closed to session-only memory.

### Scoped credentials

- Provider keys use `set_key`, `get_key`, `remove_key`, `has_key`, and `masked_key` with host-based env var fallbacks (`OPENROUTER_API_KEY`, `DEEPSEEK_API_KEY`, `OPENAI_API_KEY`, `BIFROST_VIRTUAL_KEY`).
- Plugin and MCP credentials use `scoped_secret_key(scope, owner_id, env_var)` (`plugin:<id>:<ENV>` or `mcp:<id>:<ENV>`) via `set_scoped_secret`, `get_scoped_secret`, `get_scoped_secret_or_env`, `remove_scoped_secret`, `remove_all_scoped_secrets`, `has_scoped_secret_or_env`, `masked_scoped_secret`, and `list_scoped_keys`.
- `secret_snapshot()` returns a cloned map for immutable cross-thread resolution in MCP probes and Freehand turns.

### Redaction

- `mask_secret()` returns `""` when blank, 8 bullets when length `<= 10`, or `<first 6>••••••<last 4>`.
- `redact_secrets()` advances a cursor past short matches (fixing the earlier early-break bug) across prefixes `sk-or-v1-`, `sk-or-`, `sk-bf-`, `sk-ant-`, `sk-`, `github_pat_`, `ghp_`, `gho_`, `ghu_`, `ghs_`, `ghr_`, `glpat-`, `figd_`, `xoxb-`, `xoxp-`, `ntn_`, `lin_api_`, `tvly-`, and `AIza`, plus case-insensitive `Bearer ` tokens via byte-window scanning.
- `redact_with_values()` and `SecretStore::redact_known_secrets()` also scrub exact vault values (`>= 6` chars, longest first).

## Context metrics and compaction (`context.rs`)

- `estimate_tokens(text)` approximates tokens as `(chars).div_ceil(4)`.
- `compute_context_metrics()` and `compute_freehand_context_metrics()` compute system, memory/skills, message, and tool token counts (preferring provider-reported totals when available). `OpenAgentShell::active_context_metrics()` passes the serialized output of `build_extension_tool_definitions()` so dynamic MCP and `load_skill` schemas are included.
- `compact_messages()` summarizes older chat messages while keeping recent messages verbatim. `compact_transcript()` produces an 11-section compacted Freehand transcript without splitting tool-call pairs.

## Git operations (`git.rs`)

All 12 public functions shell out to `git` via `std::process::Command::new("git").current_dir(root)`: `read_git_status_full`, `read_git_inspector_snapshot`, `head_short_sha`, `read_git_diff`, `stage_file`, `stage_all`, `unstage_file`, `commit_changes`, `list_worktrees`, `add_worktree`, `remove_worktree`, and `recent_commits`.

## Automated tests

- `store.rs`: covers legacy store compatibility (`legacy_store_without_extension_fields_deserializes_and_roundtrips`, `legacy_store_without_workspace_trust_loads_empty`), atomic writes, corrupt-store backup (`corrupt_workspace_trust_entry_fails_closed`), path validation, workspace-trust round-trips through `save()`/`open()` (`workspace_trust_round_trips_through_local_store`), and startup reconciliation.
- `trust.rs`: covers key normalization rejections (relative, `..`, bare roots), trusted/untrusted/clear semantics with `now_ms` recording, corrupted-entry fail-closed behavior, and Windows case-insensitive key matching (`windows_keys_match_case_insensitively`, skipped with a notice on non-Windows hosts).
- `instructions.rs`: covers bundle assembly determinism, persistence in `PersistedData::instruction_bundles` (round-trip, legacy empty load, tampered stored bundle fails closed with a startup warning), memory changes creating a new bundle version without touching the transcript, v1 -> v2 migration extracting trusted system entries and recording tampered ones, request compilation after transcript tampering, untrusted workspace guidance labeling, and conversation role validation.
- `workspace_fs.rs`: covers relative-path hazard rejection (empty, NUL, absolute, UNC, drive prefix, `.`/`..`, Windows-invalid names, reserved device names), symlink and junction escapes, hard-link write behavior, case variants and path injection, atomic version-checked writes leaving no temp files, and a swap-after-check race; platform-dependent fixtures skip with an explicit notice instead of a fake pass.
- `secrets.rs`: covers redacted `Debug`, short-prefix scanning, multi-vendor/Bearer patterns, exact-value scrubbing, session-only fallback with an explicit save error, and keychain round-trips when a keychain is available.
- `context.rs`: covers compaction, tool-pair preservation, Freehand metrics, and the 11-section summary.
- `git.rs`: no inline unit tests.
