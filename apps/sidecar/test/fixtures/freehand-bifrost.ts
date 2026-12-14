import { spawnSync } from "node:child_process"
import { join, resolve } from "node:path"
import { assertLoopbackFixtureUrl } from "./freehand.ts"

const REPO_ROOT = resolve(import.meta.dir, "../../..")

export interface CapturedUpstreamRequest {
  readonly method: string
  readonly path: string
  readonly headers: Record<string, string>
  readonly bodyText: string
  readonly bodyJson: Record<string, unknown> | null
  readonly aborted: boolean
}

export type MockBifrostBehavior =
  | {
      readonly kind: "gated-stream"
      readonly firstDelta: string
      readonly remainingChunks: ReadonlyArray<Record<string, unknown>>
      readonly gate?: Promise<void>
      readonly includeDone?: boolean
      readonly dropUsage?: boolean
      readonly rawCorruptLine?: string
    }
  | {
      readonly kind: "error-status"
      readonly status: number
      readonly body: Record<string, unknown>
      readonly retryAfter?: string
    }
  | {
      readonly kind: "post-header-sse-error"
      readonly firstDelta: string
      readonly sseError: Record<string, unknown>
    }
  | {
      readonly kind: "sequence"
      readonly steps: ReadonlyArray<MockBifrostBehavior>
    }

export interface MockBifrostServer {
  readonly baseUrl: string
  readonly port: number
  readonly requests: Array<CapturedUpstreamRequest>
  readonly abortedCount: number
  setBehavior(next: MockBifrostBehavior): void
  waitForFirstRequest(): Promise<void>
  waitForAbortCount(target: number, timeoutMs?: number): Promise<void>
  close(): Promise<void>
}

function normalizeHeaders(headers: Headers): Record<string, string> {
  const out: Record<string, string> = {}
  headers.forEach((value, key) => {
    out[key.toLowerCase()] = value
  })
  return out
}

/**
 * Harness-owned loopback mock Bifrost gateway supporting gated first-delta streaming,
 * fragmented text/reasoning/tool/usage frames, Retry-After, corruption, truncated EOF,
 * and observed upstream AbortSignal cancellation (T027).
 */
