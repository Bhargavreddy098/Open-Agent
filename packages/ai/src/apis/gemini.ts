import { AIError, UnsupportedOperation, toAIError } from "../core/errors.ts"
import { Message, type AssistantContentPart } from "../core/message.ts"
import { deepMergeRecords } from "../core/options.ts"
import type { CompiledRequest, LLMRequest, ModelRecord } from "../core/request.ts"
import { StreamEvent, type FinishReason, type Usage } from "../core/stream-event.ts"
import { resolveEffectiveToolsAndChoice, type ToolChoice } from "../core/tool.ts"
import { Api, type ApiDefinition } from "../registry/api.ts"
import { Provider } from "../registry/provider.ts"
import {
  buildUrlWithQuery,
  joinUrlPath,
  mediaAssetToInlineData,
  normalizeJsonHeaders,
  resolveBaseCompileContext,
} from "./shared/compile-helpers.ts"
import { normalizeMidStreamError, normalizeProviderHttpError } from "./shared/error-map.ts"
import { parseSSEStream } from "./shared/sse.ts"

export interface GeminiNativeOptions extends Record<string, unknown> {
  readonly thinkingConfig?: Record<string, unknown>
  readonly safetySettings?: ReadonlyArray<Record<string, unknown>>
  readonly cachedContent?: string
}

const stripUnsupportedSchemaKeys = (schema: Record<string, unknown>): Record<string, unknown> => {
  const out: Record<string, unknown> = {}
  for (const [key, value] of Object.entries(schema)) {
    if (key === "$schema" || key === "additionalProperties") {
      continue
    }
    if (Array.isArray(value)) {
      out[key] = value.map((item) =>
        typeof item === "object" && item !== null && !Array.isArray(item)
          ? stripUnsupportedSchemaKeys(item as Record<string, unknown>)
          : item,
      )
    } else if (typeof value === "object" && value !== null) {
      out[key] = stripUnsupportedSchemaKeys(value as Record<string, unknown>)
    } else {
      out[key] = value
    }
  }
  return out
}

const mapGeminiFinishReason = (raw: string | undefined, hasToolCalls: boolean): FinishReason => {
  switch (raw) {
    case "STOP":
      return hasToolCalls ? "tool-calls" : "stop"
    case "MAX_TOKENS":
      return "length"
    case "SAFETY":
    case "RECITATION":
    case "PROHIBITED_CONTENT":
    case "BLOCKLIST":
    case "SPII":
      return "content-filter"
    default:
      return hasToolCalls ? "tool-calls" : "stop"
  }
}

const mapGeminiToolConfig = (choice: ToolChoice | undefined): unknown => {
  if (choice === undefined) {
    return undefined
  }
  if (choice === "auto") {
    return { functionCallingConfig: { mode: "AUTO" } }
  }
  if (choice === "none") {
    return { functionCallingConfig: { mode: "NONE" } }
  }
  if (choice === "required") {
    return { functionCallingConfig: { mode: "ANY" } }
  }
  return {
    functionCallingConfig: {
      mode: "ANY",
      allowedFunctionNames: [choice.name],
    },
  }
}

const mapGeminiContents = (
  request: LLMRequest<ModelRecord<"language", GeminiNativeOptions>>,
  providerId: string,
): Array<Record<string, unknown>> => {
  const contents: Array<Record<string, unknown>> = []

  for (const msg of request.messages) {
    if (msg.role === "user") {
      const parts = msg.content.map((part) => {
        if (part.type === "text") {
          return { text: part.text }
        }
        const media = mediaAssetToInlineData(part.media, providerId)
        if (media.kind === "url") {
          throw new AIError({
            reason: new UnsupportedOperation({
              message: "Gemini API does not fetch public HTTP media URLs directly; provide inline bytes/base64 or Google file ref",
              operation: "media.url",
            }),
          })
        }
        if (media.kind === "ref") {
          return { fileData: { fileUri: media.id, mimeType: media.mediaType } }
        }
        return { inlineData: { mimeType: media.mediaType, data: media.data } }
      })
      contents.push({ role: "user", parts })
      continue
    }

    if (msg.role === "assistant") {
      const parts: Array<Record<string, unknown>> = []
      for (const part of msg.content) {
        if (part.type === "reasoning") {
          if (part.redacted) {
            throw new AIError({
              reason: new UnsupportedOperation({
                message: "Gemini cannot replay redacted thinking blocks from another protocol",
                operation: "reasoning.redacted",
              }),
            })
          }
          parts.push({
            text: part.text,
            thought: true,
            ...(typeof part.native?.thoughtSignature === "string"
              ? { thoughtSignature: part.native.thoughtSignature }
              : {}),
          })
        } else if (part.type === "text") {
          parts.push({ text: part.text })
        } else if (part.type === "tool-call") {
          parts.push({
            functionCall: {
              name: part.name,
              args: typeof part.input === "object" && part.input !== null ? part.input : {},
            },
            ...(typeof part.native?.thoughtSignature === "string"
              ? { thoughtSignature: part.native.thoughtSignature }
              : {}),
          })
        }
      }
      contents.push({ role: "model", parts })
      continue
    }

    if (msg.role === "tool") {
      const parts = msg.content.map((part) => ({
        functionResponse: {
          name: part.name,
          response:
            typeof part.output === "object" && part.output !== null && !Array.isArray(part.output)
              ? part.output
              : { result: part.output },
        },
      }))
      contents.push({ role: "user", parts })
    }
  }

  return contents
}

