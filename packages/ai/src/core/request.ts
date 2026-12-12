import { Schema } from "effect"
import { AIError, InvalidRequest, UnsupportedOperation } from "./errors.ts"
import {
  Message,
  MessageSchema,
  TextPartSchema,
  type TextPart,
  type UserMediaInput,
} from "./message.ts"
import {
  CacheSettingSchema,
  GenerationOptionsSchema,
  HttpOptionsSchema,
  layerRequestOptions,
  type CacheSetting,
  type GenerationOptions,
  type HttpOptions,
} from "./options.ts"
import { SecretSchema } from "./schemas.ts"
import type { LLMRequest as PublicLLMRequest, RequestInput as PublicRequestInput } from "../public-types.ts"
import { getApiCompileHandler } from "../registry/api.ts"
import { Secret } from "./secret.ts"
import {
  createStructuredOutputTool,
  normalizeToolsInput,
  validateToolChoice,
  type ToolChoice,
  type ToolDefinition,
  type ToolsInput,
} from "./tool.ts"
import type { SchemaInput } from "./schema-adapter.ts"

export type ModelKind =
  | "language"
  | "image"
  | "video"
  | "speech"
  | "transcription"
  | "decision"
  | "embedding"

export const ModelKindSchema = Schema.Literal(
  "language",
  "image",
  "video",
  "speech",
  "transcription",
  "decision",
  "embedding",
)

export interface ProviderAuthConfig {
  readonly type: "api-key"
  readonly env: ReadonlyArray<string>
  readonly header: string
  readonly prefix: string
  readonly authToken?: boolean
}

export interface ApiDescriptor {
  readonly name: string
  readonly kind: ModelKind
  readonly baseURL?: string
  readonly metadataKey?: string
  readonly auth?: ProviderAuthConfig | false
  readonly query?: Record<string, string>
  readonly options?: Record<string, unknown>
  readonly compatibility?: Record<string, unknown>
  readonly capabilities?: Record<string, boolean>
  readonly http?: Omit<HttpOptions, "fetch">
}

export interface ModelRecord<
  K extends ModelKind = ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
> {
  readonly kind: K
  readonly id: string
  readonly provider: string
  readonly api: ApiDescriptor
  readonly auth?: ProviderAuthConfig | false
  readonly apiKey?: Secret | false
  readonly authToken?: Secret | false
  readonly baseURL?: string
  readonly requireBaseURL?: boolean
  readonly headers?: Record<string, string>
  readonly body?: Record<string, unknown>
  readonly http?: Omit<HttpOptions, "fetch">
  readonly native?: NativeOpts
  readonly limits?: Record<string, unknown>
  readonly cost?: Record<string, unknown>
  readonly modalities?: Record<string, unknown>
}

export const ModelRecordSchema: Schema.Schema<ModelRecord> = Schema.declare(
  (value): value is ModelRecord =>
    typeof value === "object" &&
    value !== null &&
    "kind" in value &&
    "id" in value &&
    "provider" in value &&
    "api" in value,
  { identifier: "ModelRecord" },
)

const opt = <S extends Schema.Schema.Any>(schema: S) => Schema.optionalWith(schema, { exact: true })

export const LLMRequestSchema = Schema.Struct({
  model: ModelRecordSchema,
  system: opt(Schema.Array(TextPartSchema)),
  messages: Schema.Array(MessageSchema),
  tools: opt(Schema.Array(Schema.Unknown)),
  toolChoice: opt(Schema.Unknown),
  schema: opt(Schema.Unknown),
  until: opt(Schema.Unknown),
  cache: CacheSettingSchema,
  affinity: opt(Schema.String),
  native: opt(Schema.Record({ key: Schema.String, value: Schema.Unknown })),
  http: opt(HttpOptionsSchema),
  apiKey: opt(Schema.Union(SecretSchema, Schema.String, Schema.Literal(false))),
  includeRaw: opt(Schema.Boolean),
  maxTokens: GenerationOptionsSchema.fields.maxTokens,
  temperature: GenerationOptionsSchema.fields.temperature,
  topP: GenerationOptionsSchema.fields.topP,
  topK: GenerationOptionsSchema.fields.topK,
  frequencyPenalty: GenerationOptionsSchema.fields.frequencyPenalty,
  presencePenalty: GenerationOptionsSchema.fields.presencePenalty,
  seed: GenerationOptionsSchema.fields.seed,
  stop: GenerationOptionsSchema.fields.stop,
})

export interface LLMRequest<
  M extends ModelRecord<"language", Record<string, unknown>> = ModelRecord<"language", Record<string, unknown>>,
  S = unknown,
