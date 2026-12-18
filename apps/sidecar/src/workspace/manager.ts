//! Workspace manager: recent folders, trust, project groups, active locks and
//! bounded storage statistics. Absolute host paths never leave the service
//! except in the explicit open request; responses carry the canonical path
//! chosen by the user.

import { existsSync, lstatSync, readdirSync, realpathSync } from "node:fs"
import { basename, join, resolve } from "node:path"
import type {
  LifecycleStore,
  ProjectScriptRecord,
  WorkspaceGroupRecord,
  WorkspaceRecord,
} from "../sessions/store.ts"

const MAX_PATH_CHARS = 1024
const MAX_NAME_CHARS = 80
const MAX_OWNER_CHARS = 128
const OWNER_PATTERN = /^[A-Za-z0-9._-]{1,128}$/
const MAX_STATS_ENTRIES = 20_000
const MAX_STATS_DEPTH = 8
const MAX_SCRIPT_OUTPUT_CHARS = 64_000
const STATS_AREAS = ["lifecycle", "skills", "workspace-snapshots"] as const

export interface WorkspaceLock {
  readonly workspaceId: string
  readonly ownerId: string
  readonly acquiredAt: number
}

export interface WorkspaceStorageArea {
  readonly area: string
  readonly bytes: number
  readonly files: number
}

export interface WorkspaceStorageStats {
  readonly totalBytes: number
  readonly totalFiles: number
  readonly areas: ReadonlyArray<WorkspaceStorageArea>
}

export interface WorkspaceScriptApprovalRequest {
  readonly workspace: WorkspaceRecord
  readonly script: ProjectScriptRecord
}

export interface WorkspaceScriptRunResult {
  readonly runId: string
  readonly name: string
  readonly command: string
  readonly stdout: string
  readonly stderr: string
  readonly exitCode: number | null
  readonly truncated: boolean
  readonly timedOut: boolean
}

export interface WorkspaceScriptRunContext {
  readonly workspace: WorkspaceRecord
  readonly script: ProjectScriptRecord
}

export type WorkspaceScriptRunner = (context: WorkspaceScriptRunContext) => Promise<WorkspaceScriptRunResult>
export type WorkspaceScriptAuthorizer = (request: WorkspaceScriptApprovalRequest) => boolean | Promise<boolean>

export interface WorkspaceManager {
  openFolder(path: string): WorkspaceRecord
  recent(limit?: number): ReadonlyArray<WorkspaceRecord>
  setTrust(id: string, trusted: boolean): WorkspaceRecord
  setPinned(id: string, pinned: boolean): WorkspaceRecord
  removeRecent(id: string): void
  lock(id: string, ownerId: string): WorkspaceLock
  release(id: string, ownerId: string): boolean
  locks(): ReadonlyArray<WorkspaceLock>
  groups(): ReadonlyArray<WorkspaceGroupRecord>
  createGroup(name: string): WorkspaceGroupRecord
  deleteGroup(id: string): void
  addGroupMember(groupId: string, workspaceId: string): boolean
  removeGroupMember(groupId: string, workspaceId: string): boolean
  storageStats(): WorkspaceStorageStats
  projectScripts(workspaceId: string): ReadonlyArray<ProjectScriptRecord>
  saveProjectScripts(workspaceId: string, scripts: unknown): ReadonlyArray<ProjectScriptRecord>
  runProjectScript(workspaceId: string, name: string): Promise<WorkspaceScriptRunResult>
}

export class WorkspaceError extends Error {
  readonly status: number
  readonly code: string

  constructor(status: number, code: string, message: string) {
    super(message)
    this.name = "WorkspaceError"
    this.status = status
    this.code = code
  }
}

export interface WorkspaceManagerOptions {
  readonly store: LifecycleStore
  readonly dataDir: string
  readonly runScript?: WorkspaceScriptRunner
  readonly authorizeScript?: WorkspaceScriptAuthorizer
}

