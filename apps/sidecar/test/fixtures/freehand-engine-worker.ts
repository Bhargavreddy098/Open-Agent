import { EventEmitter } from "node:events"
import { PassThrough } from "node:stream"

export interface EngineFakeWorkerControl {
  readonly promptId: number | string
  readonly sessionId: string
  readonly prompt: ReadonlyArray<Record<string, unknown>>
  readonly startupRecord: Record<string, unknown>
  readonly signal: AbortSignal
  sendUpdate(update: Record<string, unknown>): void
  replyPrompt(result: Record<string, unknown>): void
}

export interface EngineFakeWorkerOptions {
  readonly pid: number
  readonly sessionId?: string
  readonly onPrompt: (control: EngineFakeWorkerControl) => Promise<void> | void
  readonly onInitialize?: () => void
}

export interface EngineFakeWorker {
  readonly process: {
    readonly pid: number
    readonly birthTime: string
    readonly wslBootId: string | null
    readonly processGroup: number | null
    readonly stdin: PassThrough
    readonly stdout: PassThrough
    readonly stderr: PassThrough
    readonly exitPromise: Promise<{ readonly code: number | null; readonly signal: string | null }>
  }
  readonly startupRecord: () => Record<string, unknown> | undefined
  readonly receivedFrames: ReadonlyArray<Record<string, unknown>>
  readonly receivedCancels: ReadonlyArray<string>
  readonly exitCode: () => Promise<{ readonly code: number | null; readonly signal: string | null }>
}

/**
 * Scripted Freehand ACP peer for adapter tests: consumes the private startup
 * record, answers initialize/session/new/session/load, and delegates each
 * session/prompt to the test script while exposing session/cancel to it.
 */
