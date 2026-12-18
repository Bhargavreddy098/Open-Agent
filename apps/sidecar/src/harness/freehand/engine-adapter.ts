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
  LiveModelRepinControl,
  LiveSteeringQueueControl,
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
import type { ModelPricingAndLimitsSnapshot } from "./inference-bridge.ts"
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
  /** Host model catalog callback resolving pricing/limits for a mid-run model re-pin. */
  readonly resolveModelRepin?: (model: string) => Promise<{ readonly snapshot: ModelPricingAndLimitsSnapshot } | null>
}

const FIXED_TURN = 1

const MAX_PROMPT_IMAGES = 8
const MAX_IMAGE_BYTES = 10 * 1024 * 1024
const MAX_TOTAL_IMAGE_BYTES = 32 * 1024 * 1024
const MAX_PROMPT_TEXT_CHARS = 200_000

type PromptMediaAsset = {
  readonly source:
    | { readonly type: "bytes"; readonly bytes: Uint8Array; readonly mediaType: string }
    | { readonly type: "base64"; readonly data: string; readonly mediaType: string }
    | { readonly type: string }
  readonly mediaType: string
}

const BASE64_PATTERN = /^[A-Za-z0-9+/]*={0,2}$/

const decodeInlineBase64 = (data: string): Uint8Array | undefined => {
  if (data.length === 0 || data.length % 4 !== 0 || !BASE64_PATTERN.test(data)) {
    return undefined
  }
  return new Uint8Array(Buffer.from(data, "base64"))
}

const inlineMediaBytes = (asset: PromptMediaAsset): Uint8Array | undefined => {
  if (asset.source.type === "bytes") {
    const bytes = (asset.source as { readonly bytes: Uint8Array }).bytes
    return bytes instanceof Uint8Array ? bytes : undefined
  }
  if (asset.source.type === "base64") {
    return decodeInlineBase64((asset.source as { readonly data: string }).data)
  }
  return undefined
}

const sniffImageMime = (bytes: Uint8Array): string | undefined => {
  if (bytes.length >= 8 && bytes[0] === 0x89 && bytes[1] === 0x50 && bytes[2] === 0x4e && bytes[3] === 0x47 &&
    bytes[4] === 0x0d && bytes[5] === 0x0a && bytes[6] === 0x1a && bytes[7] === 0x0a) {
    return "image/png"
  }
  if (bytes.length >= 3 && bytes[0] === 0xff && bytes[1] === 0xd8 && bytes[2] === 0xff) {
    return "image/jpeg"
  }
  if (bytes.length >= 6 && bytes[0] === 0x47 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x38 &&
    (bytes[4] === 0x37 || bytes[4] === 0x39) && bytes[5] === 0x61) {
    return "image/gif"
  }
  if (bytes.length >= 12 && bytes[0] === 0x52 && bytes[1] === 0x49 && bytes[2] === 0x46 && bytes[3] === 0x46 &&
    bytes[8] === 0x57 && bytes[9] === 0x45 && bytes[10] === 0x42 && bytes[11] === 0x50) {
    return "image/webp"
  }
  return undefined
}

