import {
  Message,
  type AIClient,
  type AssistantContentPart,
  type AssistantMessage,
  type MediaAsset,
  type ModelRecord,
  type StreamEvent,
  type ToolResultPart,
  type Usage,
} from "@openagent/ai"
import {
  AgentToolRegistry,
  createAbortError,
  validateAndExecuteToolCall,
} from "./tools.ts"
import {
  isAgentRunTerminalStatus,
  resolveAgentRuntimeLimits,
  type AgentRunActiveStatus,
  type AgentRunCancelResponse,
  type AgentRunFinishEvent,
  type AgentRunStartEvent,
  type AgentRunTerminalStatus,
  type AgentRuntimeLimits,
  type AgentToolResultEvent,
  type AgentTurnFinishEvent,
  type AgentTurnStartEvent,
} from "./types.ts"
import type { LifecycleStore } from "../sessions/store.ts"
import { SidecarRequestError } from "../http/errors.ts"
import { formatSseFrame, normalizeSseError, type SidecarSseError } from "../http/sse.ts"

const MAX_TERMINAL_STATUS_CACHE = 256

interface ActiveAgentRun {
  readonly runId: string
  status: AgentRunActiveStatus
  readonly abortController: AbortController
  abortCause?: "cancelled" | "timeout" | "disconnect"
  readonly completionPromise: Promise<void>
}

export interface AgentRunManagerOptions {
  readonly client: AIClient
  readonly toolRegistry: AgentToolRegistry
  readonly limits?: Partial<AgentRuntimeLimits>
  readonly lifecycle?: LifecycleStore
}

export interface StartAgentRunOptions {
  readonly sessionId?: string
  readonly model: ModelRecord<"language", Record<string, unknown>>
  readonly messages: ReadonlyArray<Message>
  readonly system?: string
  readonly maxTurns?: number
  readonly maxDurationMs?: number
  readonly tools?: ReadonlyArray<string>
  readonly requestSignal: AbortSignal
}

const sumOptionalNumbers = (a: number | undefined, b: number | undefined): number | undefined => {
  if (a === undefined && b === undefined) {
    return undefined
  }
  return (a ?? 0) + (b ?? 0)
}

const mergeUsage = (acc: Usage | undefined, next: Usage | undefined): Usage | undefined => {
  if (next === undefined) {
    return acc
  }
  if (acc === undefined) {
    return next
  }
  const inputTokens = sumOptionalNumbers(acc.inputTokens, next.inputTokens)
  const outputTokens = sumOptionalNumbers(acc.outputTokens, next.outputTokens)
  const totalTokens = sumOptionalNumbers(acc.totalTokens, next.totalTokens)
  const reasoningTokens = sumOptionalNumbers(acc.reasoningTokens, next.reasoningTokens)
  const cacheReadInputTokens = sumOptionalNumbers(
    acc.cacheReadInputTokens,
    next.cacheReadInputTokens,
  )
  const cacheWriteInputTokens = sumOptionalNumbers(
    acc.cacheWriteInputTokens,
    next.cacheWriteInputTokens,
  )
  const contextTokens = next.contextTokens ?? acc.contextTokens
  return {
    ...(inputTokens !== undefined ? { inputTokens } : {}),
    ...(outputTokens !== undefined ? { outputTokens } : {}),
    ...(totalTokens !== undefined ? { totalTokens } : {}),
    ...(reasoningTokens !== undefined ? { reasoningTokens } : {}),
    ...(cacheReadInputTokens !== undefined ? { cacheReadInputTokens } : {}),
    ...(cacheWriteInputTokens !== undefined ? { cacheWriteInputTokens } : {}),
    ...(contextTokens !== undefined ? { contextTokens } : {}),
  }
}

