import { EventEmitter } from "node:events"
import { PassThrough } from "node:stream"
import { DeterministicClock, type HarnessClock } from "./freehand.ts"

export type FakeWorkerScenario =
  | { readonly kind: "healthy"; readonly version?: string; readonly name?: string; readonly protocolVersion?: number; readonly loadSession?: boolean }
  | { readonly kind: "malformed-identity"; readonly payload: string }
  | { readonly kind: "silent-startup" }
  | { readonly kind: "early-exit"; readonly code: number; readonly stderrText?: string }
  | { readonly kind: "diagnostic-flood"; readonly totalBytes: number; readonly splitSecrets?: ReadonlyArray<string> }
  | { readonly kind: "ignore-eof"; readonly killDelayMs?: number }
  | { readonly kind: "missing-bridge-mode-guard" }

export interface FakeChildHandles {
  readonly pid: number
  readonly birthTime: string
  readonly wslBootId: string
  readonly processGroup: number
  readonly stdin: PassThrough
  readonly stdout: PassThrough
  readonly stderr: PassThrough
  readonly exitPromise: Promise<{ readonly code: number | null; readonly signal: string | null }>
  readonly killedSignals: Array<{ readonly method: "eof" | "wsl-pg" | "taskkill"; readonly pid: number }>
  readonly receivedStartupRecords: Array<Record<string, unknown>>
  readonly receivedRpcFrames: Array<Record<string, unknown>>
  readonly envSnapshot: Readonly<Record<string, string | undefined>>
  readonly argvSnapshot: ReadonlyArray<string>
  forceTerminate: (method: "wsl-pg" | "taskkill") => void
}

export interface FakeWorkerOptions {
  readonly pid?: number
  readonly birthTime?: string
  readonly wslBootId?: string
  readonly processGroup?: number
  readonly scenario: FakeWorkerScenario
  readonly clock?: HarnessClock
  readonly requireStartupRecord?: boolean
}

function readStartupRecord(
  chunk: Buffer,
  state: { buffer: Buffer; startupParsed: boolean },
): { readonly record?: Record<string, unknown>; readonly remainder: Buffer } {
  if (state.startupParsed) {
    return { remainder: chunk }
  }
  state.buffer = Buffer.concat([state.buffer, chunk])
  if (state.buffer.length < 4) {
    return { remainder: Buffer.alloc(0) }
  }
  const len = state.buffer.readUInt32BE(0)
  if (len > 4096) {
    throw new Error(`Startup record exceeds 4096 bytes: ${len}`)
  }
  if (state.buffer.length < 4 + len) {
    return { remainder: Buffer.alloc(0) }
  }
  const jsonBytes = state.buffer.subarray(4, 4 + len)
  const remainder = state.buffer.subarray(4 + len)
  state.startupParsed = true
  state.buffer = Buffer.alloc(0)
  const parsed = JSON.parse(jsonBytes.toString("utf8")) as Record<string, unknown>
  return { record: parsed, remainder }
}

/**
 * Controllable child peer simulating Freehand worker stdio, startup record consumption,
 * stderr floods, split secrets, early exits, and EOF-ignoring shutdown resistance.
 */
