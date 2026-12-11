import { AIError, UnsupportedOperation, toAIError } from "../core/errors.ts"
import { Message, type AssistantContentPart } from "../core/message.ts"
import { deepMergeRecords } from "../core/options.ts"
import type { CompiledRequest, LLMRequest, ModelRecord } from "../core/request.ts"
import { StreamEvent, type FinishReason, type Usage } from "../core/stream-event.ts"
import { resolveEffectiveToolsAndChoice, type ToolChoice } from "../core/tool.ts"
import { Api, type ApiDefinition } from "../registry/api.ts"
import { Provider } from "../registry/provider.ts"
import { applyOpenAICacheFields } from "./shared/cache.ts"
import {
  buildUrlWithQuery,
  joinUrlPath,
  mediaAssetToInlineData,
  normalizeJsonHeaders,
  parseToolArgumentsSafe,
  resolveBaseCompileContext,
  stringifyToolOutput,
} from "./shared/compile-helpers.ts"
import { normalizeMidStreamError, normalizeProviderHttpError } from "./shared/error-map.ts"
import { parseSSEStream } from "./shared/sse.ts"

export interface ResponsesNativeOptions extends Record<string, unknown> {
  readonly reasoningEffort?: string
  readonly reasoningSummary?: string
  readonly store?: boolean
  readonly previousResponseId?: string
  readonly conversation?: string
  readonly include?: ReadonlyArray<string>
  readonly parallelToolCalls?: boolean
  readonly serviceTier?: string
}

const mapResponsesToolChoice = (choice: ToolChoice | undefined): unknown => {
  if (choice === undefined) {
    return undefined
  }
  if (typeof choice === "string") {
    return choice
  }
  return { type: "function", name: choice.name }
}

const mapResponsesInput = (
  request: LLMRequest<ModelRecord<"language", ResponsesNativeOptions>>,
  providerId: string,
): Array<Record<string, unknown>> => {
  const items: Array<Record<string, unknown>> = []

  for (const msg of request.messages) {
    if (msg.role === "user") {
      const content = msg.content.map((part) => {
        if (part.type === "text") {
          return { type: "input_text", text: part.text }
        }
        const media = mediaAssetToInlineData(part.media, providerId)
        if (media.kind === "ref") {
          return { type: "input_image", file_id: media.id }
        }
        const imageUrl = media.kind === "url" ? media.url : `data:${media.mediaType};base64,${media.data}`
        return { type: "input_image", image_url: imageUrl }
      })
      items.push({ type: "message", role: "user", content })
      continue
    }

    if (msg.role === "assistant") {
      const textParts: Array<Record<string, unknown>> = []
      const flushAssistantText = (): void => {
        if (textParts.length > 0) {
          items.push({ type: "message", role: "assistant", content: [...textParts] })
          textParts.length = 0
        }
      }

      for (const part of msg.content) {
        if (part.type === "reasoning") {
          flushAssistantText()
          if (part.redacted) {
            throw new AIError({
              reason: new UnsupportedOperation({
                message: "Responses cannot replay redacted thinking blocks from another protocol",
                operation: "reasoning.redacted",
              }),
            })
          }
          const nativeItem: Record<string, unknown> = {
            ...(part.native ?? {}),
            type: "reasoning",
          }
          if (part.text.length > 0 && nativeItem.summary === undefined) {
            nativeItem.summary = [{ type: "summary_text", text: part.text }]
          }
          items.push(nativeItem)
        } else if (part.type === "text") {
          textParts.push({ type: "output_text", text: part.text })
        } else if (part.type === "tool-call") {
          flushAssistantText()
          items.push({
            type: "function_call",
            call_id: part.id,
            name: part.name,
            arguments: JSON.stringify(part.input ?? {}),
          })
        }
      }
      flushAssistantText()
      continue
    }

    if (msg.role === "tool") {
      for (const part of msg.content) {
        items.push({
          type: "function_call_output",
          call_id: part.id,
          output: stringifyToolOutput(part.output),
        })
      }
    }
  }

  return items
}

const mapResponsesNative = (native: Record<string, unknown>): Record<string, unknown> => {
  const out: Record<string, unknown> = {}
  const reasoning: Record<string, unknown> =
    typeof native.reasoning === "object" && native.reasoning !== null
      ? { ...(native.reasoning as Record<string, unknown>) }
      : {}

  for (const [key, value] of Object.entries(native)) {
    if (value === undefined) {
      continue
    }
    switch (key) {
      case "reasoningEffort":
        reasoning.effort = value
        break
      case "reasoningSummary":
        reasoning.summary = value
        break
      case "reasoning":
        break
      case "previousResponseId":
        out.previous_response_id = value
        break
      case "parallelToolCalls":
        out.parallel_tool_calls = value
        break
      case "serviceTier":
        out.service_tier = value
        break
      default:
        out[key] = value
        break
    }
  }

  if (Object.keys(reasoning).length > 0) {
    out.reasoning = reasoning
  }
  return out
}

