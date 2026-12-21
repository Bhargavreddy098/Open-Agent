# Persistence, secrets, context, and git (`openagent-runtime`)

Reference for the four supporting modules inside `crates/openagent-runtime/src/`: `store.rs` (205 lines), `secrets.rs` (254 lines), `context.rs` (143 lines), and `git.rs` (311 lines).

## Local store (`store.rs`)

`LocalStore` persists non-secret workspace state to a single JSON file (`store.json`).

### Paths and IDs

- `default_data_dir()` checks `APPDATA` on Windows (`%APPDATA%\openagent`), then `HOME` (`$HOME/.openagent`), then falls back to relative `.openagent`. It does not check `USERPROFILE`, unlike `skills.rs`.
- `now_ms()` returns Unix epoch milliseconds from `SystemTime::now()` (returns `0` on clock error, `u64::MAX` on overflow).
- `new_id(prefix)` formats `"{prefix}_{epoch_ms}_{seq}"` using a relaxed `AtomicU64` counter (`ID_COUNTER`).

### `PersistedData` schema (`camelCase` JSON)

All fields use `#[serde(default)]`. Raw API keys are never stored here.

`settings` (`AppSettings`), `workspaces`, `sessions`, `messages` (`BTreeMap<String, Vec<ChatMessage>>`), `providers` (`ProviderConnection` metadata only), `models`, `allowRules`, `usage` (`UsageSummary`), `mcpServers`, `disabledSkills`, `activeSkills`, `hooks`, `checkpoints`, `automations`.

### Write behavior and limits

- `LocalStore::open` creates the parent directory and reads `store.json`, silently falling back to `PersistedData::default()` if the file is missing, unreadable, or invalid JSON.
- `save()` serializes pretty JSON to `store.json.tmp` and renames it over `store.json`. It does not call `fsync` or hold a lock file.
- `set_messages`, `delete_session`, and `add_checkpoint` call `let _ = self.save()`, ignoring write errors.
- `add_checkpoint` inserts at index `0` (newest first) and retains at most **25** checkpoints per session.
- `LocalStore::delete_session` is implemented and removes the session, its messages, and its checkpoints, though it currently has no callers in `apps/` or `features/`.

## Secret storage and redaction (`secrets.rs`)

`SecretStore` persists provider API keys in `provider-secrets.json` inside `data_dir` using envelope `{ "dpapi": true, "payload": "<base64>" }`.

### Platform behavior

| Platform | Encryption backend | Persistence behavior |
| --- | --- | --- |
| Windows | `powershell.exe -NoProfile -NonInteractive` invoking `System.Security.Cryptography.ProtectedData` (`DataProtectionScope::CurrentUser`, no entropy) | Plaintext and ciphertext pass over stdin/stdout (zero `unsafe`). Writes `provider-secrets.tmp` then renames. No PowerShell timeout. |
| Non-Windows | None (`dpapi_available = false`) | `set_key` and `remove_key` keep keys in memory only and return an error explaining DPAPI is unavailable. |

`reload()` silently ignores non-DPAPI envelopes (`dpapi: false`) and I/O or JSON errors.

### Environment variable fallbacks

When `get_key(provider_id, base_url)` finds no non-empty stored key, `env_fallback_for_url` matches `base_url` (case-insensitive substring) and returns the first non-empty trimmed environment variable:

| `base_url` contains | Env var lookup order |
| --- | --- |
| `openrouter.ai` | `OPENROUTER_API_KEY` |
| `deepseek.com` | `DEEPSEEK_API_KEY`, `OPENROUTER_API_KEY` |
| `openai.com` | `OPENAI_API_KEY` |
| Any other host | `BIFROST_VIRTUAL_KEY`, `OPENROUTER_API_KEY`, `OPENAI_API_KEY` |

### Masking, redaction, and caveats