export const compileGemini = (
  request: LLMRequest<ModelRecord<"language", GeminiNativeOptions>>,
  model: ModelRecord<"language", GeminiNativeOptions>,
  options?: { readonly redactSecrets?: boolean },
): CompiledRequest => {
  const ctx = resolveBaseCompileContext(request, options)
  const { tools, toolChoice } = resolveEffectiveToolsAndChoice(request)
  const url = joinUrlPath(ctx.baseURL, `/models/${model.id}:streamGenerateContent`)

  const generationConfig: Record<string, unknown> = {}
  if (request.maxTokens !== undefined) generationConfig.maxOutputTokens = request.maxTokens
  if (request.temperature !== undefined) generationConfig.temperature = request.temperature
  if (request.topP !== undefined) generationConfig.topP = request.topP
  if (request.topK !== undefined) generationConfig.topK = request.topK
  if (request.frequencyPenalty !== undefined) generationConfig.frequencyPenalty = request.frequencyPenalty
  if (request.presencePenalty !== undefined) generationConfig.presencePenalty = request.presencePenalty
  if (request.seed !== undefined) generationConfig.seed = request.seed
  if (request.stop !== undefined) generationConfig.stopSequences = request.stop
  if (ctx.layered.native.thinkingConfig !== undefined) {
    generationConfig.thinkingConfig = ctx.layered.native.thinkingConfig
  }

  const baseBody: Record<string, unknown> = {
    contents: mapGeminiContents(request, ctx.metadataKey),
    ...(request.system && request.system.length > 0
      ? { systemInstruction: { parts: request.system.map((s) => ({ text: s.text })) } }
      : {}),
    ...(Object.keys(generationConfig).length > 0 ? { generationConfig } : {}),
  }

  if (tools && tools.length > 0) {
    baseBody.tools = [
      {
        functionDeclarations: tools.map((t) => ({
          name: t.name,
          ...(t.description !== undefined ? { description: t.description } : {}),
          parameters: stripUnsupportedSchemaKeys(t.parameters),
        })),
      },
    ]
  }

  const mappedConfig = mapGeminiToolConfig(toolChoice)
  if (mappedConfig !== undefined) {
    baseBody.toolConfig = mappedConfig
  }

  const nativeRest: Record<string, unknown> = {}
  for (const [k, v] of Object.entries(ctx.layered.native)) {
    if (k !== "thinkingConfig" && v !== undefined) {
      nativeRest[k] = v
    }
  }

  const withNative = deepMergeRecords(baseBody, nativeRest)
  const withModelBody = deepMergeRecords(withNative, model.body ?? {})
  const finalBody = deepMergeRecords(withModelBody, ctx.layered.http.body ?? {})

  return {
    url,
    headers: ctx.headers,
    query: { alt: "sse", ...ctx.query },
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

export const Gemini: ApiDefinition<"language", GeminiNativeOptions> = Api.make<
  "language",
  GeminiNativeOptions
>({
  name: "generate-content",
  kind: "language",
  baseURL: "https://generativelanguage.googleapis.com/v1beta",
  metadataKey: "google",
  auth: Provider.apiKey(["GEMINI_API_KEY", "GOOGLE_GENERATIVE_AI_API_KEY"], {
    header: "x-goog-api-key",
    prefix: "",
  }),
  compile: compileGemini,
  async *stream(request, model, { fetch, signal }) {
    const compiled = compileGemini(request, model, { redactSecrets: false })
    const fullUrl = buildUrlWithQuery(compiled.url, compiled.query)

    try {
      const response = await fetch(fullUrl, {
        method: "POST",
        headers: normalizeJsonHeaders(compiled.headers),
        body: JSON.stringify(compiled.body),
        signal,
      })

      if (!response.ok) {
        throw await normalizeProviderHttpError(response, "google")
      }

      let textStarted = false
      let textAccum = ""
      let reasoningStarted = false
      let reasoningAccum = ""
      let reasoningSignature: string | undefined
      const toolParts: Array<Extract<AssistantContentPart, { readonly type: "tool-call" }>> = []
      let rawFinishReason: string | undefined
      let usage: Usage | undefined
      let toolCallCounter = 0

      for await (const frame of parseSSEStream(response, signal)) {
        let parsed: Record<string, unknown>
        try {
          parsed = JSON.parse(frame.data) as Record<string, unknown>
        } catch (parseErr: unknown) {
          throw toAIError(parseErr, "Invalid JSON frame in Gemini SSE stream")
        }

        if (request.includeRaw) {
          yield StreamEvent.raw(parsed)
        }

        if (parsed.error !== undefined) {
          throw normalizeMidStreamError(parsed)
        }

        const usageMeta = parsed.usageMetadata as Record<string, unknown> | undefined
        if (usageMeta && typeof usageMeta === "object") {
          usage = {
            ...(typeof usageMeta.promptTokenCount === "number"
              ? { inputTokens: usageMeta.promptTokenCount }
              : {}),
            ...(typeof usageMeta.candidatesTokenCount === "number"
              ? { outputTokens: usageMeta.candidatesTokenCount }
              : {}),
            ...(typeof usageMeta.totalTokenCount === "number"
              ? { totalTokens: usageMeta.totalTokenCount }
              : {}),
            ...(typeof usageMeta.thoughtsTokenCount === "number"
              ? { reasoningTokens: usageMeta.thoughtsTokenCount }
              : {}),
            ...(typeof usageMeta.cachedContentTokenCount === "number"
              ? { cacheReadInputTokens: usageMeta.cachedContentTokenCount }
              : {}),
            native: usageMeta,
          }
        }

        const candidates = parsed.candidates as ReadonlyArray<Record<string, unknown>> | undefined
        const candidate = candidates?.[0]
        if (!candidate) {
          continue
        }

        if (typeof candidate.finishReason === "string") {
          rawFinishReason = candidate.finishReason
        }

        const content = candidate.content as Record<string, unknown> | undefined
        const parts = content?.parts as ReadonlyArray<Record<string, unknown>> | undefined
        if (!Array.isArray(parts)) {
          continue
        }

        for (const part of parts) {
          if (part.thought === true && typeof part.text === "string") {
            if (!reasoningStarted) {
              reasoningStarted = true
              yield StreamEvent.reasoningStart({ id: "reasoning-0" })
            }
            reasoningAccum += part.text
            if (typeof part.thoughtSignature === "string") {
              reasoningSignature = part.thoughtSignature
            }
            if (part.text.length > 0) {
              yield StreamEvent.reasoningDelta({ id: "reasoning-0", text: part.text })
            }
          } else if (typeof part.text === "string") {
            if (!textStarted) {
              textStarted = true
              yield StreamEvent.textStart({ id: "text-0" })
            }
            textAccum += part.text
            if (part.text.length > 0) {
              yield StreamEvent.textDelta({ id: "text-0", text: part.text })
            }
          } else if (typeof part.functionCall === "object" && part.functionCall !== null) {
            const fc = part.functionCall as Record<string, unknown>
            const id = `gemini_call_${toolCallCounter}`
            toolCallCounter += 1
            const name = typeof fc.name === "string" ? fc.name : ""
            const args = fc.args ?? {}
            yield StreamEvent.toolCallStart({ id, name })
            yield StreamEvent.toolCall({ id, name, input: args })
            toolParts.push({
              type: "tool-call",
              id,
              name,
              input: args,
              ...(typeof part.thoughtSignature === "string"
                ? { native: { thoughtSignature: part.thoughtSignature } }
                : {}),
            })
          }
        }
      }

      if (reasoningStarted) {
        yield StreamEvent.reasoningEnd({ id: "reasoning-0" })
      }
      if (textStarted) {
        yield StreamEvent.textEnd({ id: "text-0" })
      }

      const orderedParts: Array<AssistantContentPart> = []
      if (reasoningAccum.length > 0 || reasoningSignature !== undefined) {
        orderedParts.push({
          type: "reasoning",
          text: reasoningAccum,
          ...(reasoningSignature !== undefined
            ? { native: { thoughtSignature: reasoningSignature } }
            : {}),
        })
      }
      if (textAccum.length > 0) {
        orderedParts.push({ type: "text", text: textAccum })
      }
      for (const tc of toolParts) {
        orderedParts.push(tc)
      }

      const reason = mapGeminiFinishReason(rawFinishReason, toolParts.length > 0)
      yield StreamEvent.finish({
        reason,
        ...(rawFinishReason !== undefined ? { raw: rawFinishReason } : {}),
        ...(usage !== undefined ? { usage } : {}),
        message: Message.assistant(orderedParts),
      })
    } catch (error: unknown) {
      throw toAIError(error, "Gemini execution failed")
    }
  },
})
