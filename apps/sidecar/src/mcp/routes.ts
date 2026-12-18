import { readJsonObject, sendError, sendJson } from "../http/respond.ts"
import { McpError, type McpRegistry } from "./index.ts"

export interface McpRouteDependencies {
  readonly registry: McpRegistry
}

const ID_PATTERN = /^[A-Za-z0-9_-]{1,128}$/
const SERVER_PREFIX = "/v1/mcp/servers"
const CALL_FIELDS = new Set(["tool", "arguments"])
const ENABLE_FIELDS = new Set(["enabled"])

export const handleMcpRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  deps: McpRouteDependencies,
): Promise<Response | null> => {
  if (url.pathname !== SERVER_PREFIX && !url.pathname.startsWith(`${SERVER_PREFIX}/`)) {
    return null
  }
  const { registry } = deps
  try {
    if (url.pathname === SERVER_PREFIX) {
      if (request.method === "GET") {
        return sendJson(200, { servers: registry.listServers() }, corsHeaders)
      }
      if (request.method === "POST") {
        const body = await readJsonObject(request)
        if (body === null) {
          return sendError(400, "INVALID_REQUEST", "Request body must be a JSON object", corsHeaders)
        }
        return sendJson(201, registry.createServer(body), corsHeaders)
      }
      return sendError(405, "METHOD_NOT_ALLOWED", "Use GET or POST for MCP servers", corsHeaders)
    }

    const rest = url.pathname.slice(`${SERVER_PREFIX}/`.length)
    const segments = rest.split("/")
    const id = segments[0] ?? ""
    if (!ID_PATTERN.test(id)) {
      return sendError(404, "NOT_FOUND", "MCP route not found", corsHeaders)
    }

    if (segments.length === 1) {
      if (request.method === "PATCH") {
        const body = await readJsonObject(request)
        if (body === null) {
          return sendError(400, "INVALID_REQUEST", "Request body must be a JSON object", corsHeaders)
        }
        const unknown = Object.keys(body).find((key) => !ENABLE_FIELDS.has(key))
        if (unknown !== undefined) {
          return sendError(400, "INVALID_REQUEST", `Unknown field: ${unknown}`, corsHeaders)
        }
        return sendJson(200, registry.setServerEnabled(id, body["enabled"]), corsHeaders)
      }
      if (request.method === "DELETE") {
        const deleted = registry.deleteServer(id)
        return sendJson(200, { deleted }, corsHeaders)
      }
      return sendError(405, "METHOD_NOT_ALLOWED", "Use PATCH or DELETE for an MCP server", corsHeaders)
    }

    if (segments.length === 2 && segments[1] === "tools") {
      if (request.method !== "GET") {
        return sendError(405, "METHOD_NOT_ALLOWED", "Use GET to discover MCP tools", corsHeaders)
      }
      return sendJson(200, await registry.listTools(id, request.signal), corsHeaders)
    }

    if (segments.length === 3 && segments[1] === "tools" && segments[2] === "call") {
      if (request.method !== "POST") {
        return sendError(405, "METHOD_NOT_ALLOWED", "Use POST to call an MCP tool", corsHeaders)
      }
      const body = await readJsonObject(request)
      if (body === null) {
        return sendError(400, "INVALID_REQUEST", "Request body must be a JSON object", corsHeaders)
      }
      const unknown = Object.keys(body).find((key) => !CALL_FIELDS.has(key))
      if (unknown !== undefined) {
        return sendError(400, "INVALID_REQUEST", `Unknown field: ${unknown}`, corsHeaders)
      }
      return sendJson(200, await registry.callTool(id, body["tool"], body["arguments"], request.signal), corsHeaders)
    }

    return sendError(404, "NOT_FOUND", "MCP route not found", corsHeaders)
  } catch (error) {
    if (error instanceof McpError) {
      return sendError(error.status, error.code, error.message, corsHeaders)
    }
    return sendError(500, "MCP_ERROR", "MCP operation failed", corsHeaders)
  }
}
