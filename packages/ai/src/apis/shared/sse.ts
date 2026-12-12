import { toAIError } from "../../core/errors.ts"
import type { CompiledRequest } from "../../core/request.ts"
import { buildUrlWithQuery, normalizeJsonHeaders } from "./compile-helpers.ts"
import { normalizeProviderHttpError } from "./error-map.ts"

export interface SSEFrame {
  readonly event?: string
  readonly data: string
  readonly id?: string
}

const cancelReaderQuietly = async (reader: { cancel(): Promise<unknown> }): Promise<void> => {
  try {
    await reader.cancel()
  } catch (cancelErr: unknown) {
    // Cancelling an already-closed stream reader is a no-op and must not mask the stream outcome
    void cancelErr
  }
}

/**
 * Incrementally parse a Web Response's SSE body into `{ event?, data, id? }` frames.
 * Handles `\r\n` / `\n`, multi-line `data:` fields, comments (`:`), and `[DONE]`.
 */
export async function* parseSSEStream(
  response: Response,
  signal?: AbortSignal,
): AsyncGenerator<SSEFrame> {
  if (!response.body) {
    return
  }

  const reader = response.body.getReader()
  const decoder = new TextDecoder("utf-8")
  let buffer = ""
  let currentEvent: string | undefined
  let currentId: string | undefined
  let dataLines: Array<string> = []

  const flushFrame = (): SSEFrame | undefined => {
    if (dataLines.length === 0) {
      currentEvent = undefined
      currentId = undefined
      return undefined
    }
    const data = dataLines.join("\n")
    const frame: SSEFrame = {
      ...(currentEvent !== undefined ? { event: currentEvent } : {}),
      data,
      ...(currentId !== undefined ? { id: currentId } : {}),
    }
    currentEvent = undefined
    currentId = undefined
    dataLines = []
    return frame
  }

  const processLine = (rawLine: string): SSEFrame | "done" | undefined => {
    const line = rawLine.endsWith("\r") ? rawLine.slice(0, -1) : rawLine
    if (line.length === 0) {
      const frame = flushFrame()
      if (frame && frame.data.trim() === "[DONE]") {
        return "done"
      }
      return frame
    }
    if (line.startsWith(":")) {
      return undefined
    }
    const colonIdx = line.indexOf(":")
    const field = colonIdx === -1 ? line : line.slice(0, colonIdx)
    let value = colonIdx === -1 ? "" : line.slice(colonIdx + 1)
    if (value.startsWith(" ")) {
      value = value.slice(1)
    }

    switch (field) {
      case "event":
        currentEvent = value
        break
      case "data":
        dataLines.push(value)
        break
      case "id":
        currentId = value
        break
      default:
        break
    }
    return undefined
  }

  const onAbort = (): void => {
    void cancelReaderQuietly(reader)
  }

  if (signal) {
    if (signal.aborted) {
      await cancelReaderQuietly(reader)
      throw toAIError(new DOMException("Aborted", "AbortError"))
    }
    signal.addEventListener("abort", onAbort, { once: true })
  }

  try {
    while (true) {
      const { value, done } = await reader.read()
      if (done) {
        break
      }
      buffer += decoder.decode(value, { stream: true })

      let newlineIdx = buffer.indexOf("\n")
      while (newlineIdx !== -1) {
        const line = buffer.slice(0, newlineIdx)
        buffer = buffer.slice(newlineIdx + 1)
        const outcome = processLine(line)
        if (outcome === "done") {
          return
        }
        if (outcome !== undefined) {
          yield outcome
        }
        newlineIdx = buffer.indexOf("\n")
      }
    }

    buffer += decoder.decode()
    if (buffer.length > 0) {
      const trailingLines = buffer.split("\n")
      for (const line of trailingLines) {
        const outcome = processLine(line)
        if (outcome === "done") {
          return
        }
        if (outcome !== undefined) {
          yield outcome
        }
      }
    }

    const finalFrame = flushFrame()
    if (finalFrame && finalFrame.data.trim() !== "[DONE]") {
      yield finalFrame
    }
  } catch (error: unknown) {
    throw toAIError(error, "Failed reading SSE stream")
  } finally {
    if (signal) {
      signal.removeEventListener("abort", onAbort)
    }
    try {
      reader.releaseLock()
    } catch (releaseErr: unknown) {
      // Reader lock may already be released on cancel or close
      void releaseErr
    }
  }
}

export async function* postSSEJsonFrames(options: {
  readonly compiled: CompiledRequest
  readonly providerHint: "openai" | "anthropic" | "google"
  readonly apiLabel: string
  readonly fetch: typeof globalThis.fetch
  readonly signal: AbortSignal
}): AsyncGenerator<{ readonly frame: SSEFrame; readonly data: Record<string, unknown> }> {
  const fullUrl = buildUrlWithQuery(options.compiled.url, options.compiled.query)
  const response = await options.fetch(fullUrl, {
    method: "POST",
    headers: normalizeJsonHeaders(options.compiled.headers),
    body: JSON.stringify(options.compiled.body),
    signal: options.signal,
  })

  if (!response.ok) {
    throw await normalizeProviderHttpError(response, options.providerHint)
  }

  for await (const frame of parseSSEStream(response, options.signal)) {
    let parsed: Record<string, unknown>
    try {
      parsed = JSON.parse(frame.data) as Record<string, unknown>
    } catch (parseErr: unknown) {
      throw toAIError(parseErr, `Invalid JSON frame in ${options.apiLabel} SSE stream`)
    }
    yield { frame, data: parsed }
  }
}
