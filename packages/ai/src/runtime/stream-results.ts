import type { MediaAsset } from "../core/media.ts"
import {
  Message,
  type AssistantContentPart,
  type AssistantMessage,
  type Message as MessageType,
  type ToolResultPart,
} from "../core/message.ts"
import type { Finish, GenerationResponse, StreamEvent, Usage } from "../core/stream-event.ts"

export interface LoopStep {
  readonly message: AssistantMessage
  readonly usage?: Usage
  readonly finish: Finish
}

export interface CollectedResult<T = unknown> {
  readonly message: AssistantMessage
  readonly steps: ReadonlyArray<LoopStep>
  readonly messages: ReadonlyArray<MessageType>
  readonly usage?: Usage
  readonly finish: Finish
  readonly object?: T
}

export const collectEventsToGenerationResponse = (
  events: ReadonlyArray<StreamEvent>,
): GenerationResponse => {
  const textBuffers = new Map<string, string>()
  const textOrder: Array<string> = []
  const reasoningBuffers = new Map<string, string>()
  const reasoningOrder: Array<string> = []
  const mediaAssets: Array<MediaAsset> = []
  const toolCalls: Array<Extract<StreamEvent, { readonly type: "tool-call" }>> = []

  let finish: Finish = { reason: "stop" }
  let usage: Usage | undefined
  let explicitMessage: AssistantMessage | undefined
  let objectValue: unknown

  for (const event of events) {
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
        reasoningBuffers.set(event.id, (reasoningBuffers.get(event.id) ?? "") + event.text)
        break
      case "media":
        mediaAssets.push(event.asset)
        break
      case "tool-call":
        toolCalls.push(event)
        break
      case "finish":
        finish = event.finish
        if (event.usage !== undefined) {
          usage = event.usage
        }
        if (event.message !== undefined) {
          explicitMessage = event.message
        }
        if ("object" in event && event.object !== undefined) {
          objectValue = event.object
        }
        break
      default:
        break
    }
  }

  if (explicitMessage !== undefined) {
    return {
      message: explicitMessage,
      ...(usage !== undefined ? { usage } : {}),
      finish,
      ...(objectValue !== undefined ? { object: objectValue } : {}),
    }
  }

  const parts: Array<AssistantContentPart> = []
  for (const id of reasoningOrder) {
    const txt = reasoningBuffers.get(id) ?? ""
    if (txt.length > 0) {
      parts.push({ type: "reasoning", text: txt })
    }
  }
  for (const id of textOrder) {
    const txt = textBuffers.get(id) ?? ""
    if (txt.length > 0) {
      parts.push({ type: "text", text: txt })
    }
  }
  for (const asset of mediaAssets) {
    parts.push({ type: "media", media: asset, mediaType: asset.mediaType })
  }
  for (const tc of toolCalls) {
    parts.push({
      type: "tool-call",
      id: tc.id,
      name: tc.name,
      input: tc.input,
      ...(tc.providerExecuted !== undefined ? { providerExecuted: tc.providerExecuted } : {}),
    })
  }

  return {
    message: Message.assistant(parts),
    ...(usage !== undefined ? { usage } : {}),
    finish,
    ...(objectValue !== undefined ? { object: objectValue } : {}),
  }
}

export const collectStreamEvents = <T = unknown>(
  events: ReadonlyArray<StreamEvent>,
): CollectedResult<T> => {
  const steps: Array<LoopStep> = []
  const messages: Array<MessageType> = []
  let hasStepEvents = false
  let currentToolResults: Array<ToolResultPart> = []
  let finalMessage: AssistantMessage | undefined
  let finalFinish: Finish = { reason: "stop" }
  let finalUsage: Usage | undefined
  let finalObject: unknown

  for (const ev of events) {
    switch (ev.type) {
      case "step-start":
        hasStepEvents = true
        currentToolResults = []
        break
      case "tool-result":
        currentToolResults.push({
          type: "tool-result",
          id: ev.id,
          name: ev.name,
          output: ev.output,
          ...(ev.isError !== undefined ? { isError: ev.isError } : {}),
          ...(ev.providerExecuted !== undefined ? { providerExecuted: ev.providerExecuted } : {}),
        })
        break
      case "step-finish": {
        const msg = ev.message ?? Message.assistant([])
        steps.push({
          message: msg,
          ...(ev.usage !== undefined ? { usage: ev.usage } : {}),
          finish: ev.finish,
        })
        messages.push(msg)
        if (currentToolResults.length > 0) {
          messages.push(Message.tool(currentToolResults))
        }
        currentToolResults = []
        break
      }
      case "finish":
        finalFinish = ev.finish
        if (ev.usage !== undefined) {
          finalUsage = ev.usage
        }
        if (ev.message !== undefined) {
          finalMessage = ev.message
        }
        if ("object" in ev && ev.object !== undefined) {
          finalObject = ev.object
        }
        break
      default:
        break
    }
  }

  if (!hasStepEvents) {
    const single = collectEventsToGenerationResponse(events)
    return {
      message: single.message,
      steps: [
        {
          message: single.message,
          ...(single.usage !== undefined ? { usage: single.usage } : {}),
          finish: single.finish,
        },
      ],
      messages: [single.message],
      ...(single.usage !== undefined ? { usage: single.usage } : {}),
      finish: single.finish,
      ...(single.object !== undefined ? { object: single.object as T } : {}),
    }
  }

  const lastStep = steps[steps.length - 1]
  const resolvedMessage = finalMessage ?? lastStep?.message ?? Message.assistant([])

  return {
    message: resolvedMessage,
    steps,
    messages,
    ...(finalUsage !== undefined ? { usage: finalUsage } : {}),
    finish: finalFinish,
    ...(finalObject !== undefined ? { object: finalObject as T } : {}),
  }
}
