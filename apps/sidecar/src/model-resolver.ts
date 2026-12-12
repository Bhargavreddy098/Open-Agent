import type { AIClient, ModelRecord, Secret } from "@openagent/ai"
import {
  anthropic,
  anthropicCompatible,
  google,
  openai,
  openaiCompatible,
  bifrost
} from "@openagent/ai/providers"
import type { ProviderManager } from "./provider-manager.ts"

export type SupportedProviderId =
  | "openai"
  | "anthropic"
  | "google"
  | "bifrost"
  | "openai-compatible"
  | "anthropic-compatible"

export interface ModelResolutionInput {
  readonly provider?: string
  readonly model?: string
  readonly baseURL?: string
}

export interface ModelResolverOptions {
  readonly defaultModel?: ModelRecord<"language", Record<string, unknown>>
  readonly defaultProvider?: string
  readonly defaultModelId?: string
  readonly env?: Readonly<Record<string, string | undefined>>
  readonly providerManager?: ProviderManager
}

export class SidecarRequestError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string, options?: { readonly cause?: unknown }) {
    super(message, options)
    this.name = "SidecarRequestError"
    this.status = status
    this.code = code
  }
}

const PROVIDER_ENV_VARS: Record<SupportedProviderId, ReadonlyArray<string>> = {
  openai: ["OPENAI_API_KEY"],
  anthropic: ["ANTHROPIC_API_KEY"],
  google: ["GEMINI_API_KEY", "GOOGLE_GENERATIVE_AI_API_KEY"],
  "openai-compatible": ["OPENAI_COMPATIBLE_API_KEY"],
  "anthropic-compatible": ["ANTHROPIC_COMPATIBLE_API_KEY"],
  bifrost: ["BIFROST_VIRTUAL_KEY"],
}

const readProviderEnvKey = (
  provider: SupportedProviderId,
  env: Readonly<Record<string, string | undefined>>,
): string | undefined => {
  const keys = PROVIDER_ENV_VARS[provider]
  for (const key of keys) {
    const val = env[key]
    if (typeof val === "string" && val.trim().length > 0) {
      return val.trim()
    }
  }
  return undefined
}

const buildBuiltinModel = (
  provider: SupportedProviderId,
  modelId: string,
  credential: Secret | string,
  baseURL: string | undefined,
): ModelRecord<"language", Record<string, unknown>> => {
  switch (provider) {
    case "openai":
      return openai({
        apiKey: credential,
        ...(baseURL !== undefined ? { baseURL } : {}),
      }).model(modelId)
    case "bifrost":
      if (!baseURL) {
        throw new SidecarRequestError(
          400,
          "INVALID_REQUEST",
          "Bifrost requires BIFROST_BASE_URL configuration",
        )
      }

      return bifrost({
        apiKey: credential,
        baseURL,
      }).model(modelId)
    case "anthropic":
      return anthropic({
        apiKey: credential,
        ...(baseURL !== undefined ? { baseURL } : {}),
      }).model(modelId)
    case "google":
      return google({
        apiKey: credential,
        ...(baseURL !== undefined ? { baseURL } : {}),
      }).model(modelId)
    case "openai-compatible":
      if (baseURL === undefined) {
        throw new SidecarRequestError(
          400,
          "INVALID_REQUEST",
          `Provider "${provider}" requires a baseURL`,
        )
      }
      return openaiCompatible({ apiKey: credential, baseURL }).model(modelId)
    case "anthropic-compatible":
      if (baseURL === undefined) {
        throw new SidecarRequestError(
          400,
          "INVALID_REQUEST",
          `Provider "${provider}" requires a baseURL`,
        )
      }
      return anthropicCompatible({ apiKey: credential, baseURL }).model(modelId)
  }
}

export const isSupportedProvider = (value: string): value is SupportedProviderId =>
  value === "openai" ||
  value === "anthropic" ||
  value === "google" ||
  value === "openai-compatible" ||
  value === "anthropic-compatible" ||
  value === "bifrost"

/**
 * Resolves a sidecar model lazily from connected ProviderManager credentials (wrapped in Secret),
 * registered plugins, sidecar environment variables, or an injected default test model.
 */
