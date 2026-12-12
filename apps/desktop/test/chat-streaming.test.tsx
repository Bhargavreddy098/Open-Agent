import { ensureDomGlobals } from "./dom-env.ts"

ensureDomGlobals()

const { cleanupDesktopTest } = await import("./setup.ts")
const { afterEach } = await import("bun:test")
afterEach(cleanupDesktopTest)
const { describe, expect, test } = await import("bun:test")
const { act, fireEvent, render, waitFor, within } = await import("@testing-library/react")
const { App } = await import("../src/App.tsx")
const { ErrorBoundary } = await import("../src/components/index.ts")
const { Theme } = await import("@astryxdesign/core/theme")
const { themes, defaultThemeSlug, themeModes } = await import("../src/astryx-themes.ts")
import type { SidecarIpcBridge } from "../src/transport/index.ts"
import type { ProviderSummary, SidecarConnection, SidecarStatus } from "../src/contracts/index.ts"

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

const connectedProvider: ProviderSummary = {
  providerId: "bifrost",
  name: "Bifrost",
  source: "builtin",
  authMode: "apiKey",
  supportedAuthModes: ["apiKey"],
  status: "connected",
  defaultModel: "gpt-4o",
}

const disconnectedProvider: ProviderSummary = {
  providerId: "anthropic",
  name: "Anthropic",
  source: "builtin",
  authMode: "none",
  supportedAuthModes: ["apiKey"],
  status: "disconnected",
}

