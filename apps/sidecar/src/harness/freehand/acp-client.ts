import type { Readable, Writable } from "node:stream"
import type { HarnessClock } from "./process-contracts.ts"
import {
  ACP_TIMEOUTS,
  FreehandAcpError,
  MAX_FRAME_BYTES,
  MAX_OPEN_SESSIONS,
  MAX_PENDING_REQUESTS,
  MAX_QUEUED_NOTIFICATIONS,
  MAX_QUEUED_NOTIFICATION_BYTES,
  MAX_QUEUED_WRITE_BYTES,
  type AcpInitializeResult,
  type AcpMethod,
  type AcpConfigureResult,
  type AcpPromptBlock,
  type AcpPromptResult,
  type AcpQueueEditResult,
  type AcpQueueWithdrawResult,
  type AcpSessionNewResult,
  type AcpSteerResult,
  type FrameDecodeCounters,
  type OrderedSessionUpdate,
  type RequestRecord,
  type SessionStateRecord,
  type ToolCallSnapshot,
  transitionRequestCompletion,
  transitionSessionPhase,
} from "./acp-contracts.ts"
import {
  isValidSessionId,
  parseInitializeResult,
  parseJsonRpcEnvelope,
  parseSessionLoadResult,
  parseSessionNewResult,
  parseSessionPromptResult,
  parseSessionUpdateNotification,
} from "./acp-schemas.ts"

interface PendingRequestEntry {
  record: RequestRecord
  readonly resolve: (value: unknown) => void
  readonly reject: (error: FreehandAcpError) => void
  readonly timer: ReturnType<typeof globalThis.setTimeout>
  readonly abortCleanup?: () => void
  readonly drainingUntilMs?: number
}

interface QueuedNotification {
  readonly sessionId: string
  readonly epoch: number
  readonly byteLength: number
  readonly update: OrderedSessionUpdate
}

interface OutboundWriteEntry {
  readonly payload: Uint8Array
  readonly payloadBytes: number
  readonly priority: boolean
  readonly resolve: () => void
  readonly reject: (error: FreehandAcpError) => void
}

export interface FreehandAcpClientOptions {
  readonly generation: string
  readonly stdin: Writable
  readonly stdout: Readable
  readonly clock?: HarnessClock
  readonly handshakeOnly?: boolean
  readonly onOutOfBandAbort?: (sessionId: string) => void
  readonly onSavedRouteVerify?: (sessionId: string, cwd: string) => Promise<void> | void
  readonly onTerminalFault?: (error: FreehandAcpError) => void
  readonly notificationHighWater?: (stats: { readonly count: number; readonly bytes: number }) => void
}

const defaultClock: HarnessClock = {
  now: () => Date.now(),
  setTimeout: (cb, ms) => globalThis.setTimeout(cb, ms),
  clearTimeout: (handle) => globalThis.clearTimeout(handle),
}

function concatSlices(slices: ReadonlyArray<Uint8Array>, totalBytes: number): Uint8Array {
  const out = new Uint8Array(totalBytes)
  let offset = 0
  for (const slice of slices) {
    out.set(slice, offset)
    offset += slice.byteLength
  }
  return out
}

export function sanitizeRpcError(code: number, _rawMessage: string): FreehandAcpError {
  if (code === -32700) return new FreehandAcpError("PARSE_ERROR", "ACP peer parse error", { code })
  if (code === -32600) return new FreehandAcpError("INVALID_FRAME", "ACP invalid request", { code })
  if (code === -32601) return new FreehandAcpError("RPC_ERROR", "ACP method not found", { code })
  if (code === -32602) return new FreehandAcpError("RPC_ERROR", "ACP invalid parameters", { code })
  if (code === -32000) return new FreehandAcpError("STATE_CONFLICT", "ACP session busy or unavailable", { code })
  if (code === -32001) return new FreehandAcpError("OVERLOAD", "ACP too many open sessions", { code })
  return new FreehandAcpError("RPC_ERROR", `ACP request failed (${code})`, { code })
}

const isPlainRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value)

const parseExtensionRecord = (value: unknown): Record<string, unknown> => {
  if (!isPlainRecord(value)) {
    throw new FreehandAcpError("RPC_ERROR", "ACP extension returned a non-object result")
  }
  return value
}

export class FreehandAcpClient {
  private readonly generation: string
  private readonly stdin: Writable
  private readonly stdout: Readable
  private readonly clock: HarnessClock
  private readonly handshakeOnly: boolean
  private readonly onOutOfBandAbort?: (sessionId: string) => void
  private readonly onSavedRouteVerify?: (sessionId: string, cwd: string) => Promise<void> | void
  private readonly onTerminalFault?: (error: FreehandAcpError) => void
  private readonly notificationHighWater?: (stats: { readonly count: number; readonly bytes: number }) => void

  private readonly utf8Decoder = new TextDecoder("utf-8", { fatal: true })
  private nextRequestId = 1
  private initialized = false
  private closed = false
  private terminalError: FreehandAcpError | null = null

