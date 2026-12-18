import { posix as posixPath, win32 as win32Path } from "node:path"
import { parseCompactionConfig, type FreehandCompactionConfig } from "./context-sync.ts"

export interface HarnessClock {
  now(): number
  setTimeout(callback: () => void, delayMs: number): ReturnType<typeof globalThis.setTimeout>
  clearTimeout(handle: ReturnType<typeof globalThis.setTimeout>): void
}

export const EXPECTED_UPSTREAM_COMMIT = "67a968330f376e5b3791e2778caf27cd908c5781"
export const EXPECTED_FREEHAND_VERSION = "0.1.5"
export const EXPECTED_PROTOCOL_VERSION = 1

export const MAX_STARTUP_RECORD_BYTES = 4096
export const MAX_STDERR_RING_BYTES = 64 * 1024

export const DEFAULT_WORKER_TIMEOUTS = {
  startupMs: 15_000,
  gracefulExitMs: 2_000,
  forcedCleanupMs: 3_000,
  stallMs: 4_000,
} as const

export type LifecycleErrorCategory =
  | "UNSAFE_INSTALLATION"
  | "UNSAFE_HOME"
  | "OWNERSHIP_CONFLICT"
  | "STARTUP_TIMEOUT"
  | "BAD_HANDSHAKE"
  | "WORKER_CRASH"
  | "RELAY_LOSS"
  | "CLEANUP_FAILURE"
  | "CANCELLED"
  | "MODE_VIOLATION"
  | "INVALID_CONFIG"

export class FreehandLifecycleError extends Error {
  readonly category: LifecycleErrorCategory
  readonly generation: string
  readonly elapsedMs: number

  constructor(
    category: LifecycleErrorCategory,
    message: string,
    options: { readonly generation: string; readonly elapsedMs: number; readonly cause?: unknown },
  ) {
    super(message, options.cause !== undefined ? { cause: options.cause } : undefined)
    this.name = "FreehandLifecycleError"
    this.category = category
    this.generation = options.generation
    this.elapsedMs = Math.max(0, Math.round(options.elapsedMs))
  }
}

export interface ExecutablePin {
  readonly path: string
  readonly sha256: string
}

export type ExecutableRole = "wsl" | "taskkill" | "leaseInterpreter" | "linuxInterpreter" | "freehandEntry"

export interface InstallationManifestV1 {
  readonly schemaVersion: 1
  readonly upstreamCommit: typeof EXPECTED_UPSTREAM_COMMIT
  readonly freehandVersion: typeof EXPECTED_FREEHAND_VERSION
  readonly workerSha256: string
  readonly requirementsSha256: string
  readonly executables: Readonly<Record<ExecutableRole, ExecutablePin>>
  readonly files: Readonly<Record<string, string>>
}

export interface WorkerTimeouts {
  readonly startupMs: number
  readonly gracefulExitMs: number
  readonly forcedCleanupMs: number
  readonly stallMs: number
}

export interface WorkerDataRoot {
  readonly windows: string
  readonly linux: string
}

export interface WorkerConfigInput {
  readonly manifest?: InstallationManifestV1
  readonly manifestPath?: string
  readonly trustedManifestPinSha256: string
  readonly distro: string
  readonly user: string
  readonly dataRoot: WorkerDataRoot
  readonly homeId: string
  readonly cwd: string
  readonly connectionId?: string | null
  readonly pinnedModel?: string | null
  readonly timeouts?: Partial<WorkerTimeouts>
  readonly compaction?: FreehandCompactionConfig
  readonly handshakeOnly: boolean
}

export interface WorkerConfig {
  readonly manifest: InstallationManifestV1 | null
  readonly manifestPath: string | null
  readonly trustedManifestPinSha256: string
  readonly distro: string
  readonly user: string
  readonly dataRoot: WorkerDataRoot
  readonly homeId: string
  readonly cwd: string
  readonly connectionId: string | null
  readonly pinnedModel: string | null
  readonly timeouts: WorkerTimeouts
  readonly compaction: FreehandCompactionConfig
  readonly handshakeOnly: boolean
}

