//! Host terminal tab lifecycle with bounded scrollback and explicit sharing.
//!
//! The manager is backend-agnostic: a native PTY adapter supplies
//! `TerminalBackend`, while tests and future desktop integrations can use a
//! deterministic fake. Output stays private to the terminal panel until the
//! user explicitly enables sharing with the agent.

import { randomUUID } from "node:crypto"
import { existsSync, lstatSync, realpathSync } from "node:fs"
import { isAbsolute, relative, resolve, sep } from "node:path"

const DEFAULT_SCROLLBACK_BYTES = 256 * 1024
const MIN_COLS = 2
const MAX_COLS = 500
const MIN_ROWS = 1
const MAX_ROWS = 200
const MAX_INPUT_CHARS = 64_000
const MAX_TABS = 8
const ALLOWED_SHELLS = new Set(["powershell", "pwsh", "cmd", "bash", "sh", "zsh", "fish"])
const SHELL_NAME = /^[A-Za-z0-9._-]{1,32}$/
const CONFIG_KEYS = new Set(["cwd", "shell", "cols", "rows", "title"])

export interface TerminalExit {
  readonly exitCode: number | null
  readonly signal: string | null
}

export interface TerminalProcessHandle {
  write(data: string): void
  resize(cols: number, rows: number): void
  interrupt(): void
  kill(): Promise<void>
  onData(listener: (chunk: Uint8Array) => void): () => void
  onExit(listener: (exit: TerminalExit) => void): () => void
}

export interface TerminalSpawnRequest {
  readonly terminalId: string
  readonly cwd: string
  readonly shell: string
  readonly cols: number
  readonly rows: number
}

export interface TerminalBackend {
  readonly kind: string
  spawn(request: TerminalSpawnRequest): TerminalProcessHandle
}

export type TerminalStatus = "running" | "exited"

export interface TerminalSummary {
  readonly id: string
  readonly title: string
  readonly cwd: string
  readonly shell: string
  readonly cols: number
  readonly rows: number
  readonly status: TerminalStatus
  readonly exitCode: number | null
  readonly signal: string | null
  readonly startedAt: number
  readonly updatedAt: number
  readonly shared: boolean
  readonly scrollbackBytes: number
  readonly scrollbackTruncated: boolean
  readonly backend: string
}

export interface TerminalOutput extends TerminalSummary {
  readonly output: string
}

export interface TerminalManager {
  create(input: {
    readonly cwd?: string
    readonly shell?: string
    readonly cols?: number
    readonly rows?: number
    readonly title?: string
  }): TerminalSummary
  list(): ReadonlyArray<TerminalSummary>
  get(id: string): TerminalSummary | null
  output(id: string): TerminalOutput | null
  write(id: string, data: string): void
  paste(id: string, data: string): void
  resize(id: string, cols: number, rows: number): TerminalSummary
  interrupt(id: string): void
  restart(id: string): TerminalSummary
  remove(id: string): Promise<void>
  setShared(id: string, shared: boolean): TerminalSummary
  sharedOutput(): ReadonlyArray<TerminalOutput>
  close(): Promise<void>
}

export class TerminalError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string) {
    super(message)
    this.name = "TerminalError"
    this.status = status
    this.code = code
  }
}

export interface TerminalManagerOptions {
  readonly backend: TerminalBackend
  readonly workspaceRoot: string
  readonly maxScrollbackBytes?: number
  readonly maxTabs?: number
}

interface TerminalRecord {
  readonly id: string
  readonly cwd: string
  readonly shell: string
  readonly title: string
  cols: number
  rows: number
  status: TerminalStatus
  exitCode: number | null
  signal: string | null
  startedAt: number
  updatedAt: number
  shared: boolean
  generation: number
  process: TerminalProcessHandle
  detach: Array<() => void>
  scrollback: Buffer
  scrollbackTruncated: boolean
}

const isInside = (root: string, candidate: string): boolean => {
  const rel = relative(root, candidate)
  return rel.length > 0 && !rel.startsWith("..") && !rel.startsWith(sep) && !rel.startsWith("/")
}

const validateCols = (value: number): number => {
  if (!Number.isSafeInteger(value) || value < MIN_COLS || value > MAX_COLS) {
    throw new TerminalError(400, "TERMINAL_INVALID_SIZE", `cols must be ${MIN_COLS}..${MAX_COLS}`)
  }
  return value
}

const validateRows = (value: number): number => {
  if (!Number.isSafeInteger(value) || value < MIN_ROWS || value > MAX_ROWS) {
    throw new TerminalError(400, "TERMINAL_INVALID_SIZE", `rows must be ${MIN_ROWS}..${MAX_ROWS}`)
  }
  return value
}

const validateTitle = (value: string | undefined): string => {
  if (value === undefined) return "Terminal"
  if (typeof value !== "string" || value.trim().length === 0 || value.length > 80 ||
    /[\u0000-\u001f\u007f]/.test(value)) {
    throw new TerminalError(400, "TERMINAL_INVALID_TITLE", "Terminal title must be 1..80 printable characters")
  }
  return value.trim()
}

