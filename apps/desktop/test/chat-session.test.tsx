import { ensureDomGlobals } from "./dom-env.ts"

ensureDomGlobals()

await import("./setup.ts")
const { describe, expect, test } = await import("bun:test")
const { act, fireEvent, render, renderHook, waitFor, within } = await import("@testing-library/react")
const { App } = await import("../src/App.tsx")
const { useChatSession } = await import("../src/chat-session.ts")
const { Theme } = await import("@astryxdesign/core/theme")
const { themes, defaultThemeSlug } = await import("../src/astryx-themes.ts")
import type { ChatStreamRequest, SidecarClient } from "../src/transport/sidecar-client.ts"
import type { SidecarIpcBridge } from "../src/transport/tauri-ipc.ts"
import type { ProviderSummary, SidecarConnection, SidecarStatus, StreamEvent } from "../src/types/sidecar.ts"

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
      await result.current.send({ providerId: "openai", model: "gpt-4o" }, "   ")
    })
    expect(sentRequests).toHaveLength(0)

    // First turn uses prompt
    let pendingSend!: Promise<void>
    await act(async () => {
      pendingSend = result.current.send({ providerId: "openai", model: "gpt-4o" }, "  First turn  ")
    })
    expect(result.current.status).toBe("streaming")
    expect(sentRequests[0]).toEqual({ provider: "openai", model: "gpt-4o", prompt: "First turn" })

    // Duplicate send while streaming is ignored
    await act(async () => {
      await result.current.send({ providerId: "openai", model: "gpt-4o" }, "Second concurrent")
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
      pendingSend = result.current.send({ providerId: "openai", model: "gpt-4o" }, "Follow up")
    })
    expect(result.current.usage).toBeUndefined()
    expect(sentRequests[1]).toEqual({
      provider: "openai",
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
      void result.current.send({ providerId: "openai", model: "gpt-4o" }, "Aborted on unmount")
    })
    expect(result.current.status).toBe("streaming")
    unmount()
    expect(abortCount).toBe(1)
  })

  test("preserves draft, transcript, usage, and continues in-flight stream while Settings is open", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50300", token: "tok-session" }
    const status: SidecarStatus = { state: "running", port: 50300, restartCount: 0, lastError: null }
    const provider: ProviderSummary = {
      providerId: "openai",
      name: "OpenAI",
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
      if (path === "/v1/providers") return Response.json({ providers: [provider] })
      if (path === "/v1/providers/openai/models") {
        return Response.json({
          providerId: "openai",
          models: [{ id: "gpt-4o", name: "GPT-4o", provider: "openai", kind: "language" }],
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
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App ipc={ipc} fetchImpl={fetchMock} />
      </Theme>,
    )

    await within(view.container.querySelector("header")!).findByText("OpenAI / gpt-4o")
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

    // Open Settings via Ctrl+, -> Chat unmounts, stream continues with zero new fetches
    fireEvent.keyDown(window, { key: ",", ctrlKey: true })
    const settingsRegion = await view.findByRole("region", { name: "Settings" })
    expect(settingsRegion).toBeTruthy()
    expect(view.queryByLabelText("Conversation")).toBeNull()
    expect(abortSignals).toBe(0)

    act(() => {
      streamHandle.push('event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"Part 2"}\n\n')
      streamHandle.push(
        'event: finish\ndata: {"type":"finish","finish":{"reason":"stop"},"usage":{"totalTokens":42}}\n\n',
      )
      streamHandle.close()
    })

    // Return to Chat via Esc (Settings Esc does not abort)
    fireEvent.keyDown(window, { key: "Escape" })
    await waitFor(() => expect(Boolean(view.queryByRole("region", { name: "Settings" }))).toBe(false))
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
})
