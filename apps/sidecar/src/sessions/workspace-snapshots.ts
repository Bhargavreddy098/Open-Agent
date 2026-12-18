import { createHash, randomUUID } from "node:crypto"
import { promises as fs } from "node:fs"
import path from "node:path"
import type { LifecycleStore, WorkspaceSnapshotFile, WorkspaceSnapshotRecord } from "./store.ts"

export const WORKSPACE_SNAPSHOT_LIMITS = {
  maxEntries: 20_000,
  maxBytes: 64 * 1024 * 1024,
  maxDepth: 32,
} as const

export interface WorkspaceSnapshotCaptureInput {
  readonly sessionId: string
  readonly runId: string
  readonly phase: "before" | "after" | "recovery"
  readonly workspaceDir: string
}

export interface WorkspaceRewindFile {
  readonly path: string
  readonly action: "write" | "remove" | "none"
  readonly conflict: boolean
}

export interface WorkspaceRewindPreview {
  readonly runId: string
  readonly beforeSnapshotId: string
  readonly afterSnapshotId: string
  readonly conflict: boolean
  readonly files: ReadonlyArray<WorkspaceRewindFile>
}

export interface WorkspaceRewindResult {
  readonly runId: string
  readonly recoverySnapshotId: string
  readonly conflictResolved: boolean
  readonly changes: ReadonlyArray<WorkspaceRewindFile>
}

export class WorkspaceRewindConflict extends Error {
  readonly files: ReadonlyArray<WorkspaceRewindFile>

  constructor(files: ReadonlyArray<WorkspaceRewindFile>) {
    super("Rewind conflicts with workspace changes")
    this.name = "WorkspaceRewindConflict"
    this.files = files
  }
}

const sha256Of = (data: Uint8Array): string => createHash("sha256").update(data).digest("hex")

const assertSafeRelativePath = (relativePath: string): ReadonlyArray<string> => {
  if (relativePath.length === 0 || relativePath.includes("\\") || relativePath.includes("\0") ||
    relativePath.startsWith("/")) {
    throw new Error(`Unsupported workspace path: ${JSON.stringify(relativePath)}`)
  }
  const segments = relativePath.split("/")
  for (const segment of segments) {
    if (segment.length === 0 || segment === "." || segment === "..") {
      throw new Error(`Unsafe workspace path: ${JSON.stringify(relativePath)}`)
    }
  }
  return segments
}

const lstatOrUndefined = async (target: string) => {
  try {
    return await fs.lstat(target)
  } catch (error: unknown) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") return undefined
    throw error
  }
}

const collectTree = async (rootDir: string): Promise<ReadonlyArray<WorkspaceSnapshotFile>> => {
  const rootStat = await fs.lstat(rootDir)
  if (rootStat.isSymbolicLink() || !rootStat.isDirectory()) {
    throw new Error("Workspace is not a physical directory")
  }
  const files: WorkspaceSnapshotFile[] = []
  let entries = 0
  let bytes = 0
  const walk = async (directory: string, relativeDirectory: string, depth: number): Promise<void> => {
    if (depth > WORKSPACE_SNAPSHOT_LIMITS.maxDepth) throw new Error("Workspace exceeds the maximum depth")
    const children = await fs.readdir(directory)
    children.sort()
    for (const name of children) {
      if (name === ".git") continue
      entries += 1
      if (entries > WORKSPACE_SNAPSHOT_LIMITS.maxEntries) throw new Error("Workspace exceeds the entry limit")
      const fullPath = path.join(directory, name)
      const relativePath = relativeDirectory.length === 0 ? name : `${relativeDirectory}/${name}`
      const stat = await fs.lstat(fullPath)
      if (stat.isSymbolicLink()) throw new Error(`Workspace contains a symbolic link: ${relativePath}`)
      if (stat.isDirectory()) {
        await walk(fullPath, relativePath, depth + 1)
        continue
      }
      if (!stat.isFile()) throw new Error(`Workspace contains an unsupported entry: ${relativePath}`)
      bytes += stat.size
      if (bytes > WORKSPACE_SNAPSHOT_LIMITS.maxBytes) throw new Error("Workspace exceeds the byte limit")
      const content = await fs.readFile(fullPath)
      files.push({ path: relativePath, sha256: sha256Of(content), size: content.length })
    }
  }
  await walk(rootDir, "", 0)
  return files
}

