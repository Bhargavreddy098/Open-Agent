# Pinned Microsoft Freehand source inventory

Source: `third_party/freehand`, git submodule commit `67a968330f376e5b3791e2778caf27cd908c5781`, package `freehand-ai 0.1.5`, MIT. This inventory is read from the pinned tree. Counts come from `wc -l` and `grep -c "^def test_"` on the submodule.

Product note (2026-12-17): upstream Freehand has no Chat mode, Agent mode or harness selector. It is a single agent loop with one `bash` tool and model-managed context. OpenAgent adopts it as the sole internal production harness for every prompt. Model providers and sign-in are replaced by Bifrost and OpenAgent provider connections; interactive terminal, browser and Electron interfaces are replaced by the native GPUI desktop.

## 1. Size and test base

| Measure | Value |
| --- | --- |
| Python source under `src/freehand` | 22,141 lines across 46 `.py` files (including `integrations/harbor.py` and `runtime/*`), plus `web/` assets |
| Test files | 153 `tests/test_*.py` files |
| Test functions | 1,411 (`def test_` / `async def test_`) |
| Runtime package constraint | `runtime/` is stdlib only and Python 3.9 compatible; top-level package requires Python 3.10+ |
| Dependencies | `prompt_toolkit>=3.0.43`, `rich>=13.7`, `anthropic>=1.13,<2`; extras `copilot` (`microsoft-copilot-sdk==2.0.6`), `vertex` (`google-auth[requests]`), `dev` (`pytest`, `pyflakes`) |

## 2. Module inventory

### 2.1 Agent runtime (`src/freehand/runtime/`)

| Module | Lines | Responsibility and key symbols | Tests |
| --- | --- | --- | --- |
| `agent.py` | 1,909 | `Agent` class is the whole loop. `DEFAULT_CONFIG` and `_doc` describe every setting. `tool_specs()` returns one tool, `bash`, with required `description` and optional `timeout_s`. Turn loop in `run_turn()`: cancel check, `load_transcript_if_edited()`, queued message delivery (`take_pending`), optional `compact_context()`, progress reminder, `call_model()`, refusal handling, tool execution (`tool_bash`), transcript save, status line. Crash and error handling covers model effort validation errors, overflow compaction, transcript-edit rejection restore from `transcript.last_good.json`, `UNPAIRED` tool-pair repair, image rejection image strip, retry backoff. Other symbols: `cancel`, `interrupted`, `submit`, `queue_message`, `unqueue`, `steered`, `switch_api`, `save_transcript`, `load_transcript_if_edited`, `repair_tool_pairs`, `append_note`, `flush_notes`, `account`, `status_line`, `handle_refusal`, `_send_request`, `_backoff`, `_gave_up`, `failure_text`, `truncate_middle`, `strip_image_parts`, `strip_reasoning_items`, `image_part`, `estimate_tokens`, pricing helpers `_per_million`, `cached_pricing`, `base_model`. | `test_runtime.py`, `test_retry.py`, `test_empty_replies.py`, `test_stream_stall.py`, `test_failures.py`, `test_upstream_faults.py`, `test_hardening.py`, `test_context_window.py`, `test_steering.py`, `test_queue_withdrawal.py`, `test_image_recovery.py`, `test_image_storage.py`, `test_anthropic_images.py`, `test_service_tier.py`, `test_model_efforts.py`, `test_tool_descriptions.py`, `test_progress_updates.py`, `test_progress_settings.py`, `test_saved_model_lists.py`, `test_skill_disable_model_invocation.py` |
| `providers.py` | 1,924 | Provider transports and transcript formats. Constants `RESPONSES = "openai-responses"`, `ANTHROPIC = "anthropic"`, `CHAT = "openai-chat"`. Classes `Responses`, `Chat`, `Anthropic`, `Copilot(Chat)`. Stream helpers `_StallWatch`, `_TrackedNetStream`, `_SocketTracker`, error types `StreamFailure`, `StreamInterrupted`, `StreamStalled`, `HTTPStatusError`. Handles retries, reconnect, `Retry-After`, SSE and websocket transports (`wsclient.py`). | `test_providers.py`, `test_provider_conformance.py`, `test_provider_http.py`, `test_stop_under_lock.py`, `test_ws_proxy_ipv6.py`, `test_fake_servers.py` |
| `auth.py` | 522 | Credentials: ChatGPT sign-in, API key storage, Google/Vertex token, Copilot sign-in, service presets. | `test_auth.py`, `test_key_stays_with_its_service.py`, `test_signin_refresh_during_discovery.py` |
| `compaction.py` | 261 | Opt-in rolling summaries adapted from pi-mono. `DEFAULTS`, `validate`, `settings`, `threshold`, `usage_checkpoint`, `prepare`, `serialize`, `prompt`, `overflow`. Native recent messages stay intact; tool pairs preserved. | `test_compaction.py`, `test_context_window.py` |
| `calltrace.py` | 182 | Lossless request and response trace outside model-readable folders. `Trace`, `Reader`, blob dedupe by sha256, cache point marking. | `test_calltrace.py` |
| `progress.py` | 52 | Opt-in progress reminder text and `Reminder`. Rides existing requests. | `test_progress_updates.py` |
| `shellenv.py` | 43 | Subprocess environment policy (`inherit` modes `all`, `core`, `none`, excludes, include only, set). | `test_hardening.py` |
| `copilot.py` | 211 | One-turn adapter to the official Copilot SDK (`copilot_bridge.py`, 321 lines). | `test_copilot.py`, `test_copilot_sdk_contract.py` |

