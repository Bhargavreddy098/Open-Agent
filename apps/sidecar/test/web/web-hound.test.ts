import { describe, expect, test } from "bun:test"
import { Secret } from "@openagent/ai"
import {
  BifrostMcpError,
  BifrostManagementClient,
  HOUND_MCP_ALLOWED_TOOLS,
  HOUND_MCP_CLIENT_NAME,
  HOUND_VIRTUAL_KEY_NAME,
} from "../../src/gateway/bifrost/index.ts"
import {
  WebCapabilityError,
  createHoundBifrostProvider,
  parseHoundGatewayUrl,
  parseHoundLoopbackUrl,
  registerHoundMcp,
  resolveHoundEnvConfig,
  type WebExecutionContext,
} from "../../src/web/index.ts"

const BASE_URL = "http://127.0.0.1:18080"

interface RecordedRequest {
  readonly url: string
  readonly path: string
  readonly method: string
  readonly headers: Headers
  readonly bodyText: string
  readonly signal: AbortSignal | undefined
}

type FakeHandler = (request: RecordedRequest) => Response | Promise<Response>

const jsonResponse = (body: unknown, status = 200): Response =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  })

const createFakeFetch = (
  handler: FakeHandler,
): { readonly fetchImpl: typeof globalThis.fetch; readonly requests: Array<RecordedRequest> } => {
  const requests: Array<RecordedRequest> = []
  const fetchImpl = (async (
    input: string | URL | Request,
    init?: RequestInit,
  ): Promise<Response> => {
    const request = input instanceof Request ? input : new Request(String(input), init)
    const bodyText = request.body === null ? "" : await request.clone().text()
    const url = new URL(request.url)
    const recorded: RecordedRequest = {
      url: request.url,
      path: `${url.pathname}${url.search}`,
      method: request.method,
      headers: request.headers,
      bodyText,
      signal: request.signal,
    }
    requests.push(recorded)
    return handler(recorded)
  }) as typeof globalThis.fetch
  return { fetchImpl, requests }
}

const makeClient = (fetchImpl: typeof globalThis.fetch): BifrostManagementClient =>
  new BifrostManagementClient({
    baseURL: BASE_URL,
    username: "admin",
    password: Secret.make("admin-password"),
    fetchImpl,
  })

const makeContext = (callId: string, signal = new AbortController().signal): WebExecutionContext => ({
  callId,
  signal,
})

const toolResultResponse = (toolCallId: string, houndPayload: unknown): Response =>
  jsonResponse({
    role: "tool",
    tool_call_id: toolCallId,
    content: JSON.stringify(houndPayload),
  })

const houndSearchPayload = (overrides: Record<string, unknown> = {}): Record<string, unknown> => ({
  query: "golang",
  results: [
    {
      title: "The Go Programming Language",
      url: "https://go.dev/",
      snippet: "Go is an open source programming language.",
      domain: "go.dev",
      source: "brave",
    },
    {
      title: "Go Documentation",
      url: "https://go.dev/doc/",
      snippet: "Official documentation.",
      domain: "go.dev",
      source: "yandex",
    },
  ],
  engines_used: ["brave", "yandex"],
  engine_blocked: [],
  total_results: 2,
  error: "",
  ...overrides,
})

const houndFetchPayload = (overrides: Record<string, unknown> = {}): Record<string, unknown> => ({
  status: 200,
  content: ["Example Domain\n\nThis domain is for use in documentation examples."],
  url: "https://example.com/",
  error: "",
  content_ok: true,
  fetcher_used: "http",
  extracted_type: "markdown",
  total_extracted_chars: 57,
  is_truncated: false,
  metadata: { title: "Example Domain" },
  ...overrides,
})

