# Shared runtime helpers and hooks (`agent.rs`)

`crates/openagent-runtime/src/agent.rs` no longer contains a separate agent turn loop (`run_agent_turn` and `AgentTurnConfig` were removed when Freehand became the sole active runtime). It provides shared HTTP/SSE helpers, model discovery, the `AgentEvent` enum, and timed lifecycle hook execution used by `freehand.rs` and `apps/desktop`.

For the active execution loop, see [`freehand.md`](freehand.md). For tool schemas and permissions, see [`tools-and-permissions.md`](tools-and-permissions.md).

## Public API

| Symbol | Role |
| --- | --- |
| `normalize_api_base(raw)` | Normalizes provider base URLs to OpenAI-compatible `/v1` or `/api/v1` endpoints. |
| `fetch_provider_models(provider_name, base_url, api_key, auth_mode)` | Calls `GET <base>/models` with a 25 s timeout and returns sorted `Vec<ModelConfig>`. |
| `AgentEvent` | Event enum sent over `Sender<AgentEvent>` to `OpenAgentShell`. |
| `parse_openai_sse_data(line)` | Extracts JSON payloads from `data:` SSE lines, ignoring blanks, comments, and `[DONE]`. |
| `run_session_start_hooks(hooks, workspace_root)` | Runs enabled `HookTrigger::OnSessionStart` shell hooks outside the turn loop. |
| `execute_hooks_with_timeout(hooks, trigger, tool_name, workspace_root, timeout)` | Runs enabled matching hooks with a wall-clock timeout and `CREATE_NO_WINDOW` on Windows. |

Crate-private helpers shared with `freehand.rs` include `build_client`, `try_apply_auth`, `retry_delay`, `sleep_with_cancel`, `is_context_overflow_error`, and `is_stream_options_error`.

## Endpoint normalization and authentication

`normalize_api_base(raw)` trims whitespace and trailing slashes:

1. Empty input defaults to `"https://openrouter.ai/api/v1"`.
2. URLs ending (case-insensitive) with `/v1`, `/api/v1`, `/openai/v1`, or `/v1beta/openai` stay unchanged.
3. URLs containing `openrouter.ai` without `/api` append `/api/v1`.
4. All other URLs append `/v1`.

`try_apply_auth` attaches provider headers before sending HTTP requests. When `base_url` contains `openrouter.ai`, it adds OpenRouter referral headers. For non-empty keys it maps `AuthHeaderMode`: `BifrostVirtualKey` (legacy serialized value only, never set by the UI) sets `x-bf-vk`, `ApiKeyHeader` sets `x-api-key`, `None` omits auth, and `Bearer` sets `Authorization: Bearer <key>` (used by the managed backend device token and direct BYOK providers).

`fetch_provider_models` calls `GET <base>/models` with a 15 s connect timeout and 25 s request timeout, truncates error bodies to 240 chars, scrubs secrets with `redact_secrets`, sorts DeepSeek models first, and then sorts by `id`.

## Timed hook execution

`execute_hooks_with_timeout()` skips disabled hooks, wrong triggers, and non-matching `matcher` patterns (`""` and `"*"` match all; otherwise substring match against `tool_name`). It runs `powershell.exe -NoProfile -Command` on Windows (with `CREATE_NO_WINDOW`) or `sh -c` on POSIX in `workspace_root`, kills the child when `timeout` expires, and captures trimmed `stdout` (falling back to `stderr`) truncated to 400 characters.

`run_session_start_hooks()` delegates to `execute_hooks_with_timeout()` with a 30 s timeout. `freehand.rs` calls `execute_hooks_with_timeout()` with a 30 s timeout for `PreToolUse`, `PostToolUse`, and `OnTurnEnd`, emitting `AgentEvent::HookExecuted`.

## Unit tests (7)

`context_overflow_error_matches_status_and_phrases`, `stream_options_error_matches_status_and_keywords`, `parse_openai_sse_data_handles_empty_comments_and_done`, `sleep_with_cancel_returns_true_when_pre_cancelled`, `sleep_with_cancel_wakes_promptly_on_cancel`, `sleep_with_cancel_returns_false_when_full_duration_elapses`, and `session_start_hooks_run_enabled_and_skip_disabled`.
