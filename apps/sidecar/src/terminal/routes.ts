import { sendError, sendJson } from "../http/respond.ts"
import { TerminalError, type TerminalManager } from "./index.ts"

export interface TerminalRouteDependencies {
  readonly terminals: TerminalManager
}

const parseBody = async (request: Request): Promise<Record<string, unknown> | null> => {
  const value = await request.json().catch(() => null)
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null
}

export const handleTerminalRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  deps: TerminalRouteDependencies,
): Promise<Response | null> => {
  if (url.pathname !== "/v1/terminals" && !url.pathname.startsWith("/v1/terminals/")) {
    return null
  }
  try {
    const { terminals } = deps
    if (url.pathname === "/v1/terminals") {
      if (request.method === "GET") {
        return sendJson(200, { terminals: terminals.list() }, corsHeaders)
      }
      if (request.method === "POST") {
        const body = await parseBody(request)
        if (body === null) {
          return sendError(400, "INVALID_REQUEST", "Request body must be a JSON object", corsHeaders)
        }
        const created = terminals.create({
          ...(body.cwd !== undefined ? { cwd: body.cwd as string } : {}),
          ...(body.shell !== undefined ? { shell: body.shell as string } : {}),
          ...(body.cols !== undefined ? { cols: body.cols as number } : {}),
          ...(body.rows !== undefined ? { rows: body.rows as number } : {}),
          ...(body.title !== undefined ? { title: body.title as string } : {}),
        })
        return sendJson(201, created, corsHeaders)
      }
      return sendError(405, "METHOD_NOT_ALLOWED", "Use GET or POST for terminals", corsHeaders)
    }

    const parts = url.pathname.slice("/v1/terminals/".length).split("/")
    const id = parts[0] ?? ""
    const action = parts[1]
    if (id.length === 0 || parts.length > 2) {
      return sendError(404, "TERMINAL_NOT_FOUND", "Terminal not found", corsHeaders)
    }

    if (action === undefined) {
      if (request.method === "GET") {
        const terminal = terminals.get(id)
        return terminal === null
          ? sendError(404, "TERMINAL_NOT_FOUND", "Terminal not found", corsHeaders)
          : sendJson(200, terminal, corsHeaders)
      }
      if (request.method === "DELETE") {
        await terminals.remove(id)
        return new Response(null, { status: 204, headers: corsHeaders })
      }
      return sendError(405, "METHOD_NOT_ALLOWED", "Use GET or DELETE for a terminal", corsHeaders)
    }

    if (action === "output" && request.method === "GET") {
      const output = terminals.output(id)
      return output === null
        ? sendError(404, "TERMINAL_NOT_FOUND", "Terminal not found", corsHeaders)
        : sendJson(200, output, corsHeaders)
    }

    if (action === "input" && request.method === "POST") {
      const body = await parseBody(request)
      if (body === null || typeof body.data !== "string" ||
        Object.keys(body).some((key) => key !== "data" && key !== "paste") ||
        (body.paste !== undefined && typeof body.paste !== "boolean")) {
        return sendError(400, "INVALID_REQUEST", "data and optional paste are required", corsHeaders)
      }
      if (body.paste === true) terminals.paste(id, body.data)
      else terminals.write(id, body.data)
      return sendJson(200, { accepted: true }, corsHeaders)
    }

    if (action === "resize" && request.method === "POST") {
      const body = await parseBody(request)
      if (body === null || typeof body.cols !== "number" || typeof body.rows !== "number" ||
        Object.keys(body).some((key) => key !== "cols" && key !== "rows")) {
        return sendError(400, "INVALID_REQUEST", "cols and rows are required", corsHeaders)
      }
      return sendJson(200, terminals.resize(id, body.cols, body.rows), corsHeaders)
    }

    if (action === "interrupt" && request.method === "POST") {
      terminals.interrupt(id)
      return sendJson(200, { interrupted: true }, corsHeaders)
    }

    if (action === "restart" && request.method === "POST") {
      return sendJson(200, terminals.restart(id), corsHeaders)
    }

    if (action === "share" && request.method === "POST") {
      const body = await parseBody(request)
      if (body === null || typeof body.enabled !== "boolean" ||
        Object.keys(body).some((key) => key !== "enabled")) {
        return sendError(400, "INVALID_REQUEST", "enabled boolean is required", corsHeaders)
      }
      return sendJson(200, terminals.setShared(id, body.enabled), corsHeaders)
    }

    return sendError(404, "TERMINAL_NOT_FOUND", "Terminal route not found", corsHeaders)
  } catch (error: unknown) {
    if (error instanceof TerminalError) {
      return sendError(error.status, error.code, error.message, corsHeaders)
    }
    throw error
  }
}