- `mask_secret(key)` returns `""` when empty after trim, `"••••••••"` (8 bullets) when length `<= 10`, or `<first 6>••••••<last 4>`.
- `redact_secrets(text)` scans prefixes `["sk-or-v1-", "sk-or-", "sk-bf-", "sk-"]` followed by contiguous ASCII alphanumeric, `-`, or `_` characters and replaces matches of length `>= 8` with `"[REDACTED]"`.
  - Edge case: if a prefix match is followed by fewer than 8 key characters (for example `"sk-test "`), the loop executes `break`, stopping further scans for that prefix in the same string.
  - Non-`sk-` formats (such as Bearer JWTs) are not redacted.
- `SecretStore` derives `#[derive(Debug)]`, so formatting a `SecretStore` value with `{:?}` prints raw `keys`.

## Context metrics and compaction (`context.rs`)

- `estimate_tokens(text)` uses `(text.chars().count() as u64).div_ceil(4)` (roughly 4 chars per token).
- `compute_context_metrics(system_prompt, memory_and_skills, messages, limit_tokens)` returns:
  - `system_tokens`: `estimate_tokens(system_prompt) + 1_400` (fixed tool-schema estimate).
  - `memory_tokens`: `estimate_tokens(memory_and_skills)`.
  - `message_tokens`: sum of `content` and `reasoning` estimates across messages.
  - `tool_tokens`: sum of `tc.result` and `tc.error` estimates (arguments are not counted).
  - `limit_tokens`: `limit_tokens.max(8_192)`.
- `compact_messages(session_id, messages, keep_recent)` is a no-op when `messages.len() <= keep_recent + 1`. Otherwise it summarizes older messages into one `MessageRole::System` message (`## Compacted Conversation Summary`) using each message's first line (truncated to 160 chars) plus compacted tool count, and keeps the last `keep_recent` messages verbatim. `OpenAgentShell::compact_active_context` passes `keep_recent = 4`.

## Git operations (`git.rs`)

All 12 public functions shell out to `git` via `std::process::Command::new("git").current_dir(root)` with no timeouts and no diff size truncation.

| Function | Git command / behavior |
| --- | --- |
| `read_git_status_full(root)` | Runs `git status --short --branch`, parses branch/ahead/behind and file codes (`line[..2]`, `line[3..]`), merges unstaged `git diff --numstat`, adds `head_short_sha`, `list_worktrees`, and `recent_commits(root, 15)`. |
| `read_git_inspector_snapshot(root)` | Checks repo via `git status --short --branch`, then calls `read_git_status_full` (running `git status` twice), truncates commits to **12**, and populates `diff` with `read_git_diff(root, false)` (unstaged only). |
| `head_short_sha(root)` | `git rev-parse --short HEAD`. |
| `read_git_diff(root, staged)` | `git diff --cached --no-color` when `staged`, else `git diff --no-color`. |
| `stage_file(root, rel_path)` | `git add -- <rel_path>`. |
| `stage_all(root)` | `git add -A`. |
| `unstage_file(root, rel_path)` | `git reset HEAD -- <rel_path>`. |
| `commit_changes(root, message)` | Rejects blank messages; runs `git commit -m <trimmed>`. |
| `list_worktrees(root)` | Parses `git worktree list --porcelain` (HEAD truncated to 8 chars, strips `refs/heads/`). Note: on Windows, `root.canonicalize()` produces a `\\?\` prefix that may not match Git's `C:/...` path when computing `is_current`. |
| `add_worktree(root, branch, target)` | Rejects blank branch; runs `git worktree add -b <clean_branch> <path>`. |
| `remove_worktree(root, target)` | `git worktree remove <target>`. |
| `recent_commits(root, limit)` | `git log -n{limit} --pretty=format:%h\t%s\t%an\t%cr`. |

Functions currently unused outside `git.rs` by `apps/` or `features/`: `remove_worktree`, `stage_file`, and `unstage_file`.

## Unit tests

- `crates/openagent-runtime/src/context.rs`: `compacts_older_messages_and_keeps_recent`.
- `crates/openagent-runtime/src/lib.rs`: `masks_and_redacts_api_keys`.
- `store.rs`, `secrets.rs`, and `git.rs` have no inline unit tests.