const validateScripts = (raw: unknown): ReadonlyArray<ProjectScriptRecord> => {
  if (!Array.isArray(raw) || raw.length > 30) {
    throw new WorkspaceError(400, "INVALID_REQUEST", "Save up to 30 scripts")
  }
  const scripts: Array<ProjectScriptRecord> = []
  for (const item of raw) {
    if (typeof item !== "object" || item === null || Array.isArray(item)) {
      throw new WorkspaceError(400, "INVALID_REQUEST", "Invalid script")
    }
    const record = item as Record<string, unknown>
    if (Object.keys(record).some((key) => key !== "name" && key !== "command" && key !== "setup")) {
      throw new WorkspaceError(400, "INVALID_REQUEST", "Invalid script field")
    }
    if (typeof record.name !== "string" || typeof record.command !== "string") {
      throw new WorkspaceError(400, "INVALID_REQUEST", "Each script needs a name and command")
    }
    const name = record.name.trim()
    const command = record.command.trim()
    const setup = record.setup ?? false
    if (typeof setup !== "boolean") {
      throw new WorkspaceError(400, "INVALID_REQUEST", "Script setup must be a boolean")
    }
    if (name.length === 0 || name.length > 60 || /[\u0000-\u001f\u007f]/.test(name)) {
      throw new WorkspaceError(400, "INVALID_REQUEST", "Script name must be 1..60 printable characters")
    }
    if (command.length === 0 || command.length > 4000 || /[\u0000\r\n]/.test(command)) {
      throw new WorkspaceError(400, "INVALID_REQUEST", "Script command must be one line of 1..4000 characters")
    }
    if (scripts.some((script) => script.name === name)) {
      throw new WorkspaceError(400, "INVALID_REQUEST", "Script names must be unique within a workspace")
    }
    scripts.push({ name, command, setup })
  }
  return scripts
}

const validateName = (raw: unknown, code: string): string => {
  if (typeof raw !== "string") {
    throw new WorkspaceError(400, code, "Name must be a string")
  }
  const value = raw.trim()
  if (value.length === 0 || value.length > MAX_NAME_CHARS || /[\u0000-\u001f\u007f]/.test(value)) {
    throw new WorkspaceError(400, code, "Name must be 1..80 printable characters")
  }
  return value
}

const validateBoolean = (value: unknown): boolean => {
  if (typeof value !== "boolean") {
    throw new WorkspaceError(400, "INVALID_REQUEST", "Expected a boolean")
  }
  return value
}

const scanDirectory = (root: string, entriesLeft: { count: number }, depth = 0): { bytes: number; files: number } => {
  if (depth > MAX_STATS_DEPTH || entriesLeft.count <= 0 || !existsSync(root)) {
    return { bytes: 0, files: 0 }
  }
  let bytes = 0
  let files = 0
  const stat = lstatSync(root)
  if (stat.isSymbolicLink()) return { bytes: 0, files: 0 }
  if (stat.isFile()) {
    entriesLeft.count -= 1
    return { bytes: stat.size, files: 1 }
  }
  if (!stat.isDirectory()) return { bytes: 0, files: 0 }
  for (const entry of readdirSync(root, { withFileTypes: true })) {
    if (entriesLeft.count <= 0) break
    if (entry.isSymbolicLink()) continue
    const child = scanDirectory(join(root, entry.name), entriesLeft, depth + 1)
    bytes += child.bytes
    files += child.files
  }
  return { bytes, files }
}

