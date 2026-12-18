//! Host-owned Git operations with fixed argv, path confinement and no force push.
//!
//! Writes are authorized by the route layer before calling this service.
//! No caller-controlled flags are accepted, so force-push and arbitrary
//! option injection are impossible through this API.

import { execFile } from "node:child_process"
import { existsSync, lstatSync, mkdirSync, realpathSync } from "node:fs"
import { isAbsolute, join, relative, resolve, sep } from "node:path"

const GIT_TIMEOUT_MS = 15_000
const MAX_GIT_OUTPUT_BYTES = 4 * 1024 * 1024
const MAX_DIFF_CHARS = 512 * 1024
const MAX_LOG_LIMIT = 200
const MAX_COMMIT_MESSAGE_CHARS = 4000
const BRANCH_PATTERN = /^[A-Za-z0-9][A-Za-z0-9._/-]{0,199}$/
const PATH_MAX_CHARS = 1024

export interface GitStatusFile {
  readonly path: string
  readonly indexStatus: string
  readonly worktreeStatus: string
  readonly untracked: boolean
}

export interface GitStatus {
  readonly branch: string | null
  readonly upstream: string | null
  readonly clean: boolean
  readonly files: ReadonlyArray<GitStatusFile>
}

export interface GitDiff {
  readonly staged: boolean
  readonly path?: string
  readonly diff: string
  readonly truncated: boolean
}

export interface GitCommit {
  readonly hash: string
  readonly author: string
  readonly authoredAt: string
  readonly summary: string
}

export interface GitBranch {
  readonly name: string
  readonly current: boolean
}

export interface GitWorktree {
  readonly branch: string | null
  readonly current: boolean
  readonly detached: boolean
  readonly prunable: boolean
}

export interface WorkspaceGitOptions {
  readonly repoPath: string
  readonly worktreesRoot?: string
}

export interface WorkspaceGit {
  status(): Promise<GitStatus>
  diff(options?: { readonly staged?: boolean; readonly path?: string }): Promise<GitDiff>
  log(limit?: number): Promise<ReadonlyArray<GitCommit>>
  branches(): Promise<ReadonlyArray<GitBranch>>
  stage(paths: ReadonlyArray<string>): Promise<{ readonly staged: ReadonlyArray<string> }>
  unstage(paths: ReadonlyArray<string>): Promise<{ readonly unstaged: ReadonlyArray<string> }>
  commit(message: string): Promise<{ readonly hash: string; readonly output: string }>
  push(branch: string): Promise<{ readonly branch: string; readonly output: string }>
  revertFile(path: string): Promise<{ readonly reverted: string }>
  fetch(): Promise<{ readonly output: string }>
  pull(): Promise<{ readonly output: string }>
  stashList(): Promise<ReadonlyArray<{ readonly index: number; readonly message: string }>>
  stashPush(message?: string): Promise<{ readonly output: string }>
  stashApply(index: number): Promise<{ readonly output: string }>
  stashDrop(index: number): Promise<{ readonly output: string }>
  worktrees(): Promise<ReadonlyArray<GitWorktree>>
  addWorktree(branch: string): Promise<GitWorktree>
  removeWorktree(branch: string): Promise<{ readonly removed: string }>
}

export class GitError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string) {
    super(message)
    this.name = "GitError"
    this.status = status
    this.code = code
  }
}

interface ExecFailure {
  readonly code?: string | number
  readonly stdout?: string
  readonly stderr?: string
  readonly message?: string
}

const sanitizeOutput = (raw: string): string => {
  return raw
    .replace(/(https?:\/\/)[^\s/@]+@/g, "$1***@")
    .replace(/([A-Za-z0-9_-]{24,})/g, (token) => (token.length > 48 ? "***" : token))
    .slice(0, 1000)
}

