import { AIError, UnsupportedOperation, toAIError } from "../core/errors.ts"
import { Message, type AssistantContentPart } from "../core/message.ts"
import { deepMergeRecords } from "../core/options.ts"
import type { CompiledRequest, LLMRequest, ModelRecord } from "../core/request.ts"
import { Provider } from "../registry/provider.ts"
import { StreamEvent, type FinishReason, type Usage } from "../core/stream-event.ts"
import { resolveEffectiveToolsAndChoice, type ToolChoice } from "../core/tool.ts"
import { Api, type ApiDefinition } from "../registry/api.ts"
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

export interface ChatCompletionsNativeOptions extends Record<string, unknown> {
  readonly reasoningEffort?: string
  readonly parallelToolCalls?: boolean
  readonly serviceTier?: string
  readonly user?: string
  readonly store?: boolean
}

const mapFinishReason = (raw: string | undefined, hasToolCalls: boolean): FinishReason => {
  switch (raw) {
    case "stop":
      return hasToolCalls ? "tool-calls" : "stop"
    case "length":
      return "length"
    case "tool_calls":
    case "function_call":
      return "tool-calls"
    case "content_filter":
      return "content-filter"
    default:
      return hasToolCalls ? "tool-calls" : "stop"
  }
}

const mapChatToolChoice = (choice: ToolChoice | undefined): unknown => {
  if (choice === undefined) {
    return undefined
  }
  if (typeof choice === "string") {
    return choice
  }
  return { type: "function", function: { name: choice.name } }
}

const mapChatMessages = (
  request: LLMRequest<ModelRecord<"language", ChatCompletionsNativeOptions>>,
  providerId: string,
): Array<Record<string, unknown>> => {
  const out: Array<Record<string, unknown>> = []

  if (request.system && request.system.length > 0) {
    out.push({
      role: "system",
      content: request.system.map((part) => part.text).join("\n\n"),
    })
  }

  for (const msg of request.messages) {
    if (msg.role === "user") {
      if (msg.content.length === 1 && msg.content[0]?.type === "text") {
        out.push({ role: "user", content: msg.content[0].text })
        continue
      }
      const parts = msg.content.map((part) => {
        if (part.type === "text") {
          return { type: "text", text: part.text }
        }
        const media = mediaAssetToInlineData(part.media, providerId)
        if (media.kind === "ref") {
          throw new AIError({
            reason: new UnsupportedOperation({
              message: "ChatCompletions does not support provider file ref parts in user messages",
              operation: "media.ref",
            }),
          })
        }
        const url = media.kind === "url" ? media.url : `data:${media.mediaType};base64,${media.data}`
        return { type: "image_url", image_url: { url } }
      })
      out.push({ role: "user", content: parts })
      continue
    }

    if (msg.role === "assistant") {
      let text = ""
      let reasoning = ""
      const toolCalls: Array<Record<string, unknown>> = []

      for (const part of msg.content) {
        if (part.type === "text") {
          text += part.text
        } else if (part.type === "reasoning") {
          if (part.redacted) {
            throw new AIError({
              reason: new UnsupportedOperation({
                message: "ChatCompletions cannot replay redacted thinking blocks from another protocol",
                operation: "reasoning.redacted",
              }),
            })
          }
          reasoning += part.text
        } else if (part.type === "tool-call") {
          toolCalls.push({
            id: part.id,
            type: "function",
            function: {
              name: part.name,
              arguments: JSON.stringify(part.input ?? {}),
            },
          })
        }
      }

      const item: Record<string, unknown> = {
        role: "assistant",
        content: text.length > 0 ? text : null,
        ...(reasoning.length > 0 ? { reasoning_content: reasoning } : {}),
        ...(toolCalls.length > 0 ? { tool_calls: toolCalls } : {}),
      }
      out.push(item)
      continue
    }

    if (msg.role === "tool") {
      for (const part of msg.content) {
        out.push({
          role: "tool",
          tool_call_id: part.id,
          content: stringifyToolOutput(part.output),
        })
      }
    }
  }

  return out
}

