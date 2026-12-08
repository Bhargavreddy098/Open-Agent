import { AIError, UnsupportedOperation, toAIError } from "../core/errors.ts"
import { Message, type AssistantContentPart } from "../core/message.ts"
import { deepMergeRecords, type CacheHint } from "../core/options.ts"
import type { CompiledRequest, LLMRequest, ModelRecord } from "../core/request.ts"
import { StreamEvent, type FinishReason, type Usage } from "../core/stream-event.ts"
import { resolveEffectiveToolsAndChoice, type ToolChoice } from "../core/tool.ts"
import { Api, type ApiDefinition } from "../registry/api.ts"
import { Provider } from "../registry/provider.ts"
import {
  applyAnthropicCacheControl,
  type AnthropicMessagePayload,
  type AnthropicSystemBlock,
  type AnthropicToolBlock,
} from "./shared/cache.ts"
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

export interface MessagesNativeOptions extends Record<string, unknown> {
  readonly thinking?:
    | { readonly type: "enabled"; readonly budgetTokens?: number; readonly budget_tokens?: number }
    | { readonly type: "adaptive"; readonly display?: string }
    | { readonly type: "disabled" }
  readonly effort?: string
  readonly betas?: ReadonlyArray<string>
  readonly metadata?: Record<string, unknown>
}

const mapMessagesStopReason = (raw: string | undefined, hasToolUse: boolean): FinishReason => {
  switch (raw) {
    case "end_turn":
    case "stop_sequence":
      return hasToolUse ? "tool-calls" : "stop"
    case "max_tokens":
      return "length"
    case "tool_use":
      return "tool-calls"
    case "refusal":
      return "content-filter"
    default:
      return hasToolUse ? "tool-calls" : "stop"
  }
}

const mapAnthropicToolChoice = (choice: ToolChoice | undefined): unknown => {
  if (choice === undefined) {
    return undefined
  }
  switch (choice) {
    case "auto":
      return { type: "auto" }
    case "required":
      return { type: "any" }
    case "none":
      return { type: "none" }
    default:
      return { type: "tool", name: choice.name }
  }
}

const mapAnthropicNative = (native: Record<string, unknown>): Record<string, unknown> => {
  const out: Record<string, unknown> = {}
  for (const [key, value] of Object.entries(native)) {
    if (value === undefined) {
      continue
    }
    switch (key) {
      case "effort":
        out.output_config = {
          ...(typeof out.output_config === "object" && out.output_config !== null
            ? (out.output_config as Record<string, unknown>)
            : {}),
          effort: value,
        }
        break
      case "thinking":
        if (typeof value === "object" && value !== null && !Array.isArray(value)) {
          const t = value as Record<string, unknown>
          const mapped: Record<string, unknown> = { ...t }
          if (t.budgetTokens !== undefined && mapped.budget_tokens === undefined) {
            mapped.budget_tokens = t.budgetTokens
            delete mapped.budgetTokens
          }
          out.thinking = mapped
        } else {
          out.thinking = value
        }
        break
      case "betas":
        break
      default:
        out[key] = value
        break
    }
  }
  return out
}

