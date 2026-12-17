import { AIError } from "@openagent/ai"

export interface SidecarSseError {
  readonly kind: string
  readonly message: string
  readonly isRetryable: boolean
  readonly status?: number
  readonly code?: string
}

const textEncoder = new TextEncoder()

export const formatSseFrame = (event: string, data: unknown, id?: string): Uint8Array => {
  const idPrefix = id === undefined ? "" : `id: ${id}\n`
  return textEncoder.encode(`${idPrefix}event: ${event}\ndata: ${JSON.stringify(data)}\n\n`)
}

/**
 * Normalizes any thrown value (AIError or runtime failure) into a SidecarSseError payload.
 */
export const normalizeSseError = (error: unknown): SidecarSseError => {
  if (error instanceof AIError) {
    const details = error.details
    const status =
      "status" in details && typeof details.status === "number" ? details.status : undefined
    const code = "code" in details && typeof details.code === "string" ? details.code : undefined

    return {
      kind: details.kind,
      message: error.message,
      isRetryable: error.isRetryable,
      ...(status !== undefined ? { status } : {}),
      ...(code !== undefined ? { code } : {}),
    }
  }

  if (error instanceof Error) {
    return {
      kind: "stream-error",
      message: error.message,
      isRetryable: false,
    }
  }

  return {
    kind: "stream-error",
    message: typeof error === "string" ? error : "Unexpected sidecar stream failure",
    isRetryable: false,
  }
}