  private readonly pending = new Map<number, PendingRequestEntry>()
  private readonly settledIds = new Set<number>()
  private readonly draining = new Map<number, { readonly sessionId: string; readonly timer: ReturnType<typeof globalThis.setTimeout> }>()
  private readonly sessions = new Map<string, SessionStateRecord>()
  private readonly toolSnapshots = new Map<string, Map<string, ToolCallSnapshot>>()
  private readonly listeners = new Map<string, Set<(update: OrderedSessionUpdate) => Promise<void> | void>>()

  private readonly outboundQueue: Array<OutboundWriteEntry> = []
  private queuedWriteBytes = 0
  private writing = false
  private writerStallTimer: ReturnType<typeof globalThis.setTimeout> | null = null

  private readonly notificationQueue: Array<QueuedNotification> = []
  private queuedNotificationBytes = 0
  private peakNotificationCount = 0
  private peakNotificationBytes = 0
  private notificationDraining = false
  private stdoutPaused = false
  private notificationStallTimer: ReturnType<typeof globalThis.setTimeout> | null = null

  private frameSlices: Array<Uint8Array> = []
  private frameBytes = 0

  private counters: FrameDecodeCounters = {
    invalidUtf8: 0,
    malformedJson: 0,
    invalidEnvelope: 0,
    unknownReplies: 0,
    duplicateReplies: 0,
  }

  constructor(options: FreehandAcpClientOptions) {
    this.generation = options.generation
    this.stdin = options.stdin
    this.stdout = options.stdout
    this.clock = options.clock ?? defaultClock
    this.handshakeOnly = options.handshakeOnly ?? false
    if (options.onOutOfBandAbort !== undefined) this.onOutOfBandAbort = options.onOutOfBandAbort
    if (options.onSavedRouteVerify !== undefined) this.onSavedRouteVerify = options.onSavedRouteVerify
    if (options.onTerminalFault !== undefined) this.onTerminalFault = options.onTerminalFault
    if (options.notificationHighWater !== undefined) this.notificationHighWater = options.notificationHighWater

    this.stdout.on("data", this.handleStdoutChunk)
    this.stdout.on("end", this.handleStdoutEnd)
    this.stdout.on("error", this.handleStreamError)
    this.stdin.on("error", this.handleStreamError)
  }

  get decodeCounters(): FrameDecodeCounters {
    return this.counters
  }

  get queuePeaks(): { readonly count: number; readonly bytes: number } {
    return { count: this.peakNotificationCount, bytes: this.peakNotificationBytes }
  }

  get sessionStates(): ReadonlyMap<string, SessionStateRecord> {
    return this.sessions
  }

  getToolSnapshot(sessionId: string, toolCallId: string): ToolCallSnapshot | null {
    return this.toolSnapshots.get(sessionId)?.get(toolCallId) ?? null
  }

  get isClosed(): boolean {
    return this.closed
  }

  private readonly handleStdoutChunk = (chunk: Buffer | string): void => {
    if (this.closed) return
    const buf = typeof chunk === "string" ? Buffer.from(chunk, "utf8") : new Uint8Array(chunk)
    let start = 0
    for (let i = 0; i < buf.byteLength; i++) {
      if (buf[i] === 0x0a) {
        const segment = buf.subarray(start, i)
        const total = this.frameBytes + segment.byteLength
        if (total > MAX_FRAME_BYTES) {
          this.failTerminal(new FreehandAcpError("FRAME_TOO_LARGE", `Inbound ACP frame exceeds ${MAX_FRAME_BYTES} bytes`))
          return
        }
        const frameBytes = this.frameSlices.length === 0 ? segment : concatSlices([...this.frameSlices, segment], total)
        this.frameSlices = []
        this.frameBytes = 0
        start = i + 1
        this.processFrame(frameBytes)
        if (this.closed) return
      }
    }
    if (start < buf.byteLength) {
      const tail = buf.subarray(start)
      const nextBytes = this.frameBytes + tail.byteLength
      if (nextBytes > MAX_FRAME_BYTES) {
        this.failTerminal(new FreehandAcpError("FRAME_TOO_LARGE", `Unterminated ACP frame exceeds ${MAX_FRAME_BYTES} bytes`))
        return
      }
      this.frameSlices.push(tail)
      this.frameBytes = nextBytes
    }
  }

  private readonly handleStdoutEnd = (): void => {
    if (this.closed) return
    if (this.frameBytes > 0) {
      this.failTerminal(new FreehandAcpError("DISCONNECTED", "Partial ACP frame at stdout EOF"))
      return
    }
    this.failTerminal(new FreehandAcpError("DISCONNECTED", "ACP stdout closed"))
  }

  private readonly handleStreamError = (error: unknown): void => {
    if (this.closed) return
    this.failTerminal(new FreehandAcpError("DISCONNECTED", "ACP stream transport error", { cause: error }))
  }