describe("Hound environment configuration", () => {
  test("accepts loopback runtime and local gateway bridge URLs", () => {
    expect(parseHoundLoopbackUrl("http://127.0.0.1:18765")).toBe("http://127.0.0.1:18765")
    expect(parseHoundLoopbackUrl("http://localhost:18765/")).toBe("http://localhost:18765")
    expect(parseHoundGatewayUrl("http://host.docker.internal:18765/mcp")).toBe(
      "http://host.docker.internal:18765/mcp",
    )
    expect(parseHoundGatewayUrl("http://127.0.0.1:18765/mcp")).toBe(
      "http://127.0.0.1:18765/mcp",
    )
  })

  test("rejects unsafe or malformed Hound URLs", () => {
    for (const bad of [
      "https://127.0.0.1:18765",
      "http://example.com:18765",
      "http://user:pass@127.0.0.1:18765",
      "http://127.0.0.1:18765/mcp",
      "http://127.0.0.1",
      "http://127.0.0.1:99999",
      "http://127.0.0.1:18765?x=1",
    ]) {
      expect(() => parseHoundLoopbackUrl(bad), bad).toThrow()
    }
    for (const bad of [
      "http://evil.example:18765/mcp",
      "http://host.docker.internal:18765/other",
      "http://host.docker.internal:18765/mcp?x=1",
      "http://host.docker.internal:18765",
      "https://host.docker.internal:18765/mcp",
    ]) {
      expect(() => parseHoundGatewayUrl(bad), bad).toThrow()
    }
  })

  test("requires both runtime and gateway URLs together", () => {
    expect(resolveHoundEnvConfig({})).toBeNull()
    expect(() =>
      resolveHoundEnvConfig({ OPENAGENT_HOUND_URL: "http://127.0.0.1:18765" }),
    ).toThrow()
    expect(() =>
      resolveHoundEnvConfig({
        OPENAGENT_HOUND_GATEWAY_URL: "http://host.docker.internal:18765/mcp",
      }),
    ).toThrow()
    expect(
      resolveHoundEnvConfig({
        OPENAGENT_HOUND_URL: "http://127.0.0.1:18765",
        OPENAGENT_HOUND_GATEWAY_URL: "http://host.docker.internal:18765/mcp",
      }),
    ).toEqual({
      runtimeUrl: "http://127.0.0.1:18765",
      gatewayUrl: "http://host.docker.internal:18765/mcp",
    })
  })
})

