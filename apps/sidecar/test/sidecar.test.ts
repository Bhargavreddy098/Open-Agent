import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import { AI, Secret } from "@openagent/ai"
import { startSidecarServer, type SidecarServerHandle } from "../src/server.ts"

const resolverOptions = {
  env: { BIFROST_BASE_URL: "https://gateway.invalid/v1" }, resolveCredential: async () => ({ providerId: "custom", apiKey: Secret.make("sk-test") }),
}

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
      const preflight = await fetch(`${baseUrl}/v1/agent/run`, {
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

  test("validates POST /v1/agent/run payloads and rejects credential fields (400)", async () => {
    const mockFetch: typeof globalThis.fetch = Object.assign(
      async (): Promise<Response> =>
        new Response(JSON.stringify({ text: "should not execute" }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      { preconnect: (): void => {} },
    )
    const client = AI.make({ fetch: mockFetch })
    const server = await startSidecarServer({ token: TEST_TOKEN, client, resolverOptions })
    handles.push(server)
    const baseUrl = `http://127.0.0.1:${server.port}`

    const badJson = await fetch(`${baseUrl}/v1/agent/run`, {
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
      const res = await fetch(`${baseUrl}/v1/agent/run`, {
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

    const bothPromptAndMessages = await fetch(`${baseUrl}/v1/agent/run`, {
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

    const serverNoModel = await startSidecarServer({ token: TEST_TOKEN, client, resolverOptions: { env: {} } })
    handles.push(serverNoModel)
    const noModelRes = await fetch(`http://127.0.0.1:${serverNoModel.port}/v1/agent/run`, {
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

  test("removed POST /v1/chat/stream route returns 404 NOT_FOUND", async () => {
    const server = await startSidecarServer({ token: TEST_TOKEN })
    handles.push(server)
    const response = await fetch(`http://127.0.0.1:${server.port}/v1/chat/stream`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${TEST_TOKEN}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ connectionId: "fixture", model: "model", prompt: "hello" }),
    })
    expect(response.status).toBe(404)
    const body = (await response.json()) as { error: { code: string } }
    expect(body.error.code).toBe("NOT_FOUND")
  })

  test("streams @openagent/ai SSE deltas, surfaces upstream failure in run-finish, and propagates client disconnect AbortSignal", async () => {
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
          'data: {"id":"test","choices":[{"index":0,"delta":{"content":"Hello from sidecar"},"finish_reason":"stop"}]}\n\ndata: [DONE]\n\n',
          { headers: { "content-type": "text/event-stream" } },
        ),
      )
    }) as typeof globalThis.fetch

    const client = AI.make({ fetch: mockFetch })
    const server = await startSidecarServer({ token: TEST_TOKEN, client, resolverOptions })
    handles.push(server)
    const baseUrl = `http://127.0.0.1:${server.port}`

    const okRes = await fetch(`${baseUrl}/v1/agent/run`, {
      method: "POST",
      headers: {
        Origin: "tauri://localhost",
        Authorization: `Bearer ${TEST_TOKEN}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ connectionId: "fixture", model: "model",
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
    const turnFinish = events.find((ev) => ev.event === "turn-finish")
    expect(turnFinish?.data).toMatchObject({ turn: 1, finish: { reason: "stop" } })
    const runFinish = events.find((ev) => ev.event === "run-finish")
    expect(runFinish?.data).toMatchObject({ status: "completed", turns: 1 })
    expect((runFinish?.data as { error?: unknown }).error).toBeUndefined()
    expect(events.some((ev) => ev.event === "finish" || ev.event === "error")).toBe(false)

    mode = "error"
    const errRes = await fetch(`${baseUrl}/v1/agent/run`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${TEST_TOKEN}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ connectionId: "fixture", model: "model", prompt: "trigger error" }),
    })
    expect(errRes.status).toBe(200)
    const errEvents = await parseSseStream(errRes)
    const errorRunFinish = errEvents.find((ev) => ev.event === "run-finish")
    expect(errorRunFinish?.data).toMatchObject({
      status: "error",
      error: {
        kind: "provider",
        isRetryable: true,
        status: 503,
      },
    })

    mode = "hang"
    const abortController = new AbortController()
    const streamPromise = fetch(`${baseUrl}/v1/agent/run`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${TEST_TOKEN}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ connectionId: "fixture", model: "model", prompt: "cancel me" }),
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

  test("forwards normalized single Content-Type: application/json and multibyte UTF-8 JSON to strict HTTP 415 bifrost upstream", async () => {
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

    const server = await startSidecarServer({ token: TEST_TOKEN, client, resolverOptions })
    handles.push(server)

    const res = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${TEST_TOKEN}`,
        "content-type": "application/json",
      },
      body: JSON.stringify({ connectionId: "fixture", model: "model", prompt: "Prompt café 世界 🚀" }),
    })

    expect(res.status).toBe(200)
    const events = await parseSseStream(res)
    expect<string | null>(seenUpstreamContentType).toBe("application/json")
    const parsedUpstream = JSON.parse(seenUpstreamBody) as { messages: Array<{ content: string }> }
    expect(parsedUpstream.messages[0]?.content).toBe("Prompt café 世界 🚀")
    expect(events.some((ev) => ev.event === "text-delta")).toBe(true)
    expect(events.find((ev) => ev.event === "turn-finish")?.data).toMatchObject({
      finish: { reason: "stop" },
    })
    expect(events.find((ev) => ev.event === "run-finish")?.data).toMatchObject({
      status: "completed",
    })
  })

})