  private processFrame(rawBytes: Uint8Array): void {
    let text: string
    try {
      text = this.utf8Decoder.decode(rawBytes)
    } catch {
      this.counters = { ...this.counters, invalidUtf8: this.counters.invalidUtf8 + 1 }
      return
    }

    let parsed: unknown
    try {
      parsed = JSON.parse(text)
    } catch {
      this.counters = { ...this.counters, malformedJson: this.counters.malformedJson + 1 }
      return
    }

    const envelope = parseJsonRpcEnvelope(parsed)
    if (envelope === null) {
      this.counters = { ...this.counters, invalidEnvelope: this.counters.invalidEnvelope + 1 }
      return
    }

    if (envelope.kind === "unsolicited-error") {
      if (envelope.error.code === -32600) {
        this.counters = { ...this.counters, invalidEnvelope: this.counters.invalidEnvelope + 1 }
      }
      return
    }

    if (envelope.kind === "response") {
      this.handleResponse(envelope)
      return
    }

    if (envelope.method === "session/update") {
      const parsedUpdate = parseSessionUpdateNotification(envelope.params)
      if (parsedUpdate === null) {
        this.counters = { ...this.counters, invalidEnvelope: this.counters.invalidEnvelope + 1 }
        return
      }
      this.enqueueNotification(parsedUpdate.sessionId, parsedUpdate.update, rawBytes.byteLength)
    }
  }

  private handleResponse(envelope: Extract<ReturnType<typeof parseJsonRpcEnvelope>, { readonly kind: "response" }>): void {
    const drainEntry = this.draining.get(envelope.id)
    if (drainEntry !== undefined) {
      this.clock.clearTimeout(drainEntry.timer)
      this.draining.delete(envelope.id)
      this.recordSettledId(envelope.id)
      const session = this.sessions.get(drainEntry.sessionId)
      if (session !== undefined && session.phase === "draining" && session.currentPromptId === envelope.id) {
        this.sessions.set(drainEntry.sessionId, {
          ...session,
          phase: transitionSessionPhase(session.phase, "reply"),
          currentPromptId: null,
        })
      }
      return
    }

    const pending = this.pending.get(envelope.id)
    if (pending === undefined) {
      if (this.settledIds.has(envelope.id)) {
        this.counters = { ...this.counters, duplicateReplies: this.counters.duplicateReplies + 1 }
      } else {
        this.counters = { ...this.counters, unknownReplies: this.counters.unknownReplies + 1 }
      }
      return
    }
    this.pending.delete(envelope.id)
    this.recordSettledId(envelope.id)
    this.clock.clearTimeout(pending.timer)
    pending.abortCleanup?.()

    if (envelope.error !== undefined) {
      pending.record = { ...pending.record, completion: transitionRequestCompletion(pending.record.completion, "reject") }
      pending.reject(sanitizeRpcError(envelope.error.code, envelope.error.message))
      return
    }
    pending.record = { ...pending.record, completion: transitionRequestCompletion(pending.record.completion, "resolve") }
    pending.resolve(envelope.result)
  }

  private recordSettledId(id: number): void {
    this.settledIds.add(id)
    if (this.settledIds.size > 1024) {
      const oldest = this.settledIds.values().next().value
      if (oldest !== undefined) {
        this.settledIds.delete(oldest)
      }
    }
  }

  private enqueueNotification(
    sessionId: string,
    update: NonNullable<ReturnType<typeof parseSessionUpdateNotification>>["update"],
    byteLength: number,
  ): void {
    const session = this.sessions.get(sessionId)
    if (session === undefined || session.phase === "draining" || session.phase === "closed") {
      return
    }
    const nextOrdinal = session.deliveryOrdinal + 1
    this.sessions.set(sessionId, { ...session, deliveryOrdinal: nextOrdinal })

    if (update.sessionUpdate === "tool_call" || update.sessionUpdate === "tool_call_update") {
      let byTool = this.toolSnapshots.get(sessionId)
      if (byTool === undefined) {
        byTool = new Map()
        this.toolSnapshots.set(sessionId, byTool)
      }
      if (update.sessionUpdate === "tool_call") {
        byTool.set(update.toolCallId, {
          toolCallId: update.toolCallId,
          status: update.status,
          text: "",
        })
      } else {
        const cumulativeText = update.content.map((part) => part.content.text).join("")
        byTool.set(update.toolCallId, {
          toolCallId: update.toolCallId,
          status: update.status,
          text: cumulativeText,
        })
      }
    }

    const ordered: OrderedSessionUpdate = {
      sessionKey: `${this.generation}:${sessionId}`,
      epoch: session.replayEpoch,
      ordinal: nextOrdinal,
      sessionUpdate: update.sessionUpdate,
      content: "content" in update ? update.content : null,
      toolCallId: "toolCallId" in update ? update.toolCallId : null,
      snapshot: update,
    }

    this.notificationQueue.push({
      sessionId,
      epoch: session.replayEpoch,
      byteLength,
      update: ordered,
    })
    this.queuedNotificationBytes += byteLength
    if (this.notificationQueue.length > this.peakNotificationCount) {
      this.peakNotificationCount = this.notificationQueue.length
    }
    if (this.queuedNotificationBytes > this.peakNotificationBytes) {
      this.peakNotificationBytes = this.queuedNotificationBytes
    }
    this.notificationHighWater?.({ count: this.peakNotificationCount, bytes: this.peakNotificationBytes })

    if (
      this.notificationQueue.length >= MAX_QUEUED_NOTIFICATIONS ||
      this.queuedNotificationBytes >= MAX_QUEUED_NOTIFICATION_BYTES
    ) {
      if (!this.stdoutPaused) {
        this.stdoutPaused = true
        this.stdout.pause()
      }
      if (this.notificationStallTimer === null) {
        this.notificationStallTimer = this.clock.setTimeout(() => {
          this.notificationStallTimer = null
          this.failTerminal(new FreehandAcpError("OVERLOAD", "ACP notification consumer stalled beyond 4 s"))
        }, ACP_TIMEOUTS.stallMs)
      }
    }

    if (!this.notificationDraining) {
      this.notificationDraining = true
      queueMicrotask(() => {
        void this.drainNotifications()
      })
    }
  }