describe("Bifrost MCP management client", () => {
  test("parses MCP clients without exposing connection secrets", async () => {
    const { fetchImpl, requests } = createFakeFetch((request) => {
      expect(request.path).toBe("/api/mcp/clients?limit=100&search=hound")
      expect(request.headers.get("authorization")).toStartWith("Basic ")
      return jsonResponse({
        clients: [
          {
            config: {
              client_id: "client-1",
              name: "hound",
              tools_to_execute: ["mcp_smart_search", "mcp_smart_fetch"],
              connection_string: { value: "http://host.docker.internal:9999/mcp" },
            },
            tools: [{ name: "mcp_smart_search" }, { name: "mcp_smart_fetch" }],
          },
        ],
      })
    })
    const clients = await makeClient(fetchImpl).listMcpClients("hound")
    expect(clients).toEqual([
      {
        clientId: "client-1",
        name: "hound",
        tools: ["mcp_smart_search", "mcp_smart_fetch"],
        toolsToExecute: ["mcp_smart_search", "mcp_smart_fetch"],
      },
    ])
    expect(requests).toHaveLength(1)
  })

  test("rejects malformed MCP client and virtual key responses", async () => {
    const { fetchImpl } = createFakeFetch(() => jsonResponse({ clients: [{ config: {} }] }))
    await expect(makeClient(fetchImpl).listMcpClients()).rejects.toThrow(
      "Invalid Bifrost MCP client record",
    )
    const badKeys = createFakeFetch(() => jsonResponse({ virtual_keys: [{ id: "", name: "x" }] }))
    await expect(makeClient(badKeys.fetchImpl).listVirtualKeys("x")).rejects.toThrow(
      "Invalid Bifrost virtual key record",
    )
    const emptyKeys = createFakeFetch(() => jsonResponse({ virtual_keys: null }))
    expect(await makeClient(emptyKeys.fetchImpl).listVirtualKeys("x")).toEqual([])
    const emptyClients = createFakeFetch(() => jsonResponse({ clients: null }))
    expect(await makeClient(emptyClients.fetchImpl).listMcpClients("hound")).toEqual([])
  })

  test("creates an HTTP MCP client with the exact tool allowlist and timeout", async () => {
    const { fetchImpl, requests } = createFakeFetch(() => jsonResponse({ status: "success" }))
    await makeClient(fetchImpl).createMcpClient({
      name: "hound",
      connectionString: "http://host.docker.internal:18765/mcp",
      toolsToExecute: ["mcp_smart_search", "mcp_smart_fetch"],
      toolExecutionTimeoutSeconds: 35,
    })
    expect(requests).toHaveLength(1)
    const request = requests[0]
    expect(request?.method).toBe("POST")
    expect(request?.path).toBe("/api/mcp/client")
    expect(JSON.parse(request?.bodyText ?? "{}")).toEqual({
      name: "hound",
      connection_type: "http",
      connection_string: "http://host.docker.internal:18765/mcp",
      auth_type: "none",
      tools_to_execute: ["mcp_smart_search", "mcp_smart_fetch"],
      needs_session_stickiness: true,
      tool_execution_timeout: 35,
    })
  })

  test("creates an MCP-only virtual key without provider access", async () => {
    const { fetchImpl, requests } = createFakeFetch((request) => {
      const body = JSON.parse(request.bodyText) as Record<string, unknown>
      return jsonResponse({
        virtual_key: {
          id: "vk-1",
          name: body.name,
          value: "sk-bf-secret-value",
          allow_all_providers: false,
          provider_configs: [],
          mcp_configs: body.mcp_configs,
        },
      })
    })
    const created = await makeClient(fetchImpl).createMcpVirtualKey({
      name: HOUND_VIRTUAL_KEY_NAME,
      description: "OpenAgent web tools",
      mcpClientName: HOUND_MCP_CLIENT_NAME,
      toolsToExecute: HOUND_MCP_ALLOWED_TOOLS,
    })
    expect(created.id).toBe("vk-1")
    expect(Secret.value(created.secret)).toBe("sk-bf-secret-value")
    const body = JSON.parse(requests[0]?.bodyText ?? "{}")
    expect(body).toMatchObject({
      name: HOUND_VIRTUAL_KEY_NAME,
      allow_all_providers: false,
      provider_configs: [],
      mcp_configs: [
        {
          mcp_client_name: "hound",
          tools_to_execute: ["mcp_smart_search", "mcp_smart_fetch", "mcp_smart_crawl", "mcp_screenshot", "cache_clear"],
        },
      ],
    })
  })

  test("executes MCP tools with the virtual key and preserves call id correlation", async () => {
    const { fetchImpl, requests } = createFakeFetch((request) => {
      const body = JSON.parse(request.bodyText) as Record<string, unknown>
      return toolResultResponse(String(body.id), { ok: true })
    })
    const client = makeClient(fetchImpl)
    const result = await client.executeMcpTool(
      {
        id: "call_corr_1",
        name: "hound-mcp_smart_search",
        argumentsJson: '{"query":"golang"}',
      },
      {
        virtualKey: Secret.make("sk-bf-test-key"),
        signal: new AbortController().signal,
        timeoutMs: 1000,
        maxResponseBytes: 10_000,
      },
    )
    expect(result).toEqual({ toolCallId: "call_corr_1", content: '{"ok":true}' })
    const request = requests[0]
    expect(request?.path).toBe("/v1/mcp/tool/execute")
    expect(request?.method).toBe("POST")
    expect(request?.headers.get("x-bf-vk")).toBe("sk-bf-test-key")
    expect(request?.headers.get("authorization")).toBeNull()
    expect(JSON.parse(request?.bodyText ?? "{}")).toEqual({
      id: "call_corr_1",
      type: "function",
      function: {
        name: "hound-mcp_smart_search",
        arguments: '{"query":"golang"}',
      },
    })
  })

  test("rejects mismatched, malformed, oversized, and HTTP error responses", async () => {
    const signal = new AbortController().signal
    const call = {
      id: "call_1",
      name: "hound-mcp_smart_search",
      argumentsJson: "{}",
    }
    const baseOptions = {
      virtualKey: Secret.make("sk-bf-test-key"),
      signal,
      timeoutMs: 1000,
      maxResponseBytes: 100,
    }

    const mismatched = createFakeFetch(() => toolResultResponse("call_other", {}))
    await expect(
      makeClient(mismatched.fetchImpl).executeMcpTool(call, baseOptions),
    ).rejects.toMatchObject({ code: "malformed" })

    const malformed = createFakeFetch(
      () => new Response("not-json", { status: 200 }),
    )
    await expect(
      makeClient(malformed.fetchImpl).executeMcpTool(call, baseOptions),
    ).rejects.toMatchObject({ code: "malformed" })

    const forbidden = createFakeFetch(
      () => jsonResponse({ error: { type: "mcp_tool_blocked" } }, 403),
    )
    await expect(
      makeClient(forbidden.fetchImpl).executeMcpTool(call, baseOptions),
    ).rejects.toMatchObject({ code: "http_error", httpStatus: 403 })

    const oversized = createFakeFetch(
      () =>
        new Response(
          new ReadableStream({
            start(controller) {
              controller.enqueue(new TextEncoder().encode("x".repeat(200)))
              controller.close()
            },
          }),
          { status: 200 },
        ),
    )
    await expect(
      makeClient(oversized.fetchImpl).executeMcpTool(call, baseOptions),
    ).rejects.toMatchObject({ code: "oversized" })

    const unavailable = createFakeFetch(() => {
      throw new TypeError("connection refused")
    })
    await expect(
      makeClient(unavailable.fetchImpl).executeMcpTool(call, baseOptions),
    ).rejects.toMatchObject({ code: "unavailable" })
  })

  test("enforces timeout and caller cancellation on MCP execution", async () => {
    const call = {
      id: "call_slow",
      name: "hound-mcp_smart_fetch",
      argumentsJson: "{}",
    }
    const hanging = (request: RecordedRequest): Promise<Response> =>
      new Promise((_resolve, reject) => {
        const onAbort = (): void => {
          reject(request.signal?.reason ?? new DOMException("aborted", "AbortError"))
        }
        if (request.signal?.aborted) {
          onAbort()
          return
        }
        request.signal?.addEventListener("abort", onAbort, { once: true })
      })

    const timeoutFetch = createFakeFetch(hanging)
    await expect(
      makeClient(timeoutFetch.fetchImpl).executeMcpTool(call, {
        virtualKey: Secret.make("sk-bf-test-key"),
        signal: new AbortController().signal,
        timeoutMs: 20,
        maxResponseBytes: 1000,
      }),
    ).rejects.toMatchObject({ code: "timeout" })

    const cancelFetch = createFakeFetch(hanging)
    const controller = new AbortController()
    const pending = makeClient(cancelFetch.fetchImpl).executeMcpTool(call, {
      virtualKey: Secret.make("sk-bf-test-key"),
      signal: controller.signal,
      timeoutMs: 5000,
      maxResponseBytes: 1000,
    })
    setTimeout(() => controller.abort(), 20)
    await expect(pending).rejects.toMatchObject({ code: "aborted" })
    expect(cancelFetch.requests).toHaveLength(1)
  })
})

