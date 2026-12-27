# Open-Agent architecture audit and implementation roadmap

Status: proposed plan, no code changes. Audit date reflects the workspace at the time of writing. This page evaluates the codebase against 25 AI and agent-engineering concepts, then gives a prioritized, dependency-aware roadmap.

This plan extends [`refactor-plan.md`](refactor-plan.md) and [`known-gaps.md`](../known-gaps.md). It does not replace them. The security and durability phases align with the refactor plan. The agent-loop, parity, and tooling gaps are the additions.

## Evidence baseline

- `cargo test -j 1 -p openagent-runtime --lib` passed 115 of 115 tests (measured this session).
- The workspace carries 137 `#[test]` functions (measured by grep across `apps/`, `crates/`, `features/`).
- The runtime executes a single loop, `run_freehand_turn`, on a blocking OS thread. The UI drains `AgentEvent` messages on a 16 ms timer.
- Full workspace tests, Clippy, and the desktop UI were not run for this audit.
- Comparisons with Claude Code, Codex, Cursor, OpenCode, and T3 Code use public documented product behavior (inferred, not re-verified here). Repo-side claims are measured against this source tree.

---

## 1. Scorecard

| # | Concept | Status | Priority |
|---|---|---|---|
| 1 | LLMs and model integration | Partial | P1 |
| 2 | Embeddings and semantic search | Missing (defer) | P3 |
| 3 | Tokenization and token optimization | Partial | P1 |
| 4 | Temperature and inference configuration | Missing | P1 |
| 5 | Attention and context relevance | Partial | P2 |
| 6 | Fine-tuning and behavioral customization | Partial (no fine-tuning) | P2 |
| 7 | Model training and inference | Not applicable | - |
| 8 | Context window management and compaction | Partial | P1 |
| 9 | RAG and knowledge retrieval | Missing (skills are the substitute) | P3 |
| 10 | Agent execution and orchestration | Implemented, with risk gaps | P0 |
| 11 | Agent harness and execution lifecycle | Partial | P1 |
| 12 | Tool calling and structured output validation | Partial | P1 |
| 13 | Context engineering and selection | Partial | P1 |
| 14 | Real-time event streaming | Implemented, with defects | P1 |
| 15 | Persistent memory, state, checkpointing | Partial | P1 |
| 16 | Human-in-the-loop approvals | Implemented, one critical bug | P0 |
| 17 | Sandboxing, permissions, security | Partial, sandbox missing | P0 |
| 18 | Code intelligence (AST, LSP, grep, index) | Missing (bash only) | P2 |
| 19 | Model routing, fallback, provider compatibility | Missing | P1 |
| 20 | Prompt caching and cost optimization | Partial (accounting only) | P2 |
| 21 | Observability, tracing, debugging | Partial | P1 |
| 22 | Agent evaluations and automated testing | Partial | P1 |
| 23 | MCP integration and tool discovery | Implemented (protocol subset) | P2 |
| 24 | Multi-agent orchestration and delegation | Partial | P1 |
| 25 | Error recovery, retries, cancellation, resumability | Partial | P1 |

---

## 2. AI Fundamentals

### 1. LLMs and model integration

Status: Partial. Priority: P1.

Implementation: `crates/openagent-runtime/src/agent.rs` (`normalize_api_base`, `apply_auth`, `fetch_provider_models`, `parse_openai_sse_data`), `crates/openagent-runtime/src/freehand.rs::run_freehand_turn` (SSE streaming, tool-call delta assembly, usage parsing), `crates/openagent-runtime/src/secrets.rs` (Bearer, `x-bf-vk`, `x-api-key`, `None`). Provider UI in `features/settings/src/settings_view.rs`.

Gaps:
- `send_prompt()` in `apps/desktop/src/app.rs` always uses `providers.first()`. There is no per-session provider binding.
- `fetch_models_for_provider` overwrites the global `models` list. Deleting a provider does not clear models.
- `build_client(180)` sets a total 180 s request timeout on the streaming client. Any streamed response running longer than 180 s is cut off mid-stream. Blocking `reqwest` has no per-read idle timeout.
- Only OpenAI-compatible `/chat/completions` is supported. No Anthropic-native, no Azure, no Google.
- Streaming abort on cancel happens only at the next `read_line`. A blocked read is not interrupted.

Bottleneck: the whole run is one blocking OS thread. The 16 ms UI pump drains an unbounded channel.

