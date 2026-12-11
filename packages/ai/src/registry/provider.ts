import { AIError, UnsupportedOperation } from "../core/errors.ts"
import type { HttpOptions } from "../core/options.ts"
import type { ModelKind, ModelRecord, ProviderAuthConfig } from "../core/request.ts"
import { Secret } from "../core/secret.ts"
import type { ApiDefinition } from "./api.ts"

export type ApiEntry<
  K extends ModelKind,
  NativeOpts extends Record<string, unknown> = Record<string, unknown>,
> = ApiDefinition<K, NativeOpts> | ReadonlyArray<ApiDefinition<K, NativeOpts>>

export type ProviderApisConfig = {
  readonly language?: ApiEntry<"language", Record<string, unknown>>
  readonly image?: ApiEntry<"image", Record<string, unknown>>
  readonly video?: ApiEntry<"video", Record<string, unknown>>
  readonly speech?: ApiEntry<"speech", Record<string, unknown>>
  readonly transcription?: ApiEntry<"transcription", Record<string, unknown>>
  readonly decision?: ApiEntry<"decision", Record<string, unknown>>
  readonly embedding?: ApiEntry<"embedding", Record<string, unknown>>
}

type ExtractNative<E> =
  E extends ApiDefinition<ModelKind, infer N>
    ? N
    : E extends ReadonlyArray<ApiDefinition<ModelKind, infer N>>
      ? N
      : Record<string, unknown>

export interface ProviderSettings {
  readonly apiKey?: Secret | string | false
  readonly authToken?: Secret | string | false
  readonly auth?: ProviderAuthConfig | false
  readonly baseURL?: string
  readonly headers?: Record<string, string>
  readonly body?: Record<string, unknown>
  readonly http?: Omit<HttpOptions, "fetch">
  readonly native?: Record<string, unknown>
}

export interface ModelSettings<NativeOpts extends Record<string, unknown> = Record<string, unknown>> {
  readonly api?: string
  readonly baseURL?: string
  readonly headers?: Record<string, string>
  readonly body?: Record<string, unknown>
  readonly http?: Omit<HttpOptions, "fetch">
  readonly native?: NativeOpts
  readonly limits?: Record<string, unknown>
  readonly cost?: Record<string, unknown>
  readonly modalities?: Record<string, unknown>
}

export interface ProviderMakeConfig<Apis extends ProviderApisConfig = ProviderApisConfig> {
  readonly id: string
  readonly name?: string
  readonly baseURL?: string
  readonly requireBaseURL?: boolean
  readonly auth?: ProviderAuthConfig | false
  readonly metadataKey?: string
  readonly apis: Apis
}

export type ProviderAccessors<Apis extends ProviderApisConfig> =
  (Apis["language"] extends ApiEntry<"language", Record<string, unknown>>
    ? {
        readonly model: (
          id: string,
          settings?: ModelSettings<ExtractNative<Apis["language"]>>,
        ) => ModelRecord<"language", ExtractNative<Apis["language"]>>
      }
    : unknown) &
    (Apis["image"] extends ApiEntry<"image", Record<string, unknown>>
      ? {
          readonly image: (
            id: string,
            settings?: ModelSettings<ExtractNative<Apis["image"]>>,
          ) => ModelRecord<"image", ExtractNative<Apis["image"]>>
        }
      : unknown) &
    (Apis["video"] extends ApiEntry<"video", Record<string, unknown>>
      ? {
          readonly video: (
            id: string,
            settings?: ModelSettings<ExtractNative<Apis["video"]>>,
          ) => ModelRecord<"video", ExtractNative<Apis["video"]>>
        }
      : unknown) &
    (Apis["speech"] extends ApiEntry<"speech", Record<string, unknown>>
      ? {
          readonly speech: (
            id: string,
            settings?: ModelSettings<ExtractNative<Apis["speech"]>>,
          ) => ModelRecord<"speech", ExtractNative<Apis["speech"]>>
        }
      : unknown) &
    (Apis["transcription"] extends ApiEntry<"transcription", Record<string, unknown>>
      ? {
          readonly transcription: (
            id: string,
            settings?: ModelSettings<ExtractNative<Apis["transcription"]>>,
          ) => ModelRecord<"transcription", ExtractNative<Apis["transcription"]>>
        }
      : unknown) &
    (Apis["decision"] extends ApiEntry<"decision", Record<string, unknown>>
      ? {
          readonly decision: (
            id: string,
            settings?: ModelSettings<ExtractNative<Apis["decision"]>>,
          ) => ModelRecord<"decision", ExtractNative<Apis["decision"]>>
        }
      : unknown) &
    (Apis["embedding"] extends ApiEntry<"embedding", Record<string, unknown>>
      ? {
          readonly embedding: (
            id: string,
            settings?: ModelSettings<ExtractNative<Apis["embedding"]>>,
          ) => ModelRecord<"embedding", ExtractNative<Apis["embedding"]>>
        }
      : unknown)

