import { sendError, sendJson } from "../http/respond.ts"
import { ActivityError, type ActivityService } from "./activity.ts"

export interface ActivityRouteDependencies {
  readonly activity: ActivityService
}

const readObject = async (request: Request): Promise<Record<string, unknown> | null> => {
  const value = await request.json().catch(() => null)
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null
}

export const handleActivityRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  deps: ActivityRouteDependencies,
): Promise<Response | null> => {
  if (url.pathname !== "/v1/activity" && url.pathname !== "/v1/activity/read") return null
  try {
    if (url.pathname === "/v1/activity") {
      if (request.method !== "GET") {
        return sendError(405, "METHOD_NOT_ALLOWED", "Use GET for the activity feed", corsHeaders)
      }
      const limitRaw = url.searchParams.get("limit")
      if (limitRaw !== null && !/^[0-9]{1,3}$/.test(limitRaw)) {
        return sendError(400, "INVALID_REQUEST", "limit must be a positive integer", corsHeaders)
      }
      const unreadRaw = url.searchParams.get("unreadOnly")
      if (unreadRaw !== null && unreadRaw !== "1" && unreadRaw !== "0" && unreadRaw !== "true" && unreadRaw !== "false") {
        return sendError(400, "INVALID_REQUEST", "unreadOnly must be 1 or 0", corsHeaders)
      }
      return sendJson(200, deps.activity.list({
        ...(limitRaw !== null ? { limit: Number(limitRaw) } : {}),
        ...(unreadRaw !== null ? { unreadOnly: unreadRaw === "1" || unreadRaw === "true" } : {}),
      }), corsHeaders)
    }
    if (request.method !== "POST") {
      return sendError(405, "METHOD_NOT_ALLOWED", "Use POST to mark activity read", corsHeaders)
    }
    const body = await readObject(request)
    if (body === null || Object.keys(body).some((key) => key !== "all" && key !== "ids")) {
      return sendError(400, "INVALID_REQUEST", "Supply all:true or ids", corsHeaders)
    }
    if (body.all === true) {
      if (body.ids !== undefined) {
        return sendError(400, "INVALID_REQUEST", "Use either all or ids, not both", corsHeaders)
      }
      return sendJson(200, deps.activity.markRead({ all: true }), corsHeaders)
    }
    if (!Array.isArray(body.ids) || body.ids.some((id) => typeof id !== "string")) {
      return sendError(400, "INVALID_REQUEST", "ids must be an array of strings", corsHeaders)
    }
    return sendJson(200, deps.activity.markRead({ ids: body.ids }), corsHeaders)
  } catch (error: unknown) {
    if (error instanceof ActivityError) {
      return sendError(error.status, error.code, error.message, corsHeaders)
    }
    throw error
  }
}