export interface LeaseOwner {
  readonly pid: number
  readonly birthTime: string
}

export interface LeaseChild {
  readonly platform: "windows" | "linux"
  readonly pid: number
  readonly birthTime: string
  readonly wslBootId: string | null
  readonly processGroup: number | null
}

export interface LeaseRecord {
  readonly schemaVersion: 1
  readonly homeId: string
  readonly generation: string
  readonly owner: LeaseOwner
  readonly children: ReadonlyArray<LeaseChild>
}

export type WorkerState =
  | "idle"
  | "acquiring"
  | "starting"
  | "initializing"
  | "ready"
  | "stopping"
  | "stopped"
  | "failed"

export type DiagnosticCategory =
  | "stderr-line"
  | "stderr-secret-redacted"
  | "stderr-truncated"
  | "startup-guard"
  | "shutdown-escalation"
  | "cleanup-warning"

export interface WorkerDiagnosticEntry {
  readonly category: DiagnosticCategory
  readonly timestampMs: number
  readonly count: number
}

export interface WorkerOutcome {
  readonly status: "stopped" | "failed"
  readonly generation: string
  readonly elapsedMs: number
  readonly cleanupVerified: boolean
  readonly category?: LifecycleErrorCategory
}

export interface WorkerHandlesSnapshot {
  readonly hasLease: boolean
  readonly hasChildProcess: boolean
  readonly hasAcpClient: boolean
  readonly hasRelay: boolean
}

export interface WorkerRecord {
  readonly generation: string
  readonly state: WorkerState
  readonly handles: WorkerHandlesSnapshot
  readonly stderrRing: ReadonlyArray<WorkerDiagnosticEntry>
  readonly outcome: WorkerOutcome | null
}

const SHA256_HEX_RE = /^[0-9a-f]{64}$/
const SAFE_ID_RE = /^[A-Za-z0-9][A-Za-z0-9_.-]*$/
const EXECUTABLE_ROLES: ReadonlyArray<ExecutableRole> = [
  "wsl",
  "taskkill",
  "leaseInterpreter",
  "linuxInterpreter",
  "freehandEntry",
]

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value)
}

function assertExactKeys(obj: Record<string, unknown>, allowed: ReadonlyArray<string>, label: string): void {
  const allowedSet = new Set(allowed)
  for (const key of Object.keys(obj)) {
    if (!allowedSet.has(key)) {
      throw new Error(`${label} contains unknown field "${key}"`)
    }
  }
  for (const key of allowed) {
    if (!Object.prototype.hasOwnProperty.call(obj, key)) {
      throw new Error(`${label} is missing required field "${key}"`)
    }
  }
}

function assertDigest(value: unknown, label: string): string {
  if (typeof value !== "string" || !SHA256_HEX_RE.test(value)) {
    throw new Error(`${label} must be 64 lowercase hexadecimal characters`)
  }
  return value
}

function assertNonEmptyString(value: unknown, label: string): string {
  if (typeof value !== "string" || value.trim().length === 0 || value.includes("\0")) {
    throw new Error(`${label} must be a non-empty string`)
  }
  return value.trim()
}

export function isAbsoluteWindowsOrPosixPath(value: string): boolean {
  return win32Path.isAbsolute(value) || posixPath.isAbsolute(value)
}

function isLinuxAbsolutePath(value: string): boolean {
  return value.startsWith("/") && !value.includes("\\") && !value.includes("\0")
}

function isWindowsAbsolutePath(value: string): boolean {
  return /^[A-Za-z]:\\/.test(value) && !value.includes("\0")
}

function assertPositiveBoundedInt(value: unknown, max: number, label: string): number {
  if (typeof value !== "number" || !Number.isInteger(value) || value < 1 || value > max) {
    throw new Error(`${label} must be an integer between 1 and ${max}`)
  }
  return value
}

