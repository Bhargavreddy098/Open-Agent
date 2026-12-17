import { AIError, type AIClient, type ModelRecord, type RequestInput } from "@openagent/ai"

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
  let streamClosed = false
  const handleRequestAbort = () => {
    abortController.abort(options.requestSignal.reason)
  }

  if (options.requestSignal.aborted) {
    abortController.abort(options.requestSignal.reason)
  } else {
    options.requestSignal.addEventListener("abort", handleRequestAbort, { once: true })
  }

  const cleanupSignal = () => {
    options.requestSignal.removeEventListener("abort", handleRequestAbort)
  }

  return new ReadableStream<Uint8Array>({
    async start(controller) {
      try {
        const stream = options.client.stream(
          { model: options.model, ...options.input },
          { signal: abortController.signal },
        )

        for await (const event of stream) {
          if (abortController.signal.aborted || streamClosed) {
            break
          }
          controller.enqueue(formatSseFrame(event.type, event))
        }
      } catch (error) {
        if (!abortController.signal.aborted && !streamClosed) {
          const payload = normalizeSseError(error)
          try {
            controller.enqueue(formatSseFrame("error", payload))
          } catch (enqueueError: unknown) {
            void enqueueError
          }
        }
      } finally {
        cleanupSignal()
        if (!streamClosed) {
          streamClosed = true
          try {
            controller.close()
          } catch (closeError: unknown) {
            void closeError
          }
        }
      }
    },
    cancel(reason?: unknown) {
      streamClosed = true
      abortController.abort(reason)
      cleanupSignal()
    },
  })
}
