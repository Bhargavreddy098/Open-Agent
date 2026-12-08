import type { AIError } from "./core/errors.ts"
import type { Secret } from "./core/secret.ts"

export type FetchMiddleware = (
  request: Request,
  next: (request: Request) => Promise<Response>,
) => Promise<Response>

export interface CallOptions {
  readonly signal?: AbortSignal
  readonly middleware?: FetchMiddleware
}

export interface GenerationOptions {
  readonly maxTokens?: number
  readonly temperature?: number
  readonly topP?: number
  readonly topK?: number
  readonly frequencyPenalty?: number
  readonly presencePenalty?: number
  readonly seed?: number
  readonly stop?: ReadonlyArray<string>
}

export type HttpTimeout =
  | number
  | false
  | {
      readonly total?: number
      readonly headers?: number
      readonly chunk?: number
    }

export interface HttpOptions {
  readonly headers?: Record<string, string>
  readonly query?: Record<string, string | number | boolean>
  readonly body?: Record<string, unknown>
  readonly timeout?: HttpTimeout
  readonly fetch?: typeof globalThis.fetch
  readonly encoding?: string
  readonly tls?: Record<string, unknown>
}

export interface CacheHint {
  readonly type: "ephemeral"
  readonly ttl?: string
}

export interface CachePolicy {
  readonly tools?: boolean
  readonly system?: boolean
  readonly messages?: false | "latest-user-message" | "latest-assistant" | { readonly tail: number }
  readonly ttl?: string
}

export type CacheSetting = "auto" | "none" | CachePolicy

export type MediaSource =
  | { readonly type: "bytes"; readonly bytes: Uint8Array; readonly mediaType: string }
  | { readonly type: "base64"; readonly data: string; readonly mediaType: string }
  | { readonly type: "url"; readonly url: string; readonly mediaType?: string }
  | { readonly type: "ref"; readonly provider: string; readonly id: string; readonly mediaType?: string }
  | { readonly type: "file"; readonly path: string; readonly mediaType?: string }

export interface MediaAsset {
  readonly source: MediaSource
  readonly mediaType: string
  readonly origin?: string
  toJSON(): Record<string, unknown>
}

export interface TextPart {
  readonly type: "text"
  readonly text: string
  readonly cache?: CacheHint
  readonly native?: Record<string, unknown>
}

export interface ReasoningPart {
  readonly type: "reasoning"
  readonly text: string
  readonly signature?: string
  readonly redacted?: boolean
  readonly native?: Record<string, unknown>
}

export interface MediaPart {
  readonly type: "media"
  readonly media: MediaAsset
  readonly mediaType?: string
  readonly filename?: string
  readonly native?: Record<string, unknown>
}

export interface ToolCallPart {
  readonly type: "tool-call"
  readonly id: string
  readonly name: string
  readonly input: unknown
  readonly providerExecuted?: boolean
  readonly native?: Record<string, unknown>
}

export interface ToolResultPart {
  readonly type: "tool-result"
  readonly id: string
  readonly name: string
  readonly output: unknown
  readonly isError?: boolean
  readonly providerExecuted?: boolean
  readonly cache?: CacheHint
  readonly native?: Record<string, unknown>
}

export type UserContentPart = TextPart | MediaPart
export type AssistantContentPart = TextPart | ReasoningPart | MediaPart | ToolCallPart

export interface UserMessage {
  readonly role: "user"
  readonly content: ReadonlyArray<UserContentPart>
}

export interface AssistantMessage {
  readonly role: "assistant"
  readonly content: ReadonlyArray<AssistantContentPart>
  readonly native?: Record<string, unknown>
}

export interface ToolMessage {
  readonly role: "tool"
  readonly content: ReadonlyArray<ToolResultPart>
}

export type Message = UserMessage | AssistantMessage | ToolMessage

