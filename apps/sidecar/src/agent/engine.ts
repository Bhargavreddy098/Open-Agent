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
  type UserContentPart,
} from "@openagent/ai"
import {
  validateAndExecuteToolCall,
  type AgentSdkToolDefinition,
  type AgentToolRegistry,
  type ToolAuthorizationCheck,
} from "./tools.ts"
import type {
  AgentContextEditedEvent,
  AgentRunActiveStatus,
  AgentToolResultEvent,
  AgentTurnFinishEvent,
  AgentTurnStartEvent,
} from "./types.ts"

/**
 * Internal harness execution contract (015A).
 *
 * `AgentRunManager` owns run identity, session association, limits, timers,
 * cancellation, SSE delivery, persistence and terminal status. An execution
 * engine owns only the model/tool loop. Exactly one engine is injected at
 * composition time in `server.ts`; no request field, route or UI control
 * selects an engine.
 */
export interface SteeringQueueEntry {
  readonly id: string
  readonly text: string
}

export type SteeringDeliveryResult =
  | { readonly status: "started" }
  | { readonly status: "queued"; readonly acpQueueId: string | null }
  | { readonly status: "failed" }

export interface LiveSteeringQueueControl {
  edit(acpQueueId: string, text: string, mode?: "steer" | "queue"): Promise<void>
  withdraw(acpQueueId: string): Promise<void>
}

export interface LiveModelRepinControl {
  repin(model: string, reasoningEffort?: string): Promise<void>
}

export interface AgentExecutionRequest {
  readonly runId: string
  /** Host session row this run belongs to, when persisted. */
  readonly sessionId?: string
  readonly model: ModelRecord<"language", Record<string, unknown>>
  readonly messages: ReadonlyArray<Message>
  readonly system?: string
  readonly maxTurns: number
  readonly toolDefinitions: ReadonlyArray<AgentSdkToolDefinition>
  readonly allowedToolNames: ReadonlySet<string>
  readonly signal: AbortSignal
  /** Host permission seam; absent means the registry allowlist is the only gate. */
  readonly authorizeToolCall?: ToolAuthorizationCheck
  readonly consumeSteering?: () => ReadonlyArray<Message>
  /** Ordered host steering entries with persistence ids for live ACP queue mirroring. */
  readonly consumeSteeringEntries?: () => ReadonlyArray<SteeringQueueEntry>
  readonly reportSteeringResult?: (id: string, result: SteeringDeliveryResult) => void
  readonly registerLiveQueue?: (control: LiveSteeringQueueControl | null) => void
  readonly registerModelRepin?: (control: LiveModelRepinControl | null) => void
}

export interface AgentTurnCheckpoint {
  readonly turn: number
  readonly conversation: ReadonlyArray<Message>
}

export interface AgentTurnResolution {
  readonly finish: AgentTurnFinishEvent["finish"]
  readonly message: AssistantMessage
  readonly usage?: Usage
}

export interface AgentExecutionControls {
  readonly emit: (eventName: string, data: unknown) => void
  readonly onStatus: (status: AgentRunActiveStatus) => void
  readonly onTurnStart: (turn: number) => void
  readonly onTurnResolved: (resolution: AgentTurnResolution) => void
  readonly recordAssistantMessage: (message: AssistantMessage) => void
  readonly saveCheckpoint: (checkpoint: AgentTurnCheckpoint) => void
  readonly recordToolResult: (result: ToolResultPart) => void
  /** Reports an engine-owned external session id (for example Freehand session/load) once per run. */
  readonly onExternalSessionId?: (externalSessionId: string) => void
}

export interface AgentExecutionOutcome {
  readonly terminalStatus?: "completed" | "max_turns"
}

export interface AgentExecutionEngine {
  readonly id: string
  run(
    request: AgentExecutionRequest,
    controls: AgentExecutionControls,
  ): Promise<AgentExecutionOutcome>
}

const sumOptionalNumbers = (a: number | undefined, b: number | undefined): number | undefined => {
  if (a === undefined && b === undefined) {
    return undefined
  }
  return (a ?? 0) + (b ?? 0)
}