export function createControllableFakeWorker(
  argv: ReadonlyArray<string>,
  env: Readonly<Record<string, string | undefined>>,
  options: FakeWorkerOptions,
): FakeChildHandles {
  const stdin = new PassThrough()
  const stdout = new PassThrough()
  const stderr = new PassThrough()
  const emitter = new EventEmitter()
  const pid = options.pid ?? 42001
  const birthTime = options.birthTime ?? "2026-12-14T10:00:00.000Z"
  const wslBootId = options.wslBootId ?? "boot-id-0001"
  const processGroup = options.processGroup ?? pid
  const killedSignals: Array<{ readonly method: "eof" | "wsl-pg" | "taskkill"; readonly pid: number }> = []
  const receivedStartupRecords: Array<Record<string, unknown>> = []
  const receivedRpcFrames: Array<Record<string, unknown>> = []
  const requireStartup = options.requireStartupRecord ?? true

  let settled = false
  let resolveExit!: (res: { readonly code: number | null; readonly signal: string | null }) => void
  const exitPromise = new Promise<{ readonly code: number | null; readonly signal: string | null }>((resolve) => {
    resolveExit = resolve
  })

  const finishProcess = (code: number | null, signal: string | null): void => {
    if (settled) return
    settled = true
    stdin.destroy()
    stdout.end()
    stderr.end()
    emitter.emit("exit", code, signal)
    resolveExit({ code, signal })
  }

  const scenario = options.scenario
  if (scenario.kind === "early-exit") {
    queueMicrotask(() => {
      if (scenario.stderrText) {
        stderr.write(scenario.stderrText)
      }
      finishProcess(scenario.code, null)
    })
  } else if (scenario.kind === "diagnostic-flood") {
    queueMicrotask(() => {
      const secrets = scenario.splitSecrets ?? []
      for (const secret of secrets) {
        const mid = Math.max(1, Math.floor(secret.length / 2))
        stderr.write(secret.slice(0, mid))
        stderr.write(`${secret.slice(mid)}\n`)
      }
      const chunk = "diagnostic-noise-line-0123456789abcdef\n"
      let written = 0
      while (written < scenario.totalBytes) {
        stderr.write(chunk)
        written += chunk.length
      }
    })
  }

  const startupState = { buffer: Buffer.alloc(0), startupParsed: !requireStartup }
  let lineBuf = ""

  stdin.on("data", (chunk: Buffer | string) => {
    const buf = typeof chunk === "string" ? Buffer.from(chunk, "utf8") : chunk
    let dataRemainder = buf
    if (!startupState.startupParsed) {
      try {
        const res = readStartupRecord(buf, startupState)
        if (res.record !== undefined) {
          receivedStartupRecords.push(res.record)
          if (env.OPENAGENT_BRIDGE_MODE !== "1") {
            stderr.write("Missing OPENAGENT_BRIDGE_MODE=1\n")
            finishProcess(78, null)
            return
          }
          if (scenario.kind === "missing-bridge-mode-guard") {
            stderr.write("Guard check failed: missing tool_bash guard\n")
            finishProcess(79, null)
            return
          }
        }
        dataRemainder = res.remainder
      } catch (error: unknown) {
        stderr.write(`Invalid startup record: ${error instanceof Error ? error.message : String(error)}\n`)
        finishProcess(2, null)
        return
      }
    }
    if (dataRemainder.length === 0) return

    lineBuf += dataRemainder.toString("utf8")
    let nl = lineBuf.indexOf("\n")
    while (nl >= 0) {
      const rawLine = lineBuf.slice(0, nl)
      lineBuf = lineBuf.slice(nl + 1)
      nl = lineBuf.indexOf("\n")
      if (rawLine.trim().length === 0) continue

      let msg: Record<string, unknown>
      try {
        msg = JSON.parse(rawLine) as Record<string, unknown>
      } catch {
        stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: null, error: { code: -32700, message: "Parse error" } })}\n`)
        continue
      }
      receivedRpcFrames.push(msg)

      if (scenario.kind === "silent-startup") {
        continue
      }

      if (msg.method === "initialize") {
        if (scenario.kind === "malformed-identity") {
          stdout.write(`${scenario.payload}\n`)
          continue
        }
        const protocolVersion = scenario.kind === "healthy" ? (scenario.protocolVersion ?? 1) : 1
        const name = scenario.kind === "healthy" ? (scenario.name ?? "freehand") : "freehand"
        const version = scenario.kind === "healthy" ? (scenario.version ?? "0.1.5") : "0.1.5"
        const loadSession = scenario.kind === "healthy" ? (scenario.loadSession ?? true) : true
        stdout.write(
          `${JSON.stringify({
            jsonrpc: "2.0",
            id: msg.id,
            result: {
              protocolVersion,
              agentInfo: { name, version },
              agentCapabilities: { loadSession },
              authMethods: [],
            },
          })}\n`,
        )
      } else if (msg.method === "session/new") {
        stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: msg.id, result: { sessionId: "fake-session-1" } })}\n`)
      } else if (msg.method === "session/load") {
        stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: msg.id, result: {} })}\n`)
      } else if (msg.method === "session/prompt") {
        stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: msg.id, result: { stopReason: "end_turn" } })}\n`)
      }
    }
  })

  stdin.on("end", () => {
    killedSignals.push({ method: "eof", pid })
    if (scenario.kind === "ignore-eof") {
      // Intentionally ignore stdin EOF so supervisor must escalate to forced kill
      return
    }
    if (!settled) {
      finishProcess(0, null)
    }
  })

  const forceTerminate = (method: "wsl-pg" | "taskkill"): void => {
    killedSignals.push({ method, pid })
    if (options.clock instanceof DeterministicClock) {
      finishProcess(null, "SIGKILL")
    } else {
      queueMicrotask(() => finishProcess(null, "SIGKILL"))
    }
  }

  return {
    pid,
    birthTime,
    wslBootId,
    processGroup,
    stdin,
    stdout,
    stderr,
    exitPromise,
    killedSignals,
    receivedStartupRecords,
    receivedRpcFrames,
    envSnapshot: { ...env },
    argvSnapshot: [...argv],
    forceTerminate,
  }
}
