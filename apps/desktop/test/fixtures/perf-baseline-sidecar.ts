import { timingSafeEqual } from "node:crypto"
import { appendFile } from "node:fs/promises"
import { setTimeout as delay } from "node:timers/promises"
import type { DiscoveredModelCatalog, ProviderSummary, StreamEvent } from "../../src/contracts/index.ts"

const token = Bun.env.OPENAGENT_SIDECAR_TOKEN
if (!token) {
  throw new Error("OPENAGENT_SIDECAR_TOKEN is required")
}

/**
 * Optional integrity journal for the native performance capture harness
 * (`apps/desktop/test/perf`). When `OPENAGENT_PERF_LOG` is set, the fixture
 * appends one JSON line per lifecycle event so the capture script can prove
 * that all 1,000 deltas were emitted and that the stream was not cancelled.
 * Has no effect on normal test runs.
 */
const perfLogPath = Bun.env.OPENAGENT_PERF_LOG
const recordPerf = async (entry: Record<string, unknown>): Promise<void> => {
  if (!perfLogPath) {
    return
  }
  await appendFile(perfLogPath, `${JSON.stringify({ wallClockMs: Date.now(), ...entry })}\n`)
}

const expectedAuthorization = Buffer.from(`Bearer ${token}`)
const startedAt = performance.now()
const host = "127.0.0.1"
const provider = {
  providerId: "fixture",
  name: "Fixture",
  source: "builtin",
  authMode: "apiKey",
  supportedAuthModes: ["apiKey"],
  status: "connected",
  defaultModel: "fixture-stream-1k",
} satisfies ProviderSummary

const deltaCount = 1000
const encoder = new TextEncoder()
const tauriOrigins = new Set(["tauri://localhost", "http://tauri.localhost", "https://tauri.localhost"])

function isAllowedOrigin(origin: string): boolean {
  if (tauriOrigins.has(origin)) {
    return true
  }
  const match = /^http:\/\/(?:localhost|127\.0\.0\.1)(?::(\d{1,5}))?$/.exec(origin)
  const port = Number(match?.[1] ?? 80)
  return match !== null && port >= 1 && port <= 65535
}

function isFixtureRequest(value: unknown): boolean {
  if (!value || typeof value !== "object") {
    return false
  }
  const request = value as Record<string, unknown>
  const { model, provider: providerId, prompt, messages } = request
  if (providerId !== provider.providerId || model !== provider.defaultModel) {
    return false
  }
  if (messages === undefined) {
    return typeof prompt === "string" && prompt.trim().length > 0
  }
  return prompt === undefined && Array.isArray(messages) && messages.length > 0
}

function streamResponse(requestSignal: AbortSignal, headers: Headers): Response {
  const cancellation = new AbortController()
  const signal = AbortSignal.any([requestSignal, cancellation.signal])
  const id = "fixture-response"
  let index = 0

  const stream = new ReadableStream<Uint8Array>({
    async pull(controller) {
      const send = (event: StreamEvent) => {
        controller.enqueue(encoder.encode(`data: ${JSON.stringify(event)}\n\n`))
      }

      try {
        signal.throwIfAborted()
        if (index === 0) {
          send({ type: "text-start", id })
          await recordPerf({ event: "stream-start", deltaCount })
        }
        await delay(16, undefined, { signal })
        signal.throwIfAborted()

        index += 1
        send({ type: "text-delta", id, text: `Delta ${index}\n\n` })
        if (index === deltaCount) {
          send({ type: "text-end", id })
          send({
            type: "finish",
            finish: { reason: "stop" },
            usage: { inputTokens: 1, outputTokens: deltaCount, totalTokens: deltaCount + 1 },
          })
          controller.close()
          await recordPerf({ event: "stream-complete", deltasEmitted: index, terminal: "finish" })
        }
      } catch (error) {
        if (!cancellation.signal.aborted) {
          controller.error(error)
        }
      }
    },
    cancel() {
      cancellation.abort()
      void recordPerf({ event: "stream-cancelled", deltasEmitted: index })
    },
  })

  headers.set("Content-Type", "text/event-stream; charset=utf-8")
  headers.set("Cache-Control", "no-cache")
  return new Response(stream, { headers })
}

const server = Bun.serve({
  hostname: host,
  port: 0,
  async fetch(request, server) {
    const headers = new Headers()
    const error = (status: number, code: string, message: string) =>
      Response.json({ error: { code, message } }, { status, headers })

    const origin = request.headers.get("origin")
    if (origin !== null) {
      if (!isAllowedOrigin(origin)) {
        return error(403, "FORBIDDEN_ORIGIN", "Origin is not allowed")
      }
      headers.set("Access-Control-Allow-Origin", origin)
      headers.set("Access-Control-Allow-Methods", "GET, POST, DELETE, OPTIONS")
      headers.set("Access-Control-Allow-Headers", "Authorization, Content-Type")
      headers.set("Vary", "Origin")
    }

    if (request.method === "OPTIONS") {
      return new Response(null, { status: 204, headers })
    }

    const authorization = Buffer.from(request.headers.get("authorization") ?? "")
    if (authorization.length !== expectedAuthorization.length ||
        !timingSafeEqual(authorization, expectedAuthorization)) {
      return error(401, "UNAUTHORIZED", "Missing or invalid session token")
    }

    const path = new URL(request.url).pathname
    switch (`${request.method} ${path}`) {
      case "GET /health":
        return Response.json({
          status: "ok",
          port: server.port,
          uptimeMs: Math.floor(performance.now() - startedAt),
        }, { headers })
      case "GET /v1/providers":
        return Response.json({ providers: [provider] }, { headers })
      case "GET /v1/providers/fixture/models":
        return Response.json({
          providerId: provider.providerId,
          models: [{
            id: provider.defaultModel,
            name: "Fixture Stream 1K",
            provider: provider.providerId,
            kind: "language",
          }],
          fetchedAt: Date.now(),
          source: "static-fallback",
        } satisfies DiscoveredModelCatalog, { headers })
      case "GET /v1/plugins":
        return Response.json({ plugins: [] }, { headers })
      case "POST /v1/chat/stream":
        if (!isFixtureRequest(await request.json().catch(() => null))) {
          return error(400, "INVALID_REQUEST", "Invalid fixture chat request")
        }
        return streamResponse(request.signal, headers)
      default:
        return error(404, "NOT_FOUND", "Unknown fixture route")
    }
  },
})

for (const signal of ["SIGINT", "SIGTERM"] as const) {
  process.once(signal, async () => {
    await server.stop(true)
    process.exit(0)
  })
}

console.log(JSON.stringify({ type: "ready", host, port: server.port }))