export const createWorkspaceManager = (options: WorkspaceManagerOptions): WorkspaceManager => {
  const dataDir = resolve(options.dataDir)
  const locksById = new Map<string, WorkspaceLock>()

  const requireWorkspace = (id: string): WorkspaceRecord => {
    const workspace = options.store.workspaceById(id)
    if (workspace === null) {
      throw new WorkspaceError(404, "WORKSPACE_NOT_FOUND", "Workspace not found")
    }
    return workspace
  }

  return {
    openFolder: (rawPath) => {
      if (typeof rawPath !== "string" || rawPath.length === 0 || rawPath.length > MAX_PATH_CHARS ||
        rawPath.includes("\u0000")) {
        throw new WorkspaceError(400, "WORKSPACE_INVALID_PATH", "Workspace path is invalid")
      }
      const absolute = rawPath.trim()
      if (!/^[A-Za-z]:[\\/]/.test(absolute) && !absolute.startsWith("/")) {
        throw new WorkspaceError(400, "WORKSPACE_INVALID_PATH", "Workspace path must be absolute")
      }
      if (!existsSync(absolute)) {
        throw new WorkspaceError(404, "WORKSPACE_NOT_FOUND", "Folder does not exist")
      }
      const stat = lstatSync(absolute)
      if (stat.isSymbolicLink() || !stat.isDirectory()) {
        throw new WorkspaceError(400, "WORKSPACE_INVALID_PATH", "Workspace path must be a physical directory")
      }
      const canonical = realpathSync(absolute)
      if (!lstatSync(canonical).isDirectory()) {
        throw new WorkspaceError(400, "WORKSPACE_INVALID_PATH", "Workspace path must be a directory")
      }
      const name = basename(canonical) || canonical
      return options.store.upsertWorkspace(canonical, name)
    },

    recent: (limit = 20) => options.store.recentWorkspaces(limit),

    setTrust: (id, trusted) => {
      requireWorkspace(id)
      const updated = options.store.updateWorkspace(id, { trusted: validateBoolean(trusted) })
      if (updated === null) throw new WorkspaceError(404, "WORKSPACE_NOT_FOUND", "Workspace not found")
      return updated
    },

    setPinned: (id, pinned) => {
      requireWorkspace(id)
      const updated = options.store.updateWorkspace(id, { pinned: validateBoolean(pinned) })
      if (updated === null) throw new WorkspaceError(404, "WORKSPACE_NOT_FOUND", "Workspace not found")
      return updated
    },

    removeRecent: (id) => {
      requireWorkspace(id)
      if (locksById.has(id)) {
        throw new WorkspaceError(409, "WORKSPACE_IN_USE", "Workspace is active and cannot be removed")
      }
      options.store.removeWorkspace(id)
    },

    lock: (id, ownerId) => {
      requireWorkspace(id)
      if (typeof ownerId !== "string" || !OWNER_PATTERN.test(ownerId) || ownerId.length > MAX_OWNER_CHARS) {
        throw new WorkspaceError(400, "INVALID_REQUEST", "ownerId must be 1..128 identifier characters")
      }
      const existing = locksById.get(id)
      if (existing !== undefined) {
        if (existing.ownerId !== ownerId) {
          throw new WorkspaceError(409, "WORKSPACE_IN_USE", "Workspace is active in another window")
        }
        return existing
      }
      const lock: WorkspaceLock = { workspaceId: id, ownerId, acquiredAt: Date.now() }
      locksById.set(id, lock)
      return lock
    },

    release: (id, ownerId) => {
      requireWorkspace(id)
      const existing = locksById.get(id)
      if (existing === undefined) return false
      if (existing.ownerId !== ownerId) {
        throw new WorkspaceError(409, "WORKSPACE_LOCK_OWNER", "Workspace lock belongs to another owner")
      }
      locksById.delete(id)
      return true
    },

    locks: () => Array.from(locksById.values()),

    groups: () => options.store.workspaceGroups(),

    createGroup: (name) => {
      const validName = validateName(name, "INVALID_REQUEST")
      try {
        return options.store.createWorkspaceGroup(validName)
      } catch (error: unknown) {
        if (error instanceof Error && error.message.includes("already exists")) {
          throw new WorkspaceError(409, "WORKSPACE_GROUP_EXISTS", "Workspace group already exists")
        }
        throw error
      }
    },

    deleteGroup: (id) => {
      if (!options.store.deleteWorkspaceGroup(id)) {
        throw new WorkspaceError(404, "WORKSPACE_GROUP_NOT_FOUND", "Workspace group not found")
      }
    },

    addGroupMember: (groupId, workspaceId) => {
      try {
        return options.store.addWorkspaceGroupMember(groupId, workspaceId)
      } catch (error: unknown) {
        if (error instanceof Error && error.message === "Workspace not found") {
          throw new WorkspaceError(404, "WORKSPACE_NOT_FOUND", "Workspace not found")
        }
        if (error instanceof Error && error.message === "Workspace group not found") {
          throw new WorkspaceError(404, "WORKSPACE_GROUP_NOT_FOUND", "Workspace group not found")
        }
        throw error
      }
    },

    removeGroupMember: (groupId, workspaceId) => options.store.removeWorkspaceGroupMember(groupId, workspaceId),

    projectScripts: (workspaceId) => {
      requireWorkspace(workspaceId)
      return options.store.projectScripts(workspaceId)
    },

    saveProjectScripts: (workspaceId, scripts) => {
      requireWorkspace(workspaceId)
      const clean = validateScripts(scripts)
      options.store.replaceProjectScripts(workspaceId, clean)
      return clean
    },

    runProjectScript: async (workspaceId, name) => {
      const workspace = requireWorkspace(workspaceId)
      if (typeof name !== "string" || name.trim().length === 0 || name.trim().length > 60) {
        throw new WorkspaceError(400, "INVALID_REQUEST", "Script name must be 1..60 characters")
      }
      const script = options.store.projectScripts(workspaceId).find((item) => item.name === name.trim())
      if (script === undefined) {
        throw new WorkspaceError(404, "SCRIPT_NOT_FOUND", "Project script not found")
      }
      const runner = options.runScript
      if (runner === undefined) {
        throw new WorkspaceError(503, "SCRIPT_RUNNER_UNAVAILABLE", "No script runner is configured")
      }
      const authorizer = options.authorizeScript
      let approved = false
      if (authorizer !== undefined) {
        try {
          approved = await authorizer({ workspace, script })
        } catch (error: unknown) {
          throw new WorkspaceError(403, "SCRIPT_APPROVAL_REQUIRED", "Script approval check failed")
        }
      }
      if (!approved) {
        throw new WorkspaceError(403, "SCRIPT_APPROVAL_REQUIRED", "Script execution requires approval")
      }
      try {
        const result = await runner({ workspace, script })
        return {
          runId: String(result.runId).slice(0, 128),
          name: script.name,
          command: script.command,
          stdout: String(result.stdout).slice(0, MAX_SCRIPT_OUTPUT_CHARS),
          stderr: String(result.stderr).slice(0, MAX_SCRIPT_OUTPUT_CHARS),
          exitCode: result.exitCode === null || !Number.isSafeInteger(result.exitCode) ? null : result.exitCode,
          truncated: result.truncated || result.stdout.length > MAX_SCRIPT_OUTPUT_CHARS ||
            result.stderr.length > MAX_SCRIPT_OUTPUT_CHARS,
          timedOut: result.timedOut,
        }
      } catch (error: unknown) {
        if (error instanceof WorkspaceError) throw error
        throw new WorkspaceError(500, "SCRIPT_RUN_FAILED", "Script runner failed")
      }
    },

    storageStats: () => {
      const entriesLeft = { count: MAX_STATS_ENTRIES }
      const areas: Array<WorkspaceStorageArea> = []
      let totalBytes = 0
      let totalFiles = 0
      for (const area of STATS_AREAS) {
        const scanned = scanDirectory(join(dataDir, area), entriesLeft)
        areas.push({ area, bytes: scanned.bytes, files: scanned.files })
        totalBytes += scanned.bytes
        totalFiles += scanned.files
      }
      return { totalBytes, totalFiles, areas }
    },
  }
}
