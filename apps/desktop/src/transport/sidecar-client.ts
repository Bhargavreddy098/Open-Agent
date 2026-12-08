import type {
  SidecarConnection,
  SidecarErrorResponse,
  SidecarSseError,
  StreamEvent,
} from "../types/sidecar.ts"
import type { SidecarIpcBridge } from "./tauri-ipc.ts"

export interface ChatStreamRequest {
  readonly prompt: string
  readonly system?: string
  readonly provider?: string
  readonly model?: string
}

export interface StreamChatOptions {
  readonly signal: AbortSignal
  readonly onEvent: (event: StreamEvent) => void
}

export interface SidecarClient {
  streamChat(request: ChatStreamRequest, options: StreamChatOptions): Promise<void>
  clearCachedConnection(): void
}

export class SidecarHttpError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string, options?: { readonly cause?: unknown }) {
    super(message, options)
    this.name = "SidecarHttpError"
    this.status = status
    this.code = code
  }
}

const isAbortError = (error: unknown, signal: AbortSignal): boolean => {
  if (signal.aborted) {
    return true
  }
  return error instanceof Error && error.name === "AbortError"
}

const parseHttpError = async (response: Response): Promise<SidecarHttpError> => {
  try {
    const body = (await response.json()) as Partial<SidecarErrorResponse>
    const code = typeof body.error?.code === "string" ? body.error.code : `HTTP_${response.status}`
    const message =
      typeof body.error?.message === "string"
        ? body.error.message
        : `Sidecar responded with HTTP ${response.status}`
    return new SidecarHttpError(response.status, code, message)
  } catch (error: unknown) {
    return new SidecarHttpError(
      response.status,
      `HTTP_${response.status}`,
      `Sidecar responded with HTTP ${response.status}`,
      { cause: error },
    )
  }
}

const parseSseBlock = (block: string): StreamEvent | null => {
  let eventName = "message"
  const dataLines: Array<string> = []

  for (const line of block.split(/\r?\n/)) {
    if (line.startsWith("event:")) {
      eventName = line.slice("event:".length).trim()
    } else if (line.startsWith("data:")) {
      dataLines.push(line.slice("data:".length).trim())
    }
  }

  if (dataLines.length === 0) {
    return null
  }

  const parsed = JSON.parse(dataLines.join("\n")) as unknown
  if (eventName === "error" && typeof parsed === "object" && parsed !== null) {
    return {
      type: "error",
      error: parsed as SidecarSseError,
    }
  }
  if (typeof parsed === "object" && parsed !== null) {
    const obj = parsed as Record<string, unknown>
    return {
      ...obj,
      type: typeof obj.type === "string" ? obj.type : eventName,
    }
  }
  return null
}

/**
 * Creates an authenticated localhost HTTP/SSE client with single-retry 401/disconnect recovery.
 */
export const createSidecarClient = (deps: {
  readonly ipc: SidecarIpcBridge
  readonly fetchImpl?: typeof globalThis.fetch
}): SidecarClient => {
  const fetchFn = deps.fetchImpl ?? globalThis.fetch
  let cachedConnection: SidecarConnection | null = null

  const getConnection = async (forceRefresh: boolean): Promise<SidecarConnection> => {
    if (!forceRefresh && cachedConnection !== null) {
      return cachedConnection
    }
    const fresh = await deps.ipc.getSidecarConnection()
    cachedConnection = fresh
    return fresh
  }

  const postStream = async (
    conn: SidecarConnection,
    request: ChatStreamRequest,
    signal: AbortSignal,
  ): Promise<Response> =>
    fetchFn(`${conn.baseUrl}/v1/chat/stream`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${conn.token}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify(request),
      signal,
    })

  return {
    clearCachedConnection(): void {
      cachedConnection = null
    },

    async streamChat(request: ChatStreamRequest, options: StreamChatOptions): Promise<void> {
      let response: Response
      let conn = await getConnection(false)

      try {
        response = await postStream(conn, request, options.signal)
        if (response.status === 401 && !options.signal.aborted) {
          cachedConnection = null
          conn = await getConnection(true)
          response = await postStream(conn, request, options.signal)
        }
      } catch (error: unknown) {
        if (isAbortError(error, options.signal)) {
          return
        }
        // Retry once against refreshed IPC connection in case sidecar restarted onto a new port.
        cachedConnection = null
        conn = await getConnection(true)
        response = await postStream(conn, request, options.signal)
      }

      if (!response.ok) {
        throw await parseHttpError(response)
      }

      if (!response.body) {
        throw new Error("Sidecar stream response had an empty body")
      }

      const reader = response.body.getReader()
      const decoder = new TextDecoder()
      let buffer = ""

      const onAbortRead = (): void => {
        void reader.cancel().catch((err: unknown) => {
          void err
        })
      }
      if (options.signal.aborted) {
        onAbortRead()
      } else {
        options.signal.addEventListener("abort", onAbortRead, { once: true })
      }

      try {
        while (!options.signal.aborted) {
          const { done, value } = await reader.read()
          if (done) {
            break
          }
          buffer += decoder.decode(value, { stream: true })

          let splitMatch = /\r?\n\r?\n/.exec(buffer)
          while (splitMatch !== null && splitMatch.index !== undefined) {
            const rawBlock = buffer.slice(0, splitMatch.index).trim()
            buffer = buffer.slice(splitMatch.index + splitMatch[0].length)
            if (rawBlock.length > 0) {
              const parsed = parseSseBlock(rawBlock)
              if (parsed !== null) {
                options.onEvent(parsed)
              }
            }
            splitMatch = /\r?\n\r?\n/.exec(buffer)
          }
        }

        const trailing = `${buffer}${decoder.decode()}`.trim()
        if (trailing.length > 0 && !options.signal.aborted) {
          const parsed = parseSseBlock(trailing)
          if (parsed !== null) {
            options.onEvent(parsed)
          }
        }
      } catch (error: unknown) {
        if (!isAbortError(error, options.signal)) {
          throw error instanceof Error
            ? error
            : new Error("SSE stream read failed", { cause: error })
        }
      } finally {
        options.signal.removeEventListener("abort", onAbortRead)
        try {
          await reader.cancel()
        } catch (cancelErr: unknown) {
          void cancelErr
        }
        reader.releaseLock()
      }
    },
  }
}
