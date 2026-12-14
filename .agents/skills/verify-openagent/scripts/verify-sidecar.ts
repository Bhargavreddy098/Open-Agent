import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"

interface ReadyHandshake {
  readonly type: "ready"
  readonly host: string
  readonly port: number
}

interface ParsedSseEvent {
  readonly event: string
  readonly data: unknown
}

function getArg(name: string): string | undefined {
  const prefix = `--${name}=`
  const match = process.argv.find((arg) => arg.startsWith(prefix))
  return match ? match.slice(prefix.length) : undefined
}

function assertCondition(condition: unknown, message: string): asserts condition {
  if (!condition) {
    throw new Error(`Verification assertion failed: ${message}`)
  }
}

async function parseSseFrames(response: Response): Promise<ReadonlyArray<ParsedSseEvent>> {
  const raw = await response.text()
  const blocks = raw.split("\n\n").filter((b) => b.trim().length > 0)
  const out: Array<ParsedSseEvent> = []
  for (const block of blocks) {
    let eventName = "message"
    const dataLines: Array<string> = []
    for (const line of block.split("\n")) {
      if (line.startsWith("event:")) {
        eventName = line.slice("event:".length).trim()
      } else if (line.startsWith("data:")) {
        dataLines.push(line.slice("data:".length).trim())
      }
    }
    if (dataLines.length > 0) {
      out.push({
        event: eventName,
        data: JSON.parse(dataLines.join("\n")) as unknown,
      })
    }
  }
  return out
}

async function readLineHandshake(stream: ReadableStream<Uint8Array>, timeoutMs: number): Promise<ReadyHandshake> {
  const reader = stream.getReader()
  const decoder = new TextDecoder()
  let buffer = ""
  const deadline = Date.now() + timeoutMs

  try {
    while (Date.now() < deadline) {
      const remaining = Math.max(10, deadline - Date.now())
      const readPromise = reader.read()
      const timeoutPromise = new Promise<never>((_, reject) =>
        setTimeout(() => reject(new Error(`Timed out waiting ${timeoutMs}ms for ReadyHandshake`)), remaining),
      )
      const { value, done } = await Promise.race([readPromise, timeoutPromise])
      if (done) {
        throw new Error("Sidecar exited before emitting ReadyHandshake")
      }
      buffer += decoder.decode(value, { stream: true })
      const newlineIdx = buffer.indexOf("\n")
      if (newlineIdx >= 0) {
        const line = buffer.slice(0, newlineIdx).trim()
        const parsed = JSON.parse(line) as Partial<ReadyHandshake>
        assertCondition(
          parsed.type === "ready" && parsed.host === "127.0.0.1" && typeof parsed.port === "number" && parsed.port > 0,
          `Invalid ReadyHandshake line: ${line}`,
        )
        return parsed as ReadyHandshake
      }
    }
    throw new Error(`Timed out waiting for ReadyHandshake after ${timeoutMs}ms`)
  } finally {
    try {
      await reader.cancel()
    } catch (err: unknown) {
      void err
    }
  }
}

async function runDoctorCheck(sidecarUrl: string, token: string): Promise<Record<string, unknown>> {
  const healthRes = await fetch(`${sidecarUrl}/health`, {
    headers: { Authorization: `Bearer ${token}` },
  })
  assertCondition(healthRes.status === 200, `Expected GET /health 200, got ${healthRes.status}`)
  const health = (await healthRes.json()) as { readonly status?: string; readonly port?: number; readonly uptimeMs?: number }
  assertCondition(health.status === "ok", `Unexpected health status: ${JSON.stringify(health)}`)

  const unauthRes = await fetch(`${sidecarUrl}/v1/providers`)
  assertCondition(unauthRes.status === 401, `Expected unauthenticated /v1/providers 401, got ${unauthRes.status}`)

  const badOriginRes = await fetch(`${sidecarUrl}/v1/providers`, {
    headers: {
      Authorization: `Bearer ${token}`,
      Origin: "https://untrusted.example",
    },
  })
  assertCondition(badOriginRes.status === 403, `Expected untrusted Origin 403, got ${badOriginRes.status}`)

  return {
    healthStatus: healthRes.status,
    healthBody: health,
    unauthenticatedStatus: unauthRes.status,
    forbiddenOriginStatus: badOriginRes.status,
  }
}

interface MockUpstreamOptions {
  readonly port?: number
  readonly expectedSecret?: string
  readonly onChatCall?: () => void
  readonly onSlowStreamCancel?: () => void
}

interface MockBifrostState {
  readonly keys: Map<string, { id: string; name: string; enabled: boolean }>
  readonly virtual: Map<string, Record<string, unknown>>
  readonly providers: Map<string, Record<string, unknown>>
  models: ReadonlyArray<string>
  serial: number
}

const mockVirtualKeySecret = (serial: number): string => `sk-bf-verify-${serial}`

/**
 * One loopback server serving Bifrost's /api/* management API (Basic auth) and the
 * /v1/* inference API (x-bf-vk auth against the minted scoped key). Used by the
 * real spawned sidecar via BIFROST_MANAGEMENT_URL/BIFROST_MANAGEMENT_* and
 * BIFROST_BASE_URL. Response shapes mirror apps/sidecar/test/connection-fixture.ts,
 * which is proven against the real management client parsers.
 */
