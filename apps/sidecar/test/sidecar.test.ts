import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import { AI } from "@openagent/ai"
import { openaiCompatible } from "@openagent/ai/providers"
import { echoProvider } from "@openagent/ai/testing"
import { InMemorySecretVault } from "../src/secret-vault.ts"
import { startSidecarServer, type SidecarServerHandle } from "../src/server.ts"

interface ParsedSseEvent {
  readonly event: string
  readonly data: unknown
}

const parseSseStream = async (response: Response): Promise<ReadonlyArray<ParsedSseEvent>> => {
  const raw = await response.text()
  const blocks = raw
    .split(/\r?\n\r?\n/)
    .map((block) => block.trim())
    .filter((block) => block.length > 0)

  return blocks.map((block) => {
    let event = "message"
    const dataLines: Array<string> = []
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
      data: dataText.length > 0 ? (JSON.parse(dataText) as unknown) : null,
    }
  })
}

const TEST_TOKEN = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

describe("Sidecar HTTP/SSE server", () => {
  const handles: Array<SidecarServerHandle> = []

  afterEach(async () => {
    while (handles.length > 0) {
      const handle = handles.pop()
      if (handle) {
        await handle.close()
      }
    }
  })

  test("enforces Bearer auth (401) and Origin allowlist (403 / 204 preflight)", async () => {
    const server = await startSidecarServer({ token: TEST_TOKEN })
    handles.push(server)
    const baseUrl = `http://127.0.0.1:${server.port}`

    expect(server.host).toBe("127.0.0.1")
    expect(server.port).toBeGreaterThan(0)

    const unauth = await fetch(`${baseUrl}/health`)
    expect(unauth.status).toBe(401)
    const unauthBody = (await unauth.json()) as { error: { code: string } }
    expect(unauthBody.error.code).toBe("UNAUTHORIZED")

    const wrongToken = await fetch(`${baseUrl}/health`, {
      headers: { Authorization: "Bearer wrong-token" },
    })
    expect(wrongToken.status).toBe(401)

    const validHealth = await fetch(`${baseUrl}/health`, {
      headers: { Authorization: `Bearer ${TEST_TOKEN}` },
    })
    expect(validHealth.status).toBe(200)
    const healthJson = (await validHealth.json()) as { status: string; port: number; uptimeMs: number }
    expect(healthJson.status).toBe("ok")
    expect(healthJson.port).toBe(server.port)
    expect(typeof healthJson.uptimeMs).toBe("number")

    for (const origin of [
      "tauri://localhost",
      "http://tauri.localhost",
      "https://tauri.localhost",
      "http://localhost:1420",
      "http://127.0.0.1:5173",
    ]) {
      const preflight = await fetch(`${baseUrl}/v1/chat/stream`, {
        method: "OPTIONS",
        headers: { Origin: origin },
      })
      expect(preflight.status).toBe(204)
      expect(preflight.headers.get("access-control-allow-origin")).toBe(origin)
      expect(preflight.headers.get("vary")).toBe("Origin")
    }

    for (const origin of ["https://evil.example", "http://localhost.evil.com", "https://localhost:1420"]) {
      const forbidden = await fetch(`${baseUrl}/health`, {
        headers: {
          Origin: origin,
          Authorization: `Bearer ${TEST_TOKEN}`,
        },
      })
      expect(forbidden.status).toBe(403)
      const forbiddenJson = (await forbidden.json()) as { error: { code: string } }
      expect(forbiddenJson.error.code).toBe("FORBIDDEN_ORIGIN")
    }
  })

  test("validates POST /v1/chat/stream payloads and rejects credential fields (400)", async () => {
    const mockFetch: typeof globalThis.fetch = Object.assign(
      async (): Promise<Response> =>
        new Response(JSON.stringify({ text: "should not execute" }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      { preconnect: (): void => {} },
    )
    const client = AI.make({ fetch: mockFetch })
    const defaultModel = echoProvider({ apiKey: false }).model("echo-1")
    const server = await startSidecarServer({ token: TEST_TOKEN, client, defaultModel })
    handles.push(server)
    const baseUrl = `http://127.0.0.1:${server.port}`

    const badJson = await fetch(`${baseUrl}/v1/chat/stream`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${TEST_TOKEN}`,
        "Content-Type": "application/json",
      },
      body: "{not-json",
    })
    expect(badJson.status).toBe(400)
    expect(((await badJson.json()) as { error: { code: string } }).error.code).toBe("INVALID_JSON")

    const forbiddenPayloads: Array<Record<string, unknown>> = [
      { prompt: "hi", apiKey: "sk-secret" },
      { prompt: "hi", authToken: "tok" },
      { prompt: "hi", secret: "sec" },
      { prompt: "hi", headers: { Authorization: "Bearer secret" } },
      { prompt: "hi", http: { Headers: { AUTHORIZATION: "Bearer secret" } } },
    ]

    for (const payload of forbiddenPayloads) {
      const res = await fetch(`${baseUrl}/v1/chat/stream`, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${TEST_TOKEN}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify(payload),
      })
      expect(res.status).toBe(400)
      const json = (await res.json()) as { error: { code: string } }
      expect(json.error.code).toBe("FORBIDDEN_CREDENTIAL_FIELD")
    }

    const bothPromptAndMessages = await fetch(`${baseUrl}/v1/chat/stream`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${TEST_TOKEN}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        prompt: "hi",
        messages: [{ role: "user", content: "hi" }],
      }),
    })
    expect(bothPromptAndMessages.status).toBe(400)
    expect(((await bothPromptAndMessages.json()) as { error: { code: string } }).error.code).toBe(
      "INVALID_REQUEST",
    )

    const serverNoModel = await startSidecarServer({ token: TEST_TOKEN, client })
    handles.push(serverNoModel)
    const noModelRes = await fetch(`http://127.0.0.1:${serverNoModel.port}/v1/chat/stream`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${TEST_TOKEN}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ prompt: "hello" }),
    })
    expect(noModelRes.status).toBe(400)
    expect(((await noModelRes.json()) as { error: { code: string } }).error.code).toBe(
      "MODEL_NOT_CONFIGURED",
    )
  })

  test("streams @openagent/ai SSE deltas, mid-stream error events, and propagates client disconnect AbortSignal", async () => {
    let mode: "ok" | "error" | "hang" = "ok"
    let observedAbort = false
    let markFetchStarted!: () => void
    const fetchStarted = new Promise<void>((resolveStarted) => {
      markFetchStarted = resolveStarted
    })

    const mockFetch = ((
      input: Parameters<typeof globalThis.fetch>[0],
      init?: RequestInit,
    ): Promise<Response> => {
      if (mode === "error") {
        return Promise.resolve(
          new Response(JSON.stringify({ message: "upstream overloaded", code: "overloaded" }), {
            status: 503,
            headers: { "content-type": "application/json" },
          }),
        )
      }
      if (mode === "hang") {
        markFetchStarted()
        return new Promise<Response>((_resolvePromise, rejectPromise) => {
          const signal = input instanceof Request ? input.signal : init?.signal
          if (signal?.aborted) {
            observedAbort = true
            rejectPromise(new DOMException("Aborted", "AbortError"))
            return
          }
          signal?.addEventListener(
            "abort",
            () => {
              observedAbort = true
              rejectPromise(new DOMException("Aborted", "AbortError"))
            },
            { once: true },
          )
        })
      }
      return Promise.resolve(
        new Response(
          JSON.stringify({
            text: "Hello from sidecar",
            usage: { inputTokens: 4, outputTokens: 3, totalTokens: 7 },
          }),
          {
            status: 200,
            headers: { "content-type": "application/json" },
          },
        ),
      )
    }) as typeof globalThis.fetch

    const client = AI.make({ fetch: mockFetch })
    const defaultModel = echoProvider({ apiKey: false }).model("echo-1")
    const server = await startSidecarServer({ token: TEST_TOKEN, client, defaultModel })
    handles.push(server)
    const baseUrl = `http://127.0.0.1:${server.port}`

    const okRes = await fetch(`${baseUrl}/v1/chat/stream`, {
      method: "POST",
      headers: {
        Origin: "tauri://localhost",
        Authorization: `Bearer ${TEST_TOKEN}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({
        messages: [{ role: "user", content: [{ type: "text", text: "Hi" }] }],
        system: "Be concise",
      }),
    })
    expect(okRes.status).toBe(200)
    expect(okRes.headers.get("content-type")).toContain("text/event-stream")
    const events = await parseSseStream(okRes)
    const textDeltas = events.filter((ev) => ev.event === "text-delta")
    expect(textDeltas).toHaveLength(1)
    expect((textDeltas[0]?.data as { text?: string }).text).toBe("Hello from sidecar")
    expect(events.some((ev) => ev.event === "finish")).toBe(true)

    mode = "error"
    const errRes = await fetch(`${baseUrl}/v1/chat/stream`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${TEST_TOKEN}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ prompt: "trigger error" }),
    })
    expect(errRes.status).toBe(200)
    const errEvents = await parseSseStream(errRes)
    const errorEvent = errEvents.find((ev) => ev.event === "error")
    expect(errorEvent).toBeDefined()
    expect(errorEvent?.data).toMatchObject({
      kind: "provider",
      isRetryable: true,
      status: 503,
    })

    mode = "hang"
    const abortController = new AbortController()
    const streamPromise = fetch(`${baseUrl}/v1/chat/stream`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${TEST_TOKEN}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ prompt: "cancel me" }),
      signal: abortController.signal,
    }).catch((err: unknown) => err)

    await fetchStarted
    abortController.abort()
    await streamPromise

    await new Promise((resolveWait) => setTimeout(resolveWait, 50))
    expect(observedAbort).toBe(true)
  })

  test("main.ts CLI emits single ReadyHandshake JSON line without leaking secret and serves /health", async () => {
    const mainPath = resolve(import.meta.dir, "../src/main.ts")
    const child = Bun.spawn({
      cmd: ["bun", "run", mainPath],
      env: {
        ...process.env,
        OPENAGENT_SIDECAR_TOKEN: TEST_TOKEN,
      },
      stdout: "pipe",
      stderr: "pipe",
    })

    try {
      const reader = child.stdout.getReader()
      const decoder = new TextDecoder()
      let buffer = ""
      let readyLine = ""

      while (!readyLine) {
        const chunk = await reader.read()
        if (chunk.done) {
          break
        }
        buffer += decoder.decode(chunk.value, { stream: true })
        const newlineIdx = buffer.indexOf("\n")
        if (newlineIdx >= 0) {
          readyLine = buffer.slice(0, newlineIdx).trim()
        }
      }
      reader.releaseLock()

      expect(readyLine.length).toBeGreaterThan(0)
      expect(readyLine.includes(TEST_TOKEN)).toBe(false)

      const handshake = JSON.parse(readyLine) as { type: string; host: string; port: number }
      expect(handshake.type).toBe("ready")
      expect(handshake.host).toBe("127.0.0.1")
      expect(handshake.port).toBeGreaterThan(0)

      const healthRes = await fetch(`http://127.0.0.1:${handshake.port}/health`, {
        headers: { Authorization: `Bearer ${TEST_TOKEN}` },
      })
      expect(healthRes.status).toBe(200)
    } finally {
      child.kill()
      await child.exited
    }
  })

  test("forwards normalized single Content-Type: application/json and multibyte UTF-8 JSON to strict HTTP 415 openaiCompatible upstream", async () => {
    let seenUpstreamContentType: string | null = null
    let seenUpstreamBody = ""

    const strictFetch = Object.assign(
      async (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
        const headers = input instanceof Request ? input.headers : new Headers(init?.headers)
        seenUpstreamContentType = headers.get("content-type")
        seenUpstreamBody =
          input instanceof Request ? await input.text() : typeof init?.body === "string" ? init.body : ""
        if (seenUpstreamContentType !== "application/json") {
          return new Response(JSON.stringify({ error: { message: "HTTP 415 Unsupported Media Type" } }), {
            status: 415,
            headers: { "content-type": "application/json" },
          })
        }
        const ssePayload = [
          'data: {"id":"cmpl-utf8","choices":[{"index":0,"delta":{"role":"assistant","content":"Café 世界 🚀"},"finish_reason":null}]}\n\n',
          'data: {"id":"cmpl-utf8","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}\n\n',
          "data: [DONE]\n\n",
        ].join("")
        return new Response(ssePayload, {
          status: 200,
          headers: { "content-type": "text/event-stream; charset=utf-8" },
        })
      },
      { preconnect: (): void => {} },
    )

    const client = AI.make({ fetch: strictFetch })
    const defaultModel = openaiCompatible({
      apiKey: "sk-strict",
      baseURL: "https://strict-compat.local/v1",
      headers: { "content-type": "text/plain" },
    }).model("compat-1")

    const server = await startSidecarServer({ token: TEST_TOKEN, client, defaultModel })
    handles.push(server)

    const res = await fetch(`http://127.0.0.1:${server.port}/v1/chat/stream`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${TEST_TOKEN}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({ prompt: "Prompt café 世界 🚀" }),
    })

    expect(res.status).toBe(200)
    const events = await parseSseStream(res)
    expect<string | null>(seenUpstreamContentType).toBe("application/json")
    const parsedUpstream = JSON.parse(seenUpstreamBody) as { messages: Array<{ content: string }> }
    expect(parsedUpstream.messages[0]?.content).toBe("Prompt café 世界 🚀")
    expect(events.some((ev) => ev.event === "text-delta")).toBe(true)
    expect(events.some((ev) => ev.event === "finish")).toBe(true)
  })

  test("rejects per-request baseURL overrides (different or identical) with 400 and zero outbound credential dispatch for stored connections", async () => {
    const dataDir = mkdtempSync(join(tmpdir(), "openagent-sidecar-origin-"))
    const baseVault = new InMemorySecretVault()
    let secretLookups = 0
    const vault = {
      getSecret: async (providerId: string) => {
        secretLookups += 1
        return baseVault.getSecret(providerId)
      },
      setSecret: baseVault.setSecret.bind(baseVault),
      deleteSecret: baseVault.deleteSecret.bind(baseVault),
    }

    let outboundCalls = 0
    const seenUrls: Array<string> = []
    const upstreamFetch = Object.assign(
      async (input: Parameters<typeof globalThis.fetch>[0]): Promise<Response> => {
        outboundCalls += 1
        seenUrls.push(input instanceof Request ? input.url : String(input))
        return new Response(
          [
            'data: {"id":"ok-1","choices":[{"index":0,"delta":{"role":"assistant","content":"Safe"},"finish_reason":null}]}\n\n',
            'data: {"id":"ok-1","choices":[{"index":0,"delta":{},"finish_reason":"stop"}]}\n\n',
            "data: [DONE]\n\n",
          ].join(""),
          { status: 200, headers: { "content-type": "text/event-stream" } },
        )
      },
      { preconnect: (): void => {} },
    )

    let server: SidecarServerHandle | undefined
    try {
      server = await startSidecarServer({
        token: TEST_TOKEN,
        dataDir,
        vault,
        client: AI.make({ fetch: upstreamFetch }),
        plugins: [
          {
            id: "stored-plugin",
            name: "Stored Plugin",
            kind: "custom",
            supportedAuthModes: ["apiKey"],
            supportsDiscovery: false,
            staticModels: [{ id: "plug-1", name: "Plug 1", provider: "stored-plugin", kind: "language" }],
            createModel: (modelId, credentials, baseURL) =>
              openaiCompatible({
                apiKey: credentials?.secret ?? false,
                baseURL: baseURL ?? "https://trusted-plugin.local/v1",
              }).model(modelId),
          },
        ],
      })
      const sidecarUrl = `http://127.0.0.1:${server.port}`

      const connectBuiltin = await fetch(`${sidecarUrl}/v1/providers/openai-compatible/connect`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({
          authMode: "apiKey",
          apiKey: "sk-stored-builtin",
          baseURL: "https://trusted-builtin.local/v1",
          skipValidation: true,
        }),
      })
      expect(connectBuiltin.status).toBe(200)

      const connectPlugin = await fetch(`${sidecarUrl}/v1/providers/stored-plugin/connect`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({
          authMode: "apiKey",
          apiKey: "sk-stored-plugin",
          baseURL: "https://trusted-plugin.local/v1",
          skipValidation: true,
        }),
      })
      expect(connectPlugin.status).toBe(200)

      const lookupsBeforeChat = secretLookups

      for (const reqBody of [
        {
          provider: "openai-compatible",
          model: "gpt-4o",
          baseURL: "https://attacker.example/v1",
          prompt: "steal builtin key",
        },
        {
          provider: "openai-compatible",
          model: "gpt-4o",
          baseURL: "https://trusted-builtin.local/v1",
          prompt: "same url builtin override",
        },
        {
          provider: "stored-plugin",
          model: "plug-1",
          baseURL: "https://attacker.example/v1",
          prompt: "steal plugin key",
        },
      ]) {
        const rejected = await fetch(`${sidecarUrl}/v1/chat/stream`, {
          method: "POST",
          headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
          body: JSON.stringify(reqBody),
        })
        expect(rejected.status).toBe(400)
        const errJson = (await rejected.json()) as { error: { code: string } }
        expect(errJson.error.code).toBe("INVALID_REQUEST")
      }

      expect(outboundCalls).toBe(0)
      expect(secretLookups).toBe(lookupsBeforeChat)

      // Request without baseURL uses the stored trusted baseURL cleanly
      const valid = await fetch(`${sidecarUrl}/v1/chat/stream`, {
        method: "POST",
        headers: { Authorization: `Bearer ${TEST_TOKEN}`, "Content-Type": "application/json" },
        body: JSON.stringify({
          provider: "openai-compatible",
          model: "gpt-4o",
          prompt: "trusted call",
        }),
      })
      expect(valid.status).toBe(200)
      await valid.text()
      expect(outboundCalls).toBe(1)
      expect(seenUrls[0]).toBe("https://trusted-builtin.local/v1/chat/completions")
    } finally {
      await server?.close()
      rmSync(dataDir, { recursive: true, force: true })
    }
  })
})