### 2.2 Top-level modules

| Module | Lines | Responsibility and key symbols | Tests |
| --- | --- | --- | --- |
| `acp.py` | 459 | ACP v1 server over newline JSON-RPC. `Server.dispatch` supports only `initialize`, `session/new`, `session/load`, `session/prompt`, `session/cancel`. `content()` parses text, image and resource blocks. `Session.update` emits `session/update` with `agent_message_chunk`, `agent_thought_chunk`, `user_message_chunk`, `tool_call`, `tool_call_update`. `run(overrides)`. No method for model switch, steering, usage events, approvals or tool bridge configuration. | `test_acp.py`, `test_acp_mcp.py`, `acp_sdk_smoke.py` |
| `acp_mcp.py` | 336 | Client-supplied MCP servers with lifetime-bound private connections, socket broker, process groups per server. `validate`, `Broker`, `Slot`, `Remote`. | `test_acp_mcp.py`, `test_mcp_persistent_crash.py` |
| `session.py` | 1,092 | Session directories, settings (`read_settings`, `load_settings`, `write_settings`), named connections, model catalog sync (`refresh_models`, `sync_catalog`, `models_stale`, `context_window`, `model_metadata`), session lifecycle (`create`, `fork`, `trash`, `find`, `all_sessions`, `for_cwd`, `info`), titles (`set_title`, `auto_title`, `clean_title`), trust (`trust`, `set_trust`), project files (`AGENTS.md` discovery), environment block, skills (`skill_dirs`, `skills`, `front_matter`), first-message context (`context_block`), export markdown. | `test_sessions` paths inside `test_server.py`, `test_session_title_fallback.py`, `test_invalid_session_metadata.py`, `test_rewind_preview.py`, `test_snapshot_repositories.py`, `test_worktree_files.py` |
| `snapshots.py` | 610 | Per-turn working directory snapshots in a private git repo under `~/.freehand/snapshots/`. `Snapshots.checkpoint`, `finish`, `plan`, `diff`, `changes_since`, `undo`, `preview_restore_to`, `restore_to`, `restore_paths`, `restore`, `SnapshotConflict` for overlapping edits. Never writes to the project repository. | `test_snapshots.py`, `test_snapshot_stale_lock.py`, `test_snapshot_repository_api.py`, `test_snapshot_repository_terminal.py`, `test_rewind_preview.py` |
| `server.py` | 1,289 | Loopback HTTP server for `freehand web` and the desktop app, SSE per session, token and path-scoped tickets, Host and Origin checks. `Hub` exposes sessions, projects, settings, credentials, search, files, commands, trust, MCP, login, logout, provider, models, archived, workbench. | `test_server.py`, `test_web_*.py` (about 45 files), `test_transport.py` |
| `control.py` | 1,146 | `Controller` drives one session outside the terminal: event journal, `history()`, `replay_after`, `state`, `send` with steer mode, `unqueue`, `work`, `turn`, `interrupt`, `shell`, `changes`, `undo`, `revert_files`, `apply_pending`, suggestions. | `test_web_*.py`, `test_queue_withdrawal.py`, `test_rewind_preview.py` |
| `cli.py` | 1,372 | Commands: `login`, `logout`, `status`, `models`, `sessions`, `trace`, `skills`, `mcp` (`list`, `add`, `remove`, `tools`, `call`), `acp`, `web`, `stats`, `doctor`, `gc`, `update`, `check`, plus headless prompt mode and trust prompt. | `test_setup.py`, `test_ci.py`, `test_packaging.py`, `test_release_*.py` |
| `tui.py` | 1,777 | Terminal interface: prompt toolkit input, command menu, file completion, footer status, context meter animation, details panels. | `test_tui.py`, `test_tui_audit.py`, `test_tui_details.py`, `test_tui_fixes.py`, `test_interactive.py`, `test_ux_matrix.py` |
| `ui.py` | 3,375 | CLI rendering helpers. | `test_brand_assets.py`, `test_fullscreen.py`, `test_wrap.py` |
| `inputs.py` | 294 | Image path detection (`find_images`, clipboard image), `!command` shell, file index and completion, project history. | `test_inputs.py`, `test_web_attachments.py`, `test_web_images.py` |
| `usercommands.py` | 106 | Markdown slash commands in `~/.freehand/commands` and trusted project `.freehand/commands`, plus built-ins `/init`, `/review`, `$ARGUMENTS` expansion. | `test_usercommands.py` |
| `mcp.py` | 526 | MCP client over stdio and streamable HTTP, persistent daemon per server with socket path, environment expansion, `tools`, `call`. The model reaches MCP by running the `freehand mcp` `tools` or `call` subcommand through bash, so no MCP schema sits in context. | `test_mcp.py`, `test_mcp_closed_stdout.py`, `test_mcp_pagination.py`, `test_mcp_socket_paths.py`, `test_mcp_sse_completion.py`, `test_mcp_stdout_json.py` |
| `hooks.py` | 113 | `pre_bash`, `post_bash`, `post_turn` hooks configured only in `~/.freehand/config.json`. Blocking `pre_bash` can deny with a reason. | `test_hardening.py` |
| `gitflow.py` | 230 | Human-started Git actions: branch and PR summary, quick action (commit all, push, create PR), worktree creation, merge back, PR URL. Nothing runs for the model. | `test_gitflow.py`, `test_git_compare_urls.py`, `test_worktree_files.py` |
| `terminals.py`, `terminal_child.py`, `terminal_theme.py` | 248 | User-operated PTY sessions (separate from agent bash), theme colors. | `test_terminal.py`, `test_terminal_safety.py`, `test_terminal_startup_cleanup.py`, `test_terminal_theme.py` |
| `workbench.py` | 774 | Files, Git, terminals, previews, scripts, MCP and advanced settings management for the human UI. `Workbench.get/post` dispatch actions. | `test_workbench.py`, `test_web_workbench.py`, `test_web_files.py`, `test_web_file_review.py`, `test_web_preview.py` |
| `workbench_state.py` | 89 | Human UI state in SQLite (`folded`, `next`, `theme`, `sidebar`, `drawer`, `codeWrap`, `wide`, `noside`). Never part of model context. | `test_web_storage.py` |
| `html_preview.py` | 106 | Read-only HTML preview on a separate loopback origin. | `test_html_preview.py`, `test_web_preview.py` |
| `daemon.py` | 170 | Keeps the web server running across desktop app restarts through `~/.freehand/web.json`. | `test_daemon.py`, `test_desktop_service.py` test files |
| `export.py` | 375 | Journal to timeline and HTML or Markdown export, image storage, bash output rendering. | `test_interrupted_markdown_export.py`, `test_web_usage.py` |
| `stats.py` | 150 | Token totals for Freehand sessions and for Codex and Claude Code local logs, per period and per model. | `test_meter.py` (display), `cli stats` paths |
| `meter.py` | 333 | Terminal context bar and edit animation. UI only. | `test_meter.py`, `test_web_usage.py` |
| `limits.py` | 190 | Plan usage windows for Codex and ChatGPT sign-in services. | `test_web_daily.py` |
| `suggestions.py` | 155 | Optional next-message prediction in a background thread, stored outside the transcript. | `test_next_question.py`, `test_web_suggestions.py` |
| `connections.py` | 386 | Named human-managed model connections, credential mapping, saved model lists, model picker data, discovery error mapping. | `test_connections.py`, `test_connection_checks.py`, `test_web_connection_checks.py`, `test_models_by_connection.py`, `test_model_discovery.py` |
| `modelmetadata.py`, `modelicons.py` | 328 | Offline model capability tables, effort levels from bundled `model-metadata.json`, model icon SVGs from `model-icons.json`. | `test_model_metadata.py`, `test_model_icons.py`, `test_web_model_metadata.py` |
| `brand.py`, `style.py` | 235 | Brand assets and terminal style. | `test_brand_assets.py` |
| `html_preview.py`, `web/` | n/a | Browser UI: `web/index.html`, `app.js`, `state.js`, `workbench.js`, `terminal.js`, `timeline.js`, `panels.js`, `md.js`, `suggestions.js`, `splash.js`, CSS and assets. | `browser_ui.py`, `test_web_e2e*.py`, `test_web_ui.py`, `test_web_layout.py`, `test_web_feel.py`, `test_web_polish.py`, `test_web_composer.py`, `test_web_model_picker*.py` |
| `integrations/harbor.py` | 232 | Harbor benchmark environment adapter around the CLI. | n/a in unit suite |
| `desktop/` | n/a | Electron desktop application (build scripts, service, updates, notices). | `test_desktop_*.py`, `desktop_*.js` |