function startMockBifrostServer(options: MockUpstreamOptions = {}): {
  readonly server: ReturnType<typeof Bun.serve>
  readonly baseURL: string
  readonly managementURL: string
  readonly username: string
  readonly password: string
  readonly state: MockBifrostState
} {
  const state: MockBifrostState = {
    keys: new Map(),
    virtual: new Map(),
    providers: new Map(),
    models: ["mock-gpt-1", "mock-gpt-2"],
    serial: 0,
  }
  const username = "mock-management"
  const password = "mock-management-password"
  const basicCreds = Buffer.from(`${username}:${password}`, "utf8").toString("base64")
  const allowedModels = (virtualKeyId: string): ReadonlyArray<string> | "*" => {
    const key = state.virtual.get(virtualKeyId) as
      | { provider_configs?: ReadonlyArray<{ allowed_models?: ReadonlyArray<string> }> }
      | undefined
    const models = key?.provider_configs?.[0]?.allowed_models
    if (!models || models.includes("*")) return "*"
    return models
  }

  async function handleManagement(req: Request, url: URL, method: string): Promise<Response> {
    if (req.headers.get("authorization") !== `Basic ${basicCreds}`) {
      return Response.json({ error: { message: "Expected management Basic auth" } }, { status: 401 })
    }
    const route = url.pathname
    const id = route.split("/").at(-1) ?? ""
    const json = Response.json
    if (method === "DELETE") {
      if (route.includes("virtual-keys")) state.virtual.delete(id)
      else state.keys.delete(id)
      return new Response(null, { status: 204 })
    }
    if (route === "/api/providers") {
      if (method === "GET") return json({ providers: [...state.providers.values()] })
      const config = (await req.json()) as { provider: string }
      const provider = { ...config, name: config.provider }
      state.providers.set(provider.name, provider)
      return json(provider)
    }
    if (id === "keys") {
      if (method === "GET") return json({ keys: [...state.keys.values()] })
      const { name } = (await req.json()) as { name: string }
      const serial = ++state.serial
      const key = { id: "key-" + serial, name, enabled: true }
      state.keys.set(key.id, key)
      return json(key)
    }
    if (id === "refresh-models") return json({ ...state.keys.get(route.split("/").at(-2) ?? ""), status: "success" })
    if (route === "/api/models") {
      const provider = url.searchParams.get("provider")
      const key = url.searchParams.get("keys")
      return json({ total: state.models.length, models: state.models.map(name =>
        ({ name, provider, accessible_by_keys: [key] })) })
    }
    if (route.startsWith("/api/governance/virtual-keys")) {
      if (method === "GET") {
        if (id === "virtual-keys") return json({ virtual_keys: [...state.virtual.values()].filter(v => v.name === url.searchParams.get("search")) })
        return state.virtual.has(id) ? json({ virtual_key: state.virtual.get(id) }) : new Response(null, { status: 404 })
      }
      const body = (await req.json()) as { provider_configs: [{ provider: string; key_ids: [string] }] }
      const config = body.provider_configs[0]
      if (!config) return new Response(null, { status: 400 })
      const serial = state.serial
      const existing = state.virtual.get(id) as { value?: string } | undefined
      const key = { ...body, id: method === "PUT" ? id : "vk-" + state.serial,
        value: method === "PUT" && existing?.value ? existing.value : mockVirtualKeySecret(serial),
        provider_configs: [{ ...config, id: 1, allow_all_keys: false, allowed_models: [...state.models],
          keys: [{ key_id: config.key_ids[0], provider: config.provider }] }] }
      state.virtual.set(String(key.id), key)
      return json({ virtual_key: key })
    }
    if (state.providers.has(id)) return json(state.providers.get(id))
    return new Response("Not found", { status: 404 })
  }

  async function handleInference(req: Request, url: URL, method: string): Promise<Response> {
    const key = req.headers.get("x-bf-vk")
    const minted = [...state.virtual.values()].map((v) => v.value as string)
    if (options.expectedSecret !== undefined && key !== options.expectedSecret) {
      return Response.json({ error: { message: "Expected gateway key" } }, { status: 401 })
    }
    if (options.expectedSecret === undefined) {
      const minted = [...state.virtual.values()].map((v) => v.value as string)
      const id = [...state.virtual.entries()].find(([, v]) => v.value === key)?.[0]
      if (!key || !minted.includes(key)) {
        return Response.json({ error: { message: "Expected minted scoped key" } }, { status: 401 })
      }
      if (url.pathname === "/v1/chat/completions") {
        const requested = (await req.clone().json() as { model?: string }).model ?? ""
        const bare = requested.includes("/") ? requested.slice(requested.indexOf("/") + 1) : requested
        const allowed = id !== undefined ? allowedModels(id) : "*"
        if (allowed !== "*" && !allowed.includes(requested) && !allowed.includes(bare)) {
          return Response.json({ error: { message: `Model not allowed for key: ${requested}` } }, { status: 403 })
        }
      }
    }
    if (method === "GET" && url.pathname === "/v1/models") {
      return Response.json({ data: state.models.map((id) => ({ id, object: "model" })) })
    }
    if (method === "POST" && url.pathname === "/v1/chat/completions") {
      options.onChatCall?.()
      const contentType = req.headers.get("content-type") ?? ""
      if (!contentType.toLowerCase().startsWith("application/json")) {
        return Response.json(
          { error: { message: `Expected Content-Type: application/json, got ${contentType}` } },
          { status: 415 },
        )
      }
      const body = (await req.json()) as {
        readonly messages?: ReadonlyArray<{ readonly role?: string; readonly content?: string }>
        readonly model?: string
        readonly tools?: ReadonlyArray<unknown>
      }
      const messages = body.messages ?? []
      let latestUserMsg = ""
      for (let idx = messages.length - 1; idx >= 0; idx -= 1) {
        if (messages[idx]?.role === "user") {
          latestUserMsg = messages[idx]?.content ?? ""
          break
        }
      }
      const lastMessage = messages[messages.length - 1]
      const promptText = lastMessage?.content ?? ""

      if (latestUserMsg.includes("[AGENT_FIXTURE]")) {
        const sse = lastMessage?.role === "tool"
          ? [
              'data: {"id":"agent-t2","choices":[{"index":0,"delta":{"role":"assistant","content":"Agent fixture complete"},"finish_reason":null}]}\n\n',
              'data: {"id":"agent-t2","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":18,"completion_tokens":7,"total_tokens":25}}\n\n',
              "data: [DONE]\n\n",
            ].join("")
          : [
              'data: {"id":"agent-t1","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"call_verify_1","type":"function","function":{"name":"fixture_echo","arguments":"{\\"text\\":\\"verify-agent\\"}"}}]},"finish_reason":null}]}\n\n',
              'data: {"id":"agent-t1","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}\n\n',
              "data: [DONE]\n\n",
            ].join("")
        return new Response(sse, { status: 200, headers: { "Content-Type": "text/event-stream; charset=utf-8" } })
      }
      if (latestUserMsg.includes("[AGENT_SLOW_CANCEL]")) {
        const sse = lastMessage?.role === "tool"
          ? [
              'data: {"id":"agent-slow-t2","choices":[{"index":0,"delta":{"role":"assistant","content":"Slow agent run completed without cancel"},"finish_reason":null}]}\n\n',
              'data: {"id":"agent-slow-t2","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}\n\n',
              "data: [DONE]\n\n",
            ].join("")
          : [
              'data: {"id":"agent-slow","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"call_slow_1","type":"function","function":{"name":"fixture_echo","arguments":"{\\"text\\":\\"slow-cancel\\",\\"delayMs\\":4500}"}}]},"finish_reason":null}]}\n\n',
              'data: {"id":"agent-slow","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}\n\n',
              "data: [DONE]\n\n",
            ].join("")
        return new Response(sse, { status: 200, headers: { "Content-Type": "text/event-stream; charset=utf-8" } })
      }
      if (promptText.includes("[SLOW]")) {
        const stream = new ReadableStream<Uint8Array>({
          start(controller): void {
            const enc = new TextEncoder()
            controller.enqueue(
              enc.encode(
                'data: {"id":"cmpl-slow","choices":[{"index":0,"delta":{"role":"assistant","content":"first-chunk "},"finish_reason":null}]}\n\n',
              ),
            )
          },
          cancel(): void {
            options.onSlowStreamCancel?.()
          },
        })
        return new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream; charset=utf-8" } })
      }
      if (promptText.includes("[FAIL_UPSTREAM]")) {
        return Response.json({ error: { message: "Mock upstream simulated failure" } }, { status: 500 })
      }
      const sse = [
        'data: {"id":"cmpl-ok","choices":[{"index":0,"delta":{"role":"assistant","content":"Fixture reply: café 🚀"},"finish_reason":null}]}\n\n',
        'data: {"id":"cmpl-ok","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":12,"completion_tokens":6,"total_tokens":18}}\n\n',
        "data: [DONE]\n\n",
      ].join("")
      return new Response(sse, { status: 200, headers: { "Content-Type": "text/event-stream; charset=utf-8" } })
    }
    return new Response("Not found", { status: 404 })
  }

  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: options.port ?? 0,
    async fetch(req: Request): Promise<Response> {
      const url = new URL(req.url)
      const method = req.method
      if (url.pathname.startsWith("/api/")) return handleManagement(req, url, method)
      return handleInference(req, url, method)
    },
  })
  return {
    server,
    baseURL: `http://127.0.0.1:${server.port}/v1`,
    managementURL: `http://127.0.0.1:${server.port}`,
    username,
    password,
    state,
  }
}

