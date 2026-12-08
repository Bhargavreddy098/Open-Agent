# Chat Session Contract

**Feature**: `005-swiss-workbench-ui` | **Date**: 2026-12-08

**Applies to**: `apps/desktop/src/chat-session.ts` (new), `App.tsx`, `ChatPanel.tsx`, `ChatView.tsx`, `ComposerModelPicker.tsx`.

This contract defines the App-owned chat session hook that lets Chat unmount while Settings is open without losing the conversation, draft, usage, selection, or an in-flight stream. It consumes the existing `SidecarClient.streamChat` contract without modification.

---

## 1. Hook Surface

```ts
export interface ChatTarget {
  readonly providerId: string
  readonly model: string
}

export type ChatStreamStatus = "idle" | "streaming"

export interface ChatSessionState {
  readonly messages: ReadonlyArray<ChatMessage>
  readonly draft: string
  readonly usage: TokenUsage | undefined
  readonly status: ChatStreamStatus
  readonly activeAssistantMessageId: string | undefined
}

export interface ChatSession extends ChatSessionState {
  readonly setDraft: (value: string) => void
  readonly send: (target: ChatTarget | undefined, prompt: string) => Promise<void>
  readonly stop: (reason?: "user" | "navigation" | "reset" | "restart" | "unmount") => void
  readonly reset: () => void
}

export function useChatSession(deps: {
  readonly client: () => SidecarClient | undefined
  readonly onStreamError?: (error: SidecarSseError) => void
}): ChatSession
```

`TokenUsage` is the existing finish-event shape:

```ts
export interface TokenUsage {
  readonly inputTokens?: number
  readonly outputTokens?: number
  readonly totalTokens?: number
}
```

| ID | Rule |
|---|---|
| CS-01 | The hook is mounted exactly once, in `App`, above the surface switch. `ChatPanel` receives it as a prop and never owns transcript, draft, usage, status, or `AbortController`. |
| CS-02 | The hook retains all state while `ChatPanel` is unmounted for Settings. It does not depend on any DOM node, scroll container, or mounted component. |
| CS-03 | `send` is a no-op unless all hold: `target` is defined and usable, `prompt.trim()` is non-empty, `status === "idle"`, and `client()` returns a client. |
| CS-04 | At most one stream may be active. A second `send` while streaming is ignored (the composer shows `Stop`, not `Send`). |
| CS-05 | The hook never imports `@openagent/ai` or any AI SDK type. It uses only `ChatMessage`, `StreamEvent`, `SidecarSseError`, `TokenUsage`, and `SidecarClient` from the desktop transport layer. |

---

## 2. Send Algorithm

```text
send(target, prompt):
  1. Guard: target usable, prompt.trim() non-empty, status idle, client present.
  2. Build history = messages
       .filter(m => m.content.trim() !== "" && m.isStreaming !== true)
       .map(m => ({ role: m.role, content: m.content }))
  3. Create request:
       provider = target.providerId, model = target.model
       if history.length > 0: messages = [...history, { role: "user", content: trim }]
       else:                  prompt = trim
  4. Append user message { id: uuid, role: "user", content: trim }.
  5. Append assistant placeholder { id: uuid, role: "assistant", content: "", isStreaming: true }.
  6. status = streaming; activeAssistantMessageId = placeholder.id;
     draft = ""; usage = undefined; controller = new AbortController().
  7. await client.streamChat(request, {
       signal: controller.signal,
       onEvent: event => dispatch(event, placeholder.id, controller)
     })
  8. finally: if this controller is still current:
       status = idle; activeAssistantMessageId = undefined; controller = undefined;
       mark placeholder isStreaming = false.
```

**Multi-turn rule**: Once any completed user turn exists, the request uses `messages` rather than `prompt`. The in-flight assistant placeholder and empty assistant messages are excluded. Reasoning events are not replayed into history.

