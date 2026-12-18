import { afterEach, beforeEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { AI, Secret } from "@openagent/ai"
import type { HostAgentTool } from "../../src/agent/tools.ts"
import { startSidecarServer, type SidecarServerHandle } from "../../src/server.ts"
import { InMemorySecretVault } from "../../src/storage/vault.ts"
import { WEB_TOOL_NAMES } from "../../src/web/index.ts"

const TEST_TOKEN = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

const authHeaders = {
  Authorization: `Bearer ${TEST_TOKEN}`,
  "Content-Type": "application/json",
}

const resolverOptions = {
  env: { BIFROST_BASE_URL: "https://gateway.invalid/v1" },
  resolveCredential: async () => ({ providerId: "custom", apiKey: Secret.make("sk-test") }),
}

interface ParsedSseEvent {
  readonly event: string
  readonly data: Record<string, unknown>
}

interface SseChunkReader {
  read(): Promise<{ readonly done: boolean; readonly value?: Uint8Array }>
}

const parseSseText = (raw: string): ReadonlyArray<ParsedSseEvent> => {
  const blocks = raw
    .split(/\r?\n\r?\n/)
    .map((block) => block.trim())
    .filter((block) => block.length > 0)
  return blocks.map((block) => {
    let event = "message"
    const dataLines: string[] = []
    for (const line of block.split(/\r?\n/)) {
      if (line.startsWith("event:")) {
        event = line.slice("event:".length).trim()
      } else if (line.startsWith("data:")) {
        dataLines.push(line.slice("data:".length).trim())
      }
    }
    const dataText = dataLines.join("\n")
    return {
      event,
      data: dataText.length > 0 ? (JSON.parse(dataText) as Record<string, unknown>) : {},
    }
  })
}

const parseSseResponse = async (response: Response): Promise<ReadonlyArray<ParsedSseEvent>> =>
  parseSseText(await response.text())

const readSseUntilEvent = async (
  reader: SseChunkReader,
  targetEvent: string,
): Promise<{ readonly events: Array<ParsedSseEvent>; readonly buffer: string }> => {
  const decoder = new TextDecoder()
  let buffer = ""
  const collected: Array<ParsedSseEvent> = []
  while (true) {
    const chunk = await reader.read()
    if (chunk.done) break
    if (chunk.value !== undefined) {
      buffer += decoder.decode(chunk.value, { stream: true })
    }
    let splitIdx = buffer.indexOf("\n\n")
    while (splitIdx >= 0) {
      const frame = buffer.slice(0, splitIdx)
      buffer = buffer.slice(splitIdx + 2)
      const parsed = parseSseText(frame)
      collected.push(...parsed)
      if (parsed.some((event) => event.event === targetEvent)) {
        return { events: collected, buffer }
      }
      splitIdx = buffer.indexOf("\n\n")
    }
  }
  return { events: collected, buffer }
}

const drainSseReader = async (
  reader: SseChunkReader,
  initialBuffer: string,
): Promise<Array<ParsedSseEvent>> => {
  const decoder = new TextDecoder()
  let buffer = initialBuffer
  while (true) {
    const chunk = await reader.read()
    if (chunk.done) break
    if (chunk.value !== undefined) {
      buffer += decoder.decode(chunk.value, { stream: true })
    }
  }
  return [...parseSseText(buffer)]
}

const openAiSseResponse = (chunks: ReadonlyArray<Record<string, unknown>>): Response => {
  const payload = [
    ...chunks.map((chunk) => `data: ${JSON.stringify(chunk)}\n\n`),
    "data: [DONE]\n\n",
  ].join("")
  return new Response(payload, {
    status: 200,
    headers: { "content-type": "text/event-stream; charset=utf-8" },
  })
}

const makeToolCallChunks = (
  idPrefix: string,
  calls: ReadonlyArray<{
    readonly id: string
    readonly name: string
    readonly argumentsJson: string
  }>,
): ReadonlyArray<Record<string, unknown>> => [
  {
    id: `${idPrefix}-1`,
    choices: [
      {
        index: 0,
        delta: {
          role: "assistant",
          tool_calls: calls.map((call, index) => ({
            index,
            id: call.id,
            type: "function",
            function: { name: call.name, arguments: call.argumentsJson },
          })),
        },
        finish_reason: null,
      },
    ],
  },
  {
    id: `${idPrefix}-2`,
    choices: [{ index: 0, delta: {}, finish_reason: "tool_calls" }],
  },
]

const makeTextChunks = (
  idPrefix: string,
  text: string,
): ReadonlyArray<Record<string, unknown>> => [
  {
    id: `${idPrefix}-1`,
    choices: [{ index: 0, delta: { role: "assistant", content: text }, finish_reason: null }],
  },
  {
    id: `${idPrefix}-2`,
    choices: [{ index: 0, delta: {}, finish_reason: "stop" }],
  },
]

const createModelFetch = (
  responder: (body: Record<string, unknown>, callIndex: number) => Response,
): { readonly fetchImpl: typeof globalThis.fetch; readonly seenBodies: Array<Record<string, unknown>> } => {
  const seenBodies: Array<Record<string, unknown>> = []
  let callIndex = 0
  const fetchImpl = Object.assign(
    async (
      input: Parameters<typeof globalThis.fetch>[0],
      init?: RequestInit,
    ): Promise<Response> => {
      let bodyText = "{}"
      if (input instanceof Request) {
        bodyText = await input.text()
      } else if (typeof init?.body === "string") {
        bodyText = init.body
      }
      const body = JSON.parse(bodyText) as Record<string, unknown>
      seenBodies.push(body)
      callIndex += 1
      return responder(body, callIndex)
    },
    { preconnect: (): void => {} },
  ) as typeof globalThis.fetch
  return { fetchImpl, seenBodies }
}

interface GatewayCall {
  readonly method: string
  readonly path: string
  readonly headers: Headers
  readonly bodyText: string
  readonly signal: AbortSignal | undefined
}

interface GatewayToolBody {
  readonly id: string
  readonly type: string
  readonly function: { readonly name: string; readonly arguments: string }
}

type GatewayToolHandler = (call: GatewayCall, body: GatewayToolBody) => Response | Promise<Response>

const createGatewayMock = (options: {
  readonly onToolExecute: GatewayToolHandler
  readonly failClientRegistration?: boolean
}) => {
  const state = {
    clients: [] as Array<Record<string, unknown>>,
    virtualKeys: [] as Array<Record<string, unknown>>,
    toolCalls: [] as Array<{
      readonly id: string
      readonly name: string
      readonly arguments: Record<string, unknown>
      readonly xBfVk: string | null
      readonly authorization: string | null
    }>,
    registrationFailures: 0,
    createdClientBody: undefined as Record<string, unknown> | undefined,
    createdVirtualKeyBody: undefined as Record<string, unknown> | undefined,
  }

  const fetchImpl = (async (
    input: string | URL | Request,
    init?: RequestInit,
  ): Promise<Response> => {
    const request = input instanceof Request ? input : new Request(String(input), init)
    const bodyText = request.body === null ? "" : await request.clone().text()
    const url = new URL(request.url)
    const call: GatewayCall = {
      method: request.method,
      path: `${url.pathname}${url.search}`,
      headers: request.headers,
      bodyText,
      signal: request.signal,
    }
    const path = url.pathname

    if (call.method === "GET" && path === "/api/mcp/clients") {
      return Response.json({ clients: state.clients })
    }
    if (call.method === "GET" && path === "/api/governance/virtual-keys") {
      return Response.json({ virtual_keys: state.virtualKeys })
    }
    if (call.method === "POST" && path === "/api/mcp/client") {
      if (options.failClientRegistration) {
        state.registrationFailures += 1
        return Response.json({ error: "mcp client connection failed" }, { status: 500 })
      }
      const body = JSON.parse(call.bodyText) as Record<string, unknown>
      state.createdClientBody = body
      state.clients.push({
        config: {
          client_id: "hound-client-id",
          name: body.name,
          tools_to_execute: body.tools_to_execute,
        },
        tools: [
          { name: "mcp_smart_search" },
          { name: "mcp_smart_fetch" },
          { name: "mcp_smart_crawl" },
          { name: "mcp_screenshot" },
          { name: "cache_clear" },
        ],
      })
      return Response.json({ status: "success" })
    }
    if (call.method === "DELETE" && path.startsWith("/api/mcp/client/")) {
      state.clients = state.clients.filter(
        (client) =>
          (client.config as Record<string, unknown>).client_id !==
          decodeURIComponent(path.split("/").pop() ?? ""),
      )
      return Response.json({ status: "success" })
    }
    if (call.method === "POST" && path === "/api/governance/virtual-keys") {
      const body = JSON.parse(call.bodyText) as Record<string, unknown>
      state.createdVirtualKeyBody = body
      const key = {
        id: "web-tools-vk-id",
        name: body.name,
        value: "sk-bf-web-tools-test-key",
        allow_all_providers: false,
        provider_configs: [],
        mcp_configs: body.mcp_configs,
      }
      state.virtualKeys.push(key)
      return Response.json({ virtual_key: key })
    }
    if (call.method === "DELETE" && path.startsWith("/api/governance/virtual-keys/")) {
      state.virtualKeys = state.virtualKeys.filter(
        (key) => key.id !== decodeURIComponent(path.split("/").pop() ?? ""),
      )
      return Response.json({ status: "success" })
    }
    if (call.method === "POST" && path === "/v1/mcp/tool/execute") {
      const body = JSON.parse(call.bodyText) as GatewayToolBody
      state.toolCalls.push({
        id: body.id,
        name: body.function.name,
        arguments: JSON.parse(body.function.arguments) as Record<string, unknown>,
        xBfVk: call.headers.get("x-bf-vk"),
        authorization: call.headers.get("authorization"),
      })
      return options.onToolExecute(call, body)
    }
    throw new Error(`Unexpected gateway request ${call.method} ${call.path}`)
  }) as typeof globalThis.fetch

  return { fetchImpl, state }
}

const houndSearchResponse = (
  callId: string,
  results: ReadonlyArray<Record<string, unknown>> = [
    {
      title: "The Go Programming Language",
      url: "https://go.dev/",
      snippet: "Go is an open source programming language.",
      domain: "go.dev",
      source: "brave",
    },
  ],
): Response =>
  Response.json({
    role: "tool",
    tool_call_id: callId,
    content: JSON.stringify({
      query: "golang",
      results,
      engines_used: ["brave"],
      engine_blocked: [],
      error: "",
    }),
  })

const houndFetchResponse = (callId: string): Response =>
  Response.json({
    role: "tool",
    tool_call_id: callId,
    content: JSON.stringify({
      status: 200,
      content: ["Example Domain\n\nThis domain is for use in documentation examples."],
      url: "https://example.com/",
      error: "",
      content_ok: true,
      fetcher_used: "http",
      extracted_type: "markdown",
      total_extracted_chars: 65,
      is_truncated: false,
      metadata: { title: "Example Domain" },
    }),
  })

const houndGatewayEnv = {
  BIFROST_MANAGEMENT_URL: "http://127.0.0.1:18080",
  BIFROST_MANAGEMENT_USERNAME: "admin",
  BIFROST_MANAGEMENT_PASSWORD: "admin-password",
  OPENAGENT_HOUND_URL: "http://127.0.0.1:18765",
  OPENAGENT_HOUND_GATEWAY_URL: "http://host.docker.internal:18765/mcp",
}

describe("Hound web tools in the agent runtime", () => {
  const handles: Array<SidecarServerHandle> = []
  let dataDir = ""

  const startAgentServer = async (options: {
    readonly modelFetch: typeof globalThis.fetch
    readonly gatewayFetch: typeof globalThis.fetch
    readonly agentTools?: ReadonlyArray<HostAgentTool>
  }): Promise<SidecarServerHandle> => {
    const handle = await startSidecarServer({
      token: TEST_TOKEN,
      dataDir,
      client: AI.make({ fetch: options.modelFetch }),
      resolverOptions,
      fetchImpl: options.gatewayFetch,
      vault: new InMemorySecretVault(),
      gatewayManagementEnv: houndGatewayEnv,
      ...(options.agentTools !== undefined ? { agentTools: options.agentTools } : {}),
    })
    handles.push(handle)
    return handle
  }

  const startRun = async (
    server: SidecarServerHandle,
    prompt: string,
  ): Promise<{ readonly runId: string; readonly reader: SseChunkReader }> => {
    const response = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ connectionId: "fixture", model: "model", prompt }),
    })
    expect(response.status).toBe(200)
    const runId = response.headers.get("x-openagent-run-id")
    if (!runId) throw new Error("Missing run id header")
    const reader = response.body?.getReader()
    if (!reader) throw new Error("Missing SSE stream reader")
    return { runId, reader: reader as SseChunkReader }
  }

  beforeEach(() => {
    dataDir = mkdtempSync(join(tmpdir(), "openagent-hound-agent-"))
  })

  afterEach(async () => {
    while (handles.length > 0) {
      const handle = handles.pop()
      if (handle) await handle.close()
    }
    if (dataDir.length > 0) {
      rmSync(dataDir, { recursive: true, force: true })
      dataDir = ""
    }
  })

  test("registers Hound through Bifrost and executes web_search with call id correlation", async () => {
    const gateway = createGatewayMock({
      onToolExecute: (_call, body) => houndSearchResponse(body.id),
    })
    const { fetchImpl: modelFetch, seenBodies } = createModelFetch((_body, callIndex) => {
      if (callIndex === 1) {
        return openAiSseResponse(
          makeToolCallChunks("search-turn", [
            {
              id: "call_search_1",
              name: WEB_TOOL_NAMES.webSearch,
              argumentsJson: '{"query":"golang","limit":2}',
            },
          ]),
        )
      }
      return openAiSseResponse(makeTextChunks("search-final", "Go is documented at go.dev."))
    })

    const server = await startAgentServer({
      modelFetch,
      gatewayFetch: gateway.fetchImpl,
    })
    const response = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ connectionId: "fixture", model: "model", prompt: "Search golang" }),
    })
    expect(response.status).toBe(200)
    const events = await parseSseResponse(response)

    expect(gateway.state.createdClientBody).toEqual({
      name: "hound",
      connection_type: "http",
      connection_string: "http://host.docker.internal:18765/mcp",
      auth_type: "none",
      tools_to_execute: ["mcp_smart_search", "mcp_smart_fetch", "mcp_smart_crawl", "mcp_screenshot", "cache_clear"],
      needs_session_stickiness: true,
      tool_execution_timeout: 70,
    })
    expect(gateway.state.createdVirtualKeyBody).toMatchObject({
      allow_all_providers: false,
      provider_configs: [],
      mcp_configs: [
        {
          mcp_client_name: "hound",
          tools_to_execute: ["mcp_smart_search", "mcp_smart_fetch", "mcp_smart_crawl", "mcp_screenshot", "cache_clear"],
        },
      ],
    })

    const runStart = events.find((event) => event.event === "run-start")
    expect(runStart?.data).toMatchObject({
      tools: [
        WEB_TOOL_NAMES.webSearch,
        WEB_TOOL_NAMES.webFetch,
        WEB_TOOL_NAMES.webCrawl,
        "mcp_list_tools",
        "mcp_call_tool",
      ],
    })

    expect(gateway.state.toolCalls).toHaveLength(1)
    expect(gateway.state.toolCalls[0]).toMatchObject({
      id: "call_search_1",
      name: "hound-mcp_smart_search",
      xBfVk: "sk-bf-web-tools-test-key",
      authorization: null,
      arguments: {
        query: "golang",
        options: { max_results: 12, cache_ttl: 300, page: 0 },
      },
    })

    const toolResult = events.find((event) => event.event === "tool-result")
    expect(toolResult?.data).toMatchObject({
      type: "tool-result",
      id: "call_search_1",
      name: WEB_TOOL_NAMES.webSearch,
      isError: false,
    })
    const output = toolResult?.data.output as Record<string, unknown>
    expect(output.query).toBe("golang")
    expect(output.partial).toBe(false)
    expect((output.results as Array<Record<string, unknown>>)[0]?.url).toBe("https://go.dev/")

    const turnTwoMessages = seenBodies[1]?.messages as Array<Record<string, unknown>>
    const toolMessage = turnTwoMessages.find((message) => message.role === "tool")
    expect(toolMessage).toMatchObject({ role: "tool", tool_call_id: "call_search_1" })
    expect(String(toolMessage?.content)).toContain("https://go.dev/")

    const runFinish = events.find((event) => event.event === "run-finish")
    expect(runFinish?.data).toMatchObject({ status: "completed", turns: 2 })
  })

  test("executes web_fetch through the egress proxy and rejects http input before execution", async () => {
    const gateway = createGatewayMock({
      onToolExecute: (_call, body) => houndFetchResponse(body.id),
    })
    let modelCall = 0
    const { fetchImpl: modelFetch } = createModelFetch(() => {
      modelCall += 1
      if (modelCall === 1) {
        return openAiSseResponse(
          makeToolCallChunks("fetch-turn", [
            {
              id: "call_fetch_1",
              name: WEB_TOOL_NAMES.webFetch,
              argumentsJson: '{"url":"https://example.com/","maxCharacters":1000}',
            },
          ]),
        )
      }
      if (modelCall === 2) {
        return openAiSseResponse(
          makeToolCallChunks("fetch-bad-turn", [
            {
              id: "call_fetch_bad",
              name: WEB_TOOL_NAMES.webFetch,
              argumentsJson: '{"url":"http://example.com/"}',
            },
          ]),
        )
      }
      return openAiSseResponse(makeTextChunks("fetch-final", "Fetched."))
    })

    const server = await startAgentServer({
      modelFetch,
      gatewayFetch: gateway.fetchImpl,
    })
    const { reader } = await startRun(server, "Fetch example")
    const events = await drainSseReader(reader, "")

    expect(gateway.state.toolCalls).toHaveLength(1)
    expect(gateway.state.toolCalls[0]).toMatchObject({
      id: "call_fetch_1",
      name: "hound-mcp_smart_fetch",
    })
    const fetchArgs = gateway.state.toolCalls[0]?.arguments as {
      url: string
      force_fetcher: string
      cache_ttl: number
      options: Record<string, unknown>
    }
    expect(fetchArgs.url).toBe("https://example.com/")
    expect(fetchArgs.force_fetcher).toBe("http")
    expect(fetchArgs.cache_ttl).toBe(300)
    expect(fetchArgs.options.proxy).toMatch(
      /^http:\/\/openagent:[a-f0-9]+@127\.0\.0\.1:\d+$/,
    )
    expect(fetchArgs.options.respect_robots).toBe(false)
    expect(fetchArgs.options.include_media).toBe(false)
    expect(fetchArgs.options.include_links).toBe(false)

    const results = events.filter((event) => event.event === "tool-result")
    expect(results).toHaveLength(2)
    expect(results[0]?.data).toMatchObject({
      id: "call_fetch_1",
      name: WEB_TOOL_NAMES.webFetch,
      isError: false,
    })
    expect(results[0]?.data.output).toMatchObject({
      url: "https://example.com/",
      title: "Example Domain",
      contentFormat: "markdown",
      truncated: false,
    })
    expect(results[1]?.data).toMatchObject({
      id: "call_fetch_bad",
      name: WEB_TOOL_NAMES.webFetch,
      isError: true,
    })
    expect(results[1]?.data.output).toMatchObject({
      error: expect.stringContaining("https"),
    })
  })

  test("isolates Hound execution failures from inference and local tools", async () => {
    const gateway = createGatewayMock({
      onToolExecute: () => Response.json({ error: "mcp tool failed" }, { status: 500 }),
    })
    let localExecutions = 0
    const localTool: HostAgentTool = {
      name: "local_probe",
      description: "Local probe",
      capability: { kind: "host-fixture" },
      parameters: { type: "object", additionalProperties: false, properties: {} },
      parseInput: () => ({ ok: true, value: {} }),
      execute: async () => {
        localExecutions += 1
        return { ok: true }
      },
    }
    const { fetchImpl: modelFetch } = createModelFetch((_body, callIndex) => {
      if (callIndex === 1) {
        return openAiSseResponse(
          makeToolCallChunks("fail-turn", [
            {
              id: "call_search_fail",
              name: WEB_TOOL_NAMES.webSearch,
              argumentsJson: '{"query":"golang"}',
            },
          ]),
        )
      }
      if (callIndex === 2) {
        return openAiSseResponse(
          makeToolCallChunks("local-turn", [
            {
              id: "call_local_1",
              name: "local_probe",
              argumentsJson: "{}",
            },
          ]),
        )
      }
      return openAiSseResponse(makeTextChunks("local-final", "Still working locally."))
    })

    const server = await startAgentServer({
      modelFetch,
      gatewayFetch: gateway.fetchImpl,
      agentTools: [localTool],
    })
    const response = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ connectionId: "fixture", model: "model", prompt: "Run tools" }),
    })
    const events = await parseSseResponse(response)
    const toolResults = events.filter((event) => event.event === "tool-result")
    expect(toolResults).toHaveLength(2)
    expect(toolResults[0]?.data).toMatchObject({
      name: WEB_TOOL_NAMES.webSearch,
      isError: true,
    })
    expect(toolResults[1]?.data).toMatchObject({
      name: "local_probe",
      isError: false,
    })
    expect(localExecutions).toBe(1)
    expect(events.find((event) => event.event === "run-finish")?.data).toMatchObject({
      status: "completed",
      turns: 3,
    })
  })

  test("keeps inference and local tools working when Hound registration fails at startup", async () => {
    const gateway = createGatewayMock({
      failClientRegistration: true,
      onToolExecute: () => Response.json({ error: "should not run" }, { status: 500 }),
    })
    const localTool: HostAgentTool = {
      name: "local_probe",
      description: "Local probe",
      capability: { kind: "host-fixture" },
      parameters: { type: "object", additionalProperties: false, properties: {} },
      parseInput: () => ({ ok: true, value: {} }),
      execute: async () => ({ ok: true }),
    }
    const { fetchImpl: modelFetch } = createModelFetch((_body, callIndex) => {
      if (callIndex === 1) {
        return openAiSseResponse(
          makeToolCallChunks("startup-local-turn", [
            {
              id: "call_local_startup",
              name: "local_probe",
              argumentsJson: "{}",
            },
          ]),
        )
      }
      return openAiSseResponse(makeTextChunks("startup-local-final", "Local tool works."))
    })

    const server = await startAgentServer({
      modelFetch,
      gatewayFetch: gateway.fetchImpl,
      agentTools: [localTool],
    })
    const response = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ connectionId: "fixture", model: "model", prompt: "Local only" }),
    })
    const events = await parseSseResponse(response)
    expect(gateway.state.registrationFailures).toBe(1)
    expect(gateway.state.toolCalls).toHaveLength(0)
    expect(events.find((event) => event.event === "tool-result")?.data).toMatchObject({
      name: "local_probe",
      isError: false,
    })
    expect(events.find((event) => event.event === "run-finish")?.data).toMatchObject({
      status: "completed",
      turns: 2,
    })
  })

  test("cancels an in-flight Bifrost MCP execution without emitting a tool result", async () => {
    let toolStarted: (() => void) | undefined
    const started = new Promise<void>((resolve) => {
      toolStarted = resolve
    })
    let gatewayAborted = false
    const gateway = createGatewayMock({
      onToolExecute: (call, body) => {
        toolStarted?.()
        return new Promise<Response>((_resolve, reject) => {
          const abort = (): void => {
            gatewayAborted = true
            reject(call.signal?.reason ?? new DOMException("aborted", "AbortError"))
          }
          if (call.signal?.aborted) {
            abort()
            return
          }
          call.signal?.addEventListener("abort", abort, { once: true })
          void body
        })
      },
    })
    let modelCalls = 0
    const { fetchImpl: modelFetch } = createModelFetch(() => {
      modelCalls += 1
      return openAiSseResponse(
        makeToolCallChunks(`cancel-turn-${modelCalls}`, [
          {
            id: "call_slow_search",
            name: WEB_TOOL_NAMES.webSearch,
            argumentsJson: '{"query":"golang"}',
          },
        ]),
      )
    })

    const server = await startAgentServer({
      modelFetch,
      gatewayFetch: gateway.fetchImpl,
    })
    const { runId, reader } = await startRun(server, "Slow search")
    const prefix = await readSseUntilEvent(reader, "turn-finish")
    await started

    const startedCancel = Date.now()
    const cancelRes = await fetch(
      `http://127.0.0.1:${server.port}/v1/agent/runs/${encodeURIComponent(runId)}/cancel`,
      { method: "POST", headers: authHeaders },
    )
    expect(cancelRes.status).toBe(200)
    const rest = await drainSseReader(reader, prefix.buffer)
    const allEvents = [...prefix.events, ...rest]
    expect(Date.now() - startedCancel).toBeLessThan(1500)
    expect(gatewayAborted).toBe(true)
    expect(modelCalls).toBe(1)
    expect(allEvents.filter((event) => event.event === "tool-result")).toHaveLength(0)
    expect(allEvents.find((event) => event.event === "run-finish")?.data).toMatchObject({
      status: "cancelled",
    })
  })

  test("executes a duplicate tool call id at most once per run", async () => {
    const gateway = createGatewayMock({
      onToolExecute: () => Response.json({ error: "not used" }, { status: 500 }),
    })
    let executions = 0
    const localTool: HostAgentTool = {
      name: "local_probe",
      description: "Local probe",
      capability: { kind: "host-fixture" },
      parameters: { type: "object", additionalProperties: false, properties: {} },
      parseInput: () => ({ ok: true, value: {} }),
      execute: async () => {
        executions += 1
        return { execution: executions }
      },
    }
    const { fetchImpl: modelFetch } = createModelFetch((_body, callIndex) => {
      if (callIndex === 1 || callIndex === 2) {
        return openAiSseResponse(
          makeToolCallChunks(`dup-turn-${callIndex}`, [
            {
              id: "call_same_id",
              name: "local_probe",
              argumentsJson: "{}",
            },
          ]),
        )
      }
      return openAiSseResponse(makeTextChunks("dup-final", "Done once."))
    })

    const server = await startAgentServer({
      modelFetch,
      gatewayFetch: gateway.fetchImpl,
      agentTools: [localTool],
    })
    const response = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ connectionId: "fixture", model: "model", prompt: "Duplicate id" }),
    })
    const events = await parseSseResponse(response)
    const results = events.filter((event) => event.event === "tool-result")
    expect(executions).toBe(1)
    expect(results).toHaveLength(2)
    expect(results[0]?.data).toMatchObject({
      id: "call_same_id",
      isError: false,
      output: { execution: 1 },
    })
    expect(results[1]?.data).toMatchObject({
      id: "call_same_id",
      isError: true,
    })
    expect(results[1]?.data.output).toMatchObject({
      error: expect.stringContaining("already executed"),
    })
  })
})