> extends GenerationOptions {
  readonly model: M
  readonly system?: ReadonlyArray<TextPart>
  readonly messages: ReadonlyArray<Message>
  readonly tools?: ReadonlyArray<ToolDefinition>
  readonly toolChoice?: ToolChoice
  readonly schema?: SchemaInput<S>
  readonly until?: unknown
  readonly cache: CacheSetting
  readonly affinity?: string
  readonly native?: M extends ModelRecord<"language", infer N> ? N : Record<string, unknown>
  readonly http?: HttpOptions
  readonly apiKey?: Secret | string | false
  readonly includeRaw?: boolean
}

export interface RequestInput<
  M extends ModelRecord<"language", Record<string, unknown>> = ModelRecord<"language", Record<string, unknown>>,
  S = unknown,
> extends GenerationOptions {
  readonly model: M
  readonly system?: string | ReadonlyArray<string | TextPart>
  readonly prompt?: string | ReadonlyArray<UserMediaInput>
  readonly messages?: ReadonlyArray<Message>
  readonly tools?: ToolsInput
  readonly toolChoice?: ToolChoice
  readonly schema?: SchemaInput<S>
  readonly until?: unknown
  readonly cache?: CacheSetting
  readonly affinity?: string
  readonly native?: M extends ModelRecord<"language", infer N> ? N : Record<string, unknown>
  readonly http?: HttpOptions
  readonly apiKey?: Secret | string | false
  readonly includeRaw?: boolean
}

const normalizeSystem = (
  system?: string | ReadonlyArray<string | TextPart>,
): ReadonlyArray<TextPart> | undefined => {
  if (system === undefined) {
    return undefined
  }
  if (typeof system === "string") {
    return [{ type: "text", text: system }]
  }
  return system.map((item): TextPart =>
    typeof item === "string" ? { type: "text", text: item } : item,
  )
}

export const buildLLMRequest = <M extends ModelRecord<"language", Record<string, unknown>>>(
  input: RequestInput<M> | LLMRequest<M> | PublicRequestInput<M> | PublicLLMRequest<M>,
): LLMRequest<M> => {
  const raw = input as RequestInput<M>
  if (raw.model === undefined || raw.model === null || typeof raw.model !== "object") {
    throw new AIError({
      reason: new InvalidRequest({ message: "Request requires a valid model record", parameter: "model" }),
    })
  }
  if (raw.model.kind !== "language") {
    throw new AIError({
      reason: new UnsupportedOperation({
        message: `Model kind "${String(raw.model.kind)}" does not support language requests`,
        operation: "language",
      }),
    })
  }
  if (raw.prompt !== undefined && raw.messages !== undefined) {
    throw new AIError({
      reason: new InvalidRequest({
        message: "Provide either 'prompt' or 'messages', never both",
        parameter: "prompt",
      }),
    })
  }
  if (raw.prompt === undefined && raw.messages === undefined) {
    throw new AIError({
      reason: new InvalidRequest({
        message: "Provide either 'prompt' or 'messages'",
        parameter: "messages",
      }),
    })
  }

  const messages: ReadonlyArray<Message> =
    raw.messages !== undefined ? raw.messages : [Message.user(raw.prompt as string | ReadonlyArray<UserMediaInput>)]
  const system = normalizeSystem(raw.system)
  const tools = normalizeToolsInput(raw.tools as ToolsInput | undefined)
  validateToolChoice(raw.toolChoice, tools)
  const cache: CacheSetting = raw.cache ?? "auto"

  // Validate schema eagerly when provided (throws if Standard Schema lacks Standard JSON Schema)
  if (raw.schema !== undefined) {
    createStructuredOutputTool(raw.schema, tools)
  }

  return {
    model: raw.model,
    ...(system !== undefined ? { system } : {}),
    messages,
    ...(tools !== undefined ? { tools } : {}),
    ...(raw.toolChoice !== undefined ? { toolChoice: raw.toolChoice } : {}),
    ...(raw.schema !== undefined ? { schema: raw.schema } : {}),
    ...(raw.until !== undefined ? { until: raw.until } : {}),
    cache,
    ...(raw.affinity !== undefined ? { affinity: raw.affinity } : {}),
    ...(raw.native !== undefined ? { native: raw.native } : {}),
    ...(raw.http !== undefined ? { http: raw.http } : {}),
    ...(raw.apiKey !== undefined ? { apiKey: raw.apiKey } : {}),
    ...(raw.includeRaw !== undefined ? { includeRaw: raw.includeRaw } : {}),
    ...(raw.maxTokens !== undefined ? { maxTokens: raw.maxTokens } : {}),
    ...(raw.temperature !== undefined ? { temperature: raw.temperature } : {}),
    ...(raw.topP !== undefined ? { topP: raw.topP } : {}),
    ...(raw.topK !== undefined ? { topK: raw.topK } : {}),
    ...(raw.frequencyPenalty !== undefined ? { frequencyPenalty: raw.frequencyPenalty } : {}),
    ...(raw.presencePenalty !== undefined ? { presencePenalty: raw.presencePenalty } : {}),
    ...(raw.seed !== undefined ? { seed: raw.seed } : {}),
    ...(raw.stop !== undefined ? { stop: raw.stop } : {}),
  }
}