  private async drainNotifications(): Promise<void> {
    try {
      while (this.notificationQueue.length > 0 && !this.closed) {
        const next = this.notificationQueue[0]!
        const session = this.sessions.get(next.sessionId)
        if (session !== undefined && session.replayEpoch === next.epoch && session.phase !== "draining" && session.phase !== "closed") {
          const set = this.listeners.get(next.sessionId)
          if (set !== undefined) {
            for (const listener of [...set]) {
              if (this.closed) break
              try {
                await listener(next.update)
              } catch (error: unknown) {
                void error
              }
            }
          }
        }
        if (this.closed) break
        this.notificationQueue.shift()
        this.queuedNotificationBytes = Math.max(0, this.queuedNotificationBytes - next.byteLength)
        if (
          this.stdoutPaused &&
          this.notificationQueue.length < MAX_QUEUED_NOTIFICATIONS &&
          this.queuedNotificationBytes < MAX_QUEUED_NOTIFICATION_BYTES
        ) {
          this.stdoutPaused = false
          if (this.notificationStallTimer !== null) {
            this.clock.clearTimeout(this.notificationStallTimer)
            this.notificationStallTimer = null
          }
          this.stdout.resume()
        }
      }
    } finally {
      this.notificationDraining = false
      if (this.notificationQueue.length > 0 && !this.closed && !this.stdoutPaused) {
        this.notificationDraining = true
        queueMicrotask(() => {
          void this.drainNotifications()
        })
      }
    }
  }

  subscribeUpdates(sessionId: string, listener: (update: OrderedSessionUpdate) => Promise<void> | void): () => void {
    let set = this.listeners.get(sessionId)
    if (set === undefined) {
      set = new Set()
      this.listeners.set(sessionId, set)
    }
    set.add(listener)
    return () => {
      const current = this.listeners.get(sessionId)
      if (current !== undefined) {
        current.delete(listener)
        if (current.size === 0) {
          this.listeners.delete(sessionId)
        }
      }
    }
  }

  private allocateRequestId(): number {
    if (!Number.isSafeInteger(this.nextRequestId) || this.nextRequestId >= Number.MAX_SAFE_INTEGER) {
      throw new FreehandAcpError("OVERLOAD", "ACP request ID space exhausted")
    }
    return this.nextRequestId++
  }

  private enqueueOutbound(payload: Uint8Array, payloadBytes: number, priority: boolean): Promise<void> {
    if (this.closed) {
      return Promise.reject(this.terminalError ?? new FreehandAcpError("DISCONNECTED", "ACP client closed"))
    }
    if (!priority && this.queuedWriteBytes + payloadBytes > MAX_QUEUED_WRITE_BYTES) {
      return Promise.reject(new FreehandAcpError("QUEUE_EXCEEDED", "Outbound ACP write queue exceeds 16 MiB"))
    }
    return new Promise((resolve, reject) => {
      const entry: OutboundWriteEntry = { payload, payloadBytes, priority, resolve, reject }
      if (priority) {
        this.outboundQueue.unshift(entry)
      } else {
        this.outboundQueue.push(entry)
      }
      this.queuedWriteBytes += payloadBytes
      void this.flushOutbound()
    })
  }