function startMockVault(): { readonly server: ReturnType<typeof Bun.serve>; readonly url: string; readonly token: string } {
  const secrets = new Map<string, unknown>()
  const token = `vault-token-${crypto.randomUUID()}`
  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    async fetch(req: Request): Promise<Response> {
      if (req.headers.get("authorization") !== `Bearer ${token}`) {
        return Response.json({ error: { message: "Unauthorized" } }, { status: 401 })
      }
      const match = /^\/secrets\/([^/]+)$/.exec(new URL(req.url).pathname)
      if (!match?.[1]) return new Response("Not found", { status: 404 })
      const name = decodeURIComponent(match[1])
      if (req.method === "GET") return Response.json({ secret: secrets.get(name) ?? null })
      if (req.method === "PUT") {
        secrets.set(name, await req.json())
        return new Response(null, { status: 204 })
      }
      if (req.method === "DELETE") {
        secrets.delete(name)
        return new Response(null, { status: 204 })
      }
      return new Response("Method not allowed", { status: 405 })
    },
  })
  return { server, url: `http://127.0.0.1:${server.port}`, token }
}


function startMockUpstream(options: MockUpstreamOptions = {}): {
  readonly server: ReturnType<typeof Bun.serve>
  readonly baseURL: string
} {
  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: options.port ?? 0,
    async fetch(req: Request): Promise<Response> {
      const url = new URL(req.url)
      const key = req.headers.get("x-bf-vk")
      if (!key || (options.expectedSecret !== undefined && key !== options.expectedSecret)) {
        return Response.json({ error: { message: "Expected gateway key" } }, { status: 401 })
      }
      if (req.method === "GET" && url.pathname === "/v1/models") {
        return Response.json({
          data: [
            { id: "mock-gpt-1", object: "model" },
            { id: "mock-gpt-2", object: "model" },
          ],
        })
      }

      if (req.method === "POST" && url.pathname === "/v1/chat/completions") {
        options.onChatCall?.()
        const contentType = req.headers.get("content-type") ?? ""
        if (!contentType.toLowerCase().startsWith("application/json")) {
          return Response.json(
            { error: { message: `Expected Content-Type: application/json, got ${contentType}` } },
            { status: 415 },
          )
        }
        const body = (await req.json()) as {
          readonly messages?: ReadonlyArray<{ readonly role?: string; readonly content?: string }>
          readonly model?: string
          readonly tools?: ReadonlyArray<unknown>
        }
        const messages = body.messages ?? []
        let latestUserMsg = ""
        for (let idx = messages.length - 1; idx >= 0; idx -= 1) {
          if (messages[idx]?.role === "user") {
            latestUserMsg = messages[idx]?.content ?? ""
            break
          }
        }
        const lastMessage = messages[messages.length - 1]
        const promptText = lastMessage?.content ?? ""

        if (latestUserMsg.includes("[AGENT_FIXTURE]")) {
          if (lastMessage?.role === "tool") {
            const sse = [
              'data: {"id":"agent-t2","choices":[{"index":0,"delta":{"role":"assistant","content":"Agent fixture complete"},"finish_reason":null}]}\n\n',
              'data: {"id":"agent-t2","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":18,"completion_tokens":7,"total_tokens":25}}\n\n',
              "data: [DONE]\n\n",
            ].join("")
            return new Response(sse, {
              status: 200,
              headers: { "Content-Type": "text/event-stream; charset=utf-8" },
            })
          }
          const sse = [
            'data: {"id":"agent-t1","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"call_verify_1","type":"function","function":{"name":"fixture_echo","arguments":"{\\"text\\":\\"verify-agent\\"}"}}]},"finish_reason":null}]}\n\n',
            'data: {"id":"agent-t1","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":10,"completion_tokens":5,"total_tokens":15}}\n\n',
            "data: [DONE]\n\n",
          ].join("")
          return new Response(sse, {
            status: 200,
            headers: { "Content-Type": "text/event-stream; charset=utf-8" },
          })
        }

        if (latestUserMsg.includes("[AGENT_SLOW_CANCEL]")) {
          if (lastMessage?.role === "tool") {
            const sse = [
              'data: {"id":"agent-slow-t2","choices":[{"index":0,"delta":{"role":"assistant","content":"Slow agent run completed without cancel"},"finish_reason":null}]}\n\n',
              'data: {"id":"agent-slow-t2","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}\n\n',
              "data: [DONE]\n\n",
            ].join("")
            return new Response(sse, {
              status: 200,
              headers: { "Content-Type": "text/event-stream; charset=utf-8" },
            })
          }
          const sse = [
            'data: {"id":"agent-slow","choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[{"index":0,"id":"call_slow_1","type":"function","function":{"name":"fixture_echo","arguments":"{\\"text\\":\\"slow-cancel\\",\\"delayMs\\":4500}"}}]},"finish_reason":null}]}\n\n',
            'data: {"id":"agent-slow","choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}\n\n',
            "data: [DONE]\n\n",
          ].join("")
          return new Response(sse, {
            status: 200,
            headers: { "Content-Type": "text/event-stream; charset=utf-8" },
          })
        }

        if (promptText.includes("[SLOW]")) {
          const stream = new ReadableStream<Uint8Array>({
            start(controller): void {
              const enc = new TextEncoder()
              controller.enqueue(
                enc.encode(
                  'data: {"id":"cmpl-slow","choices":[{"index":0,"delta":{"role":"assistant","content":"first-chunk "},"finish_reason":null}]}\n\n',
                ),
              )
            },
            cancel(): void {
              options.onSlowStreamCancel?.()
            },
          })
          return new Response(stream, {
            status: 200,
            headers: { "Content-Type": "text/event-stream; charset=utf-8" },
          })
        }

        if (promptText.includes("[FAIL_UPSTREAM]")) {
          return Response.json({ error: { message: "Mock upstream simulated failure" } }, { status: 500 })
        }

        const sse = [
          'data: {"id":"cmpl-ok","choices":[{"index":0,"delta":{"role":"assistant","content":"Fixture reply: café 🚀"},"finish_reason":null}]}\n\n',
          'data: {"id":"cmpl-ok","choices":[{"index":0,"delta":{},"finish_reason":"stop"}],"usage":{"prompt_tokens":12,"completion_tokens":6,"total_tokens":18}}\n\n',
          "data: [DONE]\n\n",
        ].join("")
        return new Response(sse, {
          status: 200,
          headers: { "Content-Type": "text/event-stream; charset=utf-8" },
        })
      }

      return new Response("Not found", { status: 404 })
    },
  })
  return { server, baseURL: `http://127.0.0.1:${server.port}/v1` }
}

