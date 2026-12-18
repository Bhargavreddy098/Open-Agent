//! Changes panel service: reviewable file list, parsed diffs and conflict-safe
//! single-file revert bound to the content digest the reviewer saw.

import { createHash } from "node:crypto"
import { existsSync, lstatSync, readFileSync, realpathSync, unlinkSync } from "node:fs"
import { isAbsolute, join, relative, resolve, sep } from "node:path"
import { parseUnifiedDiff, type ParsedFileDiff } from "./diff.ts"
import type { WorkspaceGit } from "./git.ts"

export interface ChangeFile {
  readonly path: string
  readonly status: "added" | "modified" | "deleted"
  readonly staged: boolean
  readonly digest: string | null
  readonly untracked: boolean
}

export interface ChangeDiff {
  readonly path: string
  readonly staged: ReadonlyArray<ParsedFileDiff>
  readonly unstaged: ReadonlyArray<ParsedFileDiff>
}

export class ChangesError extends Error {
  readonly status: number
  readonly code: string
  readonly details?: Readonly<Record<string, unknown>>

  constructor(status: number, code: string, message: string, details?: Readonly<Record<string, unknown>>) {
    super(message)
    this.name = "ChangesError"
    this.status = status
    this.code = code
    if (details !== undefined) this.details = details
  }
}

export interface WorkspaceChangesOptions {
  readonly git: WorkspaceGit
  readonly repoPath: string
}

export interface WorkspaceChanges {
  list(): Promise<{ readonly changes: ReadonlyArray<ChangeFile> }>
  diff(path: string): Promise<ChangeDiff>
  revert(path: string, expectedDigest: string | null): Promise<{ readonly path: string; readonly reverted: true }>
}

const sha256Of = (data: Uint8Array): string => createHash("sha256").update(data).digest("hex")

const isInside = (root: string, candidate: string): boolean => {
  const rel = relative(root, candidate)
  return rel.length > 0 && !rel.startsWith("..") && !rel.startsWith(sep) && !rel.startsWith("/")
}

const validatePath = (raw: string): string => {
  if (typeof raw !== "string" || raw.length === 0 || raw.length > 1024 || raw.includes("\u0000") ||
    raw.includes("\\")) {
    throw new ChangesError(400, "CHANGES_INVALID_PATH", "Change path must be a bounded relative path")
  }
  if (raw.startsWith("/") || /^[A-Za-z]:/.test(raw)) {
    throw new ChangesError(400, "CHANGES_INVALID_PATH", "Change path must be relative")
  }
  const segments = raw.split("/")
  if (segments.some((segment) => segment === "" || segment === "." || segment === "..")) {
    throw new ChangesError(400, "CHANGES_INVALID_PATH", "Change path must not contain dot segments")
  }
  if (segments[0]?.toLowerCase() === ".git") {
    throw new ChangesError(403, "CHANGES_GIT_DENIED", "Git metadata paths are not change files")
  }
  return segments.join("/")
}

export const createWorkspaceChanges = (options: WorkspaceChangesOptions): WorkspaceChanges => {
  const root = realpathSync(resolve(options.repoPath))
  if (!lstatSync(root).isDirectory()) {
    throw new Error("Workspace root must be a directory")
  }

  const absoluteFor = (raw: string): { relativePath: string; absolute: string } => {
    const relativePath = validatePath(raw)
    const absolute = resolve(root, ...relativePath.split("/"))
    if (!isInside(root, absolute)) {
      throw new ChangesError(400, "CHANGES_INVALID_PATH", "Change path escapes the workspace root")
    }
    return { relativePath, absolute }
  }

  const currentDigest = (absolute: string): string | null => {
    if (!existsSync(absolute)) return null
    const stat = lstatSync(absolute)
    if (stat.isSymbolicLink() || !stat.isFile()) {
      throw new ChangesError(409, "CHANGES_CONFLICT", "Workspace path changed into a non-regular file")
    }
    return sha256Of(readFileSync(absolute))
  }

  const deleteWorktreeFile = (absolute: string): void => {
    if (!existsSync(absolute)) return
    const stat = lstatSync(absolute)
    if (stat.isSymbolicLink() || !stat.isFile()) {
      throw new ChangesError(409, "CHANGES_CONFLICT", "Workspace path is not a regular file")
    }
    const real = realpathSync(absolute)
    if (!isInside(root, real)) {
      throw new ChangesError(400, "CHANGES_INVALID_PATH", "Change path escapes the workspace root")
    }
    unlinkSync(real)
  }

  const classify = (indexStatus: string, worktreeStatus: string): "added" | "modified" | "deleted" => {
    if (indexStatus === "?" && worktreeStatus === "?") return "added"
    if (indexStatus === "A") return "added"
    if (indexStatus === "D" || worktreeStatus === "D") return "deleted"
    return "modified"
  }

  return {
    list: async () => {
      const status = await options.git.status()
      const changes: Array<ChangeFile> = []
      for (const file of status.files) {
        const validated = validatePath(file.path)
        const absolute = join(root, ...validated.split("/"))
        if (!isInside(root, absolute)) {
          throw new ChangesError(400, "CHANGES_INVALID_PATH", "Change path escapes the workspace root")
        }
        changes.push({
          path: validated,
          status: classify(file.indexStatus, file.worktreeStatus),
          staged: file.indexStatus !== " " && file.indexStatus !== "?",
          digest: currentDigest(absolute),
          untracked: file.untracked,
        })
      }
      return { changes }
    },

    diff: async (rawPath) => {
      const { relativePath } = absoluteFor(rawPath)
      const unstagedRaw = await options.git.diff({ staged: false, path: relativePath })
      const stagedRaw = await options.git.diff({ staged: true, path: relativePath })
      return {
        path: relativePath,
        unstaged: parseUnifiedDiff(unstagedRaw.diff),
        staged: parseUnifiedDiff(stagedRaw.diff),
      }
    },

    revert: async (rawPath, expectedDigest) => {
      const { relativePath, absolute } = absoluteFor(rawPath)
      const status = await options.git.status()
      const entry = status.files.find((file) => validatePath(file.path) === relativePath)
      if (entry === undefined) {
        throw new ChangesError(404, "CHANGES_NOT_FOUND", "File has no pending changes")
      }
      const actualDigest = currentDigest(absolute)
      if (actualDigest !== expectedDigest) {
        throw new ChangesError(409, "CHANGES_CONFLICT", "File changed since it was reviewed", {
          path: relativePath,
          expectedDigest,
          actualDigest,
        })
      }
      if (entry.untracked) {
        deleteWorktreeFile(absolute)
        return { path: relativePath, reverted: true }
      }
      if (entry.indexStatus === "A" && entry.worktreeStatus !== "D") {
        await options.git.unstage([relativePath])
        deleteWorktreeFile(absolute)
        return { path: relativePath, reverted: true }
      }
      await options.git.revertFile(relativePath)
      return { path: relativePath, reverted: true }
    },
  }
}