const mapResponsesUsage = (rawUsage: Record<string, unknown> | undefined): Usage | undefined => {
  if (!rawUsage || typeof rawUsage !== "object") {
    return undefined
  }
  const inputDetails = rawUsage.input_tokens_details as Record<string, unknown> | undefined
  const outputDetails = rawUsage.output_tokens_details as Record<string, unknown> | undefined
  return {
    ...(typeof rawUsage.input_tokens === "number" ? { inputTokens: rawUsage.input_tokens } : {}),
    ...(typeof rawUsage.output_tokens === "number" ? { outputTokens: rawUsage.output_tokens } : {}),
    ...(typeof rawUsage.total_tokens === "number" ? { totalTokens: rawUsage.total_tokens } : {}),
    ...(typeof outputDetails?.reasoning_tokens === "number"
      ? { reasoningTokens: outputDetails.reasoning_tokens }
      : {}),
    ...(typeof inputDetails?.cached_tokens === "number"
      ? { cacheReadInputTokens: inputDetails.cached_tokens }
      : {}),
    native: rawUsage,
  }
}

export const compileResponses = (
  request: LLMRequest<ModelRecord<"language", ResponsesNativeOptions>>,
  model: ModelRecord<"language", ResponsesNativeOptions>,
  options?: { readonly redactSecrets?: boolean },
): CompiledRequest => {
  if (request.topK !== undefined && model.api.compatibility?.supportsTopK !== true) {
    throw new AIError({
      reason: new UnsupportedOperation({
        message: "Responses does not support portable topK option",
        operation: "topK",
      }),
    })
  }

  const ctx = resolveBaseCompileContext(request, options)
  const { tools, toolChoice } = resolveEffectiveToolsAndChoice(request)
  const url = joinUrlPath(ctx.baseURL, "/responses")

  const baseBody: Record<string, unknown> = {
    model: model.id,
    input: mapResponsesInput(request, ctx.metadataKey),
    store: false,
    stream: true,
  }

  if (request.system && request.system.length > 0) {
    baseBody.instructions = request.system.map((s) => s.text).join("\n\n")
  }

  if (tools && tools.length > 0) {
    baseBody.tools = tools.map((t) => ({
      type: "function",
      name: t.name,
      ...(t.description !== undefined ? { description: t.description } : {}),
      parameters: t.parameters,
    }))
  }

  const mappedChoice = mapResponsesToolChoice(toolChoice)
  if (mappedChoice !== undefined) {
    baseBody.tool_choice = mappedChoice
  }

  // Stage 1: Portable knobs
  if (request.maxTokens !== undefined) baseBody.max_output_tokens = request.maxTokens
  if (request.temperature !== undefined) baseBody.temperature = request.temperature
  if (request.topP !== undefined) baseBody.top_p = request.topP
  if (request.seed !== undefined) baseBody.seed = request.seed
  if (request.stop !== undefined) baseBody.stop = request.stop

  // Stage 2: Affinity & Cache lifetime
  applyOpenAICacheFields(baseBody, request.cache, request.affinity)

  // Stage 3: Native options
  const withNative = deepMergeRecords(baseBody, mapResponsesNative(ctx.layered.native))

  // Stage 4: Model & HTTP body overlays
  const withModelBody = deepMergeRecords(withNative, model.body ?? {})
  const finalBody = deepMergeRecords(withModelBody, ctx.layered.http.body ?? {})

  return {
    url,
    headers: ctx.headers,
    query: ctx.query,
    body: finalBody,
    ...(ctx.layered.http.timeout !== undefined ? { timeout: ctx.layered.http.timeout } : {}),
    options: {
      portable: ctx.layered.portable,
      ...(ctx.layered.affinity !== undefined ? { affinity: ctx.layered.affinity } : {}),
      native: ctx.layered.native,
      cache: request.cache,
    },
  }
}

export const Responses: ApiDefinition<"language", ResponsesNativeOptions> = Api.make<
  "language",
  ResponsesNativeOptions