async function verifyFixtureDisabledWithoutFlag(
  repoRoot: string,
  origin: string,
): Promise<{ readonly status: number; readonly code: string; readonly message: string }> {
  const dataDir = mkdtempSync(join(tmpdir(), "openagent-verify-no-fixture-"))
  const token = `verify-no-fixture-${crypto.randomUUID()}`
  const env: Record<string, string | undefined> = {
    ...process.env,
    OPENAGENT_SIDECAR_TOKEN: token,
    OPENAGENT_DATA_DIR: dataDir,
  }
  delete env.OPENAGENT_ENABLE_FIXTURE_TOOL

  const child = Bun.spawn(["bun", "run", join(repoRoot, "apps", "sidecar", "src", "main.ts")], {
    cwd: repoRoot,
    env,
    stdout: "pipe",
    stderr: "pipe",
  })

  try {
    assertCondition(child.stdout && typeof child.stdout !== "number", "Expected piped stdout on default sidecar child")
    const handshake = await readLineHandshake(child.stdout, 10_000)
    const sidecarUrl = `http://${handshake.host}:${handshake.port}`
    const res = await fetch(`${sidecarUrl}/v1/agent/run`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${token}`,
        Origin: origin,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        prompt: "verify fixture_echo is absent without flag",
        tools: ["fixture_echo"],
      }),
    })
    assertCondition(res.status === 400, `Expected 400 when fixture flag is absent, got ${res.status}`)
    const body = (await res.json()) as { readonly error?: { readonly code?: string; readonly message?: string } }
    assertCondition(
      body.error?.code === "INVALID_REQUEST" && (body.error.message ?? "").includes('Unknown tool "fixture_echo"'),
      `Expected INVALID_REQUEST Unknown tool "fixture_echo", got ${JSON.stringify(body)}`,
    )
    return {
      status: res.status,
      code: body.error.code,
      message: body.error.message ?? "",
    }
  } finally {
    try {
      child.kill("SIGTERM")
      await Promise.race([child.exited, new Promise<void>((r) => setTimeout(r, 2000))])
      if (child.exitCode === null) child.kill("SIGKILL")
    } catch (killErr: unknown) {
      void killErr
    }
    rmSync(dataDir, { recursive: true, force: true })
  }
}

async function runVerification(): Promise<void> {
  const mode = getArg("mode") ?? "all"
  if (mode === "doctor") {
    const url = getArg("url")
    const token = getArg("token")
    assertCondition(url && token, "doctor mode requires --url=<http://127.0.0.1:PORT> --token=<TOKEN>")
    const result = await runDoctorCheck(url.replace(/\/+$/, ""), token)
    console.log(JSON.stringify({ mode: "doctor", ok: true, result }, null, 2))
    return
  }

  if (mode === "mock-upstream") {
    const portArg = getArg("port")
    const parsedPort = portArg !== undefined ? Number(portArg) : 4010
    assertCondition(Number.isInteger(parsedPort) && parsedPort >= 0 && parsedPort <= 65535, `Invalid --port=${portArg}`)
    const expectedSecret = getArg("secret")
    const { server, baseURL } = startMockBifrostServer({
      port: parsedPort,
      ...(expectedSecret !== undefined ? { expectedSecret } : {}),
    })
    console.log(
      JSON.stringify({
        type: "mock-upstream-ready",
        host: "127.0.0.1",
        port: server.port,
        baseURL,
        models: ["mock-gpt-1", "mock-gpt-2"],
      }),
    )
    await new Promise<void>((resolveStop) => {
      const stop = (): void => {
        server.stop(true)
        resolveStop()
      }
      process.once("SIGINT", stop)
      process.once("SIGTERM", stop)
    })
    return
  }

  const runId = `verify-${Date.now()}`
  const evidenceDir = resolve(getArg("out") ?? join(tmpdir(), `openagent-verify-evidence-${runId}`))
  mkdirSync(evidenceDir, { recursive: true })

  const dataDir = mkdtempSync(join(tmpdir(), "openagent-verify-data-"))
  const token = `verify-token-${crypto.randomUUID()}`
  const origin = "http://127.0.0.1:5173"
  const providerId = "bifrost"
  const upstreamApiKey = "sk-fixture-not-a-real-secret"

  let upstreamChatCalls = 0
  let slowStreamAborted = false

  const mock = startMockBifrostServer({
    port: 0,
    onChatCall: () => {
      upstreamChatCalls += 1
    },
    onSlowStreamCancel: () => {
      slowStreamAborted = true
    },
  })
  const mockUpstream = mock.server
  const mockVault = startMockVault()

  const repoRoot = resolve(import.meta.dir, "..", "..", "..", "..")
  const sidecarEntry = join(repoRoot, "apps", "sidecar", "src", "main.ts")
  const childEnv: Record<string, string | undefined> = {
    ...process.env,
    OPENAGENT_SIDECAR_TOKEN: token,
    OPENAGENT_DATA_DIR: dataDir,
    OPENAGENT_ENABLE_FIXTURE_TOOL: "1",
    OPENAGENT_VAULT_URL: mockVault.url,
    OPENAGENT_VAULT_TOKEN: mockVault.token,
    BIFROST_BASE_URL: mock.baseURL,
    BIFROST_MANAGEMENT_URL: mock.managementURL,
    BIFROST_MANAGEMENT_USERNAME: mock.username,
    BIFROST_MANAGEMENT_PASSWORD: mock.password,
  }
  // No global inference key: every request must resolve its scoped key from a connection.
  delete childEnv.BIFROST_VIRTUAL_KEY
  const child = Bun.spawn(["bun", "run", sidecarEntry], {
    cwd: repoRoot,
    env: childEnv,
    stdout: "pipe",
    stderr: "pipe",
  })

  let sidecarUrl = ""
  let handshake: ReadyHandshake | undefined
  const stderrChunks: Array<string> = []
  const drainStderr = (async () => {
    if (!child.stderr || typeof child.stderr === "number") return
    const reader = child.stderr.getReader()
    const dec = new TextDecoder()
    while (true) {
      const { value, done } = await reader.read()
      if (done) break
      stderrChunks.push(dec.decode(value, { stream: true }))
    }
  })()

  try {
    assertCondition(child.stdout && typeof child.stdout !== "number", "Expected piped stdout on sidecar child")
    handshake = await readLineHandshake(child.stdout, 10_000)
    sidecarUrl = `http://${handshake.host}:${handshake.port}`

    const doctor = await runDoctorCheck(sidecarUrl, token)

    const authHeaders = {
      Authorization: `Bearer ${token}`,
      Origin: origin,
      "Content-Type": "application/json",
    }

    const list = await fetch(sidecarUrl + "/v1/providers", { headers: authHeaders })
    const roster = await list.text()
    assertCondition(list.ok && roster.includes("bifrost") && !roster.includes(upstreamApiKey), "Invalid gateway roster")
    const direct = await fetch(sidecarUrl + "/v1/providers/openai/connect", { method: "POST", headers: authHeaders })
    assertCondition(direct.status === 404, "Direct provider management must be unavailable")

    // 3. Create a provider connection over the real connection routes (mock management + vault)
    const connectRes = await fetch(sidecarUrl + "/v1/provider-connections", {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        providerId: "openai",
        displayName: "Verify Mock Compat",
        apiKey: upstreamApiKey,
      }),
    })
    assertCondition(connectRes.status === 201, `Expected connection create 201, got ${connectRes.status}`)
    const connection = (await connectRes.json()) as {
      readonly id?: string
      readonly status?: string
      readonly modelIds?: ReadonlyArray<string>
    }
    assertCondition(typeof connection.id === "string" && connection.id.length > 0, "Expected connection id")
    const connectionId: string = connection.id
    assertCondition(connection.status === "connected", `Expected connected status, got ${connection.status}`)
    assertCondition(
      Array.isArray(connection.modelIds) && connection.modelIds.includes("mock-gpt-1"),
      "Expected mock-gpt-1 in connection modelIds",
    )
    const connectionJson = JSON.stringify(connection)
    assertCondition(!connectionJson.includes(upstreamApiKey), "Connection response leaked upstream apiKey")
    assertCondition(!connectionJson.includes("sk-bf-"), "Connection response leaked scoped virtual key")

    const connListRes = await fetch(sidecarUrl + "/v1/provider-connections", { headers: authHeaders })
    assertCondition(connListRes.status === 200, `Expected connection list 200, got ${connListRes.status}`)
    const connListJson = await connListRes.text()
    assertCondition(!connListJson.includes(upstreamApiKey) && !connListJson.includes("sk-bf-"), "Connection list leaked secrets")
    const duplicateRes = await fetch(sidecarUrl + "/v1/provider-connections", {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ providerId: "openai", displayName: "Duplicate", apiKey: upstreamApiKey }),
    })
    assertCondition(duplicateRes.status === 409, `Expected duplicate connection 409, got ${duplicateRes.status}`)

    // 3b. Connection-scoped model discovery (cache then remote refresh)
    const modelsRes = await fetch(`${sidecarUrl}/v1/provider-connections/${connectionId}/models`, {
      headers: { Authorization: `Bearer ${token}`, Origin: origin },
    })
    assertCondition(modelsRes.status === 200, `Expected connection models 200, got ${modelsRes.status}`)
    const catalog = (await modelsRes.json()) as {
      readonly source?: string
      readonly models?: ReadonlyArray<{ readonly id: string }>
    }
    assertCondition(catalog.source === "cache", `Expected cache model discovery, got ${catalog.source}`)
    assertCondition(catalog.models?.some((m) => m.id === "mock-gpt-1"), "Expected mock-gpt-1 in discovered models")
    const refreshRes = await fetch(`${sidecarUrl}/v1/provider-connections/${connectionId}/models/refresh`, {
      method: "POST",
      headers: { Authorization: `Bearer ${token}`, Origin: origin },
    })
    assertCondition(refreshRes.status === 200, `Expected connection models refresh 200, got ${refreshRes.status}`)
    const refreshCatalog = (await refreshRes.json()) as { readonly source?: string }
    assertCondition(refreshCatalog.source === "remote", `Expected remote refresh, got ${refreshCatalog.source}`)

    // 4. Reject per-request baseURL override and provider field on the connection path (security invariants)
    const callsBeforeOverride = upstreamChatCalls
    const overrideRes = await fetch(`${sidecarUrl}/v1/chat/stream`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        connectionId,
        model: "mock-gpt-1",
        baseURL: "http://127.0.0.1:9/evil",
        prompt: "Should fail before upstream",
      }),
    })
    assertCondition(overrideRes.status === 400, `Expected baseURL override 400, got ${overrideRes.status}`)
    assertCondition(upstreamChatCalls === callsBeforeOverride, "baseURL override dispatched upstream request")
    const providerFieldRes = await fetch(`${sidecarUrl}/v1/chat/stream`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        connectionId,
        model: "mock-gpt-1",
        provider: providerId,
        prompt: "Should fail with provider field",
      }),
    })
    assertCondition(providerFieldRes.status === 400, `Expected provider-field rejection 400, got ${providerFieldRes.status}`)

    // 4b. Unknown model on the connection must fail with 403 and never reach upstream
    const unknownModelRes = await fetch(`${sidecarUrl}/v1/chat/stream`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        connectionId,
        model: "not-in-connection",
        prompt: "Should fail before upstream",
      }),
    })
    assertCondition(unknownModelRes.status === 403, `Expected unknown model 403, got ${unknownModelRes.status}`)
    assertCondition(upstreamChatCalls === callsBeforeOverride, "Unknown model dispatched upstream request")

    // 5. Normal streaming chat with multibyte UTF-8 via connectionId + scoped virtual key
    const chatRes = await fetch(`${sidecarUrl}/v1/chat/stream`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        connectionId,
        model: "mock-gpt-1",
        prompt: "Hello café 🚀",
      }),
    })
    assertCondition(chatRes.status === 200, `Expected chat SSE 200, got ${chatRes.status}`)
    const sseFrames = await parseSseFrames(chatRes)
    const errorFrame = sseFrames.find((f) => f.event === "error")
    assertCondition(!errorFrame, `Chat stream errored: ${JSON.stringify(errorFrame?.data)}`)
    const deltas = sseFrames.filter((f) => f.event === "text-delta")
    const finish = sseFrames.find((f) => f.event === "finish")
    assertCondition(deltas.length > 0 && finish !== undefined, "Missing expected text-delta or finish SSE frames")

    // 6. Mid-stream cancellation via AbortSignal
    const abortCtrl = new AbortController()
    const slowRes = await fetch(`${sidecarUrl}/v1/chat/stream`, {
      method: "POST",
      headers: authHeaders,
      signal: abortCtrl.signal,
      body: JSON.stringify({
        connectionId,
        model: "mock-gpt-1",
        prompt: "[SLOW] stream cancel check",
      }),
    })
    assertCondition(slowRes.status === 200 && slowRes.body !== null, "Expected 200 SSE for slow stream")
    const slowReader = slowRes.body.getReader()
    const firstChunk = await slowReader.read()
    assertCondition(!firstChunk.done, "Expected at least one chunk before cancellation")
    abortCtrl.abort()
    try {
      await slowReader.cancel("verification cancel")
    } catch (err: unknown) {
      void err
    }

    // 7. Structured SSE error handling without sidecar crash
    const errRes = await fetch(`${sidecarUrl}/v1/chat/stream`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        connectionId,
        model: "mock-gpt-1",
        prompt: "[FAIL_UPSTREAM] error frame check",
      }),
    })
    assertCondition(errRes.status === 200, `Expected SSE 200 carrying structured error frame, got ${errRes.status}`)
    const errFrames = await parseSseFrames(errRes)
    assertCondition(errFrames.some((f) => f.event === "error"), "Expected structured error SSE frame")

    // 7b. Feature 006 Agent Run: multi-turn fixture_echo + explicit run cancel
    const unknownToolRes = await fetch(`${sidecarUrl}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        connectionId,
        model: "mock-gpt-1",
        prompt: "reject unknown tool",
        tools: ["nonexistent_host_tool"],
      }),
    })
    assertCondition(unknownToolRes.status === 400, `Expected unknown agent tool 400, got ${unknownToolRes.status}`)

    const agentRes = await fetch(`${sidecarUrl}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        connectionId,
        model: "mock-gpt-1",
        prompt: "[AGENT_FIXTURE] run echo tool",
        tools: ["fixture_echo"],
      }),
    })
    assertCondition(agentRes.status === 200, `Expected agent run SSE 200, got ${agentRes.status}`)
    const agentFrames = await parseSseFrames(agentRes)
    const agentEventFinishCount = agentFrames.filter((f) => f.event === "finish").length
    const agentRunFinishes = agentFrames.filter((f) => f.event === "run-finish")
    const agentToolResult = agentFrames.find((f) => f.event === "tool-result")?.data as
      | { readonly output?: { readonly echoed?: string }; readonly isError?: boolean }
      | undefined
    const agentRunFinishData = agentRunFinishes[0]?.data as
      | { readonly runId?: string; readonly status?: string; readonly turns?: number }
      | undefined
    assertCondition(agentEventFinishCount === 0, "Agent stream must emit turn-finish, never event: finish")
    assertCondition(agentRunFinishes.length === 1, `Expected 1 run-finish, got ${agentRunFinishes.length}`)
    assertCondition(agentRunFinishData?.status === "completed", `Expected completed agent status, got ${agentRunFinishData?.status}`)
    assertCondition(agentRunFinishData?.turns === 2, `Expected 2 agent turns, got ${agentRunFinishData?.turns}`)
    assertCondition(agentToolResult?.output?.echoed === "verify-agent" && agentToolResult?.isError === false, "Expected fixture_echo output")

    // 7c. Explicit agent run cancellation during cooperative fixture_echo(delayMs)
    const slowAgentRes = await fetch(`${sidecarUrl}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        connectionId,
        model: "mock-gpt-1",
        prompt: "[AGENT_SLOW_CANCEL] sleep and cancel",
        tools: ["fixture_echo"],
      }),
    })
    assertCondition(slowAgentRes.status === 200 && slowAgentRes.body !== null, "Expected 200 SSE for cancellable agent run")
    const cancelRunId = slowAgentRes.headers.get("x-openagent-run-id") ?? ""
    assertCondition(cancelRunId.length > 0, "Expected X-OpenAgent-Run-Id header")
    const agentReader = slowAgentRes.body.getReader()
    const agentDec = new TextDecoder()
    let agentBuf = ""
    let sawTurnFinish = false
    while (!sawTurnFinish) {
      const chunk = await agentReader.read()
      if (chunk.done) break
      agentBuf += agentDec.decode(chunk.value, { stream: true })
      if (agentBuf.includes("event: turn-finish")) {
        sawTurnFinish = true
      }
    }
    const cancelRes = await fetch(`${sidecarUrl}/v1/agent/runs/${encodeURIComponent(cancelRunId)}/cancel`, {
      method: "POST",
      headers: { Authorization: `Bearer ${token}`, Origin: origin },
    })
    assertCondition(cancelRes.status === 200, `Expected agent cancel 200, got ${cancelRes.status}`)
    while (true) {
      const chunk = await agentReader.read()
      if (chunk.done) break
      agentBuf += agentDec.decode(chunk.value, { stream: true })
    }
    const cancelFrames = agentBuf
      .split("\n\n")
      .filter((b) => b.trim().length > 0)
      .map((block) => {
        let ev = "message"
        const lines: Array<string> = []
        for (const line of block.split("\n")) {
          if (line.startsWith("event:")) ev = line.slice("event:".length).trim()
          else if (line.startsWith("data:")) lines.push(line.slice("data:".length).trim())
        }
        return { event: ev, data: lines.length > 0 ? (JSON.parse(lines.join("\n")) as Record<string, unknown>) : {} }
      })
    const cancelRunFinish = cancelFrames.find((f) => f.event === "run-finish")
    assertCondition(cancelRunFinish?.data.status === "cancelled", `Expected cancelled terminal status, got ${String(cancelRunFinish?.data.status)}`)
    const idempotentCancelRes = await fetch(`${sidecarUrl}/v1/agent/runs/${encodeURIComponent(cancelRunId)}/cancel`, {
      method: "POST",
      headers: { Authorization: `Bearer ${token}`, Origin: origin },
    })
    assertCondition(idempotentCancelRes.status === 200, `Expected idempotent cancel 200, got ${idempotentCancelRes.status}`)
    const idempotentCancelBody = (await idempotentCancelRes.json()) as { readonly alreadyTerminal?: boolean }
    assertCondition(idempotentCancelBody.alreadyTerminal === true, "Expected alreadyTerminal: true on second cancel")

    const postDoctor = await runDoctorCheck(sidecarUrl, token)
    const fixtureDisabledCheck = await verifyFixtureDisabledWithoutFlag(repoRoot, origin)

    // 8. Disconnect revokes the scoped key and vault entry, and the connection stops working
    const disconnectRes = await fetch(`${sidecarUrl}/v1/provider-connections/${connectionId}`, {
      method: "DELETE",
      headers: authHeaders,
    })
    assertCondition(disconnectRes.status === 200, `Expected connection disconnect 200, got ${disconnectRes.status}`)
    assertCondition(mock.state.keys.size + mock.state.virtual.size === 0, "Disconnect left upstream keys or virtual keys")
    const chatAfterDisconnect = await fetch(`${sidecarUrl}/v1/chat/stream`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ connectionId, model: "mock-gpt-1", prompt: "After disconnect" }),
    })
    assertCondition(chatAfterDisconnect.status === 403, `Expected 403 after disconnect, got ${chatAfterDisconnect.status}`)
    const modelsAfterDisconnect = await fetch(`${sidecarUrl}/v1/provider-connections/${connectionId}/models`, {
      headers: { Authorization: `Bearer ${token}`, Origin: origin },
    })
    assertCondition(modelsAfterDisconnect.status === 409, `Expected models 409 after disconnect, got ${modelsAfterDisconnect.status}`)

    const proof = {
      runId,
      verifiedAt: new Date().toISOString(),
      sidecarPid: child.pid,
      handshake,
      doctor,
      connectionId,
      connectionStatus: connection.status,
      discoveredModels: catalog.models?.map((m) => m.id) ?? [],
      connectionRefreshSource: refreshCatalog.source,
      baseUrlOverrideRejectedStatus: overrideRes.status,
      providerFieldRejectedStatus: providerFieldRes.status,
      unknownModelRejectedStatus: unknownModelRes.status,
      chatStreamFramesCount: sseFrames.length,
      chatStreamDeltas: deltas.length,
      cancellationTriggered: true,
      upstreamObservedSlowStreamCancel: slowStreamAborted,
      structuredErrorFrameCount: errFrames.filter((f) => f.event === "error").length,
      agentUnknownToolRejectedStatus: unknownToolRes.status,
      agentRunId: agentRunFinishData?.runId,
      agentRunTurns: agentRunFinishData?.turns,
      agentRunTerminalStatus: agentRunFinishData?.status,
      agentToolResultEchoed: agentToolResult?.output?.echoed,
      agentEventFinishCount,
      agentRunFinishCount: agentRunFinishes.length,
      agentCancelStatus: cancelRes.status,
      agentCancelTerminalStatus: cancelRunFinish?.data.status,
      agentCancelIdempotent: idempotentCancelBody.alreadyTerminal === true,
      disconnectStatus: disconnectRes.status,
      chatAfterDisconnectStatus: chatAfterDisconnect.status,
      modelsAfterDisconnectStatus: modelsAfterDisconnect.status,
      fixtureDisabledWithoutFlag: fixtureDisabledCheck,
      postTestHealth: postDoctor.healthBody,
    }

    const proofPath = join(evidenceDir, "sidecar-smoke-proof.json")
    writeFileSync(proofPath, `${JSON.stringify(proof, null, 2)}\n`, "utf8")
    console.log(JSON.stringify({ ok: true, proofPath, proof }, null, 2))
  } finally {
    try {
      child.kill("SIGTERM")
      await Promise.race([
        child.exited,
        new Promise<void>((resolveWait) => setTimeout(resolveWait, 2000)),
      ])
      if (child.exitCode === null) {
        child.kill("SIGKILL")
      }
    } catch (killErr: unknown) {
      void killErr
    }
    try {
      mockUpstream.stop(true)
    } catch (stopErr: unknown) {
      void stopErr
    }
    try {
      mockVault.server.stop(true)
    } catch (stopErr: unknown) {
      void stopErr
    }
    await drainStderr
    if (stderrChunks.length > 0) {
      writeFileSync(join(evidenceDir, "sidecar-stderr.log"), stderrChunks.join(""), "utf8")
    }
    rmSync(dataDir, { recursive: true, force: true })
  }
}

void runVerification().catch((error: unknown) => {
  console.error(error instanceof Error ? error.stack ?? error.message : String(error))
  process.exit(1)
})