## 3. Configuration surface (`DEFAULT_CONFIG` and settings)

Agent `config.json` keys from `runtime/agent.py`:

- Identity and transport: `model`, `api_base`, `provider` (`openai-responses`, `anthropic`, `openai-chat`), `api_key_env`, `auth` (`auto`, `chatgpt`, `api_key`, `google`, `none`), `accounts`, `gateway`.
- Request shaping: `stream`, `prompt_cache_key`, `reasoning_effort`, `reasoning_summary`, `service_tier`, `max_output_tokens`, `parallel_tool_calls`, `keep_reasoning_items`, `send_reasoning`, `request_extra`.
- Turn and context: `progress_updates`, `compaction` (object validated by `runtime/compaction.py`), `workdir`, `status_line`, `max_turns`, `max_cost_usd`, `context_window`, `pricing_per_token`.
- Bash and output: `bash_timeout_s`, `tool_output_max_chars`, `image_max_bytes`, `shell_environment_policy`.
- Reliability: `retry_budget_s`, `request_max_retries`, `stream_max_retries`, `unbounded_connection_retries`, `stream_idle_timeout_ms`.

Settings file `~/.freehand/settings.json` (`session.py`): named connections and active connection, `mcp_servers` (stdio `command`/`args`/`env` or `url`/`headers`, `${NAME}` expansion), `hooks`, per-project trust records, saved model lists, default model efforts.

