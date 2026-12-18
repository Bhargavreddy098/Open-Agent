import {
  Message,
  type AssistantContentPart,
  type AssistantMessage,
  type Finish,
  type Usage,
} from "@openagent/ai"
import type {
  AgentExecutionControls,
  AgentExecutionEngine,
  AgentExecutionOutcome,
  AgentExecutionRequest,
} from "../../agent/engine.ts"
import type {
  AgentCompactionFinishEvent,
  AgentCompactionStartEvent,
  AgentContextEditedEvent,
  AgentMeterEvent,
  AgentToolResultEvent,
  AgentTurnFinishEvent,
  AgentTurnStartEvent,
  AgentUsageSnapshot,
} from "../../agent/types.ts"
import {
  EMPTY_USAGE_SNAPSHOT,
  mergeUsageSnapshot,
  usageFromSnapshot,
} from "./context-sync.ts"
import type {
  AcpPromptBlock,
  AcpStopReason,
  OrderedSessionUpdate,
} from "./acp-contracts.ts"
import type { AgentToolRegistry } from "../../agent/tools.ts"
import {
  startWorker,
  type WorkerDependencies,
  type WorkerHandle,
} from "./process.ts"
import type { WorkerConfigInput } from "./process-contracts.ts"
import {
  createToolBridge,
  type ToolBridgeApprovalFn,
  type ToolBridgeHandle,
  type ToolBridgeSandbox,
} from "./tool-bridge.ts"

export type FreehandEngineErrorCategory = "UNSUPPORTED_INPUT" | "INVALID_BINDING" | "CANCELLED"

export class FreehandEngineError extends Error {
  readonly category: FreehandEngineErrorCategory

  constructor(category: FreehandEngineErrorCategory, message: string) {
    super(message)
    this.name = "FreehandEngineError"
    this.category = category
  }
}

export interface FreehandEngineBinding {
  readonly connectionId: string
  readonly pinnedModel: string
}

export interface FreehandToolBridgeOptions {
  /** Host session secret shared with the inference bridge relay hop. */
  readonly hostSessionSecret: string
  /** Sandbox authority for Bash; absent keeps every Bash request fail-closed. */
  readonly sandbox?: ToolBridgeSandbox
  /** Host tool registry that exposes the existing Hound web tools. */
  readonly toolRegistry?: AgentToolRegistry
  /** Host-owned directory for bounded oversized-output artifacts. */
  readonly artifactDirectory?: string
  /** Approval seam; absent denies every Bash request until 016C wires real decisions. */
  readonly requestApproval?: ToolBridgeApprovalFn
  readonly maxOutputChars?: number
}

export interface FreehandExecutionEngineOptions {
  /** Static worker installation/runtime config; connection, model pin and bridge mode are set per run. */
  readonly workerConfig: Omit<WorkerConfigInput, "connectionId" | "pinnedModel" | "handshakeOnly">
  /** Resolves the bridge-pinned connection and upstream model for a run. */
  readonly resolveBinding: (request: AgentExecutionRequest) => FreehandEngineBinding
  /** Optional existing Freehand session to resume with session/load instead of session/new. */
  readonly resumeSessionId?: (request: AgentExecutionRequest) => string | undefined
  /** Worker starter override; defaults to the supervised startWorker. */
  readonly startWorker?: typeof startWorker
  /** Worker dependencies, including bridge composition, supplied by the composition root. */
  readonly workerDependencies?: WorkerDependencies
  /** Optional host-authorized tool bridge (016B); absent keeps Bash fail-closed. */
  readonly toolBridge?: FreehandToolBridgeOptions
}

const FIXED_TURN = 1

