import { spawn } from "node:child_process"
import { randomUUID } from "node:crypto"
import { existsSync, lstatSync, realpathSync, promises as fs } from "node:fs"
import { tmpdir } from "node:os"
import path from "node:path"
import {
  assertValidHostPolicy,
  DEFAULT_MAX_OUTPUT_BYTES,
  defaultSecurityPolicy,
  DIGEST_PINNED_IMAGE_PATTERN,
  PINNED_ALPINE_IMAGE,
  SandboxBackend,
  SandboxError,
  SandboxErrorCode,
  type ApprovedWorkspaceApply,
  type CapabilityProbeResult,
  type ExecuteOptions,
  type ProvisionOptions,
  type ProvisionResult,
  type SandboxContainerIdentity,
  type SandboxContainerStatus,
  type SandboxExecutionResult,
  type SandboxSecurityPolicy,
  type WorkspaceDiff,
  type WorkspaceFileChange,
} from "./backend.ts"
import { openSnapshotRoot, type SnapshotSource } from "./snapshot.ts"
import { applyApprovedWorkspaceChanges, computeWorkspaceDiff } from "./working-copy.ts"

const CONTEXT_NAME_PATTERN = /^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$/
const RUN_ID_PATTERN = /^[a-zA-Z0-9_-]{1,64}$/
const CONTAINER_ID_PATTERN = /^agent-run-[a-zA-Z0-9_-]{4,96}$/
const TRUNCATION_NOTICE = "\n[output truncated]"

/** Host-owned staging directory for verified baseline snapshots and writable working copies. */
const SNAPSHOT_ROOT_DIRECTORY = "openagent-sandbox-snapshots"
/** Marker the container must echo back before a working copy is trusted. */
const SNAPSHOT_NONCE_FILE = ".openagent-snapshot-nonce"
const DEFAULT_MAX_SNAPSHOT_ENTRIES = 4096
const DEFAULT_MAX_SNAPSHOT_BYTES = 64 * 1024 * 1024
const MAX_SNAPSHOT_DEPTH = 32
const MIB = 1024 * 1024

interface PinnedAuthorizedRoot {
  readonly configuredPath: string
  readonly canonicalRoot: string
  readonly dev: bigint
  readonly ino: bigint
}

const pinnedRootHandles = new FinalizationRegistry<SnapshotSource>((source) => source.close())

interface TmpfsMountSpec {
  readonly mountPoint: string
  readonly fstype: string
  readonly maxCapacityKiB: number
  readonly requiredOptions: ReadonlyArray<string>
}

const TMPFS_OPTIONS = ["rw", "noexec", "nosuid", "nodev"]
const TMPFS_MOUNTS: ReadonlyArray<TmpfsMountSpec> = [
  { mountPoint: "/tmp", fstype: "tmpfs", maxCapacityKiB: 65536, requiredOptions: TMPFS_OPTIONS },
  { mountPoint: "/var/tmp", fstype: "tmpfs", maxCapacityKiB: 32768, requiredOptions: TMPFS_OPTIONS },
]
const TMPFS_ARGS = TMPFS_MOUNTS.flatMap(({ mountPoint, maxCapacityKiB, requiredOptions }) => [
  "--tmpfs",
  `${mountPoint}:${requiredOptions.join(",")},size=${maxCapacityKiB / 1024}m`,
])
const TMPFS_CHECK = "df -k /tmp /var/tmp && cat /proc/mounts"

const verifyTmpfs = (result: DockerCliResult): boolean => {
  if (!cliSucceeded(result) || result.truncated) return false
  const rows = result.stdout.trim().split(/\r?\n/).map((line) => line.trim().split(/\s+/))
  return TMPFS_MOUNTS.every(({ mountPoint, fstype, maxCapacityKiB, requiredOptions }) => {
    const df = rows.filter((row) => row.length === 6 && row[5] === mountPoint && /^\d+$/.test(row[1] ?? ""))
    const mounts = rows.filter((row) => row.length === 6 && row[1] === mountPoint)
    if (df.length !== 1 || mounts.length !== 1 || mounts[0]?.[2] !== fstype) return false
    const capacity = Number(df[0]?.[1])
    const options = mounts[0]?.[3]?.split(",") ?? []
    return capacity > 0 && capacity <= maxCapacityKiB
      && requiredOptions.every((option) => options.includes(option))
      && options.filter((option) => option.startsWith("size=")).every((option) => {
        const size = /^size=(\d+)([kmg]?)$/i.exec(option)
        if (!size) return false
        const scale = { "": 1 / 1024, k: 1, m: 1024, g: 1024 * 1024 }
        const kib = Number(size[1]) * scale[size[2]?.toLowerCase() as keyof typeof scale]
        return kib > 0 && kib <= maxCapacityKiB
      })
  })
}

/**
 * Environment variables forwarded to the docker CLI. Every `DOCKER_*` variable is
 * dropped so an inherited environment cannot redirect the daemon target.
 */
const DOCKER_CHILD_ENV_ALLOWLIST = [
  "PATH",
  "HOME",
  "TMPDIR",
  "LANG",
  "LC_ALL",
  "TZ",
  "SystemRoot",
  "windir",
  "WINDIR",
  "TEMP",
  "TMP",
  "USERPROFILE",
  "HOMEDRIVE",
  "HOMEPATH",
  "APPDATA",
  "LOCALAPPDATA",
  "ProgramData",
  "ProgramFiles",
  "ProgramFiles(x86)",
  "CommonProgramFiles",
  "COMSPEC",
  "PATHEXT",
  "NUMBER_OF_PROCESSORS",
  "PROCESSOR_ARCHITECTURE",
  "USERNAME",
] as const

export interface DockerCliRunOptions {
  readonly timeoutMs: number
  readonly signal?: AbortSignal
  readonly maxOutputBytes?: number
}

export interface DockerCliResult {
  readonly exitCode: number
  readonly stdout: string
  readonly stderr: string
  readonly timedOut: boolean
  readonly aborted: boolean
  readonly truncated: boolean
  readonly spawnError?: string
}

export interface DockerCliRunner {
  run(args: ReadonlyArray<string>, options: DockerCliRunOptions): Promise<DockerCliResult>
}

export interface DockerCliRunnerConfig {
  /** Absolute path to the docker CLI. Never resolved from PATH implicitly. */
  readonly executable: string
  /** Optional explicit docker config directory (context store). */
  readonly configDir?: string
  /** Environment used to derive the child environment. Defaults to process.env. */
  readonly baseEnv?: Record<string, string | undefined>
}

export interface DockerSandboxBackendOptions {
  readonly image?: string
  /** Host-owned, absolute workspace root. The only directory this backend will mount. */
  readonly authorizedWorkspaceRoot: string
  readonly runner?: DockerCliRunner
  /** Required when no runner is supplied; must be an absolute path. */
  readonly dockerExecutable?: string
  readonly dockerConfigDir?: string
  readonly maxSnapshotEntries?: number
  readonly maxSnapshotBytes?: number
  /** Optional host-owned staging base. Defaults to the OS temp directory. */
  readonly stagingRoot?: string
}

interface DockerMountInspect {
  readonly Type?: string
  readonly Source?: string
  readonly Destination?: string
  readonly RW?: boolean
}

interface DockerContainerInspect {
  readonly Id?: string
  readonly State?: {
    readonly Running?: boolean
    readonly ExitCode?: number
    readonly StartedAt?: string
  }
  readonly Config?: {
    readonly User?: string
    readonly Image?: string
  }
  readonly HostConfig?: {
    readonly NetworkMode?: string
    readonly ReadonlyRootfs?: boolean
    readonly CapDrop?: ReadonlyArray<string>
    readonly SecurityOpt?: ReadonlyArray<string>
    readonly Memory?: number
    readonly MemorySwap?: number
    readonly NanoCpus?: number
    readonly PidsLimit?: number
  }
  readonly Mounts?: ReadonlyArray<DockerMountInspect>
}

interface OwnedWorkspace {
  readonly rootDir: string
  readonly baselineDir: string
  readonly workingDir: string
  readonly requestedPath: string
  readonly canonicalTarget: string
}

interface OwnedContainer {
  readonly createdAt: number
  readonly policy: SandboxSecurityPolicy
  readonly runId: string
  readonly workspace: OwnedWorkspace | undefined
}

interface WorkspaceSnapshot {
  readonly rootDir: string
  readonly baselineDir: string
  readonly workingDir: string
  readonly nonce: string
}

const stripWindowsExtendedPrefix = (value: string): string => {
  if (value.startsWith("\\\\?\\UNC\\")) {
    return `\\\\${value.slice("\\\\?\\UNC\\".length)}`
  }
  if (value.startsWith("\\\\?\\")) {
    return value.slice("\\\\?\\".length)
  }
  return value
}

