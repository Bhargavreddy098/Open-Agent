import { Secret } from "@openagent/ai"

export const HOUND_MCP_CLIENT_NAME = "hound"
export const HOUND_MCP_ALLOWED_TOOLS = [
    "mcp_smart_search",
    "mcp_smart_fetch",
    "mcp_smart_crawl",
    "mcp_screenshot",
    "cache_clear",
] as const
export const HOUND_VIRTUAL_KEY_NAME = "openagent-web-tools"
// Long enough for a bounded crawl deadline plus MCP round-trip overhead.
export const HOUND_TOOL_EXECUTION_TIMEOUT_SECONDS = 70

export type BifrostMcpErrorCode =
    | "aborted"
    | "timeout"
    | "unavailable"
    | "oversized"
    | "malformed"
    | "http_error"

export class BifrostMcpError extends Error {
    readonly code: BifrostMcpErrorCode
    readonly httpStatus: number | undefined

    constructor(code: BifrostMcpErrorCode, message: string, httpStatus?: number) {
        super(message)
        this.name = "BifrostMcpError"
        this.code = code
        this.httpStatus = httpStatus
    }
}

export interface BifrostMcpClientSummary {
    readonly clientId: string
    readonly name: string
    readonly tools: ReadonlyArray<string>
    readonly toolsToExecute: ReadonlyArray<string>
}

export interface BifrostCreateMcpClientInput {
    readonly name: string
    readonly connectionString: string
    readonly toolsToExecute: ReadonlyArray<string>
    readonly toolExecutionTimeoutSeconds: number
}

export interface BifrostVirtualKeySummary {
    readonly id: string
    readonly name: string
}

export interface BifrostCreatedMcpVirtualKey {
    readonly id: string
    readonly name: string
    readonly secret: Secret
}

export interface BifrostMcpToolCall {
    readonly id: string
    readonly name: string
    readonly argumentsJson: string
}

export interface BifrostMcpToolResult {
    readonly toolCallId: string
    readonly content: unknown
}

export const bifrostMcpToolName = (clientName: string, remoteToolName: string): string =>
    `${clientName}-${remoteToolName}`

const isRecord = (value: unknown): value is Record<string, unknown> =>
    typeof value === "object" && value !== null && !Array.isArray(value)

const readStringArray = (value: unknown, field: string): ReadonlyArray<string> => {
    if (value === null || value === undefined) {
        return []
    }
    if (!Array.isArray(value)) {
        throw new Error(`Invalid Bifrost MCP ${field}`)
    }
    const result: string[] = []
    for (const entry of value) {
        if (typeof entry !== "string" || entry.trim().length === 0) {
            throw new Error(`Invalid Bifrost MCP ${field}`)
        }
        result.push(entry)
    }
    return result
}

export const parseMcpClientList = (
    payload: unknown,
): ReadonlyArray<BifrostMcpClientSummary> => {
    if (!isRecord(payload)) {
        throw new Error("Invalid Bifrost MCP client list response")
    }
    const rawClients = payload.clients === null ? [] : payload.clients
    if (!Array.isArray(rawClients)) {
        throw new Error("Invalid Bifrost MCP client list response")
    }

    const clients: BifrostMcpClientSummary[] = []
    for (const entry of rawClients) {
        if (!isRecord(entry) || !isRecord(entry.config)) {
            throw new Error("Invalid Bifrost MCP client record")
        }
        const config = entry.config
        if (
            typeof config.client_id !== "string" ||
            config.client_id.trim().length === 0 ||
            typeof config.name !== "string" ||
            config.name.trim().length === 0
        ) {
            throw new Error("Invalid Bifrost MCP client record")
        }
        const toolEntries = entry.tools === undefined || entry.tools === null ? [] : entry.tools
        if (!Array.isArray(toolEntries)) {
            throw new Error("Invalid Bifrost MCP client tools")
        }
        const tools: string[] = []
        for (const tool of toolEntries) {
            if (!isRecord(tool) || typeof tool.name !== "string" || tool.name.trim().length === 0) {
                throw new Error("Invalid Bifrost MCP client tools")
            }
            tools.push(tool.name)
        }
        clients.push({
            clientId: config.client_id,
            name: config.name,
            tools,
            toolsToExecute: readStringArray(config.tools_to_execute, "tools_to_execute"),
        })
    }

    return clients
}

export const buildCreateMcpClientPayload = (
    input: BifrostCreateMcpClientInput,
): Record<string, unknown> => {
    if (input.name.trim().length === 0) {
        throw new Error("MCP client name is required")
    }
    let connection: URL
    try {
        connection = new URL(input.connectionString)
    } catch {
        throw new Error("MCP client connection string must be a valid URL")
    }
    if (connection.protocol !== "http:" && connection.protocol !== "https:") {
        throw new Error("MCP client connection string must use http or https")
    }
    if (connection.username !== "" || connection.password !== "") {
        throw new Error("MCP client connection string must not contain credentials")
    }
    if (!Number.isSafeInteger(input.toolExecutionTimeoutSeconds) || input.toolExecutionTimeoutSeconds < 1) {
        throw new Error("MCP tool execution timeout must be a positive integer")
    }

    return {
        name: input.name,
        connection_type: "http",
        connection_string: input.connectionString,
        auth_type: "none",
        tools_to_execute: [...input.toolsToExecute],
        needs_session_stickiness: true,
        tool_execution_timeout: input.toolExecutionTimeoutSeconds,
    }
}