export function parseInstallationManifest(raw: unknown): InstallationManifestV1 {
  if (!isPlainObject(raw)) {
    throw new Error("InstallationManifest must be an object")
  }
  assertExactKeys(
    raw,
    [
      "schemaVersion",
      "upstreamCommit",
      "freehandVersion",
      "workerSha256",
      "requirementsSha256",
      "executables",
      "files",
    ],
    "InstallationManifest",
  )

  if (raw.schemaVersion !== 1) {
    throw new Error(`Unsupported InstallationManifest schemaVersion: ${String(raw.schemaVersion)}`)
  }
  if (raw.upstreamCommit !== EXPECTED_UPSTREAM_COMMIT) {
    throw new Error(`InstallationManifest upstreamCommit mismatch: ${String(raw.upstreamCommit)}`)
  }
  if (raw.freehandVersion !== EXPECTED_FREEHAND_VERSION) {
    throw new Error(`InstallationManifest freehandVersion mismatch: ${String(raw.freehandVersion)}`)
  }
  const workerSha256 = assertDigest(raw.workerSha256, "InstallationManifest.workerSha256")
  const requirementsSha256 = assertDigest(raw.requirementsSha256, "InstallationManifest.requirementsSha256")

  if (!isPlainObject(raw.executables)) {
    throw new Error("InstallationManifest.executables must be an object")
  }
  assertExactKeys(raw.executables, EXECUTABLE_ROLES, "InstallationManifest.executables")

  const executables: Record<ExecutableRole, ExecutablePin> = {
    wsl: { path: "", sha256: "" },
    taskkill: { path: "", sha256: "" },
    leaseInterpreter: { path: "", sha256: "" },
    linuxInterpreter: { path: "", sha256: "" },
    freehandEntry: { path: "", sha256: "" },
  }
  for (const role of EXECUTABLE_ROLES) {
    const entry = raw.executables[role]
    if (!isPlainObject(entry)) {
      throw new Error(`InstallationManifest.executables.${role} must be an object`)
    }
    assertExactKeys(entry, ["path", "sha256"], `InstallationManifest.executables.${role}`)
    const exePath = assertNonEmptyString(entry.path, `InstallationManifest.executables.${role}.path`)
    if (!isAbsoluteWindowsOrPosixPath(exePath)) {
      throw new Error(`InstallationManifest.executables.${role}.path must be absolute`)
    }
    executables[role] = {
      path: exePath,
      sha256: assertDigest(entry.sha256, `InstallationManifest.executables.${role}.sha256`),
    }
  }

  if (!isPlainObject(raw.files)) {
    throw new Error("InstallationManifest.files must be an object")
  }
  const files: Record<string, string> = {}
  for (const [filePath, digest] of Object.entries(raw.files)) {
    const cleanPath = assertNonEmptyString(filePath, "InstallationManifest.files key")
    if (!isAbsoluteWindowsOrPosixPath(cleanPath)) {
      throw new Error(`InstallationManifest.files path must be absolute: ${cleanPath}`)
    }
    files[cleanPath] = assertDigest(digest, `InstallationManifest.files[${cleanPath}]`)
  }

  return {
    schemaVersion: 1,
    upstreamCommit: EXPECTED_UPSTREAM_COMMIT,
    freehandVersion: EXPECTED_FREEHAND_VERSION,
    workerSha256,
    requirementsSha256,
    executables,
    files,
  }
}