const buildTextOnlyPrompt = (request: AgentExecutionRequest): ReadonlyArray<AcpPromptBlock> => {
  const blocks: Array<AcpPromptBlock> = []
  if (request.system !== undefined && request.system.trim().length > 0) {
    blocks.push({ type: "text", text: request.system })
  }
  for (const message of request.messages) {
    if (message.role === "tool") {
      throw new FreehandEngineError(
        "UNSUPPORTED_INPUT",
        "The Freehand adapter accepts text-only prompts without tool messages",
      )
    }
    let text = ""
    for (const part of message.content) {
      if (part.type !== "text") {
        throw new FreehandEngineError(
          "UNSUPPORTED_INPUT",
          `The Freehand adapter accepts text-only content (received ${part.type})`,
        )
      }
      text += part.text
    }
    if (text.trim().length > 0) {
      blocks.push({ type: "text", text })
    }
  }
  if (blocks.length === 0) {
    throw new FreehandEngineError("UNSUPPORTED_INPUT", "Freehand prompt is empty")
  }
  return blocks
}

const validateBinding = (binding: FreehandEngineBinding): FreehandEngineBinding => {
  if (binding.connectionId.trim().length === 0) {
    throw new FreehandEngineError("INVALID_BINDING", "Freehand engine requires a connection binding")
  }
  if (binding.pinnedModel.trim().length === 0) {
    throw new FreehandEngineError("INVALID_BINDING", "Freehand engine requires a pinned model")
  }
  return binding
}

const finishForStopReason = (stopReason: AcpStopReason): Finish => {
  switch (stopReason) {
    case "end_turn":
      return { reason: "stop", raw: stopReason }
    case "max_tokens":
      return { reason: "length", raw: stopReason }
    case "max_turn_requests":
      return { reason: "stop", raw: stopReason }
    case "refusal":
      return { reason: "stop", detail: "refusal", raw: stopReason }
    case "cancelled":
      throw new FreehandEngineError("CANCELLED", "Freehand cancelled the prompt")
  }
}

interface TranslatedTurn {
  readonly assistantMessage: AssistantMessage
  readonly finish: Finish
  readonly terminalStatus: AgentExecutionOutcome["terminalStatus"]
  readonly usage?: Usage
}

const toolNameFor = (kind: string, title: string): string => {
  if (kind.trim().length > 0) {
    return kind
  }
  if (title.trim().length > 0) {
    return title
  }
  return "tool"
}

/**
 * Maps Freehand ACP session updates onto the existing desktop SSE contract.
 * Freehand owns the model/tool loop, so one accepted prompt is one host turn.
 */
