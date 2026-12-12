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
  AgentRunRequest,
  SidecarClient,
  SidecarIpcBridge,
} from "../src/transport/index.ts"
import type {
  AgentRunTerminalStatus,
  ProviderSummary,
  SidecarConnection,
  SidecarStatus,
  StreamEvent,
} from "../src/contracts/index.ts"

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

const connectedProvider: ProviderSummary = {
  providerId: "bifrost",
  name: "Bifrost",
  source: "builtin",
  authMode: "apiKey",
  supportedAuthModes: ["apiKey"],
  status: "connected",
  defaultModel: "gpt-4o",
}

const defaultIpc: SidecarIpcBridge = {
  getSidecarConnection: async () => ({ baseUrl: "http://127.0.0.1:50500", token: "tok-agent" }),
  getSidecarStatus: async () => ({ state: "running", port: 50500, restartCount: 0, lastError: null }),
  restartSidecar: async () => ({ baseUrl: "http://127.0.0.1:50500", token: "tok-agent" }),
  openExternalUrl: async () => {},
}

function createBaseFetch(
  extraHandler: (
    path: string,
    init?: RequestInit,
  ) => Promise<Response | undefined>,
): typeof globalThis.fetch {
  return createFetchStub(async (input, init) => {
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
    const handled = await extraHandler(path, init)
    if (handled) return handled
    return new Response(null, { status: 404 })
  })
}

