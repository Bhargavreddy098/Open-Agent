//! Host-owned, session-scoped MCP server registry.
//!
//! Server definitions live only in the host SQLite registry (never the
//! repository), credentials are referenced in the OS vault and never returned,
//! tools require an explicit allowlist entry, and every invocation passes a
//! fail-closed host authorization seam before any transport is opened.

import { randomUUID } from "node:crypto"
import type { LifecycleStore, McpServerRow } from "../sessions/store.ts"
import type { VaultSecretPayload } from "../storage/vault.ts"
import {
  callMcpTool,
  listMcpTools,
  McpTransportError,
  type McpRemoteTool,
  type McpTransportConfig,
} from "./protocol.ts"

const MCP_NAME_PATTERN = /^[a-z0-9][a-z0-9_-]{0,63}$/
const MCP_TOOL_PATTERN = /^[A-Za-z0-9_.:-]{1,128}$/
const MCP_SECRET_REF_PATTERN = /^[A-Za-z0-9._:/-]{1,128}$/
const MAX_COMMAND_CHARS = 1000
const MAX_ARGS = 32
const MAX_ARG_CHARS = 1000
const MAX_URL_CHARS = 2000
const MAX_ALLOWED_TOOLS = 64
const MAX_ARGUMENTS_BYTES = 64_000
const MAX_RESULT_CHARS = 64_000
const CREATE_FIELDS = new Set([
  "name", "transport", "command", "args", "url", "secretRef", "allowedTools",
])

export class McpError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string) {
    super(message)
    this.name = "McpError"
    this.status = status
    this.code = code
  }
}

export interface McpServerPublic {
  readonly id: string
  readonly name: string
  readonly transport: "stdio" | "http"
  readonly command?: string
  readonly args?: ReadonlyArray<string>
  readonly url?: string
  readonly hasCredential: boolean
  readonly allowedTools: ReadonlyArray<string>
  readonly enabled: boolean
  readonly createdAt: number
  readonly updatedAt: number
}

export interface McpToolDiscovery {
  readonly serverId: string
  readonly tools: ReadonlyArray<McpRemoteTool>
}

export interface McpToolCallResult {
  readonly serverId: string
  readonly tool: string
  readonly isError: boolean
  readonly content: string
  readonly truncated: boolean
}

export interface McpAuthorizationRequest {
  readonly serverId: string
  readonly serverName: string
  readonly toolName: string
  readonly arguments: Record<string, unknown>
}

export interface McpRegistryOptions {
  readonly store: LifecycleStore
  readonly vault?: {
    getSecret(providerId: string): Promise<VaultSecretPayload | null>
  }
  readonly authorizeToolCall?: (request: McpAuthorizationRequest) => Promise<void> | void
}

export interface McpRegistry {
  listServers(): ReadonlyArray<McpServerPublic>
  createServer(input: unknown): McpServerPublic
  setServerEnabled(id: string, enabled: unknown): McpServerPublic
  deleteServer(id: string): boolean
  listTools(id: string, signal?: AbortSignal): Promise<McpToolDiscovery>
  callTool(id: string, toolName: unknown, args: unknown, signal?: AbortSignal): Promise<McpToolCallResult>
  executeTool(id: string, toolName: unknown, args: unknown, signal?: AbortSignal): Promise<McpToolCallResult>
}

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value)

const invalid = (message: string): never => {
  throw new McpError(400, "MCP_INVALID_SERVER", message)
}

const validateName = (value: unknown): string => {
  if (typeof value !== "string" || !MCP_NAME_PATTERN.test(value)) {
    return invalid("MCP server name must be lowercase letters, digits, hyphens or underscores")
  }
  return value
}

const validateCommand = (value: unknown): string => {
  if (typeof value !== "string") return invalid("MCP stdio server requires a command")
  if (value.length === 0 || value.length > MAX_COMMAND_CHARS || /[\u0000-\u001f\u007f]/.test(value)) {
    return invalid("MCP command must be a single bounded printable line")
  }
  return value
}

const validateArgs = (value: unknown): ReadonlyArray<string> => {
  if (value === undefined) return []
  if (!Array.isArray(value) || value.length > MAX_ARGS) {
    return invalid("MCP args must be an array of at most 32 strings")
  }
  return value.map((entry) => {
    if (typeof entry !== "string" || entry.length > MAX_ARG_CHARS || entry.includes("\u0000")) {
      return invalid("MCP args must be bounded strings")
    }
    return entry
  })
}

const validateUrl = (value: unknown): string => {
  if (typeof value !== "string" || value.length === 0 || value.length > MAX_URL_CHARS) {
    return invalid("MCP HTTP server requires a bounded URL")
  }
  let parsed: URL
  try {
    parsed = new URL(value)
  } catch {
    return invalid("MCP HTTP server URL is invalid")
  }
  if (parsed.protocol !== "http:" && parsed.protocol !== "https:") {
    return invalid("MCP HTTP server URL must use http or https")
  }
  if (parsed.username.length > 0 || parsed.password.length > 0) {
    return invalid("MCP HTTP server URL must not embed credentials")
  }
  return parsed.toString()
}

