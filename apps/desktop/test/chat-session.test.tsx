import { ensureDomGlobals } from "./dom-env.ts"

ensureDomGlobals()

const { cleanupDesktopTest } = await import("./setup.ts")
const { afterEach } = await import("bun:test")
afterEach(cleanupDesktopTest)
const { describe, expect, test } = await import("bun:test")
const { act, fireEvent, render, renderHook, waitFor, within } = await import("@testing-library/react")
const { App } = await import("../src/App.tsx")
const { useChatSession } = await import("../src/features/chat/index.ts")
const { createSidecarClient } = await import("../src/transport/index.ts")
const { Theme } = await import("@astryxdesign/core/theme")
const { themes, defaultThemeSlug, themeModes } = await import("../src/astryx-themes.ts")
import type {
  ChatStreamRequest,
  SidecarClient,
  SidecarIpcBridge,
} from "../src/transport/index.ts"
import type { ProviderSummary, SidecarConnection, SidecarStatus, StreamEvent } from "../src/contracts/index.ts"

const encoder = new TextEncoder()

function createControlledStream(onCancel?: () => void): {
  readonly response: Response
  readonly push: (chunk: string) => void
  readonly close: () => void
} {
  let controller!: ReadableStreamDefaultController<Uint8Array>
  const stream = new ReadableStream<Uint8Array>({
    start(c) {
      controller = c
    },
    cancel() {
      onCancel?.()
    },
  })
  return {
    response: new Response(stream, {
      status: 200,
      headers: { "Content-Type": "text/event-stream; charset=utf-8" },
    }),
    push: (chunk: string) => controller.enqueue(encoder.encode(chunk)),
    close: () => controller.close(),
  }
}

const createFetchStub = (
  impl: (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit) => Promise<Response>,
): typeof globalThis.fetch => Object.assign(impl, { preconnect: (): void => {} })