const reconstructAssistantMessage = (parts: {
  readonly reasoningOrder: ReadonlyArray<string>
  readonly reasoningBuffers: ReadonlyMap<string, string>
  readonly textOrder: ReadonlyArray<string>
  readonly textBuffers: ReadonlyMap<string, string>
  readonly mediaAssets: ReadonlyArray<MediaAsset>
  readonly toolCalls: ReadonlyArray<Extract<StreamEvent, { readonly type: "tool-call" }>>
}): AssistantMessage => {
  const content: Array<AssistantContentPart> = []
  for (const id of parts.reasoningOrder) {
    const text = parts.reasoningBuffers.get(id) ?? ""
    if (text.length > 0) {
      content.push({ type: "reasoning", text })
    }
  }
  for (const id of parts.textOrder) {
    const text = parts.textBuffers.get(id) ?? ""
    if (text.length > 0) {
      content.push({ type: "text", text })
    }
  }
  for (const asset of parts.mediaAssets) {
    content.push({ type: "media", media: asset, mediaType: asset.mediaType })
  }
  for (const tc of parts.toolCalls) {
    content.push({
      type: "tool-call",
      id: tc.id,
      name: tc.name,
      input: tc.input,
      ...(tc.providerExecuted !== undefined ? { providerExecuted: tc.providerExecuted } : {}),
    })
  }
  return Message.assistant(content)
}

/**
 * Sidecar-owned Core Agent Runtime coordinating observe-reason-act loops over client.stream().
 */
export class AgentRunManager {
  private readonly client: AIClient
  readonly toolRegistry: AgentToolRegistry
  readonly limits: AgentRuntimeLimits
  private readonly activeRuns = new Map<string, ActiveAgentRun>()
  private readonly terminalStatuses = new Map<string, AgentRunTerminalStatus>()

  private readonly lifecycle: LifecycleStore | undefined

  constructor(options: AgentRunManagerOptions) {
    this.lifecycle = options.lifecycle
    this.client = options.client
    this.toolRegistry = options.toolRegistry
    this.limits = resolveAgentRuntimeLimits(options.limits)
  }

  get activeRunCount(): number {
    return this.activeRuns.size
  }

  getRunStatus(runId: string): AgentRunActiveStatus | AgentRunTerminalStatus | undefined {
    return this.activeRuns.get(runId)?.status ?? this.terminalStatuses.get(runId)
  }

  private recordTerminalStatus(runId: string, status: AgentRunTerminalStatus): void {
    if (this.terminalStatuses.has(runId)) {
      this.terminalStatuses.delete(runId)
    }
    this.terminalStatuses.set(runId, status)
    while (this.terminalStatuses.size > MAX_TERMINAL_STATUS_CACHE) {
      const oldestKey = this.terminalStatuses.keys().next().value
      if (oldestKey === undefined) {
        break
      }
      this.terminalStatuses.delete(oldestKey)
    }
  }

  private finalizeRun(runId: string, status: AgentRunTerminalStatus): void {
    this.activeRuns.delete(runId)
    this.recordTerminalStatus(runId, status)
  }

  private triggerAbort(
    activeRun: ActiveAgentRun,
    cause: "cancelled" | "timeout" | "disconnect",
  ): void {
    if (activeRun.abortCause === undefined) {
      activeRun.abortCause = cause
    }
    try {
      if (activeRun.abortCause === "cancelled" && activeRun.status !== "cancelling" &&
        !isAgentRunTerminalStatus(activeRun.status)) {
        this.lifecycle?.transition(activeRun.runId, "cancelling")
        activeRun.status = "cancelling"
      }
    } finally {
      if (!activeRun.abortController.signal.aborted) {
        activeRun.abortController.abort(createAbortError(`Agent run ${cause}`))
      }
    }
  }