Repository-visible inputs that require trust: `AGENTS.md` (project files), project skills in `.agents/skills` and `.freehand/skills`, project commands in `.freehand/commands`, and Git worktree helpers. Hooks and MCP servers come only from user settings.

Skills format: directory with `SKILL.md` opening with `name:` and `description:` front matter. Locations: `~/.freehand/skills`, then trusted project `.agents/skills`, `.freehand/skills`, and cwd variants (`session.skills`). A skill can disable model invocation.

## 4. ACP surface (upstream, pinned)

| Method | Kind | Notes |
| --- | --- | --- |
| `initialize` | request | Returns `protocolVersion: 1`, `agentInfo {name: "freehand", version: "0.1.5"}`, `authMethods: []`. Second initialize is rejected. |
| `session/new` | request | Creates a session directory, loads prompt and config overrides, starts or attaches a controller. |
| `session/load` | request | Replays history for an existing session and binds a controller. |
| `session/prompt` | request | Runs a turn with text, image and resource blocks; resolves with stop reason. |
| `session/cancel` | notification | Cancels the active prompt. |
| `session/update` | notification | `agent_message_chunk`, `agent_thought_chunk`, `user_message_chunk`, `tool_call`, `tool_call_update`. |

No ACP method exposes model switching, reasoning effort, steering or queue editing, usage accounting, compaction events, approval requests, MCP configuration, or tool bridge routing. OpenAgent's roadmap plans these as ACP extension methods or wrapper hooks.

