import type { Stream } from "effect"
import { AIError, UnsupportedOperation } from "../core/errors.ts"
import type { HttpOptions } from "../core/options.ts"
import type {
  ApiDescriptor,
  CompiledRequest,
  LLMRequest,
  ModelKind,
  ModelRecord,
  ProviderAuthConfig,
} from "../core/request.ts"
import type { StreamEvent } from "../core/stream-event.ts"
import type { RequestExecutorService } from "../core/transport.ts"

export interface ApiPromiseStreamContext {
  readonly fetch: typeof globalThis.fetch
  readonly signal: AbortSignal
}

export interface ApiEffectStreamContext {
  readonly execute: RequestExecutorService["execute"]
}

export type PromiseApiStreamFn<
  K extends ModelKind = ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
> = (
  request: LLMRequest<ModelRecord<"language", NativeOpts>>,
  model: ModelRecord<K, NativeOpts>,
  context: ApiPromiseStreamContext,
) => AsyncIterable<StreamEvent>

export type EffectApiStreamFn<
  K extends ModelKind = ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
> = (
  request: LLMRequest<ModelRecord<"language", NativeOpts>>,
  model: ModelRecord<K, NativeOpts>,
  context: ApiEffectStreamContext,
) => Stream.Stream<StreamEvent, AIError>

export type AnyApiStreamFn<
  K extends ModelKind = ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
> = PromiseApiStreamFn<K, NativeOpts> | EffectApiStreamFn<K, NativeOpts>

export interface ApiWithOptions<NativeOpts extends Record<string, unknown> = Record<string, unknown>> {
  readonly baseURL?: string
  readonly metadataKey?: string
  readonly query?: Record<string, string>
  readonly auth?: ProviderAuthConfig | false
  readonly options?: Partial<NativeOpts>
  readonly compatibility?: Record<string, unknown>
  readonly capabilities?: Record<string, boolean>
  readonly http?: Omit<HttpOptions, "fetch">
}

export type ApiCompileFn<
  K extends ModelKind = ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
> = (
  request: LLMRequest<ModelRecord<"language", NativeOpts>>,
  model: ModelRecord<K, NativeOpts>,
  options?: { readonly redactSecrets?: boolean },
) => CompiledRequest

export interface ApiMakeBaseConfig<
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
  readonly compile?: ApiCompileFn<K, NativeOpts>
}

export interface ApiMakeConfig<
  K extends ModelKind = ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
> extends ApiMakeBaseConfig<K, NativeOpts> {
  readonly stream: AnyApiStreamFn<K, NativeOpts>
}

export interface PromiseApiMakeOnlyConfig<
  K extends ModelKind = ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
> extends ApiMakeBaseConfig<K, NativeOpts> {
  readonly stream: PromiseApiStreamFn<K, NativeOpts>
}

export interface EffectApiMakeOnlyConfig<
  K extends ModelKind = ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
> extends ApiMakeBaseConfig<K, NativeOpts> {
  readonly stream: EffectApiStreamFn<K, NativeOpts>
}

export interface ApiDefinition<
  K extends ModelKind = ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
> extends ApiDescriptor {
  readonly kind: K
  readonly options?: NativeOpts
  readonly with: (overrides: ApiWithOptions<NativeOpts>) => ApiDefinition<K, NativeOpts>
}

const apiStreamRegistry = new WeakMap<ApiDescriptor, AnyApiStreamFn>()
const apiCompileRegistry = new WeakMap<ApiDescriptor, ApiCompileFn>()

export const getApiStreamHandler = (api: ApiDescriptor): AnyApiStreamFn | undefined =>
  apiStreamRegistry.get(api)

export const getApiCompileHandler = (api: ApiDescriptor): ApiCompileFn | undefined =>
  apiCompileRegistry.get(api)

const mergeOptionalRecord = <T extends Record<string, unknown>>(
  base: T | undefined,
  overrides: Partial<T> | undefined,
): T | undefined =>
  base !== undefined || overrides !== undefined
    ? ({ ...(base ?? {}), ...(overrides ?? {}) } as T)
    : undefined

const pickDescriptorFields = <
  K extends ModelKind,
  NativeOpts extends Record<string, unknown>,