export const compileMessages = (
  request: LLMRequest<ModelRecord<"language", MessagesNativeOptions>>,
  model: ModelRecord<"language", MessagesNativeOptions>,
  options?: { readonly redactSecrets?: boolean },
): CompiledRequest => {
  if (request.frequencyPenalty !== undefined) {
    throw new AIError({
      reason: new UnsupportedOperation({
        message: "Messages API does not support frequencyPenalty",
        operation: "frequencyPenalty",
      }),
    })
  }
  if (request.presencePenalty !== undefined) {
    throw new AIError({
      reason: new UnsupportedOperation({
        message: "Messages API does not support presencePenalty",
        operation: "presencePenalty",
      }),
    })
  }
  if (request.seed !== undefined) {
    throw new AIError({
      reason: new UnsupportedOperation({
        message: "Messages API does not support seed",
        operation: "seed",
      }),
    })
  }

  const ctx = resolveBaseCompileContext(request, options)
  const { tools, toolChoice } = resolveEffectiveToolsAndChoice(request)
  const url = joinUrlPath(ctx.baseURL, "/messages")

  const headers = normalizeJsonHeaders(
    { "anthropic-version": "2023-06-01" },
    ctx.headers,
  )
  const betas = ctx.layered.native.betas as ReadonlyArray<string> | undefined
  if (Array.isArray(betas) && betas.length > 0) {
    headers["anthropic-beta"] = betas.join(",")
  }

  const systemBlocks: Array<AnthropicSystemBlock> = []
  const systemManualHints: Array<CacheHint | undefined> = []
  if (request.system && request.system.length > 0) {
    for (const part of request.system) {
      systemBlocks.push({ type: "text", text: part.text })
      systemManualHints.push(part.cache)
    }
  }

  const toolBlocks: Array<AnthropicToolBlock> = []
  const toolManualHints: Array<CacheHint | undefined> = []
  if (tools && tools.length > 0) {
    for (const tool of tools) {
      toolBlocks.push({
        name: tool.name,
        ...(tool.description !== undefined ? { description: tool.description } : {}),
        input_schema: tool.parameters,
      })
      toolManualHints.push(tool.cache)
    }
  }

  const anthropicMessages: Array<AnthropicMessagePayload> = []
  const messagePartManualHints: Array<Array<CacheHint | undefined>> = []

  const appendRoleBlocks = (
    role: "user" | "assistant",
    blocks: Array<Record<string, unknown>>,
    hints: Array<CacheHint | undefined>,
  ): void => {
    const prev = anthropicMessages[anthropicMessages.length - 1]
    if (prev && prev.role === role) {
      prev.content.push(...blocks)
      messagePartManualHints[messagePartManualHints.length - 1]!.push(...hints)
      return
    }
    anthropicMessages.push({ role, content: blocks })
    messagePartManualHints.push(hints)
  }

  for (const msg of request.messages) {
    if (msg.role === "user") {
      const blocks: Array<Record<string, unknown>> = []
      const hints: Array<CacheHint | undefined> = []
      for (const part of msg.content) {
        if (part.type === "text") {
          blocks.push({ type: "text", text: part.text })
          hints.push(part.cache)
        } else {
          const media = mediaAssetToInlineData(part.media, ctx.metadataKey)
          if (media.kind === "ref") {
            blocks.push({
              type: media.mediaType === "application/pdf" ? "document" : "image",
              source: { type: "file", file_id: media.id },
            })
          } else if (media.kind === "url") {
            blocks.push({
              type: media.mediaType === "application/pdf" ? "document" : "image",
              source: { type: "url", url: media.url },
            })
          } else {
            blocks.push({
              type: media.mediaType === "application/pdf" ? "document" : "image",
              source: { type: "base64", media_type: media.mediaType, data: media.data },
            })
          }
          hints.push(undefined)
        }
      }
      appendRoleBlocks("user", blocks, hints)
      continue
    }

    if (msg.role === "assistant") {
      const blocks: Array<Record<string, unknown>> = []
      const hints: Array<CacheHint | undefined> = []
      for (const part of msg.content) {
        if (part.type === "reasoning") {
          if (part.redacted) {
            const data =
              typeof part.native?.data === "string" ? part.native.data : part.text
            blocks.push({ type: "redacted_thinking", data })
          } else {
            blocks.push({
              type: "thinking",
              thinking: part.text,
              ...(part.signature !== undefined ? { signature: part.signature } : {}),
            })
          }
          hints.push(undefined)
        } else if (part.type === "text") {
          blocks.push({ type: "text", text: part.text })
          hints.push(part.cache)
        } else if (part.type === "tool-call") {
          blocks.push({
            type: "tool_use",
            id: part.id,
            name: part.name,
            input: typeof part.input === "object" && part.input !== null ? part.input : {},
          })
          hints.push(undefined)
        }
      }
      appendRoleBlocks("assistant", blocks, hints)
      continue
    }

    if (msg.role === "tool") {
      const blocks: Array<Record<string, unknown>> = []
      const hints: Array<CacheHint | undefined> = []
      for (const part of msg.content) {
        blocks.push({
          type: "tool_result",
          tool_use_id: part.id,
          content: stringifyToolOutput(part.output),
          ...(part.isError ? { is_error: true } : {}),
        })
        hints.push(part.cache)
      }
      appendRoleBlocks("user", blocks, hints)
    }
  }

  applyAnthropicCacheControl(
    {
      tools: toolBlocks,
      system: systemBlocks,
      messages: anthropicMessages,
      toolManualHints,
      systemManualHints,
      messagePartManualHints,
    },
    request.cache,
  )

  const modelOutputLimit =
    typeof model.limits?.output === "number" && model.limits.output > 0
      ? model.limits.output
      : undefined
  const defaultMaxTokens = modelOutputLimit ?? 4096

  const baseBody: Record<string, unknown> = {
    model: model.id,
    max_tokens: request.maxTokens ?? defaultMaxTokens,
    messages: anthropicMessages,
    stream: true,
    ...(systemBlocks.length > 0 ? { system: systemBlocks } : {}),
    ...(toolBlocks.length > 0 ? { tools: toolBlocks } : {}),
  }

  const mappedChoice = mapAnthropicToolChoice(toolChoice)
  if (mappedChoice !== undefined) {
    baseBody.tool_choice = mappedChoice
  }

  // Stage 1: Remaining portable knobs
  if (request.temperature !== undefined) baseBody.temperature = request.temperature
  if (request.topP !== undefined) baseBody.top_p = request.topP
  if (request.topK !== undefined) baseBody.top_k = request.topK
  if (request.stop !== undefined) baseBody.stop_sequences = request.stop

  // Stage 3: Native options
  const withNative = deepMergeRecords(baseBody, mapAnthropicNative(ctx.layered.native))

  // Stage 4: Model & HTTP body overlays
  const withModelBody = deepMergeRecords(withNative, model.body ?? {})
  const finalBody = deepMergeRecords(withModelBody, ctx.layered.http.body ?? {})

  return {
    url,
    headers,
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

export const Messages: ApiDefinition<"language", MessagesNativeOptions> = Api.make<
  "language",
  MessagesNativeOptions
>({
  name: "messages",
  kind: "language",
  baseURL: "https://api.anthropic.com/v1",
  metadataKey: "anthropic",
  auth: Provider.apiKey("ANTHROPIC_API_KEY", {
    header: "x-api-key",
    prefix: "",
    authToken: true,
  }),
  compile: compileMessages,
  async *stream(request, model, { fetch, signal }) {
    const compiled = compileMessages(request, model, { redactSecrets: false })
    const fullUrl = buildUrlWithQuery(compiled.url, compiled.query)

    try {
      const response = await fetch(fullUrl, {
        method: "POST",
        headers: normalizeJsonHeaders(compiled.headers),
        body: JSON.stringify(compiled.body),
        signal,
      })

      if (!response.ok) {
        throw await normalizeProviderHttpError(response, "anthropic")
      }

      const blocks = new Map<
        number,
        | { readonly kind: "text"; readonly id: string; text: string }
        | { readonly kind: "thinking"; readonly id: string; text: string; signature: string }
        | { readonly kind: "redacted_thinking"; readonly data: string }
        | { readonly kind: "tool_use"; readonly id: string; readonly name: string; args: string }
      >()

      const orderedParts: Array<AssistantContentPart> = []
      let inputTokens: number | undefined
      let outputTokens: number | undefined
      let cacheReadInputTokens: number | undefined
      let cacheWriteInputTokens: number | undefined
      let rawUsageObj: Record<string, unknown> = {}
      let stopReason: string | undefined
      let hasToolUse = false

      for await (const frame of parseSSEStream(response, signal)) {
        let parsed: Record<string, unknown>
        try {
          parsed = JSON.parse(frame.data) as Record<string, unknown>
        } catch (parseErr: unknown) {
          throw toAIError(parseErr, "Invalid JSON frame in Anthropic Messages SSE stream")
        }

        if (request.includeRaw) {
          yield StreamEvent.raw(parsed)
        }

        const evType = typeof parsed.type === "string" ? parsed.type : frame.event

        if (evType === "error" || parsed.error !== undefined) {
          throw normalizeMidStreamError(parsed)
        }

        if (evType === "message_start") {
          const msg = parsed.message as Record<string, unknown> | undefined
          const u = msg?.usage as Record<string, unknown> | undefined
          if (u && typeof u === "object") {
            rawUsageObj = { ...rawUsageObj, ...u }
            if (typeof u.input_tokens === "number") inputTokens = u.input_tokens
            if (typeof u.cache_read_input_tokens === "number") {
              cacheReadInputTokens = u.cache_read_input_tokens
            }
            if (typeof u.cache_creation_input_tokens === "number") {
              cacheWriteInputTokens = u.cache_creation_input_tokens
            }
          }
          continue
        }

        if (evType === "content_block_start") {
          const index = typeof parsed.index === "number" ? parsed.index : 0
          const cb = parsed.content_block as Record<string, unknown> | undefined
          if (!cb) {
            continue
          }
          if (cb.type === "text") {
            const id = `text-${index}`
            const initialText = typeof cb.text === "string" ? cb.text : ""
            blocks.set(index, { kind: "text", id, text: initialText })
            yield StreamEvent.textStart({ id })
            if (initialText.length > 0) {
              yield StreamEvent.textDelta({ id, text: initialText })
            }
          } else if (cb.type === "thinking") {
            const id = `reasoning-${index}`
            const initialThinking = typeof cb.thinking === "string" ? cb.thinking : ""
            const initialSig = typeof cb.signature === "string" ? cb.signature : ""
            blocks.set(index, {
              kind: "thinking",
              id,
              text: initialThinking,
              signature: initialSig,
            })
            yield StreamEvent.reasoningStart({ id })
            if (initialThinking.length > 0) {
              yield StreamEvent.reasoningDelta({ id, text: initialThinking })
            }
          } else if (cb.type === "redacted_thinking") {
            blocks.set(index, {
              kind: "redacted_thinking",
              data: typeof cb.data === "string" ? cb.data : "",
            })
          } else if (cb.type === "tool_use") {
            const id = typeof cb.id === "string" ? cb.id : `tool_${index}`
            const name = typeof cb.name === "string" ? cb.name : ""
            hasToolUse = true
            blocks.set(index, { kind: "tool_use", id, name, args: "" })
            yield StreamEvent.toolCallStart({ id, name })
          }
          continue
        }

        if (evType === "content_block_delta") {
          const index = typeof parsed.index === "number" ? parsed.index : 0
          const delta = parsed.delta as Record<string, unknown> | undefined
          const block = blocks.get(index)
          if (!delta || !block) {
            continue
          }
          if (delta.type === "text_delta" && block.kind === "text") {
            const txt = typeof delta.text === "string" ? delta.text : ""
            block.text += txt
            if (txt.length > 0) {
              yield StreamEvent.textDelta({ id: block.id, text: txt })
            }
          } else if (delta.type === "thinking_delta" && block.kind === "thinking") {
            const txt = typeof delta.thinking === "string" ? delta.thinking : ""
            block.text += txt
            if (txt.length > 0) {
              yield StreamEvent.reasoningDelta({ id: block.id, text: txt })
            }
          } else if (delta.type === "signature_delta" && block.kind === "thinking") {
            const sig = typeof delta.signature === "string" ? delta.signature : ""
            block.signature += sig
          } else if (delta.type === "input_json_delta" && block.kind === "tool_use") {
            const partialJson = typeof delta.partial_json === "string" ? delta.partial_json : ""
            block.args += partialJson
            if (partialJson.length > 0) {
              yield StreamEvent.toolCallDelta({ id: block.id, delta: partialJson })
            }
          }
          continue
        }

        if (evType === "content_block_stop") {
          const index = typeof parsed.index === "number" ? parsed.index : 0
          const block = blocks.get(index)
          if (!block) {
            continue
          }
          blocks.delete(index)
          if (block.kind === "text") {
            yield StreamEvent.textEnd({ id: block.id })
            if (block.text.length > 0) {
              orderedParts.push({ type: "text", text: block.text })
            }
          } else if (block.kind === "thinking") {
            yield StreamEvent.reasoningEnd({ id: block.id })
            orderedParts.push({
              type: "reasoning",
              text: block.text,
              ...(block.signature.length > 0 ? { signature: block.signature } : {}),
            })
          } else if (block.kind === "redacted_thinking") {
            orderedParts.push({
              type: "reasoning",
              text: "",
              redacted: true,
              native: { data: block.data },
            })
          } else if (block.kind === "tool_use") {
            const input = parseToolArgumentsSafe(block.args)
            yield StreamEvent.toolCall({ id: block.id, name: block.name, input })
            orderedParts.push({
              type: "tool-call",
              id: block.id,
              name: block.name,
              input,
            })
          }
          continue
        }

        if (evType === "message_delta") {
          const delta = parsed.delta as Record<string, unknown> | undefined
          if (typeof delta?.stop_reason === "string") {
            stopReason = delta.stop_reason
          }
          const u = parsed.usage as Record<string, unknown> | undefined
          if (u && typeof u === "object") {
            rawUsageObj = { ...rawUsageObj, ...u }
            if (typeof u.output_tokens === "number") outputTokens = u.output_tokens
            if (typeof u.input_tokens === "number") inputTokens = u.input_tokens
            if (typeof u.cache_read_input_tokens === "number") {
              cacheReadInputTokens = u.cache_read_input_tokens
            }
            if (typeof u.cache_creation_input_tokens === "number") {
              cacheWriteInputTokens = u.cache_creation_input_tokens
            }
          }
        }
      }

      // Close any unclosed blocks if stream ended abruptly
      for (const [, block] of blocks) {
        if (block.kind === "text") {
          yield StreamEvent.textEnd({ id: block.id })
          if (block.text.length > 0) orderedParts.push({ type: "text", text: block.text })
        } else if (block.kind === "thinking") {
          yield StreamEvent.reasoningEnd({ id: block.id })
          orderedParts.push({
            type: "reasoning",
            text: block.text,
            ...(block.signature.length > 0 ? { signature: block.signature } : {}),
          })
        } else if (block.kind === "tool_use") {
          const input = parseToolArgumentsSafe(block.args)
          yield StreamEvent.toolCall({ id: block.id, name: block.name, input })
          orderedParts.push({ type: "tool-call", id: block.id, name: block.name, input })
        }
      }

      const totalTokens =
        inputTokens !== undefined && outputTokens !== undefined
          ? inputTokens + outputTokens
          : undefined

      const usage: Usage | undefined =
        Object.keys(rawUsageObj).length > 0
          ? {
              ...(inputTokens !== undefined ? { inputTokens } : {}),
              ...(outputTokens !== undefined ? { outputTokens } : {}),
              ...(totalTokens !== undefined ? { totalTokens } : {}),
              ...(cacheReadInputTokens !== undefined ? { cacheReadInputTokens } : {}),
              ...(cacheWriteInputTokens !== undefined ? { cacheWriteInputTokens } : {}),
              native: rawUsageObj,
            }
          : undefined

      const reason = mapMessagesStopReason(stopReason, hasToolUse)
      yield StreamEvent.finish({
        reason,
        ...(stopReason !== undefined ? { raw: stopReason } : {}),
        ...(usage !== undefined ? { usage } : {}),
        message: Message.assistant(orderedParts),
      })
    } catch (error: unknown) {
      throw toAIError(error, "Messages execution failed")
    }
  },
})
