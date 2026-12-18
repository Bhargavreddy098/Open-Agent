import { sendError, sendJson } from "../http/respond.ts"
import { CommentsError, type WorkspaceComments } from "./comments.ts"

export interface WorkspaceCommentsRouteDependencies {
  readonly comments: WorkspaceComments
}

const readObject = async (request: Request): Promise<Record<string, unknown> | null> => {
  const value = await request.json().catch(() => null)
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null
}

const hasOnly = (body: Record<string, unknown>, keys: ReadonlyArray<string>): boolean =>
  Object.keys(body).every((key) => keys.includes(key))

export const handleWorkspaceCommentsRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  deps: WorkspaceCommentsRouteDependencies,
): Promise<Response | null> => {
  if (!url.pathname.startsWith("/v1/workspaces/")) return null
  const parts = url.pathname.slice("/v1/workspaces/".length).split("/")
  if (parts[1] !== "comments") return null
  const workspaceId = parts[0] ?? ""
  const commentId = parts[2]
  try {
    if (commentId === undefined && parts.length === 2) {
      if (request.method === "GET") {
        return sendJson(200, { comments: deps.comments.list(workspaceId) }, corsHeaders)
      }
      if (request.method === "POST") {
        const body = await readObject(request)
        if (body === null || !hasOnly(body, ["path", "line", "body"]) ||
          typeof body.path !== "string" || typeof body.line !== "number" || typeof body.body !== "string") {
          return sendError(400, "INVALID_REQUEST", "path, line and body are required", corsHeaders)
        }
        return sendJson(201, deps.comments.create(workspaceId, body.path, body.line, body.body), corsHeaders)
      }
      return sendError(405, "METHOD_NOT_ALLOWED", "Use GET or POST for comments", corsHeaders)
    }
    if (commentId === undefined || parts.length !== 3) {
      return sendError(404, "COMMENTS_NOT_FOUND", "Comment route not found", corsHeaders)
    }
    if (request.method === "PATCH") {
      const body = await readObject(request)
      if (body === null || !hasOnly(body, ["resolved"]) || typeof body.resolved !== "boolean") {
        return sendError(400, "INVALID_REQUEST", "resolved boolean is required", corsHeaders)
      }
      return sendJson(200, deps.comments.resolve(workspaceId, commentId, body.resolved), corsHeaders)
    }
    if (request.method === "DELETE") {
      deps.comments.remove(workspaceId, commentId)
      return new Response(null, { status: 204, headers: corsHeaders })
    }
    return sendError(405, "METHOD_NOT_ALLOWED", "Use PATCH or DELETE for a comment", corsHeaders)
  } catch (error: unknown) {
    if (error instanceof CommentsError) {
      return sendError(error.status, error.code, error.message, corsHeaders)
    }
    throw error
  }
}