describe("Agent run desktop UI & transport integration", () => {
  test("switches to Agent mode, streams multi-turn tool calls across turn-finish, separates turn text, and finishes on run-finish", async () => {
    const requestedPaths: Array<string> = []
    const agentPayloads: Array<Record<string, unknown>> = []
    let agentStream!: ReturnType<typeof createControlledStream>

    const fetchMock = createBaseFetch(async (path, init) => {
      requestedPaths.push(path)
      if (path === "/v1/agent/run") {
        agentPayloads.push(JSON.parse(String(init?.body ?? "{}")) as Record<string, unknown>)
        agentStream = createControlledStream()
        return agentStream.response
      }
      return undefined
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={defaultIpc} fetchImpl={fetchMock} />
      </Theme>,
    )

    await chooseFixtureModel(view)
    await waitFor(() => expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("Bifrost / gpt-4o"))

    const modeGroup = view.getByRole("radiogroup", { name: "Execution mode" })
    const chatRadio = within(modeGroup).getByRole("radio", { name: "Chat" })
    const agentRadio = within(modeGroup).getByRole("radio", { name: "Agent" })
    expect(chatRadio.getAttribute("aria-checked")).toBe("true")
    expect(agentRadio.getAttribute("aria-checked")).toBe("false")

    fireEvent.click(agentRadio)
    expect(agentRadio.getAttribute("aria-checked")).toBe("true")
    expect(chatRadio.getAttribute("aria-checked")).toBe("false")

    const prompt = await view.findByPlaceholderText("Ask OpenAgent…")
    fireEvent.change(prompt, { target: { value: "Inspect project status" } })
    fireEvent.click(view.getByLabelText("Send"))

    await waitFor(() => expect(agentPayloads).toHaveLength(1))
    expect(requestedPaths).toEqual(["/v1/agent/run"])
    expect(agentPayloads[0]).toEqual({
      connectionId: "bifrost",
      model: "gpt-4o",
      prompt: "Inspect project status",
    })

    // Mode switch is disabled while streaming
    expect(chatRadio.getAttribute("aria-disabled")).toBe("true")
    expect(agentRadio.getAttribute("aria-disabled")).toBe("true")

    // run-start + turn-start 1 + text + tool-call
    act(() => {
      agentStream.push(
        'event: run-start\ndata: {"type":"run-start","runId":"run-1","status":"running_model","maxTurns":8,"maxDurationMs":60000,"startedAt":1000}\n\n',
      )
      agentStream.push(
        'event: turn-start\ndata: {"type":"turn-start","runId":"run-1","turn":1}\n\n',
      )
      agentStream.push(
        'event: text-delta\ndata: {"type":"text-delta","id":"t1","text":"Checking workspace."}\n\n',
      )
    })
    expect(await view.findByText("Turn 1/8 · Running model")).toBeTruthy()
    const article = view.getByRole("article", { name: "OpenAgent" })
    await waitFor(() => expect(article.textContent).toContain("Checking workspace."))

    act(() => {
      agentStream.push(
        'event: tool-call\ndata: {"type":"tool-call","runId":"run-1","turn":1,"id":"call-1","name":"read_status","input":{"path":"package.json"}}\n\n',
      )
    })
    expect(await view.findByText("Turn 1/8 · Running tools")).toBeTruthy()
    expect(await view.findByText("read_status")).toBeTruthy()

    // tool-result + turn-finish MUST keep streaming active
    act(() => {
      agentStream.push(
        'event: tool-result\ndata: {"type":"tool-result","runId":"run-1","turn":1,"id":"call-1","name":"read_status","output":{"ok":true}}\n\n',
      )
      agentStream.push(
        'event: turn-finish\ndata: {"type":"turn-finish","runId":"run-1","turn":1,"finish":{"reason":"tool-calls"},"usage":{"inputTokens":12,"outputTokens":4,"totalTokens":16}}\n\n',
      )
    })
    expect(await view.findByText("Turn 1/8 · Running model")).toBeTruthy()
    expect(view.getByRole("button", { name: "Stop" })).toBeTruthy()

    // Turn 2 text is cleanly separated from Turn 1 text and past tool call remains intact
    act(() => {
      agentStream.push(
        'event: turn-start\ndata: {"type":"turn-start","runId":"run-1","turn":2}\n\n',
      )
      agentStream.push(
        'event: tool-call\ndata: {"type":"tool-call","runId":"run-1","turn":2,"id":"call-2","name":"list_tasks","input":{"limit":5}}\n\n',
      )
      agentStream.push(
        'event: tool-result\ndata: {"type":"tool-result","runId":"run-1","turn":2,"id":"call-2","name":"list_tasks","output":{"count":2}}\n\n',
      )
      agentStream.push(
        'event: text-delta\ndata: {"type":"text-delta","id":"t2","text":"All checks look green."}\n\n',
      )
    })

    await waitFor(() => expect(article.textContent).toContain("All checks look green."))
    expect(within(article).getByText("read_status")).toBeTruthy()
    expect(within(article).getByText("list_tasks")).toBeTruthy()

    // Expand tool call row to verify CodeBlock input/output detail
    const readStatusRow = within(article).getByText("read_status").closest('[role="button"]')!
    fireEvent.click(readStatusRow)
    expect(within(article).getByText("Input")).toBeTruthy()
    expect(within(article).getByText("Output")).toBeTruthy()
    expect(article.textContent).toContain("package.json")

    // run-finish completes the run, updates usage, and returns session to idle
    act(() => {
      agentStream.push(
        'event: run-finish\ndata: {"type":"run-finish","runId":"run-1","status":"completed","turns":2,"durationMs":1500,"finish":{"reason":"stop"},"usage":{"inputTokens":30,"outputTokens":12,"totalTokens":42}}\n\n',
      )
      agentStream.close()
    })

    expect(await view.findByText(/Completed · Turn 2\/8 · 1\.5s/)).toBeTruthy()
    expect(within(article).getByText("Checking workspace.")).toBeTruthy()
    expect(within(article).getByText("All checks look green.")).toBeTruthy()
    expect(view.getByText("42 tokens")).toBeTruthy()
    await view.findByLabelText("Send")
    expect(chatRadio.getAttribute("aria-disabled")).not.toBe("true")
    expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("Bifrost / gpt-4o")
    view.unmount()
  })

  test("aborts active agent stream and calls POST /v1/agent/runs/:runId/cancel on Stop, Esc, New Chat, and unmount", async () => {
    const cancelledRunIds: Array<string> = []
    let abortCount = 0
    let runCounter = 0
    const streams: Array<ReturnType<typeof createControlledStream>> = []

    const fetchMock = createBaseFetch(async (path, init) => {
      if (path === "/v1/agent/run") {
        runCounter += 1
        const currentRunId = `run-cancel-${runCounter}`
        init?.signal?.addEventListener(
          "abort",
          () => {
            abortCount += 1
          },
          { once: true },
        )
        const stream = createControlledStream()
        streams.push(stream)
        stream.push(
          `event: run-start\ndata: {"type":"run-start","runId":"${currentRunId}","status":"running_model","maxTurns":6,"maxDurationMs":30000,"startedAt":100}\n\n`,
        )
        stream.push(
          `event: turn-start\ndata: {"type":"turn-start","runId":"${currentRunId}","turn":1}\n\n`,
        )
        return stream.response
      }
      const cancelMatch = /^\/v1\/agent\/runs\/([^/]+)\/cancel$/.exec(path)
      if (cancelMatch?.[1]) {
        const runId = decodeURIComponent(cancelMatch[1])
        cancelledRunIds.push(runId)
        return Response.json({ runId, cancelled: true, status: "cancelled" })
      }
      return undefined
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={defaultIpc} fetchImpl={fetchMock} />
      </Theme>,
    )

    await chooseFixtureModel(view)
    await waitFor(() => expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("Bifrost / gpt-4o"))
    fireEvent.click(view.getByRole("radio", { name: "Agent" }))

    const prompt = await view.findByPlaceholderText("Ask OpenAgent…")

    // 1. Stop button
    fireEvent.change(prompt, { target: { value: "Run 1" } })
    fireEvent.click(view.getByLabelText("Send"))
    expect(await view.findByText("Turn 1/6 · Running model")).toBeTruthy()
    fireEvent.click(await view.findByRole("button", { name: "Stop" }))
    await waitFor(() => {
      expect(abortCount).toBe(1)
      expect(cancelledRunIds).toEqual(["run-cancel-1"])
    })
    expect(await view.findByText(/Cancelled/)).toBeTruthy()

    // Late chunks on aborted stream are discarded
    act(() => {
      try {
        streams[0]?.push(
          'event: text-delta\ndata: {"type":"text-delta","id":"late","text":"STALE_AGENT_TEXT"}\n\n',
        )
      } catch (err: unknown) {
        expect(err).toBeInstanceOf(Error)
      }
    })
    expect(view.queryByText(/STALE_AGENT_TEXT/)).toBeNull()

    // 2. Esc key
    fireEvent.change(prompt, { target: { value: "Run 2" } })
    fireEvent.click(view.getByLabelText("Send"))
    await waitFor(() => expect(streams).toHaveLength(2))
    await view.findByRole("button", { name: "Stop" })
    fireEvent.keyDown(window, { key: "Escape" })
    await waitFor(() => {
      expect(abortCount).toBe(2)
      expect(cancelledRunIds).toEqual(["run-cancel-1", "run-cancel-2"])
    })

    // 3. New Chat button (preserves Agent mode while clearing transcript)
    fireEvent.change(prompt, { target: { value: "Run 3" } })
    fireEvent.click(view.getByLabelText("Send"))
    await waitFor(() => expect(streams).toHaveLength(3))
    await view.findByRole("button", { name: "Stop" })
    fireEvent.click(view.getByRole("button", { name: "New Chat" }))
    await waitFor(() => {
      expect(abortCount).toBe(3)
      expect(cancelledRunIds).toEqual(["run-cancel-1", "run-cancel-2", "run-cancel-3"])
    })
    expect(view.queryByText("Run 1")).toBeNull()
    expect(view.getByRole("radio", { name: "Agent" }).getAttribute("aria-checked")).toBe("true")

    // 4. Unmount
    fireEvent.change(prompt, { target: { value: "Run 4" } })
    fireEvent.click(view.getByLabelText("Send"))
    await waitFor(() => expect(streams).toHaveLength(4))
    await view.findByRole("button", { name: "Stop" })
    view.unmount()
    await waitFor(() => {
      expect(abortCount).toBe(4)
      expect(cancelledRunIds).toEqual(["run-cancel-1", "run-cancel-2", "run-cancel-3", "run-cancel-4"])
    })
  })

  test("renders max_turns, timeout, cancelled, and error terminal states cleanly and returns session to idle", async () => {
    const cases: ReadonlyArray<{
      readonly status: AgentRunTerminalStatus
      readonly expectedText: RegExp
      readonly errorPayload?: { readonly kind: string; readonly message: string; readonly isRetryable: boolean; readonly code?: string }
    }> = [
      { status: "max_turns", expectedText: /Max turns reached · Turn 4\/4/ },
      { status: "timeout", expectedText: /Timed out · Turn 2\/8/ },
      { status: "cancelled", expectedText: /Cancelled · Turn 1\/8/ },
      {
        status: "error",
        expectedText: /Failed · Turn 1\/8/,
        errorPayload: {
          kind: "provider",
          code: "UPSTREAM_500",
          message: "Model invocation failed",
          isRetryable: false,
        },
      },
    ]

    for (const testCase of cases) {
      let currentStream!: ReturnType<typeof createControlledStream>
      const fetchMock = createBaseFetch(async (path) => {
        if (path === "/v1/agent/run") {
          currentStream = createControlledStream()
          return currentStream.response
        }
        return undefined
      })

      const view = render(
        <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
          <App ipc={defaultIpc} fetchImpl={fetchMock} />
        </Theme>,
      )

      await chooseFixtureModel(view)
    await waitFor(() => expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("Bifrost / gpt-4o"))
      fireEvent.click(view.getByRole("radio", { name: "Agent" }))
      const prompt = await view.findByPlaceholderText("Ask OpenAgent…")
      fireEvent.change(prompt, { target: { value: `Test ${testCase.status}` } })
      fireEvent.click(view.getByLabelText("Send"))

      await waitFor(() => expect(currentStream).toBeDefined())
      const turns = testCase.status === "max_turns" ? 4 : testCase.status === "timeout" ? 2 : 1
      const maxTurns = testCase.status === "max_turns" ? 4 : 8
      act(() => {
        currentStream.push(
          `event: run-start\ndata: {"type":"run-start","runId":"run-${testCase.status}","status":"running_model","maxTurns":${maxTurns},"maxDurationMs":30000,"startedAt":100}\n\n`,
        )
        currentStream.push(
          `event: turn-start\ndata: {"type":"turn-start","runId":"run-${testCase.status}","turn":${turns}}\n\n`,
        )
        currentStream.push(
          `event: run-finish\ndata: ${JSON.stringify({
            type: "run-finish",
            runId: `run-${testCase.status}`,
            status: testCase.status,
            turns,
            durationMs: 900,
            ...(testCase.errorPayload ? { error: testCase.errorPayload } : {}),
          })}\n\n`,
        )
        currentStream.close()
      })

      expect(await view.findByText(testCase.expectedText)).toBeTruthy()
      await view.findByLabelText("Send")
      expect(view.queryByRole("button", { name: "Stop" })).toBeNull()

      if (testCase.status === "error") {
        const alert = view.getByRole("alert")
        expect(alert.textContent).toContain("Model invocation failed")
        expect(alert.textContent).toContain("UPSTREAM_500")
      } else {
        expect(view.queryByRole("alert")).toBeNull()
      }

      view.unmount()
    }
  })

  test("preserves default Chat mode (/v1/chat/stream) and switches cleanly back from Agent mode", async () => {
    const calledPaths: Array<string> = []
    const fetchMock = createBaseFetch(async (path) => {
      if (path === "/v1/chat/stream" || path === "/v1/agent/run") {
        calledPaths.push(path)
        const stream = createControlledStream()
        if (path === "/v1/chat/stream") {
          stream.push('event: text-delta\ndata: {"type":"text-delta","id":"c1","text":"Normal chat reply"}\n\n')
          stream.push('event: finish\ndata: {"type":"finish","finish":{"reason":"stop"}}\n\n')
        } else {
          stream.push(
            'event: run-start\ndata: {"type":"run-start","runId":"r1","status":"running_model","maxTurns":8,"maxDurationMs":60000,"startedAt":10}\n\n',
          )
          stream.push('event: turn-start\ndata: {"type":"turn-start","runId":"r1","turn":1}\n\n')
          stream.push('event: text-delta\ndata: {"type":"text-delta","id":"a1","text":"Agent reply"}\n\n')
          stream.push(
            'event: run-finish\ndata: {"type":"run-finish","runId":"r1","status":"completed","turns":1,"durationMs":120}\n\n',
          )
        }
        stream.close()
        return stream.response
      }
      return undefined
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={defaultIpc} fetchImpl={fetchMock} />
      </Theme>,
    )

    await chooseFixtureModel(view)
    await waitFor(() => expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("Bifrost / gpt-4o"))
    const prompt = await view.findByPlaceholderText("Ask OpenAgent…")

    // Default Chat mode hits /v1/chat/stream
    fireEvent.change(prompt, { target: { value: "Hello chat" } })
    fireEvent.click(view.getByLabelText("Send"))
    expect(await view.findByText("Normal chat reply")).toBeTruthy()
    expect(calledPaths).toEqual(["/v1/chat/stream"])

    // Switch to Agent mode hits /v1/agent/run
    fireEvent.click(view.getByRole("radio", { name: "Agent" }))
    fireEvent.change(prompt, { target: { value: "Hello agent" } })
    fireEvent.click(view.getByLabelText("Send"))
    expect(await view.findByText("Agent reply")).toBeTruthy()
    expect(calledPaths).toEqual(["/v1/chat/stream", "/v1/agent/run"])

    // Switch back to Chat mode hits /v1/chat/stream
    fireEvent.click(view.getByRole("radio", { name: "Chat" }))
    fireEvent.change(prompt, { target: { value: "Back to chat" } })
    fireEvent.click(view.getByLabelText("Send"))
    await waitFor(() => expect(calledPaths).toEqual(["/v1/chat/stream", "/v1/agent/run", "/v1/chat/stream"]))
    view.unmount()
  })

  test("handles abrupt EOF before run-finish and 401 refresh on runAgent / cancelAgentRun", async () => {
    // 1. Hook-level abrupt EOF before run-finish surfaces STREAM_INTERRUPTED and sets agentRun.status = "error"
    let capturedOnEvent: ((event: StreamEvent) => void) | undefined
    let resolveRun!: () => void
    const sentAgentRequests: Array<AgentRunRequest> = []
    const eofClient = {
      runAgent: async (request, options) => {
        sentAgentRequests.push(request)
        capturedOnEvent = options.onEvent
        await new Promise<void>((resolve) => {
          resolveRun = resolve
        })
      },
      cancelAgentRun: async (runId) => ({ runId, cancelled: true, status: "cancelled" }),
    } as SidecarClient

    const hook = renderHook(() => useChatSession({ client: () => eofClient }))
    expect(hook.result.current.mode).toBe("chat")

    act(() => {
      hook.result.current.setMode("agent")
    })
    expect(hook.result.current.mode).toBe("agent")

    let pending!: Promise<void>
    await act(async () => {
      pending = hook.result.current.send({ providerId: "bifrost", model: "gpt-4o" }, "EOF test")
    })
    expect(sentAgentRequests[0]).toEqual({ connectionId: "bifrost", model: "gpt-4o", prompt: "EOF test" })

    await act(async () => {
      capturedOnEvent?.({
        type: "run-start",
        runId: "run-eof",
        status: "running_model",
        maxTurns: 4,
        maxDurationMs: 10000,
        startedAt: 100,
      })
      capturedOnEvent?.({
        type: "turn-finish",
        runId: "run-eof",
        turn: 1,
        finish: { reason: "tool-calls" },
      })
      // Still streaming after turn-finish
      resolveRun()
      await pending
    })

    expect(hook.result.current.status).toBe("idle")
    expect(hook.result.current.messages[1]?.agentRun?.status).toBe("error")
    expect(hook.result.current.messages[1]?.error).toMatchObject({
      kind: "transport",
      code: "STREAM_INTERRUPTED",
      isRetryable: true,
    })
    hook.unmount()

    // 2. Client-level 401 refresh for runAgent and cancelAgentRun
    const connections: Array<SidecarConnection> = [
      { baseUrl: "http://127.0.0.1:50510", token: "stale" },
      { baseUrl: "http://127.0.0.1:50511", token: "fresh" },
    ]
    let connIndex = 0
    const ipc: SidecarIpcBridge = {
      getSidecarConnection: async () => {
        const next = connections[Math.min(connIndex, connections.length - 1)] as SidecarConnection
        connIndex += 1
        return next
      },
      getSidecarStatus: async (): Promise<SidecarStatus> => ({
        state: "running",
        port: 50511,
        restartCount: 1,
        lastError: null,
      }),
      restartSidecar: async () => connections[1] as SidecarConnection,
    }

    let attempt = 0
    const authHeaders: Array<string | null> = []
    const fetchStub = createFetchStub(async (input, init) => {
      const path = new URL(String(input)).pathname
      authHeaders.push(new Headers(init?.headers).get("authorization"))
      attempt += 1
      if (attempt === 1) {
        return new Response(JSON.stringify({ error: { code: "UNAUTHORIZED", message: "Stale" } }), {
          status: 401,
          headers: { "Content-Type": "application/json" },
        })
      }
      if (path === "/v1/agent/run") {
        const s = createControlledStream()
        s.push('event: run-finish\ndata: {"type":"run-finish","runId":"r-ok","status":"completed","turns":1,"durationMs":50}\n\n')
        s.close()
        return s.response
      }
      if (path === "/v1/agent/runs/r-ok/cancel") {
        return Response.json({ runId: "r-ok", cancelled: false, status: "completed", alreadyTerminal: true })
      }
      return new Response(null, { status: 404 })
    })

    const client = createSidecarClient({ ipc, fetchImpl: fetchStub })
    const events: Array<StreamEvent> = []
    await client.runAgent(
      { connectionId: "bifrost", model: "gpt-4o", prompt: "Hi" },
      { signal: new AbortController().signal, onEvent: (ev) => events.push(ev) },
    )
    expect(events).toHaveLength(1)
    expect(events[0]?.type).toBe("run-finish")
    const cancelRes = await client.cancelAgentRun("r-ok")
    expect(cancelRes).toEqual({
      runId: "r-ok",
      cancelled: false,
      status: "completed",
      alreadyTerminal: true,
    })
    expect(authHeaders).toEqual(["Bearer stale", "Bearer fresh", "Bearer fresh"])
  })

  test("finalizes in-flight running tool calls on Stop/timeout and preserves distinct rows when tool call IDs repeat across turns", async () => {
    let activeStream!: ReturnType<typeof createControlledStream>
    const fetchMock = createBaseFetch(async (path) => {
      if (path === "/v1/agent/run") {
        activeStream = createControlledStream()
        return activeStream.response
      }
      if (path.endsWith("/cancel")) {
        return Response.json({ runId: "r-tool-stop", cancelled: true, status: "cancelling" })
      }
      return undefined
    })

    const view = render(
      <Theme theme={themes[defaultThemeSlug]} mode={themeModes[defaultThemeSlug] ?? "system"}>
        <App ipc={defaultIpc} fetchImpl={fetchMock} />
      </Theme>,
    )

    await chooseFixtureModel(view)
    await waitFor(() => expect(view.getByRole("button", { name: /select model/i }).textContent).toContain("Bifrost / gpt-4o"))
    fireEvent.click(view.getByRole("radio", { name: "Agent" }))
    const prompt = await view.findByPlaceholderText("Ask OpenAgent…")

    // Turn 1 and Turn 2 reuse identical tool call id "call_1"; both rows stay distinct, and Stop settles running Turn 2 row
    fireEvent.change(prompt, { target: { value: "Check tool settle" } })
    fireEvent.click(view.getByLabelText("Send"))
    await waitFor(() => expect(activeStream).toBeDefined())

    act(() => {
      activeStream.push(
        'event: run-start\ndata: {"type":"run-start","runId":"r-tool-stop","status":"running_model","maxTurns":4,"maxDurationMs":10000,"startedAt":100}\n\n',
      )
      activeStream.push('event: turn-start\ndata: {"type":"turn-start","runId":"r-tool-stop","turn":1}\n\n')
      activeStream.push(
        'event: tool-call\ndata: {"type":"tool-call","runId":"r-tool-stop","turn":1,"id":"call_1","name":"fixture_echo","input":{"text":"one"}}\n\n',
      )
      activeStream.push(
        'event: tool-result\ndata: {"type":"tool-result","runId":"r-tool-stop","turn":1,"id":"call_1","name":"fixture_echo","output":{"echoed":"one"},"isError":false}\n\n',
      )
      activeStream.push('event: turn-finish\ndata: {"type":"turn-finish","runId":"r-tool-stop","turn":1,"finish":{"reason":"tool-calls"}}\n\n')
      activeStream.push('event: turn-start\ndata: {"type":"turn-start","runId":"r-tool-stop","turn":2}\n\n')
      activeStream.push(
        'event: tool-call\ndata: {"type":"tool-call","runId":"r-tool-stop","turn":2,"id":"call_1","name":"fixture_echo","input":{"text":"two"}}\n\n',
      )
    })

    await waitFor(() => expect(view.getAllByText("fixture_echo")).toHaveLength(2))

    // Stopping mid-tool settles the running Turn 2 tool call (zero active spinners left)
    fireEvent.click(await view.findByRole("button", { name: "Stop" }))
    expect(await view.findByText(/Cancelled · Turn 2\/4/)).toBeTruthy()
    expect(view.getByText("Error: Cancelled")).toBeTruthy()
    expect(view.getAllByText("fixture_echo")).toHaveLength(2)
    expect(view.container.querySelector('[role="progressbar"]')).toBeNull()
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
