import { AIError, InvalidRequest, UnsupportedOperation } from "../../core/errors.ts"
import type { MediaAsset } from "../../core/media.ts"
import { normalizeJsonHeaders, resolveBaseCompileContext } from "../../core/request.ts"

export { normalizeJsonHeaders, resolveBaseCompileContext }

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
    // Non-JSON-serializable tool outputs fall back to string coercion
    void err
    return String(output)
  }
}