  private async flushOutbound(): Promise<void> {
    if (this.writing || this.closed) return
    this.writing = true
    try {
      while (this.outboundQueue.length > 0 && !this.closed) {
        const entry = this.outboundQueue.shift()!
        this.queuedWriteBytes = Math.max(0, this.queuedWriteBytes - entry.payloadBytes)
        try {
          if (this.stdin.writableEnded || this.stdin.destroyed) {
            throw new FreehandAcpError("DISCONNECTED", "ACP stdin is already closed")
          }
          const ok = this.stdin.write(entry.payload)
          if (!ok) {
            await new Promise<void>((resolveDrain, rejectDrain) => {
              const onDrain = (): void => {
                cleanup()
                resolveDrain()
              }
              const onErr = (err: unknown): void => {
                cleanup()
                rejectDrain(new FreehandAcpError("DISCONNECTED", "ACP stdin write error", { cause: err }))
              }
              const timer = this.clock.setTimeout(() => {
                cleanup()
                rejectDrain(new FreehandAcpError("OVERLOAD", "ACP stdin writer stalled beyond 4 s"))
              }, ACP_TIMEOUTS.stallMs)
              this.writerStallTimer = timer
              const cleanup = (): void => {
                this.clock.clearTimeout(timer)
                if (this.writerStallTimer === timer) this.writerStallTimer = null
                this.stdin.off("drain", onDrain)
                this.stdin.off("error", onErr)
              }
              this.stdin.once("drain", onDrain)
              this.stdin.once("error", onErr)
            })
          }
          entry.resolve()
        } catch (error: unknown) {
          const acpErr = error instanceof FreehandAcpError
            ? error
            : new FreehandAcpError("DISCONNECTED", "Failed writing ACP frame", { cause: error })
          entry.reject(acpErr)
          if (acpErr.category === "OVERLOAD" || acpErr.category === "DISCONNECTED") {
            this.failTerminal(acpErr)
          }
        }
      }
    } finally {
      this.writing = false
    }
  }

  private sendRequest(
    method: AcpMethod,
    params: Record<string, unknown>,
    timeoutMs: number,
    sessionId: string | null,
    signal?: AbortSignal,
    onAbortSent?: () => void,
  ): Promise<{ readonly id: number; readonly result: unknown }> {
    if (this.closed) {
      return Promise.reject(this.terminalError ?? new FreehandAcpError("DISCONNECTED", "ACP client closed"))
    }
    if (signal?.aborted) {
      return Promise.reject(new FreehandAcpError("CANCELLED", `${method} aborted before dispatch`))
    }
    if (this.pending.size >= MAX_PENDING_REQUESTS) {
      return Promise.reject(new FreehandAcpError("OVERLOAD", "Too many pending ACP requests"))
    }

    const id = this.allocateRequestId()
    const bodyText = JSON.stringify({ jsonrpc: "2.0", id, method, params })
    const bodyBytes = Buffer.byteLength(bodyText, "utf8")
    if (bodyBytes > MAX_FRAME_BYTES) {
      return Promise.reject(new FreehandAcpError("FRAME_TOO_LARGE", `Outbound ${method} frame exceeds ${MAX_FRAME_BYTES} bytes`))
    }
    const framed = Buffer.from(`${bodyText}\n`, "utf8")

    return new Promise((resolve, reject) => {
      let settled = false
      const settleReject = (err: FreehandAcpError): void => {
        if (settled) return
        settled = true
        reject(err)
      }
      const settleResolve = (val: unknown): void => {
        if (settled) return
        settled = true
        resolve({ id, result: val })
      }

      const timer = this.clock.setTimeout(() => {
        this.pending.delete(id)
        abortCleanup?.()
        if (method === "session/prompt" && sessionId !== null) {
          this.triggerPromptDrain(id, sessionId)
        }
        settleReject(new FreehandAcpError("TIMEOUT", `${method} timed out after ${timeoutMs} ms`))
      }, timeoutMs)

      const onAbort = (): void => {
        if (settled) return
        this.pending.delete(id)
        this.clock.clearTimeout(timer)
        abortCleanup?.()
        if (method === "session/prompt" && sessionId !== null) {
          this.onOutOfBandAbort?.(sessionId)
          this.triggerPromptDrain(id, sessionId)
          void this.sendCancelNotification(sessionId)
        } else {
          onAbortSent?.()
        }
        settleReject(new FreehandAcpError("CANCELLED", `${method} cancelled`))
      }

      let abortCleanup: (() => void) | undefined
      if (signal !== undefined) {
        signal.addEventListener("abort", onAbort, { once: true })
        abortCleanup = () => signal.removeEventListener("abort", onAbort)
      }

      const entry: PendingRequestEntry = {
        record: {
          generation: this.generation,
          id,
          method,
          sessionId,
          deadline: this.clock.now() + timeoutMs,
          completion: "pending",
        },
        resolve: settleResolve,
        reject: settleReject,
        timer,
        ...(abortCleanup !== undefined ? { abortCleanup } : {}),
      }
      this.pending.set(id, entry)

      void this.enqueueOutbound(framed, bodyBytes, false).catch((err: unknown) => {
        if (!settled && this.pending.delete(id)) {
          this.clock.clearTimeout(timer)
          abortCleanup?.()
          settleReject(
            err instanceof FreehandAcpError
              ? err
              : new FreehandAcpError("DISCONNECTED", `Failed sending ${method}`, { cause: err }),
          )
        }
      })
    })
  }

