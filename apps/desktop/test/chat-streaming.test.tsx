import { ensureDomGlobals } from "./dom-env.ts"

ensureDomGlobals()

await import("./setup.ts")
const { describe, expect, test } = await import("bun:test")
const { fireEvent, render, waitFor, within } = await import("@testing-library/react")
const { App } = await import("../src/App.tsx")
const { ErrorBoundary } = await import("../src/components/ErrorBoundary.tsx")
const { Theme } = await import("@astryxdesign/core/theme")
const { themes, defaultThemeSlug } = await import("../src/astryx-themes.ts")
import type { SidecarIpcBridge } from "../src/transport/tauri-ipc.ts"
import type { ProviderSummary, SidecarConnection, SidecarStatus } from "../src/types/sidecar.ts"

const encoder = new TextEncoder()

const createMockSseResponse = (chunks: ReadonlyArray<string>, status = 200): Response => {
  const stream = new ReadableStream<Uint8Array>({
    start(controller): void {
      for (const chunk of chunks) {
        controller.enqueue(encoder.encode(chunk))
      }
      controller.close()
    },
  })
  return new Response(stream, {
    status,
    headers: { "Content-Type": "text/event-stream; charset=utf-8" },
  })
}

const createControlledSseResponse = (options: {
  readonly onCancelOrAbort: () => void
}): {
  readonly response: Response
  readonly pushChunk: (chunk: string) => void
  readonly close: () => void
} => {
  let streamController!: ReadableStreamDefaultController<Uint8Array>
  const stream = new ReadableStream<Uint8Array>({
    start(controller): void {
      streamController = controller
    },
    cancel(): void {
      options.onCancelOrAbort()
    },
  })
  return {
    response: new Response(stream, {
      status: 200,
      headers: { "Content-Type": "text/event-stream; charset=utf-8" },
    }),
    pushChunk: (chunk: string): void => {
      streamController.enqueue(encoder.encode(chunk))
    },
    close: (): void => {
      streamController.close()
    },
  }
}

const createFetchStub = (
  impl: (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit) => Promise<Response>,
): typeof globalThis.fetch => Object.assign(impl, { preconnect: (): void => {} })

const provider: ProviderSummary = {
  providerId: "openai",
  name: "OpenAI",
  source: "builtin",
  authMode: "apiKey",
  supportedAuthModes: ["apiKey"],
  status: "connected",
  defaultModel: "gpt-4o",
}

const nonChatResponse = (input: Parameters<typeof globalThis.fetch>[0]): Response | undefined => {
  const path = new URL(String(input)).pathname
  if (path === "/v1/providers") return Response.json({ providers: [provider] })
  if (path === "/v1/providers/openai/models") return Response.json({
    providerId: "openai", models: [], fetchedAt: Date.now(), source: "static-fallback",
  })
  return undefined
}