const createUpdateTranslator = (
  runId: string,
  controls: AgentExecutionControls,
): {
  readonly handle: (update: OrderedSessionUpdate) => void
  readonly complete: (stopReason: AcpStopReason) => TranslatedTurn
} => {
  const textSegments: Array<{ id: string; text: string }> = []
  const reasoningSegments: Array<{ id: string; text: string }> = []
  const toolNames = new Map<string, string>()
  let usageSnapshot: AgentUsageSnapshot = EMPTY_USAGE_SNAPSHOT
  let contextEdits = 0
  let compactionCount = 0
  let nextText = 0
  let nextReasoning = 0
  let openText: { id: string; text: string } | null = null
  let openReasoning: { id: string; text: string } | null = null

  const closeText = (): void => {
    if (openText === null) return
    controls.emit("text-end", { type: "text-end", id: openText.id, runId, turn: FIXED_TURN })
    textSegments.push(openText)
    openText = null
  }

  const closeReasoning = (): void => {
    if (openReasoning === null) return
    controls.emit("reasoning-end", {
      type: "reasoning-end",
      id: openReasoning.id,
      runId,
      turn: FIXED_TURN,
    })
    reasoningSegments.push(openReasoning)
    openReasoning = null
  }

  const appendText = (text: string): void => {
    if (text.length === 0) return
    closeReasoning()
    if (openText === null) {
      const id = `text-${nextText}`
      nextText += 1
      openText = { id, text: "" }
      controls.emit("text-start", { type: "text-start", id, runId, turn: FIXED_TURN })
    }
    openText.text += text
    controls.emit("text-delta", { type: "text-delta", id: openText.id, text, runId, turn: FIXED_TURN })
  }

  const appendReasoning = (text: string): void => {
    if (text.length === 0) return
    closeText()
    if (openReasoning === null) {
      const id = `reasoning-${nextReasoning}`
      nextReasoning += 1
      openReasoning = { id, text: "" }
      controls.emit("reasoning-start", {
        type: "reasoning-start",
        id,
        runId,
        turn: FIXED_TURN,
      })
    }
    openReasoning.text += text
    controls.emit("reasoning-delta", {
      type: "reasoning-delta",
      id: openReasoning.id,
      text,
      runId,
      turn: FIXED_TURN,
    })
  }

  const handle = (update: OrderedSessionUpdate): void => {
    const payload = update.snapshot
    if (payload.sessionUpdate === "openagent_context_edited") {
      if (payload.phase === "accepted") contextEdits += 1
      const event: AgentContextEditedEvent = {
        type: "context-edited",
        runId,
        turn: FIXED_TURN,
        phase: payload.phase,
        when: payload.when,
        ...(payload.itemsBefore !== undefined ? { itemsBefore: payload.itemsBefore } : {}),
        ...(payload.itemsAfter !== undefined ? { itemsAfter: payload.itemsAfter } : {}),
        ...(payload.tailItems !== undefined ? { tailItems: payload.tailItems } : {}),
        ...(payload.bytesBefore !== undefined ? { bytesBefore: payload.bytesBefore } : {}),
        ...(payload.bytesAfter !== undefined ? { bytesAfter: payload.bytesAfter } : {}),
        ...(payload.tokensBefore !== undefined ? { tokensBefore: payload.tokensBefore } : {}),
        ...(payload.tokensAfterEstimate !== undefined
          ? { tokensAfterEstimate: payload.tokensAfterEstimate }
          : {}),
        ...(payload.imagesBefore !== undefined ? { imagesBefore: payload.imagesBefore } : {}),
        ...(payload.imagesAfter !== undefined ? { imagesAfter: payload.imagesAfter } : {}),
        ...(payload.viewedImages !== undefined ? { viewedImages: payload.viewedImages } : {}),
        ...(payload.errorSummary !== undefined ? { errorSummary: payload.errorSummary } : {}),
      }
      controls.emit("context-edited", event)
      return
    }
    if (payload.sessionUpdate === "openagent_compaction_start") {
      const event: AgentCompactionStartEvent = {
        type: "compaction-start",
        runId,
        turn: FIXED_TURN,
        tokensBefore: payload.tokensBefore,
        reason: payload.reason,
      }
      controls.emit("compaction-start", event)
      return
    }
    if (payload.sessionUpdate === "openagent_compaction_finish") {
      if (payload.status === "completed") compactionCount += 1
      const event: AgentCompactionFinishEvent = {
        type: "compaction-finish",
        runId,
        turn: FIXED_TURN,
        status: payload.status,
        tokensBefore: payload.tokensBefore,
        reason: payload.reason,
        ...(payload.tokensAfterEstimate !== undefined
          ? { tokensAfterEstimate: payload.tokensAfterEstimate }
          : {}),
        ...(payload.oldItems !== undefined ? { oldItems: payload.oldItems } : {}),
        ...(payload.newItems !== undefined ? { newItems: payload.newItems } : {}),
        ...(payload.errorSummary !== undefined ? { errorSummary: payload.errorSummary } : {}),
      }
      controls.emit("compaction-finish", event)
      return
    }
    if (payload.sessionUpdate === "openagent_usage") {
      usageSnapshot = mergeUsageSnapshot(usageSnapshot, payload)
      const event: AgentMeterEvent = {
        type: "meter",
        runId,
        turn: FIXED_TURN,
        snapshot: { ...usageSnapshot, contextEdits, compactionCount },
      }
      controls.emit("meter", event)
      return
    }
    if (payload.sessionUpdate === "agent_message_chunk") {
      if (payload.content.type === "text") {
        appendText(payload.content.text)
      }
      return
    }
    if (payload.sessionUpdate === "agent_thought_chunk") {
      if (payload.content.type === "text") {
        appendReasoning(payload.content.text)
      }
      return
    }
    if (payload.sessionUpdate === "user_message_chunk") {
      return
    }
    closeText()
    closeReasoning()
    if (payload.sessionUpdate === "tool_call") {
      const name = toolNameFor(payload.kind, payload.title)
      toolNames.set(payload.toolCallId, name)
      controls.emit("tool-call-start", {
        type: "tool-call-start",
        id: payload.toolCallId,
        name,
        runId,
        turn: FIXED_TURN,
      })
      controls.emit("tool-call", {
        type: "tool-call",
        id: payload.toolCallId,
        name,
        input: payload.rawInput,
        runId,
        turn: FIXED_TURN,
      })
      return
    }
    if (payload.sessionUpdate === "tool_call_update") {
      const name = toolNames.get(payload.toolCallId) ?? "tool"
      const output = payload.content.map((part) => part.content.text).join("")
      const resultEvent: AgentToolResultEvent = {
        type: "tool-result",
        runId,
        turn: FIXED_TURN,
        id: payload.toolCallId,
        name,
        output: { content: output },
        isError: payload.status === "failed",
      }
      controls.emit("tool-result", resultEvent)
    }
  }

  const complete = (stopReason: AcpStopReason): TranslatedTurn => {
    closeText()
    closeReasoning()
    const content: Array<AssistantContentPart> = []
    for (const segment of reasoningSegments) {
      if (segment.text.length > 0) {
        content.push({ type: "reasoning", text: segment.text })
      }
    }
    for (const segment of textSegments) {
      if (segment.text.length > 0) {
        content.push({ type: "text", text: segment.text })
      }
    }
    const finish = finishForStopReason(stopReason)
    const snapshot: AgentUsageSnapshot = { ...usageSnapshot, contextEdits, compactionCount }
    const usage = usageFromSnapshot(snapshot)
    return {
      assistantMessage: Message.assistant(content),
      finish,
      terminalStatus: stopReason === "max_turn_requests" ? "max_turns" : "completed",
      ...(usage !== undefined ? { usage } : {}),
    }
  }

  return { handle, complete }
}

