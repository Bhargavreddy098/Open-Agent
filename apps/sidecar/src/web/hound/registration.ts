import type { Secret } from "@openagent/ai"
import {
  HOUND_MCP_ALLOWED_TOOLS,
  HOUND_MCP_CLIENT_NAME,
  HOUND_TOOL_EXECUTION_TIMEOUT_SECONDS,
  HOUND_VIRTUAL_KEY_NAME,
  bifrostMcpToolName,
  type BifrostManagementClient,
} from "../../gateway/bifrost/index.ts"
import { parseHoundGatewayUrl } from "./config.ts"

export interface RegisterHoundMcpInput {
  readonly management: BifrostManagementClient
  readonly gatewayUrl: string
  readonly toolExecutionTimeoutSeconds?: number
}

export interface RegisteredHoundMcp {
  readonly clientName: string
  readonly searchToolName: string
  readonly fetchToolName: string
  readonly crawlToolName: string
  readonly screenshotToolName: string
  readonly cacheClearToolName: string
  readonly virtualKey: Secret
  readonly gatewayUrl: string
}

const searchToolName = bifrostMcpToolName(HOUND_MCP_CLIENT_NAME, "mcp_smart_search")
const fetchToolName = bifrostMcpToolName(HOUND_MCP_CLIENT_NAME, "mcp_smart_fetch")
const crawlToolName = bifrostMcpToolName(HOUND_MCP_CLIENT_NAME, "mcp_smart_crawl")
const screenshotToolName = bifrostMcpToolName(HOUND_MCP_CLIENT_NAME, "mcp_screenshot")
const cacheClearToolName = bifrostMcpToolName(HOUND_MCP_CLIENT_NAME, "cache_clear")

export const registerHoundMcp = async (
  input: RegisterHoundMcpInput,
): Promise<RegisteredHoundMcp> => {
  const gatewayUrl = parseHoundGatewayUrl(input.gatewayUrl)
  const management = input.management

  const existingKeys = await management.listVirtualKeys(HOUND_VIRTUAL_KEY_NAME)
  for (const key of existingKeys) {
    if (key.name === HOUND_VIRTUAL_KEY_NAME) {
      await management.deleteVirtualKey(key.id)
    }
  }

  const existingClients = await management.listMcpClients(HOUND_MCP_CLIENT_NAME)
  for (const client of existingClients) {
    if (client.name === HOUND_MCP_CLIENT_NAME) {
      await management.deleteMcpClient(client.clientId)
    }
  }

  await management.createMcpClient({
    name: HOUND_MCP_CLIENT_NAME,
    connectionString: gatewayUrl,
    toolsToExecute: HOUND_MCP_ALLOWED_TOOLS,
    toolExecutionTimeoutSeconds:
      input.toolExecutionTimeoutSeconds ?? HOUND_TOOL_EXECUTION_TIMEOUT_SECONDS,
  })

  const clients = await management.listMcpClients(HOUND_MCP_CLIENT_NAME)
  const created = clients.find((client) => client.name === HOUND_MCP_CLIENT_NAME)
  if (created === undefined) {
    throw new Error("Bifrost did not register the Hound MCP client")
  }

  const expected: ReadonlyArray<string> = [...HOUND_MCP_ALLOWED_TOOLS]
  const missing = expected.filter((tool) => !created.tools.includes(tool))
  const unexpected = created.toolsToExecute.filter((tool) => !expected.includes(tool))
  if (missing.length > 0 || unexpected.length > 0 || created.toolsToExecute.length !== expected.length) {
    await management.deleteMcpClient(created.clientId)
    throw new Error("Bifrost did not expose the required Hound web tools")
  }

  try {
    const virtualKey = await management.createMcpVirtualKey({
      name: HOUND_VIRTUAL_KEY_NAME,
      description: "OpenAgent web tools via Hound MCP: smart_search, smart_fetch, smart_crawl, screenshot, cache_clear only",
      mcpClientName: HOUND_MCP_CLIENT_NAME,
      toolsToExecute: HOUND_MCP_ALLOWED_TOOLS,
    })

    return {
      clientName: HOUND_MCP_CLIENT_NAME,
      searchToolName,
      fetchToolName,
      crawlToolName,
      screenshotToolName,
      cacheClearToolName,
      virtualKey: virtualKey.secret,
      gatewayUrl,
    }
  } catch (error) {
    await management.deleteMcpClient(created.clientId).catch(() => undefined)
    throw error
  }
}
