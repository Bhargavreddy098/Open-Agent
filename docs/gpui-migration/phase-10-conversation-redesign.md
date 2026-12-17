# Conversation surface redesign

> **Scope:** `apps/desktop/native/src/features/chat/**`, the chat contracts it owns, and its tests. Sidecar, `packages/ai`, Bifrost, Hound, provider connections and the host runtime are untouched.
> **Evidence revision:** working tree on `feature/freehand-integration` (uncommitted, together with the in-progress Hound web-tool work).

## Goal

Make the conversation read like a finished product instead of a debug inspector: calm typography, assistant answers on the canvas, activity as human-readable steps in execution order, a dedicated Sources surface, diagnostics behind Details, and a composer that stays out of the way. No backend capability was removed or re-implemented.

## What changed

### Data shape first

| Type | Change | Why |
|---|---|---|
| `AgentToolCallEntry.text_offset` (contracts) | Length of assistant text already accumulated when the call started. | Anchors each call between the text before and after it, so activity renders in execution order without a second timeline store. |
| `ChatMessage.usage` (contracts) | The usage the sidecar reported for that response. | Response details are per response; the session-level `usage()` stays for compatibility. |
| `ChatSession::revision` | Bumped on every transcript mutation. | Lets the view cache a transcript snapshot and rebuild it only when the conversation changes. |

### Module boundaries

| Module | Responsibility | Depends on |
|---|---|---|
| `presentation.rs` | Pure derivation: turn blocks (text and activity in recorded order), tool presentation for `web_search`/`web_fetch`/any tool, source collection and deduplication, response details, error notices, live status. | `contracts` only |
| `turn.rs` | One transcript row: user bubble, assistant canvas, action bar, Response details. | `presentation`, `activity`, `sources`, `markdown` |
| `activity.rs` | Reusable activity group and call rows, inspectable results and payloads. | `presentation` |
| `sources.rs` | Read pages and search results, open/copy actions through the existing validated URL opener. | `presentation`, `activity` |
| `markdown.rs` | One Markdown policy: type scale, code block language + Copy corner, scrollable tables. | GPUI Kit `TextView` |
| `chat_view.rs` | Session, transport, composer, scrolling, disclosure state. | all of the above |

The UI never infers lifecycle from text: every label, count, source and detail comes from recorded events or tool payloads. No fabricated progress, citations or counts.

### Activity and sources

- `web_search` shows `Searching the web` with the query while running, `Searched the web · N results` when the recorded output has results, and `Couldn't search the web` on failure.
- `web_fetch` shows `Reading vercel.com`, then `Read <page title>`; failed calls read `Couldn't read <domain>` with one readable sentence.
- Consecutive calls form one group: `Researching the web` while running, `Researched N sources` when pages were fetched, `Searched the web · N queries` when only searches ran, `Ran N tools` for other tools. Groups start collapsed when complete and stay open while running or when something failed.
- Expanding a call shows the query and readable results, or the page URL/title/status with Open and Copy link. Raw payloads are bounded and fetched page text is replaced by its length.
- Sources lists **Read pages** (completed `web_fetch`) and **Search results** (search hits not fetched), deduplicated by host + path + query with `www.` normalised away. Site indicators are monogram tiles; no network favicon requests.

### Streaming

- Text still accumulates in `ChatSession`; the final rendered text is exactly the accumulated content (asserted across partial Markdown chunks in `tests/chat_research.rs`).
- GPUI Kit's `TextView` handles incremental Markdown and its own stream fade; only the streaming block fades, completed messages render static.
- A transcript snapshot is cached by session revision, so frames that do not change the conversation do not clone it; stream events remeasure only the last row.
- Incomplete fences, tables, links and emphasis resolve as text arrives because the renderer reparses incrementally; nothing is rewritten or delayed.

### Composer and scrolling

