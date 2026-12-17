import { createHash, randomUUID } from "node:crypto"
import { promises as fs } from "node:fs"
import path from "node:path"
import {
  SandboxError,
  SandboxErrorCode,
  type ApprovedWorkspaceApply,
  type WorkspaceDiff,
  type WorkspaceFileChange,
} from "./backend.ts"

export interface WorkspaceCopyLimits {
  readonly maxEntries: number
  readonly maxBytes: number
}

interface TreeFile {
  readonly size: number
  readonly sha256: string
}

const CONTEXT = "WorkspaceWorkingCopy"
const MAX_DEPTH = 32

const policyError = (message: string): SandboxError =>
  new SandboxError(SandboxErrorCode.PolicyViolation, message, CONTEXT)

const conflictError = (message: string): SandboxError =>
  new SandboxError(SandboxErrorCode.PolicyViolation, `Workspace apply conflict: ${message}`, CONTEXT)

const sha256Of = (data: Uint8Array): string => createHash("sha256").update(data).digest("hex")

const assertSafeEntryName = (name: string): void => {
  if (name.length === 0 || name === "." || name === ".." || name.includes("/") || name.includes("\\") ||
    name.includes("\0")) {
    throw policyError(`Working copy contains an unsupported entry name: ${JSON.stringify(name)}`)
  }
}

const readRegularFile = async (fullPath: string): Promise<Buffer> => {
  const before = await fs.lstat(fullPath)
  if (before.isSymbolicLink() || !before.isFile()) {
    throw policyError(`Working copy entry is not a physical file: ${fullPath}`)
  }
  const content = await fs.readFile(fullPath)
  const after = await fs.lstat(fullPath)
  if (after.isSymbolicLink() || !after.isFile() || after.size !== before.size ||
    content.length !== before.size) {
    throw policyError(`Working copy entry changed while being inspected: ${fullPath}`)
  }
  return content
}

const collectTree = async (
  rootDir: string,
  limits: WorkspaceCopyLimits,
): Promise<Map<string, TreeFile>> => {
  const files = new Map<string, TreeFile>()
  let entries = 0
  let bytes = 0

  const walk = async (directory: string, relativeDirectory: string, depth: number): Promise<void> => {
    if (depth > MAX_DEPTH) {
      throw policyError("Working copy exceeds the maximum depth")
    }
    const children = await fs.readdir(directory)
    children.sort()
    for (const name of children) {
      assertSafeEntryName(name)
      entries += 1
      if (entries > limits.maxEntries) {
        throw policyError("Working copy exceeds the entry limit")
      }
      const fullPath = path.join(directory, name)
      const relativePath = relativeDirectory.length === 0 ? name : `${relativeDirectory}/${name}`
      const stat = await fs.lstat(fullPath)
      if (stat.isSymbolicLink()) {
        throw policyError(`Working copy contains a symbolic link or reparse point: ${relativePath}`)
      }
      if (stat.isDirectory()) {
        await walk(fullPath, relativePath, depth + 1)
        continue
      }
      if (!stat.isFile()) {
        throw policyError(`Working copy contains an unsupported entry type: ${relativePath}`)
      }
      bytes += stat.size
      if (bytes > limits.maxBytes) {
        throw policyError("Working copy exceeds the byte limit")
      }
      const content = await readRegularFile(fullPath)
      files.set(relativePath, { size: content.length, sha256: sha256Of(content) })
    }
  }

  const rootStat = await fs.lstat(rootDir)
  if (rootStat.isSymbolicLink() || !rootStat.isDirectory()) {
    throw policyError(`Workspace directory is not a physical directory: ${rootDir}`)
  }
  await walk(rootDir, "", 0)
  return files
}

const diffDigestOf = (files: ReadonlyArray<WorkspaceFileChange>): string => {
  const canonical = JSON.stringify({
    version: 1,
    files: files.map((entry) => [entry.path, entry.kind, entry.size, entry.sha256]),
  })
  return `sha256:${sha256Of(Buffer.from(canonical, "utf8"))}`
}

export const computeWorkspaceDiff = async (options: {
  readonly runId: string
  readonly baselineDir: string
  readonly workingDir: string
  readonly limits: WorkspaceCopyLimits
}): Promise<WorkspaceDiff> => {
  const baseline = await collectTree(options.baselineDir, options.limits)
  const working = await collectTree(options.workingDir, options.limits)
  const paths = Array.from(new Set([...baseline.keys(), ...working.keys()])).sort()
  const files: Array<WorkspaceFileChange> = []
  for (const relativePath of paths) {
    const before = baseline.get(relativePath)
    const after = working.get(relativePath)
    if (before === undefined && after !== undefined) {
      files.push({ path: relativePath, kind: "added", size: after.size, sha256: after.sha256 })
    } else if (before !== undefined && after === undefined) {
      files.push({ path: relativePath, kind: "deleted", size: before.size, sha256: before.sha256 })
    } else if (before !== undefined && after !== undefined && before.sha256 !== after.sha256) {
      files.push({ path: relativePath, kind: "modified", size: after.size, sha256: after.sha256 })
    }
  }
  return {
    runId: options.runId,
    digest: diffDigestOf(files),
    files,
  }
}

const normalizeForContainment = (resolvedPath: string): string => {
  const resolved = path.resolve(resolvedPath)
  return process.platform === "win32" ? resolved.toLowerCase() : resolved
}

const isContained = (root: string, target: string): boolean => {
  const relative = path.relative(normalizeForContainment(root), normalizeForContainment(target))
  return relative === "" || (!relative.startsWith("..") && !path.isAbsolute(relative))
}