const runGit = (
  cwd: string,
  args: ReadonlyArray<string>,
): Promise<{ readonly stdout: string; readonly stderr: string }> => {
  return new Promise((resolvePromise, rejectPromise) => {
    const env: Record<string, string> = {
      GIT_TERMINAL_PROMPT: "0",
      GIT_PAGER: "cat",
      LC_ALL: "C",
    }
    for (const key of ["PATH", "Path", "HOME", "USERPROFILE", "SystemRoot", "SYSTEMROOT", "ComSpec", "PATHEXT"]) {
      const value = process.env[key]
      if (value !== undefined) env[key] = value
    }
    execFile(
      "git",
      [...args],
      { cwd, timeout: GIT_TIMEOUT_MS, maxBuffer: MAX_GIT_OUTPUT_BYTES, windowsHide: true, env },
      (error, stdout, stderr) => {
        if (error === null) {
          resolvePromise({ stdout: String(stdout), stderr: String(stderr) })
          return
        }
        const failure = error as ExecFailure & { code?: string | number }
        if (failure.code === "ENOENT") {
          rejectPromise(new GitError(503, "GIT_UNAVAILABLE", "Git is not installed or not on PATH"))
          return
        }
        rejectPromise(new GitError(
          409,
          "GIT_COMMAND_FAILED",
          sanitizeOutput(String(stderr || failure.message || "Git command failed")) || "Git command failed",
        ))
      },
    )
  })
}

const isInside = (root: string, candidate: string): boolean => {
  const rel = relative(root, candidate)
  return rel.length > 0 && !rel.startsWith("..") && !rel.startsWith(sep) && !rel.startsWith("/")
}

const validateRelativePath = (raw: string): string => {
  if (typeof raw !== "string" || raw.length === 0 || raw.length > PATH_MAX_CHARS || raw.includes("\u0000") ||
    raw.includes("\\")) {
    throw new GitError(400, "GIT_INVALID_PATH", "Git path must be a bounded relative path")
  }
  if (raw.startsWith("/") || /^[A-Za-z]:/.test(raw)) {
    throw new GitError(400, "GIT_INVALID_PATH", "Git path must be relative")
  }
  const segments = raw.split("/")
  if (segments.some((segment) => segment === "" || segment === "." || segment === "..")) {
    throw new GitError(400, "GIT_INVALID_PATH", "Git path must not contain dot segments")
  }
  if (segments[0]?.toLowerCase() === ".git") {
    throw new GitError(403, "GIT_METADATA_DENIED", "Git metadata paths are not allowed")
  }
  return segments.join("/")
}

const validateBranch = (branch: string): string => {
  if (typeof branch !== "string" || !BRANCH_PATTERN.test(branch) || branch.includes("..") ||
    branch.startsWith("-") || branch.startsWith("+") || branch.includes("@{") || branch.endsWith("/") ||
    branch.endsWith(".lock")) {
    throw new GitError(400, "GIT_INVALID_BRANCH", "Branch name is invalid")
  }
  return branch
}