const mapChatNativeFields = (native: Record<string, unknown>): Record<string, unknown> => {
  const out: Record<string, unknown> = {}
  for (const [key, value] of Object.entries(native)) {
    if (value === undefined) {
      continue
    }
    switch (key) {
      case "reasoningEffort":
        out.reasoning_effort = value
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
  return out
}

export const compileChatCompletions = (
  request: LLMRequest<ModelRecord<"language", ChatCompletionsNativeOptions>>,
  model: ModelRecord<"language", ChatCompletionsNativeOptions>,
  options?: { readonly redactSecrets?: boolean },
): CompiledRequest => {
  if (request.topK !== undefined && model.api.compatibility?.supportsTopK !== true) {
    throw new AIError({
      reason: new UnsupportedOperation({
        message: "ChatCompletions does not support portable topK option",
        operation: "topK",
      }),
    })
  }

  const ctx = resolveBaseCompileContext(request, options)
  const { tools, toolChoice } = resolveEffectiveToolsAndChoice(request)
  const url = joinUrlPath(ctx.baseURL, "/chat/completions")

  const baseBody: Record<string, unknown> = {
    model: model.id,
    messages: mapChatMessages(request, ctx.metadataKey),
    stream: true,
    ...(model.api.compatibility?.includeUsage !== false
      ? { stream_options: { include_usage: true } }
      : {}),
  }

  if (tools && tools.length > 0) {
    baseBody.tools = tools.map((t) => ({
      type: "function",
      function: {
        name: t.name,
        ...(t.description !== undefined ? { description: t.description } : {}),
        parameters: t.parameters,
      },
    }))
  }
  const mappedChoice = mapChatToolChoice(toolChoice)
  if (mappedChoice !== undefined) {
    baseBody.tool_choice = mappedChoice
  }

  // Stage 1: Portable knobs
  if (request.maxTokens !== undefined) baseBody.max_tokens = request.maxTokens
  if (request.temperature !== undefined) baseBody.temperature = request.temperature
  if (request.topP !== undefined) baseBody.top_p = request.topP
  if (request.topK !== undefined) baseBody.top_k = request.topK
  if (request.frequencyPenalty !== undefined) baseBody.frequency_penalty = request.frequencyPenalty
  if (request.presencePenalty !== undefined) baseBody.presence_penalty = request.presencePenalty
  if (request.seed !== undefined) baseBody.seed = request.seed
  if (request.stop !== undefined) baseBody.stop = request.stop

  // Stage 2: Affinity & Cache lifetime
  applyOpenAICacheFields(baseBody, request.cache, request.affinity)

  // Stage 3: Native options
  const withNative = deepMergeRecords(baseBody, mapChatNativeFields(ctx.layered.native))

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

export const ChatCompletions: ApiDefinition<"language", ChatCompletionsNativeOptions> = Api.make<
  "language",
  ChatCompletionsNativeOptions
>({
  name: "chat-completions",
  kind: "language",
  baseURL: "https://api.openai.com/v1",
  metadataKey: "openai",
  auth: Provider.apiKey("OPENAI_API_KEY"),
  compile: compileChatCompletions,
  async *stream(request, model, { fetch, signal }) {
    const compiled = compileChatCompletions(request, model, { redactSecrets: false })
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

      let textStarted = false
      let textAccum = ""
      let reasoningStarted = false
      let reasoningAccum = ""
      let rawFinishReason: string | undefined
      let usage: Usage | undefined

      const toolCalls = new Map<
        number,
        { id: string; name: string; args: string; started: boolean }
      >()

      for await (const frame of parseSSEStream(response, signal)) {
        let parsed: Record<string, unknown>
        try {
          parsed = JSON.parse(frame.data) as Record<string, unknown>
        } catch (parseErr: unknown) {
          throw toAIError(parseErr, "Invalid JSON frame in ChatCompletions SSE stream")
        }

        if (request.includeRaw) {
          yield StreamEvent.raw(parsed)
        }

        if (parsed.error !== undefined) {
          throw normalizeMidStreamError(parsed)
        }

        const rawUsage = parsed.usage as Record<string, unknown> | undefined
        if (rawUsage && typeof rawUsage === "object") {
          const promptDetails = rawUsage.prompt_tokens_details as Record<string, unknown> | undefined
          const completionDetails = rawUsage.completion_tokens_details as Record<string, unknown> | undefined
          usage = {
            ...(typeof rawUsage.prompt_tokens === "number" ? { inputTokens: rawUsage.prompt_tokens } : {}),
            ...(typeof rawUsage.completion_tokens === "number" ? { outputTokens: rawUsage.completion_tokens } : {}),
            ...(typeof rawUsage.total_tokens === "number" ? { totalTokens: rawUsage.total_tokens } : {}),
            ...(typeof completionDetails?.reasoning_tokens === "number"
              ? { reasoningTokens: completionDetails.reasoning_tokens }
              : {}),
            ...(typeof promptDetails?.cached_tokens === "number"
              ? { cacheReadInputTokens: promptDetails.cached_tokens }
              : {}),
            ...(typeof rawUsage.cache_creation_input_tokens === "number"
              ? { cacheWriteInputTokens: rawUsage.cache_creation_input_tokens }
              : {}),
            native: rawUsage,
          }
        }

        const choices = parsed.choices as ReadonlyArray<Record<string, unknown>> | undefined
        const choice = choices?.[0]
        if (!choice) {
          continue
        }

        if (typeof choice.finish_reason === "string") {
          rawFinishReason = choice.finish_reason
        }

        const delta = choice.delta as Record<string, unknown> | undefined
        if (!delta) {
          continue
        }

        const reasoningChunk =
          typeof delta.reasoning_content === "string"
            ? delta.reasoning_content
            : typeof delta.reasoning === "string"
              ? delta.reasoning
              : undefined

        if (reasoningChunk !== undefined && reasoningChunk.length > 0) {
          if (!reasoningStarted) {
            reasoningStarted = true
            yield StreamEvent.reasoningStart({ id: "reasoning-0" })
          }
          reasoningAccum += reasoningChunk
          yield StreamEvent.reasoningDelta({ id: "reasoning-0", text: reasoningChunk })
        }

        if (typeof delta.content === "string" && delta.content.length > 0) {
          if (!textStarted) {
            textStarted = true
            yield StreamEvent.textStart({ id: "text-0" })
          }
          textAccum += delta.content
          yield StreamEvent.textDelta({ id: "text-0", text: delta.content })
        }

        const deltaTools = delta.tool_calls as ReadonlyArray<Record<string, unknown>> | undefined
        if (Array.isArray(deltaTools)) {
          for (const dt of deltaTools) {
            const index = typeof dt.index === "number" ? dt.index : 0
            let entry = toolCalls.get(index)
            const fn = dt.function as Record<string, unknown> | undefined
            if (!entry) {
              entry = {
                id: typeof dt.id === "string" ? dt.id : `call_${index}`,
                name: typeof fn?.name === "string" ? fn.name : "",
                args: "",
                started: false,
              }
              toolCalls.set(index, entry)
            } else {
              if (typeof dt.id === "string" && dt.id.length > 0) {
                entry.id = dt.id
              }
              if (typeof fn?.name === "string" && fn.name.length > 0) {
                entry.name = fn.name
              }
            }

            if (!entry.started && entry.name.length > 0) {
              entry.started = true
              yield StreamEvent.toolCallStart({ id: entry.id, name: entry.name })
            }

            if (typeof fn?.arguments === "string" && fn.arguments.length > 0) {
              entry.args += fn.arguments
              yield StreamEvent.toolCallDelta({ id: entry.id, delta: fn.arguments })
            }
          }
        }
      }

      if (reasoningStarted) {
        yield StreamEvent.reasoningEnd({ id: "reasoning-0" })
      }
      if (textStarted) {
        yield StreamEvent.textEnd({ id: "text-0" })
      }

      const orderedIndices = [...toolCalls.keys()].sort((a, b) => a - b)
      const finalizedCalls: Array<{ readonly id: string; readonly name: string; readonly input: unknown }> = []

      for (const idx of orderedIndices) {
        const entry = toolCalls.get(idx)!
        const parsedInput = parseToolArgumentsSafe(entry.args)
        finalizedCalls.push({ id: entry.id, name: entry.name, input: parsedInput })
        yield StreamEvent.toolCall({ id: entry.id, name: entry.name, input: parsedInput })
      }

      const parts: Array<AssistantContentPart> = []
      if (reasoningAccum.length > 0) {
        parts.push({ type: "reasoning", text: reasoningAccum })
      }
      if (textAccum.length > 0) {
        parts.push({ type: "text", text: textAccum })
      }
      for (const tc of finalizedCalls) {
        parts.push({ type: "tool-call", id: tc.id, name: tc.name, input: tc.input })
      }

      const reason = mapFinishReason(rawFinishReason, finalizedCalls.length > 0)
      yield StreamEvent.finish({
        reason,
        ...(rawFinishReason !== undefined ? { raw: rawFinishReason } : {}),
        ...(usage !== undefined ? { usage } : {}),
        message: Message.assistant(parts),
      })
    } catch (error: unknown) {
      throw toAIError(error, "ChatCompletions execution failed")
    }
  },
})