export const resolveSidecarModel = async (
  input: ModelResolutionInput,
  options?: ModelResolverOptions,
): Promise<ModelRecord<"language", Record<string, unknown>>> => {
  const env = options?.env ?? process.env
  const requestedProvider = input.provider ?? options?.defaultProvider
  let requestedModel =
    input.model ?? options?.defaultModelId ?? env.OPENAGENT_DEFAULT_MODEL

  if (requestedProvider === undefined && requestedModel === undefined) {
    if (options?.defaultModel) {
      return options.defaultModel
    }
    throw new SidecarRequestError(
      400,
      "MODEL_NOT_CONFIGURED",
      "No provider/model specified and no default sidecar model is configured",
    )
  }

  if (requestedProvider === undefined) {
    if (options?.defaultModel && input.provider === undefined && input.model === undefined) {
      return options.defaultModel
    }
    throw new SidecarRequestError(
      400,
      "MODEL_NOT_CONFIGURED",
      "Both provider and model are required when overriding the default sidecar model",
    )
  }
  if (requestedProvider === "bifrost") {
    if (input.baseURL !== undefined) {
      throw new SidecarRequestError(
        400,
        "INVALID_REQUEST",
        "Per-request Bifrost baseURL overrides are not permitted",
      )
    }

    if (options?.providerManager?.pluginRegistry.get("bifrost")) {
      throw new SidecarRequestError(
        400,
        "INVALID_REQUEST",
        "Provider ID bifrost is reserved for the gateway",
      )
    }

    if (!requestedModel) {
      throw new SidecarRequestError(
        400,
        "MODEL_NOT_CONFIGURED",
        "Model is required for Bifrost",
      )
    }

    const credential = readProviderEnvKey("bifrost", env)

    if (!credential) {
      throw new SidecarRequestError(
        400,
        "MODEL_NOT_CONFIGURED",
        "Missing BIFROST_VIRTUAL_KEY configuration",
      )
    }

    return buildBuiltinModel(
      "bifrost",
      requestedModel,
      credential,
      env.BIFROST_BASE_URL?.trim(),
    )
  }

  const storedDefinition = options?.providerManager?.getDefinition(requestedProvider)
  if (storedDefinition && input.baseURL !== undefined) {
    const storedRecord = options?.providerManager?.getRecord(requestedProvider)
    if (storedRecord && (storedRecord.status !== "disconnected" || storedRecord.authMode !== "none")) {
      throw new SidecarRequestError(
        400,
        "INVALID_REQUEST",
        "Per-request baseURL overrides are not permitted for stored provider connections",
      )
    }
  }

  const runtimeAuth = options?.providerManager
    ? await options.providerManager.resolveRuntimeAuth(requestedProvider)
    : null

  if (requestedModel === undefined && runtimeAuth?.record.defaultModel) {
    requestedModel = runtimeAuth.record.defaultModel
  }

  const pluginDescriptor = options?.providerManager?.pluginRegistry.get(requestedProvider)
  if (pluginDescriptor) {
    if (runtimeAuth === null) {
      throw new SidecarRequestError(
        400,
        "PROVIDER_NOT_CONNECTED",
        `Provider plugin "${requestedProvider}" is not connected`,
      )
    }
    if (input.baseURL !== undefined) {
      throw new SidecarRequestError(
        400,
        "INVALID_REQUEST",
        "Per-request baseURL overrides are not permitted for stored provider connections",
      )
    }
    const modelId = requestedModel ?? pluginDescriptor.staticModels[0]?.id
    if (!modelId) {
      throw new SidecarRequestError(
        400,
        "MODEL_NOT_CONFIGURED",
        `No model specified for plugin "${requestedProvider}"`,
      )
    }
    return pluginDescriptor.createModel(
      modelId,
      {
        secret: runtimeAuth.secret,
        ...(runtimeAuth.rawSecret?.tokenType !== undefined
          ? { tokenType: runtimeAuth.rawSecret.tokenType }
          : {}),
      },
      runtimeAuth.record.baseURL,
    )
  }

  if (!isSupportedProvider(requestedProvider)) {
    throw new SidecarRequestError(
      400,
      "INVALID_REQUEST",
      `Unknown provider "${requestedProvider}"`,
    )
  }

  if (!requestedModel) {
    throw new SidecarRequestError(
      400,
      "MODEL_NOT_CONFIGURED",
      `Model is required for provider "${requestedProvider}"`,
    )
  }

  if (runtimeAuth !== null && runtimeAuth.secret !== null) {
    if (input.baseURL !== undefined) {
      throw new SidecarRequestError(
        400,
        "INVALID_REQUEST",
        "Per-request baseURL overrides are not permitted for stored provider connections",
      )
    }
    return buildBuiltinModel(
      requestedProvider,
      requestedModel,
      runtimeAuth.secret,
      runtimeAuth.record.baseURL,
    )
  }

  const envApiKey = readProviderEnvKey(requestedProvider, env)
  if (envApiKey) {
    return buildBuiltinModel(
      requestedProvider,
      requestedModel,
      envApiKey,
      input.baseURL,
    )
  }

  throw new SidecarRequestError(
    400,
    options?.providerManager ? "PROVIDER_NOT_CONNECTED" : "MODEL_NOT_CONFIGURED",
    `Missing credentials or active connection for provider "${requestedProvider}"`,
  )
}

export interface SidecarRuntimeConfig {
  readonly client: AIClient
  readonly resolverOptions: ModelResolverOptions
}