export const createWorkspaceGit = (options: WorkspaceGitOptions): WorkspaceGit => {
  const repoRoot = resolve(options.repoPath)
  if (!existsSync(repoRoot) || !lstatSync(repoRoot).isDirectory()) {
    throw new GitError(400, "GIT_REPOSITORY_UNAVAILABLE", "Git repository root does not exist")
  }
  const canonicalRoot = realpathSync(repoRoot)

  const confinePath = (raw: string): string => {
    const normalized = validateRelativePath(raw)
    const candidate = resolve(canonicalRoot, ...normalized.split("/"))
    if (!isInside(canonicalRoot, candidate)) {
      throw new GitError(400, "GIT_INVALID_PATH", "Git path escapes the repository root")
    }
    return normalized
  }

  const worktreesRootPath = (): string => {
    if (options.worktreesRoot === undefined) {
      throw new GitError(503, "GIT_WORKTREE_UNAVAILABLE", "Worktrees are not configured")
    }
    const rawRoot = resolve(options.worktreesRoot)
    if (existsSync(rawRoot)) {
      const stat = lstatSync(rawRoot)
      if (stat.isSymbolicLink() || !stat.isDirectory()) {
        throw new GitError(400, "GIT_WORKTREE_DENIED", "Worktree root must be a physical directory")
      }
      return realpathSync(rawRoot)
    }
    mkdirSync(rawRoot, { recursive: true })
    return realpathSync(rawRoot)
  }

  const worktreeEntries = async (): Promise<Array<{
    readonly path: string
    readonly branch: string | null
    readonly detached: boolean
    readonly prunable: boolean
  }>> => {
    const { stdout } = await runGit(canonicalRoot, ["worktree", "list", "--porcelain"])
    const entries: Array<{ readonly path: string; readonly branch: string | null; readonly detached: boolean; readonly prunable: boolean }> = []
    for (const block of stdout.split(/\r?\n\r?\n/)) {
      let path = ""
      let branch: string | null = null
      let detached = false
      let prunable = false
      for (const line of block.split(/\r?\n/)) {
        if (line.startsWith("worktree ")) path = line.slice("worktree ".length)
        else if (line.startsWith("branch ")) {
          const ref = line.slice("branch ".length)
          branch = ref.startsWith("refs/heads/") ? ref.slice("refs/heads/".length) : ref
        } else if (line === "detached") detached = true
        else if (line.startsWith("prunable")) prunable = true
      }
      if (path.length > 0) entries.push({ path, branch, detached, prunable })
    }
    return entries
  }

  const samePhysicalPath = (candidate: string): boolean => {
    if (existsSync(candidate)) {
      return realpathSync(candidate) === canonicalRoot
    }
    return resolve(candidate) === canonicalRoot
  }

  const publicWorktree = (entry: {
    readonly path: string
    readonly branch: string | null
    readonly detached: boolean
    readonly prunable: boolean
  }): GitWorktree => ({
    branch: entry.branch,
    current: samePhysicalPath(entry.path),
    detached: entry.detached,
    prunable: entry.prunable,
  })

  return {
    status: async () => {
      const { stdout } = await runGit(canonicalRoot, [
        "status", "--porcelain=v1", "-b", "--untracked-files=all",
      ])
      const lines = stdout.split(/\r?\n/).filter((line) => line.length > 0)
      let branch: string | null = null
      let upstream: string | null = null
      const files: Array<GitStatusFile> = []
      for (const line of lines) {
        if (line.startsWith("## ")) {
          const header = line.slice(3)
          if (header.startsWith("No commits yet on ")) {
            branch = header.slice("No commits yet on ".length).trim() || null
            continue
          }
          const noCompare = header.split("...")[0] ?? header
          const space = noCompare.indexOf(" ")
          branch = (space < 0 ? noCompare : noCompare.slice(0, space)) || null
          if (branch === "HEAD") branch = null
          if (header.includes("...")) {
            const rest = header.split("...")[1] ?? ""
            upstream = (rest.split(" ")[0] ?? "") || null
          }
          continue
        }
        if (line.length < 4) continue
        const indexStatus = line[0] ?? " "
        const worktreeStatus = line[1] ?? " "
        let path = line.slice(3)
        const renameIndex = path.indexOf(" -> ")
        if (renameIndex >= 0) path = path.slice(renameIndex + 4)
        files.push({
          path,
          indexStatus: indexStatus.trim() || " ",
          worktreeStatus: worktreeStatus.trim() || " ",
          untracked: indexStatus === "?" && worktreeStatus === "?",
        })
      }
      return { branch, upstream, clean: files.length === 0, files }
    },

    diff: async (diffOptions) => {
      const staged = diffOptions?.staged === true
      const args = ["diff", "--no-ext-diff", "--no-color", "--unified=3"]
      if (staged) args.push("--cached")
      let path: string | undefined
      if (diffOptions?.path !== undefined) {
        path = confinePath(diffOptions.path)
        args.push("--", path)
      }
      const { stdout } = await runGit(canonicalRoot, args)
      const truncated = stdout.length > MAX_DIFF_CHARS
      return {
        staged,
        ...(path !== undefined ? { path } : {}),
        diff: truncated ? stdout.slice(0, MAX_DIFF_CHARS) : stdout,
        truncated,
      }
    },

    log: async (limit = 20) => {
      if (!Number.isSafeInteger(limit) || limit < 1 || limit > MAX_LOG_LIMIT) {
        throw new GitError(400, "INVALID_REQUEST", `limit must be 1..${MAX_LOG_LIMIT}`)
      }
      try {
        const { stdout } = await runGit(canonicalRoot, [
          "log", `--max-count=${limit}`, "--pretty=format:%H%x1f%an%x1f%aI%x1f%s",
        ])
        return stdout.split(/\r?\n/).filter((line) => line.length > 0).map((line) => {
          const [hash = "", author = "", authoredAt = "", summary = ""] = line.split("\x1f")
          return { hash, author, authoredAt, summary }
        })
      } catch (error: unknown) {
        if (error instanceof GitError && error.message.includes("does not have any commits")) {
          return []
        }
        throw error
      }
    },

    branches: async () => {
      const { stdout } = await runGit(canonicalRoot, [
        "branch", "--format=%(refname:short)%1f%(HEAD)",
      ])
      return stdout.split(/\r?\n/).filter((line) => line.length > 0).map((line) => {
        const [name = "", head = ""] = line.split("\x1f")
        return { name, current: head === "*" }
      })
    },

    stage: async (paths) => {
      if (!Array.isArray(paths) || paths.length === 0 || paths.length > 200) {
        throw new GitError(400, "INVALID_REQUEST", "paths must contain 1..200 entries")
      }
      const confined = paths.map(confinePath)
      await runGit(canonicalRoot, ["add", "--", ...confined])
      return { staged: confined }
    },

    unstage: async (paths) => {
      if (!Array.isArray(paths) || paths.length === 0 || paths.length > 200) {
        throw new GitError(400, "INVALID_REQUEST", "paths must contain 1..200 entries")
      }
      const confined = paths.map(confinePath)
      await runGit(canonicalRoot, ["restore", "--staged", "--", ...confined])
      return { unstaged: confined }
    },

    commit: async (message) => {
      if (typeof message !== "string") {
        throw new GitError(400, "INVALID_REQUEST", "Commit message must be a string")
      }
      const trimmed = message.trim()
      if (trimmed.length === 0 || trimmed.length > MAX_COMMIT_MESSAGE_CHARS || trimmed.includes("\u0000")) {
        throw new GitError(400, "INVALID_REQUEST", "Commit message must be 1..4000 characters")
      }
      const { stdout, stderr } = await runGit(canonicalRoot, ["commit", "-m", trimmed])
      const { stdout: hashStdout } = await runGit(canonicalRoot, ["rev-parse", "HEAD"])
      return {
        hash: hashStdout.trim(),
        output: sanitizeOutput(`${stdout}${stderr}`),
      }
    },

    push: async (rawBranch) => {
      const branch = validateBranch(rawBranch)
      const { stdout, stderr } = await runGit(canonicalRoot, ["push", "origin", branch])
      return { branch, output: sanitizeOutput(`${stdout}${stderr}`) }
    },

    revertFile: async (rawPath) => {
      const path = confinePath(rawPath)
      await runGit(canonicalRoot, ["restore", "--source=HEAD", "--staged", "--worktree", "--", path])
      return { reverted: path }
    },

    fetch: async () => {
      const { stdout, stderr } = await runGit(canonicalRoot, ["fetch", "--prune", "origin"])
      return { output: sanitizeOutput(`${stdout}${stderr}`) }
    },

    pull: async () => {
      const { stdout, stderr } = await runGit(canonicalRoot, ["pull", "--ff-only"])
      return { output: sanitizeOutput(`${stdout}${stderr}`) }
    },

    stashList: async () => {
      const { stdout } = await runGit(canonicalRoot, ["stash", "list", "--format=%gd%x1f%gs"])
      return stdout.split(/\r?\n/).filter((line) => line.length > 0).map((line) => {
        const [ref = "", message = ""] = line.split("\x1f")
        const match = /stash@\{(\d+)\}/.exec(ref)
        return { index: match?.[1] === undefined ? NaN : Number(match[1]), message }
      }).filter((entry) => Number.isSafeInteger(entry.index))
    },

    stashPush: async (message) => {
      const args = ["stash", "push"]
      if (message !== undefined) {
        if (typeof message !== "string" || message.trim().length === 0 || message.length > 200 ||
          /[\u0000\r\n]/.test(message)) {
          throw new GitError(400, "INVALID_REQUEST", "Stash message must be a single line of 1..200 characters")
        }
        args.push("-m", message.trim())
      }
      const { stdout, stderr } = await runGit(canonicalRoot, args)
      return { output: sanitizeOutput(`${stdout}${stderr}`) }
    },

    stashApply: async (index) => {
      if (!Number.isSafeInteger(index) || index < 0 || index > 99) {
        throw new GitError(400, "INVALID_REQUEST", "Stash index must be 0..99")
      }
      const { stdout, stderr } = await runGit(canonicalRoot, ["stash", "apply", `stash@{${index}}`])
      return { output: sanitizeOutput(`${stdout}${stderr}`) }
    },

    stashDrop: async (index) => {
      if (!Number.isSafeInteger(index) || index < 0 || index > 99) {
        throw new GitError(400, "INVALID_REQUEST", "Stash index must be 0..99")
      }
      const { stdout, stderr } = await runGit(canonicalRoot, ["stash", "drop", `stash@{${index}}`])
      return { output: sanitizeOutput(`${stdout}${stderr}`) }
    },

    worktrees: async () => (await worktreeEntries()).map(publicWorktree),

    addWorktree: async (rawBranch) => {
      const branch = validateBranch(rawBranch)
      const root = worktreesRootPath()
      const entries = await worktreeEntries()
      if (entries.some((entry) => entry.branch === branch)) {
        throw new GitError(409, "GIT_WORKTREE_EXISTS", "Branch is already checked out in a worktree")
      }
      const dir = join(root, Buffer.from(branch, "utf8").toString("hex"))
      if (!isInside(root, dir)) {
        throw new GitError(400, "GIT_WORKTREE_DENIED", "Worktree path escapes the managed root")
      }
      if (existsSync(dir)) {
        throw new GitError(409, "GIT_WORKTREE_EXISTS", "Worktree directory already exists")
      }
      await runGit(canonicalRoot, ["worktree", "add", "-b", branch, dir])
      const created = (await worktreeEntries()).find((entry) => entry.branch === branch)
      if (created === undefined) {
        throw new GitError(500, "GIT_WORKTREE_FAILED", "Worktree was not registered after creation")
      }
      return publicWorktree(created)
    },

    removeWorktree: async (rawBranch) => {
      const branch = validateBranch(rawBranch)
      const root = worktreesRootPath()
      const entries = await worktreeEntries()
      const entry = entries.find((item) => item.branch === branch)
      if (entry === undefined) {
        throw new GitError(404, "GIT_WORKTREE_NOT_FOUND", "Worktree not found")
      }
      if (samePhysicalPath(entry.path)) {
        throw new GitError(409, "GIT_WORKTREE_CURRENT", "Cannot remove the current worktree")
      }
      const candidate = resolve(entry.path)
      if (!isInside(root, candidate)) {
        throw new GitError(403, "GIT_WORKTREE_DENIED", "Only managed worktrees can be removed")
      }
      await runGit(canonicalRoot, ["worktree", "remove", "--", candidate])
      return { removed: branch }
    },
  }
}