Recommendation: fix provider selection and fallback (see #19), replace the total timeout with a connect timeout plus a stall watchdog, and honor response headers.

### 2. Embeddings and semantic search

Status: Missing. Priority: P3 (recommended defer).

Implementation: none. There are zero calls to an embeddings endpoint, no vector store, and no cosine or index code. The only matches for `embedding`, `vector`, or `cosine` are comments and the word "embedded". Sidebar session search is a substring filter.

Recommendation: do not build a vector index yet. A local coding agent that can run `rg` and `git grep` through `bash` covers most retrieval. Add native `grep` and `read_file` tools first (see #18), then measure retrieval misses before adding embeddings.

### 3. Tokenization and token optimization

Status: Partial. Priority: P1.

Implementation: `crates/openagent-runtime/src/context.rs` (`estimate_tokens` uses chars/4, `estimate_request_overhead_tokens`, `compute_freehand_context_metrics`, bucket scaling to provider prompt tokens). Real prompt tokens come from the provider `usage` chunk (`freehand.rs::parse_usage_chunk`). Cost uses configured `input_usd_per_mtok`, `cached_input_usd_per_mtok`, `output_usd_per_mtok`.

Gaps:
- No real tokenizer. Budget checks and the 95% emergency threshold use the chars/4 estimate.
- Tool output fed to the model is capped in bytes at 512 KiB (`default_max_output_bytes` in `settings.rs`), not in tokens. A single large log dump can consume most of a 128k window. The 2,400 char truncation in `preview_with_footer` is UI only.
- One price pair per session. No per-model prices from `/models`, so cost is approximate.
- Skill context has caps (`skills.rs`), which is good. Tool results have none.

Recommendation: add a token-aware tool-result cap (head plus tail with an explicit marker), make price per model, and keep the cheap estimator for budgets while switching overflow decisions to provider-reported usage once available.

### 4. Temperature and inference configuration

Status: Missing. Priority: P1.

Implementation: the request body in `freehand.rs` contains only `model`, `messages`, `stream`, `tools`, `tool_choice`, and `stream_options.include_usage`. `temperature` appears only in one test string. No `top_p`, `max_tokens`, `seed`, `response_format`, `presence_penalty`, or `frequency_penalty`.

`AppSettings.default_effort` and the composer effort pill exist, but the effort value is only read inside `features/chat/src/chat_view.rs` to render a label. It is never sent. `GatewaySettings.stream_reasoning` and `enable_parallel_tool_calls` are also unread.

Recommendation: add a per-model inference config (temperature, top_p, max_tokens, reasoning effort mapped per provider) with defaults that omit fields when unset so providers that reject them keep working. Wire the effort pill or remove it. Low effort, high parity value.

### 5. Attention and context relevance

Status: Partial. Priority: P2.

Implementation: the transcript is sent in order, unmodified except compaction. `context.rs` compaction keeps the first user objective, decision and error lines, files touched, and recent messages. Tool outputs are preserved verbatim up to the 512 KiB cap. No relevance ranking or retrieval selection.

Gaps: irrelevant old tool output stays in the window until compaction fires. There is no per-message token accounting in the transcript path. There is no pinned-summary strategy that survives later compactions.

Recommendation: follow the context plan in #8 and #13. Embedding-based relevance ranking is not needed.

### 6. Fine-tuning and behavioral customization

Status: Partial (customization is prompt-based, fine-tuning is not supported). Priority: P2.

Implementation: `FREEHAND_SYSTEM_PROMPT` in `freehand.rs`, plus `memory_context` assembled in `apps/desktop/src/app.rs::build_memory_context` (global memory, workspace `AGENTS.md`, extra system prompt, pinned skills, skills catalog). Agent Skills loader in `crates/openagent-runtime/src/skills.rs`. Lifecycle hooks in `agent.rs`. Plugins in `plugins.rs`.

Gaps:
- `AppSettings.system_prompt_extra` is placed inside the same memory system message block, so instruction hierarchy between trusted and untrusted sources is not enforced.
- `AGENTS.md` from any opened workspace is injected as a system-level message. A hostile repository can change agent behavior. This is a prompt-injection boundary and matters more than fine-tuning.
- The model can edit `transcript.json` system messages via `bash`, and `validate_transcript` accepts arbitrary `system` role messages. Trusted instructions live inside a model-writable file.

Recommendation: keep prompt, skills, and hooks as the customization path. Move trusted instructions out of the model-writable transcript and label workspace guidance as untrusted content. This aligns with [`refactor-plan.md`](refactor-plan.md) Phase 1.

### 7. Model training and inference

Status: Not applicable. This is a client application. No work.

### 8. Context window management and compaction

Status: Partial. Priority: P1.

Implementation: `crates/openagent-runtime/src/context.rs` (`compact_transcript` preserves leading system messages and complete assistant-tool-call pairs via `clean_boundaries`, produces a structured summary, and returns the removed count). `freehand.rs::try_emergency_compact` backs up to `transcript.pre-compact.json`, validates, and replaces. Triggers are the proactive check at `emergency_compact_threshold` (default 0.95) and one-shot recovery on provider context-overflow errors (`is_context_overflow_error`). The manual Compact button in `apps/desktop/src/app.rs::compact_active_context` also compacts UI messages. Context bar in `features/chat/src/chat_view.rs`.

Gaps:
- Compaction is destructive. There is no hierarchical memory, so a second compaction summarizes a summary.
- `compute_freehand_context_metrics` reads `transcript.json` from disk on each UI sync, and `active_context_metrics` rebuilds tool schemas every call. Minor but measurable on large sessions.
- UI message list and model transcript are separate authorities. After the model edits the transcript, the notice says the UI stays separate. Compaction runs on both with different logic (`compact_transcript` versus `compact_messages`).
- The threshold default of 0.95 leaves almost no headroom. A single 512 KiB tool result can jump past the window before the check.

Recommendation: token-aware tool-result cap, lower and configurable threshold with hysteresis, persist the summary as a normal message, and remove the dual-authority split by deriving the UI projection from the run event stream.

### 9. RAG and knowledge retrieval

Status: Missing, with Agent Skills as the working substitute. Priority: P3.

Implementation: progressive skills disclosure (`build_skills_catalog_prompt`, `load_skill` tool, `read_skill_resource` with containment checks in `skills.rs`). `AGENTS.md` and global memory act as static context. No document retrieval, no file index.

Recommendation: the skills catalog plus `rg` covers retrieval for coding. Revisit embeddings only if measured evidence shows repeated failed searches.

### 10. Agent execution and orchestration

Status: Implemented with gaps. Priority: P0.

Implementation: `run_freehand_turn` is the single loop. It builds tools, streams a response, collects `tool_calls`, executes `bash`, `update_plan`, `spawn_subagent`, MCP tools, and `load_skill`, appends tool results, and loops until the model answers without tool calls, the budget is hit, or cancel fires. Budgets come from `FreehandConfig` (session tokens, optional cost). The UI event pump lives in `apps/desktop/src/app.rs`.

Gaps:
- The main loop has no maximum turn count, no repeated-call stall guard, no consecutive-failure guard, no per-turn token cap, and no wall-clock timebox. All five settings exist in `AppSettings` (`max_agent_turns`, `max_repeated_tool_calls`, `max_consecutive_tool_failures`, `max_turn_tokens`, `turn_timeout_secs`) and have zero readers. The subagent loop has these guards (`SUBAGENT_MAX_TURNS`, `SUBAGENT_MAX_REPEATED_CALLS`, `SUBAGENT_MAX_CONSECUTIVE_FAILURES`). The main loop does not.
- Tool calls are executed serially even for read-only commands. `enable_parallel_tool_calls` is unread.
- Several bash calls in one turn run sequentially, and permission prompts appear one at a time. There is an infinite loop risk until the 1,000,000 token default session cap is reached.

Recommendation: enforce the existing settings in the main loop before any new feature work. This is the smallest change with the largest safety payoff.

---

## 3. Production-Grade Agent Engineering

### 11. Agent harness and execution lifecycle

Status: Partial. Priority: P1.

Implementation: state enum `AgentExecutionState` in `crates/openagent-protocol/src/stream.rs`, events in `AgentEvent` (`agent.rs`), UI application in `apps/desktop/src/app.rs::apply_agent_event`, transcript repair for interrupted runs (`repair_dangling_tool_calls`), and checkpoints in `store.rs` and `app.rs`.

Gaps:
- No run record is persisted. `RunUsage` is emitted at the end and applied to session totals. There are no run, attempt, or recovery transaction tables (only `store.json` and `CrashReport.active_recovery_transactions`, which is always empty).
- On crash, the next send reuses `transcript.json` and repairs dangling calls. That is decent basic resumability, but no in-flight run can be reattached or cancelled after process restart.
- `store.json` has no schema version field for migrations.

Recommendation: persist a minimal run record (id, session, model, started, state, usage, policy generation) and a schema version. The full SQLite migration is a later phase in [`refactor-plan.md`](refactor-plan.md) Phase 4.

### 12. Tool calling and structured output validation

Status: Partial. Priority: P1.

Implementation: tool schemas in `tools.rs::tool_definitions_json` and `build_extension_tool_definitions` (name sanitization and collision suffixes). Argument validation exists per tool: `parse_bash_arguments`, `validate_update_plan_args`, `parse_subagent_mode`. Unknown tools return a model-visible error. Streaming tool-call deltas are assembled by index in `freehand.rs`.

Gaps:
- No JSON Schema validation. MCP tool inputs are forwarded as received (`handle_mcp_tool_call`). A model can send wrong types and the MCP server has to reject them.
- `spawn_subagent` parses args with `unwrap_or_default()`, so malformed JSON becomes an empty object and fails later with a less clear message.
- No structured outputs (`response_format` or JSON schema) for any step.
- MCP tool results are not truncated before entering the transcript.
- No per-tool retry policy or idempotency class.

Recommendation: add a small schema check for built-ins, validate MCP arguments against the advertised `input_schema` when present, and cap MCP result size like bash. Do not add a trait abstraction.

### 13. Context engineering and intelligent context selection

Status: Partial. Priority: P1.

Implementation: minimal system prompt, memory block, skills catalog, `load_skill` on demand, editable transcript, and compaction. System message sync deduplicates memory by hash (`sync_memory_system_message`).

Gaps: same as #5 and #8. Token budget is not reserved per section. There is one big session budget rather than per-turn input budget composition.

Recommendation: define a simple per-request budget (system, tools, memory, history, tool results) in `context.rs` and enforce it before each request. Measure provider prompt tokens against the estimate to calibrate.

### 14. Real-time event streaming

Status: Implemented with defects. Priority: P1.

Implementation: SSE parse `parse_openai_sse_data`, delta events `Token`, `Reasoning`, `ToolUpdate`, `PlanUpdate`, `SubagentUpdate`, `HookExecuted`, `WorkspaceMutated`, `MessageEnd`, `Finished`. 16 ms poll loop in `app.rs`. Rendering in `features/chat/src/chat_view.rs`.

Gaps:
- `openagent-protocol::stream::parse_sse_line` and `StreamEvent` are exported but unused by the app. Dead code.
- No stream resume or reconnect. Mid-stream read errors fail the turn outright.
- The 180 s total timeout aborts long streams (see #1).
- Every event triggers `sync_views`, which recomputes context metrics from disk (see #8).
- `AgentEvent::WorkspaceMutated` is sent after every bash call regardless of whether files changed. It triggers a git and file refresh.

Recommendation: split the streaming timeout, throttle context metric recomputation, and drop dead protocol types or start using them as the single event type.

### 15. Persistent memory, state and checkpointing

Status: Partial. Priority: P1.

Implementation: `crates/openagent-runtime/src/store.rs` atomic writes with `sync_all`, corrupt backup, startup reconciliation, session and checkpoint storage (max 25 per session, snapshot includes transcript, messages, plan, usage). Restore validates the transcript before mutating memory (`app.rs::restore_checkpoint`). Atomic transcript writes in `freehand.rs`.

Gaps:
- Two transcript authorities: `store.json` messages and `<data>/freehand/<session>/transcript.json`. They can diverge after model edits.
- Checkpoints do not snapshot workspace files. Only a git HEAD string is stored. Restoring does not revert files.
- No cross-session memory beyond static global memory text. No memory write path from the agent.
- `validate_session_id` and atomic writes are solid. Keep them.

Recommendation: one authority (transcript) and one derived projection. Make checkpoints either transcript-only (clear label) or git-backed (including a stash or worktree snapshot).

### 16. Human-in-the-loop approvals

Status: Implemented, critical bug. Priority: P0.

Implementation: `evaluate_permission` and `evaluate_mcp_permission` in `tools.rs`, approval card in `features/chat/src/chat_view.rs`, `resolve_permission` in `app.rs`, risk classification in `classify_tool_risk` and `classify_mcp_tool_risk`.

Bug (critical): in `freehand.rs`, choosing "Allow session" for a `bash` prompt inserts the bare tool name `"bash"` into `session_allowed`. `evaluate_permission` then returns `Allow` for every later bash command in the session because `session_allowed.contains(tool_name)` is true. One approved command disables all bash approvals for the rest of the session. "Allow always" does the same for the session set. MCP "Allow session" inserts the scoped `mcp__id:tool` rule, which is correctly scoped and safer by comparison.

Other gaps:
- No decision timeout. If the UI stops, the worker blocks on `decisions.recv()`, though `stop_streaming` sends Deny.
- No approval audit log. Decisions are not persisted.
- Subagents cannot ask and fail closed with a message (good).
- The suggested rule `bash:{first}*` is coarse. Approving `rm*` allows all `rm` commands.
- Session grant scope is tool names, not command patterns.

Recommendation: P0 fix. Change session grants to store scoped rules like `bash:cargo*` or the exact command, not the bare name. Add tests that approving one command does not auto-approve a different command. Add an audit list in telemetry.

### 17. Sandboxing, permissions and security

Status: Partial. Priority: P0 immediate fixes, P2 full sandbox.

What exists and is good: `unsafe_code = "forbid"`, DPAPI secret storage and redaction (`secrets.rs`, `telemetry.rs`), environment stripping of provider API keys in `HostShellExecutor`, path containment for skills and resources (`resolve_contained_path`, `skills.rs` canonical checks), permission modes, MCP plugin allow and deny lists, atomic persistence, and guardrail scripts.

Gaps:
- `bash` runs as the host user with full filesystem and network access. There is no OS sandbox. `HostShellExecutor` uses `bash -lc` with inherited environment minus five API key variables.
- `crates/openagent-runtime/src/policy.rs` has a full pure policy resolver with 17 tests and zero callers. `known-gaps.md` confirms it is not enforced.
- The model can edit `transcript.json` system messages and change its own instructions.
- `features/inspector/src/inspector_view.rs` calls `std::process::Command::new("powershell.exe")` or `"sh"` and `std::fs::read_to_string` and `write` directly. `feature-io-check.mjs` grandfathers this.
- `crates/openagent-runtime/src/git.rs` runs `git` with no timeout, and `read_git_inspector_snapshot` runs `git status` twice.
- Hooks execute arbitrary shell from workspace or plugin configuration. There is no trust gating.
- Plugin manifests and skills are discovered from workspace paths. There is no trust boundary.

Recommendation: fix session grant scope, block transcript system-message edits, add git timeouts and move inspector IO behind runtime callbacks, then wire the existing policy resolver, then add an OS sandbox (AppContainer and Job Object on Windows per `spikes/sandbox-windows`, Seatbelt or Landlock elsewhere) with fail-closed behavior. Do not build a second policy engine.

### 18. Code intelligence (AST, LSP, grep, indexing)

Status: Missing by design. Priority: P2.

Implementation: none native. The agent reads, searches, and edits through `bash` (`cat`, `rg`, `sed`, `git`). `rg` is only checked for availability in `apps/desktop/src/app.rs` and the Environment settings page. The inspector file list is a DFS capped at 250 files.

Assessment: for a minimal harness, bash is a valid choice. Claude Code also relies heavily on shell plus `rg`. The cost is token efficiency and safety. There is no line-range read, no structured edit, and no diagnostics.

Recommendation: add three native tools behind the existing dispatcher, not a framework: `read_file(path, start_line, end_line)`, `grep(pattern, glob, path)` wrapping `rg --json`, and `apply_patch` for exact string replacement with diff output. Skip LSP until measurements show type errors from missing diagnostics dominate failures. No AST index. This gives token savings and structured validation without new abstractions.

### 19. Model routing, fallback and provider compatibility

Status: Missing. Priority: P1.

Implementation: provider list, auth header modes, `normalize_api_base`, and model discovery. Only `providers.first()` is used in `send_prompt`.

Gaps: no fallback on provider 5xx or rate limits, no per-task model routing (for example a cheap model for compaction or subagents), no capability map (tools, vision, context length beyond `/models`), no per-provider model list per session, and no provider switch behavior for transcripts that contain `reasoning_content` (only a reactive strip).

Recommendation: bind a provider to the session, add a simple ordered fallback list on retryable transport errors, allow a separate subagent and compaction model, cache models per provider, and remove `reasoning_content` when switching providers. No trait-based abstraction across providers yet.

### 20. Prompt caching and cost optimization

Status: Partial. Priority: P2.

Implementation: cached token accounting in `parse_usage_chunk` and cost math in `compute_cost_usd`, session and run budgets, context footer, usage totals in store.

Gaps: no request-side cache primitives (`cache_control`, stable prefix, prompt layout). The model-editable transcript and prefix-rewriting compaction guarantee cache misses on many turns. No per-model prices. `max_tokens` is not set. No cache hit rate display.

Recommendation: keep tools and system prompt byte-stable at the front of every request, prefer append-only transcript edits, and add provider cache markers where supported. Show cache hit ratio from reported usage. Measure cached token share before and after.

### 21. Observability, tracing and debugging

Status: Partial. Priority: P1.

Implementation: `init_telemetry` with rolling file logs, `redact_for_log` registry, panic hook crash reports, diagnostics export (`telemetry.rs`). Spans for `run_freehand_turn`, `provider_request`, `tool_call`, store operations, and `app_startup`. UI tool cards show duration, exit code, output, and retry count.

Gaps: no metrics counters or histograms (tokens per second, tool failure rate, retry rate), no persisted span tree or run timeline, no correlation id linking subagent events to the parent run, no OTel export, `active_recovery_transactions` always empty, and diagnostics database integrity is caller text.

Recommendation: persist a compact run summary (turns, retries, tool calls, errors, tokens, duration, model) and add counters to telemetry. OTel export is optional later.

### 22. Agent evaluations and automated testing

Status: Partial. Priority: P1.

Implementation: 137 unit tests, 115 runtime tests pass. `freehand.rs` has a `MockServer` test harness covering the full turn loop, editable transcript revert, budgets, permissions, subagents, and MCP dispatch. Benchmark baseline in `crates/openagent-runtime/benches/baseline.rs` with a variance gate (advisory in CI). Guardrails cover arch, file size, folder shape, doc checks, and feature IO.

Gaps: no eval suite against a real model or scripted task set, no trajectory assertions (did the agent edit the right file), no regression suite for prompt changes, no UI tests, no coverage gate, no adversarial suite for permissions beyond unit cases. The benchmark covers micro operations, not end-to-end turn cost.

Recommendation: add `scripts/evals/` with two layers. Deterministic mock-provider scenarios in Rust tests for loop behavior, and a small real-model task suite (5 to 10 tasks with pass criteria and token and latency budgets) run manually or nightly. Record results as JSON so prompt changes are comparable.

### 23. MCP integration and tool discovery

Status: Implemented (protocol subset). Priority: P2.

Implementation: `crates/openagent-runtime/src/mcp.rs`. Stdio with line-delimited and `Content-Length` framing, Streamable HTTP with JSON and SSE replies, `Mcp-Session-Id`, per-server pooled sessions with fingerprinting, timeouts (50 ms to 300 s), `${ENV}` header interpolation from the secret vault, `initialize` and `tools/list`, tool call pooling, error redaction, and a passing concurrent-server test (`pool_executes_different_servers_concurrently`).

Gaps: no resources, prompts, roots, sampling, or notification handling. No `list_changed` refresh. No OAuth flow. No schema validation of arguments and no cap on result size. No per-call cancellation, and the pool lock serializes calls to the same server. MCP tool calls block the turn.

Recommendation: keep the current client. Add argument validation and a result cap now. Add `notifications/tools/list_changed` and resources when a real server needs them. OAuth stays deferred.

### 24. Multi-agent orchestration and task delegation

Status: Partial. Priority: P1.

Implementation: `spawn_subagent(role, task, mode)` in `freehand.rs`. Up to 4 parallel read-only subagents; write subagents in isolated git worktrees with per-wave conflict detection. Guards are 10 turns, 50k tokens, 90 s, stall detection, failure streak, and no recursion. Shared budget ledger. UI subagent list. The subagent request is non-streaming.

Gaps:
- Write subagent changes stay in preserved worktrees. There is no apply, merge, or discard action in the UI. Changed files are reported and conflicts are detected, but nothing integrates the result.
- Subagents cannot use MCP tools or skills, only bash.
- The 45 s HTTP client timeout applies to a non-streaming subagent completion. A long response can fail early.
- No subagent model override, no structured result contract, and no inter-agent messages.
- Usage breakdown exists in `RunUsage` but UI surfacing is limited.

Recommendation: add worktree apply and discard in the inspector, give subagents read-only MCP and skills access through the same permission path, make the subagent timeout configurable, and let subagents use a separate model. Deeper orchestration can wait.

### 25. Error recovery, retries, cancellation and resumability

Status: Partial. Priority: P1.

Implementation: retry loop on 429 and 5xx up to 4 attempts with linear delay (`retry_delay` is 600 ms times attempt, cancel-aware `sleep_with_cancel`). Reactive repairs: disable `stream_options`, strip `reasoning_content`, compact on context overflow, revert transcript on 400 or 422. Cancel kills the process tree. `repair_dangling_tool_calls` on load. Atomic writes and backups.

Gaps:
- No exponential backoff, no jitter, and no `Retry-After` handling.
- Mid-stream read failures abort the turn even when no delta was received. That case is safe to retry.
- No loop-level retry for a failed tool call. The UI "Retry action" sends a fresh prompt instead of retrying the call.
- `max_retries` is capped at 4 (`config.max_retries.min(4)`).
- No in-flight resume after app restart.
- Interrupted tool calls get a placeholder result (`INTERRUPTED_TOOL_RESULT`), which is reasonable.

Recommendation: exponential backoff with jitter and `Retry-After`, retry a stream that failed before the first delta, and add a per-call retry for idempotent read-only tools only. Do not auto-retry non-idempotent tool calls.

---

## 4. Cross-cutting findings, ranked

1. Session-wide bash approval escalation (P0, security). `freehand.rs` AllowSession inserts `"bash"`. Fix first.
2. Main loop has no turn cap or stall guard despite five settings fields existing (P0, cost and safety).
3. Trusted system instructions live in a model-writable transcript, and workspace `AGENTS.md` is trusted as system input (P0/P1, security).
4. Tool output cap is 512 KiB of bytes into context (P0/P1, cost and overflow).
5. Streaming total timeout of 180 s kills long responses (P1, reliability).
6. Dead settings and UI controls (`default_effort`, `max_agent_turns`, `max_consecutive_tool_failures`, `max_repeated_tool_calls`, `max_turn_tokens`, `turn_timeout_secs`, `default_shell`, `stream_reasoning`, `enable_parallel_tool_calls`). The UI promises behavior the runtime does not deliver.
7. Dual transcript authority (store messages versus `transcript.json`).
8. No model routing or fallback. `providers.first()` only.
9. Feature crate direct process and filesystem IO in `inspector_view.rs`, and git commands without timeouts.
10. No inference parameters sent at all, despite effort and reasoning UI.
11. Write-subagent worktrees are never integrated or discarded from the UI.
12. The policy resolver exists, is tested, and is unwired.

---

## 5. Comparison with production coding agents

Comparison claims below are public documented product behavior (inferred, not re-verified in this session). Repo-side claims are measured above.

| Capability | Open-Agent (this repo) | Claude Code | Codex | Cursor | OpenCode | T3 Code |
|---|---|---|---|---|---|---|
| Harness loop | Minimal Freehand, bash-first, blocking | Mature loop, hooks, plan mode, subagents | Mature loop, `apply_patch`, exec policy | Mature loop, agent and composer modes | Mature loop, provider agnostic | Thin UI over Codex or Claude |
| OS sandbox | None (host user) | Seatbelt and bubblewrap on supported platforms | Seatbelt and Landlock, network controls | Partial, IDE mediated | Permission modes, no strong sandbox | Inherits backend |
| Tool surface | 3 built-ins, MCP, load_skill | Many built-ins, MCP, skills | Shell, patch, MCP | Many built-ins, MCP | Built-ins, MCP, LSP | Inherits backend |
| Context management | Heuristic compaction, editable transcript | Auto compaction, memory files | Context compaction | Index and retrieval | Compaction | Inherits backend |
| Code intelligence | None (bash only) | Search tools, shell | Shell and patch | Embedding index and semantic search | LSP integration | Inherits backend |
| MCP | Stdio and HTTP tools, pool | Full client subset, resources | Tools | Tools plus marketplace | Tools | Inherits backend |
| Multi-agent | Bounded subagents, worktrees, no merge | Subagents, parallel | Not primary | Background agents | Limited | Sessions and worktrees |
| Approvals | Ask, Session, Always card, bug in scope | Fine-grained, sandbox-backed | Approval policies | IDE approvals | Permission modes | Backend driven |
| Routing and fallback | None | Model selection | Model selection plus profiles | Auto model routing | Multi-provider | Backend driven |
| Observability | File logs, crash reports, diagnostics | Local logs and debug | Local logs | Product analytics | Logs | Minimal |
| Evals in repo | Unit tests and micro benches only | Public eval tooling | Public eval tooling | Internal | Limited | Minimal |

Core conclusion: Open-Agent has a credible minimal harness and strong persistence primitives, but it is behind on what production agents treat as table stakes: sandboxing, enforced limits, real inference configuration, routing, single transcript authority, and integration of delegated work.

---

## 6. Prioritized, dependency-aware roadmap

Each phase ends with a check. Do not start the next phase until the previous acceptance criteria pass. Sizes are estimates.

### Phase 0. Safety and correctness fixes (size S, week 1)

Changes:
1. Scope session grants. Insert the scoped rule (`bash:prefix*` or the exact command) instead of the bare tool name in `freehand.rs` AllowSession and AllowAlways. Keep MCP as is. Add tests.
2. Enforce existing limits in the main loop: turn cap, repeated identical call guard, consecutive failure guard, per-turn token cap, and turn timebox, read from `AppSettings`. Delete the settings if not enforced.
3. Token-aware tool result cap sent to the model. Default around 16k chars head plus tail with an explicit truncation marker. Keep the UI preview separate. Make it configurable in `FreehandConfig`.
4. Streaming timeout fix. Remove the total `Client::timeout` from the streaming client. Use `connect_timeout` plus a stall watchdog based on last-chunk time and the cancel flag. Keep 180 s as a stall limit, not a total.
5. Transcript trust boundary. Reject model edits that add or modify `system` messages in `validate_transcript`, and move the `memory_context` and `AGENTS.md` block fully out of model-writable transcript text or re-sync it at request time. Label workspace guidance as untrusted data.
6. Git timeouts and a single `git status` call. Move `features/inspector` file read, file write, and terminal spawn behind existing runtime callbacks. Remove the grandfather entries.
7. Make the composer effort pill either send `reasoning_effort` or hide it until wired.

Acceptance criteria:
- Test: approve one bash command with Allow session, and a different command still prompts.
- Test: mock provider returns 25 repeated identical tool calls. The loop stops with a visible reason by turn 20 or earlier.
- Test: 1 MiB bash output produces a transcript tool message at or below the configured token cap with a truncation marker.
- Test: a stream lasting 5 minutes with continuous deltas completes. A stalled stream aborts at the stall limit.
- Test: a bash command that rewrites the transcript system message is rejected and reverted.
- `node scripts/guardrails/run.mjs` passes with `inspector_view.rs` removed from `feature-io-grandfather.json`.
- `cargo test -j 1 -p openagent-runtime --lib` passes.

### Phase 1. Inference parity, routing, retries (size M, weeks 2 to 3)

Depends on Phase 0.

Changes:
1. Per-model and per-provider inference settings. Send `temperature`, `top_p`, `max_tokens`, and a provider-mapped reasoning effort when configured. Omit fields when unset.
2. Per-session provider binding. Replace `providers.first()`. Store provider id on `Session`. Fix model list scoping and delete cleanup.
3. Fallback chain. Ordered providers on retryable transport errors (429, 5xx, connect). Switch provider only before the first delta. Strip incompatible fields when switching.
4. Retry policy. Exponential backoff with jitter, honor `Retry-After`, retry a stream that failed before the first delta, and cap attempts from settings.
5. Compaction and subagent model override. Optional cheaper model for compaction and subagents.

Acceptance criteria:
- Mock provider asserts the request JSON contains exactly the configured inference fields and omits unset ones.
- A session pinned to provider B uses provider B even when provider A is first.
- Provider A returns 503 twice then 200. The turn succeeds after two retries with increasing delays and records both retry attempts in telemetry.
- Switching provider removes `reasoning_content` and succeeds against a mock that rejects it.
- The effort pill changes the request body or is removed from the UI.

### Phase 2. Context and transcript correctness (size M, weeks 3 to 4)

Depends on Phase 1.

Changes:
1. Single transcript authority. Derive the UI message projection from run events and transcript commits, and store one revision. Remove independent `compact_messages` divergence, or reuse one compaction function for both.
2. Per-request context budget in `context.rs`: reserve space for system, tools, memory, history, and tool results. Enforce before each request. Calibrate the estimator against provider prompt tokens.
3. Compaction with hysteresis, default threshold around 0.80 to 0.85, summary persisted, and summary-preserving second compaction (keeps pinned objective, decisions, files, errors).
4. Stop recomputing context metrics from disk on every UI tick. Compute on turn boundaries and cache.
5. Session run record persisted in store with schema version and migration hook.

Acceptance criteria:
- After 10 edits to `transcript.json` by the model, the UI transcript and model transcript show the same messages apart from explicit harness notices.
- On three provider models, estimate error versus reported prompt tokens is recorded and documented. Budget decisions use reported tokens when available.
- Compaction triggers before overflow on a scripted long session. All assistant `tool_calls` remain paired with `tool` results.
- A second compaction keeps the original objective and touched file list.
- Reloading the app after a crash mid-run shows the repaired transcript and the recorded run state.

### Phase 3. Tools, code intelligence, delegation (size M, weeks 5 to 6)

Depends on Phase 2.

Changes:
1. Add `read_file` (line ranges), `grep` (wrap `rg --json` with containment), and `apply_patch` (exact string replace with diff output). Keep `bash`.
2. Validate built-in and MCP tool arguments. Cap MCP result size. Return structured validation errors to the model.
3. Subagents gain read-only MCP and skill access under the same permission path. Configurable timeouts and optional subagent model.
4. Worktree integration in the inspector: review changed files, apply the patch to the main workspace or discard, with conflict refusal if main changed under the worktree.
5. Throttle `WorkspaceMutated` to commands classified as mutating.

Acceptance criteria:
- Invalid tool arguments produce a structured error and the loop continues without executing the tool.
- Baseline measurement first: run a fixed 10-task repo QA script with bash only and record tokens and tool calls. Then run with the new tools and record the same. Publish both numbers. No target percentage is assumed before the baseline exists.
- Write subagent changes can be reviewed and applied from the UI, or discarded and the worktree removed.
- A read-only subagent can call an allow-listed MCP read tool and cannot call a denied one.
- `WorkspaceMutated` fires only on mutating commands.

### Phase 4. Security architecture (size L, weeks 7 to 9)

Depends on Phase 3. This is [`refactor-plan.md`](refactor-plan.md) Phase 1 and Phase 2 work, narrowed to what this audit found.

Changes:
1. Wire `openagent-runtime/src/policy.rs` as the single permission authority. Replace direct `evaluate_permission` calls in `freehand.rs`. Precedence: hard deny, explicit deny, trust ceiling, session grant, persistent rule, mode default, ask.
2. Protected roots (app data, vault, OS roots). Trust levels for workspaces and plugins. Trusted instruction bundle injected at request time.
3. OS sandbox for bash, hooks, MCP stdio, git, and terminal behind one process service. Windows AppContainer plus Job Object per the spike. Fail closed when unavailable. Read-only subagents get a read-only profile. Write subagents write only to their worktree and session directory.
4. Approval prompt shows origin, exact command, cwd, sandbox state, and subagent chain. Decisions logged to the audit store. Approval timeout.
5. Credential service across platforms per the refactor plan Phase 2. Keep the DPAPI path on Windows until migration is verified.

Acceptance criteria:
- Precedence truth tables from `policy.rs` are used by runtime permission decisions, tested through `run_freehand_turn`.
- An adversarial workspace cannot read a canary outside root, cannot reach a denied network endpoint, and cannot change trusted instructions by editing the transcript. All three are demonstrated by automated tests.
- Unsupported sandbox platforms deny sandboxed execution with a clear state, never silently run on host.
- Session grant source and origin appear in the approval request and the audit log.
- `node scripts/guardrails/run.mjs` passes.

### Phase 5. Durability and observability (size L, weeks 9 to 12)

Depends on Phase 4. Aligns with [`refactor-plan.md`](refactor-plan.md) Phase 3 and Phase 4.

Changes:
1. SQLite store with `user_version` migrations, single writer, and tables for sessions, runs, attempts, checkpoints, recovery transactions, and append-only billed usage. Migrate from `store.json` once with a verified backup.
2. Run and attempt records with retry classification so non-idempotent tool calls are never auto-replayed.
3. Crash recovery with `recovery_transactions` and a workspace write lease.
4. Metrics from telemetry: tokens, cached share, retry rate, tool failure rate, time to first token, turn duration. Persist a per-run summary. Optional OTel export.
5. Diagnostics UI view for logs, run history, and crash reports.

Acceptance criteria:
- Migration from an existing `store.json` preserves sessions, messages, checkpoints, usage, and settings, verified by test.
- A simulated crash during a tool call restores to a consistent state and does not duplicate a dispatched non-idempotent call.
- Billed usage cannot be reduced by restore or delete (database constraint test).
- A run summary is queryable for any completed or failed run, including retries and the subagent breakdown.
- The legacy `store.json` write path is removed after migration.

### Phase 6. Evaluations, caching, and optional extensions (size M, ongoing)

Depends on Phase 5. A lightweight version of evals can start in parallel with Phase 1.

Changes:
1. `scripts/evals/` with deterministic mock-provider scenarios in CI and a small real-model task suite with pass criteria and token and latency budgets recorded per model. Each prompt or harness change runs the suite before merge.
2. Prompt caching. Keep stable prefix ordering (tools, system, stable memory, history). Use provider cache controls where available. Report cached token share per run. Measure the cache hit change on multi-turn sessions.
3. Optional items gated on evidence: embeddings for retrieval only if evals show search misses, LSP diagnostics only if type errors dominate failures, deeper multi-agent skills, MCP resources and prompts, and OAuth.

Acceptance criteria:
- The eval suite produces a JSON report with per-task pass and cost. Two consecutive runs are comparable.
- A prompt change that regresses a task is visible in the report before merge.
- Cached token share and prompt tokens per turn are measured before and after cache changes.
- Each optional item starts only with a named failing eval case.

---

## 7. What not to build

- No embeddings or vector database now. `rg` plus a native grep tool covers coding retrieval until measured misses exist.
- No LSP client now. Add it after the Phase 3 measurement if diagnostics gaps dominate.
- No fine-tuning pipeline and no training features. Not applicable.
- No new provider trait hierarchy. Concrete provider fields and a fallback list suffice until a second non-OpenAI protocol is implemented.
- No second policy engine. Wire the one in `policy.rs`.
- No new abstraction for tools. Add tools as entries in the existing dispatch.
- No event-sourcing framework. A single transcript authority plus run records is enough.

---

## 8. How to verify each phase

Run after every phase from the repository root.

```powershell
cargo fmt --all -- --check
cargo clippy -j 1 --workspace --all-targets -- -D warnings
cargo test -j 1 --workspace
cargo test -j 1 -p openagent-runtime telemetry
node scripts/guardrails/run.mjs
cargo run -p openagent-desktop
```

Then check the affected view in light and dark themes and run the eval script from Phase 6.
