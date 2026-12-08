import type { AIClient, ModelRecord } from "@openagent/ai"
import {
  anthropic,
  anthropicCompatible,
  google,
  openai,
  openaiCompatible,
} from "@openagent/ai/providers"

export type SupportedProviderId =
  | "openai"
  | "anthropic"
  | "google"
  | "openai-compatible"
  | "anthropic-compatible"

export interface ModelResolutionInput {
  readonly provider?: SupportedProviderId
  readonly model?: string
  readonly baseURL?: string
}

export interface ModelResolverOptions {
  readonly defaultModel?: ModelRecord<"language", Record<string, unknown>>
  readonly defaultProvider?: SupportedProviderId
  readonly defaultModelId?: string
  readonly env?: Readonly<Record<string, string | undefined>>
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

const buildProviderModel = (
  provider: SupportedProviderId,
  modelId: string,
  baseURL: string | undefined,
  env: Readonly<Record<string, string | undefined>>,
): ModelRecord<"language", Record<string, unknown>> => {
  const apiKey = readProviderEnvKey(provider, env)
  if (!apiKey) {
    throw new SidecarRequestError(
      400,
      "MODEL_NOT_CONFIGURED",
      `Missing sidecar environment API key for provider "${provider}"`,
    )
  }

  switch (provider) {
    case "openai":
      return openai({
        apiKey,
        ...(baseURL !== undefined ? { baseURL } : {}),
      }).model(modelId)
    case "anthropic":
      return anthropic({
        apiKey,
        ...(baseURL !== undefined ? { baseURL } : {}),
      }).model(modelId)
    case "google":
      return google({
        apiKey,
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
      return openaiCompatible({ apiKey, baseURL }).model(modelId)
    case "anthropic-compatible":
      if (baseURL === undefined) {
        throw new SidecarRequestError(
          400,
          "INVALID_REQUEST",
          `Provider "${provider}" requires a baseURL`,
        )
      }
      return anthropicCompatible({ apiKey, baseURL }).model(modelId)
  }
}

export const isSupportedProvider = (value: string): value is SupportedProviderId =>
  value === "openai" ||
  value === "anthropic" ||
  value === "google" ||
  value === "openai-compatible" ||
  value === "anthropic-compatible"

/**
 * Resolves a sidecar model strictly from server configuration or sidecar environment variables.
 * Never consumes raw API keys sent from the WebView.
 */
export const resolveSidecarModel = (
  input: ModelResolutionInput,
  options?: ModelResolverOptions,
): ModelRecord<"language", Record<string, unknown>> => {
  const env = options?.env ?? process.env
  const requestedProvider = input.provider ?? options?.defaultProvider
  const requestedModel =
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

  if (requestedProvider === undefined || requestedModel === undefined) {
    if (options?.defaultModel && input.provider === undefined && input.model === undefined) {
      return options.defaultModel
    }
    throw new SidecarRequestError(
      400,
      "MODEL_NOT_CONFIGURED",
      "Both provider and model are required when overriding the default sidecar model",
    )
  }

  return buildProviderModel(requestedProvider, requestedModel, input.baseURL, env)
}

export interface SidecarRuntimeConfig {
  readonly client: AIClient
  readonly resolverOptions: ModelResolverOptions
}
