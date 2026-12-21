# Standard agent loop (`agent.rs`)

`crates/openagent-runtime/src/agent.rs` (2,051 lines) implements the active streaming agent runtime used by `openagent-desktop`. It talks to OpenRouter and OpenAI-compatible HTTP endpoints over Server-Sent Events (SSE), buffers streamed tool calls, enforces turn guardrails, blocks on user approvals, executes built-in tools, MCP tools, hooks, and bounded inline subagents, and reports state to the UI thread through `std::sync::mpsc`.

For the alternative container-backed single-tool harness in the same crate, see [`freehand.md`](freehand.md). For tool schemas and permission rules, see [`tools-and-permissions.md`](tools-and-permissions.md).

## Public API

| Symbol | Role |
| --- | --- |
| `normalize_api_base(raw)` | Normalizes user-supplied provider base URLs to OpenAI-compatible `/v1` or `/api/v1` endpoints. |
| `fetch_provider_models(provider_name, base_url, api_key, auth_mode)` | Calls `GET <base>/models` with a 25 s timeout and returns sorted `Vec<ModelConfig>`. |
| `AgentTurnConfig` | Snapshot of session, provider, guardrail, memory, skill, MCP, hook, and history state (25 fields). |
| `AgentEvent` | 12-variant event enum sent over `Sender<AgentEvent>` to `OpenAgentShell`. |
| `parse_openai_sse_data(line)` | Extracts JSON payloads from `data:` SSE lines, ignoring blanks, comments, and `[DONE]`. |
| `run_agent_turn(config, events, decisions, cancel)` | Executes the blocking multi-step SSE streaming and tool loop. |
| `run_session_start_hooks(hooks, workspace_root)` | Runs enabled `HookTrigger::OnSessionStart` shell hooks outside the turn loop. |

Crate-private helpers `build_client(timeout_secs)`, `retry_delay(attempt)`, and `apply_auth(req, api_key, auth_mode, base_url)` are shared with `freehand.rs`.

## Endpoint normalization and authentication

`normalize_api_base(raw)` trims whitespace and trailing slashes.

1. Empty input defaults to `"https://openrouter.ai/api/v1"`.
2. URLs ending (case-insensitive) with `/v1`, `/api/v1`, `/openai/v1`, or `/v1beta/openai` stay unchanged.
3. URLs containing `openrouter.ai` without `/api` append `/api/v1`.
4. All other URLs append `/v1`.

`apply_auth` attaches provider headers before sending HTTP requests.

- When `base_url` contains `openrouter.ai` (case-insensitive), it adds `HTTP-Referer: https://github.com/openagent/desktop` and `X-Title: openagent`.
- When `api_key` is missing or empty after trimming, it omits the authentication header.
- Otherwise it maps `AuthHeaderMode`: `BifrostVirtualKey` sets `x-bf-vk`, `ApiKeyHeader` sets `x-api-key`, `None` adds no auth header, and `Bearer` (or any future variant) sets `Authorization: Bearer <key>`.

`fetch_provider_models` calls `GET <base>/models` with a 15 s connect timeout and 25 s request timeout. It truncates non-2xx bodies to 240 characters, scrubs secrets with `redact_secrets`, parses `payload.data[]` (`id`, `name` defaulting to `id`, optional `context_length`), marks IDs containing `deepseek` with `is_favorite = true`, and sorts DeepSeek models first, then lexicographically by `id`.

## Request building and history replay

`build_initial_messages` builds one leading `system` message in this exact order:

1. Base `openagent` system prompt naming `config.workspace_root`, instructing the model to use `update_plan` and `spawn_subagent`, edit accurately, verify changes, and avoid fabricating file contents or output.
2. `<workspace_root>/AGENTS.md`, if readable and non-empty, truncated to 4,000 characters.
3. `config.global_memory`, if non-empty after trimming (no character cap).
4. Output of `build_active_skills_prompt(&config.skills)`, if non-empty (2,400 chars per active skill).
5. `config.system_prompt_extra`, if non-empty after trimming (no character cap).

History replay maps `MessageRole::User` to `"user"`, `Assistant` to `"assistant"`, and `System` to `"system"`. It skips messages with empty trimmed `content`. It does not replay prior `tool_calls`, tool results, or `reasoning`.

The HTTP request targets `POST <base>/chat/completions` strictly in OpenAI-compatible format. It does not implement the Anthropic Messages API or OpenAI Responses API, and it does not send `parallel_tool_calls`.

```json
{
	"model": "<config.model>",
	"messages": [],
	"stream": true,
	"tools": [],
	"tool_choice": "auto"
}
```

When `config.effort` is `EffortLevel::High`, the request body adds `"reasoning": { "effort": "high" }`. `Low` and `Medium` omit `reasoning`.

## Turn execution flow

