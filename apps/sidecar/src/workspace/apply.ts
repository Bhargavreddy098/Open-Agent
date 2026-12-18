//! Approve-changes apply: inspect a sandbox run's working-copy diff and apply
//! it to the host workspace only after explicit approval bound to the exact
//! reviewed diff digest.

import { sendError, sendJson } from "../http/respond.ts"

export interface WorkspaceApplyFileChange {
  readonly path: string
  readonly kind: "added" | "modified" | "deleted"
  readonly size: number
  readonly sha256: string
}

export interface WorkspaceApplyDiff {
  readonly runId: string
  readonly digest: string
  readonly files: ReadonlyArray<WorkspaceApplyFileChange>
}

export interface WorkspaceApplyService {
  inspectWorkingCopyDiff(runId: string): Promise<WorkspaceApplyDiff>
  applyApprovedWorkingCopyChanges(
    runId: string,
    approval: { readonly diffDigest: string },
  ): Promise<ReadonlyArray<WorkspaceApplyFileChange>>
}

export interface WorkspaceApplyApprovalRequest {
  readonly runId: string
  readonly diffDigest: string
  readonly files: ReadonlyArray<WorkspaceApplyFileChange>
}

export type WorkspaceApplyAuthorizer = (request: WorkspaceApplyApprovalRequest) => boolean | Promise<boolean>

export interface WorkspaceApplyRouteDependencies {
  readonly service?: WorkspaceApplyService
  readonly authorize?: WorkspaceApplyAuthorizer
}

export class WorkspaceApplyError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string) {
    super(message)
    this.name = "WorkspaceApplyError"
    this.status = status
    this.code = code
  }
}

const RUN_ID_PATTERN = /^[A-Za-z0-9._-]{1,128}$/
const DIGEST_PATTERN = /^sha256:[a-f0-9]{64}$/
const MAX_DIFF_FILES = 10_000

const isPlainRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value)

const validDiff = (value: unknown, runId: string): WorkspaceApplyDiff => {
  if (!isPlainRecord(value) || value.runId !== runId || typeof value.digest !== "string" ||
    !DIGEST_PATTERN.test(value.digest) || !Array.isArray(value.files) || value.files.length > MAX_DIFF_FILES) {
    throw new WorkspaceApplyError(502, "WORKSPACE_APPLY_FAILED", "Working copy diff is unavailable")
  }
  const files: Array<WorkspaceApplyFileChange> = []
  for (const entry of value.files) {
    if (!isPlainRecord(entry) || typeof entry.path !== "string" || entry.path.length === 0 ||
      entry.path.length > 1024 || typeof entry.size !== "number" || !Number.isSafeInteger(entry.size) ||
      entry.size < 0 || typeof entry.sha256 !== "string" || !/^[a-f0-9]{64}$/.test(entry.sha256) ||
      (entry.kind !== "added" && entry.kind !== "modified" && entry.kind !== "deleted")) {
      throw new WorkspaceApplyError(502, "WORKSPACE_APPLY_FAILED", "Working copy diff is malformed")
    }
    files.push({
      path: entry.path,
      kind: entry.kind,
      size: entry.size,
      sha256: entry.sha256,
    })
  }
  return { runId, digest: value.digest, files }
}

const validApplied = (value: unknown): ReadonlyArray<WorkspaceApplyFileChange> => {
  if (!Array.isArray(value) || value.length > MAX_DIFF_FILES) {
    throw new WorkspaceApplyError(502, "WORKSPACE_APPLY_FAILED", "Applied change result is malformed")
  }
  return value.map((entry) => {
    if (!isPlainRecord(entry) || typeof entry.path !== "string" || typeof entry.size !== "number" ||
      typeof entry.sha256 !== "string" ||
      (entry.kind !== "added" && entry.kind !== "modified" && entry.kind !== "deleted")) {
      throw new WorkspaceApplyError(502, "WORKSPACE_APPLY_FAILED", "Applied change result is malformed")
    }
    return { path: entry.path, kind: entry.kind, size: entry.size, sha256: entry.sha256 }
  })
}