>({
  name: "responses",
  kind: "language",
  baseURL: "https://api.openai.com/v1",
  metadataKey: "openai",
  auth: Provider.apiKey("OPENAI_API_KEY"),
  compile: compileResponses,
  async *stream(request, model, { fetch, signal }) {
    const compiled = compileResponses(request, model, { redactSecrets: false })
    const fullUrl = buildUrlWithQuery(compiled.url, compiled.query)

    try {
      const response = await fetch(fullUrl, {
        method: "POST",
        headers: normalizeJsonHeaders(compiled.headers),
        body: JSON.stringify(compiled.body),
        signal,
      })

      if (!response.ok) {
        throw await normalizeProviderHttpError(response, "openai")
      }

      const textBuffers = new Map<string, string>()
      const textStarted = new Set<string>()
      const reasoningBuffers = new Map<string, string>()
      const reasoningStarted = new Set<string>()
      const reasoningNative = new Map<string, Record<string, unknown>>()
      const toolBuffers = new Map<string, { id: string; callId: string; name: string; args: string }>()
      const orderedParts: Array<AssistantContentPart> = []
      const emittedToolIds = new Set<string>()

      let finishReason: FinishReason = "stop"
      let rawStatus: string | undefined
      let finishDetail: string | undefined
      let usage: Usage | undefined
      let responseNative: Record<string, unknown> | undefined
      let sawTerminal = false

      for await (const frame of parseSSEStream(response, signal)) {
        let parsed: Record<string, unknown>
        try {
          parsed = JSON.parse(frame.data) as Record<string, unknown>
        } catch (parseErr: unknown) {
          throw toAIError(parseErr, "Invalid JSON frame in Responses SSE stream")
        }

        if (request.includeRaw) {
          yield StreamEvent.raw(parsed)
        }

        const evType = typeof parsed.type === "string" ? parsed.type : frame.event

        if (evType === "error" || parsed.error !== undefined) {
          throw normalizeMidStreamError(parsed)
        }

        if (evType === "response.failed") {
          const resp = parsed.response as Record<string, unknown> | undefined
          throw normalizeMidStreamError(
            resp?.error !== undefined ? { error: resp.error } : parsed,
            "Responses stream failed",
          )
        }

        if (evType === "response.reasoning_summary_text.delta" || evType === "response.reasoning_text.delta") {
          const itemId = typeof parsed.item_id === "string" ? parsed.item_id : "reasoning-0"
          const delta = typeof parsed.delta === "string" ? parsed.delta : ""
          if (!reasoningStarted.has(itemId)) {
            reasoningStarted.add(itemId)
            yield StreamEvent.reasoningStart({ id: itemId })
          }
          reasoningBuffers.set(itemId, (reasoningBuffers.get(itemId) ?? "") + delta)
          if (delta.length > 0) {
            yield StreamEvent.reasoningDelta({ id: itemId, text: delta })
          }
          continue
        }

        if (evType === "response.reasoning_summary_text.done" || evType === "response.reasoning_text.done") {
          const itemId = typeof parsed.item_id === "string" ? parsed.item_id : "reasoning-0"
          if (reasoningStarted.has(itemId)) {
            yield StreamEvent.reasoningEnd({ id: itemId })
            reasoningStarted.delete(itemId)
          }
          continue
        }

        if (evType === "response.output_text.delta") {
          const itemId = typeof parsed.item_id === "string" ? parsed.item_id : "text-0"
          const delta = typeof parsed.delta === "string" ? parsed.delta : ""
          if (!textStarted.has(itemId)) {
            textStarted.add(itemId)
            yield StreamEvent.textStart({ id: itemId })
          }
          textBuffers.set(itemId, (textBuffers.get(itemId) ?? "") + delta)
          if (delta.length > 0) {
            yield StreamEvent.textDelta({ id: itemId, text: delta })
          }
          continue
        }

        if (evType === "response.output_text.done") {
          const itemId = typeof parsed.item_id === "string" ? parsed.item_id : "text-0"
          if (textStarted.has(itemId)) {
            yield StreamEvent.textEnd({ id: itemId })
            textStarted.delete(itemId)
          }
          continue
        }

        if (evType === "response.output_item.added") {
          const item = parsed.item as Record<string, unknown> | undefined
          if (item?.type === "function_call") {
            const itemId = typeof item.id === "string" ? item.id : `fc_${toolBuffers.size}`
            const callId = typeof item.call_id === "string" ? item.call_id : itemId
            const name = typeof item.name === "string" ? item.name : ""
            toolBuffers.set(itemId, {
              id: itemId,
              callId,
              name,
              args: typeof item.arguments === "string" ? item.arguments : "",
            })
            yield StreamEvent.toolCallStart({ id: callId, name })
          }
          continue
        }

        if (evType === "response.function_call_arguments.delta") {
          const itemId = typeof parsed.item_id === "string" ? parsed.item_id : ""
          const delta = typeof parsed.delta === "string" ? parsed.delta : ""
          const entry = toolBuffers.get(itemId)
          if (entry) {
            entry.args += delta
            if (delta.length > 0) {
              yield StreamEvent.toolCallDelta({ id: entry.callId, delta })
            }
          }
          continue
        }

        if (evType === "response.output_item.done") {
          const item = parsed.item as Record<string, unknown> | undefined
          if (!item) {
            continue
          }
          if (item.type === "reasoning") {
            const itemId = typeof item.id === "string" ? item.id : "reasoning-0"
            if (reasoningStarted.has(itemId)) {
              yield StreamEvent.reasoningEnd({ id: itemId })
              reasoningStarted.delete(itemId)
            }
            reasoningNative.set(itemId, item)
            const summaryText =
              reasoningBuffers.get(itemId) ??
              (Array.isArray(item.summary)
                ? (item.summary as ReadonlyArray<Record<string, unknown>>)
                    .map((s) => (typeof s.text === "string" ? s.text : ""))
                    .join("")
                : "")
            orderedParts.push({
              type: "reasoning",
              text: summaryText,
              native: item,
            })
          } else if (item.type === "function_call") {
            const itemId = typeof item.id === "string" ? item.id : ""
            const existing = toolBuffers.get(itemId)
            const callId = typeof item.call_id === "string" ? item.call_id : (existing?.callId ?? itemId)
            const name = typeof item.name === "string" ? item.name : (existing?.name ?? "")
            const rawArgs =
              typeof item.arguments === "string" && item.arguments.length > 0
                ? item.arguments
                : (existing?.args ?? "")
            const input = parseToolArgumentsSafe(rawArgs)
            if (!emittedToolIds.has(callId)) {
              emittedToolIds.add(callId)
              yield StreamEvent.toolCall({ id: callId, name, input })
              orderedParts.push({
                type: "tool-call",
                id: callId,
                name,
                input,
              })
            }
          }
          continue
        }

        if (evType === "response.completed" || evType === "response.incomplete") {
          sawTerminal = true
          const resp = parsed.response as Record<string, unknown> | undefined
          rawStatus = typeof resp?.status === "string" ? resp.status : evType
          usage = mapResponsesUsage(resp?.usage as Record<string, unknown> | undefined)
          if (typeof resp?.id === "string") {
            responseNative = { responseId: resp.id }
          }
          const incompleteDetails = resp?.incomplete_details as Record<string, unknown> | undefined
          if (evType === "response.incomplete" || resp?.status === "incomplete") {
            const reason = typeof incompleteDetails?.reason === "string" ? incompleteDetails.reason : undefined
            if (reason === "max_output_tokens") {
              finishReason = "length"
            } else if (reason === "content_filter") {
              finishReason = "content-filter"
            } else {
              finishReason = "unknown"
            }
            if (reason !== undefined) {
              finishDetail = reason
            }
          } else {
            finishReason = emittedToolIds.size > 0 ? "tool-calls" : "stop"
          }
        }
      }

      for (const id of reasoningStarted) {
        yield StreamEvent.reasoningEnd({ id })
      }
      for (const id of textStarted) {
        yield StreamEvent.textEnd({ id })
      }

      // Append any text or reasoning buffers not yet placed into orderedParts
      for (const [id, txt] of reasoningBuffers) {
        if (!reasoningNative.has(id) && txt.length > 0) {
          orderedParts.unshift({ type: "reasoning", text: txt })
        }
      }
      for (const [, txt] of textBuffers) {
        if (txt.length > 0) {
          orderedParts.push({ type: "text", text: txt })
        }
      }

      if (!sawTerminal && emittedToolIds.size > 0) {
        finishReason = "tool-calls"
      }

      yield StreamEvent.finish({
        reason: finishReason,
        ...(finishDetail !== undefined ? { detail: finishDetail } : {}),
        ...(rawStatus !== undefined ? { raw: rawStatus } : {}),
        ...(usage !== undefined ? { usage } : {}),
        message: Message.assistant(orderedParts, responseNative),
      })
    } catch (error: unknown) {
      throw toAIError(error, "Responses execution failed")
    }
  },
})