/**
 * Freehand harness engine behind the internal execution contract (015B).
 *
 * It is composed in tests and the future cutover only; production composition in
 * server.ts still injects the SDK engine. Freehand owns the model/tool loop,
 * while run lifecycle, persistence, limits, cancellation and terminal SSE stay
 * in AgentRunManager.
 */
export const createFreehandExecutionEngine = (
  options: FreehandExecutionEngineOptions,
): AgentExecutionEngine => {
  const starter = options.startWorker ?? startWorker

  return {
    id: "freehand",
    run: async (
      request: AgentExecutionRequest,
      controls: AgentExecutionControls,
    ): Promise<AgentExecutionOutcome> => {
      const prompt = buildTextOnlyPrompt(request)
      const binding = validateBinding(options.resolveBinding(request))
      const workerConfig: WorkerConfigInput = {
        ...options.workerConfig,
        connectionId: binding.connectionId,
        pinnedModel: binding.pinnedModel,
        handshakeOnly: false,
      }
      const toolBridge: ToolBridgeHandle | undefined =
        options.toolBridge === undefined
          ? undefined
          : createToolBridge({
              hostSessionSecret: options.toolBridge.hostSessionSecret,
              runId: request.runId,
              ...(options.toolBridge.sandbox !== undefined
                ? { sandbox: options.toolBridge.sandbox }
                : {}),
              ...(options.toolBridge.toolRegistry !== undefined
                ? { toolRegistry: options.toolBridge.toolRegistry }
                : {}),
              ...(options.toolBridge.artifactDirectory !== undefined
                ? { artifactDirectory: options.toolBridge.artifactDirectory }
                : {}),
              ...(options.toolBridge.requestApproval !== undefined
                ? { requestApproval: options.toolBridge.requestApproval }
                : {}),
              ...(options.toolBridge.maxOutputChars !== undefined
                ? { maxOutputChars: options.toolBridge.maxOutputChars }
                : {}),
            })
      const baseDeps = options.workerDependencies ?? {}
      const deps: WorkerDependencies = {
        ...baseDeps,
        ...(baseDeps.bridge !== undefined
          ? { bridge: { ...baseDeps.bridge, runId: request.runId } }
          : {}),
        ...(toolBridge !== undefined
          ? { toolBridge: { url: toolBridge.url, token: toolBridge.token } }
          : {}),
      }

      let worker: WorkerHandle
      try {
        worker = await starter(workerConfig, deps, request.signal)
      } catch (startError: unknown) {
        if (toolBridge !== undefined) {
          try {
            await toolBridge.close()
          } catch (closeError: unknown) {
            const message = closeError instanceof Error ? closeError.message : "unknown error"
            console.error(`Tool bridge close failed after worker startup failure: ${message}`)
          }
        }
        throw startError
      }
      let unsubscribe: () => void = () => undefined
      let outcome: AgentExecutionOutcome | undefined
      let failure: unknown
      let failed = false

      try {
        const resumedSessionId = options.resumeSessionId?.(request)
        let sessionId: string
        if (resumedSessionId !== undefined) {
          await worker.sessionLoad(
            { sessionId: resumedSessionId, cwd: workerConfig.cwd },
            request.signal,
          )
          sessionId = resumedSessionId
        } else {
          const session = await worker.sessionNew(
            { cwd: workerConfig.cwd },
            request.signal,
          )
          sessionId = session.sessionId
        }

        const translator = createUpdateTranslator(request.runId, controls)
        unsubscribe = worker.subscribeUpdates(sessionId, (update) => {
          translator.handle(update)
        })

        controls.onStatus("running_model")
        controls.onTurnStart(FIXED_TURN)
        const turnStartEvent: AgentTurnStartEvent = {
          type: "turn-start",
          runId: request.runId,
          turn: FIXED_TURN,
        }
        controls.emit("turn-start", turnStartEvent)

        const promptResult = await worker.sessionPrompt(
          { sessionId, prompt },
          request.signal,
        )
        // ACP notifications drain on microtasks; let queued updates land before closing the turn.
        await new Promise<void>((resolveSettle) => {
          setTimeout(resolveSettle, 0)
        })
        const translated = translator.complete(promptResult.stopReason)
        const turnFinishEvent: AgentTurnFinishEvent = {
          type: "turn-finish",
          runId: request.runId,
          turn: FIXED_TURN,
          finish: translated.finish,
          ...(translated.usage !== undefined ? { usage: translated.usage } : {}),
        }
        controls.onTurnResolved({
          finish: translated.finish,
          message: translated.assistantMessage,
          ...(translated.usage !== undefined ? { usage: translated.usage } : {}),
        })
        controls.recordAssistantMessage(translated.assistantMessage)
        controls.saveCheckpoint({
          turn: FIXED_TURN,
          conversation: [...request.messages, translated.assistantMessage],
        })
        controls.emit("turn-finish", turnFinishEvent)
        outcome = {
          ...(translated.terminalStatus !== undefined
            ? { terminalStatus: translated.terminalStatus }
            : {}),
        }
      } catch (error: unknown) {
        failed = true
        failure = error
      }

      unsubscribe()
      try {
        await worker.stop()
      } catch (stopError: unknown) {
        if (!failed) {
          failed = true
          failure = stopError
        }
      }
      if (toolBridge !== undefined) {
        try {
          await toolBridge.close()
        } catch (closeError: unknown) {
          if (!failed) {
            failed = true
            failure = closeError
          }
        }
      }
      if (failed) {
        throw failure
      }
      return outcome ?? { terminalStatus: "completed" }
    },
  }
}