```mermaid
flowchart TD
    Start["run_agent_turn start"] --> Clamp["Clamp max_turns 1..=60, max_retries <= 4"]
    Clamp --> Step{"Next step in 0..max_turns"}
    Step --> Cancel{"cancel flag set?"}
    Cancel -- "yes" --> DoneCancel["Emit Cancelled and Finished(ok=false)"]
    Cancel -- "no" --> Guards{"turn_timeout or max_turn_tokens hit?"}
    Guards -- "yes" --> DoneGuard["Emit guard stop and Finished(ok=false)"]
    Guards -- "no" --> Stream["POST /chat/completions with retry"]
    Stream --> Parse["Parse SSE chunks: usage, reasoning, content, tool_calls"]
    Parse --> HasTools{"tool_calls empty?"}
    HasTools -- "yes" --> EndHooks["Run OnTurnEnd hooks"]
    EndHooks --> DoneOk["Emit Completed and Finished(ok=true)"]
    HasTools -- "no" --> LoopTools["For each tool call"]
    LoopTools --> Policy{"evaluate_permission()"}
    Policy -- "Deny" --> Denied["Set ToolStatus::Denied"]
    Policy -- "Ask" --> WaitPerm["Emit PermissionNeeded, block on decisions.recv()"]
    WaitPerm -- "Deny or disconnect" --> Denied
    WaitPerm -- "Allow" --> PreHook["Run PreToolUse hooks"]
    Policy -- "Allow" --> PreHook
    PreHook --> Dispatch["Dispatch: spawn_subagent, mcp__*, or execute_tool"]
    Dispatch --> PostHook["Run PostToolUse hooks"]
    PostHook --> CheckRepeat["Check repeat and consecutive-failure guards"]
    CheckRepeat -- "tripped" --> DoneGuard
    CheckRepeat -- "ok" --> LoopTools
    LoopTools -- "all tools processed" --> Step
    Step -- "exhausted" --> DoneMax["Emit Finished(ok=true, max steps error)"]
```

### SSE chunk parsing

`parse_openai_sse_data` trims each line and returns `None` for blank lines, lines starting with `:`, non-`data:` lines, empty payloads, and `[DONE]`. Otherwise it parses JSON into `serde_json::Value`.

During streaming, the loop inspects each parsed chunk:

- `usage.total_tokens` accumulates with `saturating_add` on every chunk that carries it.
- `choices[0].delta.reasoning_content` (or `delta.reasoning`) emits `AgentExecutionState::Thinking` on first chunk and streams `AgentEvent::Reasoning`. The accumulated `reasoning_acc` buffer is discarded after the step finishes.
- `choices[0].delta.content` emits `AgentExecutionState::Streaming` on first chunk and streams `AgentEvent::Token`.
- `choices[0].delta.tool_calls[]` buffers fragments into `BTreeMap<usize, StreamedToolCall>` keyed by `index` (default `0`), overwriting `id` and appending `function.name` and `function.arguments`. Empty arguments default to `"{}"` and empty IDs receive `new_id("tc")` when re-appended to `api_messages`.

### HTTP timeouts, retries, and cancellation

- Timeouts use `connect_timeout = 15 s`. Main turns use `180 s`, model discovery uses `25 s`, and inline subagent requests use `45 s`.
- `max_retries` is capped at `4`. Transport errors, HTTP `429`, and HTTP `>= 500` trigger `AgentExecutionState::Recovering` and sleep linearly (`600 ms * attempt`, yielding `600`, `1200`, `1800`, and `2400 ms`). Other `4xx` responses fail immediately.
- HTTP error bodies are truncated to 320 characters and scrubbed with `redact_secrets`.
- `cancel: &Arc<AtomicBool>` is checked with `Ordering::Relaxed` at the start of every step, before each retry, on every SSE `read_line`, after the stream ends, and inside inline subagents. Cancellation emits `AgentExecutionState::Cancelled`, `MessageEnd { error: None }` if a message started, and `Finished { ok: false, error: Some("Generation stopped by user."), .. }`.

### Guardrails and stop conditions

| Guardrail | Config field | Check timing | Stop outcome |
| --- | --- | --- | --- |
| Max steps | `max_turns` (clamped `1..=60`) | Loop bound | Emits `Finished { ok: true, error: Some("Reached max agent steps per turn."), .. }`. |
| Turn wall timeout | `turn_timeout_secs` | Top of each step | Guard stop (`Finished { ok: false, .. }`). |
| Turn token ceiling | `max_turn_tokens` (`> 0`) | Top of each step | Guard stop when `total_tokens >= max_turn_tokens`. |
| Repeated identical call | `max_repeated_tool_calls` (`> 0`) | After each tool call | Keyed by `"{name}:{serde_json::to_string(args)}"`. Guard stop when consecutive count reaches threshold. |
| Consecutive failures | `max_consecutive_tool_failures` (`> 0`) | After each tool call | Resets to `0` on `ok`, increments on `!ok`, guard stop at threshold. |