>(
  source: Omit<ApiDescriptor, "kind"> & { readonly kind: K; readonly options?: NativeOpts },
): Omit<ApiDescriptor, "kind"> & { readonly kind: K; readonly options?: NativeOpts } => ({
  name: source.name,
  kind: source.kind,
  ...(source.baseURL !== undefined ? { baseURL: source.baseURL } : {}),
  ...(source.metadataKey !== undefined ? { metadataKey: source.metadataKey } : {}),
  ...(source.auth !== undefined ? { auth: source.auth } : {}),
  ...(source.query !== undefined ? { query: source.query } : {}),
  ...(source.options !== undefined ? { options: source.options } : {}),
  ...(source.compatibility !== undefined ? { compatibility: source.compatibility } : {}),
  ...(source.capabilities !== undefined ? { capabilities: source.capabilities } : {}),
  ...(source.http !== undefined ? { http: source.http } : {}),
})

const buildApiDescriptor = <
  K extends ModelKind,
  NativeOpts extends Record<string, unknown>,
>(
  base: Omit<ApiDescriptor, "kind"> & { readonly kind: K; readonly options?: NativeOpts },
  handler: AnyApiStreamFn<K, NativeOpts>,
  compileHandler?: ApiCompileFn<K, NativeOpts>,
): ApiDefinition<K, NativeOpts> => {
  const api: ApiDefinition<K, NativeOpts> = {
    ...pickDescriptorFields(base),
    with(overrides: ApiWithOptions<NativeOpts>): ApiDefinition<K, NativeOpts> {
      const mergedQuery = mergeOptionalRecord(base.query, overrides.query)
      const mergedOptions = mergeOptionalRecord(base.options, overrides.options)
      const mergedCompatibility = mergeOptionalRecord(base.compatibility, overrides.compatibility)
      const mergedCapabilities = mergeOptionalRecord(base.capabilities, overrides.capabilities)

      const mergedHttpHeaders = mergeOptionalRecord(base.http?.headers, overrides.http?.headers)
      const mergedHttpQuery = mergeOptionalRecord(base.http?.query, overrides.http?.query)
      const mergedHttpBody = mergeOptionalRecord(base.http?.body, overrides.http?.body)
      const mergedHttp =
        base.http !== undefined || overrides.http !== undefined
          ? {
              ...(base.http ?? {}),
              ...(overrides.http ?? {}),
              ...(mergedHttpHeaders !== undefined ? { headers: mergedHttpHeaders } : {}),
              ...(mergedHttpQuery !== undefined ? { query: mergedHttpQuery } : {}),
              ...(mergedHttpBody !== undefined ? { body: mergedHttpBody } : {}),
            }
          : undefined

      const nextBaseURL = overrides.baseURL ?? base.baseURL
      const nextMetadataKey = overrides.metadataKey ?? base.metadataKey
      const nextAuth = overrides.auth !== undefined ? overrides.auth : base.auth

      return buildApiDescriptor(
        {
          name: base.name,
          kind: base.kind,
          ...(nextBaseURL !== undefined ? { baseURL: nextBaseURL } : {}),
          ...(nextMetadataKey !== undefined ? { metadataKey: nextMetadataKey } : {}),
          ...(nextAuth !== undefined ? { auth: nextAuth } : {}),
          ...(mergedQuery !== undefined ? { query: mergedQuery } : {}),
          ...(mergedOptions !== undefined ? { options: mergedOptions } : {}),
          ...(mergedCompatibility !== undefined ? { compatibility: mergedCompatibility } : {}),
          ...(mergedCapabilities !== undefined ? { capabilities: mergedCapabilities } : {}),
          ...(mergedHttp !== undefined ? { http: mergedHttp } : {}),
        },
        handler,
        compileHandler,
      )
    },
  }

  // Keep `with` non-enumerable so JSON.stringify / spread inspect only plain serializable fields
  Object.defineProperty(api, "with", {
    value: api.with,
    enumerable: false,
    configurable: true,
  })

  apiStreamRegistry.set(api, handler as AnyApiStreamFn)
  if (compileHandler !== undefined) {
    apiCompileRegistry.set(api, compileHandler as ApiCompileFn)
  }
  return api
}

function makeApi<
  K extends ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
>(config: PromiseApiMakeOnlyConfig<K, NativeOpts>): ApiDefinition<K, NativeOpts>
function makeApi<
  K extends ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
>(config: EffectApiMakeOnlyConfig<K, NativeOpts>): ApiDefinition<K, NativeOpts>
function makeApi<
  K extends ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
>(config: ApiMakeConfig<K, NativeOpts>): ApiDefinition<K, NativeOpts> {
  if (!config.name || typeof config.stream !== "function") {
    throw new AIError({
      reason: new UnsupportedOperation({
        message: "Api.make requires a name and stream handler",
        operation: "Api.make",
      }),
    })
  }
  return buildApiDescriptor(
    pickDescriptorFields(config),
    config.stream,
    config.compile,
  )
}

export const Api = {
  make: makeApi,
} as const