- The composer is a single bordered surface: auto-growing textarea, Chat/Agent segmented control, model picker, and a round send button (Stop while streaming). Focus uses the theme ring; the picker now opens upward from the bottom dock.
- Scrolling stays with GPUI Kit's `MessageScroller` (tail following, jump-to-latest, bottom fade); expanding activity or sources remeasures rows instead of jumping.

## Files

Added: `src/features/chat/{presentation.rs,activity.rs,sources.rs,markdown.rs,turn.rs}`, `tests/chat_research.rs`, `docs/gpui-migration/evidence/run-chat-redesign.py`, evidence screenshots and `chat-redesign-runtime.json`.

Modified: `src/contracts/mod.rs`, `src/features/chat/{chat_view.rs,mod.rs,session.rs}`, `tests/chat_ui.rs`.

## Verification

| Gate | Result |
|---|---|
| `cargo fmt --all -- --check` | clean |
| `cargo clippy --locked --all-targets -- -D warnings` | 0 warnings |
| `cargo test --locked -j 2` | 178 passed, 0 failed, 1 ignored (Docker-only gateway container test) |
| `bun run lint` (lint + skills + architecture) | exit 0, `fatal=0 advisory=2` (unchanged pre-existing SDK cycles) |
| New unit tests (`presentation`) | ordering, grouping, running/done/failed labels, source separation and dedup, details rows, error notices, inspection bounds |
| New UI tests (`chat_research`) | real window: research turn activity order, sources and details; failed fetch + cancellation keeps partial answer; streamed Markdown matches accumulated text; user bubble alignment and composer geometry; refused send keeps draft |
| Real window driver (`run-chat-redesign.py`) | empty state, composer inside 1000×720 (728×109.6) and 760×560 (656×109.6), inline error `Connect a provider and pick a model first.`, mode switch, dark and light frames, zero orphan sidecars, screenshots `chat-redesign-{dark,light,shell}.png` |

Not measured: no before/after frame-time benchmark was run. The only performance claims are structural (snapshot caching by revision, per-row remeasure, no full-transcript re-clone per frame).

## Screenshots

- `docs/gpui-migration/evidence/chat-redesign-dark.png` and `chat-redesign-light.png` (1000×720, empty state plus composer).
- `docs/gpui-migration/evidence/chat-redesign-shell.png` (760×560).
- The captured window was not visually inspected by a model in this session; layout evidence rests on measured bounds and the headless UI tests.

## Limitations and open items

1. **Live web research in the real window was not re-run.** Hound is not provisioned in this environment, so `web_search`/`web_fetch` rendering is proven against recorded sidecar SSE frames in `tests/chat_research.rs`, not a live Hound call. The sidecar/Hound path itself is unchanged.
2. **The loopback mock gateway stops earlier than chat.** `run-phase-7-chat-perf.py` now reaches `provider connection: recovery-required` before any chat request with or without this redesign (verified by running the unchanged phase-7 harness); the mock/tooling mismatch is pre-existing in the uncommitted backend work.
3. **Inline citations.** The model output carries no citation references, so the UI ships an honest Sources list. Precise inline badges need a sidecar contract that maps answer spans to fetched sources.
4. **Syntax highlighting.** `gpui-kit` is built without the `syntect`/`tree-sitter` features, so code blocks are monospace with a language label and Copy, not coloured.
5. **Code blocks wrap long lines** rather than scrolling horizontally; vertical scrolling for tall blocks is enabled through the Markdown style.
6. **Images in Markdown** use the renderer's default handling; no external favicon or preview request is made by the conversation UI.

## Deviations from earlier behaviour

- `chat-status` now exists only while a response is streaming (live state) instead of showing token counts permanently; usage moved to Response details, and two `chat_ui` assertions were updated accordingly.
- Completed tool groups start collapsed, so the old `tool:{id}:{turn}` row requires expanding its group first; `chat_ui` was updated.
- The model picker popover anchors above its trigger (`Anchor::BottomLeft`) so the bottom-docked composer does not get covered by the list.
