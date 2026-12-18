import { sendError, sendJson } from "../http/respond.ts"
import { WorkspaceError, type WorkspaceManager } from "./manager.ts"

export interface WorkspaceManagerRouteDependencies {
  readonly manager: WorkspaceManager
}

const readObject = async (request: Request): Promise<Record<string, unknown> | null> => {
  const value = await request.json().catch(() => null)
  return typeof value === "object" && value !== null && !Array.isArray(value)
    ? value as Record<string, unknown>
    : null
}

const hasOnly = (body: Record<string, unknown>, keys: ReadonlyArray<string>): boolean =>
  Object.keys(body).every((key) => keys.includes(key))

export const handleWorkspaceManagerRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  deps: WorkspaceManagerRouteDependencies,
): Promise<Response | null> => {
  const isWorkspacePath = url.pathname === "/v1/workspaces" || url.pathname.startsWith("/v1/workspaces/") ||
    url.pathname === "/v1/workspace-groups" || url.pathname.startsWith("/v1/workspace-groups/") ||
    url.pathname === "/v1/storage/stats"
  if (!isWorkspacePath) return null
  try {
    const { manager } = deps

    if (url.pathname === "/v1/storage/stats" && request.method === "GET") {
      return sendJson(200, manager.storageStats(), corsHeaders)
    }

    if (url.pathname === "/v1/workspaces") {
      if (request.method !== "GET") {
        return sendError(405, "METHOD_NOT_ALLOWED", "Use GET for recent workspaces", corsHeaders)
      }
      const limitRaw = url.searchParams.get("limit")
      if (limitRaw !== null && !/^[0-9]{1,3}$/.test(limitRaw)) {
        return sendError(400, "INVALID_REQUEST", "limit must be a positive integer", corsHeaders)
      }
      const limit = limitRaw === null ? 20 : Number(limitRaw)
      if (!Number.isSafeInteger(limit) || limit < 1 || limit > 100) {
        return sendError(400, "INVALID_REQUEST", "limit must be 1..100", corsHeaders)
      }
      return sendJson(200, { workspaces: manager.recent(limit) }, corsHeaders)
    }

    if (url.pathname === "/v1/workspaces/open") {
      if (request.method !== "POST") {
        return sendError(405, "METHOD_NOT_ALLOWED", "Use POST to open a workspace", corsHeaders)
      }
      const body = await readObject(request)
      if (body === null || !hasOnly(body, ["path"]) || typeof body.path !== "string") {
        return sendError(400, "WORKSPACE_INVALID_PATH", "path string is required", corsHeaders)
      }
      return sendJson(200, manager.openFolder(body.path), corsHeaders)
    }

    if (url.pathname === "/v1/workspace-groups") {
      if (request.method === "GET") {
        return sendJson(200, { groups: manager.groups() }, corsHeaders)
      }
      if (request.method === "POST") {
        const body = await readObject(request)
        if (body === null || !hasOnly(body, ["name"]) || typeof body.name !== "string") {
          return sendError(400, "INVALID_REQUEST", "name string is required", corsHeaders)
        }
        return sendJson(201, manager.createGroup(body.name), corsHeaders)
      }
      return sendError(405, "METHOD_NOT_ALLOWED", "Use GET or POST for workspace groups", corsHeaders)
    }

    if (url.pathname.startsWith("/v1/workspace-groups/")) {
      const parts = url.pathname.slice("/v1/workspace-groups/".length).split("/")
      const groupId = parts[0] ?? ""
      const action = parts[1]
      if (groupId.length === 0 || parts.length > 2) {
        return sendError(404, "WORKSPACE_GROUP_NOT_FOUND", "Workspace group not found", corsHeaders)
      }
      if (action === undefined) {
        if (request.method !== "DELETE") {
          return sendError(405, "METHOD_NOT_ALLOWED", "Use DELETE for a workspace group", corsHeaders)
        }
        manager.deleteGroup(groupId)
        return new Response(null, { status: 204, headers: corsHeaders })
      }
      if (action === "members" && request.method === "POST") {
        const body = await readObject(request)
        if (body === null || !hasOnly(body, ["workspaceId"]) || typeof body.workspaceId !== "string") {
          return sendError(400, "INVALID_REQUEST", "workspaceId string is required", corsHeaders)
        }
        const added = manager.addGroupMember(groupId, body.workspaceId)
        return sendJson(200, { added }, corsHeaders)
      }
      if (action === "members" && request.method === "DELETE") {
        const workspaceId = url.searchParams.get("workspaceId")
        if (workspaceId === null || workspaceId.length === 0) {
          return sendError(400, "INVALID_REQUEST", "workspaceId query parameter is required", corsHeaders)
        }
        const removed = manager.removeGroupMember(groupId, workspaceId)
        return sendJson(200, { removed }, corsHeaders)
      }
      return sendError(404, "WORKSPACE_GROUP_NOT_FOUND", "Workspace group route not found", corsHeaders)
    }

    if (url.pathname.startsWith("/v1/workspaces/")) {
      const parts = url.pathname.slice("/v1/workspaces/".length).split("/")
      const id = parts[0] ?? ""
      const action = parts[1]
      const isScriptRun = parts.length === 3 && parts[1] === "scripts" && parts[2] === "run"
      if (id.length === 0 || (parts.length > 2 && !isScriptRun)) {
        return sendError(404, "WORKSPACE_NOT_FOUND", "Workspace not found", corsHeaders)
      }
      if (action === undefined) {
        if (request.method !== "DELETE") {
          return sendError(405, "METHOD_NOT_ALLOWED", "Use DELETE for a recent workspace", corsHeaders)
        }
        manager.removeRecent(id)
        return new Response(null, { status: 204, headers: corsHeaders })
      }
      if (action === "scripts" && parts.length === 3 && parts[2] === "run") {
        if (request.method !== "POST") {
          return sendError(405, "METHOD_NOT_ALLOWED", "Use POST to run a project script", corsHeaders)
        }
        const body = await readObject(request)
        if (body === null || !hasOnly(body, ["name"]) || typeof body.name !== "string") {
          return sendError(400, "INVALID_REQUEST", "name string is required", corsHeaders)
        }
        return sendJson(200, await manager.runProjectScript(id, body.name), corsHeaders)
      }
      if (action === "scripts") {
        if (request.method === "GET") {
          return sendJson(200, { items: manager.projectScripts(id) }, corsHeaders)
        }
        if (request.method === "PUT") {
          const body = await readObject(request)
          if (body === null || !hasOnly(body, ["items"]) || body.items === undefined) {
            return sendError(400, "INVALID_REQUEST", "items array is required", corsHeaders)
          }
          return sendJson(200, { items: manager.saveProjectScripts(id, body.items) }, corsHeaders)
        }
        return sendError(405, "METHOD_NOT_ALLOWED", "Use GET or PUT for project scripts", corsHeaders)
      }
      if (action === "trust" && request.method === "POST") {
        const body = await readObject(request)
        if (body === null || !hasOnly(body, ["trusted"]) || typeof body.trusted !== "boolean") {
          return sendError(400, "INVALID_REQUEST", "trusted boolean is required", corsHeaders)
        }
        return sendJson(200, manager.setTrust(id, body.trusted), corsHeaders)
      }
      if (action === "pin" && request.method === "POST") {
        const body = await readObject(request)
        if (body === null || !hasOnly(body, ["pinned"]) || typeof body.pinned !== "boolean") {
          return sendError(400, "INVALID_REQUEST", "pinned boolean is required", corsHeaders)
        }
        return sendJson(200, manager.setPinned(id, body.pinned), corsHeaders)
      }
      if (action === "lock") {
        if (request.method === "POST") {
          const body = await readObject(request)
          if (body === null || !hasOnly(body, ["ownerId"]) || typeof body.ownerId !== "string") {
            return sendError(400, "INVALID_REQUEST", "ownerId string is required", corsHeaders)
          }
          return sendJson(200, manager.lock(id, body.ownerId), corsHeaders)
        }
        if (request.method === "DELETE") {
          const ownerId = url.searchParams.get("ownerId")
          if (ownerId === null || ownerId.length === 0) {
            return sendError(400, "INVALID_REQUEST", "ownerId query parameter is required", corsHeaders)
          }
          return sendJson(200, { released: manager.release(id, ownerId) }, corsHeaders)
        }
        return sendError(405, "METHOD_NOT_ALLOWED", "Use POST or DELETE for a workspace lock", corsHeaders)
      }
      return sendError(404, "WORKSPACE_NOT_FOUND", "Workspace route not found", corsHeaders)
    }

    return sendError(404, "NOT_FOUND", "Workspace route not found", corsHeaders)
  } catch (error: unknown) {
    if (error instanceof WorkspaceError) {
      return sendError(error.status, error.code, error.message, corsHeaders)
    }
    throw error
  }
}