describe("Desktop React streaming foundation", () => {
  test("loads sidecar status badge, streams incremental SSE deltas, and handles Restart Sidecar", async () => {
    let conn: SidecarConnection = {
      baseUrl: "http://127.0.0.1:50001",
      token: "token-1",
    }
    let currentStatus: SidecarStatus = {
      state: "running",
      port: 50001,
      restartCount: 0,
      lastError: null,
    }

    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => currentStatus,
      restartSidecar: async () => {
        conn = { baseUrl: "http://127.0.0.1:50002", token: "token-2" }
        currentStatus = { state: "running", port: 50002, restartCount: 0, lastError: null }
        return conn
      },
      openExternalUrl: async () => {},
    }

    const seenAuthHeaders: Array<string | null> = []
    const fetchMock = createFetchStub(async (input, init) => {
      const response = nonChatResponse(input)
      if (response) return response
      const headers = new Headers(init?.headers)
      seenAuthHeaders.push(headers.get("authorization"))
      return createMockSseResponse([
        'event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"Hello "}\n\n',
        'event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"world!\\n\\n```ts\\nconst working = true\\n```"}\n\n',
        'event: finish\ndata: {"type":"finish","finish":{"reason":"stop"},"usage":{"inputTokens":4,"outputTokens":2}}\n\n',
      ])
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App ipc={ipc} fetchImpl={fetchMock} />
      </Theme>,
    )

    // Sidecar status is now in the Settings button in the sidebar footer
    const settingsButton = await view.findByRole("button", { name: /Settings/i })
    expect(settingsButton).toBeTruthy()

    // Clicking the Settings button opens the Settings view
    fireEvent.click(settingsButton)
    const settingsView = await view.findByRole("dialog", { name: "Settings" })
    expect(within(settingsView).getByText("Sidecar")).toBeTruthy()

    // Find the Restart Sidecar button in the Sidecar tab
    const sidecarTab = within(settingsView).getByRole("tab", { name: /Sidecar/i })
    fireEvent.click(sidecarTab)

    const restartBtn = await view.findByRole("button", { name: /Restart Sidecar/i })
    fireEvent.click(restartBtn)

    await waitFor(() => {
      expect(view.getByText(/50002/)).toBeTruthy()
    })

    // Close settings and go back to chat
    fireEvent.click(view.getByRole("button", { name: /Back to Chat/i }))

    const prompt = await view.findByPlaceholderText("Ask OpenAgent…")
    fireEvent.change(prompt, { target: { value: "Hello" } })
    fireEvent.keyDown(prompt, { key: "Enter", shiftKey: true })
    expect(seenAuthHeaders).toEqual([])
    fireEvent.keyDown(prompt, { key: "Enter" })
    expect(await view.findByText("Hello world!")).toBeTruthy()
    expect(view.container.querySelector("pre code")?.textContent).toContain("const working = true")
    expect(view.getByRole("button", { name: /copy/i })).toBeTruthy()
    expect(view.getByText("6 tokens")).toBeTruthy()
    expect(seenAuthHeaders).toEqual(["Bearer token-2"])
  })

  test("refreshes connection once on stale 401 and displays mid-stream SSE errors", async () => {
    let fetchAttempt = 0
    const connections: Array<SidecarConnection> = [
      { baseUrl: "http://127.0.0.1:50100", token: "stale-token" },
      { baseUrl: "http://127.0.0.1:50101", token: "fresh-token" },
    ]
    let connIdx = 0

    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => {
        const next = connections[Math.min(connIdx, connections.length - 1)]
        connIdx += 1
        return next as SidecarConnection
      },
      getSidecarStatus: async () => ({
        state: "running",
        port: 50101,
        restartCount: 1,
        lastError: null,
      }),
      restartSidecar: async () => connections[1] as SidecarConnection,
      openExternalUrl: async () => {},
    }

    const fetchUrls: Array<string> = []
    const fetchMock = createFetchStub(async (input) => {
      const response = nonChatResponse(input)
      if (response) return response
      fetchAttempt += 1
      fetchUrls.push(String(input))
      if (fetchAttempt === 1) {
        return new Response(
          JSON.stringify({ error: { code: "UNAUTHORIZED", message: "Stale token" } }),
          { status: 401, headers: { "Content-Type": "application/json" } },
        )
      }
      return createMockSseResponse([
        'event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"Partial "}\n\n',
        'event: error\ndata: {"kind":"rate-limit","message":"Provider throttled","isRetryable":true,"status":429}\n\n',
      ])
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App ipc={ipc} fetchImpl={fetchMock} />
      </Theme>,
    )
    await waitFor(() => {
      // Look for the Settings button in the sidebar
      expect(view.getByRole("button", { name: /Settings/i })).toBeTruthy()
    })

    const prompt = await view.findByPlaceholderText("Ask OpenAgent…")
    fireEvent.change(prompt, { target: { value: "Hello" } })
    // Use the Send button inside the composer - it's the one with aria-label="Send"
    const sendButton = view.getByLabelText("Send")
    fireEvent.click(sendButton)
    expect(await view.findByText("Rate limit reached")).toBeTruthy()
    expect(view.getByText(/Provider throttled.*HTTP 429.*Retry available/)).toBeTruthy()
    expect(fetchUrls.map((url) => new URL(url).port)).toEqual(["50100", "50101"])
  })

  test("aborts in-flight stream on Cancel click and on component unmount", async () => {
    let abortSignalsTriggered = 0
    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => ({
        baseUrl: "http://127.0.0.1:50200",
        token: "tok",
      }),
      getSidecarStatus: async () => ({
        state: "running",
        port: 50200,
        restartCount: 0,
        lastError: null,
      }),
      restartSidecar: async () => ({
        baseUrl: "http://127.0.0.1:50200",
        token: "tok",
      }),
      openExternalUrl: async () => {},
    }

    const activeStreams: Array<ReturnType<typeof createControlledSseResponse>> = []
    const fetchMock = createFetchStub(async (input, init) => {
      const response = nonChatResponse(input)
      if (response) return response
      init?.signal?.addEventListener(
        "abort",
        () => {
          abortSignalsTriggered += 1
        },
        { once: true },
      )
      const streamHandle = createControlledSseResponse({
        onCancelOrAbort: () => {},
      })
      activeStreams.push(streamHandle)
      streamHandle.pushChunk('event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"Working..."}\n\n')
      return streamHandle.response
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App ipc={ipc} fetchImpl={fetchMock} />
      </Theme>,
    )
    await waitFor(() => {
      // Find the Settings button in the sidebar (not the Settings view)
      const sidebar = view.getByLabelText(/Navigation/i)
      within(sidebar).getByRole("button", { name: /Settings/i })
    })

    const prompt = await view.findByPlaceholderText("Ask OpenAgent…")
    fireEvent.change(prompt, { target: { value: "Test cancellation" } })
    // Click the Send button inside the composer (aria-label="Send")
    const sendButton = view.getByLabelText("Send")
    fireEvent.click(sendButton)
    expect(await view.findByText("Working...")).toBeTruthy()
    fireEvent.keyDown(prompt, { key: "Escape" })
    await waitFor(() => expect(abortSignalsTriggered).toBe(1))
    await view.findByLabelText("Send")

    fireEvent.change(prompt, { target: { value: "Test reset" } })
    fireEvent.click(view.getByLabelText("Send"))
    await waitFor(() => expect(activeStreams).toHaveLength(2))
    fireEvent.click(view.getByRole("button", { name: "New Chat" }))
    await waitFor(() => expect(abortSignalsTriggered).toBe(2))
    expect(view.queryByText("Test reset")).toBeNull()
    expect(view.queryByText("Test cancellation")).toBeNull()

    fireEvent.change(prompt, { target: { value: "Test teardown" } })
    fireEvent.click(view.getByLabelText("Send"))
    await waitFor(() => expect(activeStreams).toHaveLength(3))
    view.unmount()
    expect(abortSignalsTriggered).toBe(3)
  })

  test("opens the browser preview status without attempting IPC or HTTP", async () => {
    let fetches = 0
    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode="light">
        <App fetchImpl={createFetchStub(async () => {
          fetches += 1
          return new Response(null, { status: 500 })
        })} />
      </Theme>,
    )
    // In browser preview, the sidebar shows "Settings" with an offline status
    const sidebar = view.getByLabelText(/Navigation/i)
    const settingsButton = within(sidebar).getByRole("button", { name: /Settings/i })
    fireEvent.click(settingsButton)
    // Click the Sidecar tab to see the browser preview message
    const settingsView = await view.findByRole("dialog", { name: "Settings" })
    const sidecarTab = within(settingsView).getByRole("tab", { name: /Sidecar/i })
    fireEvent.click(sidecarTab)
    // Use getByText for the banner text
    expect(view.getByText("Browser Preview")).toBeTruthy()
    expect(view.getByText(/Tauri native runtime is unavailable/i)).toBeTruthy()
    expect(view.queryByRole("button", { name: "Restart Sidecar" })).toBeNull()
    expect(fetches).toBe(0)
  })

  test("ErrorBoundary catches render failures and supports reset", () => {
    let shouldThrow = true
    const FlakyChild = (): React.JSX.Element => {
      if (shouldThrow) {
        throw new Error("Simulated UI explosion")
      }
      return <div>Recovered view</div>
    }

    const consoleErr = console.error
    console.error = () => {}
    try {
      const view = render(
        <Theme theme={themes[defaultThemeSlug]} mode="light">
          <ErrorBoundary>
            <FlakyChild />
          </ErrorBoundary>
        </Theme>,
      )

      const alert = within(view.container).getByRole("alert")
      expect(alert.textContent).toContain("Simulated UI explosion")
      shouldThrow = false
      fireEvent.click(view.getByRole("button", { name: /try again/i }))
      expect(view.getByText("Recovered view")).toBeTruthy()
    } finally {
      console.error = consoleErr
    }
  })
})