export const normalizeJsonHeaders = (
  ...sources: ReadonlyArray<Readonly<Record<string, string>> | undefined>
): Record<string, string> => {
  const normalized: Record<string, string> = {}
  for (const source of sources) {
    if (!source) continue
    for (const [key, value] of Object.entries(source)) {
      if (key.toLowerCase() === "content-type") {
        continue
      }
      normalized[key] = value
    }
  }
  normalized["Content-Type"] = "application/json"
  return normalized
}

export interface CompiledRequest {
  readonly url: string
  readonly headers: Record<string, string>
  readonly query: Record<string, string | number | boolean>
  readonly body: Record<string, unknown>
  readonly timeout?: HttpOptions["timeout"]
  readonly options: {
    readonly portable: GenerationOptions
    readonly affinity?: string
    readonly native: Record<string, unknown>
    readonly cache: CacheSetting
  }
}

export const resolveSecretForRequest = (
  request: LLMRequest<ModelRecord<"language", Record<string, unknown>>>,
): {
  readonly secret: Secret | false | undefined
  readonly authConfig: ProviderAuthConfig | false | undefined
  readonly isAuthToken?: boolean
} => {
  const model = request.model
  const authConfig = model.auth ?? model.api.auth

  if (request.apiKey === false || model.apiKey === false || authConfig === false) {
    return { secret: false, authConfig: false }
  }
  if (request.apiKey !== undefined) {
    const secret = Secret.isSecret(request.apiKey) ? request.apiKey : Secret.make(request.apiKey)
    return { secret, authConfig }
  }
  if (authConfig?.authToken && model.authToken !== undefined && model.authToken !== false) {
    return { secret: model.authToken, authConfig, isAuthToken: true }
  }
  if (model.apiKey !== undefined) {
    return { secret: model.apiKey, authConfig }
  }
  if (authConfig && authConfig.type === "api-key") {
    for (const envVar of authConfig.env) {
      const value = process.env[envVar]
      if (value !== undefined && value.length > 0) {
        return { secret: Secret.make(value), authConfig }
      }
    }
  }
  return { secret: undefined, authConfig }
}

const buildAuthHeader = (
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

export const resolveBaseCompileContext = (
  request: LLMRequest<ModelRecord<"language", Record<string, unknown>>>,
  options?: { readonly redactSecrets?: boolean },
): {
  readonly baseURL: string
  readonly headers: Record<string, string>
  readonly query: Record<string, string | number | boolean>
  readonly layered: ReturnType<typeof layerRequestOptions>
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

  const portable: GenerationOptions = {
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
  const authHeaders = buildAuthHeader(secret, authConfig, options?.redactSecrets ?? true, isAuthToken)

  const headers = normalizeJsonHeaders(
    authHeaders,
    model.headers,
    layered.http.headers,
  )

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

export const compileRequestBase = (
  request: LLMRequest<ModelRecord<"language", Record<string, unknown>>>,
  options?: { readonly redactSecrets?: boolean },
): CompiledRequest => {
  const ctx = resolveBaseCompileContext(request, options)
  const model = request.model

  const body: Record<string, unknown> = {
    model: model.id,
    messages: request.messages,
    ...(request.system !== undefined ? { system: request.system } : {}),
    ...(request.tools !== undefined ? { tools: request.tools } : {}),
    ...(request.toolChoice !== undefined ? { toolChoice: request.toolChoice } : {}),
    cache: request.cache,
    ...ctx.layered.bodyPayload,
    ...(model.body ?? {}),
    ...(ctx.layered.http.body ?? {}),
  }

  return {
    url: ctx.baseURL,
    headers: ctx.headers,
    query: ctx.query,
    body,
    ...(ctx.layered.http.timeout !== undefined ? { timeout: ctx.layered.http.timeout } : {}),
    options: {
      portable: ctx.layered.portable,
      ...(request.affinity !== undefined ? { affinity: request.affinity } : {}),
      native: ctx.layered.native,
      cache: request.cache,
    },
  }
}

export const compileRequestInternal = (
  input: RequestInput | LLMRequest | PublicRequestInput | PublicLLMRequest,
  options?: { readonly redactSecrets?: boolean },
): CompiledRequest => {
  const request = buildLLMRequest(input)
  const customCompiler = getApiCompileHandler(request.model.api)
  if (customCompiler) {
    return customCompiler(request, request.model, options)
  }
  return compileRequestBase(request, options)
}