  startRun(options: StartAgentRunOptions): {
    readonly runId: string
    readonly stream: ReadableStream<Uint8Array>
  } {
    const runId = crypto.randomUUID()
    const effectiveMaxTurns = Math.min(
      Math.max(1, options.maxTurns ?? this.limits.defaultMaxTurns),
      this.limits.maxAllowedTurns,
    )
    const effectiveMaxDurationMs = Math.min(
      Math.max(1, options.maxDurationMs ?? this.limits.defaultMaxDurationMs),
      this.limits.maxAllowedDurationMs,
    )
    const toolDefinitions = this.toolRegistry.toToolDefinitions(options.tools)
    const allowedToolNames = new Set(toolDefinitions.map((tool) => tool.name))
    const executedToolCallIds = new Set<string>()

    const abortController = new AbortController()
    let resolveCompletion!: () => void
    const completionPromise = new Promise<void>((resolve) => {
      resolveCompletion = resolve
    })

    const activeRun: ActiveAgentRun = {
      runId,
      status: "queued",
      abortController,
      completionPromise,
    }

    const lifecycle = this.lifecycle
    if (lifecycle) {
      const sessionId = options.sessionId ?? lifecycle.createSession("local").id
      const session = lifecycle.session(sessionId)
      if (!session) throw new SidecarRequestError(404, "SESSION_NOT_FOUND", "Session not found")
      if (session.state !== "active" && session.state !== "starting") {
        throw new SidecarRequestError(409, "SESSION_INACTIVE", "Session is not active")
      }
      if (session.state === "starting") lifecycle.transitionSession(sessionId, "active")
      const parameters = {
        model: options.model.id, provider: options.model.provider,
        maxTurns: effectiveMaxTurns, maxDurationMs: effectiveMaxDurationMs,
        tools: [...allowedToolNames],
      }
      lifecycle.createRun(sessionId, runId, parameters, options.messages
        .filter(message => message.role === "user" || message.role === "assistant")
        .map(message => ({ role: message.role, content: Message.text(message) })))
      lifecycle.transition(runId, "queued")
    }
    this.activeRuns.set(runId, activeRun)

    let streamClosed = false
    let durationTimer: ReturnType<typeof setTimeout> | undefined
    let onRequestAbort: (() => void) | undefined

    const cleanupResources = (): void => {
      if (durationTimer !== undefined) {
        clearTimeout(durationTimer)
        durationTimer = undefined
      }
      if (onRequestAbort !== undefined) {
        options.requestSignal.removeEventListener("abort", onRequestAbort)
        onRequestAbort = undefined
      }
    }

    onRequestAbort = (): void => {
      this.triggerAbort(activeRun, "disconnect")
    }
    if (options.requestSignal.aborted) {
      this.triggerAbort(activeRun, "disconnect")
    } else {
      options.requestSignal.addEventListener("abort", onRequestAbort, { once: true })
    }

    durationTimer = setTimeout(() => {
      this.triggerAbort(activeRun, "timeout")
    }, effectiveMaxDurationMs)

    const stream = new ReadableStream<Uint8Array>({
      start: async (controller): Promise<void> => {
        const safeEnqueue = (eventName: string, data: unknown): void => {
          if (streamClosed || options.requestSignal.aborted) {
            return
          }
          try {
            controller.enqueue(formatSseFrame(eventName, data))
          } catch (enqueueError: unknown) {
            void enqueueError
          }
        }

        const startedAt = Date.now()
        let currentTurn = 0
        let lastFinish: AgentTurnFinishEvent["finish"] | undefined
        let lastMessage: AssistantMessage | undefined
        let totalUsage: Usage | undefined
        let terminalStatus: AgentRunTerminalStatus | undefined
        let terminalError: SidecarSseError | undefined

        try {
          const runStartEvent: AgentRunStartEvent = {
            type: "run-start",
            runId,
            status: "running_model",
            maxTurns: effectiveMaxTurns,
            maxDurationMs: effectiveMaxDurationMs,
            startedAt,
            tools: toolDefinitions.map((tool) => tool.name),
          }
          safeEnqueue("run-start", runStartEvent)

          const conversationMessages: Array<Message> = [...options.messages]

          while (terminalStatus === undefined) {
            if (abortController.signal.aborted) {
              break
            }

            currentTurn += 1
            lifecycle?.transition(runId, "running_model")
            activeRun.status = "running_model"
            const turnStartEvent: AgentTurnStartEvent = {
              type: "turn-start",
              runId,
              turn: currentTurn,
            }
            safeEnqueue("turn-start", turnStartEvent)

            const textBuffers = new Map<string, string>()
            const textOrder: Array<string> = []
            const reasoningBuffers = new Map<string, string>()
            const reasoningOrder: Array<string> = []
            const mediaAssets: Array<MediaAsset> = []
            const streamedToolCalls: Array<Extract<StreamEvent, { readonly type: "tool-call" }>> = []

            let turnFinish: AgentTurnFinishEvent["finish"] | undefined
            let turnUsage: Usage | undefined
            let turnExplicitMessage: AssistantMessage | undefined

            const modelStream = this.client.stream(
              {
                model: options.model,
                messages: conversationMessages,
                ...(options.system !== undefined ? { system: options.system } : {}),
                ...(toolDefinitions.length > 0 ? { tools: toolDefinitions } : {}),
              },
              { signal: abortController.signal },
            )

            for await (const event of modelStream) {
              if (abortController.signal.aborted) {
                break
              }

              switch (event.type) {
                case "text-start":
                  if (!textBuffers.has(event.id)) {
                    textBuffers.set(event.id, "")
                    textOrder.push(event.id)
                  }
                  break
                case "text-delta":
                  if (!textBuffers.has(event.id)) {
                    textBuffers.set(event.id, "")
                    textOrder.push(event.id)
                  }
                  textBuffers.set(event.id, (textBuffers.get(event.id) ?? "") + event.text)
                  break
                case "reasoning-start":
                  if (!reasoningBuffers.has(event.id)) {
                    reasoningBuffers.set(event.id, "")
                    reasoningOrder.push(event.id)
                  }
                  break
                case "reasoning-delta":
                  if (!reasoningBuffers.has(event.id)) {
                    reasoningBuffers.set(event.id, "")
                    reasoningOrder.push(event.id)
                  }
                  reasoningBuffers.set(
                    event.id,
                    (reasoningBuffers.get(event.id) ?? "") + event.text,
                  )
                  break
                case "media":
                  mediaAssets.push(event.asset)
                  break
                case "tool-call":
                  streamedToolCalls.push(event)
                  break
                case "finish":
                  turnFinish = event.finish
                  turnUsage = event.usage
                  turnExplicitMessage = event.message
                  continue
                default:
                  break
              }

              safeEnqueue(event.type, {
                ...event,
                runId,
                turn: currentTurn,
              })
            }

            if (abortController.signal.aborted) {
              break
            }

            const assistantMsg =
              turnExplicitMessage ??
              reconstructAssistantMessage({
                reasoningOrder,
                reasoningBuffers,
                textOrder,
                textBuffers,
                mediaAssets,
                toolCalls: streamedToolCalls,
              })

            const calls = Message.toolCalls(assistantMsg).filter((tc) => !tc.providerExecuted)
            const resolvedFinish = turnFinish ?? {
              reason: calls.length > 0 ? "tool-calls" : "stop",
            }
            totalUsage = mergeUsage(totalUsage, turnUsage)
            lastFinish = resolvedFinish
            lastMessage = assistantMsg

            const turnFinishEvent: AgentTurnFinishEvent = {
              type: "turn-finish",
              runId,
              turn: currentTurn,
              finish: resolvedFinish,
              ...(turnUsage !== undefined ? { usage: turnUsage } : {}),
            }
            lifecycle?.recordMessage(runId, { role: "assistant", content: Message.text(assistantMsg) })
            if (!abortController.signal.aborted && lifecycle) {
              lifecycle.saveCheckpoint(runId, {
                turn: currentTurn,
                conversation: [...conversationMessages, assistantMsg]
                  .filter(message => message.role === "user" || message.role === "assistant")
                  .map(message => ({ role: message.role, content: Message.text(message) })),
                toolResults: lifecycle.toolResults(runId),
              })
            }
            safeEnqueue("turn-finish", turnFinishEvent)

            if (calls.length === 0 || resolvedFinish.reason === "length") {
              terminalStatus = "completed"
              break
            }

            if (currentTurn >= effectiveMaxTurns) {
              terminalStatus = "max_turns"
              break
            }

            lifecycle?.transition(runId, "running_tools")
            activeRun.status = "running_tools"
            conversationMessages.push(assistantMsg)

            const toolResults: Array<ToolResultPart> = []
            for (const call of calls) {
              if (abortController.signal.aborted) {
                break
              }
              const result = await validateAndExecuteToolCall(
                call,
                this.toolRegistry,
                allowedToolNames,
                abortController.signal,
                executedToolCallIds,
              )
              lifecycle?.recordTool(runId, result.id, result.name, result.isError ?? false)
              if (abortController.signal.aborted) {
                break
              }
              toolResults.push(result)
              const toolResultEvent: AgentToolResultEvent = {
                type: "tool-result",
                runId,
                turn: currentTurn,
                id: result.id,
                name: result.name,
                output: result.output,
                isError: result.isError ?? false,
              }
              safeEnqueue("tool-result", toolResultEvent)
            }

            if (abortController.signal.aborted) {
              break
            }
            conversationMessages.push(Message.tool(toolResults))
          }
        } catch (error: unknown) {
          if (abortController.signal.aborted) {
            terminalStatus = activeRun.abortCause === "timeout" ? "timeout" : "cancelled"
          } else {
            terminalStatus = "error"
            terminalError = normalizeSseError(error)
          }
        } finally {
          cleanupResources()

          if (terminalStatus === undefined) {
            if (abortController.signal.aborted) {
              terminalStatus = activeRun.abortCause === "timeout" ? "timeout" : "cancelled"
            } else {
              terminalStatus = "error"
              terminalError = {
                kind: "stream-error",
                message: "Agent run terminated unexpectedly",
                isRetryable: false,
              }
            }
          }

          try {
            lifecycle?.transition(runId, terminalStatus, undefined, {
              turns: currentTurn,
              durationMs: Math.max(0, Date.now() - startedAt),
              ...(totalUsage === undefined ? {} : { usage: totalUsage }),
            })
          } catch {
            terminalStatus = "error"
            terminalError = { kind: "persistence-error", message: "Unable to record run status", isRetryable: false }
          }
          this.finalizeRun(runId, terminalStatus)

          const runFinishEvent: AgentRunFinishEvent = {
            type: "run-finish",
            runId,
            status: terminalStatus,
            turns: currentTurn,
            durationMs: Math.max(0, Date.now() - startedAt),
            ...(lastFinish !== undefined ? { finish: lastFinish } : {}),
            ...(totalUsage !== undefined ? { usage: totalUsage } : {}),
            ...(lastMessage !== undefined ? { message: lastMessage } : {}),
            ...(terminalError !== undefined ? { error: terminalError } : {}),
          }
          safeEnqueue("run-finish", runFinishEvent)

          if (!streamClosed) {
            try {
              controller.close()
            } catch (closeError: unknown) {
              void closeError
            }
          }
          resolveCompletion()
        }
      },
      cancel: (): void => {
        streamClosed = true
        this.triggerAbort(activeRun, "disconnect")
        cleanupResources()
      },
    })

    return { runId, stream }
  }