export const mergeUsage = (acc: Usage | undefined, next: Usage | undefined): Usage | undefined => {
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
  const cost = sumOptionalNumbers(acc.cost, next.cost)
  return {
    ...(inputTokens !== undefined ? { inputTokens } : {}),
    ...(outputTokens !== undefined ? { outputTokens } : {}),
    ...(totalTokens !== undefined ? { totalTokens } : {}),
    ...(reasoningTokens !== undefined ? { reasoningTokens } : {}),
    ...(cacheReadInputTokens !== undefined ? { cacheReadInputTokens } : {}),
    ...(cacheWriteInputTokens !== undefined ? { cacheWriteInputTokens } : {}),
    ...(contextTokens !== undefined ? { contextTokens } : {}),
    ...(cost !== undefined ? { cost } : {}),
  }
}

export const reconstructAssistantMessage = (parts: {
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

const IMAGE_REMOVED_TEXT =
  "[harness] an attached image was removed because the API rejected it as invalid image data]"

const IMAGE_REJECTION_PATTERN =
  /input_image image_url normalization error|\binvalid_image(?:_[a-z]+)?\b|\binvalid image\b|\bimage data\b.*\b(?:invalid|valid image|decode)\b/i

const providerErrorText = (error: unknown): string => {
  const parts: Array<string> = []
  if (error instanceof Error) {
    parts.push(error.message)
    const record = error as unknown as Record<string, unknown>
    if (typeof record["code"] === "string") parts.push(record["code"])
    if (typeof record["reason"] === "string") parts.push(record["reason"])
  } else if (typeof error === "string") {
    parts.push(error)
  }
  return parts.join(" ").slice(0, 2000)
}

const providerErrorStatus = (error: unknown): number | undefined => {
  if (typeof error !== "object" || error === null) return undefined
  const status = (error as { readonly status?: unknown }).status
  return typeof status === "number" && Number.isInteger(status) ? status : undefined
}

export const isImageRejectionError = (error: unknown): boolean => {
  const text = providerErrorText(error)
  if (IMAGE_REJECTION_PATTERN.test(text)) return true
  const status = providerErrorStatus(error)
  return (status === 400 || status === 422) && /\b(?:image|vision|multimodal)\b/i.test(text)
}

const countMediaParts = (messages: ReadonlyArray<Message>): number => {
  let total = 0
  for (const message of messages) {
    if (message.role === "tool") continue
    for (const part of message.content) {
      if (part.type === "media") total += 1
    }
  }
  return total
}

export const stripImageParts = (
  messages: ReadonlyArray<Message>,
): { readonly messages: Array<Message>; readonly removed: number } => {
  let removed = 0
  const next = messages.map((message): Message => {
    if (message.role === "user") {
      const content = message.content.map((part): UserContentPart => {
        if (part.type !== "media") return part
        removed += 1
        return { type: "text", text: IMAGE_REMOVED_TEXT }
      })
      return { ...message, content }
    }
    if (message.role === "assistant") {
      const content = message.content.map((part): AssistantContentPart => {
        if (part.type !== "media") return part
        removed += 1
        return { type: "text", text: IMAGE_REMOVED_TEXT }
      })
      return { ...message, content }
    }
    return message
  })
  return { messages: next, removed }
}

export interface SdkExecutionEngineOptions {
  readonly client: AIClient
  readonly toolRegistry: AgentToolRegistry
}

/**
 * Temporary TypeScript SDK engine behind the internal contract. It is the only
 * engine wired in 015A and is retired once the Freehand adapter replaces it
 * after the rollout gates pass.
 */
export const createSdkExecutionEngine = (
  options: SdkExecutionEngineOptions,
): AgentExecutionEngine => {
  const { client, toolRegistry } = options

  return {
    id: "sdk",
    run: async (
      request: AgentExecutionRequest,
      controls: AgentExecutionControls,
    ): Promise<AgentExecutionOutcome> => {
      const executedToolCallIds = new Set<string>()
      const conversationMessages: Array<Message> = [...request.messages]
      let currentTurn = 0
      let terminalStatus: "completed" | "max_turns" | undefined

      while (terminalStatus === undefined) {
        if (request.signal.aborted) {
          break
        }

        currentTurn += 1
        controls.onStatus("running_model")
        const steered = request.consumeSteering?.() ?? []
        if (steered.length > 0) {
          conversationMessages.push(...steered)
        }
        controls.onTurnStart(currentTurn)
        const turnStartEvent: AgentTurnStartEvent = {
          type: "turn-start",
          runId: request.runId,
          turn: currentTurn,
        }
        controls.emit("turn-start", turnStartEvent)

        let textBuffers = new Map<string, string>()
        let textOrder: Array<string> = []
        let reasoningBuffers = new Map<string, string>()
        let reasoningOrder: Array<string> = []
        let mediaAssets: Array<MediaAsset> = []
        let streamedToolCalls: Array<Extract<StreamEvent, { readonly type: "tool-call" }>> = []

        let turnFinish: AgentTurnFinishEvent["finish"] | undefined
        let turnUsage: Usage | undefined
        let turnExplicitMessage: AssistantMessage | undefined

        while (true) {
          textBuffers = new Map<string, string>()
          textOrder = []
          reasoningBuffers = new Map<string, string>()
          reasoningOrder = []
          mediaAssets = []
          streamedToolCalls = []
          turnFinish = undefined
          turnUsage = undefined
          turnExplicitMessage = undefined
          try {
            const modelStream = client.stream(
              {
                model: request.model,
                messages: conversationMessages,
                ...(request.system !== undefined ? { system: request.system } : {}),
                ...(request.toolDefinitions.length > 0 ? { tools: request.toolDefinitions } : {}),
              },
              { signal: request.signal },
            )

            for await (const event of modelStream) {
              if (request.signal.aborted) {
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

              controls.emit(event.type, {
                ...event,
                runId: request.runId,
                turn: currentTurn,
              })
            }
            break
          } catch (error) {
            if (request.signal.aborted) break
            if (!isImageRejectionError(error)) throw error
            const imagesBefore = countMediaParts(conversationMessages)
            if (imagesBefore === 0) throw error
            const stripped = stripImageParts(conversationMessages)
            if (stripped.removed === 0) throw error
            conversationMessages.splice(0, conversationMessages.length, ...stripped.messages)
            const edited: AgentContextEditedEvent = {
              type: "context-edited",
              runId: request.runId,
              turn: currentTurn,
              phase: "accepted",
              when: "image rejection",
              itemsBefore: conversationMessages.length,
              itemsAfter: conversationMessages.length,
              imagesBefore,
              imagesAfter: Math.max(0, imagesBefore - stripped.removed),
              viewedImages: 0,
              errorSummary: providerErrorText(error),
            }
            controls.emit("context-edited", edited)
          }
        }

        if (request.signal.aborted) {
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
        controls.onTurnResolved({
          finish: resolvedFinish,
          message: assistantMsg,
          ...(turnUsage !== undefined ? { usage: turnUsage } : {}),
        })

        const turnFinishEvent: AgentTurnFinishEvent = {
          type: "turn-finish",
          runId: request.runId,
          turn: currentTurn,
          finish: resolvedFinish,
          ...(turnUsage !== undefined ? { usage: turnUsage } : {}),
        }
        controls.recordAssistantMessage(assistantMsg)
        if (!request.signal.aborted) {
          controls.saveCheckpoint({
            turn: currentTurn,
            conversation: [...conversationMessages, assistantMsg],
          })
        }
        controls.emit("turn-finish", turnFinishEvent)

        if (calls.length === 0 || resolvedFinish.reason === "length") {
          terminalStatus = "completed"
          break
        }

        if (currentTurn >= request.maxTurns) {
          terminalStatus = "max_turns"
          break
        }

        controls.onStatus("running_tools")
        conversationMessages.push(assistantMsg)

        const toolResults: Array<ToolResultPart> = []
        for (const call of calls) {
          if (request.signal.aborted) {
            break
          }
          const result = await validateAndExecuteToolCall(
            call,
            toolRegistry,
            request.allowedToolNames,
            request.signal,
            executedToolCallIds,
            request.authorizeToolCall,
          )
          controls.recordToolResult(result)
          if (request.signal.aborted) {
            break
          }
          toolResults.push(result)
          const toolResultEvent: AgentToolResultEvent = {
            type: "tool-result",
            runId: request.runId,
            turn: currentTurn,
            id: result.id,
            name: result.name,
            output: result.output,
            isError: result.isError ?? false,
          }
          controls.emit("tool-result", toolResultEvent)
        }

        if (request.signal.aborted) {
          break
        }
        conversationMessages.push(Message.tool(toolResults))
      }

      return {
        ...(terminalStatus !== undefined ? { terminalStatus } : {}),
      }
    },
  }
}