  private triggerPromptDrain(requestId: number, sessionId: string): void {
    const existing = this.sessions.get(sessionId)
    if (existing !== undefined) {
      this.sessions.set(sessionId, {
        ...existing,
        phase: "draining",
        currentPromptId: requestId,
      })
    }
    const timer = this.clock.setTimeout(() => {
      this.draining.delete(requestId)
      this.failTerminal(new FreehandAcpError("TIMEOUT", "Cancelled prompt did not drain within 2 s"))
    }, ACP_TIMEOUTS.drainMs)
    this.draining.set(requestId, { sessionId, timer })
  }

  async initialize(timeoutMs: number, signal?: AbortSignal): Promise<AcpInitializeResult> {
    if (this.initialized) {
      throw new FreehandAcpError("STATE_CONFLICT", "ACP connection already initialized")
    }
    const { result } = await this.sendRequest(
      "initialize",
      { protocolVersion: 1, clientCapabilities: {} },
      timeoutMs,
      null,
      signal,
    )
    const parsed = parseInitializeResult(result)
    this.initialized = true
    return parsed
  }

  async sessionNew(
    params: { readonly cwd: string; readonly mcpServers?: ReadonlyArray<unknown> },
    signal?: AbortSignal,
  ): Promise<AcpSessionNewResult> {
    if (!this.initialized) {
      throw new FreehandAcpError("STATE_CONFLICT", "ACP client is not initialized")
    }
    if (this.sessions.size >= MAX_OPEN_SESSIONS) {
      throw new FreehandAcpError("OVERLOAD", "Maximum open ACP sessions (64) reached")
    }
    const { result } = await this.sendRequest(
      "session/new",
      { cwd: params.cwd, mcpServers: params.mcpServers ?? [] },
      ACP_TIMEOUTS.sessionNewMs,
      null,
      signal,
    )
    const parsed = parseSessionNewResult(result)
    this.sessions.set(parsed.sessionId, {
      generation: this.generation,
      sessionId: parsed.sessionId,
      cwd: params.cwd,
      phase: "idle",
      currentPromptId: null,
      replayEpoch: 1,
      deliveryOrdinal: 0,
    })
    return parsed
  }

  async sessionLoad(
    params: { readonly sessionId: string; readonly cwd: string; readonly mcpServers?: ReadonlyArray<unknown> },
    signal?: AbortSignal,
  ): Promise<Record<string, never>> {
    if (!this.initialized) {
      throw new FreehandAcpError("STATE_CONFLICT", "ACP client is not initialized")
    }
    if (!isValidSessionId(params.sessionId)) {
      throw new FreehandAcpError("RPC_ERROR", "Invalid sessionId format")
    }
    const existing = this.sessions.get(params.sessionId)
    if (existing !== undefined && (existing.phase === "prompting" || existing.phase === "draining")) {
      throw new FreehandAcpError("STATE_CONFLICT", "Cannot reload session while prompt is active or draining")
    }
    if (existing === undefined && this.sessions.size >= MAX_OPEN_SESSIONS) {
      throw new FreehandAcpError("OVERLOAD", "Maximum open ACP sessions (64) reached")
    }
    if (this.onSavedRouteVerify !== undefined) {
      await this.onSavedRouteVerify(params.sessionId, params.cwd)
    }

    const nextEpoch = (existing?.replayEpoch ?? 0) + 1
    this.sessions.set(params.sessionId, {
      generation: this.generation,
      sessionId: params.sessionId,
      cwd: params.cwd,
      phase: "loading",
      currentPromptId: null,
      replayEpoch: nextEpoch,
      deliveryOrdinal: 0,
    })

    try {
      const { result } = await this.sendRequest(
        "session/load",
        { sessionId: params.sessionId, cwd: params.cwd, mcpServers: params.mcpServers ?? [] },
        ACP_TIMEOUTS.sessionLoadMs,
        params.sessionId,
        signal,
      )
      const parsed = parseSessionLoadResult(result)
      const current = this.sessions.get(params.sessionId)
      if (current !== undefined && current.replayEpoch === nextEpoch) {
        this.sessions.set(params.sessionId, { ...current, phase: "idle" })
      }
      return parsed
    } catch (error: unknown) {
      const current = this.sessions.get(params.sessionId)
      if (current !== undefined && current.replayEpoch === nextEpoch) {
        this.sessions.set(params.sessionId, { ...current, phase: "closed", replayEpoch: nextEpoch + 1 })
      }
      throw error
    }
  }

