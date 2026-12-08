import { AIError, InvalidRequest, UnsupportedOperation } from "../../core/errors.ts"
import type { MediaAsset } from "../../core/media.ts"
import { layerRequestOptions, type LayeredOptions } from "../../core/options.ts"
import {
  resolveSecretForRequest,
  type LLMRequest,
  type ModelRecord,
  type ProviderAuthConfig,
} from "../../core/request.ts"
import { Secret } from "../../core/secret.ts"

const INVALID_TOOL_INPUT_SYMBOL = Symbol.for("@openagent/ai/invalid-tool-json")

export interface InvalidToolJsonMeta {
  readonly raw: string
  readonly error: string
}

const invalidToolInputMap = new WeakMap<object, InvalidToolJsonMeta>()

export const createInvalidToolJsonValue = (raw: string, error: string): unknown => {
  const marker: Record<string | symbol, unknown> = {
    raw,
    error,
  }
  Object.defineProperty(marker, INVALID_TOOL_INPUT_SYMBOL, {
    value: true,
    enumerable: false,
  })
  invalidToolInputMap.set(marker, { raw, error })
  return marker
}

export const getInvalidToolJsonMeta = (value: unknown): InvalidToolJsonMeta | undefined => {
  if (typeof value !== "object" || value === null) {
    return undefined
  }
  return invalidToolInputMap.get(value)
}

export const parseToolArgumentsSafe = (rawArgs: string): unknown => {
  const trimmed = rawArgs.trim()
  if (trimmed.length === 0) {
    return {}
  }
  try {
    return JSON.parse(trimmed) as unknown
  } catch (error: unknown) {
    const msg = error instanceof Error ? error.message : String(error)
    return createInvalidToolJsonValue(rawArgs, msg)
  }
}

export const joinUrlPath = (baseURL: string, path: string): string => {
  const cleanBase = baseURL.replace(/\/+$/, "")
  const cleanPath = path.startsWith("/") ? path : `/${path}`
  return `${cleanBase}${cleanPath}`
}

export const buildUrlWithQuery = (
  url: string,
  query: Record<string, string | number | boolean>,
): string => {
  const entries = Object.entries(query)
  if (entries.length === 0) {
    return url
  }
  const parsed = new URL(url)
  for (const [key, val] of entries) {
    parsed.searchParams.set(key, String(val))
  }
  return parsed.toString()
}

export const resolveBaseCompileContext = (
  request: LLMRequest<ModelRecord<"language", Record<string, unknown>>>,
  options?: { readonly redactSecrets?: boolean },
): {
  readonly baseURL: string
  readonly headers: Record<string, string>
  readonly query: Record<string, string | number | boolean>
  readonly layered: LayeredOptions
  readonly metadataKey: string
} => {
  const model = request.model
  const baseURL = model.requireBaseURL ? model.baseURL : (model.baseURL ?? model.api.baseURL)
  if (baseURL === undefined || baseURL.length === 0) {
    throw new AIError({
      reason: new InvalidRequest({
        message: `Provider "${model.provider}" requires a baseURL`,
        parameter: "baseURL",
      }),
    })
  }

  const portable = {
    ...(request.maxTokens !== undefined ? { maxTokens: request.maxTokens } : {}),
    ...(request.temperature !== undefined ? { temperature: request.temperature } : {}),
    ...(request.topP !== undefined ? { topP: request.topP } : {}),
    ...(request.topK !== undefined ? { topK: request.topK } : {}),
    ...(request.frequencyPenalty !== undefined ? { frequencyPenalty: request.frequencyPenalty } : {}),
    ...(request.presencePenalty !== undefined ? { presencePenalty: request.presencePenalty } : {}),
    ...(request.seed !== undefined ? { seed: request.seed } : {}),
    ...(request.stop !== undefined ? { stop: request.stop } : {}),
  }

  const layered = layerRequestOptions({
    portable,
    ...(request.affinity !== undefined ? { affinity: request.affinity } : {}),
    ...(request.native !== undefined ? { native: request.native } : {}),
    ...(request.http !== undefined ? { http: request.http } : {}),
    ...(model.api.options !== undefined ? { apiOptions: model.api.options } : {}),
    ...(model.native !== undefined ? { modelNative: model.native } : {}),
    ...(model.api.http !== undefined ? { apiHttp: model.api.http } : {}),
    ...(model.http !== undefined ? { modelHttp: model.http } : {}),
  })

  const { secret, authConfig, isAuthToken } = resolveSecretForRequest(request)
  const authHeaders = resolveAuthHeaderRecord(
    secret,
    authConfig,
    options?.redactSecrets ?? true,
    isAuthToken,
  )

  const headers: Record<string, string> = {
    "content-type": "application/json",
    ...authHeaders,
    ...(model.headers ?? {}),
    ...(layered.http.headers ?? {}),
  }

  const query: Record<string, string | number | boolean> = {
    ...(model.api.query ?? {}),
    ...(layered.http.query ?? {}),
  }

  return {
    baseURL,
    headers,
    query,
    layered,
    metadataKey: model.api.metadataKey ?? model.provider,
  }
}

const resolveAuthHeaderRecord = (
  secret: Secret | false | undefined,
  authConfig: ProviderAuthConfig | false | undefined,
  redact: boolean,
  isAuthToken?: boolean,
): Record<string, string> => {
  if (secret === false || secret === undefined || authConfig === false) {
    return {}
  }
  const headerName = isAuthToken ? "authorization" : (authConfig?.header ?? "authorization")
  const prefix = isAuthToken ? "Bearer " : (authConfig?.prefix ?? "Bearer ")
  const token = redact ? String(secret) : Secret.value(secret)
  return { [headerName]: `${prefix}${token}` }
}

export const mediaAssetToInlineData = (
  asset: MediaAsset,
  expectedProvider: string,
): { readonly kind: "base64"; readonly data: string; readonly mediaType: string } | { readonly kind: "url"; readonly url: string; readonly mediaType: string } | { readonly kind: "ref"; readonly id: string; readonly mediaType: string } => {
  const src = asset.source
  switch (src.type) {
    case "bytes":
      return {
        kind: "base64",
        data: Buffer.from(src.bytes).toString("base64"),
        mediaType: src.mediaType,
      }
    case "base64":
      return {
        kind: "base64",
        data: src.data,
        mediaType: src.mediaType,
      }
    case "url":
      return {
        kind: "url",
        url: src.url,
        mediaType: src.mediaType ?? asset.mediaType,
      }
    case "ref":
      if (src.provider !== expectedProvider) {
        throw new AIError({
          reason: new InvalidRequest({
            message: `Media.ref provider "${src.provider}" cannot be sent to "${expectedProvider}" route`,
            parameter: "messages",
          }),
        })
      }
      return {
        kind: "ref",
        id: src.id,
        mediaType: src.mediaType ?? asset.mediaType,
      }
    case "file":
      throw new AIError({
        reason: new UnsupportedOperation({
          message: `Unmaterialized Media.file("${src.path}") cannot be serialized synchronously; load with ai.file() / Media.file() or materialize first`,
          operation: "media.file",
        }),
      })
  }
}

export const stringifyToolOutput = (output: unknown): string => {
  if (typeof output === "string") {
    return output
  }
  try {
    return JSON.stringify(output) ?? "null"
  } catch (err: unknown) {
    void err
    return String(output)
  }
}

export const assertSupportedToolInput = (value: unknown, message: string): never => {
  throw new AIError({
    reason: new UnsupportedOperation({
      message,
      operation: String(value),
    }),
  })
}