export function parseWorkerConfig(raw: WorkerConfigInput): WorkerConfig {
  if (!isPlainObject(raw)) {
    throw new Error("WorkerConfig must be an object")
  }
  if (typeof raw.handshakeOnly !== "boolean") {
    throw new Error("WorkerConfig.handshakeOnly must be explicitly specified as boolean")
  }
  const trustedManifestPinSha256 = assertDigest(raw.trustedManifestPinSha256, "WorkerConfig.trustedManifestPinSha256")
  const manifest = raw.manifest !== undefined ? parseInstallationManifest(raw.manifest) : null
  const manifestPath = raw.manifestPath !== undefined ? assertNonEmptyString(raw.manifestPath, "WorkerConfig.manifestPath") : null
  if (manifest === null && manifestPath === null) {
    throw new Error("WorkerConfig requires manifest or manifestPath")
  }
  const distro = assertNonEmptyString(raw.distro, "WorkerConfig.distro")
  const user = assertNonEmptyString(raw.user, "WorkerConfig.user")
  if (user === "root" || user === "0") {
    throw new Error("WorkerConfig.user must be an unprivileged non-root WSL user")
  }
  if (!isPlainObject(raw.dataRoot)) {
    throw new Error("WorkerConfig.dataRoot must be an object")
  }
  const winRoot = assertNonEmptyString(raw.dataRoot.windows, "WorkerConfig.dataRoot.windows")
  const linuxRoot = assertNonEmptyString(raw.dataRoot.linux, "WorkerConfig.dataRoot.linux")
  if (!isWindowsAbsolutePath(winRoot)) {
    throw new Error("WorkerConfig.dataRoot.windows must be an absolute Windows path")
  }
  if (!isLinuxAbsolutePath(linuxRoot)) {
    throw new Error("WorkerConfig.dataRoot.linux must be an absolute Linux path")
  }
  const homeId = assertNonEmptyString(raw.homeId, "WorkerConfig.homeId")
  if (!SAFE_ID_RE.test(homeId)) {
    throw new Error("WorkerConfig.homeId must match ^[A-Za-z0-9][A-Za-z0-9_.-]*$")
  }
  const cwd = assertNonEmptyString(raw.cwd, "WorkerConfig.cwd")
  if (!isLinuxAbsolutePath(cwd)) {
    throw new Error("WorkerConfig.cwd must be an absolute Linux path")
  }
  const normalizedLinuxRoot = posixPath.resolve(linuxRoot)
  const normalizedCwd = posixPath.resolve(cwd)
  const homeDir = posixPath.join(normalizedLinuxRoot, homeId)
  if (
    normalizedCwd === normalizedLinuxRoot ||
    normalizedCwd.startsWith(`${normalizedLinuxRoot}/`) ||
    normalizedCwd === homeDir ||
    normalizedCwd.startsWith(`${homeDir}/`)
  ) {
    throw new Error("WorkerConfig.cwd must be outside WorkerConfig.dataRoot and FREEHAND_HOME")
  }

  const connectionId = raw.connectionId ?? null
  const pinnedModel = raw.pinnedModel ?? null
  if (raw.handshakeOnly) {
    if (connectionId !== null || pinnedModel !== null) {
      throw new Error("WorkerConfig.handshakeOnly=true forbids connectionId and pinnedModel")
    }
  } else {
    assertNonEmptyString(connectionId, "WorkerConfig.connectionId")
    assertNonEmptyString(pinnedModel, "WorkerConfig.pinnedModel")
  }

  const rawTimeouts = raw.timeouts ?? {}
  const timeouts: WorkerTimeouts = {
    startupMs: assertPositiveBoundedInt(rawTimeouts.startupMs ?? DEFAULT_WORKER_TIMEOUTS.startupMs, 60_000, "WorkerConfig.timeouts.startupMs"),
    gracefulExitMs: assertPositiveBoundedInt(rawTimeouts.gracefulExitMs ?? DEFAULT_WORKER_TIMEOUTS.gracefulExitMs, 15_000, "WorkerConfig.timeouts.gracefulExitMs"),
    forcedCleanupMs: assertPositiveBoundedInt(rawTimeouts.forcedCleanupMs ?? DEFAULT_WORKER_TIMEOUTS.forcedCleanupMs, 15_000, "WorkerConfig.timeouts.forcedCleanupMs"),
    stallMs: assertPositiveBoundedInt(rawTimeouts.stallMs ?? DEFAULT_WORKER_TIMEOUTS.stallMs, 30_000, "WorkerConfig.timeouts.stallMs"),
  }

  const compaction = parseCompactionConfig(raw.compaction)

  return {
    manifest,
    manifestPath,
    trustedManifestPinSha256,
    distro,
    user,
    dataRoot: { windows: win32Path.normalize(winRoot), linux: normalizedLinuxRoot },
    homeId,
    cwd: normalizedCwd,
    connectionId,
    pinnedModel,
    timeouts,
    compaction,
    handshakeOnly: raw.handshakeOnly,
  }
}

