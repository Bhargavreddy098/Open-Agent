import { timingSafeEqual } from "node:crypto"

const portFile = Bun.env.MOCK_BIFROST_PORT_FILE
const logFile = Bun.env.MOCK_BIFROST_LOG_FILE
const adminUser = "phase0-admin"
const adminPass = "phase0-pass"
const expectedBasic = `Basic ${Buffer.from(`${adminUser}:${adminPass}`).toString("base64")}`

interface StoredProvider {
  name: string
  status: string
  provider_status: string
  network_config: { base_url?: string }
  custom_provider_config?: { base_provider_type: "openai" | "anthropic" }
}

interface StoredKey {
  id: string
  provider: string
  name: string
  enabled: boolean
}

interface StoredVirtualKey {
  id: string
  name: string
  value: string
  providerConfigId: number
  provider: string
  keyId: string
  modelIds: string[]
}

const providers = new Map<string, StoredProvider>([
  [
    "openai",
    {
      name: "openai",
      status: "active",
      provider_status: "active",
      network_config: {},
    },
  ],
])
const keys = new Map<string, StoredKey>()
const virtualKeys = new Map<string, StoredVirtualKey>()
let seq = 0

const modelsForProvider = (provider: string): string[] => {
  if (provider === "openai") return ["gpt-4o-mini", "gpt-4.1-mini"]
  return [`${provider}-chat-model`]
}

const logEvent = async (event: Record<string, unknown>) => {
  if (!logFile) return
  const existing = (await Bun.file(logFile).exists()) ? await Bun.file(logFile).text() : ""
  await Bun.write(logFile, `${existing}${JSON.stringify({ ts: Date.now(), ...event })}\n`)
}

const isAuthorizedManagement = (req: Request): boolean => {
  const auth = req.headers.get("authorization") ?? ""
  const a = Buffer.from(auth)
  const b = Buffer.from(expectedBasic)
  return a.length === b.length && timingSafeEqual(a, b)
}

const sseFrame = (payload: unknown): Uint8Array =>
  new TextEncoder().encode(`data: ${JSON.stringify(payload)}\n\n`)

const handleChatCompletions = async (req: Request): Promise<Response> => {
  const vk = req.headers.get("x-bf-vk") ?? ""
  const matchedVk = [...virtualKeys.values()].find((item) => item.value === vk)
  if (!matchedVk) {
    return Response.json({ error: { message: "Invalid virtual key" } }, { status: 401 })
  }

  const body = (await req.json()) as {
    model?: string
    messages?: Array<{ role?: string; content?: unknown }>
    tools?: Array<{ function?: { name?: string } }>
  }
  const model = body.model ?? ""
  const bareModel = model.includes("/") ? model.split("/").slice(1).join("/") : model
  if (!matchedVk.modelIds.includes(bareModel)) {
    return Response.json({ error: { message: "Model not permitted for virtual key" } }, { status: 403 })
  }

  const lastMessage = body.messages?.at(-1)
  const lastText =
    typeof lastMessage?.content === "string"
      ? lastMessage.content
      : JSON.stringify(lastMessage?.content ?? "")
  const hasToolResult = body.messages?.some((msg) => msg.role === "tool") ?? false
  const hasTools = Array.isArray(body.tools) && body.tools.length > 0

  await logEvent({
    route: "/v1/chat/completions",
    model,
    hasTools,
    hasToolResult,
    promptPreviewLen: lastText.length,
  })

  const stream = new ReadableStream<Uint8Array>({
    async start(controller) {
      const id = `chatcmpl-${++seq}`
      if (hasTools && !hasToolResult && lastText.includes("TOOL_ECHO")) {
        controller.enqueue(
          sseFrame({
            id,
            object: "chat.completion.chunk",
            choices: [
              {
                index: 0,
                delta: {
                  role: "assistant",
                  tool_calls: [
                    {
                      index: 0,
                      id: "call_phase0_1",
                      type: "function",
                      function: {
                        name: "fixture_echo",
                        arguments: JSON.stringify({ message: "phase0-echo" }),
                      },
                    },
                  ],
                },
                finish_reason: null,
              },
            ],
          }),
        )
        controller.enqueue(
          sseFrame({
            id,
            object: "chat.completion.chunk",
            choices: [{ index: 0, delta: {}, finish_reason: "tool_calls" }],
            usage: { prompt_tokens: 10, completion_tokens: 6, total_tokens: 16 },
          }),
        )
        controller.enqueue(new TextEncoder().encode("data: [DONE]\n\n"))
        controller.close()
        return
      }

      if (lastText.includes("LONG_TRANSCRIPT")) {
        const count = 120
        for (let i = 1; i <= count; i += 1) {
          controller.enqueue(
            sseFrame({
              id,
              object: "chat.completion.chunk",
              choices: [
                {
                  index: 0,
                  delta: { content: `Line ${i}: Phase 0 long transcript verification segment.\n` },
                  finish_reason: null,
                },
              ],
            }),
          )
          await Bun.sleep(4)
        }
        controller.enqueue(
          sseFrame({
            id,
            object: "chat.completion.chunk",
            choices: [{ index: 0, delta: {}, finish_reason: "stop" }],
            usage: { prompt_tokens: 12, completion_tokens: count * 6, total_tokens: 12 + count * 6 },
          }),
        )
        controller.enqueue(new TextEncoder().encode("data: [DONE]\n\n"))
        controller.close()
        return
      }

      const chunks = hasToolResult
        ? ["Agent verified tool output: ", "phase0-echo complete."]
        : ["Phase 0 ", "baseline reply ", "ok."]
      for (const chunk of chunks) {
        controller.enqueue(
          sseFrame({
            id,
            object: "chat.completion.chunk",
            choices: [{ index: 0, delta: { content: chunk }, finish_reason: null }],
          }),
        )
        await Bun.sleep(10)
      }
      controller.enqueue(
        sseFrame({
          id,
          object: "chat.completion.chunk",
          choices: [{ index: 0, delta: {}, finish_reason: "stop" }],
          usage: { prompt_tokens: 8, completion_tokens: 10, total_tokens: 18 },
        }),
      )
      controller.enqueue(new TextEncoder().encode("data: [DONE]\n\n"))
      controller.close()
    },
  })

  return new Response(stream, {
    status: 200,
    headers: {
      "Content-Type": "text/event-stream; charset=utf-8",
      "Cache-Control": "no-cache",
    },
  })
}