export type UserMediaInput =
  | {
      readonly type: "text"
      readonly text: string
      readonly cache?: CacheHint
      readonly native?: Record<string, unknown>
    }
  | {
      readonly type: "media"
      readonly media: MediaAsset | Uint8Array | ArrayBuffer | URL | string
      readonly mediaType?: string
      readonly filename?: string
      readonly native?: Record<string, unknown>
    }

export interface Usage {
  readonly inputTokens?: number
  readonly outputTokens?: number
  readonly totalTokens?: number
  readonly reasoningTokens?: number
  readonly cacheReadInputTokens?: number
  readonly cacheWriteInputTokens?: number
  readonly contextTokens?: number
  readonly cost?: number
  readonly native?: Record<string, unknown>
}

export type FinishReason = "stop" | "length" | "tool-calls" | "content-filter" | "error" | "unknown"

export interface Finish {
  readonly reason: FinishReason
  readonly detail?: string
  readonly raw?: string
  readonly native?: Record<string, unknown>
}

export interface GenerationResponse {
  readonly message: AssistantMessage
  readonly usage?: Usage
  readonly finish: Finish
}

export type StreamEvent =
  | { readonly type: "raw"; readonly data: unknown }
  | { readonly type: "text-start"; readonly id: string }
  | { readonly type: "text-delta"; readonly id: string; readonly text: string }
  | { readonly type: "text-end"; readonly id: string }
  | { readonly type: "reasoning-start"; readonly id: string }
  | { readonly type: "reasoning-delta"; readonly id: string; readonly text: string }
  | { readonly type: "reasoning-end"; readonly id: string }
  | { readonly type: "media"; readonly asset: MediaAsset }
  | { readonly type: "tool-call-start"; readonly id: string; readonly name: string }
  | { readonly type: "tool-call-delta"; readonly id: string; readonly delta: string }
  | { readonly type: "tool-call"; readonly id: string; readonly name: string; readonly input: unknown; readonly providerExecuted?: boolean }
  | { readonly type: "finish"; readonly finish: Finish; readonly usage?: Usage; readonly message?: AssistantMessage }

export type ModelKind =
  | "language"
  | "image"
  | "video"
  | "speech"
  | "transcription"
  | "decision"
  | "embedding"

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
}

export interface LLMRequest<
  M extends ModelRecord<"language", Record<string, unknown>> = ModelRecord<"language", Record<string, unknown>>,
> extends GenerationOptions {
  readonly model: M
  readonly system?: ReadonlyArray<TextPart>
  readonly messages: ReadonlyArray<Message>
  readonly cache: CacheSetting
  readonly affinity?: string
  readonly native?: M extends ModelRecord<"language", infer N> ? N : Record<string, unknown>
  readonly http?: HttpOptions
  readonly apiKey?: Secret | string | false
  readonly includeRaw?: boolean
}

export interface RequestInput<
  M extends ModelRecord<"language", Record<string, unknown>> = ModelRecord<"language", Record<string, unknown>>,
> extends GenerationOptions {
  readonly model: M
  readonly system?: string | ReadonlyArray<string | TextPart>
  readonly prompt?: string | ReadonlyArray<UserMediaInput>
  readonly messages?: ReadonlyArray<Message>
  readonly cache?: CacheSetting
  readonly affinity?: string
  readonly native?: M extends ModelRecord<"language", infer N> ? N : Record<string, unknown>
  readonly http?: HttpOptions
  readonly apiKey?: Secret | string | false
  readonly includeRaw?: boolean
}

export interface AIClient {
  request<M extends ModelRecord<"language", Record<string, unknown>>>(
    input: RequestInput<M> | LLMRequest<M>,
  ): LLMRequest<M>

  text<M extends ModelRecord<"language", Record<string, unknown>>>(
    input: RequestInput<M> | LLMRequest<M>,
    options?: CallOptions,
  ): Promise<string>

  generate<M extends ModelRecord<"language", Record<string, unknown>>>(
    input: RequestInput<M> | LLMRequest<M>,
    options?: CallOptions,
  ): Promise<GenerationResponse>