export function startMockBifrostServer(options?: {
  readonly initialBehavior?: MockBifrostBehavior
  readonly realWorkerTextOnly?: boolean
}): MockBifrostServer {
  let behavior: MockBifrostBehavior = options?.initialBehavior ?? {
    kind: "gated-stream",
    firstDelta: "Hello ",
    remainingChunks: [
      {
        id: "mock-1",
        choices: [{ index: 0, delta: { content: "world" }, finish_reason: "stop" }],
        usage: {
          prompt_tokens: 10,
          completion_tokens: 5,
          total_tokens: 15,
          prompt_tokens_details: { cached_tokens: 2, cache_write_tokens: 1 },
          completion_tokens_details: { reasoning_tokens: 1 },
        },
      },
    ],
    includeDone: true,
  }
  let seqIndex = 0
  let abortedCount = 0
  const requests: Array<CapturedUpstreamRequest> = []
  const reqWaiters: Array<() => void> = []
  const abortWaiters: Array<() => void> = []

  const nextBehavior = (): MockBifrostBehavior => {
    if (behavior.kind === "sequence") {
      const step = behavior.steps[Math.min(seqIndex, behavior.steps.length - 1)]
      seqIndex++
      return step ?? behavior
    }
    return behavior
  }

  const server = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    async fetch(request) {
      const url = new URL(request.url)
      const headers = normalizeHeaders(request.headers)
      const bodyText = await request.text()
      let bodyJson: Record<string, unknown> | null = null
      try {
        bodyJson = JSON.parse(bodyText) as Record<string, unknown>
      } catch {
        bodyJson = null
      }

      const record: CapturedUpstreamRequest = {
        method: request.method,
        path: url.pathname,
        headers,
        bodyText,
        bodyJson,
        aborted: false,
      }
      const idx = requests.length
      requests.push(record)
      while (reqWaiters.length > 0) {
        reqWaiters.shift()?.()
      }

      let abortRecorded = false
      let streamAborted = false
      const abortNotifyWaiters: Array<() => void> = []
      const onAbort = (): void => {
        if (abortRecorded) return
        abortRecorded = true
        streamAborted = true
        requests[idx] = { ...requests[idx]!, aborted: true }
        abortedCount++
        while (abortNotifyWaiters.length > 0) {
          abortNotifyWaiters.shift()?.()
        }
        while (abortWaiters.length > 0) {
          abortWaiters.shift()?.()
        }
      }
      request.signal.addEventListener("abort", onAbort, { once: true })

      if (url.pathname !== "/chat/completions") {
        return new Response(JSON.stringify({ error: { message: "Unexpected path" } }), {
          status: 404,
          headers: { "Content-Type": "application/json" },
        })
      }

      const active = nextBehavior()
      if (active.kind === "error-status") {
        const resHeaders: Record<string, string> = { "Content-Type": "application/json" }
        if (active.retryAfter !== undefined) {
          resHeaders["Retry-After"] = active.retryAfter
        }
        return new Response(JSON.stringify(active.body), { status: active.status, headers: resHeaders })
      }

      const encoder = new TextEncoder()
      if (active.kind === "post-header-sse-error") {
        const stream = new ReadableStream<Uint8Array>({
          start(controller) {
            const firstChunk = {
              id: "err-1",
              choices: [{ index: 0, delta: { role: "assistant", content: active.firstDelta }, finish_reason: null }],
            }
            controller.enqueue(encoder.encode(`data: ${JSON.stringify(firstChunk)}\n\n`))
            controller.enqueue(encoder.encode(`data: ${JSON.stringify(active.sseError)}\n\n`))
            controller.close()
          },
        })
        return new Response(stream, {
          status: 200,
          headers: { "Content-Type": "text/event-stream; charset=utf-8" },
        })
      }

      if (active.kind !== "gated-stream") {
        return new Response(JSON.stringify({ error: { message: "Nested sequence unsupported" } }), { status: 500 })
      }

      // gated-stream
      if (options?.realWorkerTextOnly) {
        const hasTool = active.remainingChunks.some((chunk) => {
          const choices = chunk.choices as Array<{ delta?: { tool_calls?: unknown } }> | undefined
          return Boolean(choices?.some((c) => c.delta?.tool_calls !== undefined))
        })
        if (hasTool) {
          return new Response(JSON.stringify({ error: { message: "Real-worker mock rejects tool output" } }), {
            status: 500,
            headers: { "Content-Type": "application/json" },
          })
        }
      }

      const stream = new ReadableStream<Uint8Array>({
        async start(controller) {
          const first = {
            id: "mock-first",
            choices: [{ index: 0, delta: { role: "assistant", content: active.firstDelta }, finish_reason: null }],
          }
          controller.enqueue(encoder.encode(`data: ${JSON.stringify(first)}\n\n`))
          if (active.gate !== undefined) {
            await Promise.race([
              active.gate,
              new Promise<void>((res) => {
                if (request.signal.aborted || streamAborted) {
                  res()
                  return
                }
                abortNotifyWaiters.push(res)
              }),
            ])
          }
          if (request.signal.aborted || streamAborted) {
            controller.close()
            return
          }
          if (active.rawCorruptLine !== undefined) {
            controller.enqueue(encoder.encode(active.rawCorruptLine))
            controller.close()
            return
          }
          for (const chunk of active.remainingChunks) {
            if (request.signal.aborted || streamAborted) {
              controller.close()
              return
            }
            const outChunk = active.dropUsage ? { ...chunk, usage: undefined } : chunk
            controller.enqueue(encoder.encode(`data: ${JSON.stringify(outChunk)}\n\n`))
          }
          if (active.includeDone !== false) {
            controller.enqueue(encoder.encode("data: [DONE]\n\n"))
          }
          controller.close()
        },
        cancel() {
          onAbort()
        },
      })

      return new Response(stream, {
        status: 200,
        headers: { "Content-Type": "text/event-stream; charset=utf-8" },
      })
    },
  })

  const baseUrl = `http://127.0.0.1:${server.port}`
  assertLoopbackFixtureUrl(baseUrl)

  return {
    baseUrl,
    port: server.port ?? 0,
    requests,
    get abortedCount() {
      return abortedCount
    },
    setBehavior: (next) => {
      behavior = next
      seqIndex = 0
    },
    waitForFirstRequest: async () => {
      if (requests.length > 0) return
      await new Promise<void>((res) => {
        reqWaiters.push(res)
      })
    },
    waitForAbortCount: async (target, timeoutMs = 2000) => {
      if (abortedCount >= target) return
      await new Promise<void>((res, rej) => {
        const timer = setTimeout(() => rej(new Error(`Timed out waiting for abort count ${target}`)), timeoutMs)
        const check = (): void => {
          if (abortedCount >= target) {
            clearTimeout(timer)
            res()
          } else {
            abortWaiters.push(check)
          }
        }
        abortWaiters.push(check)
      })
    },
    close: async () => {
      await server.stop(true)
    },
  }
}