const validateSecretRef = (value: unknown): string | null => {
  if (value === undefined || value === null) return null
  if (typeof value !== "string" || !MCP_SECRET_REF_PATTERN.test(value)) {
    return invalid("MCP secretRef is invalid")
  }
  return value
}

const validateAllowedTools = (value: unknown): ReadonlyArray<string> => {
  if (value === undefined) return []
  if (!Array.isArray(value) || value.length > MAX_ALLOWED_TOOLS) {
    return invalid("MCP allowedTools must be an array of at most 64 tool names")
  }
  const unique: Array<string> = []
  const seen = new Set<string>()
  for (const entry of value) {
    if (typeof entry !== "string" || !MCP_TOOL_PATTERN.test(entry)) {
      return invalid("MCP allowedTools contains an invalid tool name")
    }
    if (seen.has(entry)) continue
    seen.add(entry)
    unique.push(entry)
  }
  return unique
}

const validateToolName = (value: unknown): string => {
  if (typeof value !== "string" || !MCP_TOOL_PATTERN.test(value)) {
    throw new McpError(400, "INVALID_REQUEST", "MCP tool name is invalid")
  }
  return value
}

const containsForbiddenKeys = (value: unknown, depth: number): boolean => {
  if (depth > 8) return true
  if (Array.isArray(value)) return value.some((entry) => containsForbiddenKeys(entry, depth + 1))
  if (!isRecord(value)) return false
  for (const [key, entry] of Object.entries(value)) {
    if (key === "__proto__" || key === "constructor" || key === "prototype") return true
    if (containsForbiddenKeys(entry, depth + 1)) return true
  }
  return false
}

const validateArguments = (value: unknown): Record<string, unknown> => {
  if (value === undefined) return {}
  if (!isRecord(value)) {
    throw new McpError(400, "INVALID_REQUEST", "MCP tool arguments must be a JSON object")
  }
  if (containsForbiddenKeys(value, 0)) {
    throw new McpError(400, "INVALID_REQUEST", "MCP tool arguments contain a forbidden key")
  }
  const serialized = JSON.stringify(value)
  if (serialized === undefined || serialized.length > MAX_ARGUMENTS_BYTES) {
    throw new McpError(400, "INVALID_REQUEST", "MCP tool arguments exceed the size limit")
  }
  return value
}

const toPublic = (row: McpServerRow): McpServerPublic => ({
  id: row.id,
  name: row.name,
  transport: row.transport,
  ...(row.transport === "stdio"
    ? { command: row.command ?? "", args: row.args }
    : { url: row.url ?? "" }),
  hasCredential: row.secretRef !== null,
  allowedTools: row.allowedTools,
  enabled: row.enabled,
  createdAt: row.createdAt,
  updatedAt: row.updatedAt,
})

const contentToText = (content: unknown): string => {
  if (typeof content === "string") return content
  if (Array.isArray(content)) {
    return content.map((entry) => {
      if (isRecord(entry) && entry["type"] === "text" && typeof entry["text"] === "string") {
        return entry["text"]
      }
      try {
        return JSON.stringify(entry)
      } catch {
        return "[unserializable MCP content]"
      }
    }).join("\n")
  }
  try {
    return JSON.stringify(content) ?? ""
  } catch {
    return ""
  }
}

const transportError = (error: unknown): McpError => {
  if (error instanceof McpError) return error
  if (error instanceof McpTransportError) {
    return new McpError(error.status, error.code, error.message)
  }
  return new McpError(502, "MCP_TRANSPORT_ERROR", "MCP transport failed")
}

