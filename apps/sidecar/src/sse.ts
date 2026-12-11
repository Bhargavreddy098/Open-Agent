import { AIError, type AIClient, type ModelRecord, type RequestInput } from "@openagent/ai"

export interface SidecarSseError {
  readonly kind: string
  readonly message: string
  readonly isRetryable: boolean
  readonly status?: number
  readonly code?: string
}

const textEncoder = new TextEncoder()

export const formatSseFrame = (event: string, data: unknown, id?: string): Uint8Array =>
  textEncoder.encode(`${id === undefined ? "" : `id: ${id}\n`}event: ${event}\ndata: ${JSON.stringify(data)}\n\n`)

/**
 * Normalizes any thrown value (AIError or runtime failure) into a SidecarSseError payload.
 */
export const normalizeSseError = (error: unknown): SidecarSseError => {
  if (error instanceof AIError) {
    const details = error.details
    const status = "status" in details && typeof details.status === "number" ? details.status : undefined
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

/**
 * Creates a cancellable SSE ReadableStream wrapping client.stream(...) with AbortSignal propagation.
 */
export const createSseResponseStream = (options: {
  readonly client: AIClient
  readonly model: ModelRecord<"language", Record<string, unknown>>
  readonly input: Pick<RequestInput, "prompt" | "messages" | "system">
  readonly requestSignal: AbortSignal
}): ReadableStream<Uint8Array> => {
  const abortController = new AbortController()
  const onRequestAbort = (): void => {
    abortController.abort(options.requestSignal.reason)
  }

  if (options.requestSignal.aborted) {
    abortController.abort(options.requestSignal.reason)
  } else {
    options.requestSignal.addEventListener("abort", onRequestAbort, { once: true })
  }

  const cleanupSignal = (): void => {
    options.requestSignal.removeEventListener("abort", onRequestAbort)
  }

  return new ReadableStream<Uint8Array>({
    async start(controller): Promise<void> {
      try {
        const sdkRequest = {
          model: options.model,
          ...options.input,
        }
        const stream = options.client.stream(sdkRequest, {
          signal: abortController.signal,
        })

        for await (const event of stream) {
          if (abortController.signal.aborted) {
            break
          }
          controller.enqueue(formatSseFrame(event.type, event))
        }
      } catch (error: unknown) {
        if (!abortController.signal.aborted) {
          const payload = normalizeSseError(error)
          try {
            controller.enqueue(formatSseFrame("error", payload))
          } catch (enqueueError: unknown) {
            void enqueueError
          }
        }
      } finally {
        cleanupSignal()
        try {
          controller.close()
        } catch (closeError: unknown) {
          void closeError
        }
      }
    },
    cancel(reason?: unknown): void {
      abortController.abort(reason)
      cleanupSignal()
    },
  })
}