**Request identity**: Each send captures a locally generated `requestId` (`crypto.randomUUID()`), also used as the assistant message ID. A callback applies only if `requestId === activeRequestId` and the controller is still current; otherwise the event is discarded. This prevents aborted or replaced requests from mutating state.

---

## 3. Event Handling

| Event | Handling |
|---|---|
| `text-start` | No visible change; keep placeholder streaming. |
| `text-delta` | Append `event.text` to the placeholder's `content` in arrival order. Ignore stale request IDs. |
| `text-end` | No visible change; keep placeholder streaming until `finish` or stream end. |
| `reasoning-start/delta/end` | Not rendered and not stored in message content. May be ignored entirely; never mixed into visible text. |
| `finish` | Store `event.usage` if present; mark placeholder complete; `status = idle`. A finish reason that indicates error should still terminate cleanly. |
| `error` | Attach `event.error` to the affected assistant message; stop the stream; `status = idle`; keep any partial content. |
| Unexpected EOF / post-response disconnect | Stream terminates without `finish`, without `event: error`, and without intentional abort → attach `STREAM_INTERRUPTED` (`kind: "transport"`) to the affected assistant message while preserving partial content; `status = idle`. |
| Unknown type | Ignore without throwing. |
| Transport rejection | Attach a synthesized `SidecarSseError` (`kind: "transport"`, readable `message`, `isRetryable` when the failure is network-like) to the placeholder; `status = idle`. |
| Abort rejection | Do not attach an error when the abort came from `stop`/`reset`/unmount. Mark placeholder complete and idle. |

**Invariants**:
- Deltas appear in the order received; no re-sorting, batching, or duplicate application.
- The transcript is never re-rendered from a server snapshot; only incremental events mutate it.
- Structured errors do not replace partial content.
- No error is thrown into React rendering; all failures become message or banner state.

---

## 4. Stop, Reset, Unmount

| Trigger | Behavior |
|---|---|
| `Stop` button or `Esc` in Chat | `stop("user")`: abort controller, clear timer-free state, mark placeholder complete, `status = idle`, no error banner. Stale chunks discarded by request identity. |
| `New Chat` | `reset()`: abort any active stream, clear messages, draft, usage, and errors, `status = idle`; preserve the App-owned model selection. |
| Sidecar restart | App calls `stop("restart")` before `restartSidecar`; transcript retained. |
| App unmount | Effect cleanup calls `stop("unmount")`; abort controller; no state update after unmount. |
| Settings open/close | No session action. Stream continues and reattaches. |

| ID | Rule |
|---|---|
| CS-06 | Abort must propagate to the underlying `fetch` within 1 second; the client receives the signal through `StreamChatOptions.signal`. |
| CS-07 | `stop` and `reset` are idempotent and safe when no stream is active. |
| CS-08 | State updates after abort are suppressed by request identity, not by a timer. |
| CS-09 | On unmount, no timers, readers, or controllers remain. The hook performs no async work outside an active send. |

---

## 5. Surface Preservation

When the user opens Settings mid-stream:

1. `App` keeps the hook mounted and passes no new props to it.
2. `ChatPanel` unmounts; its scroll position is not preserved (acceptable) but message content, draft, usage, and status are.
3. Stream callbacks continue to update the hook's state.
4. Returning to Chat renders the current transcript, including deltas received while hidden. The view scrolls to the latest message if it was following the tail.
5. No second request is issued on return. The stream's request identity is unchanged.

| ID | Assertion |
|---|---|
| CS-10 | Opening Settings during a stream causes zero additional `fetch` calls. |
| CS-11 | Closing Settings re-renders all deltas received while hidden, in order, with no duplication. |
| CS-12 | Draft text typed before opening Settings is still in the composer on return. |
| CS-13 | Usage received while hidden is displayed on return. |
| CS-14 | `Esc` in Settings returns to Chat without aborting the stream; `Esc` in Chat aborts it. |

---

## 6. Target Resolution and Reconciliation

`App` owns the explicit selection:

```ts
export interface ChatModelSelection {
  readonly provider: string
  readonly model: string
}
```

The effective target is derived on each render, never persisted:

```text
resolveTarget(providers, selection, catalogs):
  1. If selection?.provider is connected and supports selection.model:
       return { providerId: selection.provider, model: selection.model }
  2. If selection?.provider is connected and its catalog/default has models:
       return { providerId: selection.provider, model: firstUsableModel }
  3. First connected provider in roster order with a usable model:
       return { providerId, model: firstUsableModel }
  4. Otherwise: undefined
```

`firstUsableModel` = selected model if the catalog contains it; else catalog first model; else provider `defaultModel`; else undefined.

| ID | Rule |
|---|---|
| CS-15 | A provider with status `disconnected`, `error`, or `expired` is never an effective target. |
| CS-16 | Loading or refreshing another provider's catalog never changes a usable explicit selection. |
| CS-17 | `Save & Fetch Models` sets the explicit selection to the first fetched model only when the previous effective target was `undefined`. |
| CS-18 | `Use in Chat` sets the explicit selection unconditionally, then returns to Chat. |
| CS-19 | Disconnecting the selected provider clears its catalog; the derived target falls back to another connected provider or to `undefined`. An in-flight stream is stopped before disconnect completes. |
| CS-20 | If no target is usable, the composer is disabled with an explanation and the empty state routes to `Settings → Models`. |

---

## 7. Rendering Contract for `ChatView`

| State | Rendering |
|---|---|
| No messages | Compact empty state: one heading, one sentence explaining that a connected provider and model are required, and a `Set up a provider` action routing to Settings/Models. |
| Messages present | Ordered list; user messages right-aligned pane blocks; assistant messages show quiet `provider / model` provenance caption from immutable start-time metadata, Markdown with code Copy. |
| Assistant streaming with no text yet | Spinner plus `Waiting for reply`. |
| Assistant streaming with text | Text plus a subtle `Streaming` status; `aria-live="polite"`. |
| Assistant error | `Banner` (`role="alert"`) inside the assistant message with title, message, optional code/status, and retryability text; partial content remains above. |
| Usage available | Top-bar counter only; never fabricated. |
| Long code/URLs | Horizontal scroll inside the code block or value container; no page-level horizontal scroll. |

| ID | Rule |
|---|---|
| CS-21 | The view auto-follows the tail while the user is at the bottom; it does not yank the viewport if the user has scrolled up. |
| CS-22 | Message keys use the message `id`; streaming updates preserve DOM identity to avoid re-mount flicker. |
| CS-23 | The composer's `isStopShown` is true iff `status === "streaming"`. |
| CS-24 | `Enter` sends; `Shift+Enter` newlines; composition events are respected. |
| CS-25 | The model picker lists only connected providers and their loaded models; it never offers a disconnected provider and is disabled while a response stream is active. |

---

## 8. Error Taxonomy

| Kind | Example | Presentation |
|---|---|---|
| `transport` | Network failure, sidecar unreachable | Assistant banner: "Could not reach the local runtime" + retryable hint |
| `sidecar` | HTTP error envelope with code/message | Banner with code and message |
| `stream` | SSE `error` event | Banner with kind/message; partial content kept |
| `abort` | User stop | No banner; message ends cleanly |
| `restart` | Stream interrupted by restart | Banner: "Response stopped while the local runtime restarted" |

No error message includes a credential, token, request body, or provider secret.

---

## 9. Test Obligations

- `chat-session.test.tsx`: send guards, multi-turn payload, delta ordering, finish usage, structured error, abort, reset, unmount cleanup, and CS-10–CS-14 preservation.
- `chat-streaming.test.tsx`: `Esc`, `Enter`/`Shift+Enter`, Stop button, stale-chunk discard, error banner, restart interruption.
- `workbench-layout.test.tsx`: composer picker placement and target chip.
- `provider-ui.test.tsx`: CS-17–CS-19 selection reconciliation through save/fetch and disconnect.