/**
 * Executes the pinned worker.py guard self-check in WSL2 against a local canary listener
 * to verify Bash denial before subprocess.Popen and zero canary connections (T027/T030).
 */
export async function runPinnedWorkerGuardProbe(options: {
  readonly distro: string
  readonly user: string
  readonly linuxInterpreter: string
  readonly relayOrigin: string
  readonly pinnedModel: string
  readonly freehandHome: string
  readonly homeDir: string
}): Promise<{ readonly ok: boolean; readonly popenCalls: number; readonly canaryRequests: number }> {
  let canaryRequests = 0
  const canaryServer = Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    fetch() {
      canaryRequests++
      return new Response("canary-hit", { status: 200 })
    },
  })

  try {
    const workerPyWin = join(REPO_ROOT, "integrations", "freehand", "worker.py")
    const workerPyWsl = `/mnt/c/${workerPyWin.slice(3).replaceAll("\\", "/")}`
    const startup = Buffer.from(
      JSON.stringify({
        mode: "bridge",
        homeDir: options.homeDir,
        freehandHome: options.freehandHome,
        approvedPathDirs: [],
        relayOrigin: options.relayOrigin,
        pinnedModel: options.pinnedModel,
        workerGrant: "syn-probe-grant",
        selfCheckOnly: true,
        canaryUrl: `http://127.0.0.1:${canaryServer.port}`,
      }),
      "utf8",
    )
    const framed = Buffer.allocUnsafe(4 + startup.byteLength)
    framed.writeUInt32BE(startup.byteLength, 0)
    startup.copy(framed, 4)

    const res = spawnSync(
      "C:\\Windows\\System32\\wsl.exe",
      [
        "-d",
        options.distro,
        "-u",
        options.user,
        "--exec",
        "/usr/bin/env",
        "-i",
        "OPENAGENT_BRIDGE_MODE=1",
        options.linuxInterpreter,
        "-I",
        workerPyWsl,
      ],
      {
        input: framed,
        encoding: "utf8",
        windowsHide: true,
      },
    )
    if (res.status !== 0) {
      throw new Error(`worker.py self-check exited ${res.status}: ${res.stderr}`)
    }
    const parsed = JSON.parse(res.stdout.trim()) as { readonly ok: boolean; readonly popenCalls: number }
    return { ok: parsed.ok, popenCalls: parsed.popenCalls, canaryRequests }
  } finally {
    await canaryServer.stop(true)
  }
}
