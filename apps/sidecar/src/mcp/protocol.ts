//! Minimal MCP JSON-RPC 2.0 client for stdio and streamable HTTP servers.
//!
//! Every response is bounded, every request has a deadline, stdio servers are
//! spawned without a shell and with a minimal environment, and HTTP redirects
//! are refused so credentials never leave the configured endpoint.

const MCP_PROTOCOL_VERSION = "2024-11-05"
const DEFAULT_TIMEOUT_MS = 10_000
const MAX_RESPONSE_BYTES = 1024 * 1024
const MAX_NOTIFICATIONS = 64

export type McpTransportErrorCode =
  | "MCP_TIMEOUT"
  | "MCP_TRANSPORT_ERROR"
  | "MCP_PROTOCOL_ERROR"
  | "MCP_TOOL_FAILED"
  | "MCP_RESPONSE_TOO_LARGE"

export class McpTransportError extends Error {
  readonly code: McpTransportErrorCode
  readonly status: number

  constructor(code: McpTransportErrorCode, message: string, status = 502) {
    super(message)
    this.name = "McpTransportError"
    this.code = code
    this.status = status
  }
}

export type McpTransportConfig =
  | { readonly kind: "stdio"; readonly command: string; readonly args: ReadonlyArray<string> }
  | { readonly kind: "http"; readonly url: string; readonly bearerToken?: string }

export interface McpRemoteTool {
  readonly name: string
  readonly description: string
  readonly inputSchema?: unknown
}

export interface McpCallOutcome {
  readonly content: unknown
  readonly isError: boolean
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value)

const rpcTimeout = (timeoutMs: number): AbortSignal => AbortSignal.timeout(timeoutMs)

const combineSignal = (signal: AbortSignal | undefined, timeoutMs: number): {
  readonly signal: AbortSignal
  readonly cleanup: () => void
} => {
  const timeout = rpcTimeout(timeoutMs)
  if (signal === undefined) return { signal: timeout, cleanup: () => undefined }
  const controller = new AbortController()
  const abort = (): void => controller.abort()
  signal.addEventListener("abort", abort, { once: true })
  timeout.addEventListener("abort", abort, { once: true })
  return {
    signal: controller.signal,
    cleanup: () => {
      signal.removeEventListener("abort", abort)
      timeout.removeEventListener("abort", abort)
    },
  }
}

const errorMessage = (error: unknown): string =>
  error instanceof Error ? error.message.slice(0, 240) : "MCP request failed"

const transportFailure = (error: unknown, signal: AbortSignal): McpTransportError => {
  if (error instanceof McpTransportError) return error
  if (signal.aborted) return new McpTransportError("MCP_TIMEOUT", "MCP request timed out", 504)
  return new McpTransportError("MCP_TRANSPORT_ERROR", errorMessage(error), 502)
}

const readBoundedBody = async (
  response: Response,
  maxBytes: number,
): Promise<string> => {
  const body = response.body
  if (body === null) return ""
  const reader = body.getReader()
  const decoder = new TextDecoder()
  let total = 0
  let text = ""
  try {
    while (true) {
      const chunk = await reader.read()
      if (chunk.done) break
      total += chunk.value.byteLength
      if (total > maxBytes) {
        await reader.cancel()
        throw new McpTransportError("MCP_RESPONSE_TOO_LARGE", "MCP response exceeded the size limit", 502)
      }
      text += decoder.decode(chunk.value, { stream: true })
    }
    text += decoder.decode()
    return text
  } finally {
    reader.releaseLock()
  }
}

const parseJsonRpcResponse = (
  payload: unknown,
  expectedId: number,
  method: string,
): unknown => {
  if (!isRecord(payload) || payload["jsonrpc"] !== "2.0" || payload["id"] !== expectedId) {
    throw new McpTransportError("MCP_PROTOCOL_ERROR", "MCP returned an invalid JSON-RPC response", 502)
  }
  const rpcError = payload["error"]
  if (rpcError !== undefined && rpcError !== null) {
    if (isRecord(rpcError) && typeof rpcError["message"] === "string") {
      const code = method === "tools/call" ? "MCP_TOOL_FAILED" : "MCP_PROTOCOL_ERROR"
      throw new McpTransportError(code, `MCP error: ${rpcError["message"].slice(0, 200)}`, 502)
    }
    throw new McpTransportError("MCP_PROTOCOL_ERROR", "MCP returned an invalid error object", 502)
  }
  return payload["result"]
}

const parseSseResponse = (text: string, expectedId: number, method: string): unknown => {
  let sawJson = false
  let parsed: unknown = undefined
  for (const block of text.split(/\r?\n\r?\n/)) {
    if (block.trim().length === 0) continue
    const dataLines: Array<string> = []
    for (const line of block.split(/\r?\n/)) {
      if (line.startsWith("data:")) {
        dataLines.push(line.slice("data:".length).trimStart())
      }
    }
    if (dataLines.length === 0) continue
    const candidate = dataLines.join("\n")
    if (candidate.trim().length === 0) continue
    try {
      const value: unknown = JSON.parse(candidate)
      sawJson = true
      if (isRecord(value) && value["id"] === expectedId) {
        parsed = value
        break
      }
    } catch (error) {
      throw new McpTransportError("MCP_PROTOCOL_ERROR", `MCP SSE frame was not JSON: ${errorMessage(error)}`, 502)
    }
  }
  if (!sawJson || parsed === undefined) {
    throw new McpTransportError("MCP_PROTOCOL_ERROR", "MCP SSE response did not contain the RPC result", 502)
  }
  return parseJsonRpcResponse(parsed, expectedId, method)
}