const parseRelativeSegments = (relativePath: string): ReadonlyArray<string> => {
  if (relativePath.length === 0 || relativePath.includes("\\") || relativePath.includes("\0") ||
    relativePath.startsWith("/")) {
    throw conflictError(`unsupported change path: ${JSON.stringify(relativePath)}`)
  }
  const segments = relativePath.split("/")
  for (const segment of segments) {
    if (segment.length === 0 || segment === "." || segment === "..") {
      throw conflictError(`unsafe change path: ${JSON.stringify(relativePath)}`)
    }
  }
  return segments
}

const lstatOrUndefined = async (target: string): Promise<Awaited<ReturnType<typeof fs.lstat>> | undefined> => {
  try {
    return await fs.lstat(target)
  } catch (error: unknown) {
    if ((error as NodeJS.ErrnoException).code === "ENOENT") {
      return undefined
    }
    throw error
  }
}

const assertPhysicalDirectories = async (
  hostRoot: string,
  segments: ReadonlyArray<string>,
): Promise<void> => {
  let current = hostRoot
  for (const segment of segments) {
    current = path.join(current, segment)
    const stat = await lstatOrUndefined(current)
    if (stat === undefined) {
      return
    }
    if (stat.isSymbolicLink() || !stat.isDirectory()) {
      throw conflictError(`host path component is not a physical directory: ${segments.join("/")}`)
    }
  }
}

const ensurePhysicalParent = async (hostRoot: string, segments: ReadonlyArray<string>): Promise<void> => {
  let current = hostRoot
  for (const segment of segments) {
    current = path.join(current, segment)
    let stat = await lstatOrUndefined(current)
    if (stat === undefined) {
      await fs.mkdir(current, { mode: 0o755 })
      stat = await fs.lstat(current)
    }
    if (stat.isSymbolicLink() || !stat.isDirectory()) {
      throw conflictError(`host path component is not a physical directory: ${segments.join("/")}`)
    }
  }
}

interface PlannedMutation {
  readonly change: WorkspaceFileChange
  readonly target: string
  readonly parentSegments: ReadonlyArray<string>
  readonly mode?: number
}

export const applyApprovedWorkspaceChanges = async (options: {
  readonly runId: string
  readonly baselineDir: string
  readonly workingDir: string
  readonly hostWorkspaceDir: string
  readonly approval: ApprovedWorkspaceApply
  readonly limits: WorkspaceCopyLimits
}): Promise<ReadonlyArray<WorkspaceFileChange>> => {
  const diff = await computeWorkspaceDiff({
    runId: options.runId,
    baselineDir: options.baselineDir,
    workingDir: options.workingDir,
    limits: options.limits,
  })
  if (options.approval.diffDigest !== diff.digest) {
    throw policyError("Approved workspace diff does not match the current working copy")
  }
  const hostRoot = options.hostWorkspaceDir
  const rootStat = await fs.lstat(hostRoot)
  if (rootStat.isSymbolicLink() || !rootStat.isDirectory()) {
    throw conflictError("host workspace is not a physical directory")
  }

  const plan: Array<PlannedMutation> = []
  for (const change of diff.files) {
    const segments = parseRelativeSegments(change.path)
    const parentSegments = segments.slice(0, -1)
    const target = path.join(hostRoot, ...segments)
    if (!isContained(hostRoot, target)) {
      throw conflictError(`change path escapes the host workspace: ${change.path}`)
    }
    const existing = await lstatOrUndefined(target)
    if (change.kind === "added") {
      if (existing !== undefined) {
        throw conflictError(`host path already exists: ${change.path}`)
      }
      await assertPhysicalDirectories(hostRoot, parentSegments)
      plan.push({ change, target, parentSegments })
      continue
    }
    if (existing === undefined) {
      throw conflictError(`host path is missing: ${change.path}`)
    }
    if (existing.isSymbolicLink() || !existing.isFile()) {
      throw conflictError(`host path is not a physical file: ${change.path}`)
    }
    await assertPhysicalDirectories(hostRoot, parentSegments)
    const baselinePath = path.join(options.baselineDir, ...segments)
    let baselineContent: Buffer
    let hostContent: Buffer
    try {
      baselineContent = await readRegularFile(baselinePath)
      hostContent = await readRegularFile(target)
    } catch (error: unknown) {
      throw conflictError(
        `host path cannot be verified for ${change.path}: ${error instanceof Error ? error.message : String(error)}`,
      )
    }
    if (sha256Of(hostContent) !== sha256Of(baselineContent)) {
      throw conflictError(`host path changed since the working copy was created: ${change.path}`)
    }
    plan.push({ change, target, parentSegments, mode: Number(existing.mode) & 0o777 })
  }

  for (const mutation of plan) {
    const { change, target, parentSegments } = mutation
    const workingPath = path.join(options.workingDir, ...parseRelativeSegments(change.path))
    if (change.kind === "deleted") {
      await fs.unlink(target)
      continue
    }
    const content = await readRegularFile(workingPath)
    if (content.length !== change.size || sha256Of(content) !== change.sha256) {
      throw policyError(`Working copy file changed during apply: ${change.path}`)
    }
    await ensurePhysicalParent(hostRoot, parentSegments)
    const tempPath = path.join(path.dirname(target), `.openagent-apply-${randomUUID()}.tmp`)
    const mode = mutation.mode ?? 0o644
    try {
      await fs.writeFile(tempPath, content, { flag: "wx", mode })
      try {
        await fs.rename(tempPath, target)
      } catch (renameError: unknown) {
        const code = (renameError as NodeJS.ErrnoException).code
        if (process.platform === "win32" && (code === "EEXIST" || code === "EPERM")) {
          await fs.unlink(target).catch(() => undefined)
          await fs.rename(tempPath, target)
        } else {
          throw renameError
        }
      }
    } finally {
      await fs.rm(tempPath, { force: true }).catch(() => undefined)
    }
  }
  return diff.files
}