const server = Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  async fetch(req) {
    const url = new URL(req.url)
    const path = url.pathname

    if (path === "/v1/chat/completions" && req.method === "POST") {
      return handleChatCompletions(req)
    }

    if (!path.startsWith("/api/")) {
      return Response.json({ error: "Not found" }, { status: 404 })
    }

    if (!isAuthorizedManagement(req)) {
      return Response.json({ error: "Unauthorized" }, { status: 401 })
    }

    if (path === "/api/providers" && req.method === "GET") {
      return Response.json({ providers: [...providers.values()] })
    }

    if (path === "/api/providers" && req.method === "POST") {
      const body = (await req.json()) as {
        provider: string
        network_config?: { base_url?: string }
        custom_provider_config?: { base_provider_type: "openai" | "anthropic" }
      }
      const created: StoredProvider = {
        name: body.provider,
        status: "active",
        provider_status: "active",
        network_config: body.network_config ?? {},
        ...(body.custom_provider_config ? { custom_provider_config: body.custom_provider_config } : {}),
      }
      providers.set(body.provider, created)
      return Response.json(created)
    }

    const singleProviderMatch = /^\/api\/providers\/([^/]+)$/.exec(path)
    if (singleProviderMatch && req.method === "GET") {
      const providerName = decodeURIComponent(singleProviderMatch[1]!)
      const found = providers.get(providerName)
      if (!found) return Response.json({ error: "Not found" }, { status: 404 })
      return Response.json(found)
    }

    const keysListMatch = /^\/api\/providers\/([^/]+)\/keys$/.exec(path)
    if (keysListMatch) {
      const providerName = decodeURIComponent(keysListMatch[1]!)
      if (req.method === "GET") {
        const list = [...keys.values()].filter((k) => k.provider === providerName)
        return Response.json({ keys: list, total: list.length })
      }
      if (req.method === "POST") {
        const body = (await req.json()) as { name: string }
        const id = `key_${++seq}`
        const created: StoredKey = {
          id,
          provider: providerName,
          name: body.name,
          enabled: true,
        }
        keys.set(id, created)
        return Response.json(created)
      }
    }

    const keyDeleteMatch = /^\/api\/providers\/([^/]+)\/keys\/([^/]+)$/.exec(path)
    if (keyDeleteMatch && req.method === "DELETE") {
      const keyId = decodeURIComponent(keyDeleteMatch[2]!)
      keys.delete(keyId)
      return new Response(null, { status: 200 })
    }

    const refreshMatch = /^\/api\/providers\/([^/]+)\/keys\/([^/]+)\/refresh-models$/.exec(path)
    if (refreshMatch && req.method === "POST") {
      const keyId = decodeURIComponent(refreshMatch[2]!)
      const key = keys.get(keyId)
      if (!key) return Response.json({ error: "Not found" }, { status: 404 })
      return Response.json({ ...key, status: "success" })
    }

    if (path === "/api/models" && req.method === "GET") {
      const providerName = url.searchParams.get("provider") ?? ""
      const keyId = url.searchParams.get("keys") ?? ""
      const list = modelsForProvider(providerName).map((name) => ({
        name,
        provider: providerName,
        accessible_by_keys: keyId ? [keyId] : [],
      }))
      return Response.json({ models: list, total: list.length })
    }

    if (path === "/api/governance/virtual-keys" && req.method === "GET") {
      const search = url.searchParams.get("search") ?? ""
      const list = [...virtualKeys.values()]
        .filter((vk) => !search || vk.name.includes(search))
        .map((vk) => ({ id: vk.id, name: vk.name }))
      return Response.json({ virtual_keys: list })
    }

    if (path === "/api/governance/virtual-keys" && req.method === "POST") {
      const body = (await req.json()) as {
        name: string
        provider_configs: Array<{ provider: string; allowed_models: string[]; key_ids: string[] }>
      }
      const cfg = body.provider_configs[0]!
      const id = `vk_${++seq}`
      const created: StoredVirtualKey = {
        id,
        name: body.name,
        value: `sk-bf-phase0-${id}`,
        providerConfigId: seq,
        provider: cfg.provider,
        keyId: cfg.key_ids[0]!,
        modelIds: cfg.allowed_models,
      }
      virtualKeys.set(id, created)
      return Response.json({
        virtual_key: {
          id: created.id,
          name: created.name,
          value: created.value,
          is_active: true,
          allow_all_providers: false,
          provider_configs: [
            {
              id: created.providerConfigId,
              provider: created.provider,
              allow_all_keys: false,
              allowed_models: created.modelIds,
              blacklisted_models: [],
              keys: [{ key_id: created.keyId, provider: created.provider }],
            },
          ],
        },
      })
    }

    const vkDetailMatch = /^\/api\/governance\/virtual-keys\/([^/]+)$/.exec(path)
    if (vkDetailMatch) {
      const vkId = decodeURIComponent(vkDetailMatch[1]!)
      const existing = virtualKeys.get(vkId)
      if (!existing) return Response.json({ error: "Not found" }, { status: 404 })
      if (req.method === "GET") {
        return Response.json({
          virtual_key: {
            id: existing.id,
            name: existing.name,
            value: existing.value,
            is_active: true,
            allow_all_providers: false,
            provider_configs: [
              {
                id: existing.providerConfigId,
                provider: existing.provider,
                allow_all_keys: false,
                allowed_models: existing.modelIds,
                blacklisted_models: [],
                keys: [{ key_id: existing.keyId, provider: existing.provider }],
              },
            ],
          },
        })
      }
      if (req.method === "PUT") {
        const body = (await req.json()) as {
          provider_configs: Array<{ allowed_models: string[] }>
        }
        existing.modelIds = body.provider_configs[0]!.allowed_models
        return Response.json({
          virtual_key: {
            id: existing.id,
            name: existing.name,
            value: existing.value,
            is_active: true,
            allow_all_providers: false,
            provider_configs: [
              {
                id: existing.providerConfigId,
                provider: existing.provider,
                allow_all_keys: false,
                allowed_models: existing.modelIds,
                blacklisted_models: [],
                keys: [{ key_id: existing.keyId, provider: existing.provider }],
              },
            ],
          },
        })
      }
      if (req.method === "DELETE") {
        virtualKeys.delete(vkId)
        return new Response(null, { status: 200 })
      }
    }

    return Response.json({ error: "Not found" }, { status: 404 })
  },
})

if (portFile) {
  await Bun.write(portFile, String(server.port))
}
console.log(JSON.stringify({ mockBifrostPort: server.port }))
