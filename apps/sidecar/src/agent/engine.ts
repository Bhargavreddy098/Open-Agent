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
  validateAndExecuteToolCall,
  type AgentSdkToolDefinition,
  type AgentToolRegistry,
  type ToolAuthorizationCheck,
} from "./tools.ts"
import type {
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
        controls.onTurnStart(currentTurn)
        const turnStartEvent: AgentTurnStartEvent = {
          type: "turn-start",
          runId: request.runId,
          turn: currentTurn,
        }
        controls.emit("turn-start", turnStartEvent)

        const textBuffers = new Map<string, string>()
        const textOrder: Array<string> = []
        const reasoningBuffers = new Map<string, string>()
        const reasoningOrder: Array<string> = []
        const mediaAssets: Array<MediaAsset> = []
        const streamedToolCalls: Array<Extract<StreamEvent, { readonly type: "tool-call" }>> = []

        let turnFinish: AgentTurnFinishEvent["finish"] | undefined
        let turnUsage: Usage | undefined
        let turnExplicitMessage: AssistantMessage | undefined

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
