import { sendError, sendJson } from "../http/respond.ts"
import { WorkspaceFileError, type WorkspaceFiles } from "./files.ts"
import { GitError, type WorkspaceGit } from "./git.ts"
import { ChangesError, type WorkspaceChanges } from "./changes.ts"

export interface WorkspaceRouteDependencies {
  readonly files?: WorkspaceFiles
  readonly git?: WorkspaceGit
  readonly changes?: WorkspaceChanges
  readonly authorizeGit?: (request: { readonly operation: string; readonly detail: string }) => Promise<boolean> | boolean
}

const parseOptionalInt = (value: string | null): number | undefined | "invalid" => {
  if (value === null) return undefined
  if (!/^[0-9]{1,9}$/.test(value)) return "invalid"
  const parsed = Number(value)
  return Number.isSafeInteger(parsed) && parsed > 0 ? parsed : "invalid"
}

const parseBoolean = (value: string | null): boolean => value === "1" || value === "true"

export const handleWorkspaceRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  deps: WorkspaceRouteDependencies,
): Promise<Response | null> => {
  if (!url.pathname.startsWith("/v1/workspace/")) {
    return null
  }
  try {
    if (deps.files !== undefined) {
      if (url.pathname === "/v1/workspace/files/tree" && request.method === "GET") {
        const depthRaw = parseOptionalInt(url.searchParams.get("depth"))
        if (depthRaw === "invalid") {
          return sendError(400, "WORKSPACE_INVALID_DEPTH", "depth must be a positive integer", corsHeaders)
        }
        const path = url.searchParams.get("path") ?? ""
        const nodes = deps.files.tree(path, depthRaw ?? 2)
        return sendJson(200, { nodes }, corsHeaders)
      }
      if (url.pathname === "/v1/workspace/files/content" && request.method === "GET") {
        const path = url.searchParams.get("path")
        if (path === null || path.length === 0) {
          return sendError(400, "WORKSPACE_INVALID_PATH", "path is required", corsHeaders)
        }
        const startLine = parseOptionalInt(url.searchParams.get("startLine"))
        const endLine = parseOptionalInt(url.searchParams.get("endLine"))
        if (startLine === "invalid" || endLine === "invalid") {
          return sendError(400, "WORKSPACE_INVALID_RANGE", "startLine/endLine must be positive integers", corsHeaders)
        }
        const preview = deps.files.read(
          path,
          startLine,
          endLine,
        )
        return sendJson(200, preview, corsHeaders)
      }
      if (url.pathname === "/v1/workspace/files/search" && request.method === "GET") {
        const query = url.searchParams.get("q")
        if (query === null) {
          return sendError(400, "WORKSPACE_INVALID_QUERY", "q is required", corsHeaders)
        }
        const limit = parseOptionalInt(url.searchParams.get("limit"))
        if (limit === "invalid") {
          return sendError(400, "WORKSPACE_INVALID_QUERY", "limit must be a positive integer", corsHeaders)
        }
        const matches = deps.files.search(query, limit ?? 50)
        return sendJson(200, { matches }, corsHeaders)
      }
    }

    if (deps.changes !== undefined) {
      const changes = deps.changes
      if (url.pathname === "/v1/workspace/changes" && request.method === "GET") {
        return sendJson(200, await changes.list(), corsHeaders)
      }
      if (url.pathname === "/v1/workspace/changes/diff" && request.method === "GET") {
        const path = url.searchParams.get("path")
        if (path === null || path.length === 0) {
          return sendError(400, "CHANGES_INVALID_PATH", "path is required", corsHeaders)
        }
        return sendJson(200, await changes.diff(path), corsHeaders)
      }
      if (url.pathname === "/v1/workspace/changes/revert" && request.method === "POST") {
        const payload = await request.json().catch(() => null) as Record<string, unknown> | null
        if (payload === null || typeof payload !== "object" || typeof payload.path !== "string" ||
          !("expectedDigest" in payload) ||
          (payload.expectedDigest !== null && typeof payload.expectedDigest !== "string")) {
          return sendError(400, "INVALID_REQUEST", "path and expectedDigest are required", corsHeaders)
        }
        if (deps.authorizeGit === undefined) {
          return sendError(403, "GIT_APPROVAL_REQUIRED", "Revert requires approval", corsHeaders)
        }
        let allowed = false
        try {
          allowed = await deps.authorizeGit({
            operation: "revert-file",
            detail: `revert ${payload.path.slice(0, 200)}`,
          })
        } catch {
          allowed = false
        }
        if (!allowed) {
          return sendError(403, "GIT_APPROVAL_REQUIRED", "Revert requires approval", corsHeaders)
        }
        const result = await changes.revert(payload.path, payload.expectedDigest as string | null)
        return sendJson(200, result, corsHeaders)
      }
    }

    if (deps.git !== undefined) {
      const git = deps.git
      const authorize = async (operation: string, detail: string): Promise<boolean> => {
        if (deps.authorizeGit === undefined) return false
        try {
          return await deps.authorizeGit({ operation, detail })
        } catch {
          return false
        }
      }
      const requireWrite = async (operation: string, detail: string): Promise<Response | null> => {
        if (await authorize(operation, detail)) return null
        return sendError(403, "GIT_APPROVAL_REQUIRED", "Git write operation requires approval", corsHeaders)
      }
      if (url.pathname === "/v1/workspace/git/status" && request.method === "GET") {
        return sendJson(200, await git.status(), corsHeaders)
      }
      if (url.pathname === "/v1/workspace/git/diff" && request.method === "GET") {
        const path = url.searchParams.get("path")
        const diff = await git.diff({
          staged: parseBoolean(url.searchParams.get("staged")),
          ...(path !== null && path.length > 0 ? { path } : {}),
        })
        return sendJson(200, diff, corsHeaders)
      }
      if (url.pathname === "/v1/workspace/git/log" && request.method === "GET") {
        const limit = parseOptionalInt(url.searchParams.get("limit"))
        if (limit === "invalid") {
          return sendError(400, "INVALID_REQUEST", "limit must be a positive integer", corsHeaders)
        }
        return sendJson(200, { commits: await git.log(limit ?? 20) }, corsHeaders)
      }
      if (url.pathname === "/v1/workspace/git/branches" && request.method === "GET") {
        return sendJson(200, { branches: await git.branches() }, corsHeaders)
      }
      if (url.pathname === "/v1/workspace/git/stage" || url.pathname === "/v1/workspace/git/unstage") {
        if (request.method !== "POST") {
          return sendError(405, "METHOD_NOT_ALLOWED", "Use POST", corsHeaders)
        }
        const payload = await request.json().catch(() => null) as Record<string, unknown> | null
        if (payload === null || typeof payload !== "object" || !Array.isArray(payload.paths) ||
          payload.paths.length === 0 || payload.paths.length > 200 ||
          payload.paths.some((entry) => typeof entry !== "string")) {
          return sendError(400, "INVALID_REQUEST", "paths must be a non-empty array of strings", corsHeaders)
        }
        const operation = url.pathname.endsWith("/stage") ? "stage" : "unstage"
        const denied = await requireWrite(operation, `${operation} ${payload.paths.length} file(s)`)
        if (denied !== null) return denied
        const paths = payload.paths as Array<string>
        const result = operation === "stage" ? await git.stage(paths) : await git.unstage(paths)
        return sendJson(200, result, corsHeaders)
      }
      if (url.pathname === "/v1/workspace/git/commit" && request.method === "POST") {
        const payload = await request.json().catch(() => null) as Record<string, unknown> | null
        if (payload === null || typeof payload !== "object" || typeof payload.message !== "string") {
          return sendError(400, "INVALID_REQUEST", "message must be a string", corsHeaders)
        }
        const denied = await requireWrite("commit", "commit staged changes")
        if (denied !== null) return denied
        return sendJson(200, await git.commit(payload.message), corsHeaders)
      }
      if (url.pathname === "/v1/workspace/git/push" && request.method === "POST") {
        const payload = await request.json().catch(() => null) as Record<string, unknown> | null
        if (payload === null || typeof payload !== "object" || typeof payload.branch !== "string") {
          return sendError(400, "INVALID_REQUEST", "branch must be a string", corsHeaders)
        }
        const denied = await requireWrite("push", `push branch ${payload.branch.slice(0, 80)}`)
        if (denied !== null) return denied
        return sendJson(200, await git.push(payload.branch), corsHeaders)
      }
    }
    return sendError(404, "NOT_FOUND", "Workspace route not found", corsHeaders)
  } catch (error: unknown) {
    if (error instanceof WorkspaceFileError) {
      return sendError(error.status, error.code, error.message, corsHeaders)
    }
    if (error instanceof GitError) {
      return sendError(error.status, error.code, error.message, corsHeaders)
    }
    if (error instanceof ChangesError) {
      return sendError(error.status, error.code, error.message, corsHeaders, error.details)
    }
    throw error
  }
}