const parseHttpResponse = async (
  response: Response,
  expectedId: number,
  method: string,
): Promise<unknown> => {
  if (response.status < 200 || response.status >= 300) {
    throw new McpTransportError("MCP_TRANSPORT_ERROR", `MCP HTTP request failed with status ${response.status}`, 502)
  }
  const contentType = response.headers.get("content-type")?.toLowerCase() ?? ""
  const text = await readBoundedBody(response, MAX_RESPONSE_BYTES)
  if (contentType.includes("text/event-stream")) {
    return parseSseResponse(text, expectedId, method)
  }
  let payload: unknown
  try {
    payload = JSON.parse(text)
  } catch (error) {
    throw new McpTransportError("MCP_PROTOCOL_ERROR", `MCP response was not JSON: ${errorMessage(error)}`, 502)
  }
  return parseJsonRpcResponse(payload, expectedId, method)
}

const runHttpSession = async (
  config: Extract<McpTransportConfig, { readonly kind: "http" }>,
  method: string,
  params: Record<string, unknown>,
  signal: AbortSignal | undefined,
  timeoutMs: number,
): Promise<unknown> => {
  const combined = combineSignal(signal, timeoutMs)
  let sessionId: string | undefined
  try {
    const post = async (payload: Record<string, unknown>, id?: number): Promise<unknown> => {
      const headers: Record<string, string> = {
        "Content-Type": "application/json",
        Accept: "application/json, text/event-stream",
      }
      if (config.bearerToken !== undefined) headers["Authorization"] = `Bearer ${config.bearerToken}`
      if (sessionId !== undefined) headers["Mcp-Session-Id"] = sessionId
      const response = await fetch(config.url, {
        method: "POST",
        headers,
        body: JSON.stringify(payload),
        redirect: "error",
        signal: combined.signal,
      })
      const returnedSession = response.headers.get("mcp-session-id")
      if (returnedSession !== null && returnedSession.length > 0 && returnedSession.length <= 256) {
        sessionId = returnedSession
      }
      if (id === undefined) {
        if (response.status < 200 || response.status >= 300) {
          throw new McpTransportError("MCP_TRANSPORT_ERROR", `MCP notification failed with status ${response.status}`, 502)
        }
        if (response.body !== null) {
          const reader = response.body.getReader()
          try {
            while (true) {
              const chunk = await reader.read()
              if (chunk.done) break
            }
          } finally {
            reader.releaseLock()
          }
        }
        return undefined
      }
      return await parseHttpResponse(response, id, method)
    }

    await post({
      jsonrpc: "2.0",
      id: 1,
      method: "initialize",
      params: {
        protocolVersion: MCP_PROTOCOL_VERSION,
        capabilities: {},
        clientInfo: { name: "openagent", version: "1" },
      },
    }, 1)
    await post({ jsonrpc: "2.0", method: "notifications/initialized", params: {} })
    return await post({ jsonrpc: "2.0", id: 2, method, params }, 2)
  } catch (error) {
    throw transportFailure(error, combined.signal)
  } finally {
    combined.cleanup()
  }
}

const minimalEnv = (): Record<string, string> => {
  const env: Record<string, string> = {}
  for (const key of ["PATH", "Path", "PATHEXT", "SystemRoot", "SYSTEMROOT", "TEMP", "TMP"]) {
    const value = process.env[key]
    if (typeof value === "string" && value.length > 0) env[key] = value
  }
  return env
}

