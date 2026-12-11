import { Schema } from "effect"

const opt = <S extends Schema.Schema.Any>(schema: S) => Schema.optionalWith(schema, { exact: true })

export const GenerationOptionsSchema = Schema.Struct({
  maxTokens: opt(Schema.Number.pipe(Schema.int(), Schema.positive())),
  temperature: opt(Schema.Number),
  topP: opt(Schema.Number),
  topK: opt(Schema.Number.pipe(Schema.int(), Schema.positive())),
  frequencyPenalty: opt(Schema.Number),
  presencePenalty: opt(Schema.Number),
  seed: opt(Schema.Number.pipe(Schema.int())),
  stop: opt(Schema.Array(Schema.String)),
})

export type GenerationOptions = Schema.Schema.Type<typeof GenerationOptionsSchema>

export const HttpTimeoutObjectSchema = Schema.Struct({
  total: opt(Schema.Number.pipe(Schema.nonNegative())),
  headers: opt(Schema.Number.pipe(Schema.nonNegative())),
  chunk: opt(Schema.Number.pipe(Schema.nonNegative())),
})

export const HttpTimeoutSchema = Schema.Union(
  Schema.Number.pipe(Schema.nonNegative()),
  Schema.Literal(false),
  HttpTimeoutObjectSchema,
)

export type HttpTimeout = Schema.Schema.Type<typeof HttpTimeoutSchema>

export const FetchFunctionSchema: Schema.Schema<typeof globalThis.fetch> = Schema.declare(
  (value): value is typeof globalThis.fetch => typeof value === "function",
  { identifier: "FetchFunction" },
)

export const HttpOptionsSchema = Schema.Struct({
  headers: opt(Schema.Record({ key: Schema.String, value: Schema.String })),
  query: opt(
    Schema.Record({
      key: Schema.String,
      value: Schema.Union(Schema.String, Schema.Number, Schema.Boolean),
    }),
  ),
  body: opt(Schema.Record({ key: Schema.String, value: Schema.Unknown })),
  timeout: opt(HttpTimeoutSchema),
  fetch: opt(FetchFunctionSchema),
  encoding: opt(Schema.String),
  tls: opt(Schema.Record({ key: Schema.String, value: Schema.Unknown })),
})

export type HttpOptions = Schema.Schema.Type<typeof HttpOptionsSchema>

export const CacheHintSchema = Schema.Struct({
  type: Schema.Literal("ephemeral"),
  ttl: opt(Schema.String),
})

export type CacheHint = Schema.Schema.Type<typeof CacheHintSchema>

export const CachePolicySchema = Schema.Struct({
  tools: opt(Schema.Boolean),
  system: opt(Schema.Boolean),
  messages: opt(
    Schema.Union(
      Schema.Literal(false),
      Schema.Literal("latest-user-message"),
      Schema.Literal("latest-assistant"),
      Schema.Struct({ tail: Schema.Number.pipe(Schema.int(), Schema.positive()) }),
    ),
  ),
  ttl: opt(Schema.String),
})

export type CachePolicy = Schema.Schema.Type<typeof CachePolicySchema>

export const CacheSettingSchema = Schema.Union(
  Schema.Literal("auto"),
  Schema.Literal("none"),
  CachePolicySchema,
)

export type CacheSetting = Schema.Schema.Type<typeof CacheSettingSchema>

export const GenerationOptions = {
  Schema: GenerationOptionsSchema,
} as const

const isPlainRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value)

export const deepMergeRecords = (
  base: Record<string, unknown>,
  overlay: Record<string, unknown>,
): Record<string, unknown> => {
  const result: Record<string, unknown> = { ...base }
  for (const [key, value] of Object.entries(overlay)) {
    if (value === undefined) {
      continue
    }
    const existing = result[key]
    if (isPlainRecord(existing) && isPlainRecord(value)) {
      result[key] = deepMergeRecords(existing, value)
    } else {
      result[key] = value
    }
  }
  return result
}

export const mergeHttpOptions = (
  base?: Omit<HttpOptions, "fetch">,
  overlay?: HttpOptions,
): HttpOptions => {
  const headers = {
    ...(base?.headers ?? {}),
    ...(overlay?.headers ?? {}),
  }
  const query = {
    ...(base?.query ?? {}),
    ...(overlay?.query ?? {}),
  }
  const body = deepMergeRecords(base?.body ?? {}, overlay?.body ?? {})
  const timeout = overlay?.timeout ?? base?.timeout
  const encoding = overlay?.encoding ?? base?.encoding
  const tls = overlay?.tls ?? base?.tls
  const fetchFn = overlay?.fetch

  return {
    ...(Object.keys(headers).length > 0 ? { headers } : {}),
    ...(Object.keys(query).length > 0 ? { query } : {}),
    ...(Object.keys(body).length > 0 ? { body } : {}),
    ...(timeout !== undefined ? { timeout } : {}),
    ...(encoding !== undefined ? { encoding } : {}),
    ...(tls !== undefined ? { tls } : {}),
    ...(fetchFn !== undefined ? { fetch: fetchFn } : {}),
  }
}

export interface OptionLayerInput {
  readonly portable: GenerationOptions
  readonly affinity?: string
  readonly native?: Record<string, unknown>
  readonly http?: HttpOptions
  readonly apiOptions?: Record<string, unknown>
  readonly modelNative?: Record<string, unknown>
  readonly apiHttp?: Omit<HttpOptions, "fetch">
  readonly modelHttp?: Omit<HttpOptions, "fetch">
}

export interface LayeredOptions {
  readonly portable: GenerationOptions
  readonly affinity?: string
  readonly native: Record<string, unknown>
  readonly http: HttpOptions
  readonly bodyPayload: Record<string, unknown>
}

export const layerRequestOptions = (input: OptionLayerInput): LayeredOptions => {
  // Stage 1: Portable knobs
  const portableEntries: Record<string, unknown> = {}
  for (const [k, v] of Object.entries(input.portable)) {
    if (v !== undefined) {
      portableEntries[k] = v
    }
  }

  // Stage 2: Affinity
  const withAffinity: Record<string, unknown> = {
    ...portableEntries,
    ...(input.affinity !== undefined ? { affinity: input.affinity } : {}),
  }

  // Stage 3: Model-typed native (api defaults -> model defaults -> request native)
  const native = deepMergeRecords(
    deepMergeRecords(input.apiOptions ?? {}, input.modelNative ?? {}),
    input.native ?? {},
  )
  const withNative = deepMergeRecords(withAffinity, native)

  // Stage 4: HTTP overlays (api -> model -> request)
  const http = mergeHttpOptions(mergeHttpOptions(input.apiHttp, input.modelHttp), input.http)
  const bodyPayload = deepMergeRecords(withNative, http.body ?? {})

  return {
    portable: input.portable,
    ...(input.affinity !== undefined ? { affinity: input.affinity } : {}),
    native,
    http,
    bodyPayload,
  }
}