  stream<M extends ModelRecord<"language", Record<string, unknown>>>(
    input: RequestInput<M> | LLMRequest<M>,
    options?: CallOptions,
  ): AsyncIterable<StreamEvent>

  file(path: string, options?: { readonly mediaType?: string }): Promise<MediaAsset>
  write(asset: MediaAsset, path: string): Promise<void>
  bytes(asset: MediaAsset, options?: CallOptions): Promise<Uint8Array>
  base64(asset: MediaAsset, options?: CallOptions): Promise<string>
  dataUrl(asset: MediaAsset, options?: CallOptions): Promise<string>
  chunks(asset: MediaAsset, options?: CallOptions): AsyncIterable<Uint8Array>
  materialize(asset: MediaAsset, options?: CallOptions): Promise<MediaAsset>

  dispose(): Promise<void>
}

export type PromiseApiStreamFn<
  K extends ModelKind = ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
> = (
  request: LLMRequest<ModelRecord<"language", NativeOpts>>,
  model: ModelRecord<K, NativeOpts>,
  context: { readonly fetch: typeof globalThis.fetch; readonly signal: AbortSignal },
) => AsyncIterable<StreamEvent>

export interface PromiseApiWithOptions<NativeOpts extends Record<string, unknown> = Record<string, unknown>> {
  readonly baseURL?: string
  readonly metadataKey?: string
  readonly query?: Record<string, string>
  readonly auth?: ProviderAuthConfig | false
  readonly options?: Partial<NativeOpts>
  readonly compatibility?: Record<string, unknown>
  readonly capabilities?: Record<string, boolean>
  readonly http?: Omit<HttpOptions, "fetch">
}

export interface PromiseApiDefinition<
  K extends ModelKind = ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
> extends ApiDescriptor {
  readonly kind: K
  readonly options?: NativeOpts
  readonly with: (overrides: PromiseApiWithOptions<NativeOpts>) => PromiseApiDefinition<K, NativeOpts>
}

export interface PromiseApiMakeConfig<
  K extends ModelKind = ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
> {
  readonly name: string
  readonly kind: K
  readonly baseURL?: string
  readonly metadataKey?: string
  readonly auth?: ProviderAuthConfig | false
  readonly query?: Record<string, string>
  readonly options?: NativeOpts
  readonly compatibility?: Record<string, unknown>
  readonly capabilities?: Record<string, boolean>
  readonly http?: Omit<HttpOptions, "fetch">
  readonly stream: PromiseApiStreamFn<K, NativeOpts>
}

export type PromiseApiEntry<
  K extends ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
> = PromiseApiDefinition<K, NativeOpts> | ReadonlyArray<PromiseApiDefinition<K, NativeOpts>>

export type PromiseProviderApisConfig = {
  readonly language?: PromiseApiEntry<"language", Record<string, unknown>>
  readonly image?: PromiseApiEntry<"image", Record<string, unknown>>
  readonly video?: PromiseApiEntry<"video", Record<string, unknown>>
  readonly speech?: PromiseApiEntry<"speech", Record<string, unknown>>
  readonly transcription?: PromiseApiEntry<"transcription", Record<string, unknown>>
  readonly decision?: PromiseApiEntry<"decision", Record<string, unknown>>
  readonly embedding?: PromiseApiEntry<"embedding", Record<string, unknown>>
}

type ExtractPromiseNative<E> =
  E extends PromiseApiDefinition<ModelKind, infer N>
    ? N
    : E extends ReadonlyArray<PromiseApiDefinition<ModelKind, infer N>>
      ? N
      : Record<string, unknown>