Tool output sent to the UI in `ToolUpdate` (`record.result` and `record.error`) is truncated to 2,400 characters. The full `output_text` is returned to the model in `api_messages`.

## Tool dispatch and approval blocking

For each buffered tool call, `evaluate_permission` decides `Allow`, `Deny`, or `Ask`.

- `ToolPolicy::Deny` marks the tool `ToolStatus::Denied` with message `"Denied by user policy (Plan mode is read-only)."`.
- `ToolPolicy::Ask` emits `StateChange(ToolPendingApproval)`, `ToolUpdate` (`PendingApproval`), and `PermissionNeeded`, then blocks on `decisions.recv()`. `AllowOnce` runs once. `AllowSession` inserts `tc.name` into `session_allowed`. `AllowAlways` inserts `tc.name` into `session_allowed` and appends `risk.suggested_rule` to `new_permanent_rules`. `Deny` or channel disconnect records `ToolStatus::Denied`.

Allowed calls run `PreToolUse` hooks, dispatch in order, and then run `PostToolUse` hooks:

1. `spawn_subagent` calls `run_inline_subagent` synchronously on the worker thread.
2. Names starting with `mcp__` resolve via `resolve_mcp_target` against lowercased sanitized server and tool segments (`[a-z0-9_]` kept, everything else mapped to `_`) and invoke `config.mcp_pool` (or the default pool if `None`).
3. Everything else calls `execute_tool(&tc.name, &parsed_args, &config.workspace_root)`.

Before execution, the runtime emits `AgentExecutionState::Verifying` when the category is `ToolCallCategory::Verification`, and `AgentExecutionState::ToolExecuting` otherwise. Returned `plan` values emit `AgentEvent::PlanUpdate`, and `mutated == true` emits `AgentEvent::WorkspaceMutated`.

## Inline subagent (`run_inline_subagent`)

Despite doc comments describing parallel subagents, `run_inline_subagent` executes serially on the parent worker thread using non-streaming (`stream: false`) requests with no retries and no `reasoning` field.

| Constant / limit | Value | Derivation |
| --- | --- | --- |
| `SUBAGENT_MAX_TURNS` | `10` | `parent.max_turns.clamp(1, 10)` |
| `SUBAGENT_MAX_TOKENS` | `50_000` | `parent.max_turn_tokens.min(50_000)` (or `50_000` when parent is `0`) |
| `SUBAGENT_TIMEOUT_SECS` | `90` | `parent.turn_timeout_secs.map_or(90, |s| s.min(90))` |
| `SUBAGENT_MAX_REPEATED_CALLS` | `2` | Hardcoded |
| `SUBAGENT_MAX_CONSECUTIVE_FAILURES` | `3` | Hardcoded |
| HTTP timeout | `45 s` | Hardcoded via `build_client(45)` |
| Final summary cap | `1,200` chars | Empty summary becomes `"(no subagent response)"` |

Restrictions enforced inside `subagent_tool_definitions` and `subagent_tool_policy`:

- `spawn_subagent` is removed from tool definitions and blocked at dispatch, preventing recursion.
- MCP tools are excluded.
- `ToolPolicy::Ask` is converted to an error string stating approval prompts are not available to inline subagents.
- Parent lifecycle hooks do not fire for subagent inner tool calls.
- `SubagentUpdate` events fire at start, before and after each tool call, and on finish (`Completed`, `Failed`, or `Cancelled`).

## `AgentEvent` variants

`AgentEvent` carries 12 variants: `StateChange`, `MessageStart`, `Token`, `Reasoning`, `ToolUpdate`, `PlanUpdate`, `PermissionNeeded`, `SubagentUpdate`, `HookExecuted`, `WorkspaceMutated`, `MessageEnd`, and `Finished`. For how `OpenAgentShell::apply_agent_event` handles each variant (including ignored `HookExecuted`), see [`../desktop/shell-and-wiring.md`](../desktop/shell-and-wiring.md).

## Hook execution

`execute_hooks` runs matching enabled hooks via `powershell.exe -NoProfile -Command` on Windows or `sh -c` on POSIX in `workspace_root` with no timeout. Output is trimmed `stdout` (falling back to `stderr`) truncated to 400 characters. See [`../extensions/skills-hooks-memory.md`](../extensions/skills-hooks-memory.md) for the exact trigger matrix.

## Unit tests

`agent.rs` contains 10 unit tests covering turn guardrails (`aborts_on_repeated_identical_tool_call`, `aborts_on_consecutive_tool_failures`, `aborts_when_cumulative_token_ceiling_is_reached`, `aborts_when_turn_timeout_is_exceeded`), inline subagents (`inline_subagent_runs_bounded_multi_step_tool_loop`, `inline_subagent_respects_stall_guard`, `inline_subagent_respects_max_turns`, `inline_subagent_cannot_recursively_spawn`, `inline_subagent_respects_token_ceiling`), and `session_start_hooks_run_enabled_and_skip_disabled`.