describe("App-owned chat session (US1)", () => {
  test("enforces send guards, multi-turn payload, delta ordering, reasoning exclusion, and finish-only usage", async () => {
    const sentRequests: Array<ChatStreamRequest> = []
    let capturedOnEvent: ((event: StreamEvent) => void) | undefined
    let resolveStream: (() => void) | undefined
    let abortCount = 0

    const mockClient = {
      streamChat: async (request, options) => {
        sentRequests.push(request)
        options.signal.addEventListener("abort", () => {
          abortCount += 1
        })
        capturedOnEvent = options.onEvent
        await new Promise<void>((resolve) => {
          resolveStream = resolve
        })
      },
    } as SidecarClient

    const { result, unmount } = renderHook(() => useChatSession({ client: () => mockClient }))

    // Empty / missing target guards
    await act(async () => {
      await result.current.send(undefined, "Hello")
      await result.current.send({ providerId: "bifrost", model: "gpt-4o" }, "   ")
    })
    expect(sentRequests).toHaveLength(0)

    // First turn uses prompt
    let pendingSend!: Promise<void>
    await act(async () => {
      pendingSend = result.current.send({ providerId: "bifrost", model: "gpt-4o" }, "  First turn  ")
    })
    expect(result.current.status).toBe("streaming")
    expect(sentRequests[0]).toEqual({ connectionId: "bifrost", model: "gpt-4o", prompt: "First turn" })

    // Duplicate send while streaming is ignored
    await act(async () => {
      await result.current.send({ providerId: "bifrost", model: "gpt-4o" }, "Second concurrent")
    })
    expect(sentRequests).toHaveLength(1)

    // Reasoning events never leak into visible message content; text-deltas stay ordered
    await act(async () => {
      capturedOnEvent?.({ type: "reasoning-start", id: "r1" })
      capturedOnEvent?.({ type: "reasoning-delta", id: "r1", text: "secret chain of thought" })
      capturedOnEvent?.({ type: "reasoning-end", id: "r1" })
      capturedOnEvent?.({ type: "text-delta", id: "t1", text: "Hello " })
      capturedOnEvent?.({ type: "text-delta", id: "t1", text: "world" })
      capturedOnEvent?.({
        type: "finish",
        finish: { reason: "stop" },
        usage: { inputTokens: 10, outputTokens: 5, totalTokens: 15 },
      })
      resolveStream?.()
      await pendingSend
    })

    expect(result.current.status).toBe("idle")
    expect(result.current.messages).toHaveLength(2)
    expect(result.current.messages[1]?.content).toBe("Hello world")
    expect(result.current.usage).toEqual({ inputTokens: 10, outputTokens: 5, totalTokens: 15 })

    // Second turn sends multi-turn messages array, clears prior usage and never fabricates missing usage
    await act(async () => {
      pendingSend = result.current.send({ providerId: "bifrost", model: "gpt-4o" }, "Follow up")
    })
    expect(result.current.usage).toBeUndefined()
    expect(sentRequests[1]).toEqual({
      connectionId: "bifrost",
      model: "gpt-4o",
      messages: [
        { role: "user", content: "First turn" },
        { role: "assistant", content: "Hello world" },
        { role: "user", content: "Follow up" },
      ],
    })

    await act(async () => {
      capturedOnEvent?.({ type: "text-delta", id: "t2", text: "Done" })
      capturedOnEvent?.({ type: "finish", finish: { reason: "stop" } })
      resolveStream?.()
      await pendingSend
    })
    expect(result.current.usage).toBeUndefined()

    // Unmount aborts any active stream
    await act(async () => {
      void result.current.send({ providerId: "bifrost", model: "gpt-4o" }, "Aborted on unmount")
    })
    expect(result.current.status).toBe("streaming")
    unmount()
    expect(abortCount).toBe(1)
  })

  test("preserves draft, transcript, usage, and continues in-flight stream while Settings is open", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50300", token: "tok-session" }
    const status: SidecarStatus = { state: "running", port: 50300, restartCount: 0, lastError: null }
    const provider: ProviderSummary = {
      providerId: "bifrost",
      name: "Bifrost",
      source: "builtin",
      authMode: "apiKey",
      supportedAuthModes: ["apiKey"],
      status: "connected",
      defaultModel: "gpt-4o",
    }

    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => conn,
      openExternalUrl: async () => {},
    }

    let chatFetchCount = 0
    let abortSignals = 0
    let streamHandle!: ReturnType<typeof createControlledStream>
    const fetchMock = createFetchStub(async (input, init) => {
      const path = new URL(String(input)).pathname
      if (path === "/v1/provider-connections") return Response.json({ connections: [provider].map(connectionFixture) })
      if (path === "/v1/provider-connections/bifrost/models") {
        return Response.json({
          stale: false, providerId: "bifrost",
          models: [{ id: "gpt-4o", name: "GPT-4o", provider: "bifrost", kind: "language" }],
          fetchedAt: Date.now(),
          source: "remote",
        })
      }
      if (path === "/v1/chat/stream") {
        chatFetchCount += 1
        init?.signal?.addEventListener("abort", () => {
          abortSignals += 1
        })
        streamHandle = createControlledStream()
        return streamHandle.response
      }
      return new Response(null, { status: 404 })
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={ipc} fetchImpl={fetchMock} />
      </Theme>,
    )

    await chooseFixtureModel(view)
    await waitFor(() => expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("Bifrost / gpt-4o"))
    const prompt = (await view.findByPlaceholderText("Ask OpenAgent…")) as HTMLTextAreaElement
    fireEvent.change(prompt, { target: { value: "Stream across surfaces" } })
    fireEvent.click(view.getByLabelText("Send"))

    await waitFor(() => expect(chatFetchCount).toBe(1))
    act(() => {
      streamHandle.push('event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"Part 1 "}\n\n')
    })
    expect(await view.findByText("Part 1")).toBeTruthy()

    // Type next draft before opening Settings
    const activePrompt = view.getByLabelText(/prompt/i) as HTMLTextAreaElement
    fireEvent.change(activePrompt, { target: { value: "Draft kept across Settings" } })

    // Open Settings via Ctrl+, -> the dialog opens over Chat, the stream continues
    // with zero new fetches, and the transcript stays mounted behind it.
    fireEvent.keyDown(window, { key: ",", ctrlKey: true })
    const settingsDialog = await view.findByRole("dialog", { name: "Settings" })
    expect(settingsDialog).toBeTruthy()
    expect(view.getByLabelText("Conversation")).toBeTruthy()
    expect(abortSignals).toBe(0)

    act(() => {
      streamHandle.push('event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"Part 2"}\n\n')
      streamHandle.push(
        'event: finish\ndata: {"type":"finish","finish":{"reason":"stop"},"usage":{"totalTokens":42}}\n\n',
      )
      streamHandle.close()
    })

    // Return to Chat via Esc (Settings Esc does not abort the stream)
    fireEvent.keyDown(document, { key: "Escape" })
    await waitFor(() => expect(Boolean(view.queryByRole("dialog", { name: "Settings" }))).toBe(false))
    expect(chatFetchCount).toBe(1)
    expect(await view.findByText("Part 1 Part 2")).toBeTruthy()
    expect(view.getByText("42 tokens")).toBeTruthy()
    expect((view.getByLabelText(/prompt/i) as HTMLTextAreaElement).value).toBe("Draft kept across Settings")

    // Start another stream and press Esc in Chat -> aborts cleanly
    fireEvent.click(view.getByLabelText("Send"))
    await waitFor(() => expect(chatFetchCount).toBe(2))
    const chatSidebar = within(view.getByLabelText("Navigation"))
    expect(chatSidebar.getByRole("button", { name: "New Chat" })).toBeTruthy()
    fireEvent.keyDown(window, { key: "Escape" })
    await waitFor(() => expect(abortSignals).toBe(1))
    view.unmount()
  })

  test("surfaces STREAM_INTERRUPTED on missing finish, abrupt EOF, and post-response network disconnect while keeping intentional abort and event:error clean", async () => {
    // 1. Missing finish after partial text-delta
    let onEventFn: ((event: StreamEvent) => void) | undefined
    let finishStream!: () => void
    const partialNoFinishClient = {
      streamChat: async (_req, options) => {
        onEventFn = options.onEvent
        await new Promise<void>((resolve) => {
          finishStream = resolve
        })
      },
    } as SidecarClient

    const hook1 = renderHook(() => useChatSession({ client: () => partialNoFinishClient }))
    let pending!: Promise<void>
    await act(async () => {
      pending = hook1.result.current.send({ providerId: "bifrost", model: "gpt-4o" }, "Partial EOF")
    })
    await act(async () => {
      onEventFn?.({ type: "text-delta", id: "t1", text: "Partial reply" })
      finishStream()
      await pending
    })
    expect(hook1.result.current.status).toBe("idle")
    expect(hook1.result.current.messages[1]?.content).toBe("Partial reply")
    expect(hook1.result.current.messages[1]?.error).toMatchObject({
      kind: "transport",
      code: "STREAM_INTERRUPTED",
      isRetryable: true,
    })
    hook1.unmount()

    // 2. Abrupt EOF immediately after HTTP 200 headers (0 deltas, 0 finish)
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50301", token: "tok-eof" }
    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => ({ state: "running", port: 50301, restartCount: 0, lastError: null }),
      restartSidecar: async () => conn,
    }
    const eofFetch = createFetchStub(async () => {
      const stream = new ReadableStream<Uint8Array>({
        start(c) {
          c.close()
        },
      })
      return new Response(stream, {
        status: 200,
        headers: { "Content-Type": "text/event-stream; charset=utf-8" },
      })
    })
    const eofClient = createSidecarClient({ ipc, fetchImpl: eofFetch })
    const hook2 = renderHook(() => useChatSession({ client: () => eofClient }))
    await act(async () => {
      await hook2.result.current.send({ providerId: "bifrost", model: "gpt-4o" }, "Empty EOF")
    })
    expect(hook2.result.current.status).toBe("idle")
    expect(hook2.result.current.messages[1]?.error).toMatchObject({
      kind: "transport",
      code: "STREAM_INTERRUPTED",
      isRetryable: true,
    })
    hook2.unmount()

    // 3. Post-response network disconnect mid-stream (ReadableStream errors after HTTP 200 + partial delta)
    let seenSidecarContentType: string | null = null
    let seenSidecarBody = ""
    const disconnectFetch = createFetchStub(async (input, init) => {
      const headers = input instanceof Request ? input.headers : new Headers(init?.headers)
      seenSidecarContentType = headers.get("content-type")
      seenSidecarBody = typeof init?.body === "string" ? init.body : ""
      if (seenSidecarContentType !== "application/json") {
        return new Response(JSON.stringify({ error: { code: "UNSUPPORTED_MEDIA_TYPE", message: "HTTP 415" } }), {
          status: 415,
          headers: { "content-type": "application/json" },
        })
      }
      let sentFirstChunk = false
      const stream = new ReadableStream<Uint8Array>({
        pull(c) {
          if (!sentFirstChunk) {
            sentFirstChunk = true
            c.enqueue(encoder.encode('event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"Before drop"}\n\n'))
            return
          }
          c.error(new Error("socket closed abruptly"))
        },
      })
      return new Response(stream, {
        status: 200,
        headers: { "Content-Type": "text/event-stream; charset=utf-8" },
      })
    })
    const disconnectClient = createSidecarClient({ ipc, fetchImpl: disconnectFetch })
    const hook3 = renderHook(() => useChatSession({ client: () => disconnectClient }))
    await act(async () => {
      await hook3.result.current.send({ providerId: "bifrost", model: "gpt-4o" }, "Network drop café 🚀")
    })
    expect<string | null>(seenSidecarContentType).toBe("application/json")
    expect(JSON.parse(seenSidecarBody)).toMatchObject({ prompt: "Network drop café 🚀" })
    expect(hook3.result.current.status).toBe("idle")
    expect(hook3.result.current.messages[1]?.content).toBe("Before drop")
    expect(hook3.result.current.messages[1]?.error).toMatchObject({
      kind: "transport",
      code: "STREAM_INTERRUPTED",
      isRetryable: true,
    })
    hook3.unmount()

    // 4. Intentional stop("user") settles without STREAM_INTERRUPTED
    let resolveAborted!: () => void
    const abortableClient = {
      streamChat: async (_req, options) => {
        await new Promise<void>((resolve) => {
          resolveAborted = resolve
          options.signal.addEventListener("abort", () => resolve(), { once: true })
        })
      },
    } as SidecarClient
    const hook4 = renderHook(() => useChatSession({ client: () => abortableClient }))
    let abortPending!: Promise<void>
    await act(async () => {
      abortPending = hook4.result.current.send({ providerId: "bifrost", model: "gpt-4o" }, "User stop")
    })
    await act(async () => {
      hook4.result.current.stop("user")
      resolveAborted()
      await abortPending
    })
    expect(hook4.result.current.status).toBe("idle")
    expect(hook4.result.current.messages[1]?.error).toBeUndefined()
    hook4.unmount()

    // 5. Structured event:error without finish preserves original error (no duplicate STREAM_INTERRUPTED)
    let onErrEvent: ((event: StreamEvent) => void) | undefined
    let resolveErrStream!: () => void
    const errClient = {
      streamChat: async (_req, options) => {
        onErrEvent = options.onEvent
        await new Promise<void>((resolve) => {
          resolveErrStream = resolve
        })
      },
    } as SidecarClient
    const hook5 = renderHook(() => useChatSession({ client: () => errClient }))
    let errPending!: Promise<void>
    await act(async () => {
      errPending = hook5.result.current.send({ providerId: "bifrost", model: "gpt-4o" }, "SSE error")
    })
    await act(async () => {
      onErrEvent?.({
        type: "error",
        error: { kind: "provider", code: "UPSTREAM_503", status: 503, message: "Upstream busy", isRetryable: true },
      })
      resolveErrStream()
      await errPending
    })
    expect(hook5.result.current.messages[1]?.error).toMatchObject({
      kind: "provider",
      code: "UPSTREAM_503",
      message: "Upstream busy",
    })
    hook5.unmount()
  })

  test("records immutable AssistantMessageMetadata at request start across turns", async () => {
    let resolveTurn!: () => void
    let onTurnEvent: ((event: StreamEvent) => void) | undefined
    const client = {
      streamChat: async (_req, options) => {
        onTurnEvent = options.onEvent
        await new Promise<void>((resolve) => {
          resolveTurn = resolve
        })
      },
    } as SidecarClient

    const { result, unmount } = renderHook(() => useChatSession({ client: () => client }))

    let p1!: Promise<void>
    await act(async () => {
      p1 = result.current.send({ providerId: "bifrost", model: "gpt-4o" }, "First provenance")
    })
    const firstMsg = result.current.messages[1]
    expect(firstMsg?.metadata).toBeDefined()
    expect(firstMsg?.metadata?.providerId).toBe("bifrost")
    expect(firstMsg?.metadata?.modelId).toBe("gpt-4o")
    expect(firstMsg?.metadata?.requestId).toBe(firstMsg?.id)
    expect(typeof firstMsg?.metadata?.startedAt).toBe("number")

    await act(async () => {
      onTurnEvent?.({ type: "text-delta", id: "d1", text: "Answer 1" })
      onTurnEvent?.({ type: "finish", finish: { reason: "stop" } })
      resolveTurn()
      await p1
    })

    let p2!: Promise<void>
    await act(async () => {
      p2 = result.current.send({ providerId: "anthropic", model: "claude-sonnet-4" }, "Second provenance")
    })
    await act(async () => {
      onTurnEvent?.({ type: "text-delta", id: "d2", text: "Answer 2" })
      onTurnEvent?.({ type: "finish", finish: { reason: "stop" } })
      resolveTurn()
      await p2
    })

    expect(result.current.messages[1]?.metadata).toEqual(firstMsg?.metadata)
    expect(result.current.messages[3]?.metadata?.providerId).toBe("anthropic")
    expect(result.current.messages[3]?.metadata?.modelId).toBe("claude-sonnet-4")
    expect(result.current.messages[3]?.metadata?.requestId).not.toBe(firstMsg?.metadata?.requestId)
    unmount()
  })
})

function connectionFixture(p: { providerId: string; name: string; status: string }) {
  return { id: p.providerId, displayName: p.name, providerId: "openai", status: p.status, kind: "builtin", modelIds: ["gpt-4o"] }
}

async function chooseFixtureModel(view: ReturnType<typeof render>) {
  const trigger = view.getByRole("button", { name: /select model/i })
  await waitFor(() => expect(trigger.hasAttribute("disabled") || trigger.getAttribute("aria-disabled") === "true").toBe(false))
  fireEvent.click(trigger)
  const picker = within(await view.findByRole("dialog", { name: /select model and provider/i }))
  fireEvent.click(await picker.findByText("gpt-4o"))
}
