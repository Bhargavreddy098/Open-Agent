import type {
  AuthMode,
  DeviceFlowStartResult,
  DeviceFlowStatusResult,
  DiscoveredModelCatalog,
  OAuthCancelResult,
  OAuthFlowStartResult,
  OAuthFlowStatusResult,
  PluginSummary,
  ProviderSummary,
  SidecarConnection,
  SidecarErrorResponse,
  SidecarSseError,
  StreamEvent,
} from "../contracts/sidecar.ts"
import type { SidecarIpcBridge } from "./tauri-ipc.ts"

export type ChatStreamRequest = {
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

export interface ApiKeyConnectInput {
  readonly authMode: "apiKey"
  readonly apiKey: string
  readonly baseURL?: string
  readonly defaultModel?: string
  readonly skipValidation?: boolean
}

export interface OAuthStartInput {
  readonly clientId?: string
  readonly authorizeUrl?: string
  readonly tokenUrl?: string
  readonly scopes?: ReadonlyArray<string>
  readonly baseURL?: string
  readonly defaultModel?: string
}

export interface DeviceStartInput {
  readonly clientId?: string
  readonly deviceAuthorizationUrl?: string
  readonly tokenUrl?: string
  readonly scopes?: ReadonlyArray<string>
  readonly baseURL?: string
  readonly defaultModel?: string
}

export interface RegisterPluginInput {
  readonly id: string
  readonly name: string
  readonly kind: "openai-compatible" | "anthropic-compatible"
  readonly baseURL: string
  readonly supportedAuthModes?: ReadonlyArray<AuthMode>
  readonly supportsDiscovery?: boolean
}

export interface SidecarClient {
  streamChat(request: ChatStreamRequest, options: StreamChatOptions): Promise<void>
  runAgent(request: AgentRunRequest, options: StreamChatOptions): Promise<void>
  cancelAgentRun(runId: string): Promise<AgentRunCancelResult>
  listProviders(): Promise<ReadonlyArray<ProviderSummary>>
  connectApiKey(providerId: string, payload: ApiKeyConnectInput): Promise<ProviderSummary>
  disconnectProvider(providerId: string): Promise<ProviderSummary>
  startOAuthPkce(providerId: string, options?: OAuthStartInput): Promise<OAuthFlowStartResult>
  getOAuthStatus(providerId: string, flowId: string): Promise<OAuthFlowStatusResult>
  cancelOAuth(providerId: string, flowId?: string): Promise<OAuthCancelResult>
  startDeviceAuth(providerId: string, options?: DeviceStartInput): Promise<DeviceFlowStartResult>
  getDeviceStatus(providerId: string, flowId: string): Promise<DeviceFlowStatusResult>
  cancelDeviceAuth(providerId: string, flowId?: string): Promise<void>
  listPlugins(): Promise<ReadonlyArray<PluginSummary>>
  registerPlugin(input: RegisterPluginInput): Promise<PluginSummary>
  unloadPlugin(pluginId: string): Promise<void>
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
        headers,
        ...(init.body !== undefined ? { body: init.body } : {}),
        ...(init.signal !== undefined ? { signal: init.signal } : {}),
      })
    }

    let response: Response
    let conn = await getConnection(false)

    try {
      response = await sendOnce(conn)
      if (response.status === 401 && !init.signal?.aborted) {
        cachedConnection = null
        conn = await getConnection(true)
        response = await sendOnce(conn)
      }
    } catch (error: unknown) {
      if (isAbortError(error, init.signal)) {
        return null
      }
      cachedConnection = null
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

    async connectApiKey(providerId: string, payload: ApiKeyConnectInput): Promise<ProviderSummary> {
      const data = await requestJson<{ readonly provider: ProviderSummary }>(
        `/v1/providers/${encodeURIComponent(providerId)}/connect`,
        "POST",
        payload,
      )
      return data.provider
    },

    async disconnectProvider(providerId: string): Promise<ProviderSummary> {
      const data = await requestJson<{ readonly provider: ProviderSummary }>(
        `/v1/providers/${encodeURIComponent(providerId)}/disconnect`,
        "POST",
      )
      return data.provider
    },

    async startOAuthPkce(
      providerId: string,
      options?: OAuthStartInput,
    ): Promise<OAuthFlowStartResult> {
      return requestJson<OAuthFlowStartResult>(
        `/v1/providers/${encodeURIComponent(providerId)}/oauth/start`,
        "POST",
        options ?? {},
      )
    },

    async getOAuthStatus(providerId: string, flowId: string): Promise<OAuthFlowStatusResult> {
      return requestJson<OAuthFlowStatusResult>(
        `/v1/providers/${encodeURIComponent(providerId)}/oauth/status?flowId=${encodeURIComponent(flowId)}`,
        "GET",
      )
    },

    async cancelOAuth(providerId: string, flowId?: string): Promise<OAuthCancelResult> {
      return requestJson<OAuthCancelResult>(
        `/v1/providers/${encodeURIComponent(providerId)}/oauth/cancel`,
        "POST",
        flowId !== undefined ? { flowId } : {},
      )
    },

    async startDeviceAuth(
      providerId: string,
      options?: DeviceStartInput,
    ): Promise<DeviceFlowStartResult> {
      return requestJson<DeviceFlowStartResult>(
        `/v1/providers/${encodeURIComponent(providerId)}/device/start`,
        "POST",
        options ?? {},
      )
    },

    async getDeviceStatus(providerId: string, flowId: string): Promise<DeviceFlowStatusResult> {
      return requestJson<DeviceFlowStatusResult>(
        `/v1/providers/${encodeURIComponent(providerId)}/device/status?flowId=${encodeURIComponent(flowId)}`,
        "GET",
      )
    },

    async cancelDeviceAuth(providerId: string, flowId?: string): Promise<void> {
      await requestJson<{ readonly cancelled: boolean }>(
        `/v1/providers/${encodeURIComponent(providerId)}/device/cancel`,
        "POST",
        flowId !== undefined ? { flowId } : {},
      )
    },

    async listPlugins(): Promise<ReadonlyArray<PluginSummary>> {
      const data = await requestJson<{ readonly plugins: ReadonlyArray<PluginSummary> }>(
        "/v1/plugins",
        "GET",
      )
      return data.plugins
    },

    async registerPlugin(input: RegisterPluginInput): Promise<PluginSummary> {
      const data = await requestJson<{ readonly plugin: PluginSummary }>(
        "/v1/plugins",
        "POST",
        input,
      )
      return data.plugin
    },

    async unloadPlugin(pluginId: string): Promise<void> {
      await requestJson<{ readonly unloaded: boolean }>(
        `/v1/plugins/${encodeURIComponent(pluginId)}`,
        "DELETE",
      )
    },

    async listProviderModels(
      providerId: string,
      refresh = false,
    ): Promise<DiscoveredModelCatalog> {
      if (refresh) {
        return requestJson<DiscoveredModelCatalog>(
          `/v1/providers/${encodeURIComponent(providerId)}/models/refresh`,
          "POST",
        )
      }
      return requestJson<DiscoveredModelCatalog>(
        `/v1/providers/${encodeURIComponent(providerId)}/models`,
        "GET",
      )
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