## 5. CLI command surface

`freehand login`, `logout`, `status`, `models` (`--sync`, search), `sessions` (list, export, delete), `trace`, `skills`, `mcp` (`list`, `add`, `remove`, `tools`, `call`, internal `_daemon`), `acp`, `web`, `stats`, `doctor`, `gc`, `update`, `check`, plus headless prompt mode and interactive TUI mode.

## 6. Journal, events and states worth mirroring

- Journal entries (`Agent.journal`): `user`, `model`, `tool_call`, `tool_result`, `tool_error`, `queued`, `delivered`, `steering`, `refusal`, `transcript_revert`, `image_strip`, `tool_result_repair`, `progress_reminder`, `compaction`, `snapshot`, `undo`, and others written to `log/`.
- Run outcomes from `run_turn`: `done`, `replied`, `stopped_max_turns`, `stopped_max_cost`, `context_full`, `error`, cancelled or interrupted paths.
- Snapshot conflict types: `SnapshotConflict(paths)`.
- Trust states: `True`, `False`, `None` (undecided).

## 7. Upstream behaviors not obvious from the README

These exist in pinned source and belong in the parity matrix.

1. Tool-pair repair on unpaired tool result errors (`UNPAIRED` regex and `repair_tool_pairs`).
2. Transcript rejection recovery: restore `transcript.last_good.json` when the API rejects an edited transcript.
3. Image rejection recovery: strip all image parts when the provider rejects images mid-run.
4. Refusal handling: a classifier refusal discards the response, keeps it out of transcript and is not retried.
5. Empty reply handling with bounded retries.
6. Effort validation error path: an invalid reasoning effort returns immediately instead of compacting.
7. `progress_updates` silence reminders, opt-in.
8. `keep_reasoning_items` and `send_reasoning` provider-specific reasoning retention.
9. `parallel_tool_calls` true by default, but calls execute in order.
10. Tool output middle truncation with full text saved under `log/outputs/`.
11. Session-wide turn numbering with per-run loop budget.
12. Session lock preventing concurrent turns on one session (`SessionBusy`, `_session_lock`).
13. Mid-turn queued user messages delivered at the next loop step; queue withdrawal.
14. Interactive shell `!command` runs as the person, not the model, and can be shared with the model (`share=true`).
15. Model icon and effort lookup from bundled tables.
16. Service tier and prompt cache key passing.
17. Copilot SDK one-turn bridge with no tool execution inside the SDK.
18. Multi-repo snapshot stores shared per workdir with git alternate object reuse and stale index lock cleanup.