describe("Desktop React streaming foundation", () => {
  test("uses composer model picker (never lists disconnected providers), Enter/Shift+Enter, isComposing guard, incremental SSE, and usage", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50001", token: "token-1" }
    const status: SidecarStatus = { state: "running", port: 50001, restartCount: 0, lastError: null }
    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => conn,
      openExternalUrl: async () => {},
    }

    const seenPayloads: Array<Record<string, unknown>> = []
    const fetchMock = createFetchStub(async (input, init) => {
      const path = new URL(String(input)).pathname
      if (path === "/v1/provider-connections") {
        return Response.json({ connections: [connectedProvider, disconnectedProvider].map(connectionFixture) })
      }
      if (path === "/v1/provider-connections/bifrost/models") {
        return Response.json({
          stale: false, providerId: "bifrost",
          models: [
            { id: "gpt-4o", name: "GPT-4o", provider: "bifrost", kind: "language" },
            { id: "gpt-4o-mini", name: "GPT-4o Mini", provider: "bifrost", kind: "language" },
          ],
          fetchedAt: Date.now(),
          source: "remote",
        })
      }
      if (path === "/v1/chat/stream") {
        seenPayloads.push(JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>)
        return createMockSseResponse([
          'event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"Hello "}\n\n',
          'event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"world!\\n\\n```ts\\nconst working = true\\n```"}\n\n',
          'event: finish\ndata: {"type":"finish","finish":{"reason":"stop"},"usage":{"inputTokens":4,"outputTokens":2}}\n\n',
        ])
      }
      return new Response(null, { status: 404 })
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={ipc} fetchImpl={fetchMock} />
      </Theme>,
    )

    // Wait for provider + target readiness, then open upward searchable model picker (disconnected providers excluded)
    const pickerButton = await view.findByRole("button", { name: /select model/i })
    await waitFor(() => expect(pickerButton.hasAttribute("disabled") || pickerButton.getAttribute("aria-disabled") === "true").toBe(false))
    fireEvent.click(pickerButton)
    const pickerDialog = await view.findByRole("dialog", { name: /select model and provider/i })
    expect(within(pickerDialog).getByText("Bifrost")).toBeTruthy()
    expect(within(pickerDialog).queryByText("Anthropic")).toBeNull()

    const search = within(pickerDialog).getByRole("searchbox")
    fireEvent.change(search, { target: { value: "mini" } })
    fireEvent.click(within(pickerDialog).getByRole("button", { name: /gpt-4o-mini/i }))
    await waitFor(() =>
      expect(Boolean(view.queryByRole("dialog", { name: /select model and provider/i }))).toBe(false),
    )

    // The composer's model trigger reflects the active target
    await waitFor(() => expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("Bifrost / gpt-4o-mini"))

    const prompt = await view.findByPlaceholderText("Ask OpenAgent…")
    fireEvent.change(prompt, { target: { value: "Hello" } })

    // Shift+Enter inserts newline without submitting
    fireEvent.keyDown(prompt, { key: "Enter", shiftKey: true })
    expect(seenPayloads).toEqual([])

    // IME composition guards Enter and Ctrl+, shortcuts
    fireEvent.keyDown(prompt, { key: "Enter", isComposing: true })
    fireEvent.keyDown(window, { key: ",", ctrlKey: true, isComposing: true })
    expect(seenPayloads).toEqual([])
    expect(view.queryByRole("dialog", { name: "Settings" })).toBeNull()

    // Enter submits
    fireEvent.keyDown(prompt, { key: "Enter" })
    expect(await view.findByText("Hello world!")).toBeTruthy()
    expect(view.container.querySelector("pre code")?.textContent).toContain("const working = true")
    expect(view.getByRole("button", { name: /copy/i })).toBeTruthy()
    expect(view.getByText("6 tokens")).toBeTruthy()
    expect(seenPayloads[0]).toEqual({
      connectionId: "bifrost",
      model: "gpt-4o-mini",
      prompt: "Hello",
    })
  })

  test("refreshes connection once on stale 401 and renders structured error banner inside assistant message", async () => {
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
      const path = new URL(String(input)).pathname
      if (path === "/v1/provider-connections") return Response.json({ connections: [connectedProvider].map(connectionFixture) })
      if (path === "/v1/provider-connections/bifrost/models") {
        return Response.json({ stale: false, providerId: "bifrost", models: [{ id: "gpt-4o", provider: "bifrost", kind: "language" }], fetchedAt: Date.now(), source: "cache" })
      }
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
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={ipc} fetchImpl={fetchMock} />
      </Theme>,
    )

    await chooseFixtureModel(view)
    const prompt = await view.findByPlaceholderText("Ask OpenAgent…")
    fireEvent.change(prompt, { target: { value: "Hello" } })
    fireEvent.click(view.getByLabelText("Send"))
    expect(await view.findByText("Rate limit reached")).toBeTruthy()
    expect(view.getByText("Partial")).toBeTruthy()
    expect(view.getByText(/Provider throttled.*HTTP 429.*Retry available/)).toBeTruthy()
    expect(fetchUrls.map((url) => new URL(url).port)).toEqual(["50100", "50101"])
  })

  test("aborts in-flight stream on Stop, Esc, New Chat, unmount, and discards stale chunks", async () => {
    let abortSignalsTriggered = 0
    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => ({ baseUrl: "http://127.0.0.1:50200", token: "tok" }),
      getSidecarStatus: async () => ({ state: "running", port: 50200, restartCount: 0, lastError: null }),
      restartSidecar: async () => ({ baseUrl: "http://127.0.0.1:50200", token: "tok" }),
      openExternalUrl: async () => {},
    }

    const activeStreams: Array<ReturnType<typeof createControlledSseResponse>> = []
    const fetchMock = createFetchStub(async (input, init) => {
      const path = new URL(String(input)).pathname
      if (path === "/v1/provider-connections") return Response.json({ connections: [connectedProvider].map(connectionFixture) })
      if (path === "/v1/provider-connections/bifrost/models") {
        return Response.json({ stale: false, providerId: "bifrost", models: [{ id: "gpt-4o", provider: "bifrost", kind: "language" }], fetchedAt: Date.now(), source: "cache" })
      }
      init?.signal?.addEventListener(
        "abort",
        () => {
          abortSignalsTriggered += 1
        },
        { once: true },
      )
      const streamHandle = createControlledSseResponse({ onCancelOrAbort: () => {} })
      activeStreams.push(streamHandle)
      streamHandle.pushChunk('event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"Working..."}\n\n')
      return streamHandle.response
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={ipc} fetchImpl={fetchMock} />
      </Theme>,
    )

    await chooseFixtureModel(view)
    const prompt = await view.findByPlaceholderText("Ask OpenAgent…")
    fireEvent.change(prompt, { target: { value: "Stop via Esc" } })
    fireEvent.click(view.getByLabelText("Send"))
    expect(await view.findByText("Working...")).toBeTruthy()

    // Stop via Esc discards late chunks
    fireEvent.keyDown(window, { key: "Escape" })
    await waitFor(() => expect(abortSignalsTriggered).toBe(1))
    act(() => {
      try {
        activeStreams[0]?.pushChunk('event: text-delta\ndata: {"type":"text-delta","id":"t0","text":" STALE"}\n\n')
      } catch (error: unknown) {
        expect(error).toBeInstanceOf(Error)
      }
    })
    expect(view.queryByText(/STALE/)).toBeNull()
    await view.findByLabelText("Send")

    // Stop via Stop button
    fireEvent.change(prompt, { target: { value: "Stop via button" } })
    fireEvent.click(view.getByLabelText("Send"))
    await waitFor(() => expect(activeStreams).toHaveLength(2))
    fireEvent.click(await view.findByRole("button", { name: "Stop" }))
    await waitFor(() => expect(abortSignalsTriggered).toBe(2))

    // Reset via New Chat preserves active selection while clearing transcript
    fireEvent.change(prompt, { target: { value: "Test reset" } })
    fireEvent.click(view.getByLabelText("Send"))
    await waitFor(() => expect(activeStreams).toHaveLength(3))
    fireEvent.click(view.getByRole("button", { name: "New Chat" }))
    await waitFor(() => expect(abortSignalsTriggered).toBe(3))
    expect(view.queryByText("Test reset")).toBeNull()
    expect(view.queryByText("Stop via Esc")).toBeNull()

    // Unmount aborts
    fireEvent.change(prompt, { target: { value: "Test teardown" } })
    fireEvent.click(view.getByLabelText("Send"))
    await waitFor(() => expect(activeStreams).toHaveLength(4))
    view.unmount()
    expect(abortSignalsTriggered).toBe(4)
  })

  test("disables composer and routes empty state to Settings Models when no target is ready, and shows zero-call preview notice", async () => {
    let fetches = 0
    const previewView = render(
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App
          fetchImpl={createFetchStub(async () => {
            fetches += 1
            return new Response(null, { status: 500 })
          })}
        />
      </Theme>,
    )

    expect(previewView.getByText("Browser preview")).toBeTruthy()
    const previewPrompt = previewView.getByLabelText(/prompt/i) as HTMLTextAreaElement
    expect(previewPrompt.getAttribute("aria-disabled")).toBe("true")
    expect(previewPrompt.readOnly).toBe(true)
    const setupButton = previewView.getByRole("button", { name: /choose a model/i })
    fireEvent.click(setupButton)
    const settingsDialog = await previewView.findByRole("dialog", { name: "Settings" })
    expect(within(settingsDialog).getByRole("tabpanel", { name: "Models & Providers" })).toBeTruthy()
    expect(fetches).toBe(0)
  })

  test("ErrorBoundary catches render failures and supports recovery", () => {
    let shouldThrow = true
    const FlakyChild = (): React.JSX.Element => {
      if (shouldThrow) throw new Error("Simulated UI explosion")
      return <div>Recovered view</div>
    }

    const consoleErr = console.error
    console.error = () => {}
    try {
      const view = render(
        <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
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

  test("aborts active stream before Restart Sidecar, preserves partial transcript with restart banner, and streams on new port (US6)", async () => {
    let conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50250", token: "tok-before" }
    let status: SidecarStatus = { state: "running", port: 50250, restartCount: 0, lastError: null }
    let abortCount = 0
    const seenAuthHeaders: Array<string | null> = []
    let chatCall = 0
    let activeStream!: ReturnType<typeof createControlledSseResponse>

    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => {
        expect(abortCount).toBe(1)
        conn = { baseUrl: "http://127.0.0.1:50251", token: "tok-after" }
        status = { state: "running", port: 50251, restartCount: 1, lastError: null }
        return conn
      },
      openExternalUrl: async () => {},
    }

    const fetchMock = createFetchStub(async (input, init) => {
      const path = new URL(String(input)).pathname
      if (path === "/v1/provider-connections") return Response.json({ connections: [connectedProvider].map(connectionFixture) })
      if (path === "/v1/provider-connections/bifrost/models") {
        return Response.json({
          stale: false, providerId: "bifrost",
          models: [{ id: "gpt-4o", name: "GPT-4o", provider: "bifrost", kind: "language" }],
          fetchedAt: Date.now(),
          source: "remote",
        })
      }
      if (path === "/v1/chat/stream") {
        chatCall += 1
        seenAuthHeaders.push(new Headers(init?.headers).get("authorization"))
        if (chatCall === 1) {
          init?.signal?.addEventListener("abort", () => {
            abortCount += 1
          })
          activeStream = createControlledSseResponse({ onCancelOrAbort: () => {} })
          activeStream.pushChunk(
            'event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"Partial before restart"}\n\n',
          )
          return activeStream.response
        }
        return createMockSseResponse([
          'event: text-delta\ndata: {"type":"text-delta","id":"t1","text":"Recovered reply"}\n\n',
          'event: finish\ndata: {"type":"finish","finish":{"reason":"stop"}}\n\n',
        ])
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
    const prompt = await view.findByPlaceholderText("Ask OpenAgent…")
    fireEvent.change(prompt, { target: { value: "Mid-stream restart" } })
    fireEvent.click(view.getByLabelText("Send"))
    await waitFor(() =>
      expect(view.getByRole("article", { name: "OpenAgent" }).textContent).toContain(
        "Partial before restart",
      ),
    )

    // Open Settings -> Sidecar panel and click Restart Sidecar
    fireEvent.keyDown(window, { key: ",", ctrlKey: true })
    const settingsDialog = await view.findByRole("dialog", { name: "Settings" })
    fireEvent.click(within(settingsDialog).getByRole("button", { name: "Sidecar" }))
    fireEvent.click(await within(settingsDialog).findByRole("button", { name: /restart sidecar/i }))
    await waitFor(() => expect(within(settingsDialog).getByText("127.0.0.1:50251")).toBeTruthy())
    expect(abortCount).toBe(1)

    // Return to Chat: partial reply & restart interruption banner preserved, ready to stream again
    fireEvent.click(within(settingsDialog).getByRole("button", { name: "Close" }))
    expect(await view.findByText("Partial before restart")).toBeTruthy()
    expect(view.getByText(/Response stopped while the local runtime restarted/)).toBeTruthy()
    await waitFor(() =>
      expect(view.getByRole("button", { name: /select model/i }).textContent).toContain(
        "Bifrost / gpt-4o",
      ),
    )

    fireEvent.change(view.getByLabelText(/prompt/i), { target: { value: "After restart" } })
    fireEvent.click(view.getByLabelText("Send"))
    expect(await view.findByText("Recovered reply")).toBeTruthy()
    expect(seenAuthHeaders).toEqual(["Bearer tok-before", "Bearer tok-after"])
    view.unmount()
  })

  test("disables model picker while streaming and renders immutable per-message provenance captions across model switches", async () => {
    const conn: SidecarConnection = { baseUrl: "http://127.0.0.1:50280", token: "tok-prov-ui" }
    const status: SidecarStatus = { state: "running", port: 50280, restartCount: 0, lastError: null }
    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => conn,
      getSidecarStatus: async () => status,
      restartSidecar: async () => conn,
      openExternalUrl: async () => {},
    }

    let chatTurn = 0
    let activeStream!: ReturnType<typeof createControlledSseResponse>
    const fetchMock = createFetchStub(async (input) => {
      const path = new URL(String(input)).pathname
      if (path === "/v1/provider-connections") return Response.json({ connections: [connectedProvider].map(connectionFixture) })
      if (path === "/v1/provider-connections/bifrost/models") {
        return Response.json({
          stale: false, providerId: "bifrost",
          models: [
            { id: "gpt-4o", name: "GPT-4o", provider: "bifrost", kind: "language" },
            { id: "gpt-4o-mini", name: "GPT-4o Mini", provider: "bifrost", kind: "language" },
          ],
          fetchedAt: Date.now(),
          source: "remote",
        })
      }
      if (path === "/v1/chat/stream") {
        chatTurn += 1
        if (chatTurn === 1) {
          activeStream = createControlledSseResponse({ onCancelOrAbort: () => {} })
          activeStream.pushChunk('event: text-delta\ndata: {"type":"text-delta","id":"t0","text":"First turn"}\n\n')
          return activeStream.response
        }
        return createMockSseResponse([
          'event: text-delta\ndata: {"type":"text-delta","id":"t1","text":"Second turn"}\n\n',
          'event: finish\ndata: {"type":"finish","finish":{"reason":"stop"}}\n\n',
        ])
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
    const prompt = await view.findByPlaceholderText("Ask OpenAgent…")
    fireEvent.change(prompt, { target: { value: "Turn 1" } })
    fireEvent.click(view.getByLabelText("Send"))
    expect(await view.findByText("First turn")).toBeTruthy()

    // While streaming: model picker button is disabled and Ctrl+/ does not open the dialog
    const pickerButton = view.getByRole("button", { name: /select model/i })
    expect(pickerButton.getAttribute("aria-disabled")).toBe("true")
    fireEvent.keyDown(window, { key: "/", ctrlKey: true })
    expect(view.queryByRole("dialog", { name: /select model and provider/i })).toBeNull()

    // Finish stream 1 -> model picker re-enables; switch to gpt-4o-mini for turn 2
    act(() => {
      activeStream.pushChunk('event: finish\ndata: {"type":"finish","finish":{"reason":"stop"}}\n\n')
      activeStream.close()
    })
    await waitFor(() => expect(pickerButton.getAttribute("aria-disabled")).not.toBe("true"))

    fireEvent.click(pickerButton)
    const dialog = await view.findByRole("dialog", { name: /select model and provider/i })
    fireEvent.click(within(dialog).getByRole("button", { name: /gpt-4o-mini/i }))
    await waitFor(() => expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("Bifrost / gpt-4o-mini"))

    fireEvent.change(view.getByLabelText(/prompt/i), { target: { value: "Turn 2" } })
    fireEvent.click(view.getByLabelText("Send"))
    expect(await view.findByText("Second turn")).toBeTruthy()

    const assistantArticles = view.getAllByRole("article", { name: "OpenAgent" })
    expect(assistantArticles).toHaveLength(2)
    expect(within(assistantArticles[0]!).getByText("Bifrost / gpt-4o")).toBeTruthy()
    expect(within(assistantArticles[1]!).getByText("Bifrost / gpt-4o-mini")).toBeTruthy()
    view.unmount()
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