const classifyFailure = (error: unknown): WorkspaceApplyError => {
  if (error instanceof WorkspaceApplyError) return error
  const code = isPlainRecord(error) && typeof error.code === "string" ? error.code : ""
  if (code === "CONTAINER_NOT_FOUND") {
    return new WorkspaceApplyError(404, "WORKSPACE_APPLY_NOT_FOUND", "Sandbox working copy is no longer available")
  }
  if (code === "POLICY_VIOLATION" || code === "EXECUTION_FAILED" || error instanceof Error &&
    /conflict|digest|exists|missing|symlink|physical/i.test(error.message)) {
    return new WorkspaceApplyError(409, "WORKSPACE_APPLY_CONFLICT", "Working copy no longer matches the reviewed changes")
  }
  return new WorkspaceApplyError(502, "WORKSPACE_APPLY_FAILED", "Working copy apply failed")
}

export const handleWorkspaceApplyRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  deps: WorkspaceApplyRouteDependencies,
): Promise<Response | null> => {
  const match = /^\/v1\/runs\/([^/]+)\/workspace\/changes(?:\/apply)?$/.exec(url.pathname)
  if (match === null) return null
  const runId = match[1] ?? ""
  if (!RUN_ID_PATTERN.test(runId)) {
    return sendError(400, "INVALID_REQUEST", "Invalid run id", corsHeaders)
  }
  try {
    const service = deps.service
    if (service === undefined) {
      return sendError(503, "WORKSPACE_APPLY_UNAVAILABLE", "Working copy apply is not configured", corsHeaders)
    }
    if (url.pathname.endsWith("/apply")) {
      if (request.method !== "POST") {
        return sendError(405, "METHOD_NOT_ALLOWED", "Use POST to apply reviewed changes", corsHeaders)
      }
      const body = await request.json().catch(() => null)
      if (!isPlainRecord(body) || Object.keys(body).some((key) => key !== "diffDigest") ||
        typeof body.diffDigest !== "string" || !DIGEST_PATTERN.test(body.diffDigest)) {
        return sendError(400, "INVALID_REQUEST", "diffDigest must be sha256:<64 hex>", corsHeaders)
      }
      const current = validDiff(await service.inspectWorkingCopyDiff(runId), runId)
      if (current.digest !== body.diffDigest) {
        return sendError(409, "WORKSPACE_APPLY_CONFLICT", "Working copy changed since it was reviewed", corsHeaders)
      }
      let approved = false
      if (deps.authorize !== undefined) {
        try {
          approved = await deps.authorize({ runId, diffDigest: current.digest, files: current.files })
        } catch (error: unknown) {
          return sendError(403, "WORKSPACE_APPLY_APPROVAL_REQUIRED", "Apply approval check failed", corsHeaders)
        }
      }
      if (!approved) {
        return sendError(403, "WORKSPACE_APPLY_APPROVAL_REQUIRED", "Applying working copy changes requires approval", corsHeaders)
      }
      let applied: ReadonlyArray<WorkspaceApplyFileChange>
      try {
        applied = validApplied(await service.applyApprovedWorkingCopyChanges(runId, { diffDigest: current.digest }))
      } catch (error: unknown) {
        const mapped = classifyFailure(error)
        return sendError(mapped.status, mapped.code, mapped.message, corsHeaders)
      }
      return sendJson(200, { diffDigest: current.digest, applied }, corsHeaders)
    }
    if (request.method !== "GET") {
      return sendError(405, "METHOD_NOT_ALLOWED", "Use GET to inspect working copy changes", corsHeaders)
    }
    let diff: WorkspaceApplyDiff
    try {
      diff = validDiff(await service.inspectWorkingCopyDiff(runId), runId)
    } catch (error: unknown) {
      const mapped = classifyFailure(error)
      return sendError(mapped.status, mapped.code, mapped.message, corsHeaders)
    }
    return sendJson(200, { diff }, corsHeaders)
  } catch (error: unknown) {
    if (error instanceof WorkspaceApplyError) {
      return sendError(error.status, error.code, error.message, corsHeaders)
    }
    throw error
  }
}
