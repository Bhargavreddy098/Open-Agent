import type { AIClient, ModelRecord } from "@openagent/ai"
import { bifrost } from "@openagent/ai/providers"

export interface ModelResolutionInput {
  readonly provider?: string
  readonly model?: string
  readonly baseURL?: string
}

export interface ModelResolverOptions {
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

export const isSupportedProvider = (value: string): value is "bifrost" => value === "bifrost"

export function gatewayConfig(options: ModelResolverOptions = {}) {
  const env = options.env ?? process.env
  const baseURL = env.BIFROST_BASE_URL?.trim().replace(/\/+$/, "")
  const apiKey = env.BIFROST_VIRTUAL_KEY?.trim()
  const defaultModel = (options.defaultModelId ?? env.OPENAGENT_DEFAULT_MODEL)?.trim()
  if (!apiKey) {
    throw new SidecarRequestError(400, "MODEL_NOT_CONFIGURED", "Missing BIFROST_VIRTUAL_KEY configuration")
  }
  const url = baseURL && URL.canParse(baseURL) ? new URL(baseURL) : undefined
  if (!baseURL || !url || url.username || url.password || url.search || url.hash ||
      !(url.protocol === "https:" || (url.protocol === "http:" &&
        ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname)))) {
    throw new SidecarRequestError(400, "INVALID_REQUEST", "Set BIFROST_BASE_URL to an HTTPS or loopback gateway URL")
  }
  return { baseURL, apiKey, defaultModel }
}

export const resolveSidecarModel = async (
  input: ModelResolutionInput,
  options?: ModelResolverOptions,
): Promise<ModelRecord<"language", Record<string, unknown>>> => {
  if (input.baseURL !== undefined || (input.provider !== undefined && !isSupportedProvider(input.provider))) {
    throw new SidecarRequestError(400, "INVALID_REQUEST", "Only the configured Bifrost gateway is supported")
  }
  const { baseURL, apiKey, defaultModel } = gatewayConfig(options)
  const model = input.model?.trim() ?? defaultModel
  if (!model) throw new SidecarRequestError(400, "MODEL_NOT_CONFIGURED", "Model is required for Bifrost")
  return bifrost({ baseURL, apiKey }).model(model)
}

export interface SidecarRuntimeConfig {
  readonly client: AIClient
  readonly resolverOptions: ModelResolverOptions
}
