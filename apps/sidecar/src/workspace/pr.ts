//! Approval-gated GitHub pull-request workflow built on the `gh` CLI.
//!
//! Commands use fixed argv with no shell and a minimal environment. Writes
//! require the route layer's `authorizeGit` seam before any command runs.

import { execFile } from "node:child_process"
import { existsSync, lstatSync, realpathSync } from "node:fs"
import { resolve } from "node:path"

const GH_TIMEOUT_MS = 20_000
const MAX_GH_OUTPUT_BYTES = 1024 * 1024
const MAX_TITLE_CHARS = 256
const MAX_BODY_CHARS = 20_000
const MAX_LIST_LIMIT = 50
const BRANCH_PATTERN = /^[A-Za-z0-9][A-Za-z0-9._/-]{0,199}$/
const PR_URL_PATTERN = /^https:\/\/[A-Za-z0-9.-]+\/[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+\/pull\/[0-9]+$/
const PR_FIELDS = "number,title,state,url,headRefName,baseRefName,isDraft,mergeable"

export interface PullRequestSummary {
  readonly number: number
  readonly title: string
  readonly state: string
  readonly url: string
  readonly headRefName: string
  readonly baseRefName: string
  readonly isDraft: boolean
  readonly mergeable?: string
}

export interface CreatePullRequestInput {
  readonly title: string
  readonly body?: string
  readonly base?: string
  readonly head?: string
  readonly draft?: boolean
}

export interface CreatedPullRequest {
  readonly url: string
  readonly title: string
}

export interface GhCommandResult {
  readonly stdout: string
  readonly stderr: string
}

export type GhRunner = (
  cwd: string,
  args: ReadonlyArray<string>,
) => Promise<GhCommandResult>

export interface WorkspacePrOptions {
  readonly repoPath: string
  readonly runGh?: GhRunner
}

export interface WorkspacePr {
  list(limit?: number): Promise<ReadonlyArray<PullRequestSummary>>
  current(): Promise<PullRequestSummary | null>
  create(input: CreatePullRequestInput): Promise<CreatedPullRequest>
}

export class PrError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string) {
    super(message)
    this.name = "PrError"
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

const sanitizeGhOutput = (raw: string): string => {
  return raw
    .replace(/(https?:\/\/)[^\s/@]+@/g, "$1***@")
    .replace(/(gh[pousr]_[A-Za-z0-9_]{20,}|github_pat_[A-Za-z0-9_]{20,})/g, "***")
    .slice(0, 240)
}

const defaultRunGh: GhRunner = (cwd, args) => {
  return new Promise((resolvePromise, rejectPromise) => {
    const env: Record<string, string> = {
      GH_PROMPT_DISABLED: "1",
      GH_NO_UPDATE_NOTIFIER: "1",
      GH_PAGER: "cat",
      NO_COLOR: "1",
    }
    for (const key of [
      "PATH", "Path", "HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "GH_CONFIG_DIR",
      "SystemRoot", "SYSTEMROOT", "ComSpec", "PATHEXT",
    ]) {
      const value = process.env[key]
      if (value !== undefined) env[key] = value
    }
    execFile(
      "gh",
      [...args],
      { cwd, timeout: GH_TIMEOUT_MS, maxBuffer: MAX_GH_OUTPUT_BYTES, windowsHide: true, env },
      (error, stdout, stderr) => {
        if (error === null) {
          resolvePromise({ stdout: String(stdout), stderr: String(stderr) })
          return
        }
        const failure = error as ExecFailure
        if (failure.code === "ENOENT") {
          rejectPromise(new PrError(503, "PR_UNAVAILABLE", "GitHub CLI (gh) is not installed or not on PATH"))
          return
        }
        const detail = sanitizeGhOutput(String(stderr || failure.message || "gh command failed"))
        rejectPromise(new PrError(409, "PR_COMMAND_FAILED", detail || "GitHub CLI command failed"))
      },
    )
  })
}

const hasControlCharacter = (value: string, allowWhitespace: boolean): boolean => {
  for (const character of value) {
    const code = character.codePointAt(0) ?? 0
    if (code === 9 || code === 10 || code === 13) {
      if (allowWhitespace) continue
      return true
    }
    if (code < 32 || code === 127) return true
  }
  return false
}

const validateTitle = (raw: unknown): string => {
  if (typeof raw !== "string") {
    throw new PrError(400, "PR_INVALID_REQUEST", "Pull request title must be a string")
  }
  const title = raw.trim()
  if (title.length === 0 || title.length > MAX_TITLE_CHARS || hasControlCharacter(title, false)) {
    throw new PrError(400, "PR_INVALID_REQUEST", "Pull request title must be a single bounded line")
  }
  return title
}

const validateBody = (raw: unknown): string => {
  if (raw === undefined) return ""
  if (typeof raw !== "string" || raw.length > MAX_BODY_CHARS || hasControlCharacter(raw, true)) {
    throw new PrError(400, "PR_INVALID_REQUEST", "Pull request body must be bounded text")
  }
  return raw
}

const validateBranch = (raw: unknown, field: string): string | undefined => {
  if (raw === undefined || raw === null) return undefined
  if (typeof raw !== "string" || !BRANCH_PATTERN.test(raw) || raw.includes("..") || raw.startsWith("-") ||
    raw.startsWith("+") || raw.includes("@{") || raw.endsWith("/") || raw.endsWith(".lock")) {
    throw new PrError(400, "PR_INVALID_BRANCH", `Pull request ${field} branch is invalid`)
  }
  return raw
}

const parseSummary = (raw: unknown): PullRequestSummary => {
  if (raw === null || typeof raw !== "object" || Array.isArray(raw)) {
    throw new PrError(502, "PR_RESPONSE_INVALID", "GitHub CLI returned an unexpected pull request payload")
  }
  const record = raw as Record<string, unknown>
  const number = record.number
  const title = record.title
  const state = record.state
  const url = record.url
  const headRefName = record.headRefName
  const baseRefName = record.baseRefName
  const isDraft = record.isDraft
  const mergeable = record.mergeable
  if (
    typeof number !== "number" || !Number.isSafeInteger(number) || number < 1 ||
    typeof title !== "string" || title.length === 0 || title.length > MAX_TITLE_CHARS ||
    typeof state !== "string" || state.length === 0 || state.length > 32 ||
    typeof url !== "string" || !PR_URL_PATTERN.test(url) ||
    typeof headRefName !== "string" || headRefName.length === 0 || headRefName.length > 200 ||
    typeof baseRefName !== "string" || baseRefName.length === 0 || baseRefName.length > 200 ||
    typeof isDraft !== "boolean" ||
    (mergeable !== undefined && mergeable !== null && (typeof mergeable !== "string" || mergeable.length > 32))
  ) {
    throw new PrError(502, "PR_RESPONSE_INVALID", "GitHub CLI returned an unexpected pull request payload")
  }
  return {
    number,
    title,
    state,
    url,
    headRefName,
    baseRefName,
    isDraft,
    ...(typeof mergeable === "string" ? { mergeable } : {}),
  }
}

const parseSummaryList = (stdout: string): ReadonlyArray<PullRequestSummary> => {
  let parsed: unknown
  try {
    parsed = JSON.parse(stdout)
  } catch {
    throw new PrError(502, "PR_RESPONSE_INVALID", "GitHub CLI returned invalid JSON")
  }
  if (!Array.isArray(parsed) || parsed.length > 100) {
    throw new PrError(502, "PR_RESPONSE_INVALID", "GitHub CLI returned an unexpected pull request list")
  }
  return parsed.map(parseSummary)
}

const isNoPullRequestError = (error: unknown): boolean => {
  return error instanceof PrError && error.code === "PR_COMMAND_FAILED" &&
    /no pull requests found|no pull request found|not associated with a pull request/i.test(error.message)
}

export const createWorkspacePr = (options: WorkspacePrOptions): WorkspacePr => {
  const repoRoot = resolve(options.repoPath)
  if (!existsSync(repoRoot) || !lstatSync(repoRoot).isDirectory()) {
    throw new PrError(400, "PR_REPOSITORY_UNAVAILABLE", "PR repository root does not exist")
  }
  const canonicalRoot = realpathSync(repoRoot)
  const runGh = options.runGh ?? defaultRunGh

  return {
    list: async (limit = 20) => {
      if (!Number.isSafeInteger(limit) || limit < 1 || limit > MAX_LIST_LIMIT) {
        throw new PrError(400, "PR_INVALID_REQUEST", "Pull request limit must be between 1 and 50")
      }
      const result = await runGh(canonicalRoot, ["pr", "list", "--json", PR_FIELDS, "--limit", String(limit)])
      return parseSummaryList(result.stdout)
    },
    current: async () => {
      try {
        const result = await runGh(canonicalRoot, ["pr", "view", "--json", PR_FIELDS])
        return parseSummary(JSON.parse(result.stdout))
      } catch (error: unknown) {
        if (isNoPullRequestError(error)) return null
        if (error instanceof SyntaxError) {
          throw new PrError(502, "PR_RESPONSE_INVALID", "GitHub CLI returned invalid JSON")
        }
        throw error
      }
    },
    create: async (input) => {
      const title = validateTitle(input.title)
      const body = validateBody(input.body)
      const base = validateBranch(input.base, "base")
      const head = validateBranch(input.head, "head")
      if (input.draft !== undefined && typeof input.draft !== "boolean") {
        throw new PrError(400, "PR_INVALID_REQUEST", "Pull request draft flag must be boolean")
      }
      const args: Array<string> = ["pr", "create", "--title", title, "--body", body]
      if (base !== undefined) args.push("--base", base)
      if (head !== undefined) args.push("--head", head)
      if (input.draft === true) args.push("--draft")
      const result = await runGh(canonicalRoot, args)
      const url = result.stdout
        .split(/\r?\n/)
        .map((line) => line.trim())
        .filter((line) => PR_URL_PATTERN.test(line))
        .at(-1)
      if (url === undefined) {
        throw new PrError(502, "PR_RESPONSE_INVALID", "GitHub CLI did not return a pull request URL")
      }
      return { url, title }
    },
  }
}
