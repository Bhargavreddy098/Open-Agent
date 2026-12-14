import {
  parseConnections,
  parseModels,
  parseProviderCatalog,
  type ConnectionInput,
  type ProviderCatalogResponse,
  type ProviderConnection,
} from "../contracts/index.ts"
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
  | {
      readonly prompt?: never
      readonly messages: ReadonlyArray<{ readonly role: "user" | "assistant"; readonly content: string }>
    }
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
  listConnections(): Promise<Array<ProviderConnection>>
  connectProvider(input: ConnectionInput): Promise<void>
  changeConnection(
    id: string,
    action: "rotate" | "recover" | "disconnect",
    apiKey?: string,
  ): Promise<void>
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

  constructor(
    status: number,
    code: string,
    message: string,
    options?: { readonly cause?: unknown },
  ) {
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

function isAbortError(error: unknown, signal?: AbortSignal): boolean {
  if (signal?.aborted) {
    return true
  }
  return error instanceof Error && error.name === "AbortError"
}

async function parseHttpError(response: Response): Promise<SidecarHttpError> {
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

function parseSseBlock(block: string): StreamEvent | null {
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
  if (typeof parsed !== "object" || parsed === null) {
    return null
  }

  if (eventName === "error") {
    return {
      type: "error",
      error: parsed as SidecarSseError,
    }
  }

  const payload = parsed as Record<string, unknown>
  return {
    ...payload,
    type: typeof payload.type === "string" ? payload.type : eventName,
  }
}

function buildHeaders(
  token: string,
  hasBody: boolean,
  extraHeaders?: Readonly<Record<string, string>>,
): Record<string, string> {
  const headers: Record<string, string> = {}
  if (extraHeaders) {
    for (const [key, value] of Object.entries(extraHeaders)) {
      const lower = key.toLowerCase()
      if (lower !== "content-type" && lower !== "authorization") {
        headers[key] = value
      }
    }
  }

  headers.Authorization = `Bearer ${token}`
  if (hasBody) {
    headers["Content-Type"] = "application/json"
  }
  return headers
}

/**
 * Authenticated localhost HTTP/SSE client with single-retry recovery on stale 401 or restart.
 */
export function createSidecarClient(deps: {
  readonly ipc: SidecarIpcBridge
  readonly fetchImpl?: typeof globalThis.fetch
}): SidecarClient {
  const fetchFn = deps.fetchImpl ?? globalThis.fetch
  let cachedConnection: SidecarConnection | null = null

  async function getConnection(forceRefresh: boolean): Promise<SidecarConnection> {
    if (!forceRefresh && cachedConnection !== null) {
      return cachedConnection
    }
    const fresh = await deps.ipc.getSidecarConnection()
    cachedConnection = fresh
    return fresh
  }

  async function sendRequest(
    path: string,
    init: {
      readonly method: "GET" | "POST" | "DELETE"
      readonly body?: string
      readonly headers?: Readonly<Record<string, string>>
      readonly signal?: AbortSignal
    },
  ): Promise<Response | null> {
    async function sendOnce(conn: SidecarConnection): Promise<Response> {
      const requestInit: RequestInit = {
        method: init.method,
        redirect: "error",
        headers: buildHeaders(conn.token, init.body !== undefined, init.headers),
      }
      if (init.body !== undefined) {
        requestInit.body = init.body
      }
      if (init.signal !== undefined) {
        requestInit.signal = init.signal
      }
      return fetchFn(`${conn.baseUrl}${path}`, requestInit)
    }

    const isConnectionMutation =
      path.startsWith("/v1/provider-connections") && init.method !== "GET"

    let connection = await getConnection(false)
    let response: Response

    try {
      response = await sendOnce(connection)
      if (response.status === 401 && !isConnectionMutation && !init.signal?.aborted) {
        cachedConnection = null
        connection = await getConnection(true)
        response = await sendOnce(connection)
      }
    } catch (error: unknown) {
      if (isAbortError(error, init.signal)) {
        return null
      }
      cachedConnection = null
      if (isConnectionMutation) {
        throw new Error("Connection status unknown. Reload providers before retrying.")
      }
      connection = await getConnection(true)
      response = await sendOnce(connection)
    }

    if (!response.ok) {
      throw await parseHttpError(response)
    }

    return response
  }

  async function requestJson(
    path: string,
    method: "GET" | "POST" | "DELETE",
    body?: unknown,
  ): Promise<unknown> {
    const requestInit =
      body !== undefined
        ? { method, body: JSON.stringify(body) }
        : { method }

    const response = await sendRequest(path, requestInit)
    if (response === null) {
      throw new Error("Request aborted")
    }
    return response.json()
  }

  async function consumeSseStream(
    path: string,
    body: unknown,
    options: StreamChatOptions,
  ): Promise<void> {
    const response = await sendRequest(path, {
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

    function handleAbort(): void {
      void reader.cancel().catch((error: unknown) => {
        console.debug("Reader cancel after abort:", error)
      })
    }

    if (options.signal.aborted) {
      handleAbort()
    } else {
      options.signal.addEventListener("abort", handleAbort, { once: true })
    }

    try {
      while (!options.signal.aborted) {
        const { done, value } = await reader.read()
        if (done) {
          break
        }

        buffer += decoder.decode(value, { stream: true })

        let separatorMatch = /\r?\n\r?\n/.exec(buffer)
        while (separatorMatch !== null && separatorMatch.index !== undefined) {
          const rawBlock = buffer.slice(0, separatorMatch.index).trim()
          buffer = buffer.slice(separatorMatch.index + separatorMatch[0].length)

          if (rawBlock.length > 0) {
            const event = parseSseBlock(rawBlock)
            if (event !== null) {
              options.onEvent(event)
            }
          }

          separatorMatch = /\r?\n\r?\n/.exec(buffer)
        }
      }

      const trailing = `${buffer}${decoder.decode()}`.trim()
      if (trailing.length > 0 && !options.signal.aborted) {
        const event = parseSseBlock(trailing)
        if (event !== null) {
          options.onEvent(event)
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
      options.signal.removeEventListener("abort", handleAbort)
      try {
        await reader.cancel()
      } catch (error: unknown) {
        console.debug("Reader cleanup after stream close:", error)
      }
      reader.releaseLock()
    }
  }

  return {
    clearCachedConnection(): void {
      cachedConnection = null
    },

    async listProviders(): Promise<ReadonlyArray<ProviderSummary>> {
      const data = (await requestJson("/v1/providers", "GET")) as {
        readonly providers: ReadonlyArray<ProviderSummary>
      }
      return data.providers
    },

    async listProviderCatalog(): Promise<ProviderCatalogResponse> {
      const raw = await requestJson("/v1/providers/catalog", "GET")
      return parseProviderCatalog(raw)
    },

    async listConnections(): Promise<Array<ProviderConnection>> {
      const raw = await requestJson("/v1/provider-connections", "GET")
      return parseConnections(raw)
    },

    async connectProvider(input: ConnectionInput): Promise<void> {
      await requestJson("/v1/provider-connections", "POST", input)
    },

    async changeConnection(
      id: string,
      action: "rotate" | "recover" | "disconnect",
      apiKey?: string,
    ): Promise<void> {
      const basePath = `/v1/provider-connections/${encodeURIComponent(id)}`
      if (action === "disconnect") {
        await requestJson(basePath, "DELETE")
        return
      }
      const payload = action === "rotate" ? { apiKey } : undefined
      await requestJson(`${basePath}/${action}`, "POST", payload)
    },

    async listProviderModels(
      providerId: string,
      refresh = false,
    ): Promise<DiscoveredModelCatalog> {
      const basePath = `/v1/provider-connections/${encodeURIComponent(providerId)}/models`
      const raw = refresh
        ? await requestJson(`${basePath}/refresh`, "POST")
        : await requestJson(basePath, "GET")
      return parseModels(raw, providerId)
    },

    async streamChat(request: ChatStreamRequest, options: StreamChatOptions): Promise<void> {
      return consumeSseStream("/v1/chat/stream", request, options)
    },

    async runAgent(request: AgentRunRequest, options: StreamChatOptions): Promise<void> {
      return consumeSseStream("/v1/agent/run", request, options)
    },

    async cancelAgentRun(runId: string): Promise<AgentRunCancelResult> {
      return (await requestJson(
        `/v1/agent/runs/${encodeURIComponent(runId)}/cancel`,
        "POST",
      )) as AgentRunCancelResult
    },
  }
}