const buildPrompt = (request: AgentExecutionRequest): ReadonlyArray<AcpPromptBlock> => {
  const blocks: Array<AcpPromptBlock> = []
  let imageCount = 0
  let totalImageBytes = 0
  if (request.system !== undefined && request.system.trim().length > 0) {
    blocks.push({ type: "text", text: request.system })
  }
  for (const message of request.messages) {
    if (message.role === "tool") {
      throw new FreehandEngineError(
        "UNSUPPORTED_INPUT",
        "The Freehand adapter accepts user and assistant prompts without tool messages",
      )
    }
    let text = ""
    for (const part of message.content) {
      if (part.type === "text") {
        text += part.text
        continue
      }
      if (part.type !== "media" || message.role !== "user") {
        throw new FreehandEngineError(
          "UNSUPPORTED_INPUT",
          `The Freehand adapter does not accept ${part.type} content in ${message.role} messages`,
        )
      }
      const asset = part.media as unknown as PromptMediaAsset
      const declared = part.mediaType ?? asset.mediaType
      if (declared !== "application/octet-stream" && !declared.startsWith("image/")) {
        throw new FreehandEngineError(
          "UNSUPPORTED_INPUT",
          `The Freehand adapter accepts only image media (received ${declared})`,
        )
      }
      const bytes = inlineMediaBytes(asset)
      if (bytes === undefined) {
        throw new FreehandEngineError(
          "UNSUPPORTED_INPUT",
          "The Freehand adapter accepts only inline image bytes or base64 media",
        )
      }
      const sniffed = sniffImageMime(bytes)
      if (sniffed === undefined) {
        throw new FreehandEngineError(
          "UNSUPPORTED_INPUT",
          "The Freehand adapter rejected an image with unsupported or truncated magic bytes",
        )
      }
      if (declared.startsWith("image/") && declared !== sniffed) {
        throw new FreehandEngineError(
          "UNSUPPORTED_INPUT",
          `The Freehand adapter rejected an image whose declared type ${declared} does not match ${sniffed}`,
        )
      }
      if (bytes.byteLength > MAX_IMAGE_BYTES) {
        throw new FreehandEngineError("UNSUPPORTED_INPUT", "Image exceeds the 10 MiB Freehand attachment limit")
      }
      imageCount += 1
      totalImageBytes += bytes.byteLength
      if (imageCount > MAX_PROMPT_IMAGES) {
        throw new FreehandEngineError("UNSUPPORTED_INPUT", "Freehand accepts at most 8 images per prompt")
      }
      if (totalImageBytes > MAX_TOTAL_IMAGE_BYTES) {
        throw new FreehandEngineError("UNSUPPORTED_INPUT", "Prompt images exceed the 32 MiB Freehand limit")
      }
      blocks.push({
        type: "image",
        mimeType: sniffed,
        data: Buffer.from(bytes).toString("base64"),
      })
    }
    if (text.trim().length > 0) {
      blocks.push({ type: "text", text })
    }
  }
  const textChars = blocks.reduce((total, block) => total + (block.type === "text" ? block.text.length : 0), 0)
  if (textChars > MAX_PROMPT_TEXT_CHARS) {
    throw new FreehandEngineError(
      "UNSUPPORTED_INPUT",
      `Freehand prompt text exceeds the ${MAX_PROMPT_TEXT_CHARS} character limit`,
    )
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
      const prompt = buildPrompt(request)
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
              ...(request.authorizeToolCall !== undefined
                ? { authorizeToolCall: request.authorizeToolCall }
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
        controls.onExternalSessionId?.(sessionId)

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

        const liveQueue: LiveSteeringQueueControl = {
          edit: async (acpQueueId, text, mode) => {
            await worker.sessionQueueEdit(
              { sessionId, queueId: acpQueueId, text, ...(mode !== undefined ? { mode } : {}) },
              request.signal,
            )
          },
          withdraw: async (acpQueueId) => {
            await worker.sessionQueueWithdraw({ sessionId, queueId: acpQueueId }, request.signal)
          },
        }
        request.registerLiveQueue?.(liveQueue)
        const modelRepin: LiveModelRepinControl = {
          repin: async (model, reasoningEffort) => {
            const plan = options.resolveModelRepin !== undefined ? await options.resolveModelRepin(model) : null
            if (plan === null) {
              throw new Error("Model re-pin resolution is unavailable")
            }
            await worker.sessionRepinModel(
              {
                sessionId,
                model,
                snapshot: plan.snapshot,
                ...(reasoningEffort !== undefined ? { reasoningEffort } : {}),
              },
              request.signal,
            )
          },
        }
        request.registerModelRepin?.(modelRepin)
        let steeringStopped = false
        const steeringPump = (request.consumeSteering === undefined && request.consumeSteeringEntries === undefined)
          ? undefined
          : (async () => {
              while (!steeringStopped && !request.signal.aborted) {
                await new Promise<void>((resolveDelay) => {
                  setTimeout(resolveDelay, 50)
                })
                if (steeringStopped || request.signal.aborted) break
                if (request.consumeSteeringEntries !== undefined) {
                  const entries = request.consumeSteeringEntries()
                  for (const entry of entries) {
                    const text = entry.text
                    if (text.trim().length === 0 || request.signal.aborted) continue
                    try {
                      const result = await worker.sessionSteer({ sessionId, text, mode: "steer" }, request.signal)
                      if (result.status === "queued") {
                        request.reportSteeringResult?.(entry.id, {
                          status: "queued",
                          acpQueueId: result.queueId ?? null,
                        })
                      } else {
                        request.reportSteeringResult?.(entry.id, { status: "started" })
                      }
                    } catch (steerError: unknown) {
                      if (request.signal.aborted) break
                      request.reportSteeringResult?.(entry.id, { status: "failed" })
                      const detail = steerError instanceof Error ? steerError.message : "unknown error"
                      console.error(`Freehand steering delivery failed: ${detail.slice(0, 120)}`)
                    }
                  }
                  continue
                }
                const steered = request.consumeSteering?.() ?? []
                for (const message of steered) {
                  const text = Message.text(message)
                  if (text.trim().length === 0 || request.signal.aborted) continue
                  try {
                    await worker.sessionSteer({ sessionId, text, mode: "steer" }, request.signal)
                  } catch (steerError: unknown) {
                    if (request.signal.aborted) break
                    const detail = steerError instanceof Error ? steerError.message : "unknown error"
                    console.error(`Freehand steering delivery failed: ${detail.slice(0, 120)}`)
                  }
                }
              }
            })()
        let promptResult
        try {
          promptResult = await worker.sessionPrompt(
            { sessionId, prompt },
            request.signal,
          )
        } finally {
          steeringStopped = true
          request.registerLiveQueue?.(null)
          request.registerModelRepin?.(null)
          if (steeringPump !== undefined) {
            try {
              await steeringPump
            } catch (pumpError: unknown) {
              void pumpError
            }
          }
        }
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