export function parseLeaseRecord(raw: unknown): LeaseRecord {
  if (!isPlainObject(raw)) {
    throw new Error("Lease must be an object")
  }
  assertExactKeys(raw, ["schemaVersion", "homeId", "generation", "owner", "children"], "Lease")
  if (raw.schemaVersion !== 1) {
    throw new Error(`Unsupported Lease.schemaVersion: ${String(raw.schemaVersion)}`)
  }
  const homeId = assertNonEmptyString(raw.homeId, "Lease.homeId")
  const generation = assertNonEmptyString(raw.generation, "Lease.generation")
  if (!isPlainObject(raw.owner)) {
    throw new Error("Lease.owner must be an object")
  }
  assertExactKeys(raw.owner, ["pid", "birthTime"], "Lease.owner")
  const ownerPid = assertPositiveBoundedInt(raw.owner.pid, 0x7fff_ffff, "Lease.owner.pid")
  const ownerBirthTime = assertNonEmptyString(raw.owner.birthTime, "Lease.owner.birthTime")
  if (!Array.isArray(raw.children)) {
    throw new Error("Lease.children must be an array")
  }
  const children: Array<LeaseChild> = raw.children.map((item, idx) => {
    if (!isPlainObject(item)) {
      throw new Error(`Lease.children[${idx}] must be an object`)
    }
    assertExactKeys(item, ["platform", "pid", "birthTime", "wslBootId", "processGroup"], `Lease.children[${idx}]`)
    if (item.platform !== "windows" && item.platform !== "linux") {
      throw new Error(`Lease.children[${idx}].platform invalid`)
    }
    const pid = assertPositiveBoundedInt(item.pid, 0x7fff_ffff, `Lease.children[${idx}].pid`)
    const birthTime = assertNonEmptyString(item.birthTime, `Lease.children[${idx}].birthTime`)
    const wslBootId = item.wslBootId === null ? null : assertNonEmptyString(item.wslBootId, `Lease.children[${idx}].wslBootId`)
    const processGroup = item.processGroup === null ? null : assertPositiveBoundedInt(item.processGroup, 0x7fff_ffff, `Lease.children[${idx}].processGroup`)
    if (item.platform === "linux" && (wslBootId === null || processGroup === null)) {
      throw new Error(`Lease.children[${idx}] linux child requires wslBootId and processGroup`)
    }
    return { platform: item.platform, pid, birthTime, wslBootId, processGroup }
  })
  return {
    schemaVersion: 1,
    homeId,
    generation,
    owner: { pid: ownerPid, birthTime: ownerBirthTime },
    children,
  }
}

export type WorkerTransitionEvent =
  | { readonly type: "acquire" }
  | { readonly type: "start" }
  | { readonly type: "initialize" }
  | { readonly type: "ready" }
  | { readonly type: "stop" }
  | { readonly type: "settled-stopped" }
  | { readonly type: "settled-failed" }

export function transitionWorkerState(current: WorkerState, event: WorkerTransitionEvent): WorkerState {
  switch (event.type) {
    case "acquire":
      if (current === "idle") return "acquiring"
      break
    case "start":
      if (current === "acquiring") return "starting"
      break
    case "initialize":
      if (current === "starting") return "initializing"
      break
    case "ready":
      if (current === "initializing") return "ready"
      break
    case "stop":
      if (current === "stopped" || current === "failed") return current
      return "stopping"
    case "settled-stopped":
      if (current === "stopping" || current === "ready" || current === "initializing" || current === "starting" || current === "acquiring") {
        return "stopped"
      }
      if (current === "stopped") return "stopped"
      break
    case "settled-failed":
      if (current === "failed") return "failed"
      return "failed"
  }
  throw new Error(`Illegal worker state transition: ${current} + ${event.type}`)
}