  async sessionPrompt(
    params: { readonly sessionId: string; readonly prompt: ReadonlyArray<AcpPromptBlock> },
    signal?: AbortSignal,
  ): Promise<AcpPromptResult> {
    if (this.handshakeOnly) {
      throw new FreehandAcpError("MODE_VIOLATION", "session/prompt is rejected locally in handshakeOnly mode")
    }
    if (!this.initialized) {
      throw new FreehandAcpError("STATE_CONFLICT", "ACP client is not initialized")
    }
    const session = this.sessions.get(params.sessionId)
    if (session === undefined || session.phase !== "idle") {
      throw new FreehandAcpError("STATE_CONFLICT", "Session is missing or busy")
    }
    if (params.prompt.length === 0 ||
      params.prompt.every((b) => b.type === "text" && b.text.trim().length === 0)) {
      throw new FreehandAcpError("RPC_ERROR", "Prompt must contain non-blank text or an image")
    }
    if (signal?.aborted) {
      throw new FreehandAcpError("CANCELLED", "session/prompt aborted before dispatch")
    }

    this.sessions.set(params.sessionId, { ...session, phase: "prompting" })
    try {
      const { result } = await this.sendRequest(
        "session/prompt",
        { sessionId: params.sessionId, prompt: params.prompt },
        ACP_TIMEOUTS.sessionPromptMs,
        params.sessionId,
        signal,
      )
      const parsed = parseSessionPromptResult(result)
      const current = this.sessions.get(params.sessionId)
      if (current !== undefined && current.phase === "prompting") {
        this.sessions.set(params.sessionId, { ...current, phase: "idle", currentPromptId: null })
      }
      return parsed
    } catch (error: unknown) {
      const current = this.sessions.get(params.sessionId)
      if (current !== undefined && current.phase === "prompting") {
        this.sessions.set(params.sessionId, { ...current, phase: "idle", currentPromptId: null })
      }
      throw error
    }
  }

  async sessionConfigure(
    params: {
      readonly sessionId: string
      readonly reasoningEffort?: string
      readonly maxOutputTokens?: number
      readonly serviceTier?: string | null
      readonly modelOptions?: Readonly<Record<string, unknown>>
      readonly model?: string
      readonly connectionId?: string
      readonly bridgeGrant?: string
    },
    signal?: AbortSignal,
  ): Promise<AcpConfigureResult> {
    const session = this.requireExtensionSession(params.sessionId, false)
    const payload: Record<string, unknown> = { sessionId: params.sessionId }
    if (params.reasoningEffort !== undefined) payload.reasoningEffort = params.reasoningEffort
    if (params.maxOutputTokens !== undefined) payload.maxOutputTokens = params.maxOutputTokens
    if (params.serviceTier !== undefined) payload.serviceTier = params.serviceTier
    if (params.modelOptions !== undefined) payload.modelOptions = params.modelOptions
    if (params.model !== undefined) payload.model = params.model
    if (params.connectionId !== undefined) payload.connectionId = params.connectionId
    if (params.bridgeGrant !== undefined) payload.bridgeGrant = params.bridgeGrant
    const { result } = await this.sendRequest(
      "openagent/session/configure",
      payload,
      ACP_TIMEOUTS.sessionExtensionMs,
      session.sessionId,
      signal,
    )
    const record = parseExtensionRecord(result)
    if (typeof record.model !== "string" || !isPlainRecord(record.applied)) {
      throw new FreehandAcpError("RPC_ERROR", "ACP configure returned an invalid result")
    }
    return { model: record.model, applied: record.applied }
  }

  async sessionSteer(
    params: { readonly sessionId: string; readonly text: string; readonly mode?: "steer" | "queue" },
    signal?: AbortSignal,
  ): Promise<AcpSteerResult> {
    const session = this.requireExtensionSession(params.sessionId, true)
    if (params.text.trim().length === 0) {
      throw new FreehandAcpError("RPC_ERROR", "Steering text must not be blank")
    }
    const mode = params.mode ?? "steer"
    const { result } = await this.sendRequest(
      "openagent/session/steer",
      { sessionId: session.sessionId, text: params.text, mode },
      ACP_TIMEOUTS.sessionExtensionMs,
      session.sessionId,
      signal,
    )
    const record = parseExtensionRecord(result)
    const status = record.status
    if ((status !== "started" && status !== "queued") || record.mode !== mode) {
      throw new FreehandAcpError("RPC_ERROR", "ACP steer returned an invalid result")
    }
    const queueId = record.queueId
    if (queueId !== undefined && queueId !== null && typeof queueId !== "string") {
      throw new FreehandAcpError("RPC_ERROR", "ACP steer returned an invalid queueId")
    }
    return {
      status,
      mode,
      ...(typeof queueId === "string" && queueId.length > 0 ? { queueId } : {}),
    }
  }

  async sessionQueueWithdraw(
    params: { readonly sessionId: string; readonly queueId?: string; readonly text?: string },
    signal?: AbortSignal,
  ): Promise<AcpQueueWithdrawResult> {
    const session = this.requireExtensionSession(params.sessionId, true)
    if (params.queueId === undefined && params.text === undefined) {
      throw new FreehandAcpError("RPC_ERROR", "Withdraw requires a queueId or text")
    }
    const payload: Record<string, unknown> = { sessionId: session.sessionId }
    if (params.queueId !== undefined) payload.queueId = params.queueId
    if (params.text !== undefined) payload.text = params.text
    const { result } = await this.sendRequest(
      "openagent/session/queue_withdraw",
      payload,
      ACP_TIMEOUTS.sessionExtensionMs,
      session.sessionId,
      signal,
    )
    const record = parseExtensionRecord(result)
    if (record.withdrawn !== true) {
      throw new FreehandAcpError("RPC_ERROR", "ACP queue withdraw returned an invalid result")
    }
    return { withdrawn: true }
  }