export interface PromiseProviderSettings {
  readonly apiKey?: Secret | string | false
  readonly authToken?: Secret | string | false
  readonly auth?: ProviderAuthConfig | false
  readonly baseURL?: string
  readonly requireBaseURL?: boolean
  readonly headers?: Record<string, string>
  readonly body?: Record<string, unknown>
  readonly http?: Omit<HttpOptions, "fetch">
  readonly native?: Record<string, unknown>
}

export interface PromiseModelSettings<NativeOpts extends Record<string, unknown> = Record<string, unknown>> {
  readonly api?: string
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

export type PromiseProviderAccessors<Apis extends PromiseProviderApisConfig> =
  (Apis["language"] extends PromiseApiEntry<"language", Record<string, unknown>>
    ? {
        readonly model: (
          id: string,
          settings?: PromiseModelSettings<ExtractPromiseNative<Apis["language"]>>,
        ) => ModelRecord<"language", ExtractPromiseNative<Apis["language"]>>
      }
    : unknown) &
    (Apis["image"] extends PromiseApiEntry<"image", Record<string, unknown>>
      ? {
          readonly image: (
            id: string,
            settings?: PromiseModelSettings<ExtractPromiseNative<Apis["image"]>>,
          ) => ModelRecord<"image", ExtractPromiseNative<Apis["image"]>>
        }
      : unknown) &
    (Apis["video"] extends PromiseApiEntry<"video", Record<string, unknown>>
      ? {
          readonly video: (
            id: string,
            settings?: PromiseModelSettings<ExtractPromiseNative<Apis["video"]>>,
          ) => ModelRecord<"video", ExtractPromiseNative<Apis["video"]>>
        }
      : unknown) &
    (Apis["speech"] extends PromiseApiEntry<"speech", Record<string, unknown>>
      ? {
          readonly speech: (
            id: string,
            settings?: PromiseModelSettings<ExtractPromiseNative<Apis["speech"]>>,
          ) => ModelRecord<"speech", ExtractPromiseNative<Apis["speech"]>>
        }
      : unknown) &
    (Apis["transcription"] extends PromiseApiEntry<"transcription", Record<string, unknown>>
      ? {
          readonly transcription: (
            id: string,
            settings?: PromiseModelSettings<ExtractPromiseNative<Apis["transcription"]>>,
          ) => ModelRecord<"transcription", ExtractPromiseNative<Apis["transcription"]>>
        }
      : unknown) &
    (Apis["decision"] extends PromiseApiEntry<"decision", Record<string, unknown>>
      ? {
          readonly decision: (
            id: string,
            settings?: PromiseModelSettings<ExtractPromiseNative<Apis["decision"]>>,
          ) => ModelRecord<"decision", ExtractPromiseNative<Apis["decision"]>>
        }
      : unknown) &
    (Apis["embedding"] extends PromiseApiEntry<"embedding", Record<string, unknown>>
      ? {
          readonly embedding: (
            id: string,
            settings?: PromiseModelSettings<ExtractPromiseNative<Apis["embedding"]>>,
          ) => ModelRecord<"embedding", ExtractPromiseNative<Apis["embedding"]>>
        }
      : unknown)

export type PromiseProviderInstance<Apis extends PromiseProviderApisConfig> =
  PromiseProviderAccessors<Apis> & {
    readonly id: string
    readonly apis: Readonly<Record<string, ReadonlyArray<PromiseApiDefinition>>>
  }

export type PromiseProviderFactory<Apis extends PromiseProviderApisConfig> = ((
  settings?: PromiseProviderSettings,
) => PromiseProviderInstance<Apis>) & {
  readonly id: string
  readonly apis: Readonly<Record<string, ReadonlyArray<PromiseApiDefinition>>>
}

export interface PromiseProviderMakeConfig<Apis extends PromiseProviderApisConfig = PromiseProviderApisConfig> {
  readonly id: string
  readonly name?: string
  readonly baseURL?: string
  readonly requireBaseURL?: boolean
  readonly auth?: ProviderAuthConfig | false
  readonly metadataKey?: string
  readonly apis: Apis
}

export type { AIError }
