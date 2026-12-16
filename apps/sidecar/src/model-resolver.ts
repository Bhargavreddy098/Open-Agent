import { Secret, type ModelRecord } from "@openagent/ai"
import { bifrost } from "@openagent/ai/providers"

export interface ModelResolutionInput {
  readonly connectionId?: string
  readonly provider?: string
  readonly model?: string
  readonly baseURL?: string
}

export interface ModelResolverOptions {
  readonly resolveCredential?: (
    id: string,
    model: string,
  ) => Promise<{ providerId: string; apiKey: Secret }>
  readonly defaultModelId?: string
  readonly env?: Readonly<Record<string, string | undefined>>
}

export class SidecarRequestError extends Error {
  readonly status: number
  readonly code: string

  constructor(
    status: number,
    code: string,
    message: string,
    options?: { readonly cause?: unknown },
  ) {
    super(message, options)
    this.name = "SidecarRequestError"
    this.status = status
    this.code = code
  }
}

export const validateTrustedInferenceUrl = (rawBaseUrl: string | undefined): string => {
  const baseURL = rawBaseUrl?.trim().replace(/\/+$/, "")
  const parsedUrl = baseURL && URL.canParse(baseURL) ? new URL(baseURL) : undefined

  const isLoopbackHttp =
    parsedUrl?.protocol === "http:" &&
    ["localhost", "127.0.0.1", "[::1]"].includes(parsedUrl.hostname)

  const isValid =
    Boolean(baseURL) &&
    parsedUrl !== undefined &&
    !parsedUrl.username &&
    !parsedUrl.password &&
    !parsedUrl.search &&
    !parsedUrl.hash &&
    (parsedUrl.protocol === "https:" || isLoopbackHttp)

  if (!isValid || !baseURL) {
    throw new SidecarRequestError(
      400,
      "INVALID_REQUEST",
      "Set BIFROST_BASE_URL to an HTTPS or loopback gateway URL",
    )
  }

  return baseURL
}

export const resolveInferenceBaseUrl = (
  env: Readonly<Record<string, string | undefined>> = process.env,
): string => {
  const explicit = env.BIFROST_BASE_URL?.trim()
  if (explicit) {
    return validateTrustedInferenceUrl(explicit)
  }

  const management = env.BIFROST_MANAGEMENT_URL?.trim()
  if (management) {
    const origin = validateTrustedInferenceUrl(management)
    return origin.endsWith("/v1") ? origin : `${origin}/v1`
  }

  return validateTrustedInferenceUrl(undefined)
}

export const resolveSidecarModel = async (
  input: ModelResolutionInput,
  options?: ModelResolverOptions,
): Promise<ModelRecord<"language", Record<string, unknown>>> => {
  if (input.baseURL !== undefined || input.provider !== undefined) {
    throw new SidecarRequestError(400, "INVALID_REQUEST", "Select a provider connection")
  }

  const model = input.model?.trim()
  if (!input.connectionId || !model || !options?.resolveCredential) {
    throw new SidecarRequestError(
      400,
      "MODEL_NOT_CONFIGURED",
      "Select a connected provider and model",
    )
  }

  const baseURL = resolveInferenceBaseUrl(options.env ?? process.env)
  try {
    const { providerId, apiKey } = await options.resolveCredential(input.connectionId, model)
    return bifrost({ baseURL, apiKey: Secret.value(apiKey) }).model(`${providerId}/${model}`)
  } catch {
    throw new SidecarRequestError(403, "MODEL_NOT_ALLOWED", "Connection or model unavailable")
  }
}