  interruptRun(runId: string): boolean {
    const run = this.activeRuns.get(runId)
    if (!run || run.abortCause || !this.lifecycle?.transition(runId, "interrupted", "requested")) return false
    this.triggerAbort(run, "disconnect")
    return true
  }

  cancelRun(runId: string): AgentRunCancelResponse {
    const activeRun = this.activeRuns.get(runId)
    if (activeRun !== undefined) {
      if (activeRun.abortCause === "timeout") {
        return {
          runId,
          cancelled: false,
          alreadyTerminal: true,
          status: "timeout",
        }
      }
      if (activeRun.abortCause === "disconnect") {
        return {
          runId,
          cancelled: false,
          alreadyTerminal: true,
          status: "cancelled",
        }
      }
      this.triggerAbort(activeRun, "cancelled")
      return {
        runId,
        cancelled: true,
        status: activeRun.status,
      }
    }

    const terminalStatus = this.terminalStatuses.get(runId)
    if (terminalStatus !== undefined) {
      return {
        runId,
        cancelled: false,
        alreadyTerminal: true,
        status: terminalStatus,
      }
    }

    throw new SidecarRequestError(404, "RUN_NOT_FOUND", `Agent run "${runId}" was not found`)
  }

  async disposeAll(): Promise<void> {
    const active = Array.from(this.activeRuns.values())
    for (const run of active) {
      this.triggerAbort(run, "cancelled")
    }
    if (active.length > 0) {
      await Promise.allSettled(active.map((run) => run.completionPromise))
    }
  }
}