export type ProviderInstance<Apis extends ProviderApisConfig> = ProviderAccessors<Apis> & {
  readonly id: string
  readonly apis: Readonly<Record<string, ReadonlyArray<ApiDefinition>>>
}

export type ProviderFactory<Apis extends ProviderApisConfig> = ((
  settings?: ProviderSettings,
) => ProviderInstance<Apis>) & {
  readonly id: string
  readonly apis: Readonly<Record<string, ReadonlyArray<ApiDefinition>>>
}

export type SettingsOf<P> = P extends ProviderFactory<infer _Apis> ? ProviderSettings : never

const toApiList = <K extends ModelKind>(
  entry: ApiEntry<K, Record<string, unknown>> | undefined,
): ReadonlyArray<ApiDefinition<K, Record<string, unknown>>> => {
  if (entry === undefined) {
    return []
  }
  return Array.isArray(entry)
    ? entry
    : [entry as ApiDefinition<K, Record<string, unknown>>]
}

const wrapSecret = (value: Secret | string | false | undefined): Secret | false | undefined => {
  if (value === undefined || value === false) {
    return value
  }
  return Secret.isSecret(value) ? value : Secret.make(value)
}

export const Provider = {
  apiKey: (
    env: string | ReadonlyArray<string>,
    opts?: {
      readonly header?: string
      readonly prefix?: string
      readonly authToken?: boolean
    },
  ): ProviderAuthConfig => ({
    type: "api-key",
    env: typeof env === "string" ? [env] : env,
    header: opts?.header ?? "authorization",
    prefix: opts?.prefix ?? "Bearer ",
    ...(opts?.authToken !== undefined ? { authToken: opts.authToken } : {}),
  }),

  make: <Apis extends ProviderApisConfig>(
    config: ProviderMakeConfig<Apis>,
  ): ProviderFactory<Apis> => {
    const normalizedApis: Record<string, ReadonlyArray<ApiDefinition>> = {}
    const kinds: ReadonlyArray<ModelKind> = [
      "language",
      "image",
      "video",
      "speech",
      "transcription",
      "decision",
      "embedding",
    ]

    for (const kind of kinds) {
      const list = toApiList(config.apis[kind] as ApiEntry<ModelKind, Record<string, unknown>> | undefined)
      if (list.length > 0) {
        normalizedApis[kind] = list
      }
    }

    const factory = ((settings: ProviderSettings = {}): ProviderInstance<Apis> => {
      const buildModel = <K extends ModelKind, N extends Record<string, unknown>>(
        kind: K,
        modelId: string,
        modelSettings?: ModelSettings<N>,
      ): ModelRecord<K, N> => {
        const available = normalizedApis[kind]
        if (!available || available.length === 0) {
          throw new AIError({
            reason: new UnsupportedOperation({
              message: `Provider "${config.name ?? config.id}" does not support "${kind}" models`,
              operation: kind,
            }),
          })
        }

        const requestedApiName = modelSettings?.api
        const selectedApi =
          requestedApiName !== undefined
            ? available.find((item) => item.name === requestedApiName)
            : available[0]

        if (!selectedApi) {
          throw new AIError({
            reason: new UnsupportedOperation({
              message: `Provider "${config.name ?? config.id}" does not support API "${requestedApiName}" for kind "${kind}"`,
              operation: `${kind}:${requestedApiName}`,
            }),
          })
        }

        if (selectedApi.kind !== kind) {
          throw new AIError({
            reason: new UnsupportedOperation({
              message: `API "${selectedApi.name}" has kind "${selectedApi.kind}", expected "${kind}"`,
              operation: kind,
            }),
          })
        }

        const resolvedBaseURL =
          modelSettings?.baseURL ??
          settings.baseURL ??
          config.baseURL ??
          (config.requireBaseURL ? undefined : selectedApi.baseURL)

        const mergedHeaders =
          settings.headers || modelSettings?.headers
            ? { ...(settings.headers ?? {}), ...(modelSettings?.headers ?? {}) }
            : undefined

        const mergedBody =
          settings.body || modelSettings?.body
            ? { ...(settings.body ?? {}), ...(modelSettings?.body ?? {}) }
            : undefined

        const mergedNative =
          settings.native || modelSettings?.native
            ? ({ ...(settings.native ?? {}), ...(modelSettings?.native ?? {}) } as N)
            : undefined

        const mergedHttp =
          settings.http || modelSettings?.http
            ? { ...(settings.http ?? {}), ...(modelSettings?.http ?? {}) }
            : undefined

        const resolvedAuth = settings.auth !== undefined ? settings.auth : (selectedApi.auth ?? config.auth)
        const apiKeySecret = wrapSecret(settings.apiKey)
        const authTokenSecret = wrapSecret(settings.authToken)

        const model: ModelRecord<K, N> = {
          kind,
          id: modelId,
          provider: config.name ?? config.id,
          api: selectedApi,
          ...(resolvedAuth !== undefined ? { auth: resolvedAuth } : {}),
          ...(apiKeySecret !== undefined ? { apiKey: apiKeySecret } : {}),
          ...(authTokenSecret !== undefined ? { authToken: authTokenSecret } : {}),
          ...(resolvedBaseURL !== undefined ? { baseURL: resolvedBaseURL } : {}),
          ...(config.requireBaseURL ? { requireBaseURL: true } : {}),
          ...(mergedHeaders !== undefined ? { headers: mergedHeaders } : {}),
          ...(mergedBody !== undefined ? { body: mergedBody } : {}),
          ...(mergedHttp !== undefined ? { http: mergedHttp } : {}),
          ...(mergedNative !== undefined ? { native: mergedNative } : {}),
          ...(modelSettings?.limits !== undefined ? { limits: modelSettings.limits } : {}),
          ...(modelSettings?.cost !== undefined ? { cost: modelSettings.cost } : {}),
          ...(modelSettings?.modalities !== undefined ? { modalities: modelSettings.modalities } : {}),
        }

        return model
      }

      const instance: Record<string, unknown> = {
        id: config.id,
        apis: normalizedApis,
      }

      const kindMethodMap: ReadonlyArray<readonly [ModelKind, string]> = [
        ["language", "model"],
        ["image", "image"],
        ["video", "video"],
        ["speech", "speech"],
        ["transcription", "transcription"],
        ["decision", "decision"],
        ["embedding", "embedding"],
      ]

      for (const [kind, methodName] of kindMethodMap) {
        if (normalizedApis[kind] !== undefined) {
          instance[methodName] = (id: string, modelSettings?: ModelSettings<Record<string, unknown>>) =>
            buildModel(kind, id, modelSettings)
        }
      }

      return instance as ProviderInstance<Apis>
    }) as ProviderFactory<Apis>

    Object.defineProperty(factory, "id", { value: config.id, enumerable: true })
    Object.defineProperty(factory, "apis", { value: normalizedApis, enumerable: true })

    return factory
  },
} as const
