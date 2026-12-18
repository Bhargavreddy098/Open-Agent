import { sendError, sendJson } from "../http/respond.ts"
import { WorkspaceFileError, type WorkspaceFiles } from "./files.ts"
import { GitError, type WorkspaceGit } from "./git.ts"
import { ChangesError, type WorkspaceChanges } from "./changes.ts"
import { PreviewError, type PreviewOrigin } from "./preview.ts"
import { PrError, type WorkspacePr } from "./pr.ts"

export interface WorkspaceRouteDependencies {
  readonly files?: WorkspaceFiles
  readonly git?: WorkspaceGit
  readonly pr?: WorkspacePr
  readonly changes?: WorkspaceChanges
  readonly preview?: PreviewOrigin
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
  if (!url.pathname.startsWith("/v1/workspace/") && url.pathname !== "/v1/preview/tickets") {
    return null
  }
  try {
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

    if (url.pathname === "/v1/preview/tickets" && request.method === "POST") {
      if (deps.preview === undefined) {
        return sendError(503, "PREVIEW_UNAVAILABLE", "Preview origin is not configured", corsHeaders)
      }
      const payload = await request.json().catch(() => null) as Record<string, unknown> | null
      if (payload === null || typeof payload !== "object" || Object.keys(payload).some((key) => key !== "port" && key !== "viewport") ||
        typeof payload.port !== "number" || !Number.isSafeInteger(payload.port) ||
        (payload.viewport !== undefined && payload.viewport !== "desktop" && payload.viewport !== "mobile")) {
        return sendError(400, "INVALID_REQUEST", "port and optional viewport are required", corsHeaders)
      }
      const ticket = deps.preview.issueTicket(
        payload.port,
        payload.viewport === "mobile" ? "mobile" : "desktop",
      )
      return sendJson(201, ticket, corsHeaders)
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
      if (url.pathname === "/v1/workspace/git/fetch" && request.method === "POST") {
        const denied = await requireWrite("fetch", "fetch origin")
        if (denied !== null) return denied
        return sendJson(200, await git.fetch(), corsHeaders)
      }
      if (url.pathname === "/v1/workspace/git/pull" && request.method === "POST") {
        const denied = await requireWrite("pull", "fast-forward pull")
        if (denied !== null) return denied
        return sendJson(200, await git.pull(), corsHeaders)
      }
      if (url.pathname === "/v1/workspace/git/stash" && request.method === "GET") {
        return sendJson(200, { stashes: await git.stashList() }, corsHeaders)
      }
      if (url.pathname === "/v1/workspace/git/stash" && request.method === "POST") {
        const payload = await request.json().catch(() => null) as Record<string, unknown> | null
        if (payload === null || typeof payload !== "object" ||
          Object.keys(payload).some((key) => key !== "message") ||
          (payload.message !== undefined && typeof payload.message !== "string")) {
          return sendError(400, "INVALID_REQUEST", "message must be a string", corsHeaders)
        }
        const denied = await requireWrite("stash-push", "stash working changes")
        if (denied !== null) return denied
        return sendJson(200, await git.stashPush(payload.message as string | undefined), corsHeaders)
      }
      if ((url.pathname === "/v1/workspace/git/stash/apply" || url.pathname === "/v1/workspace/git/stash/drop") &&
        request.method === "POST") {
        const payload = await request.json().catch(() => null) as Record<string, unknown> | null
        if (payload === null || typeof payload !== "object" ||
          Object.keys(payload).some((key) => key !== "index") || typeof payload.index !== "number") {
          return sendError(400, "INVALID_REQUEST", "index number is required", corsHeaders)
        }
        const operation = url.pathname.endsWith("/apply") ? "stash-apply" : "stash-drop"
        const denied = await requireWrite(operation, `${operation} stash@${payload.index}`)
        if (denied !== null) return denied
        return sendJson(200, operation === "stash-apply"
          ? await git.stashApply(payload.index)
          : await git.stashDrop(payload.index), corsHeaders)
      }
      if (url.pathname === "/v1/workspace/git/worktrees" && request.method === "GET") {
        return sendJson(200, { worktrees: await git.worktrees() }, corsHeaders)
      }
      if (url.pathname === "/v1/workspace/git/worktrees" && request.method === "POST") {
        const payload = await request.json().catch(() => null) as Record<string, unknown> | null
        if (payload === null || typeof payload !== "object" ||
          Object.keys(payload).some((key) => key !== "branch") || typeof payload.branch !== "string") {
          return sendError(400, "INVALID_REQUEST", "branch string is required", corsHeaders)
        }
        const denied = await requireWrite("worktree-add", "add git worktree")
        if (denied !== null) return denied
        return sendJson(201, { worktree: await git.addWorktree(payload.branch) }, corsHeaders)
      }
      if (url.pathname === "/v1/workspace/git/worktrees/remove" && request.method === "POST") {
        const payload = await request.json().catch(() => null) as Record<string, unknown> | null
        if (payload === null || typeof payload !== "object" ||
          Object.keys(payload).some((key) => key !== "branch") || typeof payload.branch !== "string") {
          return sendError(400, "INVALID_REQUEST", "branch string is required", corsHeaders)
        }
        const denied = await requireWrite("worktree-remove", "remove git worktree")
        if (denied !== null) return denied
        return sendJson(200, await git.removeWorktree(payload.branch), corsHeaders)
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
    if (deps.pr !== undefined) {
      const pr = deps.pr
      if (url.pathname === "/v1/workspace/pr" && request.method === "GET") {
        const limit = parseOptionalInt(url.searchParams.get("limit"))
        if (limit === "invalid") {
          return sendError(400, "INVALID_REQUEST", "limit must be a positive integer", corsHeaders)
        }
        return sendJson(200, { pullRequests: await pr.list(limit ?? 20) }, corsHeaders)
      }
      if (url.pathname === "/v1/workspace/pr/current" && request.method === "GET") {
        return sendJson(200, { pullRequest: await pr.current() }, corsHeaders)
      }
      if (url.pathname === "/v1/workspace/pr" && request.method === "POST") {
        const payload = await request.json().catch(() => null) as Record<string, unknown> | null
        if (payload === null || typeof payload !== "object" || Array.isArray(payload)) {
          return sendError(400, "INVALID_REQUEST", "Pull request body must be a JSON object", corsHeaders)
        }
        const allowed = new Set(["title", "body", "base", "head", "draft"])
        const unknown = Object.keys(payload).find((key) => !allowed.has(key))
        if (unknown !== undefined) {
          return sendError(400, "INVALID_REQUEST", `Unknown field: ${unknown}`, corsHeaders)
        }
        const head = typeof payload.head === "string" ? payload.head.slice(0, 80) : ""
        const denied = await requireWrite(
          "pr-create",
          head.length > 0 ? `create pull request from ${head}` : "create pull request",
        )
        if (denied !== null) return denied
        const created = await pr.create({
          title: payload.title as string,
          ...(payload.body !== undefined ? { body: payload.body as string } : {}),
          ...(payload.base !== undefined ? { base: payload.base as string } : {}),
          ...(payload.head !== undefined ? { head: payload.head as string } : {}),
          ...(payload.draft !== undefined ? { draft: payload.draft as boolean } : {}),
        })
        return sendJson(201, created, corsHeaders)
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
    if (error instanceof PreviewError) {
      return sendError(error.status, error.code, error.message, corsHeaders)
    }
    if (error instanceof PrError) {
      return sendError(error.status, error.code, error.message, corsHeaders)
    }
    throw error
  }
}