export const parseVirtualKeyList = (
    payload: unknown,
): ReadonlyArray<BifrostVirtualKeySummary> => {
    if (!isRecord(payload)) {
        throw new Error("Invalid Bifrost virtual key list response")
    }
    const rawKeys = payload.virtual_keys === null ? [] : payload.virtual_keys
    if (!Array.isArray(rawKeys)) {
        throw new Error("Invalid Bifrost virtual key list response")
    }
    const keys: BifrostVirtualKeySummary[] = []
    for (const entry of rawKeys) {
        if (
            !isRecord(entry) ||
            typeof entry.id !== "string" ||
            entry.id.trim().length === 0 ||
            typeof entry.name !== "string" ||
            entry.name.trim().length === 0
        ) {
            throw new Error("Invalid Bifrost virtual key record")
        }
        keys.push({ id: entry.id, name: entry.name })
    }
    return keys
}

export const buildMcpOnlyVirtualKeyPayload = (input: {
    readonly name: string
    readonly description: string
    readonly mcpClientName: string
    readonly toolsToExecute: ReadonlyArray<string>
}): Record<string, unknown> => {
    if (
        input.name.trim().length === 0 ||
        input.mcpClientName.trim().length === 0 ||
        input.toolsToExecute.length === 0
    ) {
        throw new Error("Invalid MCP virtual key configuration")
    }
    return {
        name: input.name,
        description: input.description,
        allow_all_providers: false,
        provider_configs: [],
        mcp_configs: [
            {
                mcp_client_name: input.mcpClientName,
                tools_to_execute: [...input.toolsToExecute],
            },
        ],
    }
}

const mcpConfigClientName = (config: Record<string, unknown>): string | null => {
    if (typeof config.mcp_client_name === "string") {
        return config.mcp_client_name
    }
    if (isRecord(config.mcp_client) && typeof config.mcp_client.name === "string") {
        return config.mcp_client.name
    }
    return null
}

export const parseCreatedMcpVirtualKey = (
    payload: unknown,
    expectedName: string,
    expectedMcpClientName: string,
    expectedToolsToExecute: ReadonlyArray<string>,
): BifrostCreatedMcpVirtualKey => {
    if (!isRecord(payload) || !isRecord(payload.virtual_key)) {
        throw new Error("Invalid Bifrost virtual key response")
    }
    const key = payload.virtual_key
    if (
        typeof key.id !== "string" ||
        key.id.trim().length === 0 ||
        key.name !== expectedName ||
        typeof key.value !== "string" ||
        !key.value.startsWith("sk-bf-") ||
        key.value.length <= "sk-bf-".length ||
        key.allow_all_providers !== false ||
        !Array.isArray(key.provider_configs) ||
        key.provider_configs.length !== 0 ||
        !Array.isArray(key.mcp_configs) ||
        key.mcp_configs.length !== 1
    ) {
        throw new Error("Unexpected virtual key scope")
    }
    const mcpConfig = key.mcp_configs[0]
    if (!isRecord(mcpConfig) || !Array.isArray(mcpConfig.tools_to_execute)) {
        throw new Error("Unexpected virtual key scope")
    }
    const clientName = mcpConfigClientName(mcpConfig)
    if (clientName !== expectedMcpClientName) {
        throw new Error("Unexpected virtual key scope")
    }
    const grantedTools = readStringArray(mcpConfig.tools_to_execute, "virtual key tools_to_execute")
    if (
        grantedTools.length !== expectedToolsToExecute.length ||
        expectedToolsToExecute.some((tool) => !grantedTools.includes(tool))
    ) {
        throw new Error("Unexpected virtual key scope")
    }

    return {
        id: key.id,
        name: key.name,
        secret: Secret.make(key.value),
    }
}

export const buildMcpToolExecutionPayload = (
    call: BifrostMcpToolCall,
): Record<string, unknown> => {
    if (call.id.trim().length === 0 || call.name.trim().length === 0) {
        throw new BifrostMcpError("malformed", "Invalid MCP tool call")
    }
    return {
        id: call.id,
        type: "function",
        function: {
            name: call.name,
            arguments: call.argumentsJson,
        },
    }
}

export const parseMcpToolExecutionResponse = (
    payload: unknown,
    expectedCallId: string,
): BifrostMcpToolResult => {
    if (!isRecord(payload)) {
        throw new BifrostMcpError("malformed", "Invalid Bifrost MCP tool execution response")
    }
    if (
        payload.role !== "tool" ||
        typeof payload.tool_call_id !== "string" ||
        payload.tool_call_id !== expectedCallId ||
        !("content" in payload)
    ) {
        throw new BifrostMcpError("malformed", "Unexpected Bifrost MCP tool execution response")
    }
    return {
        toolCallId: payload.tool_call_id,
        content: payload.content,
    }
}

export const readBoundedResponseText = async (
    response: Response,
    maxBytes: number,
): Promise<string> => {
    if (response.body === null) {
        return ""
    }
    const reader = response.body.getReader()
    const chunks: Uint8Array[] = []
    let total = 0
    try {
        while (true) {
            const { done, value } = await reader.read()
            if (done) {
                break
            }
            total += value.byteLength
            if (total > maxBytes) {
                await reader.cancel().catch(() => undefined)
                throw new BifrostMcpError("oversized", "Bifrost MCP tool response exceeded the size limit")
            }
            chunks.push(value)
        }
    } finally {
        reader.releaseLock()
    }
    const combined = new Uint8Array(total)
    let offset = 0
    for (const chunk of chunks) {
        combined.set(chunk, offset)
        offset += chunk.byteLength
    }
    return new TextDecoder().decode(combined)
}