  async sessionQueueEdit(
    params: {
      readonly sessionId: string
      readonly queueId: string
      readonly text: string
      readonly mode?: "steer" | "queue"
    },
    signal?: AbortSignal,
  ): Promise<AcpQueueEditResult> {
    const session = this.requireExtensionSession(params.sessionId, true)
    if (params.queueId.length === 0 || params.text.trim().length === 0) {
      throw new FreehandAcpError("RPC_ERROR", "Queue edit requires a queueId and non-blank text")
    }
    const payload: Record<string, unknown> = {
      sessionId: session.sessionId,
      queueId: params.queueId,
      text: params.text,
    }
    if (params.mode !== undefined) payload.mode = params.mode
    const { result } = await this.sendRequest(
      "openagent/session/queue_edit",
      payload,
      ACP_TIMEOUTS.sessionExtensionMs,
      session.sessionId,
      signal,
    )
    const record = parseExtensionRecord(result)
    if (record.status !== "queued" || (record.queueId !== null && typeof record.queueId !== "string")) {
      throw new FreehandAcpError("RPC_ERROR", "ACP queue edit returned an invalid result")
    }
    return { status: "queued", queueId: record.queueId as string | null }
  }

  private requireExtensionSession(
    sessionId: string,
    requirePrompting: boolean,
  ): { readonly sessionId: string } {
    if (this.handshakeOnly) {
      throw new FreehandAcpError("MODE_VIOLATION", "Session extensions are rejected locally in handshakeOnly mode")
    }
    if (!this.initialized) {
      throw new FreehandAcpError("STATE_CONFLICT", "ACP client is not initialized")
    }
    const session = this.sessions.get(sessionId)
    if (session === undefined) {
      throw new FreehandAcpError("STATE_CONFLICT", "Session is missing")
    }
    if (requirePrompting && session.phase !== "prompting") {
      throw new FreehandAcpError("STATE_CONFLICT", "Session has no active turn")
    }
    return session
  }

  async sessionCancel(sessionId: string): Promise<void> {
    if (!isValidSessionId(sessionId)) {
      throw new FreehandAcpError("RPC_ERROR", "Invalid sessionId")
    }
    this.onOutOfBandAbort?.(sessionId)
    for (const [reqId, entry] of this.pending.entries()) {
      if (entry.record.method === "session/prompt" && entry.record.sessionId === sessionId) {
        this.pending.delete(reqId)
        this.clock.clearTimeout(entry.timer)
        entry.abortCleanup?.()
        this.triggerPromptDrain(reqId, sessionId)
        entry.reject(new FreehandAcpError("CANCELLED", "session/prompt cancelled via sessionCancel"))
      }
    }
    await this.sendCancelNotification(sessionId)
  }

  private async sendCancelNotification(sessionId: string): Promise<void> {
    if (this.closed) return
    const text = JSON.stringify({ jsonrpc: "2.0", method: "session/cancel", params: { sessionId } })
    const bytes = Buffer.byteLength(text, "utf8")
    const framed = Buffer.from(`${text}\n`, "utf8")
    try {
      await this.enqueueOutbound(framed, bytes, true)
    } catch (error: unknown) {
      void error
    }
  }

  private failTerminal(error: FreehandAcpError): void {
    if (this.closed) return
    this.closed = true
    this.terminalError = error
    this.stdout.off("data", this.handleStdoutChunk)
    this.stdout.off("end", this.handleStdoutEnd)
    this.stdout.off("error", this.handleStreamError)
    this.stdin.off("error", this.handleStreamError)

    if (this.notificationStallTimer !== null) {
      this.clock.clearTimeout(this.notificationStallTimer)
      this.notificationStallTimer = null
    }
    if (this.writerStallTimer !== null) {
      this.clock.clearTimeout(this.writerStallTimer)
      this.writerStallTimer = null
    }
    for (const entry of this.pending.values()) {
      this.clock.clearTimeout(entry.timer)
      entry.abortCleanup?.()
      entry.reject(error)
    }
    this.pending.clear()
    for (const drain of this.draining.values()) {
      this.clock.clearTimeout(drain.timer)
    }
    this.draining.clear()
    while (this.outboundQueue.length > 0) {
      const queued = this.outboundQueue.shift()!
      queued.reject(error)
    }
    this.queuedWriteBytes = 0
    this.notificationQueue.length = 0
    this.queuedNotificationBytes = 0

    for (const [sid, session] of this.sessions.entries()) {
      this.sessions.set(sid, { ...session, phase: "closed", currentPromptId: null })
    }
    this.onTerminalFault?.(error)
  }

  dispose(): void {
    this.failTerminal(new FreehandAcpError("DISCONNECTED", "ACP client disposed"))
    this.listeners.clear()
  }
}
