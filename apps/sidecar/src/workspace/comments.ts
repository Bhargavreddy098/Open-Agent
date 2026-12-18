//! Inline review comments anchored to a workspace-relative change file and
//! line, stored per workspace so comments never leak across projects.

import { randomUUID } from "node:crypto"
import type { ChangeCommentRecord, LifecycleStore } from "../sessions/store.ts"

export type { ChangeCommentRecord }

export class CommentsError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string) {
    super(message)
    this.name = "CommentsError"
    this.status = status
    this.code = code
  }
}

export interface WorkspaceCommentsOptions {
  readonly store: LifecycleStore
}

export interface WorkspaceComments {
  list(workspaceId: string): ReadonlyArray<ChangeCommentRecord>
  create(workspaceId: string, path: string, line: number, body: string): ChangeCommentRecord
  resolve(workspaceId: string, commentId: string, resolved: boolean): ChangeCommentRecord
  remove(workspaceId: string, commentId: string): void
}

const validatePath = (raw: unknown): string => {
  if (typeof raw !== "string" || raw.length === 0 || raw.length > 1024 || raw.includes("\u0000") ||
    raw.includes("\\")) {
    throw new CommentsError(400, "COMMENTS_INVALID_PATH", "Comment path must be a bounded relative path")
  }
  if (raw.startsWith("/") || /^[A-Za-z]:/.test(raw)) {
    throw new CommentsError(400, "COMMENTS_INVALID_PATH", "Comment path must be relative")
  }
  const segments = raw.split("/")
  if (segments.some((segment) => segment === "" || segment === "." || segment === "..")) {
    throw new CommentsError(400, "COMMENTS_INVALID_PATH", "Comment path must not contain dot segments")
  }
  if (segments[0]?.toLowerCase() === ".git") {
    throw new CommentsError(403, "COMMENTS_GIT_DENIED", "Git metadata paths cannot be commented")
  }
  return segments.join("/")
}

const validateLine = (raw: unknown): number => {
  if (typeof raw !== "number" || !Number.isSafeInteger(raw) || raw < 1 || raw > 1_000_000) {
    throw new CommentsError(400, "INVALID_REQUEST", "line must be an integer 1..1000000")
  }
  return raw
}

const validateBody = (raw: unknown): string => {
  if (typeof raw !== "string") {
    throw new CommentsError(400, "INVALID_REQUEST", "Comment body must be a string")
  }
  const body = raw.trim()
  if (body.length === 0 || body.length > 4000 || body.includes("\u0000")) {
    throw new CommentsError(400, "INVALID_REQUEST", "Comment body must be 1..4000 characters")
  }
  return body
}

const validateId = (raw: unknown, code: string): string => {
  if (typeof raw !== "string" || !/^[A-Za-z0-9-]{1,80}$/.test(raw)) {
    throw new CommentsError(404, code, "Not found")
  }
  return raw
}

export const createWorkspaceComments = (options: WorkspaceCommentsOptions): WorkspaceComments => {
  const requireWorkspace = (workspaceId: string): void => {
    const id = validateId(workspaceId, "WORKSPACE_NOT_FOUND")
    if (options.store.workspaceById(id) === null) {
      throw new CommentsError(404, "WORKSPACE_NOT_FOUND", "Workspace not found")
    }
  }

  return {
    list: (workspaceId) => {
      requireWorkspace(workspaceId)
      return options.store.changeComments(workspaceId)
    },

    create: (workspaceId, path, line, body) => {
      requireWorkspace(workspaceId)
      const cleanPath = validatePath(path)
      const cleanLine = validateLine(line)
      const cleanBody = validateBody(body)
      return options.store.createChangeComment(randomUUID(), workspaceId, cleanPath, cleanLine, cleanBody)
    },

    resolve: (workspaceId, commentId, resolved) => {
      requireWorkspace(workspaceId)
      const id = validateId(commentId, "COMMENTS_NOT_FOUND")
      if (typeof resolved !== "boolean") {
        throw new CommentsError(400, "INVALID_REQUEST", "resolved must be a boolean")
      }
      const updated = options.store.setChangeCommentResolved(workspaceId, id, resolved)
      if (updated === null) {
        throw new CommentsError(404, "COMMENTS_NOT_FOUND", "Comment not found")
      }
      return updated
    },

    remove: (workspaceId, commentId) => {
      requireWorkspace(workspaceId)
      const id = validateId(commentId, "COMMENTS_NOT_FOUND")
      if (!options.store.deleteChangeComment(workspaceId, id)) {
        throw new CommentsError(404, "COMMENTS_NOT_FOUND", "Comment not found")
      }
    },
  }
}
