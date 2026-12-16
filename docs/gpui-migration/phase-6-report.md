# Phase 6 — Chat and Agent

> **Status:** **`PASS`** (Phase 6 deliverables verified on `05c2c7a` working tree; **Phase 0 remains `OPEN`** under the owner-authorized limited deferral recorded in [phase-0-baseline.md](phase-0-baseline.md#64-authorized-limited-phase-0-deferral-2026-12-14). **Phase 7 has NOT been started.**)
> **Plan Reference:** [docs/OpenAgent-GPUI-Kit-Migration-Plan.md](../OpenAgent-GPUI-Kit-Migration-Plan.md)
> **Scope:** Phase 6 only — single owner for Chat and Agent session state (`ChatSession` / `ChatView`), end-to-end streaming over `/v1/chat/stream`, `/v1/agent/run`, and `/v1/agent/runs/{id}/cancel`, composer/transcript/tool/model-picker/shortcut parity in GPUI Kit, equivalent Rust unit & UI tests, and live Windows verification. `apps/sidecar`, `packages/ai`, `apps/desktop/src`, and `apps/desktop/src-tauri` are unmodified; the legacy desktop app remains the default.

---

## 1. Phase Report Summary (Phase 6)

- **Phase Number & Status:** Phase 6 — **`PASS`**
- **Tested Revision:** `05c2c7a4f197ea5ec2fe8029b51dd24e91e00943d8130702a01f85ee093eb5ef` plus the uncommitted GPUI migration diff (`apps/desktop/native/**`, `docs/gpui-migration/**`, `docs/architecture-coverage.md`).
- **Skipped Checks:** None.
- **Normative Skills, Guides & Dependencies Read:**
  - `.agents/skills/gpui-kit-design-guides/SKILL.md` & `references/design-guides.md`
  - `.agents/skills/gpui-kit/SKILL.md`, `references/coding-guides.md`, `references/conventions.md`, `references/recipes.md`, `references/usage.md`, `references/gpui/{action,focus-handle,test}.md`
  - `.agents/skills/rust-{module-layout,style-clippy,testing,code-review}/SKILL.md`
  - Legacy & sidecar references: `apps/desktop/src/features/chat/{session.ts,chatHelpers.ts,chatTypes.ts}`, `apps/desktop/test/{chat-session,chat-streaming,agent-run}.test.tsx`, `apps/sidecar/src/{server.ts,agent-routes.ts,agent-runtime.ts,agent-types.ts,sse.ts,validation.ts}`
  - UI dependency: `gpui-kit 1.0.0` (sole direct UI crate; `gpui-component 1.0.0` and `gpui-base 1.0.0` consumed only transitively via `gpui-kit`).

---

## 2. Architecture & Behavior Decisions

- **Single session owner:** `ChatSession` (`features/chat/session.rs`) owns transcript messages, active `request_id` and `run_id`, cancellation state, streaming deltas, `(turn, id)` tool call entries, token usage, and terminal settlement; `ChatView` (`features/chat/chat_view.rs`) owns the composer, `MessageScroller`, model picker, and active stream task handle, gated via `ChatActions`.
- **Chat & Agent transport parity:** `transport/stream.rs` streams `/v1/chat/stream` and `/v1/agent/run` with a single stale-`401` retry against `ConnectionProvider::current_connection()` and a 15-second connect/write timeout (`STREAM_CONNECT_TIMEOUT`), plus `cancel_agent_run` (`POST /v1/agent/runs/{id}/cancel`). Both Chat and Agent send `prompt` on turn 1 and `messages` for multi-turn follow-ups (`build_request`).
- **Stream race & state fixes:**
  - Fixed `turn_text_started` / `has_any_text` so `\n\n` separates distinct Agent turns instead of splitting same-turn `TextDelta` chunks.
  - Preserved finish-only usage on `TurnFinish`, mapped `AgentRunTerminalStatus::Error` onto `message.error`, and dropped late events matching stale/inactive `request_id`s (`is_active_request`).
  - Settled in-flight tools on stop or terminal failure and preserved reasoning exclusion in multi-turn history.
- **GPUI Kit UI & shortcuts:**
  - Multi-line `TextareaState` (`.auto_grow(2, 8).submit_on_enter(true)`) handles `Shift+Enter` newlines vs `Enter` submission.
  - Virtualized `MessageScroller` renders user & markdown assistant rows (`TextView::markdown` with `.on_link_click` routed through `ExternalUrlOpener` enforcing `https://`-only), `Clipboard` copy buttons (`Copy message`), and left-aligned collapsible tool rows (`h_flex` + `tool-toggle:{id}:{turn}`).
  - Searchable `Popover` model picker (`Ctrl+/`), `ProviderPanel` `"Use in chat"` (`ModelSelected` & `AvailableModelsUpdated`), `WorkspaceView` barrel imports (`use crate::features::{chat, providers};` per `ARCH-NATIVE-LAYER-BOUNDARY`), Settings `Esc` focus restoration (`cx.on_focus_lost` -> `nav-settings`), sidecar restart stream stop (`StopReason::Restart`), and quit-time bounded Agent run cancellation (`HostRuntime::block_on_bounded`, `QUIT_CANCEL_TIMEOUT = 500ms`) before `host.shutdown_blocking()`.

---

## 3. Changed & Created Files (Phase 6 Scope)

- `apps/desktop/native/src/app.rs` — registers `workspace::bind_keys(cx)` and cancels active Agent runs via `host.block_on_bounded` in `on_app_quit`.
- `apps/desktop/native/src/contracts/mod.rs` — added `ModelOption` contract.
- `apps/desktop/native/src/platform/host.rs` — added `HostRuntime::block_on_bounded`.
- `apps/desktop/native/src/transport/stream.rs` — added `STREAM_CONNECT_TIMEOUT` and single stale-`401` retry in `stream_sse`.
- `apps/desktop/native/src/features/mod.rs` — exported `pub mod chat;`.
- `apps/desktop/native/src/features/chat/{mod.rs,session.rs,chat_view.rs}` — barrel re-exports, turn-boundary & race-guard fixes, and complete Chat/Agent GPUI Kit UI.
- `apps/desktop/native/src/features/providers/{mod.rs,connections_view.rs,panel.rs}` — barrel re-exports, per-connection model caching, `reset_on_restart`, `"Use in chat"` (`ModelSelected`), and `AvailableModelsUpdated`.
- `apps/desktop/native/src/features/workspace/mod.rs` — embedded `ChatView`, global shortcuts (`Ctrl+,`, `Ctrl+/`, `Esc`), Settings/picker focus management, model syncing, and restart/stop wiring.
- `apps/desktop/native/tests/chat_session.rs` — `5` session/SSE/contract tests.
- `apps/desktop/native/tests/chat_ui.rs` — `8` GPUI Kit Chat/Agent UI integration tests.
- `apps/desktop/native/tests/ui.rs` — updated workspace chat tests (`10/10`) to drive `WorkspaceView::with_chat_actions`.
- `docs/gpui-migration/phase-6-report.md`, `docs/gpui-migration/evidence/{phase-6-chat.png,phase-6-agent.png}`, `docs/architecture-coverage.md`.

**Unchanged paths verified:** `apps/sidecar/**`, `packages/ai/**`, `apps/desktop/src/**`, `apps/desktop/src-tauri/**` (`git diff --stat -- apps/sidecar packages/ai apps/desktop/src apps/desktop/src-tauri` empty).

---

## 4. Automated Verification Results

All checks re-run cleanly on the final post-edit revision:

| Gate / Suite | Command | Exit | Observed Result | Status |
|---|---|---:|---|---|
| TypeScript typecheck | `bun run typecheck` | `0` | `packages/ai`, `apps/sidecar`, `apps/desktop`, `tsconfig.scripts.json` clean | **PASS** |
| Lint + skills + arch | `bun run lint` | `0` | 199 TS files clean; `skills-check` 0 violations; `check:arch` `fatal=0` (`advisory=2` pre-existing `packages/ai` intra-layer cycles) | **PASS** |
| Architecture tests | `bun test scripts/architecture/architecture.test.ts` | `0` | `15 pass, 0 fail` (`75` assertions) | **PASS** |
| Native Rust format | `cargo fmt --manifest-path apps/desktop/native/Cargo.toml --all -- --check` | `0` | clean | **PASS** |
| Native Clippy | `cargo clippy --manifest-path apps/desktop/native/Cargo.toml --locked --all-targets -j 2 -- -D warnings` | `0` | `0` warnings | **PASS** |
| Native Rust tests | `cargo test --manifest-path apps/desktop/native/Cargo.toml --locked -j 1` | `0` | `88 passed, 0 failed` (`lib`: 1, `chat_session`: 5, `chat_ui`: 8, `connections`: 9, `connections_ui`: 6, `lifecycle`: 6, `platform`: 12, `preferences`: 8, `providers_ui`: 7, `transport`: 16, `ui`: 10) | **PASS** |
| Legacy Tauri Rust tests | `cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml --locked -j 1` | `0` | `14 passed, 0 failed` (`lib`: 1, `lifecycle`: 8, `provider_vault_ipc`: 5) | **PASS** |
| Production panic ban | `rg -n "\.(unwrap\|expect)\(\|panic!\(" apps/desktop/native/src` | `1` (no matches) | `0` occurrences in production code | **PASS** |

> **Windows build note:** Default unfiltered `cargo` parallelism can hit Windows virtual-commit limits (`os error 1455`) during multi-target PDB linking; commands were executed with `-j 2` (check/clippy/build) and `-j 1` (tests).

---

## 5. Real Windows Window Verification (`GPUI_KIT_DRIVER=stdin`)

Built real binary (`cargo build --manifest-path apps/desktop/native/Cargo.toml --locked --features driver -j 2`) and launched `openagent-native.exe` (`GPUI_KIT_DRIVER=stdin`, `GPUI_KIT_DRIVER_SIZE=1000x700`) supervising the real Bun sidecar against an isolated `OPENAGENT_DATA_DIR`, `OPENAGENT_ENABLE_FIXTURE_TOOL=1`, and loopback mock Bifrost gateway (`docs/gpui-migration/evidence/mock-bifrost.ts`):

- **Window & runtime boot:** Opened `1000x700` native window; Settings reported `"Vault bridge Ready on 127.0.0.1:55409. Sidecar Running on 127.0.0.1:55411."`.
- **Provider connect & model select:** Connected `anthropic` in Settings (secret cleared on submit, never shown in UI), selected `Anthropic / anthropic-chat-model` via `Use in chat`, opened `id:model-picker` (`id:model-search`) and dismissed via `Esc`.
- **Chat send, stream, stop & next send:**
  - Sent `"Hello from Phase 6 Chat"` -> streamed `"Phase 0 baseline reply ok."`, status settled at `"18 tokens"`, `"2 message(s) sent"`, copy button rendered ([phase-6-chat.png](evidence/phase-6-chat.png)).
  - Sent `"LONG_TRANSCRIPT"`, clicked `id:stop` mid-stream -> settled to `"Ready"`, then immediately sent `"Next message after stop"` -> streamed and settled cleanly at `"18 tokens"`, `"6 message(s) sent"`.
- **Agent run, tool settlement, stop & next send:**
  - Switched to `Agent` (`id:mode-agent`), sent `"TOOL_ECHO"` -> sidecar executed `fixture_echo` (returned schema error `Unknown property "message"` matching `mock-bifrost.ts` `"message"` arg), tool row settled cleanly to `"fixture_echo · failed"` with expandable `tool-detail:call_phase0_1:1`, turn 2 settled at `"Agent verified tool output: phase0-echo complete."`, `"34 tokens"`, `"8 message(s) sent"` ([phase-6-agent.png](evidence/phase-6-agent.png)).
  - Clicked `New chat` -> `id:transcript-empty` restored.
  - Sent `"LONG_TRANSCRIPT"` in Agent mode -> clicked `id:stop` mid-stream -> settled `"Ready"`, then sent `"Agent followup after stop"` -> settled cleanly at `"18 tokens"`, `"4 message(s) sent"`.
- **Mock Bifrost traffic & clean shutdown:** `7` `/v1/chat/completions` requests recorded (`hasTools: false` for Chat turns, `hasTools: true` and turn-2 `hasToolResult: true` for Agent turns). `quit` closed the window (`appExited: true`, driver exit code `1`) with `0` surviving Bun sidecar child processes.

---

## 6. Remaining Issues, Rollback & Next Eligible Phase

- **Remaining issues:** None blocking Phase 6. Phase 0 `OPEN` items remain `OPEN`. Mock Bifrost's `TOOL_ECHO` fixture sends `{"message":"phase0-echo"}` to `fixture_echo`, exercising terminal `failed` tool handling + multi-turn Agent completion cleanly. Full workbench parity redesign, keyboard/contrast/200%-scale/reduced-motion audit, and performance regression comparison remain Phase 7 scope.
- **Safe Rollback:** Revert/remove Phase 6 edits in `apps/desktop/native/src/{app.rs,contracts/mod.rs,platform/host.rs,transport/stream.rs,features/mod.rs,features/workspace/mod.rs,features/chat/*,features/providers/*}`, `apps/desktop/native/tests/{chat_session,chat_ui,ui}.rs`, `docs/gpui-migration/phase-6-report.md`, `docs/gpui-migration/evidence/phase-6-*.png`, and the Phase 6 section of `docs/architecture-coverage.md`. Backend, AI SDK, and legacy desktop files remain untouched.
- **Next Eligible Phase:** **Phase 7 — Complete redesign and parity review** (awaiting user review and explicit approval before starting).