const validateShell = (value: string | undefined): string => {
  if (value === undefined) return "powershell"
  if (typeof value !== "string" || !SHELL_NAME.test(value) || !ALLOWED_SHELLS.has(value.toLowerCase())) {
    throw new TerminalError(400, "TERMINAL_INVALID_SHELL", "Unsupported terminal shell")
  }
  return value.toLowerCase()
}

export const createTerminalManager = (options: TerminalManagerOptions): TerminalManager => {
  const maxScrollback = Math.max(16, Math.trunc(options.maxScrollbackBytes ?? DEFAULT_SCROLLBACK_BYTES))
  const maxTabs = Math.max(1, Math.trunc(options.maxTabs ?? MAX_TABS))
  const root = realpathSync(resolve(options.workspaceRoot))
  if (!lstatSync(root).isDirectory()) {
    throw new Error("Terminal workspace root must be a directory")
  }
  const terminals = new Map<string, TerminalRecord>()

  const resolveCwd = (raw: string | undefined): string => {
    const candidate = raw === undefined || raw.length === 0 ? root : raw
    if (typeof candidate !== "string" || candidate.length > 1024 || candidate.includes("\u0000")) {
      throw new TerminalError(400, "TERMINAL_INVALID_CWD", "Terminal cwd is invalid")
    }
    if (isAbsolute(candidate) || /^[A-Za-z]:/.test(candidate) || candidate.includes("\\")) {
      throw new TerminalError(400, "TERMINAL_INVALID_CWD", "Terminal cwd must be relative to the workspace")
    }
    if (candidate === "." || candidate === "") return root
    const segments = candidate.split("/")
    if (segments.some((segment) => segment === "" || segment === "." || segment === "..")) {
      throw new TerminalError(400, "TERMINAL_INVALID_CWD", "Terminal cwd must not contain dot segments")
    }
    let current = root
    for (const segment of segments) {
      current = resolve(current, segment)
      if (!existsSync(current)) {
        throw new TerminalError(404, "TERMINAL_CWD_NOT_FOUND", "Terminal cwd does not exist")
      }
      const stat = lstatSync(current)
      if (stat.isSymbolicLink() || !stat.isDirectory() || !isInside(root, current)) {
        throw new TerminalError(400, "TERMINAL_INVALID_CWD", "Terminal cwd escapes the workspace")
      }
    }
    return current
  }

  const assignConfigFields = (body: Record<string, unknown>) => {
    const unknown = Object.keys(body).find((key) => !CONFIG_KEYS.has(key))
    if (unknown !== undefined) {
      throw new TerminalError(400, "INVALID_REQUEST", `Unknown field: ${unknown}`)
    }
  }

  const summary = (record: TerminalRecord): TerminalSummary => ({
    id: record.id,
    title: record.title,
    cwd: relative(root, record.cwd).replaceAll("\\", "/") || ".",
    shell: record.shell,
    cols: record.cols,
    rows: record.rows,
    status: record.status,
    exitCode: record.exitCode,
    signal: record.signal,
    startedAt: record.startedAt,
    updatedAt: record.updatedAt,
    shared: record.shared,
    scrollbackBytes: record.scrollback.byteLength,
    scrollbackTruncated: record.scrollbackTruncated,
    backend: options.backend.kind,
  })

  const outputView = (record: TerminalRecord): TerminalOutput => ({
    ...summary(record),
    output: record.scrollback.toString("utf8"),
  })

  const attach = (record: TerminalRecord, process: TerminalProcessHandle, generation: number): void => {
    const detachData = process.onData((chunk) => {
      if (record.generation !== generation) return
      if (chunk.byteLength === 0) return
      const next = record.scrollback.byteLength === 0
        ? Buffer.from(chunk)
        : Buffer.concat([record.scrollback, Buffer.from(chunk)])
      if (next.byteLength > maxScrollback) {
        record.scrollback = Buffer.from(next.subarray(next.byteLength - maxScrollback))
        record.scrollbackTruncated = true
      } else {
        record.scrollback = next
      }
      record.updatedAt = Date.now()
    })
    const detachExit = process.onExit((exit) => {
      if (record.generation !== generation) return
      record.status = "exited"
      record.exitCode = exit.exitCode
      record.signal = exit.signal
      record.updatedAt = Date.now()
    })
    record.process = process
    record.detach = [detachData, detachExit]
  }

  const requireRecord = (id: string): TerminalRecord => {
    const record = terminals.get(id)
    if (record === undefined) {
      throw new TerminalError(404, "TERMINAL_NOT_FOUND", "Terminal not found")
    }
    return record
  }

  const requireRunning = (record: TerminalRecord): void => {
    if (record.status !== "running") {
      throw new TerminalError(409, "TERMINAL_NOT_RUNNING", "Terminal process is not running")
    }
  }

  const spawnRecord = (record: TerminalRecord, generation: number): void => {
    const process = options.backend.spawn({
      terminalId: record.id,
      cwd: record.cwd,
      shell: record.shell,
      cols: record.cols,
      rows: record.rows,
    })
    attach(record, process, generation)
  }

  return {
    create: (input) => {
      if (terminals.size >= maxTabs) {
        throw new TerminalError(409, "TERMINAL_LIMIT", `At most ${maxTabs} terminals may be open`)
      }
      const body = input as Record<string, unknown>
      assignConfigFields(body)
      const cwd = resolveCwd(input.cwd)
      const shell = validateShell(input.shell)
      const cols = validateCols(input.cols ?? 80)
      const rows = validateRows(input.rows ?? 24)
      const title = validateTitle(input.title)
      const now = Date.now()
      const id = randomUUID()
      const record: TerminalRecord = {
        id,
        cwd,
        shell,
        title,
        cols,
        rows,
        status: "running",
        exitCode: null,
        signal: null,
        startedAt: now,
        updatedAt: now,
        shared: false,
        generation: 1,
        process: null as unknown as TerminalProcessHandle,
        detach: [],
        scrollback: Buffer.alloc(0),
        scrollbackTruncated: false,
      }
      terminals.set(id, record)
      try {
        spawnRecord(record, 1)
      } catch (error: unknown) {
        terminals.delete(id)
        if (error instanceof TerminalError) throw error
        throw new TerminalError(503, "TERMINAL_BACKEND_FAILED", "Unable to start terminal process")
      }
      return summary(record)
    },

    list: () => Array.from(terminals.values()).map(summary),

    get: (id) => {
      const record = terminals.get(id)
      return record === undefined ? null : summary(record)
    },

    output: (id) => {
      const record = terminals.get(id)
      return record === undefined ? null : outputView(record)
    },

    write: (id, data) => {
      const record = requireRecord(id)
      requireRunning(record)
      if (typeof data !== "string" || data.length === 0 || data.length > MAX_INPUT_CHARS || data.includes("\u0000")) {
        throw new TerminalError(400, "TERMINAL_INVALID_INPUT", "Terminal input must be bounded nonempty text")
      }
      record.process.write(data)
      record.updatedAt = Date.now()
    },

    paste: (id, data) => {
      const record = requireRecord(id)
      requireRunning(record)
      if (typeof data !== "string" || data.length === 0 || data.length > MAX_INPUT_CHARS || data.includes("\u0000")) {
        throw new TerminalError(400, "TERMINAL_INVALID_INPUT", "Terminal paste must be bounded nonempty text")
      }
      record.process.write(data.replace(/\r?\n/g, "\r"))
      record.updatedAt = Date.now()
    },

    resize: (id, cols, rows) => {
      const record = requireRecord(id)
      const nextCols = validateCols(cols)
      const nextRows = validateRows(rows)
      requireRunning(record)
      record.process.resize(nextCols, nextRows)
      record.cols = nextCols
      record.rows = nextRows
      record.updatedAt = Date.now()
      return summary(record)
    },

    interrupt: (id) => {
      const record = requireRecord(id)
      requireRunning(record)
      record.process.interrupt()
      record.updatedAt = Date.now()
    },

    restart: (id) => {
      const record = requireRecord(id)
      const previous = record.process
      for (const detach of record.detach) detach()
      record.detach = []
      record.generation += 1
      record.status = "running"
      record.exitCode = null
      record.signal = null
      record.startedAt = Date.now()
      record.updatedAt = record.startedAt
      record.scrollback = Buffer.alloc(0)
      record.scrollbackTruncated = false
      void previous.kill()
      try {
        spawnRecord(record, record.generation)
      } catch (error: unknown) {
        record.status = "exited"
        record.exitCode = null
        if (error instanceof TerminalError) throw error
        throw new TerminalError(503, "TERMINAL_BACKEND_FAILED", "Unable to restart terminal process")
      }
      return summary(record)
    },

    remove: async (id) => {
      const record = requireRecord(id)
      for (const detach of record.detach) detach()
      record.detach = []
      terminals.delete(id)
      try {
        await record.process.kill()
      } catch (error: unknown) {
        if (!(error instanceof Error)) throw error
      }
    },

    setShared: (id, shared) => {
      const record = requireRecord(id)
      if (typeof shared !== "boolean") {
        throw new TerminalError(400, "INVALID_REQUEST", "shared must be a boolean")
      }
      record.shared = shared
      record.updatedAt = Date.now()
      return summary(record)
    },

    sharedOutput: () => Array.from(terminals.values())
      .filter((record) => record.shared)
      .map(outputView),

    close: async () => {
      const records = Array.from(terminals.values())
      terminals.clear()
      await Promise.allSettled(records.map(async (record) => {
        for (const detach of record.detach) detach()
        record.detach = []
        await record.process.kill()
      }))
    },
  }
}