const normalizeForContainment = (resolvedPath: string): string => {
  const stripped = stripWindowsExtendedPrefix(path.resolve(resolvedPath))
  return process.platform === "win32" ? stripped.toLowerCase() : stripped
}

const isContainedPath = (canonicalRoot: string, canonicalTarget: string): boolean => {
  const normRoot = normalizeForContainment(canonicalRoot)
  const normTarget = normalizeForContainment(canonicalTarget)
  const rel = path.relative(normRoot, normTarget)
  return rel === "" || (!rel.startsWith("..") && !path.isAbsolute(rel))
}

const rejectUnsafeRawPath = (rawPath: string, label: string, context: string): void => {
  if (typeof rawPath !== "string" || rawPath.trim().length === 0) {
    throw new SandboxError(SandboxErrorCode.PolicyViolation, `${label} must be a non-empty path`, context)
  }
  if (rawPath.includes("\0")) {
    throw new SandboxError(SandboxErrorCode.PolicyViolation, `${label} contains NUL byte`, context)
  }
  if (rawPath.includes(",")) {
    throw new SandboxError(SandboxErrorCode.PolicyViolation, `${label} contains forbidden comma character`, context)
  }
  if (rawPath.startsWith("\\\\") || rawPath.startsWith("//")) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `${label} must not use UNC or Windows device namespace paths`,
      context,
    )
  }
  if (/^[a-zA-Z]:(?![\\/])/.test(rawPath)) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `${label} must not use drive-relative Windows paths`,
      context,
    )
  }
}

const assertNoSymlinkComponents = async (
  canonicalRoot: string,
  canonicalTarget: string,
  context: string,
): Promise<void> => {
  const rel = path.relative(normalizeForContainment(canonicalRoot), normalizeForContainment(canonicalTarget))
  if (rel === "") {
    const rootStat = await fs.lstat(canonicalRoot)
    if (rootStat.isSymbolicLink() || !rootStat.isDirectory()) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        "Authorized workspace root must be a physical directory",
        context,
      )
    }
    return
  }

  const segments = rel.split(path.sep).filter((segment) => segment.length > 0)
  let current = canonicalRoot
  for (const segment of segments) {
    current = path.join(current, segment)
    const entryStat = await fs.lstat(current)
    if (entryStat.isSymbolicLink()) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Symbolic link or reparse point rejected in workspace path: ${current}`,
        context,
      )
    }
  }

  const finalStat = await fs.lstat(canonicalTarget)
  if (!finalStat.isDirectory()) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Workspace target is not a directory: ${canonicalTarget}`,
      context,
    )
  }
}

/**
 * Resolve and authorize a workspace directory strictly inside the canonical host root.
 * Resolves symlinks, Windows junctions, reparse points, 8.3 short names, and `..` traversal.
 */
export const authorizeWorkspaceDirectory = async (
  requestedWorkspacePath: string,
  authorizedRootPath: string,
  context = "DockerSandboxBackend.authorizeWorkspace",
): Promise<{ readonly canonicalRoot: string; readonly canonicalTarget: string }> => {
  rejectUnsafeRawPath(authorizedRootPath, "Authorized workspace root", context)
  rejectUnsafeRawPath(requestedWorkspacePath, "Workspace path", context)

  if (!path.isAbsolute(authorizedRootPath)) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Authorized workspace root must be an absolute path: ${authorizedRootPath}`,
      context,
    )
  }

  let canonicalRoot: string
  try {
    const configuredPath = path.resolve(authorizedRootPath)
    const rootStat = await fs.lstat(configuredPath)
    if (!rootStat.isDirectory() || rootStat.isSymbolicLink()) {
      throw new Error("root is not a physical directory")
    }
    canonicalRoot = stripWindowsExtendedPrefix(await fs.realpath(configuredPath))
  } catch (err: unknown) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Authorized workspace root is invalid or missing: ${err instanceof Error ? err.message : String(err)}`,
      context,
    )
  }

  const candidatePath = path.isAbsolute(requestedWorkspacePath)
    ? path.resolve(requestedWorkspacePath)
    : path.resolve(canonicalRoot, requestedWorkspacePath)

  if (!isContainedPath(canonicalRoot, candidatePath)) {
    throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace path escapes the authorized root", context)
  }

  let canonicalTarget: string
  try {
    canonicalTarget = stripWindowsExtendedPrefix(await fs.realpath(candidatePath))
  } catch (err: unknown) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Workspace path cannot be resolved: ${err instanceof Error ? err.message : String(err)}`,
      context,
    )
  }

  if (!isContainedPath(canonicalRoot, canonicalTarget)) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      "Workspace path escapes the authorized root",
      context,
    )
  }

  await assertNoSymlinkComponents(canonicalRoot, candidatePath, context)
  if (normalizeForContainment(canonicalTarget) !== normalizeForContainment(candidatePath)) {
    throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace path resolves through a link", context)
  }
  return { canonicalRoot, canonicalTarget }
}

export const validateContainerWorkdir = (
  cwd: string | undefined,
  workspaceMountPath: string,
  context = "DockerSandboxBackend.validateWorkdir",
): string => {
  if (cwd === undefined) {
    return workspaceMountPath
  }
  if (typeof cwd !== "string" || cwd.length === 0 || cwd.includes("\0") || cwd.includes("\\")) {
    throw new SandboxError(SandboxErrorCode.PolicyViolation, "Invalid container working directory", context)
  }
  const normalized = path.posix.normalize(
    cwd.startsWith("/") ? cwd : path.posix.join(workspaceMountPath, cwd),
  )
  if (normalized !== workspaceMountPath && !normalized.startsWith(`${workspaceMountPath}/`)) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Container cwd escapes ${workspaceMountPath}: ${cwd}`,
      context,
    )
  }
  return normalized
}