const snapshotDigest = (files: ReadonlyArray<WorkspaceSnapshotFile>): string =>
  sha256Of(Buffer.from(JSON.stringify(files.map((file) => [file.path, file.sha256, file.size])), "utf8"))

const currentFileSha = async (workspaceDir: string, relativePath: string): Promise<string | null> => {
  const segments = assertSafeRelativePath(relativePath)
  let current = workspaceDir
  for (const segment of segments.slice(0, -1)) {
    current = path.join(current, segment)
    const stat = await lstatOrUndefined(current)
    if (stat === undefined) return null
    if (stat.isSymbolicLink() || !stat.isDirectory()) {
      throw new WorkspaceRewindConflict([{ path: relativePath, action: "write", conflict: true }])
    }
  }
  const target = path.join(current, segments[segments.length - 1] as string)
  const stat = await lstatOrUndefined(target)
  if (stat === undefined) return null
  if (stat.isSymbolicLink() || !stat.isFile()) {
    throw new WorkspaceRewindConflict([{ path: relativePath, action: "write", conflict: true }])
  }
  return sha256Of(await fs.readFile(target))
}

export const createWorkspaceSnapshotStore = (options: {
  readonly store: LifecycleStore
  readonly rootDir: string
}) => {
  const snapshotFilesDir = (snapshotId: string): string => path.join(options.rootDir, snapshotId, "files")

  const copyWorkspace = async (
    workspaceDir: string,
    destination: string,
  ): Promise<ReadonlyArray<WorkspaceSnapshotFile>> => {
    const files = await collectTree(workspaceDir)
    await fs.mkdir(destination, { recursive: true, mode: 0o700 })
    for (const file of files) {
      const segments = assertSafeRelativePath(file.path)
      const target = path.join(destination, ...segments)
      await fs.mkdir(path.dirname(target), { recursive: true, mode: 0o700 })
      const content = await fs.readFile(path.join(workspaceDir, ...segments))
      if (sha256Of(content) !== file.sha256) {
        throw new Error(`Workspace file changed while being captured: ${file.path}`)
      }
      await fs.writeFile(target, content, { mode: 0o600 })
    }
    return files
  }

  const capture = async (input: WorkspaceSnapshotCaptureInput): Promise<WorkspaceSnapshotRecord> => {
    await fs.mkdir(options.rootDir, { recursive: true, mode: 0o700 })
    const temporaryId = randomUUID()
    const temporaryDir = path.join(options.rootDir, temporaryId, "files")
    try {
      const files = await copyWorkspace(input.workspaceDir, temporaryDir)
      const record = options.store.saveWorkspaceSnapshot({
        sessionId: input.sessionId,
        runId: input.runId,
        phase: input.phase,
        digest: snapshotDigest(files),
        files,
      })
      await fs.rename(path.join(options.rootDir, temporaryId), path.join(options.rootDir, record.id))
      return record
    } catch (error) {
      await fs.rm(path.join(options.rootDir, temporaryId), { recursive: true, force: true })
      throw error
    }
  }

  const pair = (sessionId: string) => options.store.workspaceSnapshotPair(sessionId)

  const previewRewind = async (sessionId: string, workspaceDir: string): Promise<WorkspaceRewindPreview | null> => {
    const snapshots = pair(sessionId)
    if (!snapshots) return null
    const beforeByPath = new Map(snapshots.before.files.map((file) => [file.path, file]))
    const afterByPath = new Map(snapshots.after.files.map((file) => [file.path, file]))
    const paths = Array.from(new Set([...beforeByPath.keys(), ...afterByPath.keys()])).sort()
    const files: WorkspaceRewindFile[] = []
    for (const relativePath of paths) {
      const before = beforeByPath.get(relativePath)
      const after = afterByPath.get(relativePath)
      const beforeSha = before?.sha256 ?? null
      const afterSha = after?.sha256 ?? null
      if (beforeSha === afterSha) continue
      const currentSha = await currentFileSha(workspaceDir, relativePath)
      const targetAction: "write" | "remove" = before === undefined ? "remove" : "write"
      if (currentSha === afterSha) {
        files.push({ path: relativePath, action: targetAction, conflict: false })
      } else if (currentSha === beforeSha) {
        files.push({ path: relativePath, action: "none", conflict: false })
      } else {
        files.push({ path: relativePath, action: targetAction, conflict: true })
      }
    }
    return {
      runId: snapshots.after.runId,
      beforeSnapshotId: snapshots.before.id,
      afterSnapshotId: snapshots.after.id,
      conflict: files.some((file) => file.conflict),
      files,
    }
  }

  const applyFile = async (
    workspaceDir: string,
    snapshot: WorkspaceSnapshotRecord,
    relativePath: string,
    action: "write" | "remove",
  ): Promise<void> => {
    const segments = assertSafeRelativePath(relativePath)
    let current = workspaceDir
    for (const segment of segments.slice(0, -1)) {
      current = path.join(current, segment)
      const stat = await lstatOrUndefined(current)
      if (stat === undefined) {
        await fs.mkdir(current, { mode: 0o755 })
        continue
      }
      if (stat.isSymbolicLink() || !stat.isDirectory()) {
        throw new Error(`Workspace path component is not a physical directory: ${segments.join("/")}`)
      }
    }
    const target = path.join(current, segments[segments.length - 1] as string)
    if (action === "remove") {
      const stat = await lstatOrUndefined(target)
      if (stat === undefined) return
      if (stat.isSymbolicLink() || !stat.isFile()) {
        throw new Error(`Workspace entry is not a physical file: ${relativePath}`)
      }
      await fs.unlink(target)
      return
    }
    const entry = snapshot.files.find((file) => file.path === relativePath)
    if (!entry) throw new Error(`Snapshot is missing file entry: ${relativePath}`)
    const source = path.join(snapshotFilesDir(snapshot.id), ...segments)
    const content = await fs.readFile(source)
    if (sha256Of(content) !== entry.sha256) {
      throw new Error(`Snapshot file failed integrity check: ${relativePath}`)
    }
    const temporary = `${target}.openagent-rewind-${randomUUID()}`
    await fs.writeFile(temporary, content, { mode: 0o600 })
    await fs.rename(temporary, target)
  }

  const rewind = async (
    sessionId: string,
    workspaceDir: string,
    confirm = false,
  ): Promise<WorkspaceRewindResult> => {
    const preview = await previewRewind(sessionId, workspaceDir)
    if (!preview) throw new Error("No workspace snapshots found")
    if (preview.conflict && !confirm) {
      throw new WorkspaceRewindConflict(preview.files.filter((file) => file.conflict))
    }
    const beforeSnapshot = options.store.workspaceSnapshot(preview.beforeSnapshotId)
    if (!beforeSnapshot) throw new Error("Workspace snapshot not found")
    const recovery = await capture({ sessionId, runId: "rewind", phase: "recovery", workspaceDir })
    const changes: WorkspaceRewindFile[] = []
    for (const file of preview.files) {
      if (file.action !== "none") {
        await applyFile(workspaceDir, beforeSnapshot, file.path, file.action)
      }
      changes.push(file)
    }
    return {
      runId: preview.runId,
      recoverySnapshotId: recovery.id,
      conflictResolved: preview.conflict,
      changes,
    }
  }

  return { capture, previewRewind, rewind }
}

export type WorkspaceSnapshotStore = ReturnType<typeof createWorkspaceSnapshotStore>