describe("Hound MCP registration through Bifrost", () => {
  test("removes stale hound registration and grants only search, fetch, and crawl", async () => {
    const state = {
      clients: [
        {
          config: {
            client_id: "old-client",
            name: "hound",
            tools_to_execute: ["mcp_smart_search", "mcp_smart_fetch", "mcp_smart_crawl", "mcp_screenshot", "cache_clear"],
          },
          tools: [{ name: "mcp_smart_search" }],
        },
        {
          config: {
            client_id: "other-client",
            name: "other",
            tools_to_execute: ["other_tool"],
          },
          tools: [{ name: "other_tool" }],
        },
      ],
      virtualKeys: [
        { id: "old-vk", name: HOUND_VIRTUAL_KEY_NAME },
        { id: "other-vk", name: "other-vk" },
      ],
      createdClientBody: undefined as Record<string, unknown> | undefined,
      createdVkBody: undefined as Record<string, unknown> | undefined,
    }

    const { fetchImpl, requests } = createFakeFetch((request) => {
      const path = new URL(request.url).pathname
      if (request.method === "GET" && path === "/api/mcp/clients") {
        return jsonResponse({ clients: state.clients })
      }
      if (request.method === "GET" && path === "/api/governance/virtual-keys") {
        return jsonResponse({ virtual_keys: state.virtualKeys })
      }
      if (request.method === "DELETE" && path === "/api/mcp/client/old-client") {
        state.clients = state.clients.filter(
          (client) => client.config.client_id !== "old-client",
        )
        return jsonResponse({ status: "success" })
      }
      if (request.method === "DELETE" && path === "/api/governance/virtual-keys/old-vk") {
        state.virtualKeys = state.virtualKeys.filter((key) => key.id !== "old-vk")
        return jsonResponse({ status: "success" })
      }
      if (request.method === "POST" && path === "/api/mcp/client") {
        const body = JSON.parse(request.bodyText) as Record<string, unknown>
        state.createdClientBody = body
        state.clients.push({
          config: {
            client_id: "new-client",
            name: String(body.name),
            tools_to_execute: body.tools_to_execute as string[],
          },
          tools: [
            { name: "mcp_smart_search" },
            { name: "mcp_smart_fetch" },
            { name: "mcp_smart_crawl" },
            { name: "mcp_screenshot" },
            { name: "cache_clear" },
          ],
        })
        return jsonResponse({ status: "success" })
      }
      if (request.method === "DELETE" && path === "/api/mcp/client/new-client") {
        state.clients = state.clients.filter(
          (client) => client.config.client_id !== "new-client",
        )
        return jsonResponse({ status: "success" })
      }
      if (request.method === "POST" && path === "/api/governance/virtual-keys") {
        const body = JSON.parse(request.bodyText) as Record<string, unknown>
        state.createdVkBody = body
        return jsonResponse({
          virtual_key: {
            id: "new-vk",
            name: body.name,
            value: "sk-bf-web-tools-key",
            allow_all_providers: false,
            provider_configs: [],
            mcp_configs: body.mcp_configs,
          },
        })
      }
      throw new Error(`Unexpected request ${request.method} ${request.url}`)
    })

    const registered = await registerHoundMcp({
      management: makeClient(fetchImpl),
      gatewayUrl: "http://host.docker.internal:18765/mcp",
    })

    expect(registered.clientName).toBe("hound")
    expect(registered.searchToolName).toBe("hound-mcp_smart_search")
    expect(registered.fetchToolName).toBe("hound-mcp_smart_fetch")
    expect(registered.crawlToolName).toBe("hound-mcp_smart_crawl")
    expect(Secret.value(registered.virtualKey)).toBe("sk-bf-web-tools-key")
    expect(state.createdClientBody).toEqual({
      name: "hound",
      connection_type: "http",
      connection_string: "http://host.docker.internal:18765/mcp",
      auth_type: "none",
      tools_to_execute: ["mcp_smart_search", "mcp_smart_fetch", "mcp_smart_crawl", "mcp_screenshot", "cache_clear"],
      needs_session_stickiness: true,
      tool_execution_timeout: 70,
    })
    expect(state.createdVkBody).toEqual({
      name: "openagent-web-tools",
      description:
        "OpenAgent web tools via Hound MCP: smart_search, smart_fetch, smart_crawl, screenshot, cache_clear only",
      allow_all_providers: false,
      provider_configs: [],
      mcp_configs: [
        {
          mcp_client_name: "hound",
          tools_to_execute: ["mcp_smart_search", "mcp_smart_fetch", "mcp_smart_crawl", "mcp_screenshot", "cache_clear"],
        },
      ],
    })
    expect(state.virtualKeys.map((key) => key.id)).toEqual(["other-vk"])
    expect(state.clients.map((client) => client.config.client_id)).toEqual([
      "other-client",
      "new-client",
    ])
    expect(
      requests.some(
        (request) =>
          request.method === "DELETE" &&
          request.path === "/api/governance/virtual-keys/old-vk",
      ),
    ).toBe(true)
    expect(
      requests.some(
        (request) =>
          request.method === "DELETE" &&
          request.path === "/api/mcp/client/old-client",
      ),
    ).toBe(true)
  })

  test("fails closed and removes the new client if Hound exposes unexpected tools", async () => {
    const state = {
      created: false,
      deleted: [] as string[],
      virtualKeyCreated: false,
    }
    const { fetchImpl } = createFakeFetch((request) => {
      const path = new URL(request.url).pathname
      if (request.method === "GET" && path === "/api/mcp/clients") {
        return jsonResponse({
          clients: state.created
            ? [
                {
                  config: {
                    client_id: "new-client",
                    name: "hound",
                    tools_to_execute: ["mcp_smart_search"],
                  },
                  tools: [{ name: "mcp_smart_search" }],
                },
              ]
            : [],
        })
      }
      if (request.method === "GET" && path === "/api/governance/virtual-keys") {
        return jsonResponse({ virtual_keys: [] })
      }
      if (request.method === "POST" && path === "/api/mcp/client") {
        state.created = true
        return jsonResponse({ status: "success" })
      }
      if (request.method === "DELETE" && path.startsWith("/api/mcp/client/")) {
        state.deleted.push(path)
        return jsonResponse({ status: "success" })
      }
      if (request.method === "POST" && path === "/api/governance/virtual-keys") {
        state.virtualKeyCreated = true
        return jsonResponse({})
      }
      throw new Error(`Unexpected request ${request.method} ${path}`)
    })

    await expect(
      registerHoundMcp({
        management: makeClient(fetchImpl),
        gatewayUrl: "http://host.docker.internal:18765/mcp",
      }),
    ).rejects.toThrow("Bifrost did not expose the required Hound web tools")
    expect(state.deleted).toEqual(["/api/mcp/client/new-client"])
    expect(state.virtualKeyCreated).toBe(false)
  })

  test("cleans up the created MCP client when virtual key creation fails", async () => {
    const deleted: Array<string> = []
    let created = false
    const { fetchImpl } = createFakeFetch((request) => {
      const path = new URL(request.url).pathname
      if (request.method === "GET" && path === "/api/mcp/clients") {
        return jsonResponse({
          clients: created
            ? [
                {
                  config: {
                    client_id: "new-client",
                    name: "hound",
                    tools_to_execute: ["mcp_smart_search", "mcp_smart_fetch", "mcp_smart_crawl", "mcp_screenshot", "cache_clear"],
                  },
                  tools: [
                    { name: "mcp_smart_search" },
                    { name: "mcp_smart_fetch" },
                    { name: "mcp_smart_crawl" },
                    { name: "mcp_screenshot" },
                    { name: "cache_clear" },
                  ],
                },
              ]
            : [],
        })
      }
      if (request.method === "GET" && path === "/api/governance/virtual-keys") {
        return jsonResponse({ virtual_keys: [] })
      }
      if (request.method === "POST" && path === "/api/mcp/client") {
        created = true
        return jsonResponse({ status: "success" })
      }
      if (request.method === "DELETE" && path === "/api/mcp/client/new-client") {
        deleted.push(path)
        return jsonResponse({ status: "success" })
      }
      if (request.method === "POST" && path === "/api/governance/virtual-keys") {
        return jsonResponse({ error: "failed" }, 500)
      }
      throw new Error(`Unexpected request ${request.method} ${path}`)
    })

    await expect(
      registerHoundMcp({
        management: makeClient(fetchImpl),
        gatewayUrl: "http://127.0.0.1:18765/mcp",
      }),
    ).rejects.toThrow("HTTP 500")
    expect(deleted).toEqual(["/api/mcp/client/new-client"])
  })
})

