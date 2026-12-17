# A · ACP v1 contract

FR-004–006, NFR-002. [D3](../research.md) and [state transitions](../data-model.md) govern delivery. The feature index exposes typed Promise operations with AbortSignal and an ordered async update subscription. The supervisor invokes initialize exactly once.

## Wire

Use UTF-8 JSON-RPC 2.0 objects terminated by LF. Count raw bytes before decoding. MAX_FRAME_BYTES = 16 × 1024 × 1024 excluding LF, inbound and outbound. Accumulate bounded slices through split multibyte sequences, iterate all complete lines and decode strictly. Skip invalid UTF-8, malformed JSON and invalid envelopes at the next LF with category counters. Oversize is terminal even before LF. Partial EOF is a transport failure. Do not accept batches or dispatch inbound commands.

Requests carry jsonrpc, id, method and params. Responses require a matching positive safe integer id and exactly one method-specific result or error with integer code and string message. Map errors to sanitized local categories. Reject invalid matching results. Ignore duplicate and unknown IDs. Notifications omit id. Allocate monotonically from 1, retiring the connection before exhaustion.

| Method | Parameters | Result and timeout |
| --- | --- | --- |
| initialize | protocolVersion 1, clientCapabilities {} | protocolVersion strictly numeric 1, agentInfo.name freehand, version 0.1.5, agentCapabilities.loadSession true. Remaining startup deadline. |
| session/new | cwd existing canonical absolute Linux fixture directory, mcpServers [] | {sessionId} within 10 s |
| session/load | same fields plus sessionId matching `^[A-Za-z0-9][A-Za-z0-9_.-]*$` | {} within 30 s. Register replay before sending. |
| session/prompt | sessionId and nonempty prompt array of {type:"text", text} with nonblank content | {stopReason} in end_turn, refusal, max_turn_requests, max_tokens, cancelled within 120 s |
| session/cancel | sessionId | Notification, no pending entry or reply expected |
| session/update | sessionId and update object | Inbound notification only |

For handshakeOnly follow the [worker mode rules](worker.md#startup-modes-and-containment) and reject prompts. In bridge mode before load, require the known session in the leased home, matching workdir, model, provider, api_key_env and active relay origin. Reject symlinks, unexpected accounts, request overrides or stale ports. Do not silently rewrite saved history. A failed load invalidates that replay epoch. No reload during a prompt.

## Updates and flow control

Discriminate update.sessionUpdate. agent_message_chunk, agent_thought_chunk and user_message_chunk carry content with type text and text string. User replay can include image with mimeType and base64 data. tool_call includes toolCallId, title, kind, status and rawInput. tool_call_update includes toolCallId, status and nested content entries of type content holding text blocks. Replace cumulative tool output by ID. Preserve in_progress, completed and failed states. Keep content inert.

Use one serialized writer, up to 64 pending calls and a 16 MiB queued write cap excluding delimiters. Reject excess before sending. Drain stdout concurrently with calls. Bound queued notifications by 128 entries and 32 MiB of source bytes. Pause at capacity with at most one bounded frame in assembly. If blocked for 4 s, terminate with overload and reject pending calls. Keep cancellation independent of the consumer queue. Measure high-water counts in fixture tests.

Timeout or abort settles a caller once. Remove unsent work. For a sent prompt, session/cancel, timeout and run AbortSignal enter the same out-of-band host callback. First mark the turn closed to admissions and synchronously abort every active Attempt.abortController for that run, including the signal passed to upstream fetch. Recheck after credential lookup. Suppress further updates and schedule a single priority cancel notification ahead of queued writes at the next frame boundary. Never await stdout consumption, relay data queues, stdin drain or a cancel acknowledgement to start abort. A blocked pipe cannot delay local abort. Measure SC-005 from the caller event to upstream disconnect within two seconds with both queues full. Keep its ID for up to 2 s to drain the terminal response, then retire the worker if still ambiguous. No automatic prompt replay. Other sessions remain usable until connection failure. Test the pinned [upstream fixtures](../../../third_party/freehand/tests/test_acp.py) against the TypeScript schemas.