const runStdioSession = async (
  config: Extract<McpTransportConfig, { readonly kind: "stdio" }>,
  method: string,
  params: Record<string, unknown>,
  signal: AbortSignal | undefined,
  timeoutMs: number,
): Promise<unknown> => {
  const child = Bun.spawn([config.command, ...config.args], {
    stdin: "pipe",
    stdout: "pipe",
    stderr: "pipe",
    env: minimalEnv(),
  })
  const reader = child.stdout.getReader()
  const decoder = new TextDecoder()
  let buffer = ""
  const startedAt = Date.now()
  const remaining = (): number => Math.max(1, timeoutMs - (Date.now() - startedAt))

  const readWithLimit = async () => {
    if (signal?.aborted === true) {
      throw new McpTransportError("MCP_TIMEOUT", "MCP request timed out", 504)
    }
    let timer: ReturnType<typeof setTimeout> | undefined
    const timeout = new Promise<never>((_, reject) => {
      timer = setTimeout(() => {
        reject(new McpTransportError("MCP_TIMEOUT", "MCP request timed out", 504))
      }, remaining())
    })
    try {
      return await Promise.race([reader.read(), timeout])
    } finally {
      if (timer !== undefined) clearTimeout(timer)
    }
  }

  const readLine = async (): Promise<string> => {
    while (true) {
      const newline = buffer.indexOf("\n")
      if (newline >= 0) {
        const line = buffer.slice(0, newline)
        buffer = buffer.slice(newline + 1)
        return line
      }
      if (buffer.length > MAX_RESPONSE_BYTES) {
        throw new McpTransportError("MCP_RESPONSE_TOO_LARGE", "MCP stdio response exceeded the size limit", 502)
      }
      const chunk = await readWithLimit()
      if (chunk.done) {
        if (buffer.trim().length > 0) {
          const line = buffer
          buffer = ""
          return line
        }
        throw new McpTransportError("MCP_TRANSPORT_ERROR", "MCP stdio server closed the connection", 502)
      }
      buffer += decoder.decode(chunk.value, { stream: true })
    }
  }

  const send = async (payload: Record<string, unknown>): Promise<void> => {
    child.stdin.write(`${JSON.stringify(payload)}\n`)
    await child.stdin.flush()
  }

  const awaitResult = async (id: number): Promise<unknown> => {
    for (let count = 0; count < MAX_NOTIFICATIONS; count += 1) {
      const line = (await readLine()).trim()
      if (line.length === 0) continue
      let parsed: unknown
      try {
        parsed = JSON.parse(line)
      } catch (error) {
        throw new McpTransportError("MCP_PROTOCOL_ERROR", `MCP stdio line was not JSON: ${errorMessage(error)}`, 502)
      }
      if (!isRecord(parsed) || parsed["id"] !== id) continue
      return parseJsonRpcResponse(parsed, id, method)
    }
    throw new McpTransportError("MCP_PROTOCOL_ERROR", "MCP stdio server never produced the RPC result", 502)
  }

  try {
    await send({
      jsonrpc: "2.0",
      id: 1,
      method: "initialize",
      params: {
        protocolVersion: MCP_PROTOCOL_VERSION,
        capabilities: {},
        clientInfo: { name: "openagent", version: "1" },
      },
    })
    await awaitResult(1)
    await send({ jsonrpc: "2.0", method: "notifications/initialized", params: {} })
    await send({ jsonrpc: "2.0", id: 2, method, params })
    return await awaitResult(2)
  } catch (error) {
    if (signal?.aborted === true) {
      throw new McpTransportError("MCP_TIMEOUT", "MCP request timed out", 504)
    }
    throw transportFailure(error, signal ?? new AbortController().signal)
  } finally {
    try {
      reader.releaseLock()
    } catch (error) {
      console.debug("MCP reader cleanup failed:", errorMessage(error))
    }
    try {
      child.kill()
    } catch (error) {
      console.debug("MCP process cleanup failed:", errorMessage(error))
    }
  }
}

const runSession = async (
  config: McpTransportConfig,
  method: string,
  params: Record<string, unknown>,
  signal: AbortSignal | undefined,
  timeoutMs: number,
): Promise<unknown> => {
  if (config.kind === "http") {
    return await runHttpSession(config, method, params, signal, timeoutMs)
  }
  return await runStdioSession(config, method, params, signal, timeoutMs)
}

const parseRemoteTool = (value: unknown): McpRemoteTool | null => {
  if (!isRecord(value) || typeof value["name"] !== "string") return null
  const name = value["name"].trim()
  if (name.length === 0 || name.length > 128) return null
  const description = typeof value["description"] === "string"
    ? value["description"].replace(/\s+/g, " ").trim().slice(0, 500)
    : ""
  const inputSchema = value["inputSchema"]
  return {
    name,
    description,
    ...(inputSchema !== undefined && inputSchema !== null ? { inputSchema } : {}),
  }
}

export const listMcpTools = async (
  config: McpTransportConfig,
  signal?: AbortSignal,
  timeoutMs = DEFAULT_TIMEOUT_MS,
): Promise<ReadonlyArray<McpRemoteTool>> => {
  const result = await runSession(config, "tools/list", {}, signal, timeoutMs)
  if (!isRecord(result) || !Array.isArray(result["tools"])) {
    throw new McpTransportError("MCP_PROTOCOL_ERROR", "MCP tools/list returned an invalid result", 502)
  }
  const tools: Array<McpRemoteTool> = []
  const seen = new Set<string>()
  for (const entry of result["tools"].slice(0, 256)) {
    const tool = parseRemoteTool(entry)
    if (tool === null || seen.has(tool.name)) continue
    seen.add(tool.name)
    tools.push(tool)
  }
  return tools
}

export const callMcpTool = async (
  config: McpTransportConfig,
  toolName: string,
  args: Record<string, unknown>,
  signal?: AbortSignal,
  timeoutMs = DEFAULT_TIMEOUT_MS,
): Promise<McpCallOutcome> => {
  const result = await runSession(config, "tools/call", { name: toolName, arguments: args }, signal, timeoutMs)
  if (!isRecord(result)) {
    throw new McpTransportError("MCP_PROTOCOL_ERROR", "MCP tools/call returned an invalid result", 502)
  }
  return {
    content: result["content"] ?? null,
    isError: result["isError"] === true,
  }
}