export const createMcpRegistry = (options: McpRegistryOptions): McpRegistry => {
  const { store, vault, authorizeToolCall } = options

  const buildConfig = async (row: McpServerRow): Promise<McpTransportConfig> => {
    if (row.transport === "stdio") {
      return { kind: "stdio", command: row.command ?? "", args: row.args }
    }
    let bearerToken: string | undefined
    if (row.secretRef !== null) {
      if (vault === undefined) {
        throw new McpError(503, "MCP_CREDENTIAL_UNAVAILABLE", "MCP credential vault is unavailable")
      }
      let secret: VaultSecretPayload | null
      try {
        secret = await vault.getSecret(row.secretRef)
      } catch {
        throw new McpError(503, "MCP_CREDENTIAL_UNAVAILABLE", "MCP credential could not be resolved")
      }
      const token = secret?.apiKey ?? secret?.accessToken
      if (secret === null || token === undefined || token.length === 0) {
        throw new McpError(503, "MCP_CREDENTIAL_UNAVAILABLE", "MCP credential is missing")
      }
      bearerToken = token
    }
    return {
      kind: "http",
      url: row.url ?? "",
      ...(bearerToken !== undefined ? { bearerToken } : {}),
    }
  }

  const requireServer = (id: string): McpServerRow => {
    const row = typeof id === "string" && /^[A-Za-z0-9_-]{1,128}$/.test(id) ? store.mcpServer(id) : null
    if (row === null) throw new McpError(404, "MCP_SERVER_NOT_FOUND", "MCP server not found")
    return row
  }

  const requireEnabled = (row: McpServerRow): McpServerRow => {
    if (!row.enabled) throw new McpError(409, "MCP_SERVER_DISABLED", "MCP server is disabled")
    return row
  }

  const runTool = async (
    row: McpServerRow,
    toolName: string,
    args: Record<string, unknown>,
    signal: AbortSignal | undefined,
  ): Promise<McpToolCallResult> => {
    try {
      const config = await buildConfig(row)
      const outcome = await callMcpTool(config, toolName, args, signal)
      const text = contentToText(outcome.content)
      const truncated = text.length > MAX_RESULT_CHARS
      return {
        serverId: row.id,
        tool: toolName,
        isError: outcome.isError,
        content: truncated ? text.slice(0, MAX_RESULT_CHARS) : text,
        truncated,
      }
    } catch (error) {
      throw transportError(error)
    }
  }

  const selectTool = (row: McpServerRow, rawToolName: unknown, rawArgs: unknown): {
    readonly toolName: string
    readonly args: Record<string, unknown>
  } => {
    const toolName = validateToolName(rawToolName)
    const args = validateArguments(rawArgs)
    if (!row.allowedTools.includes(toolName)) {
      throw new McpError(403, "MCP_TOOL_NOT_ALLOWED", "MCP tool is not in this server's allowlist")
    }
    return { toolName, args }
  }

  return {
    listServers: () => store.mcpServers().map(toPublic),

    createServer: (input) => {
      if (!isRecord(input)) {
        return invalid("MCP server configuration must be a JSON object")
      }
      const unknown = Object.keys(input).find((key) => !CREATE_FIELDS.has(key))
      if (unknown !== undefined) return invalid(`Unknown field: ${unknown}`)
      const name = validateName(input["name"])
      const transport = input["transport"]
      if (transport !== "stdio" && transport !== "http") {
        return invalid("MCP transport must be stdio or http")
      }
      const secretRef = validateSecretRef(input["secretRef"])
      const allowedTools = validateAllowedTools(input["allowedTools"])
      if (transport === "stdio") {
        if (input["url"] !== undefined) return invalid("Stdio MCP server cannot set url")
        if (secretRef !== null) return invalid("Stdio MCP server cannot reference vault credentials")
        const command = validateCommand(input["command"])
        const args = validateArgs(input["args"])
        const created = store.createMcpServer({
          id: randomUUID(), name, transport, command, args, url: null, secretRef: null,
          allowedTools, enabled: true,
        })
        if (created === null) throw new McpError(409, "MCP_SERVER_EXISTS", "MCP server name already exists")
        return toPublic(created)
      }
      if (input["command"] !== undefined || input["args"] !== undefined) {
        return invalid("HTTP MCP server cannot set command or args")
      }
      const url = validateUrl(input["url"])
      const created = store.createMcpServer({
        id: randomUUID(), name, transport, command: null, args: [], url, secretRef,
        allowedTools, enabled: true,
      })
      if (created === null) throw new McpError(409, "MCP_SERVER_EXISTS", "MCP server name already exists")
      return toPublic(created)
    },

    setServerEnabled: (id, enabled) => {
      if (typeof enabled !== "boolean") {
        throw new McpError(400, "INVALID_REQUEST", "enabled must be a boolean")
      }
      requireServer(id)
      const updated = store.setMcpServerEnabled(id, enabled)
      if (updated === null) throw new McpError(404, "MCP_SERVER_NOT_FOUND", "MCP server not found")
      return toPublic(updated)
    },

    deleteServer: (id) => {
      requireServer(id)
      return store.deleteMcpServer(id)
    },

    listTools: async (id, signal) => {
      const row = requireEnabled(requireServer(id))
      try {
        const config = await buildConfig(row)
        const remote = await listMcpTools(config, signal)
        const allowed = new Set(row.allowedTools)
        return {
          serverId: row.id,
          tools: remote.filter((tool) => allowed.has(tool.name)).map((tool) => ({
            name: tool.name,
            description: tool.description,
            ...(tool.inputSchema !== undefined ? { inputSchema: tool.inputSchema } : {}),
          })),
        }
      } catch (error) {
        throw transportError(error)
      }
    },

    callTool: async (id, rawToolName, rawArgs, signal) => {
      const row = requireEnabled(requireServer(id))
      const { toolName, args } = selectTool(row, rawToolName, rawArgs)
      if (authorizeToolCall === undefined) {
        throw new McpError(403, "MCP_APPROVAL_REQUIRED", "MCP tool invocation requires host approval")
      }
      try {
        await authorizeToolCall({
          serverId: row.id,
          serverName: row.name,
          toolName,
          arguments: args,
        })
      } catch {
        throw new McpError(403, "MCP_APPROVAL_REQUIRED", "MCP tool invocation was denied")
      }
      return await runTool(row, toolName, args, signal)
    },

    executeTool: async (id, rawToolName, rawArgs, signal) => {
      const row = requireEnabled(requireServer(id))
      const { toolName, args } = selectTool(row, rawToolName, rawArgs)
      return await runTool(row, toolName, args, signal)
    },
  }
}