describe("Hound Bifrost adapter", () => {
  const makeProvider = (
    handler: FakeHandler,
    overrides: Partial<Parameters<typeof createHoundBifrostProvider>[0]> = {},
  ) => {
    const fake = createFakeFetch(handler)
    const provider = createHoundBifrostProvider({
      management: makeClient(fake.fetchImpl),
      virtualKey: Secret.make("sk-bf-web-tools"),
      searchToolName: "hound-mcp_smart_search",
      fetchToolName: "hound-mcp_smart_fetch",
      crawlToolName: "hound-mcp_smart_crawl",
      egressProxyUrl: "http://host.docker.internal:53535",
      ...overrides,
    })
    return { provider, requests: fake.requests }
  }

  const parseArguments = (bodyText: string): Record<string, unknown> => {
    const envelope = JSON.parse(bodyText) as {
      function: { arguments: string; name: string }
      id: string
    }
    return {
      id: envelope.id,
      name: envelope.function.name,
      arguments: JSON.parse(envelope.function.arguments) as Record<string, unknown>,
    }
  }

  test("calls smart_search through Bifrost with internal overfetch and maps results", async () => {
    const { provider, requests } = makeProvider((request) => {
      const body = JSON.parse(request.bodyText) as { id: string }
      return toolResultResponse(body.id, houndSearchPayload())
    })

    const response = await provider.search(
      {
        query: "golang",
        limit: 5,
        page: 2,
        language: "en",
        region: "us",
        site: "go.dev",
        freshness: "week",
      },
      makeContext("call_search_1"),
    )

    expect(response).toEqual({
      query: "golang",
      partial: false,
      results: [
        {
          title: "The Go Programming Language",
          url: "https://go.dev/",
          snippet: "Go is an open source programming language.",
          domain: "go.dev",
          source: "brave",
        },
        {
          title: "Go Documentation",
          url: "https://go.dev/doc/",
          snippet: "Official documentation.",
          domain: "go.dev",
          source: "yandex",
        },
      ],
    })
    expect(requests).toHaveLength(1)
    expect(requests[0]?.headers.get("x-bf-vk")).toBe("sk-bf-web-tools")
    const parsed = parseArguments(requests[0]?.bodyText ?? "{}")
    expect(parsed).toEqual({
      id: "call_search_1",
      name: "hound-mcp_smart_search",
      arguments: {
        query: "golang",
        options: {
          max_results: 15,
          cache_ttl: 300,
          page: 2,
          language: "en",
          region: "us",
          site: "go.dev",
          freshness: "week",
        },
      },
    })
  })

  test("drops relative Brave redirect URLs, marks partial, and honors result limit", async () => {
    const { provider } = makeProvider((request) => {
      const body = JSON.parse(request.bodyText) as { id: string }
      return toolResultResponse(
        body.id,
        houndSearchPayload({
          results: [
            {
              title: "Brave Redirect",
              url: "/go/v1/abc",
              snippet: "relative redirect",
              source: "brave",
            },
            {
              title: "Valid A",
              url: "https://a.example/",
              snippet: "a",
              source: "yandex",
            },
            {
              title: "Valid B",
              url: "https://b.example/",
              snippet: "b",
              source: "yahoo",
            },
          ],
        }),
      )
    })
    const response = await provider.search(
      { query: "test", limit: 1, page: 0 },
      makeContext("call_limit"),
    )
    expect(response.partial).toBe(true)
    expect(response.results).toHaveLength(1)
    expect(response.results[0]?.url).toBe("https://a.example/")
  })

  test("maps blocked engines and search failures to safe errors", async () => {
    const partial = makeProvider((request) => {
      const body = JSON.parse(request.bodyText) as { id: string }
      return toolResultResponse(
        body.id,
        houndSearchPayload({ engine_blocked: ["qwant: rate limited"] }),
      )
    })
    const partialResult = await partial.provider.search(
      { query: "test", limit: 2, page: 0 },
      makeContext("call_partial"),
    )
    expect(partialResult.partial).toBe(true)

    const rateLimited = makeProvider((request) => {
      const body = JSON.parse(request.bodyText) as { id: string }
      return toolResultResponse(
        body.id,
        houndSearchPayload({ results: [], error: "HTTP 429 too many requests" }),
      )
    })
    await expect(
      rateLimited.provider.search(
        { query: "test", limit: 2, page: 0 },
        makeContext("call_rate"),
      ),
    ).rejects.toMatchObject({ code: "rate_limited" })

    const malformed = makeProvider(
      () =>
        new Response(
          JSON.stringify({ role: "tool", tool_call_id: "call_bad", content: "not-json" }),
          { status: 200, headers: { "content-type": "application/json" } },
        ),
    )
    await expect(
      malformed.provider.search(
        { query: "test", limit: 2, page: 0 },
        makeContext("call_bad"),
      ),
    ).rejects.toMatchObject({ code: "malformed_response" })
  })

  test("calls smart_fetch with the egress proxy and forces the HTTP fetcher", async () => {
    const { provider, requests } = makeProvider((request) => {
      const body = JSON.parse(request.bodyText) as { id: string }
      return toolResultResponse(body.id, houndFetchPayload())
    })
    const response = await provider.fetch(
      { url: "https://example.com/", maxCharacters: 30 },
      makeContext("call_fetch_1"),
    )
    expect(response).toEqual({
      url: "https://example.com/",
      title: "Example Domain",
      content: "Example Domain\n\nThis domain is",
      contentFormat: "markdown",
      truncated: true,
      returnedCharacters: 30,
      totalCharacters: 65,
      fetcher: "http",
    })
    expect(requests[0]?.headers.get("x-bf-vk")).toBe("sk-bf-web-tools")
    const parsed = parseArguments(requests[0]?.bodyText ?? "{}")
    expect(parsed).toEqual({
      id: "call_fetch_1",
      name: "hound-mcp_smart_fetch",
      arguments: {
        url: "https://example.com/",
        extraction_type: "markdown",
        max_content_chars: 30,
        timeout: 25_000,
        force_fetcher: "http",
        cache_ttl: 300,
        options: {
          proxy: "http://host.docker.internal:53535",
          respect_robots: false,
          main_content_only: true,
          use_trafilatura: true,
          include_media: false,
          include_links: false,
        },
      },
    })
  })

  test("maps fetch blocks, JS shells, empty content, and HTTP errors safely", async () => {
    const cases: Array<{
      readonly payload: Record<string, unknown>
      readonly code: string
    }> = [
      {
        payload: houndFetchPayload({
          status: 0,
          content: ["[Fetch error: proxy CONNECT failed: HTTP/1.1 403 Forbidden]"],
          content_ok: false,
          error: "error sending request for url (https://localtest.me/) > proxy CONNECT failed: HTTP/1.1 403 Forbidden",
        }),
        code: "blocked",
      },
      {
        payload: houndFetchPayload({
          status: 200,
          content_ok: false,
          error: "js_shell_detected: page requires javascript",
        }),
        code: "unsupported_content",
      },
      {
        payload: houndFetchPayload({ status: 200, content: ["   "], content_ok: true }),
        code: "unsupported_content",
      },
      {
        payload: houndFetchPayload({ status: 404, content: [], content_ok: false, error: "" }),
        code: "upstream_failure",
      },
    ]

    for (const testCase of cases) {
      const { provider } = makeProvider((request) => {
        const body = JSON.parse(request.bodyText) as { id: string }
        return toolResultResponse(body.id, testCase.payload)
      })
      await expect(
        provider.fetch(
          { url: "https://example.com/", maxCharacters: 1000 },
          makeContext(`call_${testCase.code}`),
        ),
      ).rejects.toMatchObject({ code: testCase.code })
    }
  })

  test("maps Bifrost errors, deadlines, and cancellation to bounded outcomes", async () => {
    const blocked = makeProvider(() => jsonResponse({ error: "mcp_tool_blocked" }, 403))
    await expect(
      blocked.provider.fetch(
        { url: "https://example.com/", maxCharacters: 1000 },
        makeContext("call_blocked"),
      ),
    ).rejects.toMatchObject({ code: "blocked" })

    const unavailable = makeProvider(() => {
      throw new TypeError("connection refused")
    })
    await expect(
      unavailable.provider.search(
        { query: "q", limit: 1, page: 0 },
        makeContext("call_unavailable"),
      ),
    ).rejects.toMatchObject({ code: "provider_unavailable" })

    const hanging = createFakeFetch(
      (request) =>
        new Promise<Response>((_resolve, reject) => {
          const onAbort = (): void => {
            reject(request.signal?.reason ?? new DOMException("aborted", "AbortError"))
          }
          if (request.signal?.aborted) {
            onAbort()
            return
          }
          request.signal?.addEventListener("abort", onAbort, { once: true })
        }),
    )
    const timeoutProvider = createHoundBifrostProvider({
      management: makeClient(hanging.fetchImpl),
      virtualKey: Secret.make("sk-bf-web-tools"),
      searchToolName: "hound-mcp_smart_search",
      fetchToolName: "hound-mcp_smart_fetch",
      crawlToolName: "hound-mcp_smart_crawl",
      egressProxyUrl: "http://host.docker.internal:53535",
      searchTimeoutMs: 20,
    })
    await expect(
      timeoutProvider.search({ query: "q", limit: 1, page: 0 }, makeContext("call_timeout")),
    ).rejects.toMatchObject({ code: "timeout" })

    const cancelFetch = createFakeFetch(
      (request) =>
        new Promise<Response>((_resolve, reject) => {
          const onAbort = (): void => {
            reject(request.signal?.reason ?? new DOMException("aborted", "AbortError"))
          }
          if (request.signal?.aborted) {
            onAbort()
            return
          }
          request.signal?.addEventListener("abort", onAbort, { once: true })
        }),
    )
    const controller = new AbortController()
    const cancelProvider = createHoundBifrostProvider({
      management: makeClient(cancelFetch.fetchImpl),
      virtualKey: Secret.make("sk-bf-web-tools"),
      searchToolName: "hound-mcp_smart_search",
      fetchToolName: "hound-mcp_smart_fetch",
      crawlToolName: "hound-mcp_smart_crawl",
      egressProxyUrl: "http://host.docker.internal:53535",
    })
    const pending = cancelProvider.search(
      { query: "q", limit: 1, page: 0 },
      makeContext("call_cancel", controller.signal),
    )
    setTimeout(() => controller.abort(), 20)
    await expect(pending).rejects.toMatchObject({ name: "AbortError" })
    expect(cancelFetch.requests).toHaveLength(1)
  })

  test("rejects mismatched tool call id from the gateway", async () => {
    const { provider } = makeProvider(() => toolResultResponse("different_id", houndFetchPayload()))
    await expect(
      provider.fetch(
        { url: "https://example.com/", maxCharacters: 1000 },
        makeContext("call_expected"),
      ),
    ).rejects.toMatchObject({ code: "malformed_response" })
  })

  test("rejects missing egress proxy configuration for fetch provider", () => {
    const fake = createFakeFetch(() => jsonResponse({}))
    expect(() =>
      createHoundBifrostProvider({
        management: makeClient(fake.fetchImpl),
        virtualKey: Secret.make("sk-bf-web-tools"),
        searchToolName: "hound-mcp_smart_search",
        fetchToolName: "hound-mcp_smart_fetch",
        egressProxyUrl: "   ",
      }),
    ).toThrow("egress guard")
  })
})

describe("web errors remain typed", () => {
  test("safe capability errors expose stable codes", () => {
    const error = new WebCapabilityError("blocked", "blocked")
    expect(error.code).toBe("blocked")
    const bifrost = new BifrostMcpError("timeout", "timeout")
    expect(bifrost.code).toBe("timeout")
  })
})
