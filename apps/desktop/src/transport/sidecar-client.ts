import { parseConnections, parseProviderCatalog, parseModels, type ProviderCatalogResponse,
  type ProviderConnection, type ConnectionInput } from "../contracts/index.ts"
import type {
  DiscoveredModelCatalog,
  ProviderSummary,
  SidecarConnection,
  SidecarErrorResponse,
  SidecarSseError,
  StreamEvent,
} from "../contracts/sidecar.ts"
import type { SidecarIpcBridge } from "./tauri-ipc.ts"

export type ChatStreamRequest = {
  readonly connectionId?: string
  readonly system?: string
  readonly provider?: string
  readonly model?: string
} & (
  | { readonly prompt: string; readonly messages?: never }
  | { readonly prompt?: never; readonly messages: ReadonlyArray<{ readonly role: "user" | "assistant"; readonly content: string }> }
)

export type AgentRunRequest = ChatStreamRequest & {
  readonly maxTurns?: number
  readonly maxDurationMs?: number
  readonly tools?: ReadonlyArray<string>
}

export interface AgentRunCancelResult {
  readonly runId: string
  readonly cancelled: boolean
  readonly status: string
  readonly alreadyTerminal?: boolean
}

export interface StreamChatOptions {
  readonly signal: AbortSignal
  readonly onEvent: (event: StreamEvent) => void
}

export interface SidecarClient {
  listProviderCatalog(): Promise<ProviderCatalogResponse>
  listConnections(): Promise<ProviderConnection[]>
  connectProvider(input: ConnectionInput): Promise<void>
  changeConnection(id: string, action: "rotate" | "recover" | "disconnect", apiKey?: string): Promise<void>
  streamChat(request: ChatStreamRequest, options: StreamChatOptions): Promise<void>
  runAgent(request: AgentRunRequest, options: StreamChatOptions): Promise<void>
  cancelAgentRun(runId: string): Promise<AgentRunCancelResult>
  listProviders(): Promise<ReadonlyArray<ProviderSummary>>
  listProviderModels(providerId: string, refresh?: boolean): Promise<DiscoveredModelCatalog>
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

export class SidecarStreamReadError extends Error {
  constructor(message: string, options?: { readonly cause?: unknown }) {
    super(message, options)
    this.name = "SidecarStreamReadError"
  }
}

const isAbortError = (error: unknown, signal?: AbortSignal): boolean => {
  if (signal?.aborted) {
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

const normalizeSidecarHeaders = (
  token: string,
  hasBody: boolean,
  extraHeaders?: Readonly<Record<string, string>>,
): Record<string, string> => {
  const headers: Record<string, string> = {}
  if (extraHeaders) {
    for (const [key, value] of Object.entries(extraHeaders)) {
      if (key.toLowerCase() === "content-type" || key.toLowerCase() === "authorization") {
        continue
      }
      headers[key] = value
    }
  }
  headers.Authorization = `Bearer ${token}`
  if (hasBody) {
    headers["Content-Type"] = "application/json"
  }
  return headers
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

  const executeWithRefresh = async (
    path: string,
    init: {
      readonly method: "GET" | "POST" | "DELETE"
      readonly body?: string
      readonly headers?: Readonly<Record<string, string>>
      readonly signal?: AbortSignal
    },
  ): Promise<Response | null> => {
    const sendOnce = async (conn: SidecarConnection): Promise<Response> => {
      const headers = normalizeSidecarHeaders(conn.token, init.body !== undefined, init.headers)
      return fetchFn(`${conn.baseUrl}${path}`, {
        method: init.method,
        redirect: "error",
        headers,
        ...(init.body !== undefined ? { body: init.body } : {}),
        ...(init.signal !== undefined ? { signal: init.signal } : {}),
      })
    }

    const mutation = path.startsWith("/v1/provider-connections") && init.method !== "GET"
    let response: Response
    let conn = await getConnection(false)

    try {
      response = await sendOnce(conn)
      if (response.status === 401 && !mutation && !init.signal?.aborted) {
        cachedConnection = null
        conn = await getConnection(true)
        response = await sendOnce(conn)
      }
    } catch (error: unknown) {
      if (isAbortError(error, init.signal)) {
        return null
      }
      cachedConnection = null
      if (mutation) throw new Error("Connection status unknown. Reload providers before retrying.")
      conn = await getConnection(true)
      response = await sendOnce(conn)
    }

    if (!response.ok) {
      throw await parseHttpError(response)
    }
    return response
  }

  const requestJson = async <T>(
    path: string,
    method: "GET" | "POST" | "DELETE",
    body?: unknown,
  ): Promise<T> => {
    const response = await executeWithRefresh(path, {
      method,
      ...(body !== undefined ? { body: JSON.stringify(body) } : {}),
    })
    if (response === null) {
      throw new Error("Request aborted")
    }
    return (await response.json()) as T
  }

  const consumeSseStream = async (
    path: string,
    body: unknown,
    options: StreamChatOptions,
  ): Promise<void> => {
    const response = await executeWithRefresh(path, {
      method: "POST",
      body: JSON.stringify(body),
      signal: options.signal,
    })

    if (response === null) {
      return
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
        throw new SidecarStreamReadError(
          error instanceof Error ? error.message : "SSE stream read failed",
          { cause: error },
        )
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
  }

  return {
    clearCachedConnection(): void {
      cachedConnection = null
    },

    async listProviders(): Promise<ReadonlyArray<ProviderSummary>> {
      const data = await requestJson<{ readonly providers: ReadonlyArray<ProviderSummary> }>(
        "/v1/providers",
        "GET",
      )
      return data.providers
    },

    async listProviderCatalog() {
      return parseProviderCatalog(await requestJson("/v1/providers/catalog", "GET"))
    },
    async listConnections() {
      return parseConnections(await requestJson("/v1/provider-connections", "GET"))
    },
    async connectProvider(input) {
      await requestJson("/v1/provider-connections", "POST", input)
    },
    async changeConnection(id, action, apiKey) {
      const path = "/v1/provider-connections/" + encodeURIComponent(id)
      if (action === "disconnect") await requestJson(path, "DELETE")
      else await requestJson(path + "/" + action, "POST", action === "rotate" ? { apiKey } : undefined)
    },
    async listProviderModels(
      providerId: string,
      refresh = false,
    ): Promise<DiscoveredModelCatalog> {
      const path = "/v1/provider-connections/" + encodeURIComponent(providerId) + "/models"
      return parseModels(await requestJson(refresh ? path + "/refresh" : path, refresh ? "POST" : "GET"), providerId)
    },

    async streamChat(request: ChatStreamRequest, options: StreamChatOptions): Promise<void> {
      return consumeSseStream("/v1/chat/stream", request, options)
    },

    async runAgent(request: AgentRunRequest, options: StreamChatOptions): Promise<void> {
      return consumeSseStream("/v1/agent/run", request, options)
    },

    async cancelAgentRun(runId: string): Promise<AgentRunCancelResult> {
      return requestJson<AgentRunCancelResult>(
        `/v1/agent/runs/${encodeURIComponent(runId)}/cancel`,
        "POST",
      )
    },
  }
}