export function createEngineFakeWorker(options: EngineFakeWorkerOptions): EngineFakeWorker {
  const stdin = new PassThrough()
  const stdout = new PassThrough()
  const stderr = new PassThrough()
  const emitter = new EventEmitter()
  const sessionId = options.sessionId ?? "freehand-session-1"
  const pid = options.pid
  const birthTime = "2026-12-14T10:00:01.000Z"
  const wslBootId = "boot-id-0001"
  const processGroup = pid

  const receivedFrames: Array<Record<string, unknown>> = []
  const receivedCancels: Array<string> = []
  const promptAborts = new Map<string, AbortController>()
  let startupRecord: Record<string, unknown> | undefined
  let settled = false
  let resolveExit!: (result: { readonly code: number | null; readonly signal: string | null }) => void
  const exitPromise = new Promise<{ readonly code: number | null; readonly signal: string | null }>((resolve) => {
    resolveExit = resolve
  })

  const finish = (code: number | null): void => {
    if (settled) return
    settled = true
    stdin.destroy()
    stdout.end()
    stderr.end()
    emitter.emit("exit", code, null)
    resolveExit({ code, signal: null })
  }

  const send = (frame: Record<string, unknown>): void => {
    if (settled || stdout.destroyed) return
    stdout.write(`${JSON.stringify(frame)}\n`)
  }

  const sendUpdate = (targetSessionId: string, update: Record<string, unknown>): void => {
    send({
      jsonrpc: "2.0",
      method: "session/update",
      params: { sessionId: targetSessionId, update },
    })
  }

  let startupBuffer = Buffer.alloc(0)
  let startupParsed = false
  let lineBuffer = ""

  const handleFrame = (msg: Record<string, unknown>): void => {
    receivedFrames.push(msg)
    const method = msg.method
    const id = msg.id
    const params = (msg.params ?? {}) as Record<string, unknown>

    if (method === "initialize") {
      options.onInitialize?.()
      send({
        jsonrpc: "2.0",
        id,
        result: {
          protocolVersion: 1,
          agentInfo: { name: "freehand", version: "0.1.5" },
          agentCapabilities: { loadSession: true },
          authMethods: [],
        },
      })
      return
    }
    if (method === "session/new") {
      send({ jsonrpc: "2.0", id, result: { sessionId } })
      return
    }
    if (method === "session/load") {
      send({ jsonrpc: "2.0", id, result: {} })
      return
    }
    if (method === "openagent/session/configure") {
      send({
        jsonrpc: "2.0",
        id,
        result: {
          model: typeof params.model === "string" ? params.model : "",
          applied: {
            ...(typeof params.model === "string" ? { model: params.model } : {}),
            ...(typeof params.reasoningEffort === "string" ? { reasoningEffort: params.reasoningEffort } : {}),
          },
        },
      })
      return
    }
    if (method === "openagent/session/steer") {
      send({
        jsonrpc: "2.0",
        id,
        result: {
          status: "queued",
          mode: typeof params.mode === "string" ? params.mode : "steer",
          queueId: "acp-q-1",
        },
      })
      return
    }
    if (method === "openagent/session/queue_edit") {
      send({
        jsonrpc: "2.0",
        id,
        result: {
          status: "queued",
          queueId: typeof params.queueId === "string" ? params.queueId : null,
        },
      })
      return
    }
    if (method === "openagent/session/queue_withdraw") {
      send({ jsonrpc: "2.0", id, result: { withdrawn: true } })
      return
    }
    if (method === "session/cancel") {
      const target = typeof params.sessionId === "string" ? params.sessionId : ""
      receivedCancels.push(target)
      promptAborts.get(target)?.abort()
      return
    }
    if (method === "session/prompt") {
      const target = typeof params.sessionId === "string" ? params.sessionId : ""
      const prompt = Array.isArray(params.prompt)
        ? (params.prompt as ReadonlyArray<Record<string, unknown>>)
        : []
      const abortController = new AbortController()
      promptAborts.set(target, abortController)
      const control: EngineFakeWorkerControl = {
        promptId: id as number | string,
        sessionId: target,
        prompt,
        startupRecord: startupRecord ?? {},
        signal: abortController.signal,
        sendUpdate: (update) => {
          sendUpdate(target, update)
        },
        replyPrompt: (result) => {
          send({ jsonrpc: "2.0", id, result })
        },
      }
      void Promise.resolve(options.onPrompt(control)).catch(() => {
        finish(1)
      })
    }
  }

  stdin.on("data", (chunk: Buffer | string) => {
    let data = typeof chunk === "string" ? Buffer.from(chunk, "utf8") : chunk
    if (!startupParsed) {
      startupBuffer = Buffer.concat([startupBuffer, data])
      if (startupBuffer.byteLength < 4) return
      const length = startupBuffer.readUInt32BE(0)
      if (startupBuffer.byteLength < 4 + length) return
      startupRecord = JSON.parse(
        startupBuffer.subarray(4, 4 + length).toString("utf8"),
      ) as Record<string, unknown>
      startupParsed = true
      data = startupBuffer.subarray(4 + length)
      startupBuffer = Buffer.alloc(0)
    }
    lineBuffer += data.toString("utf8")
    let nl = lineBuffer.indexOf("\n")
    while (nl >= 0) {
      const line = lineBuffer.slice(0, nl)
      lineBuffer = lineBuffer.slice(nl + 1)
      nl = lineBuffer.indexOf("\n")
      if (line.trim().length === 0) continue
      try {
        handleFrame(JSON.parse(line) as Record<string, unknown>)
      } catch {
        send({ jsonrpc: "2.0", id: null, error: { code: -32700, message: "Parse error" } })
      }
    }
  })

  stdin.on("end", () => {
    finish(0)
  })
  stdin.on("error", () => {
    finish(0)
  })

  return {
    process: {
      pid,
      birthTime,
      wslBootId,
      processGroup,
      stdin,
      stdout,
      stderr,
      exitPromise,
    },
    startupRecord: () => startupRecord,
    receivedFrames,
    receivedCancels,
    exitCode: () => exitPromise,
  }
}