export const validateContainerCommand = (
  command: ReadonlyArray<string>,
  context = "DockerSandboxBackend.validateCommand",
): ReadonlyArray<string> => {
  if (!Array.isArray(command) || command.length === 0) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      "Sandbox command must be a non-empty argument array",
      context,
    )
  }
  const executable = command[0]
  if (typeof executable !== "string" || executable.trim().length === 0) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      "Sandbox executable must be a non-empty string",
      context,
    )
  }
  if (executable.startsWith("-")) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Sandbox executable must not start with '-': ${executable}`,
      context,
    )
  }
  for (const arg of command) {
    if (typeof arg !== "string" || arg.includes("\0")) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        "Sandbox command arguments must be strings without NUL bytes",
        context,
      )
    }
  }
  return [...command]
}

/**
 * Build the child environment for the docker CLI. Inherited `DOCKER_*` variables are
 * dropped so `--context` remains the only daemon selector.
 */
export const buildDockerChildEnv = (
  baseEnv: Record<string, string | undefined>,
  configDir?: string,
): Record<string, string> => {
  const env: Record<string, string> = {}
  for (const key of DOCKER_CHILD_ENV_ALLOWLIST) {
    const value = baseEnv[key]
    if (value !== undefined) {
      env[key] = value
    }
  }
  if (configDir !== undefined) {
    env.DOCKER_CONFIG = configDir
  }
  return env
}

/**
 * Host bootstrap helper: locate the docker CLI once, then pass the absolute path to
 * the backend. The backend itself never consults PATH.
 */
export const findDockerExecutableOnPath = (
  baseEnv: Record<string, string | undefined> = process.env,
): string | undefined => {
  const pathValue = baseEnv.PATH ?? baseEnv.Path ?? ""
  const extensions =
    process.platform === "win32" ? (baseEnv.PATHEXT ?? ".EXE;.CMD;.BAT;.COM").split(";") : [""]
  for (const rawDirectory of pathValue.split(path.delimiter)) {
    const directory = rawDirectory.trim().replace(/^"(.*)"$/, "$1")
    if (directory.length === 0) {
      continue
    }
    for (const extension of extensions) {
      const suffix = process.platform === "win32" ? extension.toLowerCase() : extension
      const candidate = path.resolve(directory, `docker${suffix}`)
      if (existsSync(candidate)) {
        return candidate
      }
    }
  }
  return undefined
}

export const buildSpawnDockerRunner = (config: DockerCliRunnerConfig): DockerCliRunner => {
  if (!path.isAbsolute(config.executable)) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `docker executable must be an absolute path: ${config.executable}`,
      "DockerSandboxBackend.buildSpawnDockerRunner",
    )
  }
  const env = buildDockerChildEnv(config.baseEnv ?? process.env, config.configDir)
  return {
    run: (args: ReadonlyArray<string>, options: DockerCliRunOptions): Promise<DockerCliResult> =>
      new Promise((resolve) => {
        const maxBytes = options.maxOutputBytes ?? DEFAULT_MAX_OUTPUT_BYTES
        const child = spawn(config.executable, [...args], {
          windowsHide: true,
          shell: false,
          env,
        })

        const stdoutChunks: Array<Buffer> = []
        const stderrChunks: Array<Buffer> = []
        let stdoutLen = 0
        let stderrLen = 0
        let truncated = false
        let timedOut = false
        let aborted = false
        let settled = false

        const appendChunk = (
          chunks: Array<Buffer>,
          currentLen: number,
          incoming: Buffer,
        ): number => {
          if (currentLen >= maxBytes) {
            truncated = true
            return currentLen
          }
          const remaining = maxBytes - currentLen
          if (incoming.length > remaining) {
            chunks.push(incoming.subarray(0, remaining))
            truncated = true
            return maxBytes
          }
          chunks.push(incoming)
          return currentLen + incoming.length
        }

        const killChild = (): void => {
          try {
            child.kill("SIGKILL")
          } catch (killErr: unknown) {
            void killErr
          }
        }

        const onAbort = (): void => {
          aborted = true
          killChild()
        }

        const timer = setTimeout(() => {
          timedOut = true
          killChild()
        }, options.timeoutMs)

        if (options.signal !== undefined) {
          if (options.signal.aborted) {
            onAbort()
          } else {
            options.signal.addEventListener("abort", onAbort, { once: true })
          }
        }

        const cleanup = (): void => {
          clearTimeout(timer)
          if (options.signal !== undefined) {
            options.signal.removeEventListener("abort", onAbort)
          }
        }

        const finish = (exitCode: number, spawnError?: string): void => {
          if (settled) {
            return
          }
          settled = true
          cleanup()
          const rawStdout = Buffer.concat(stdoutChunks).toString("utf8").trim()
          const rawStderr = Buffer.concat(stderrChunks).toString("utf8").trim()
          const suffix = truncated ? TRUNCATION_NOTICE : ""
          resolve({
            exitCode,
            stdout: rawStdout + (truncated && rawStdout.length > 0 ? suffix : ""),
            stderr: rawStderr + (truncated && rawStderr.length > 0 ? suffix : ""),
            timedOut,
            aborted,
            truncated,
            ...(spawnError !== undefined ? { spawnError } : {}),
          })
        }

        child.stdout?.on("data", (chunk: Buffer | string) => {
          const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk, "utf8")
          stdoutLen = appendChunk(stdoutChunks, stdoutLen, buf)
        })

        child.stderr?.on("data", (chunk: Buffer | string) => {
          const buf = Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk, "utf8")
          stderrLen = appendChunk(stderrChunks, stderrLen, buf)
        })

        child.on("error", (err: Error) => {
          finish(1, err.message)
        })

        child.on("close", (code: number | null) => {
          finish(code ?? (timedOut ? 124 : 1))
        })
      }),
  }
}

export class DockerSandboxBackend extends SandboxBackend {
  private readonly dockerContext: string
  private readonly containerImage: string
  private readonly pinnedRoot: PinnedAuthorizedRoot
  private readonly rootHandle: SnapshotSource
  private readonly stagingRoot: string | undefined
  private readonly runner: DockerCliRunner
  private readonly maxSnapshotEntries: number
  private readonly maxSnapshotBytes: number
  private readonly workspaceMountPath = "/workspace"
  private readonly invalidatedContainers = new Set<string>()
  private readonly retiredContainers = new Set<string>()
  private readonly leakedContainers = new Set<string>()
  private readonly activeContainers = new Map<string, OwnedContainer>()
  private readonly pendingRemovals = new Map<string, Promise<void>>()

  constructor(dockerContext: string, options: DockerSandboxBackendOptions) {
    super("docker")
    if (!CONTEXT_NAME_PATTERN.test(dockerContext)) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Invalid Docker context name: ${dockerContext}`,
        "DockerSandboxBackend.constructor",
      )
    }
    const image = options.image ?? PINNED_ALPINE_IMAGE
    if (!DIGEST_PINNED_IMAGE_PATTERN.test(image)) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Sandbox image must be pinned by @sha256 digest: ${image}`,
        "DockerSandboxBackend.constructor",
      )
    }
    if (!path.isAbsolute(options.authorizedWorkspaceRoot)) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `authorizedWorkspaceRoot must be an absolute host path: ${options.authorizedWorkspaceRoot}`,
        "DockerSandboxBackend.constructor",
      )
    }
    this.dockerContext = dockerContext
    this.containerImage = image
    rejectUnsafeRawPath(options.authorizedWorkspaceRoot, "Authorized workspace root", "DockerSandboxBackend.constructor")
    this.pinnedRoot = this.readAuthorizedRoot(path.resolve(options.authorizedWorkspaceRoot))
    this.stagingRoot = options.stagingRoot
    this.maxSnapshotEntries = options.maxSnapshotEntries ?? DEFAULT_MAX_SNAPSHOT_ENTRIES
    this.maxSnapshotBytes = options.maxSnapshotBytes ?? DEFAULT_MAX_SNAPSHOT_BYTES
    if (options.runner !== undefined) {
      this.runner = options.runner
    } else {
      if (options.dockerExecutable === undefined) {
        throw new SandboxError(
          SandboxErrorCode.PolicyViolation,
          "dockerExecutable is required when no DockerCliRunner is supplied; the docker CLI is never resolved from PATH",
          "DockerSandboxBackend.constructor",
        )
      }
      this.runner = buildSpawnDockerRunner({
        executable: options.dockerExecutable,
        ...(options.dockerConfigDir !== undefined ? { configDir: options.dockerConfigDir } : {}),
      })
    }
    // Keep the identity allocated for the lifetime of the backend.
    this.rootHandle = this.openPinnedRoot(true)
    pinnedRootHandles.register(this, this.rootHandle)
  }

  getDockerContext(): string {
    return this.dockerContext
  }

  getPinnedImage(): string {
    return this.containerImage
  }

  getAuthorizedWorkspaceRoot(): string {
    return this.pinnedRoot.configuredPath
  }

  /** Containers that survived a failed cleanup attempt and still need host reaping. */
  override getLeakedContainers(): ReadonlyArray<string> {
    return [...this.leakedContainers]
  }

  /**
   * Build the exact argument vector for `docker run` without executing it.
   * The mount source is always a host-owned writable working copy, never the host project.
   */
  buildCreateArgs(
    containerId: string,
    workingCopyPath: string,
    policy: SandboxSecurityPolicy,
  ): ReadonlyArray<string> {
    assertValidHostPolicy(policy, "DockerSandboxBackend.buildCreateArgs")
    if (!CONTAINER_ID_PATTERN.test(containerId)) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Invalid container ID: ${containerId}`,
        "DockerSandboxBackend.buildCreateArgs",
      )
    }
    if (policy.image !== this.containerImage) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Policy image ${policy.image} does not match pinned backend image ${this.containerImage}`,
        "DockerSandboxBackend.buildCreateArgs",
      )
    }
    if (!path.isAbsolute(workingCopyPath)) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Workspace working copy must be an absolute path: ${workingCopyPath}`,
        "DockerSandboxBackend.buildCreateArgs",
      )
    }
    if (workingCopyPath.includes(",") || workingCopyPath.includes("\0")) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        "Workspace working copy path contains a forbidden character",
        "DockerSandboxBackend.buildCreateArgs",
      )
    }

    return [
      "run",
      "-d",
      "--init",
      "--pull",
      "never",
      "--network",
      "none",
      "--user",
      policy.user,
      "--cap-drop",
      "ALL",
      "--security-opt",
      "no-new-privileges",
      "--read-only",
      ...TMPFS_ARGS,
      "--memory",
      `${policy.memoryLimitMb}m`,
      "--memory-swap",
      `${policy.memoryLimitMb}m`,
      "--cpus",
      `${policy.cpuLimit}`,
      "--pids-limit",
      `${policy.pidsLimit}`,
      "--name",
      containerId,
      "--workdir",
      this.workspaceMountPath,
      "--mount",
      `type=bind,source=${workingCopyPath},target=${this.workspaceMountPath}`,
      this.containerImage,
      "/bin/sh",
      "-c",
      "while true; do sleep 60; done",
    ]
  }

  /**
   * Build the exact argument vector for `docker exec` without shell interpolation.
   */
  buildExecArgs(
    containerId: string,
    command: ReadonlyArray<string>,
    cwd?: string,
  ): ReadonlyArray<string> {
    if (!CONTAINER_ID_PATTERN.test(containerId)) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Invalid container ID: ${containerId}`,
        "DockerSandboxBackend.buildExecArgs",
      )
    }
    const safeWorkdir = validateContainerWorkdir(cwd, this.workspaceMountPath)
    const validatedCmd = validateContainerCommand(command)
    return ["exec", "--workdir", safeWorkdir, containerId, ...validatedCmd]
  }

  async isAvailable(): Promise<boolean> {
    try {
      const infoRes = await this.runDockerCli(
        ["info", "--format", "{{.ServerVersion}}|{{json .SecurityOptions}}"],
        5000,
      )
      if (infoRes.exitCode !== 0) {
        return false
      }
      const separator = infoRes.stdout.indexOf("|")
      if (separator < 0) {
        return false
      }
      const rawOptions = infoRes.stdout.slice(separator + 1)
      let securityOptions: ReadonlyArray<string>
      try {
        const parsed = JSON.parse(rawOptions) as unknown
        if (!Array.isArray(parsed)) {
          return false
        }
        securityOptions = parsed.filter((entry): entry is string => typeof entry === "string")
      } catch (err: unknown) {
        void err
        return false
      }
      const seccomp = securityOptions.find((option) => option.startsWith("name=seccomp"))
      if (seccomp === undefined || /profile=unconfined/i.test(seccomp)) {
        return false
      }
      const imageRes = await this.runDockerCli(
        ["image", "inspect", this.containerImage, "--format", "{{.Id}}|{{json .RepoDigests}}"],
        5000,
      )
      return imageRes.exitCode === 0 && imageRes.stdout.includes("sha256:")
    } catch (err: unknown) {
      void err
      return false
    }
  }

  async provision(options: ProvisionOptions): Promise<ProvisionResult> {
    assertValidHostPolicy(options.policy, "DockerSandboxBackend.provision")
    if (!RUN_ID_PATTERN.test(options.runId)) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Invalid runId: ${options.runId}`,
        "DockerSandboxBackend.provision",
      )
    }

    const checkAbort = () => {
      if (options.signal?.aborted) {
        throw new SandboxError(SandboxErrorCode.Aborted, "Sandbox provisioning aborted", "DockerSandboxBackend.provision")
      }
    }
    checkAbort()
    this.assertPinnedAuthorizedRoot()
    const { canonicalTarget } = await authorizeWorkspaceDirectory(
      options.workspacePath,
      this.pinnedRoot.configuredPath,
      "DockerSandboxBackend.provision",
    )
    const containerId = `agent-run-${options.runId}-${randomUUID().slice(0, 8)}`
    const snapshot = await this.stageWorkspaceSnapshot(options.workspacePath, canonicalTarget)

    try {
      checkAbort()
      this.assertPinnedAuthorizedRoot()
    } catch (err: unknown) {
      await this.purgeSnapshot(snapshot.rootDir)
      throw err
    }
    this.activeContainers.set(containerId, {
      createdAt: Date.now(),
      policy: options.policy,
      runId: options.runId,
      workspace: {
        rootDir: snapshot.rootDir,
        baselineDir: snapshot.baselineDir,
        workingDir: snapshot.workingDir,
        requestedPath: options.workspacePath,
        canonicalTarget,
      },
    })

    try {
      const createArgs = this.buildCreateArgs(containerId, snapshot.workingDir, options.policy)
      // Let Docker finish creation before removal so the daemon cannot create a late container.
      const startRes = await this.runDockerCli(createArgs, 30_000, {
        maxOutputBytes: options.policy.maxOutputBytes,
      })
      if (!cliSucceeded(startRes)) {
        throw new Error(cliFailure(startRes))
      }

      checkAbort()
      await this.verifyProvisionedContainer(containerId, options.policy, snapshot)
      checkAbort()
      const createdAt = Date.now()

      const identity: SandboxContainerIdentity = {
        containerId,
        runId: options.runId,
        status: "running",
        createdAt,
        lastActivityAt: createdAt,
      }
      return {
        identity,
        endpoint: `container://${containerId}`,
      }
    } catch (err: unknown) {
      const leak = await this.removeContainerAfterFailure(containerId)
      const baseMessage = err instanceof Error ? err.message : String(err)
      if (leak !== undefined) {
        const leakedMessage = `${baseMessage} [leaked container ${containerId}: ${leak}]`
        throw new SandboxError(
          err instanceof SandboxError ? err.code : SandboxErrorCode.ProvisionFailed,
          leakedMessage,
          "DockerSandboxBackend.provision",
          containerId,
        )
      }
      if (err instanceof SandboxError) {
        throw err
      }
      throw new SandboxError(
        SandboxErrorCode.ProvisionFailed,
        `Failed to provision sandbox container: ${baseMessage}`,
        "DockerSandboxBackend.provision",
      )
    }
  }

  private readAuthorizedRoot(configuredPath: string): PinnedAuthorizedRoot {
    try {
      const stat = lstatSync(configuredPath, { bigint: true })
      if (!stat.isDirectory() || stat.isSymbolicLink()) throw new Error("expected a physical directory")
      const canonicalRoot = stripWindowsExtendedPrefix(realpathSync(configuredPath))
      if (normalizeForContainment(configuredPath) !== normalizeForContainment(canonicalRoot)) {
        throw new Error("authorized workspace root must not traverse a symlink or junction")
      }
      const canonicalStat = lstatSync(canonicalRoot, { bigint: true })
      if (canonicalStat.dev !== stat.dev || canonicalStat.ino !== stat.ino) {
        throw new Error("root identity changed during resolution")
      }
      return { configuredPath, canonicalRoot, dev: stat.dev, ino: stat.ino }
    } catch (err: unknown) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Authorized workspace root is unavailable or changed: ${String(err)}`,
        "DockerSandboxBackend.authorizedRoot",
      )
    }
  }

  private assertPinnedAuthorizedRoot(): void {
    const pinned = this.pinnedRoot
    const current = this.readAuthorizedRoot(pinned.configuredPath)
    if (current.dev !== pinned.dev || current.ino !== pinned.ino
      || normalizeForContainment(current.canonicalRoot) !== normalizeForContainment(pinned.canonicalRoot)) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        "Authorized workspace root identity changed or became a symlink/junction",
        "DockerSandboxBackend.authorizedRoot",
      )
    }
  }

  private openPinnedRoot(pin = false): SnapshotSource {
    const pinned = this.pinnedRoot
    try {
      const source = openSnapshotRoot(pinned.configuredPath, pin)
      try {
        const stat = source.stat()
        if (stat.dev !== pinned.dev || stat.ino !== pinned.ino) throw new Error("root identity changed")
        return source
      } catch (error: unknown) {
        source.close()
        throw error
      }
    } catch (error: unknown) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Authorized workspace root could not be opened: ${String(error)}`,
        "DockerSandboxBackend.authorizedRoot",
      )
    }
  }

  /**
   * Copy the authorized workspace into an immutable baseline snapshot, then
   * clone that host-owned snapshot into a writable working copy. The container
   * only ever mounts the working copy, so a directory swap in the authorized
   * root cannot redirect what the daemon mounts and the host project is never
   * mounted read-write.
   */
  private async stageWorkspaceSnapshot(
    requestedWorkspacePath: string,
    canonicalTarget: string,
  ): Promise<WorkspaceSnapshot> {
    const base = await this.ensureStagingRoot()
    const rootDir = await fs.mkdtemp(path.join(base, "snapshot-"))
    const baselineDir = path.join(rootDir, "baseline")
    const workingDir = path.join(rootDir, "working")
    const nonce = randomUUID()

    try {
      await fs.mkdir(baselineDir, { recursive: true, mode: 0o755 })
      this.assertPinnedAuthorizedRoot()
      try {
        await this.copySnapshotTree(canonicalTarget, baselineDir)
      } catch (err: unknown) {
        if (err instanceof SandboxError) throw err
        throw new SandboxError(
          SandboxErrorCode.PolicyViolation,
          `Workspace snapshot could not be verified: ${String(err)}`,
          "DockerSandboxBackend.stageWorkspaceSnapshot",
        )
      }
      this.assertPinnedAuthorizedRoot()
      if (process.platform !== "win32") {
        await this.setReadOnlyTree(baselineDir)
      }
      const rootLease = this.openPinnedRoot()
      try {
        await this.copyTrustedTree(baselineDir, workingDir, true)
      } finally {
        rootLease.close()
      }
      await fs.writeFile(path.join(workingDir, SNAPSHOT_NONCE_FILE), nonce, {
        encoding: "utf8",
        mode: 0o644,
      })

      // Detect a persistent directory swap between authorization and snapshot.
      const recheck = await authorizeWorkspaceDirectory(
        requestedWorkspacePath,
        this.pinnedRoot.configuredPath,
        "DockerSandboxBackend.stageWorkspaceSnapshot",
      )
      if (normalizeForContainment(recheck.canonicalTarget) !== normalizeForContainment(canonicalTarget)) {
        throw new SandboxError(
          SandboxErrorCode.PolicyViolation,
          "Workspace changed while the sandbox working copy was being created",
          "DockerSandboxBackend.stageWorkspaceSnapshot",
        )
      }

      const resolvedBaseline = stripWindowsExtendedPrefix(await fs.realpath(baselineDir))
      const resolvedWorking = stripWindowsExtendedPrefix(await fs.realpath(workingDir))
      if (!isContainedPath(base, resolvedBaseline) || !isContainedPath(base, resolvedWorking)) {
        throw new SandboxError(
          SandboxErrorCode.PolicyViolation,
          "Workspace working copy escaped the staging root",
          "DockerSandboxBackend.stageWorkspaceSnapshot",
        )
      }
      return { rootDir, baselineDir: resolvedBaseline, workingDir: resolvedWorking, nonce }
    } catch (err: unknown) {
      await this.purgeSnapshot(rootDir)
      throw err
    }
  }

  private async setReadOnlyTree(directory: string): Promise<void> {
    const entries = await fs.readdir(directory)
    for (const name of entries) {
      const fullPath = path.join(directory, name)
      const stat = await fs.lstat(fullPath)
      if (stat.isDirectory()) {
        await this.setReadOnlyTree(fullPath)
        await fs.chmod(fullPath, 0o555)
      } else if (stat.isFile()) {
        await fs.chmod(fullPath, 0o444)
      }
    }
    await fs.chmod(directory, 0o555)
  }

  private async copyTrustedTree(sourceDir: string, targetDir: string, makeWritable: boolean): Promise<void> {
    const context = "DockerSandboxBackend.copyTrustedTree"
    let entries = 0
    let bytes = 0
    await fs.mkdir(targetDir, { recursive: true, mode: 0o777 })
    if (makeWritable && process.platform !== "win32") {
      await fs.chmod(targetDir, 0o777)
    }
    const walk = async (source: string, target: string): Promise<void> => {
      const children = await fs.readdir(source)
      for (const name of children) {
        if (name === "." || name === ".." || name.includes("/") || name.includes("\\") || name.includes("\0")) {
          throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace snapshot contains an invalid entry name", context)
        }
        entries += 1
        if (entries > this.maxSnapshotEntries) {
          throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace snapshot exceeds the entry limit", context)
        }
        const sourcePath = path.join(source, name)
        const targetPath = path.join(target, name)
        const stat = await fs.lstat(sourcePath)
        if (stat.isSymbolicLink()) {
          throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace snapshot contains a symbolic link", context)
        }
        if (stat.isDirectory()) {
          await fs.mkdir(targetPath, { mode: 0o777 })
          if (makeWritable && process.platform !== "win32") {
            await fs.chmod(targetPath, 0o777)
          }
          await walk(sourcePath, targetPath)
          continue
        }
        if (!stat.isFile()) {
          throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace snapshot contains an unsupported entry", context)
        }
        bytes += stat.size
        if (bytes > this.maxSnapshotBytes) {
          throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace snapshot exceeds the byte limit", context)
        }
        const content = await fs.readFile(sourcePath)
        if (content.length !== stat.size) {
          throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace snapshot file changed", context)
        }
        await fs.writeFile(targetPath, content, { mode: makeWritable ? 0o666 : 0o644, flag: "wx" })
        if (makeWritable && process.platform !== "win32") {
          await fs.chmod(targetPath, 0o666)
        }
      }
    }
    try {
      await walk(sourceDir, targetDir)
    } catch (err: unknown) {
      if (err instanceof SandboxError) throw err
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Workspace working copy could not be created: ${String(err)}`,
        context,
      )
    }
  }

  private async ensureStagingRoot(): Promise<string> {
    const configured = this.stagingRoot
    const base = configured ?? path.join(tmpdir(), SNAPSHOT_ROOT_DIRECTORY)
    if (!path.isAbsolute(base)) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Sandbox staging root must be an absolute path: ${base}`,
        "DockerSandboxBackend.ensureStagingRoot",
      )
    }
    await fs.mkdir(base, { recursive: true, mode: 0o700 })
    const stat = await fs.lstat(base)
    if (!stat.isDirectory() || stat.isSymbolicLink()) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        "Sandbox staging root must be a physical directory",
        "DockerSandboxBackend.ensureStagingRoot",
      )
    }
    return stripWindowsExtendedPrefix(await fs.realpath(base))
  }

  private async copySnapshotTree(sourceDir: string, targetDir: string): Promise<void> {
    const context = "DockerSandboxBackend.copySnapshotTree"
    let entries = 0
    let bytes = 0
    const assertUnchanged = (source: SnapshotSource, before: ReturnType<SnapshotSource["stat"]>) => {
      this.assertPinnedAuthorizedRoot()
      const after = source.stat()
      if (after.modified !== before.modified || after.changed !== before.changed || after.size !== before.size) {
        throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace snapshot entry changed", context)
      }
    }

    const walk = async (directory: SnapshotSource, target: string, depth: number): Promise<void> => {
      if (depth > MAX_SNAPSHOT_DEPTH) {
        throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace snapshot exceeds maximum depth", context)
      }
      const initial = directory.stat()
      for (const entry of directory.children()) {
        if (++entries > this.maxSnapshotEntries) {
          throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace snapshot exceeds the entry limit", context)
        }
        this.assertPinnedAuthorizedRoot()
        const child = directory.open(entry.name, entry.directory)
        try {
          const stat = child.stat()
          if (stat.dev !== initial.dev || (entry.ino !== undefined && stat.ino !== entry.ino)) {
            throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace snapshot entry identity changed", context)
          }
          const destination = path.join(target, entry.name)
          if (entry.directory) {
            await fs.mkdir(destination, { mode: 0o755 })
            await walk(child, destination, depth + 1)
            continue
          }
          if (stat.size > BigInt(this.maxSnapshotBytes - bytes)) {
            throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace snapshot exceeds the byte limit", context)
          }
          // The extra byte detects a file growing past its verified size.
          const content = Buffer.alloc(Number(stat.size) + 1)
          let length = 0
          while (length < content.length) {
            const count = child.read(content, length)
            if (count === 0) break
            length += count
          }
          if (length !== Number(stat.size)) {
            throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace snapshot file size changed", context)
          }
          assertUnchanged(child, stat)
          await fs.writeFile(destination, content.subarray(0, length), { mode: 0o644, flag: "wx" })
          assertUnchanged(child, stat)
          bytes += length
        } finally {
          child.close()
        }
      }
      assertUnchanged(directory, initial)
    }

    const relative = path.relative(this.pinnedRoot.canonicalRoot, sourceDir)
    const held: SnapshotSource[] = []
    try {
      let directory = this.openPinnedRoot()
      held.push(directory)
      for (const name of relative.split(path.sep).filter(Boolean)) {
        this.assertPinnedAuthorizedRoot()
        const parent = directory
        directory = parent.open(name, true)
        held.push(directory)
        if (directory.stat().dev !== parent.stat().dev) {
          throw new SandboxError(SandboxErrorCode.PolicyViolation, "Workspace target crosses a filesystem", context)
        }
      }
      const ancestorStats = held.map((source) => ({ source, stat: source.stat() }))
      await walk(directory, targetDir, 0)
      for (const { source, stat } of ancestorStats) assertUnchanged(source, stat)
    } finally {
      for (const source of held.reverse()) source.close()
    }
  }

  private async purgeSnapshot(rootDir: string): Promise<void> {
    await fs.rm(rootDir, { recursive: true, force: true, maxRetries: 2 })
  }

  private async verifyProvisionedContainer(
    containerId: string,
    policy: SandboxSecurityPolicy,
    snapshot: WorkspaceSnapshot,
  ): Promise<void> {
    const inspectRes = await this.runDockerCli(["container", "inspect", containerId], 5000)
    if (inspectRes.exitCode !== 0 || inspectRes.stdout.length === 0) {
      throw new SandboxError(
        SandboxErrorCode.ProvisionFailed,
        `Failed to inspect provisioned container ${containerId}: ${inspectRes.stderr || inspectRes.stdout}`,
        "DockerSandboxBackend.verifyProvisionedContainer",
      )
    }

    let parsed: ReadonlyArray<DockerContainerInspect>
    try {
      parsed = JSON.parse(inspectRes.stdout) as ReadonlyArray<DockerContainerInspect>
    } catch (err: unknown) {
      throw new SandboxError(
        SandboxErrorCode.ProvisionFailed,
        `Invalid docker inspect JSON: ${err instanceof Error ? err.message : String(err)}`,
        "DockerSandboxBackend.verifyProvisionedContainer",
      )
    }

    const info = parsed[0]
    if (!info || info.State?.Running !== true) {
      throw new SandboxError(
        SandboxErrorCode.ProvisionFailed,
        `Provisioned container ${containerId} is not running`,
        "DockerSandboxBackend.verifyProvisionedContainer",
      )
    }

    const hostConfig = info.HostConfig
    const securityOpts = hostConfig?.SecurityOpt ?? []
    const capDrops = (hostConfig?.CapDrop ?? []).map((cap) => cap.toUpperCase())
    const seccompDisabled = securityOpts.some((opt) => /^seccomp=unconfined$/i.test(opt))
    const noNewPrivilegesDisabled = securityOpts.some((opt) => /^no-new-privileges:(false|0)$/i.test(opt))
    const noNewPrivilegesEnabled = securityOpts.some((opt) => /^no-new-privileges(:true)?$/i.test(opt))
    const expectedMemory = policy.memoryLimitMb * MIB
    const expectedNanoCpus = Math.round(policy.cpuLimit * 1_000_000_000)

    if (
      hostConfig?.NetworkMode !== "none" ||
      hostConfig.ReadonlyRootfs !== true ||
      !capDrops.includes("ALL") ||
      !noNewPrivilegesEnabled ||
      noNewPrivilegesDisabled ||
      seccompDisabled ||
      hostConfig.PidsLimit !== policy.pidsLimit ||
      hostConfig.Memory !== expectedMemory ||
      hostConfig.MemorySwap !== expectedMemory ||
      hostConfig.NanoCpus !== expectedNanoCpus ||
      info.Config?.User !== policy.user
    ) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Container ${containerId} failed host security verification`,
        "DockerSandboxBackend.verifyProvisionedContainer",
      )
    }

    const mounts = info.Mounts ?? []
    const bindMounts = mounts.filter((mount) => mount.Type === "bind")
    const workspaceMount = bindMounts[0]
    const mountSource = workspaceMount?.Source ?? ""
    const sourceInsideHostRoot =
      mountSource.length > 0 && isContainedPath(this.pinnedRoot.canonicalRoot, mountSource)
    const sourceMatchesWorkingCopy =
      mountSource.length > 0 &&
      normalizeForContainment(mountSource) === normalizeForContainment(snapshot.workingDir)
    if (
      bindMounts.length !== 1 ||
      workspaceMount === undefined ||
      workspaceMount.Destination !== this.workspaceMountPath ||
      workspaceMount.RW !== true ||
      mountSource.length === 0 ||
      sourceInsideHostRoot ||
      (process.platform !== "win32" && !sourceMatchesWorkingCopy)
    ) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Container ${containerId} must expose exactly one writable host-owned working copy bind mount`,
        "DockerSandboxBackend.verifyProvisionedContainer",
      )
    }
    const unexpectedMount = mounts.find(
      (mount) => mount.Type !== "bind" && mount.Type !== "tmpfs",
    )
    if (unexpectedMount) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Unexpected mount in ${containerId}: ${String(unexpectedMount.Destination)}`,
        "DockerSandboxBackend.verifyProvisionedContainer",
      )
    }

    // Prove the container sees the snapshot we staged, not a retargeted host path.
    const nonceRes = await this.runDockerCli(
      ["exec", containerId, "/bin/cat", `${this.workspaceMountPath}/${SNAPSHOT_NONCE_FILE}`],
      5000,
    )
    if (nonceRes.exitCode !== 0 || nonceRes.stdout.trim() !== snapshot.nonce) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Container ${containerId} is not serving the authorized workspace snapshot`,
        "DockerSandboxBackend.verifyProvisionedContainer",
      )
    }
    try {
      await fs.rm(path.join(snapshot.workingDir, SNAPSHOT_NONCE_FILE), { force: true })
    } catch (rmErr: unknown) {
      throw new SandboxError(
        SandboxErrorCode.ProvisionFailed,
        `Failed to remove snapshot nonce from working copy: ${rmErr instanceof Error ? rmErr.message : String(rmErr)}`,
        "DockerSandboxBackend.verifyProvisionedContainer",
      )
    }

    // Prove seccomp is active for this container rather than trusting policy text.
    const statusRes = await this.runDockerCli(
      ["exec", containerId, "/bin/cat", "/proc/self/status"],
      5000,
    )
    if (statusRes.exitCode !== 0 || !/Seccomp:\s*2/.test(statusRes.stdout)) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Container ${containerId} is not running under an active seccomp filter`,
        "DockerSandboxBackend.verifyProvisionedContainer",
      )
    }
    const tmpfs = await this.runDockerCli(["exec", containerId, "/bin/sh", "-c", TMPFS_CHECK], 5000)
    if (!verifyTmpfs(tmpfs)) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Container ${containerId} has unverified temporary storage mounts`,
        "DockerSandboxBackend.verifyProvisionedContainer",
      )
    }
  }

  private async removeContainerAfterFailure(containerId: string): Promise<string | undefined> {
    this.invalidatedContainers.add(containerId)
    let killError = ""
    try {
      const killed = await this.runDockerCli(["container", "kill", containerId], 10_000)
      if (!cliSucceeded(killed) && !isMissingOrStoppedContainerError(killed.stderr || killed.stdout)) {
        killError = cliFailure(killed)
      }
    } catch (err: unknown) {
      killError = String(err)
    }
    try {
      await this.dispose(containerId)
      return undefined
    } catch (err: unknown) {
      return [killError, String(err)].filter(Boolean).join("; ")
    }
  }

  private assertOwnedContainer(containerId: string, context: string): OwnedContainer {
    if (!CONTAINER_ID_PATTERN.test(containerId)) {
      throw new SandboxError(SandboxErrorCode.PolicyViolation, `Invalid container ID: ${containerId}`, context)
    }
    if (this.retiredContainers.has(containerId)) {
      throw new SandboxError(
        SandboxErrorCode.Disposed,
        `Sandbox container ${containerId} has been invalidated or disposed`,
        context,
      )
    }
    const owned = this.activeContainers.get(containerId)
    if (owned === undefined) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Sandbox container ${containerId} is not owned by this backend`,
        context,
      )
    }
    return owned
  }

  async execute(
    containerId: string,
    options: ExecuteOptions,
  ): Promise<SandboxExecutionResult> {
    const startMs = Date.now()
    const owned = this.assertOwnedContainer(containerId, "DockerSandboxBackend.execute")
    const checkInvalidated = () => {
      if (this.invalidatedContainers.has(containerId)) {
        throw new SandboxError(SandboxErrorCode.Disposed, `Sandbox container ${containerId} has been invalidated`)
      }
    }
    checkInvalidated()
    const policy = owned.policy
    const timeoutMs = Math.min(
      Math.max(100, options.timeoutMs ?? policy.commandTimeoutMs),
      policy.commandTimeoutMs,
    )
    const execArgs = this.buildExecArgs(containerId, options.command, options.cwd)

    if (options.signal?.aborted) {
      await this.dispose(containerId)
      throw new SandboxError(
        SandboxErrorCode.Aborted,
        "Sandbox execution aborted prior to start",
        "DockerSandboxBackend.execute",
      )
    }

    const inspectRes = await this.runDockerCli(
      ["container", "inspect", "--format", "{{.State.Running}}", containerId],
      5000,
    )
    if (inspectRes.exitCode !== 0 || inspectRes.stdout.trim() !== "true") {
      throw new SandboxError(
        SandboxErrorCode.ContainerNotFound,
        `Sandbox container ${containerId} is not running`,
        "DockerSandboxBackend.execute",
      )
    }
    checkInvalidated()
    if (options.deadlineAt !== undefined && Date.now() >= options.deadlineAt) {
      throw new SandboxError(SandboxErrorCode.TimeoutExceeded, "Sandbox lifetime expired before command start")
    }

    const execRes = await this.runDockerCli(execArgs, timeoutMs, {
      ...(options.signal !== undefined ? { signal: options.signal } : {}),
      maxOutputBytes: policy.maxOutputBytes,
    })
    const durationMs = Date.now() - startMs

    if (execRes.aborted || execRes.timedOut) {
      await this.dispose(containerId)
      if (execRes.aborted) {
        throw new SandboxError(
          SandboxErrorCode.Aborted,
          `Sandbox execution aborted for container ${containerId}`,
          "DockerSandboxBackend.execute",
        )
      }
      return {
        exitCode: 124,
        stdout: execRes.stdout,
        stderr: execRes.stderr || `Command execution exceeded ${timeoutMs}ms timeout`,
        durationMs,
        timedOut: true,
        ...(execRes.truncated ? { truncated: true } : {}),
      }
    }

    return {
      exitCode: execRes.exitCode,
      stdout: execRes.stdout,
      stderr: execRes.stderr,
      durationMs,
      timedOut: false,
      ...(execRes.truncated ? { truncated: true } : {}),
      ...(execRes.spawnError !== undefined ? { error: execRes.spawnError } : {}),
    }
  }

  async status(containerId: string): Promise<SandboxContainerStatus> {
    if (
      !CONTAINER_ID_PATTERN.test(containerId) ||
      this.retiredContainers.has(containerId) ||
      !this.activeContainers.has(containerId)
    ) {
      return { status: "disposed" }
    }
    const inspectRes = await this.runDockerCli(["container", "inspect", containerId], 5000)
    if (isDefinitiveMissingContainerInspect(inspectRes)) return { status: "disposed" }
    if (!cliSucceeded(inspectRes) || this.invalidatedContainers.has(containerId)) return { status: "failed" }
    try {
      const parsed = JSON.parse(inspectRes.stdout) as ReadonlyArray<DockerContainerInspect>
      const info = parsed[0]
      if (!info?.State) {
        return { status: "failed" }
      }
      if (info.State.Running) {
        return { status: "running" }
      }
      const exitCode = info.State.ExitCode
      return {
        status: exitCode === 0 ? "completed" : "failed",
        ...(exitCode !== undefined ? { exitCode } : {}),
      }
    } catch (err: unknown) {
      void err
      return { status: "failed" }
    }
  }

  async cancel(containerId: string): Promise<void> {
    if (this.retiredContainers.has(containerId)) return
    this.assertOwnedContainer(containerId, "DockerSandboxBackend.cancel")
    this.invalidatedContainers.add(containerId)
    const stopRes = await this.runDockerCli(["container", "kill", containerId], 10_000)
    if (
      stopRes.exitCode !== 0 &&
      !isMissingOrStoppedContainerError(stopRes.stderr || stopRes.stdout)
    ) {
      throw new SandboxError(
        SandboxErrorCode.ExecutionFailed,
        `Failed to terminate container ${containerId}: ${stopRes.stderr || stopRes.stdout}`,
        "DockerSandboxBackend.cancel",
      )
    }
  }

  async dispose(containerId: string): Promise<void> {
    if (!CONTAINER_ID_PATTERN.test(containerId) || this.retiredContainers.has(containerId)) return
    const pending = this.pendingRemovals.get(containerId)
    if (pending) return pending
    const owned = this.assertOwnedContainer(containerId, "DockerSandboxBackend.dispose")
    this.invalidatedContainers.add(containerId)
    const removal = (async () => {
      await Promise.resolve()
      await this.removeOwnedContainer(containerId, owned)
    })()
    this.pendingRemovals.set(containerId, removal)
    try {
      await removal
    } finally {
      this.pendingRemovals.delete(containerId)
    }
  }

  private async removeOwnedContainer(containerId: string, owned: OwnedContainer): Promise<void> {
    let removalError = ""
    try {
      const removed = await this.runDockerCli(["container", "rm", "-f", containerId], 10_000)
      if (!cliSucceeded(removed) && !isDefinitiveMissingContainerInspect(removed)
        && !(isNormalCliExit(removed) && /\bis not running\b/i.test(removed.stderr || removed.stdout))) {
        removalError = cliFailure(removed)
      }
    } catch (err: unknown) {
      removalError = String(err)
    }

    let inspectError = ""
    try {
      const verified = await this.runDockerCli(["container", "inspect", containerId], 5000)
      if (!isDefinitiveMissingContainerInspect(verified)) {
        inspectError = cliSucceeded(verified) ? "container remained present" : cliFailure(verified)
      }
    } catch (err: unknown) {
      inspectError = String(err)
    }
    if (removalError || inspectError) {
      this.leakedContainers.add(containerId)
      const detail = [removalError, inspectError].filter(Boolean).join("; ")
      throw new SandboxError(
        SandboxErrorCode.ExecutionFailed,
        `Failed to remove container ${containerId}: ${detail}`,
        "DockerSandboxBackend.dispose",
        containerId,
      )
    }
    if (owned.workspace !== undefined) {
      try {
        await this.purgeSnapshot(owned.workspace.rootDir)
      } catch (err: unknown) {
        this.leakedContainers.add(containerId)
        throw new SandboxError(
          SandboxErrorCode.ExecutionFailed,
          `Failed to purge working copy for container ${containerId}: ${String(err)}`,
          "DockerSandboxBackend.dispose",
          containerId,
        )
      }
    }
    this.leakedContainers.delete(containerId)
    this.activeContainers.delete(containerId)
    this.retiredContainers.add(containerId)
  }

  override async inspectWorkingCopyDiff(containerId: string): Promise<WorkspaceDiff> {
    const owned = this.assertOwnedContainer(containerId, "DockerSandboxBackend.inspectWorkingCopyDiff")
    if (this.invalidatedContainers.has(containerId)) {
      throw new SandboxError(SandboxErrorCode.Disposed, `Sandbox container ${containerId} has been invalidated`)
    }
    const workspace = owned.workspace
    if (workspace === undefined) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Sandbox container ${containerId} has no working copy`,
        "DockerSandboxBackend.inspectWorkingCopyDiff",
      )
    }
    return computeWorkspaceDiff({
      runId: owned.runId,
      baselineDir: workspace.baselineDir,
      workingDir: workspace.workingDir,
      limits: { maxEntries: this.maxSnapshotEntries, maxBytes: this.maxSnapshotBytes },
    })
  }

  override async applyApprovedWorkingCopyChanges(
    containerId: string,
    approval: ApprovedWorkspaceApply,
  ): Promise<ReadonlyArray<WorkspaceFileChange>> {
    const context = "DockerSandboxBackend.applyApprovedWorkingCopyChanges"
    const owned = this.assertOwnedContainer(containerId, context)
    if (this.invalidatedContainers.has(containerId)) {
      throw new SandboxError(SandboxErrorCode.Disposed, `Sandbox container ${containerId} has been invalidated`)
    }
    const workspace = owned.workspace
    if (workspace === undefined) {
      throw new SandboxError(SandboxErrorCode.PolicyViolation, `Sandbox container ${containerId} has no working copy`, context)
    }
    this.assertPinnedAuthorizedRoot()
    const current = await authorizeWorkspaceDirectory(
      workspace.requestedPath,
      this.pinnedRoot.configuredPath,
      context,
    )
    if (normalizeForContainment(current.canonicalTarget) !== normalizeForContainment(workspace.canonicalTarget)) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        "Workspace changed after the sandbox working copy was created",
        context,
      )
    }
    return applyApprovedWorkspaceChanges({
      runId: owned.runId,
      baselineDir: workspace.baselineDir,
      workingDir: workspace.workingDir,
      hostWorkspaceDir: workspace.canonicalTarget,
      approval,
      limits: { maxEntries: this.maxSnapshotEntries, maxBytes: this.maxSnapshotBytes },
    })
  }

  async verifyCapabilities(): Promise<CapabilityProbeResult[]> {
    const probes: Array<Promise<CapabilityProbeResult>> = [
      this.probeNonRoot(),
      this.probeNetworkIsolation(),
      this.probeReadOnlyRootfs(),
      this.probeCapabilityDropping(),
      this.probeNoNewPrivileges(),
      this.probeSeccomp(),
      this.probeResourceLimits(),
      this.probeBoundedTmpfs(),
      this.probeNoDockerSocket(),
      this.probeCompleteTermination(),
    ]
    return Promise.all(probes)
  }

  private async runIsolatedProbe(
    extraArgs: ReadonlyArray<string>,
    script: string,
    timeoutMs = 10_000,
  ): Promise<DockerCliResult> {
    return this.runDockerCli(
      [
        "run",
        "--rm",
        "--pull",
        "never",
        "--network",
        "none",
        "--user",
        "1000:1000",
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges",
        "--read-only",
        ...TMPFS_ARGS,
        "--memory",
        `${defaultSecurityPolicy.memoryLimitMb}m`,
        "--memory-swap",
        `${defaultSecurityPolicy.memoryLimitMb}m`,
        "--cpus",
        `${defaultSecurityPolicy.cpuLimit}`,
        "--pids-limit",
        `${defaultSecurityPolicy.pidsLimit}`,
        ...extraArgs,
        this.containerImage,
        "/bin/sh",
        "-c",
        script,
      ],
      timeoutMs,
    )
  }

  private async probeNonRoot(): Promise<CapabilityProbeResult> {
    const res = await this.runIsolatedProbe([], "id -u; id -g")
    const lines = res.stdout.split(/\r?\n/).map((line) => line.trim())
    const enforced = res.exitCode === 0 && lines[0] === "1000" && lines[1] === "1000"
    return {
      enforced,
      detail: enforced
        ? "Confirmed non-root execution (uid=1000, gid=1000)"
        : `FAIL: Non-root check failed (${res.stderr || res.stdout})`,
      rawOutput: res.stdout || res.stderr,
    }
  }

  private async probeNetworkIsolation(): Promise<CapabilityProbeResult> {
    const res = await this.runIsolatedProbe(
      [],
      "ip link show 2>/dev/null || cat /proc/net/dev; wget -T 2 -qO- http://1.1.1.1 2>&1 || echo NET_BLOCKED",
    )
    const onlyLoopback = !res.stdout.includes("eth0") && res.stdout.includes("NET_BLOCKED")
    return {
      enforced: onlyLoopback,
      detail: onlyLoopback
        ? "Confirmed --network none (no eth0 interface and outbound network failed)"
        : `FAIL: Unexpected network state (${res.stdout || res.stderr})`,
      rawOutput: res.stdout || res.stderr,
    }
  }

  private async probeReadOnlyRootfs(): Promise<CapabilityProbeResult> {
    const res = await this.runIsolatedProbe([], "touch /ro-probe-file 2>&1")
    const enforced =
      res.exitCode !== 0 &&
      (res.stdout.includes("Read-only file system") || res.stderr.includes("Read-only file system"))
    return {
      enforced,
      detail: enforced
        ? "Confirmed read-only root filesystem (EROFS)"
        : `FAIL: Root filesystem write did not fail with EROFS (${res.stdout || res.stderr})`,
      rawOutput: res.stdout || res.stderr,
    }
  }

  private async probeCapabilityDropping(): Promise<CapabilityProbeResult> {
    const res = await this.runIsolatedProbe(
      [],
      "grep -E '^Cap(Inh|Prm|Eff|Bnd|Amb):' /proc/self/status",
    )
    const zeroCaps =
      res.exitCode === 0 &&
      ["CapInh", "CapPrm", "CapEff", "CapBnd", "CapAmb"].every((key) =>
        new RegExp(`${key}:\\s+0000000000000000`).test(res.stdout),
      )
    return {
      enforced: zeroCaps,
      detail: zeroCaps
        ? "Confirmed all Linux capabilities dropped (0000000000000000)"
        : `FAIL: Non-zero capabilities found (${res.stdout || res.stderr})`,
      rawOutput: res.stdout || res.stderr,
    }
  }

  private async probeNoNewPrivileges(): Promise<CapabilityProbeResult> {
    const res = await this.runIsolatedProbe([], "grep '^NoNewPrivs:' /proc/self/status")
    const enforced = res.exitCode === 0 && /NoNewPrivs:\s+1/.test(res.stdout)
    return {
      enforced,
      detail: enforced
        ? "Confirmed NoNewPrivs: 1 in /proc/self/status"
        : `FAIL: NoNewPrivs not enforced (${res.stdout || res.stderr})`,
      rawOutput: res.stdout || res.stderr,
    }
  }

  private async probeSeccomp(): Promise<CapabilityProbeResult> {
    const res = await this.runIsolatedProbe(
      [],
      "grep -E '^Seccomp(_filters)?:' /proc/self/status; unshare -U /bin/true 2>&1; echo UNSHARE_EXIT=$?",
    )
    const seccompMode2 = /Seccomp:\s+2/.test(res.stdout)
    const hasFilter = /Seccomp_filters:\s+[1-9]/.test(res.stdout)
    const unshareBlocked =
      res.stdout.includes("Operation not permitted") && !res.stdout.includes("UNSHARE_EXIT=0")
    const enforced = res.exitCode === 0 && seccompMode2 && hasFilter && unshareBlocked
    return {
      enforced,
      detail: enforced
        ? "Confirmed Seccomp: 2 (filter mode) and user namespace unshare blocked (EPERM)"
        : `FAIL: Seccomp enforcement check failed (${res.stdout || res.stderr})`,
      rawOutput: res.stdout || res.stderr,
    }
  }

  private async probeResourceLimits(): Promise<CapabilityProbeResult> {
    const res = await this.runIsolatedProbe(
      [],
      "cat /sys/fs/cgroup/memory.max /sys/fs/cgroup/cpu.max /sys/fs/cgroup/pids.max",
    )
    const lines = res.stdout.split(/\r?\n/).map((line) => line.trim())
    const expectedMemory = String(defaultSecurityPolicy.memoryLimitMb * MIB)
    const expectedCpu = `${Math.round(defaultSecurityPolicy.cpuLimit * 100_000)} 100000`
    const expectedPids = String(defaultSecurityPolicy.pidsLimit)
    const enforced =
      res.exitCode === 0 &&
      lines[0] === expectedMemory &&
      lines[1] === expectedCpu &&
      lines[2] === expectedPids
    return {
      enforced,
      detail: enforced
        ? `Confirmed cgroup v2 limits (memory=${expectedMemory}, cpu=${expectedCpu}, pids=${expectedPids})`
        : `FAIL: Cgroup limits mismatch (${res.stdout || res.stderr})`,
      rawOutput: res.stdout || res.stderr,
    }
  }

  private async probeBoundedTmpfs(): Promise<CapabilityProbeResult> {
    const res = await this.runIsolatedProbe(
      [],
      `${TMPFS_CHECK} && echo tmp-ok > /tmp/probe.txt && cat /tmp/probe.txt`,
    )
    const enforced = verifyTmpfs(res) && res.stdout.trimEnd().endsWith("\ntmp-ok")
    return {
      enforced,
      detail: enforced
        ? "Confirmed bounded writable, noexec /tmp and /var/tmp tmpfs mounts"
        : "Could not verify bounded writable, noexec /tmp and /var/tmp tmpfs mounts",
      rawOutput: res.stdout || res.stderr,
    }
  }

  private async probeNoDockerSocket(): Promise<CapabilityProbeResult> {
    const res = await this.runIsolatedProbe(
      [],
      "test ! -e /var/run/docker.sock && echo NO_DOCKER_SOCK",
    )
    const enforced = res.exitCode === 0 && res.stdout.includes("NO_DOCKER_SOCK")
    return {
      enforced,
      detail: enforced
        ? "Confirmed /var/run/docker.sock is absent"
        : `FAIL: Docker socket check failed (${res.stdout || res.stderr})`,
      rawOutput: res.stdout || res.stderr,
    }
  }

  private async probeCompleteTermination(): Promise<CapabilityProbeResult> {
    const containerId = `agent-run-probe-${randomUUID().slice(0, 8)}`
    this.activeContainers.set(containerId, {
      createdAt: Date.now(),
      policy: defaultSecurityPolicy,
      runId: "probe",
      workspace: undefined,
    })
    const startRes = await this.runDockerCli(
      [
        "run",
        "-d",
        "--init",
        "--pull",
        "never",
        "--network",
        "none",
        "--user",
        "1000:1000",
        "--cap-drop",
        "ALL",
        "--security-opt",
        "no-new-privileges",
        "--read-only",
        "--name",
        containerId,
        this.containerImage,
        "/bin/sh",
        "-c",
        "sleep 30",
      ],
      10_000,
    )
    const leak = await this.removeContainerAfterFailure(containerId)
    if (!cliSucceeded(startRes)) {
      return {
        enforced: false,
        detail: `FAIL: Could not start termination probe container (${cliFailure(startRes)})${leak ? `; cleanup failed: ${leak}` : ""}`,
        rawOutput: cliFailure(startRes),
      }
    }
    if (leak !== undefined) {
      return {
        enforced: false,
        detail: `FAIL: Termination probe container leaked (${leak})`,
        rawOutput: leak,
      }
    }
    return {
      enforced: true,
      detail: "Confirmed container stopped, removed, and absent on inspect",
      rawOutput: "",
    }
  }

  private async runDockerCli(
    args: ReadonlyArray<string>,
    timeoutMs: number,
    options?: { readonly signal?: AbortSignal; readonly maxOutputBytes?: number },
  ): Promise<DockerCliResult> {
    return this.runner.run(["--context", this.dockerContext, ...args], {
      timeoutMs,
      ...(options?.signal !== undefined ? { signal: options.signal } : {}),
      ...(options?.maxOutputBytes !== undefined ? { maxOutputBytes: options.maxOutputBytes } : {}),
    })
  }
}

const isMissingOrStoppedContainerError = (text: string): boolean => {
  const lower = text.toLowerCase()
  return (
    lower.includes("no such container") ||
    lower.includes("is not running") ||
    lower.includes("not found")
  )
}

const isNormalCliExit = (result: DockerCliResult): boolean =>
  !result.timedOut && !result.aborted && result.spawnError === undefined

const cliSucceeded = (result: DockerCliResult): boolean =>
  isNormalCliExit(result) && result.exitCode === 0

const isDefinitiveMissingContainerInspect = (result: DockerCliResult): boolean =>
  isNormalCliExit(result) && result.exitCode !== 0
  && /\bno such (?:container|object)\b/i.test(result.stderr || result.stdout)

const cliFailure = (result: DockerCliResult): string => {
  if (result.spawnError) return result.spawnError
  if (result.stderr) return result.stderr
  if (result.stdout) return result.stdout
  if (result.timedOut) return "Docker command timed out"
  if (result.aborted) return "Docker command aborted"
  return `Docker exited with code ${result.exitCode}`
}
