import { createHash, randomUUID } from "node:crypto"
import { execFile, execFileSync, spawn } from "node:child_process"
import { existsSync, lstatSync, mkdirSync, readFileSync, renameSync, rmSync, unlinkSync, writeFileSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import type { Readable, Writable } from "node:stream"
import { FreehandAcpClient } from "./acp-client.ts"
import {
  createInferenceBridge,
  spawnWslRelayProcess,
  startHostRelayAdapter,
  type BridgeErrorCode,
  type BridgeServerOptions,
  type InferenceBridgeHandle,
  type ModelPricingAndLimitsSnapshot,
  type RelayProcessHandle,
  type RunLedger,
} from "./inference-bridge.ts"
import { TOOL_BRIDGE_ROUTE_PREFIX } from "./tool-bridge.ts"
import {
  FreehandAcpError,
  type AcpConfigureResult,
  type AcpInitializeResult,
  type AcpPromptBlock,
  type AcpPromptResult,
  type AcpSessionNewResult,
  type AcpSteerResult,
  type AcpQueueEditResult,
  type AcpQueueWithdrawResult,
  type OrderedSessionUpdate,
  type ToolCallSnapshot,
} from "./acp-contracts.ts"
import {
  FreehandLifecycleError,
  MAX_STARTUP_RECORD_BYTES,
  MAX_STDERR_RING_BYTES,
  parseInstallationManifest,
  parseLeaseRecord,
  parseWorkerConfig,
  transitionWorkerState,
  type DiagnosticCategory,
  type HarnessClock,
  type InstallationManifestV1,
  type LeaseChild,
  type LeaseOwner,
  type LeaseRecord,
  type LifecycleErrorCategory,
  type WorkerConfig,
  type WorkerConfigInput,
  type WorkerDiagnosticEntry,
  type WorkerOutcome,
  type WorkerState,
} from "./process-contracts.ts"
import { encodeCompactionOverride } from "./context-sync.ts"

export type { HarnessClock } from "./process-contracts.ts"

export interface SpawnedWorkerProcess {
  readonly pid: number
  readonly birthTime: string
  readonly wslBootId: string | null
  readonly processGroup: number | null
  readonly stdin: Writable
  readonly stdout: Readable
  readonly stderr: Readable
  readonly exitPromise: Promise<{ readonly code: number | null; readonly signal: string | null }>
}

export interface WorkerLeaseAcquisition {
  readonly acquired: true
  readonly owner: LeaseOwner
  readonly release: () => Promise<void>
}

export interface WorkerLeaseDenied {
  readonly acquired: false
  readonly reason: string
}

export interface ProcessIdentitySnapshot {
  readonly pid: number
  readonly birthTime: string
  readonly wslBootId: string | null
  readonly processGroup: number | null
}

export interface WorkerLeaseStore {
  acquire(homeKey: string, generation: string): Promise<WorkerLeaseAcquisition | WorkerLeaseDenied>
  readRecovery(homeKey: string): Promise<LeaseRecord | null>
  writeRecovery(homeKey: string, record: LeaseRecord): Promise<void>
  deleteRecovery(homeKey: string): Promise<void>
  inspectProcess(target: { readonly platform: "windows" | "linux"; readonly pid: number; readonly distro?: string }): Promise<ProcessIdentitySnapshot | null>
  terminateLinuxGroup(distro: string, user: string, processGroup: number): Promise<void>
  terminateWindowsTree(pid: number): Promise<void>
}

export interface BridgeStartupRuntime {
  readonly relayOrigin: string
  readonly workerGrant: string
  readonly relayChild?: LeaseChild
  readonly bridge?: InferenceBridgeHandle
  /** Worker-visible tool bridge base URL; defaults to relay origin plus the tool route prefix. */
  readonly toolBridgeUrl?: string
  readonly onWorkerReady?: () => void
  readonly onOutOfBandAbort?: (sessionId: string) => void
  readonly onSavedRouteVerify?: (sessionId: string, cwd: string) => Promise<void> | void
  readonly revokeAndClose: () => Promise<void>
}

export interface BridgeCompositionOptions {
  readonly hostSessionSecret: string
  readonly trustedBifrostBaseUrl: string
  readonly resolveCredential: BridgeServerOptions["resolveCredential"]
  readonly snapshot: BridgeServerOptions["snapshot"]
  readonly ceilings: BridgeServerOptions["ceilings"]
  readonly runId: string
  readonly existingLedger?: RunLedger
  readonly fetchImpl?: typeof globalThis.fetch
  readonly realWorkerTextOnly?: boolean
  readonly spawnRelayProcess?: (spec: {
    readonly wslExe: string
    readonly distro: string
    readonly user: string
    readonly linuxInterpreter: string
    readonly relayScriptWslPath: string
  }) => RelayProcessHandle
  readonly onTerminalTurnAbort?: (reasonCode: BridgeErrorCode) => void
  readonly onGatewayDispatch?: () => void
  readonly verifySavedSessionRoute?: (sessionId: string, cwd: string) => Promise<void> | void
}

export interface WorkerDependencies {
  readonly clock?: HarnessClock
  readonly generateId?: () => string
  readonly baseEnv?: Readonly<Record<string, string | undefined>>
  readonly loadTrustedManifest?: (manifestPath: string, expectedSha256: string) => Promise<{
    readonly manifest: InstallationManifestV1
    readonly manifestJson: string
    readonly manifestSha256: string
  }>
  readonly verifyFilesystemAndOwnership?: (req: {
    readonly windowsDataRoot: string
    readonly linuxDataRoot: string
    readonly linuxCwd: string
    readonly linuxUser: string
    readonly distro: string
    readonly homeId: string
  }) => Promise<void>
  readonly verifyInstallationArtifacts?: (manifest: InstallationManifestV1, config: WorkerConfig) => Promise<void>
  readonly leaseStore?: WorkerLeaseStore
  readonly spawnWorkerProcess?: (spec: {
    readonly executable: string
    readonly argv: ReadonlyArray<string>
    readonly env: Readonly<Record<string, string | undefined>>
    readonly config: WorkerConfig
  }) => SpawnedWorkerProcess
  readonly setupBridge?: (
    config: WorkerConfig,
    generation: string,
    toolBridge?: { readonly url: string; readonly token: string },
  ) => Promise<BridgeStartupRuntime>
  readonly bridge?: BridgeCompositionOptions
  /** Host tool bridge endpoint and per-run bearer token (016B); absent disables bash fail-closed. */
  readonly toolBridge?: { readonly url: string; readonly token: string }
}

export interface WorkerHandle {
  readonly generation: string
  readonly state: WorkerState
  readonly identity: AcpInitializeResult
  readonly diagnostics: ReadonlyArray<WorkerDiagnosticEntry>
  readonly closed: Promise<WorkerOutcome>
  sessionNew(params: { readonly cwd: string; readonly mcpServers?: ReadonlyArray<unknown> }, signal?: AbortSignal): Promise<AcpSessionNewResult>
  sessionLoad(params: { readonly sessionId: string; readonly cwd: string; readonly mcpServers?: ReadonlyArray<unknown> }, signal?: AbortSignal): Promise<Record<string, never>>
  sessionPrompt(params: { readonly sessionId: string; readonly prompt: ReadonlyArray<AcpPromptBlock> }, signal?: AbortSignal): Promise<AcpPromptResult>
  sessionSteer(params: { readonly sessionId: string; readonly text: string; readonly mode?: "steer" | "queue" }, signal?: AbortSignal): Promise<AcpSteerResult>
  sessionQueueEdit(
    params: { readonly sessionId: string; readonly queueId: string; readonly text: string; readonly mode?: "steer" | "queue" },
    signal?: AbortSignal,
  ): Promise<AcpQueueEditResult>
  sessionQueueWithdraw(
    params: { readonly sessionId: string; readonly queueId?: string; readonly text?: string },
    signal?: AbortSignal,
  ): Promise<AcpQueueWithdrawResult>
  sessionRepinModel(
    params: {
      readonly sessionId: string
      readonly model: string
      readonly snapshot: ModelPricingAndLimitsSnapshot
      readonly reasoningEffort?: string
    },
    signal?: AbortSignal,
  ): Promise<AcpConfigureResult>
  sessionCancel(sessionId: string): Promise<void>
  subscribeUpdates(sessionId: string, listener: (update: OrderedSessionUpdate) => Promise<void> | void): () => void
  getToolSnapshot(sessionId: string, toolCallId: string): ToolCallSnapshot | null
  stop(): Promise<WorkerOutcome>
}

const defaultClock: HarnessClock = {
  now: () => Date.now(),
  setTimeout: (cb, ms) => globalThis.setTimeout(cb, ms),
  clearTimeout: (handle) => globalThis.clearTimeout(handle),
}

const ALLOWED_WINDOWS_ENV_KEYS = new Set([
  "SYSTEMROOT",
  "SystemRoot",
  "COMSPEC",
  "ComSpec",
  "TEMP",
  "TMP",
  "PATHEXT",
  "WINDIR",
  "windir",
])

const FORBIDDEN_DIAGNOSTIC_PATTERNS: ReadonlyArray<RegExp> = [
  /sk-[A-Za-z0-9_-]{8,}/,
  /syn-[A-Za-z0-9_-]{8,}/,
  /vk-[A-Za-z0-9_-]{8,}/,
  /Bearer\s+[A-Za-z0-9._-]{8,}/i,
  /OPENAGENT_WORKER_GRANT/i,
  /OPENAGENT_SIDECAR_TOKEN/i,
]

function sha256Hex(data: Buffer | string): string {
  return createHash("sha256").update(data).digest("hex")
}

function buildSanitizedSpawnEnv(baseEnv: Readonly<Record<string, string | undefined>>): Record<string, string> {
  const clean: Record<string, string> = {}
  for (const [key, value] of Object.entries(baseEnv)) {
    if (value !== undefined && ALLOWED_WINDOWS_ENV_KEYS.has(key)) {
      clean[key] = value
    }
  }
  clean.OPENAGENT_BRIDGE_MODE = "1"
  return clean
}

function encodeStartupRecord(payload: Record<string, unknown>): Buffer {
  const body = Buffer.from(JSON.stringify(payload), "utf8")
  if (body.byteLength > MAX_STARTUP_RECORD_BYTES) {
    throw new Error(`Private startup record exceeds ${MAX_STARTUP_RECORD_BYTES} bytes`)
  }
  const framed = Buffer.allocUnsafe(4 + body.byteLength)
  framed.writeUInt32BE(body.byteLength, 0)
  body.copy(framed, 4)
  return framed
}

function toWslMountPath(winPath: string): string {
  const normalized = resolve(winPath)
  const drive = normalized[0]?.toLowerCase() ?? "c"
  const rest = normalized.slice(2).replaceAll("\\", "/")
  return `/mnt/${drive}${rest}`
}

function shellQuote(arg: string): string {
  return `'${arg.replaceAll("'", "'\"'\"'")}'`
}

function execFileAsync(file: string, args: ReadonlyArray<string>): Promise<{ readonly stdout: string; readonly stderr: string }> {
  return new Promise((resolvePromise, rejectPromise) => {
    execFile(file, [...args], { encoding: "utf8", windowsHide: true }, (error, stdout, stderr) => {
      if (error) {
        rejectPromise(new Error(stderr || error.message, { cause: error }))
        return
      }
      resolvePromise({ stdout, stderr })
    })
  })
}

async function defaultLoadTrustedManifest(manifestPath: string, expectedSha256: string) {
  const stats = lstatSync(manifestPath)
  if (!stats.isFile() || stats.isSymbolicLink()) {
    throw new Error("Trusted installation manifest must be a regular non-symlink file")
  }
  const manifestJson = readFileSync(manifestPath, "utf8")
  const actualSha = sha256Hex(Buffer.from(manifestJson, "utf8"))
  if (actualSha !== expectedSha256) {
    throw new Error("Installation manifest SHA-256 pin mismatch")
  }
  const manifest = parseInstallationManifest(JSON.parse(manifestJson))
  return { manifest, manifestJson, manifestSha256: actualSha }
}

function protectWindowsDirectory(dirPath: string): void {
  mkdirSync(dirPath, { recursive: true })
  const stats = lstatSync(dirPath)
  if (!stats.isDirectory() || stats.isSymbolicLink()) {
    throw new Error(`Unsafe Windows directory: ${dirPath}`)
  }
  if (process.platform === "win32") {
    const sysDir = join(process.env.SystemRoot ?? "C:\\Windows", "System32")
    const identity = execFileSync(join(sysDir, "whoami.exe"), ["/user", "/fo", "csv", "/nh"], {
      encoding: "utf8",
      windowsHide: true,
    })
    const sid = /,"(S-1-(?:\d+-)*\d+)"/.exec(identity)?.[1]
    if (!sid) {
      throw new Error("Unable to determine Windows owner SID for ACL hardening")
    }
    execFileSync(join(sysDir, "icacls.exe"), [dirPath, "/inheritance:r", "/grant:r", `*${sid}:(OI)(CI)F`], {
      windowsHide: true,
      stdio: "pipe",
    })
  }
}

async function defaultVerifyFilesystemAndOwnership(req: {
  readonly windowsDataRoot: string
  readonly linuxDataRoot: string
  readonly linuxCwd: string
  readonly linuxUser: string
  readonly distro: string
  readonly homeId: string
}): Promise<void> {
  protectWindowsDirectory(req.windowsDataRoot)
  const winHome = join(req.windowsDataRoot, req.homeId)
  protectWindowsDirectory(winHome)

  const wslExe = join(process.env.SystemRoot ?? "C:\\Windows", "System32", "wsl.exe")
  const linuxHome = `${req.linuxDataRoot.replace(/\/+$/, "")}/${req.homeId}`
  const script = [
    "set -euo pipefail",
    `uid=$(/usr/bin/id -u)`,
    `[ "$uid" != "0" ] || { echo "WSL user must not be root" >&2; exit 11; }`,
    `[ -d ${shellQuote(req.linuxCwd)} ] && [ ! -L ${shellQuote(req.linuxCwd)} ] || { echo "Unsafe linuxCwd" >&2; exit 12; }`,
    `mkdir -p ${shellQuote(req.linuxDataRoot)} ${shellQuote(linuxHome)}`,
    `chmod 700 ${shellQuote(req.linuxDataRoot)} ${shellQuote(linuxHome)}`,
    `[ ! -L ${shellQuote(req.linuxDataRoot)} ] && [ ! -L ${shellQuote(linuxHome)} ] || { echo "Symlink data root forbidden" >&2; exit 13; }`,
  ].join("; ")

  await execFileAsync(wslExe, ["-d", req.distro, "-u", req.linuxUser, "--exec", "/usr/bin/bash", "-c", script])
}

async function defaultVerifyInstallationArtifacts(manifest: InstallationManifestV1, config: WorkerConfig): Promise<void> {
  const verifyWinSha = (filePath: string, expected: string): void => {
    const st = lstatSync(filePath)
    if (!st.isFile() || st.isSymbolicLink()) {
      throw new Error(`Expected regular Windows artifact: ${filePath}`)
    }
    const digest = sha256Hex(readFileSync(filePath))
    if (digest !== expected) {
      throw new Error(`Artifact SHA-256 mismatch for ${filePath}`)
    }
  }

  verifyWinSha(manifest.executables.wsl.path, manifest.executables.wsl.sha256)
  verifyWinSha(manifest.executables.taskkill.path, manifest.executables.taskkill.sha256)
  verifyWinSha(manifest.executables.leaseInterpreter.path, manifest.executables.leaseInterpreter.sha256)

  const linuxChecks: Array<{ readonly path: string; readonly sha256: string }> = [
    manifest.executables.linuxInterpreter,
    manifest.executables.freehandEntry,
  ]
  for (const [filePath, digest] of Object.entries(manifest.files)) {
    if (filePath.startsWith("/")) {
      linuxChecks.push({ path: filePath, sha256: digest })
    } else {
      verifyWinSha(filePath, digest)
    }
  }

  const checkLines = linuxChecks.map(
    (item) =>
      `actual=$(/usr/bin/sha256sum ${shellQuote(item.path)} | /usr/bin/awk '{print $1}'); [ "$actual" = ${shellQuote(item.sha256)} ] || { echo "Hash mismatch: ${item.path}" >&2; exit 21; }`,
  )
  await execFileAsync(manifest.executables.wsl.path, [
    "-d",
    config.distro,
    "-u",
    config.user,
    "--exec",
    "/usr/bin/bash",
    "-c",
    `set -euo pipefail; ${checkLines.join("; ")}`,
  ])
}

function createDefaultLeaseStore(manifest: InstallationManifestV1, config: WorkerConfig): WorkerLeaseStore {
  const homeDir = join(config.dataRoot.windows, config.homeId)
  const leaseLockPath = (homeKey: string): string => join(config.dataRoot.windows, homeKey, "worker.lease.lock")
  const recoveryPath = (homeKey: string): string => join(config.dataRoot.windows, homeKey, "worker.recovery.json")
  const leaseScript = Object.keys(manifest.files).find((p) => p.endsWith("worker_lease.ps1"))
  if (!leaseScript) {
    throw new FreehandLifecycleError("UNSAFE_INSTALLATION", "InstallationManifest missing worker_lease.ps1", {
      generation: "pre-acquire",
      elapsedMs: 0,
    })
  }

  return {
    acquire: async (homeKey, _generation) => {
      protectWindowsDirectory(dirname(leaseLockPath(homeKey)))
      const child = spawn(
        manifest.executables.leaseInterpreter.path,
        ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File", leaseScript, "-LeasePath", leaseLockPath(homeKey)],
        { windowsHide: true, shell: false, stdio: ["pipe", "pipe", "pipe"] },
      )

      return new Promise((resolveAcquire) => {
        let settled = false
        let stdoutBuf = ""
        const onData = (chunk: Buffer): void => {
          stdoutBuf += chunk.toString("utf8")
          const nl = stdoutBuf.indexOf("\n")
          if (nl < 0) return
          const line = stdoutBuf.slice(0, nl).trim()
          try {
            const parsed = JSON.parse(line) as { readonly ready?: boolean; readonly pid?: number; readonly birthTime?: string }
            if (parsed.ready === true && typeof parsed.pid === "number" && typeof parsed.birthTime === "string") {
              settled = true
              cleanup()
              resolveAcquire({
                acquired: true,
                owner: { pid: parsed.pid, birthTime: parsed.birthTime },
                release: async () => {
                  try {
                    child.stdin.end()
                  } catch (error: unknown) {
                    void error
                  }
                  await new Promise<void>((res) => {
                    const timer = globalThis.setTimeout(() => {
                      try {
                        execFileSync(manifest.executables.taskkill.path, ["/PID", String(parsed.pid), "/T", "/F"], {
                          windowsHide: true,
                          stdio: "ignore",
                        })
                      } catch (error: unknown) {
                        void error
                      }
                      res()
                    }, 1_500)
                    child.once("exit", () => {
                      globalThis.clearTimeout(timer)
                      res()
                    })
                  })
                },
              })
            }
          } catch (error: unknown) {
            void error
          }
        }
        const onExit = (): void => {
          if (settled) return
          settled = true
          cleanup()
          resolveAcquire({ acquired: false, reason: "Exclusive OS lease is held by another worker" })
        }
        const cleanup = (): void => {
          child.stdout.off("data", onData)
          child.off("exit", onExit)
        }
        child.stdout.on("data", onData)
        child.once("exit", onExit)
      })
    },
    readRecovery: async (homeKey) => {
      const target = recoveryPath(homeKey)
      if (!existsSync(target)) return null
      const raw = JSON.parse(readFileSync(target, "utf8")) as unknown
      return parseLeaseRecord(raw)
    },
    writeRecovery: async (homeKey, record) => {
      protectWindowsDirectory(homeDir)
      const target = recoveryPath(homeKey)
      const tmp = `${target}.${process.pid}.${Date.now()}.tmp`
      writeFileSync(tmp, JSON.stringify(record, null, 2), { encoding: "utf8", mode: 0o600 })
      renameSync(tmp, target)
    },
    deleteRecovery: async (homeKey) => {
      const target = recoveryPath(homeKey)
      try {
        if (existsSync(target)) unlinkSync(target)
      } catch (error: unknown) {
        void error
      }
    },
    inspectProcess: async (target) => {
      if (target.platform === "windows") {
        try {
          process.kill(target.pid, 0)
          const out = await execFileAsync(manifest.executables.leaseInterpreter.path, [
            "-NoProfile",
            "-Command",
            `(Get-Process -Id ${target.pid} -ErrorAction Stop).StartTime.ToUniversalTime().ToString('o')`,
          ])
          return { pid: target.pid, birthTime: out.stdout.trim(), wslBootId: null, processGroup: null }
        } catch {
          return null
        }
      }
      try {
        const out = await execFileAsync(manifest.executables.wsl.path, [
          "-d",
          target.distro ?? config.distro,
          "-u",
          config.user,
          "--exec",
          "/usr/bin/bash",
          "-c",
          `if [ -r /proc/${target.pid}/stat ]; then boot=$(cat /proc/sys/kernel/random/boot_id); stat=$(cat /proc/${target.pid}/stat); echo "$boot|$stat"; fi`,
        ])
        const trimmed = out.stdout.trim()
        if (!trimmed) return null
        const [bootId, statLine] = trimmed.split("|")
        const fields = (statLine ?? "").split(")")[1]?.trim().split(/\s+/) ?? []
        const pgid = Number.parseInt(fields[2] ?? "", 10)
        const startTicks = fields[19] ?? "0"
        return {
          pid: target.pid,
          birthTime: startTicks,
          wslBootId: bootId ?? null,
          processGroup: Number.isInteger(pgid) ? pgid : null,
        }
      } catch {
        return null
      }
    },
    terminateLinuxGroup: async (distro, user, processGroup) => {
      await execFileAsync(manifest.executables.wsl.path, [
        "-d",
        distro,
        "-u",
        user,
        "--exec",
        "/usr/bin/kill",
        "-KILL",
        `-${processGroup}`,
      ]).catch(() => undefined)
    },
    terminateWindowsTree: async (pid) => {
      await execFileAsync(manifest.executables.taskkill.path, ["/PID", String(pid), "/T", "/F"]).catch(() => undefined)
    },
  }
}

function defaultSpawnWorkerProcess(
  spec: {
    readonly executable: string
    readonly argv: ReadonlyArray<string>
    readonly env: Readonly<Record<string, string | undefined>>
    readonly config: WorkerConfig
  },
): SpawnedWorkerProcess {
  const child = spawn(spec.executable, [...spec.argv], {
    windowsHide: true,
    shell: false,
    env: spec.env as NodeJS.ProcessEnv,
    stdio: ["pipe", "pipe", "pipe"],
  })
  const pid = child.pid ?? 0
  if (pid <= 0 || !child.stdin || !child.stdout || !child.stderr) {
    throw new Error("Failed spawning worker child pipes")
  }
  const exitPromise = new Promise<{ readonly code: number | null; readonly signal: string | null }>((resolveExit) => {
    child.once("exit", (code, signal) => resolveExit({ code, signal: signal ?? null }))
  })
  return {
    pid,
    birthTime: new Date().toISOString(),
    wslBootId: null,
    processGroup: null,
    stdin: child.stdin,
    stdout: child.stdout,
    stderr: child.stderr,
    exitPromise,
  }
}

class BoundedDiagnosticRing {
  private readonly entries: Array<WorkerDiagnosticEntry> = []
  private byteEstimate = 2 // "[]"
  private pendingLine = ""

  pushChunk(chunkText: string, timestampMs: number): void {
    const combined = this.pendingLine + chunkText
    const lines = combined.split(/\r?\n/)
    this.pendingLine = lines.pop() ?? ""

    if (this.pendingLine.length > 4096) {
      this.record("stderr-truncated", timestampMs)
      this.pendingLine = ""
    }

    for (const line of lines) {
      if (line.length === 0) continue
      const redacted = FORBIDDEN_DIAGNOSTIC_PATTERNS.some((re) => re.test(line))
      this.record(redacted ? "stderr-secret-redacted" : "stderr-line", timestampMs)
    }
  }

  flush(timestampMs: number): void {
    if (this.pendingLine.length > 0) {
      const redacted = FORBIDDEN_DIAGNOSTIC_PATTERNS.some((re) => re.test(this.pendingLine))
      this.record(redacted ? "stderr-secret-redacted" : "stderr-line", timestampMs)
      this.pendingLine = ""
    }
  }

  record(category: DiagnosticCategory, timestampMs: number): void {
    const last = this.entries[this.entries.length - 1]
    if (last !== undefined && last.category === category) {
      const updated: WorkerDiagnosticEntry = {
        category,
        timestampMs,
        count: last.count + 1,
      }
      const delta = Buffer.byteLength(JSON.stringify(updated), "utf8") - Buffer.byteLength(JSON.stringify(last), "utf8")
      this.entries[this.entries.length - 1] = updated
      this.byteEstimate += delta
    } else {
      const entry: WorkerDiagnosticEntry = { category, timestampMs, count: 1 }
      const entryBytes = Buffer.byteLength(JSON.stringify(entry), "utf8") + (this.entries.length > 0 ? 1 : 0)
      this.entries.push(entry)
      this.byteEstimate += entryBytes
    }

    while (this.byteEstimate > MAX_STDERR_RING_BYTES && this.entries.length > 1) {
      const dropped = this.entries.shift()!
      this.byteEstimate -= Buffer.byteLength(JSON.stringify(dropped), "utf8") + 1
    }
  }

  snapshot(): ReadonlyArray<WorkerDiagnosticEntry> {
    return [...this.entries]
  }
}

export async function startWorker(
  rawConfig: WorkerConfigInput,
  deps: WorkerDependencies = {},
  signal?: AbortSignal,
): Promise<WorkerHandle> {
  const clock = deps.clock ?? defaultClock
  const generateId = deps.generateId ?? (() => randomUUID())
  const generation = generateId()
  const startedAtMs = clock.now()

  let config: WorkerConfig
  try {
    config = parseWorkerConfig(rawConfig)
  } catch (error: unknown) {
    throw new FreehandLifecycleError("INVALID_CONFIG", error instanceof Error ? error.message : "Invalid worker config", {
      generation,
      elapsedMs: clock.now() - startedAtMs,
      cause: error,
    })
  }

  if (signal?.aborted) {
    throw new FreehandLifecycleError("CANCELLED", "Worker startup cancelled before acquisition", {
      generation,
      elapsedMs: clock.now() - startedAtMs,
    })
  }

  let state: WorkerState = "idle"
  const ring = new BoundedDiagnosticRing()
  let lease: WorkerLeaseAcquisition | null = null
  let child: SpawnedWorkerProcess | null = null
  let acpClient: FreehandAcpClient | null = null
  let bridgeRuntime: BridgeStartupRuntime | null = null
  let resolvedOutcome: WorkerOutcome | null = null
  let settleClosed!: (outcome: WorkerOutcome) => void
  const closed = new Promise<WorkerOutcome>((resolveClosed) => {
    settleClosed = resolveClosed
  })

  const elapsed = (): number => clock.now() - startedAtMs

  const loadManifest = async (): Promise<InstallationManifestV1> => {
    try {
      if (deps.loadTrustedManifest) {
        const loaded = await deps.loadTrustedManifest(
          config.manifestPath ?? "",
          config.trustedManifestPinSha256,
        )
        if (loaded.manifestSha256 !== config.trustedManifestPinSha256) {
          throw new Error("Manifest digest mismatch")
        }
        return loaded.manifest
      }
      if (config.manifestPath !== null) {
        const loaded = await defaultLoadTrustedManifest(config.manifestPath, config.trustedManifestPinSha256)
        return loaded.manifest
      }
      const inlineJson = JSON.stringify(config.manifest)
      if (sha256Hex(inlineJson) !== config.trustedManifestPinSha256) {
        throw new Error("Inline manifest pin mismatch")
      }
      return config.manifest!
    } catch (error: unknown) {
      throw new FreehandLifecycleError(
        "UNSAFE_INSTALLATION",
        error instanceof Error ? error.message : "Manifest verification failed",
        { generation, elapsedMs: elapsed(), cause: error },
      )
    }
  }

  const manifest = await loadManifest()

  try {
    if (deps.verifyInstallationArtifacts) {
      await deps.verifyInstallationArtifacts(manifest, config)
    } else {
      await defaultVerifyInstallationArtifacts(manifest, config)
    }
  } catch (error: unknown) {
    throw new FreehandLifecycleError(
      "UNSAFE_INSTALLATION",
      error instanceof Error ? error.message : "Installation artifact verification failed",
      { generation, elapsedMs: elapsed(), cause: error },
    )
  }

  try {
    if (deps.verifyFilesystemAndOwnership) {
      await deps.verifyFilesystemAndOwnership({
        windowsDataRoot: config.dataRoot.windows,
        linuxDataRoot: config.dataRoot.linux,
        linuxCwd: config.cwd,
        linuxUser: config.user,
        distro: config.distro,
        homeId: config.homeId,
      })
    } else {
      await defaultVerifyFilesystemAndOwnership({
        windowsDataRoot: config.dataRoot.windows,
        linuxDataRoot: config.dataRoot.linux,
        linuxCwd: config.cwd,
        linuxUser: config.user,
        distro: config.distro,
        homeId: config.homeId,
      })
    }
  } catch (error: unknown) {
    throw new FreehandLifecycleError(
      "UNSAFE_HOME",
      error instanceof Error ? error.message : "Private worker home verification failed",
      { generation, elapsedMs: elapsed(), cause: error },
    )
  }

  const leaseStore = deps.leaseStore ?? createDefaultLeaseStore(manifest, config)
  state = transitionWorkerState(state, { type: "acquire" })

  const acquired = await leaseStore.acquire(config.homeId, generation)
  if (!acquired.acquired) {
    state = transitionWorkerState(state, { type: "settled-failed" })
    throw new FreehandLifecycleError("OWNERSHIP_CONFLICT", acquired.reason, {
      generation,
      elapsedMs: elapsed(),
    })
  }
  lease = acquired

  let recoveryLocked = false
  const releaseLeaseIfSafe = async (): Promise<boolean> => {
    if (lease === null) return true
    if (!recoveryLocked) {
      await leaseStore.deleteRecovery(config.homeId)
    }
    const currentLease = lease
    lease = null
    await currentLease.release()
    return !recoveryLocked
  }

  const cleanupOwnedProcesses = async (forceImmediately: boolean): Promise<boolean> => {
    let cleanupOk = true
    if (bridgeRuntime !== null) {
      try {
        await bridgeRuntime.revokeAndClose()
      } catch {
        cleanupOk = false
      }
      bridgeRuntime = null
    }
    if (acpClient !== null) {
      acpClient.dispose()
      acpClient = null
    }
    if (child !== null) {
      const currentChild = child
      let exited = false
      const trackExit = async (): Promise<void> => {
        try {
          await currentChild.exitPromise
        } finally {
          exited = true
        }
      }
      const exitTracked = trackExit()

      if (!forceImmediately) {
        try {
          currentChild.stdin.end()
        } catch (error: unknown) {
          void error
        }
        await new Promise<void>((resolveGrace) => {
          const timer = clock.setTimeout(() => {
            resolveGrace()
          }, config.timeouts.gracefulExitMs)
          void (async () => {
            try {
              await exitTracked
            } finally {
              clock.clearTimeout(timer)
              resolveGrace()
            }
          })()
        })
      }

      if (!exited) {
        ring.record("shutdown-escalation", clock.now())
        // Revalidate and kill verified Linux group + Windows tree
        const recovery = await leaseStore.readRecovery(config.homeId).catch(() => null)
        if (recovery !== null && recovery.generation === generation) {
          for (const recChild of recovery.children) {
            if (recChild.platform === "linux" && recChild.processGroup !== null) {
              const live = await leaseStore.inspectProcess({ platform: "linux", pid: recChild.pid, distro: config.distro })
              if (live !== null && live.birthTime === recChild.birthTime && live.wslBootId === recChild.wslBootId) {
                await leaseStore.terminateLinuxGroup(config.distro, config.user, recChild.processGroup)
              }
            }
          }
        }
        if (currentChild.processGroup !== null) {
          await leaseStore.terminateLinuxGroup(config.distro, config.user, currentChild.processGroup)
        }
        await leaseStore.terminateWindowsTree(currentChild.pid)

        await new Promise<void>((resolveForce) => {
          const timer = clock.setTimeout(() => {
            if (!exited) {
              cleanupOk = false
              recoveryLocked = true
              ring.record("cleanup-warning", clock.now())
            }
            resolveForce()
          }, config.timeouts.forcedCleanupMs)
          void (async () => {
            try {
              await exitTracked
            } finally {
              clock.clearTimeout(timer)
              resolveForce()
            }
          })()
        })
      }
      child = null
    }
    const releasedCleanly = await releaseLeaseIfSafe()
    return cleanupOk && releasedCleanly
  }

  let stopPromise: Promise<WorkerOutcome> | null = null
  const finalizeOutcome = (status: "stopped" | "failed", cleanupVerified: boolean, category?: LifecycleErrorCategory): WorkerOutcome => {
    if (resolvedOutcome !== null) {
      return resolvedOutcome
    }
    state = transitionWorkerState(state, { type: status === "stopped" ? "settled-stopped" : "settled-failed" })
    ring.flush(clock.now())
    resolvedOutcome = {
      status,
      generation,
      elapsedMs: elapsed(),
      cleanupVerified,
      ...(category !== undefined ? { category } : {}),
    }
    settleClosed(resolvedOutcome)
    return resolvedOutcome
  }

  const stop = (): Promise<WorkerOutcome> => {
    if (stopPromise !== null) return stopPromise
    if (resolvedOutcome !== null) return Promise.resolve(resolvedOutcome)
    state = transitionWorkerState(state, { type: "stop" })
    stopPromise = (async () => {
      const cleanupOk = await cleanupOwnedProcesses(false)
      if (!cleanupOk) {
        return finalizeOutcome("failed", false, "CLEANUP_FAILURE")
      }
      return finalizeOutcome("stopped", true)
    })()
    return stopPromise
  }

  // Step 1: Reconcile any stale recovery record before spawning
  try {
    const existingRecovery = await leaseStore.readRecovery(config.homeId)
    if (existingRecovery !== null) {
      const liveOwner = await leaseStore.inspectProcess({ platform: "windows", pid: existingRecovery.owner.pid })
      if (liveOwner !== null) {
        // Either live owner or reused PID -> refuse takeover unconditionally
        throw new FreehandLifecycleError(
          "OWNERSHIP_CONFLICT",
          "Ambiguous existing owner PID prevents safe takeover",
          { generation, elapsedMs: elapsed() },
        )
      }
      for (const orphan of existingRecovery.children) {
        const liveOrphan = await leaseStore.inspectProcess({
          platform: orphan.platform,
          pid: orphan.pid,
          distro: config.distro,
        })
        if (liveOrphan === null) continue
        const sameBirth = liveOrphan.birthTime === orphan.birthTime
        const sameBoot = orphan.platform === "windows" || liveOrphan.wslBootId === orphan.wslBootId
        if (!sameBirth || !sameBoot) {
          throw new FreehandLifecycleError(
            "OWNERSHIP_CONFLICT",
            "Reused child PID detected during stale recovery; refusing takeover",
            { generation, elapsedMs: elapsed() },
          )
        }
        if (orphan.platform === "linux" && orphan.processGroup !== null) {
          await leaseStore.terminateLinuxGroup(config.distro, config.user, orphan.processGroup)
        } else {
          await leaseStore.terminateWindowsTree(orphan.pid)
        }
      }
      await leaseStore.deleteRecovery(config.homeId)
    }
  } catch (error: unknown) {
    await releaseLeaseIfSafe()
    if (error instanceof FreehandLifecycleError) {
      finalizeOutcome("failed", true, error.category)
      throw error
    }
    const wrapped = new FreehandLifecycleError(
      "OWNERSHIP_CONFLICT",
      error instanceof Error ? error.message : "Failed reconciling stale lease recovery record",
      { generation, elapsedMs: elapsed(), cause: error },
    )
    finalizeOutcome("failed", true, "OWNERSHIP_CONFLICT")
    throw wrapped
  }

  // Step 2: Spawn worker (and bridge if handshakeOnly=false)
  let identity: AcpInitializeResult
  const startupController = new AbortController()
  const forwardAbort = (): void => startupController.abort(signal?.reason)
  signal?.addEventListener("abort", forwardAbort, { once: true })

  try {
    if (!config.handshakeOnly) {
      if (deps.setupBridge) {
        bridgeRuntime = await deps.setupBridge(config, generation, deps.toolBridge)
      } else if (deps.bridge) {
        const bridgeOpts = deps.bridge
        const relayScriptPath = Object.keys(manifest.files).find((p) => p.endsWith("loopback_relay.py"))
        if (!relayScriptPath) {
          throw new FreehandLifecycleError("UNSAFE_INSTALLATION", "Manifest missing loopback_relay.py for bridge mode", {
            generation,
            elapsedMs: elapsed(),
          })
        }
        const relayScriptWslPath = relayScriptPath.startsWith("/") ? relayScriptPath : toWslMountPath(relayScriptPath)
        const bridgeHandle = createInferenceBridge({
          hostSessionSecret: bridgeOpts.hostSessionSecret,
          trustedBifrostBaseUrl: bridgeOpts.trustedBifrostBaseUrl,
          resolveCredential: bridgeOpts.resolveCredential,
          snapshot: bridgeOpts.snapshot,
          ceilings: bridgeOpts.ceilings,
          connectionId: config.connectionId!,
          pinnedModel: config.pinnedModel!,
          generation,
          runId: bridgeOpts.runId,
          clock,
          ...(bridgeOpts.fetchImpl ? { fetchImpl: bridgeOpts.fetchImpl } : {}),
          realWorkerTextOnly: bridgeOpts.realWorkerTextOnly ?? true,
          ...(bridgeOpts.onGatewayDispatch ? { onGatewayDispatch: bridgeOpts.onGatewayDispatch } : {}),
          onTerminalTurnAbort: (reasonCode) => {
            bridgeOpts.onTerminalTurnAbort?.(reasonCode)
            if (state === "ready") {
              void stop()
            }
          },
        })
        const relayProcess = (bridgeOpts.spawnRelayProcess ?? spawnWslRelayProcess)({
          wslExe: manifest.executables.wsl.path,
          distro: config.distro,
          user: config.user,
          linuxInterpreter: manifest.executables.linuxInterpreter.path,
          relayScriptWslPath,
        })
        try {
          const relaySession = await startHostRelayAdapter({
            bridge: bridgeHandle,
            hostSessionSecret: bridgeOpts.hostSessionSecret,
            relayProcess,
            ...(deps.toolBridge !== undefined ? { toolBridgeUrl: deps.toolBridge.url } : {}),
            clock,
            onRelayFault: () => {
              if (state === "ready") {
                void (async () => {
                  const ok = await cleanupOwnedProcesses(true)
                  finalizeOutcome("failed", ok, ok ? "RELAY_LOSS" : "CLEANUP_FAILURE")
                })()
              }
            },
          })
          bridgeRuntime = {
            relayOrigin: `http://127.0.0.1:${relaySession.ready.port}`,
            workerGrant: bridgeHandle.grant.bearerToken,
            relayChild: {
              platform: "linux",
              pid: relaySession.ready.pid,
              birthTime: String(relaySession.ready.pid),
              wslBootId: relaySession.ready.wslBootId,
              processGroup: relaySession.ready.processGroup,
            },
            bridge: bridgeHandle,
            onWorkerReady: () => bridgeHandle.activateRun(bridgeOpts.runId),
            onOutOfBandAbort: () => bridgeHandle.abortActiveTurn("GRANT_REVOKED"),
            ...(bridgeOpts.verifySavedSessionRoute ? { onSavedRouteVerify: bridgeOpts.verifySavedSessionRoute } : {}),
            revokeAndClose: async () => {
              bridgeHandle.revoke("GRANT_REVOKED")
              await relaySession.close()
              await bridgeHandle.close()
            },
          }
        } catch (relayError: unknown) {
          await bridgeHandle.close()
          throw relayError
        }
      } else {
        throw new FreehandLifecycleError("MODE_VIOLATION", "handshakeOnly=false requires bridge runtime setup", {
          generation,
          elapsedMs: elapsed(),
        })
      }
    }

    state = transitionWorkerState(state, { type: "start" })
    const cleanEnv = buildSanitizedSpawnEnv(deps.baseEnv ?? process.env)
    const workerPyPath = Object.keys(manifest.files).find((p) => p.endsWith("worker.py"))
    if (!workerPyPath) {
      throw new FreehandLifecycleError("UNSAFE_INSTALLATION", "Manifest missing worker.py path", {
        generation,
        elapsedMs: elapsed(),
      })
    }
    const contextBridgePath = Object.keys(manifest.files).find((p) => p.endsWith("context_bridge.py"))
    if (!contextBridgePath || dirname(contextBridgePath) !== dirname(workerPyPath)) {
      throw new FreehandLifecycleError(
        "UNSAFE_INSTALLATION",
        "Manifest missing context_bridge.py alongside worker.py",
        { generation, elapsedMs: elapsed() },
      )
    }
    const sessionExtensionsPath = Object.keys(manifest.files).find((p) => p.endsWith("session_extensions.py"))
    if (!sessionExtensionsPath || dirname(sessionExtensionsPath) !== dirname(workerPyPath)) {
      throw new FreehandLifecycleError(
        "UNSAFE_INSTALLATION",
        "Manifest missing session_extensions.py alongside worker.py",
        { generation, elapsedMs: elapsed() },
      )
    }
    if (deps.toolBridge !== undefined) {
      const toolBridgePath = Object.keys(manifest.files).find((p) => p.endsWith("tool_bridge.py"))
      if (!toolBridgePath || dirname(toolBridgePath) !== dirname(workerPyPath)) {
        throw new FreehandLifecycleError(
          "UNSAFE_INSTALLATION",
          "Manifest missing tool_bridge.py alongside worker.py",
          { generation, elapsedMs: elapsed() },
        )
      }
    }
    const wslWorkerScript = workerPyPath.startsWith("/") ? workerPyPath : toWslMountPath(workerPyPath)
    const argv = [
      "-d",
      config.distro,
      "-u",
      config.user,
      "--exec",
      "/usr/bin/env",
      "-i",
      "OPENAGENT_BRIDGE_MODE=1",
      manifest.executables.linuxInterpreter.path,
      "-I",
      wslWorkerScript,
    ]

    const spawnFn = deps.spawnWorkerProcess ?? defaultSpawnWorkerProcess
    child = spawnFn({
      executable: manifest.executables.wsl.path,
      argv,
      env: cleanEnv,
      config,
    })

    const linuxHome = `${config.dataRoot.linux.replace(/\/+$/, "")}/${config.homeId}`
    const initialChildren: Array<LeaseChild> = [
      {
        platform: "windows",
        pid: child.pid,
        birthTime: child.birthTime,
        wslBootId: null,
        processGroup: null,
      },
    ]
    if (child.wslBootId !== null && child.processGroup !== null) {
      initialChildren.push({
        platform: "linux",
        pid: child.pid,
        birthTime: child.birthTime,
        wslBootId: child.wslBootId,
        processGroup: child.processGroup,
      })
    }
    if (bridgeRuntime?.relayChild !== undefined) {
      initialChildren.push(bridgeRuntime.relayChild)
    }
    await leaseStore.writeRecovery(config.homeId, {
      schemaVersion: 1,
      homeId: config.homeId,
      generation,
      owner: lease.owner,
      children: initialChildren,
    })

    child.stderr.on("data", (chunk: Buffer | string) => {
      const text = typeof chunk === "string" ? chunk : chunk.toString("utf8")
      ring.pushChunk(text, clock.now())
    })
    child.stdin.on("error", () => {
      ring.record("stderr-line", clock.now())
    })
    child.stderr.on("error", () => {
      ring.record("stderr-line", clock.now())
    })

    const startupRecord = encodeStartupRecord({
      mode: config.handshakeOnly ? "handshakeOnly" : "bridge",
      homeDir: linuxHome,
      freehandHome: linuxHome,
      approvedPathDirs: [dirname(manifest.executables.linuxInterpreter.path)],
      cwd: config.cwd,
      compaction: encodeCompactionOverride(config.compaction),
      ...(bridgeRuntime !== null && config.pinnedModel !== null
        ? {
            relayOrigin: bridgeRuntime.relayOrigin,
            pinnedModel: config.pinnedModel,
            workerGrant: bridgeRuntime.workerGrant,
          }
        : {}),
      ...(bridgeRuntime !== null && deps.toolBridge !== undefined
        ? {
            toolBridgeUrl:
              bridgeRuntime.toolBridgeUrl ??
              `${bridgeRuntime.relayOrigin}${TOOL_BRIDGE_ROUTE_PREFIX}`,
            toolBridgeToken: deps.toolBridge.token,
          }
        : {}),
    })
    if (!child.stdin.writableEnded && !child.stdin.destroyed) {
      child.stdin.write(startupRecord)
    }

    acpClient = new FreehandAcpClient({
      generation,
      stdin: child.stdin,
      stdout: child.stdout,
      clock,
      handshakeOnly: config.handshakeOnly,
      ...(bridgeRuntime?.onOutOfBandAbort ? { onOutOfBandAbort: bridgeRuntime.onOutOfBandAbort } : {}),
      ...(bridgeRuntime?.onSavedRouteVerify ? { onSavedRouteVerify: bridgeRuntime.onSavedRouteVerify } : {}),
      onTerminalFault: () => {
        if (state === "ready") {
          void (async () => {
            const ok = await cleanupOwnedProcesses(true)
            finalizeOutcome("failed", ok, ok ? "WORKER_CRASH" : "CLEANUP_FAILURE")
          })()
        }
      },
    })

    state = transitionWorkerState(state, { type: "initialize" })

    const remainingStartupMs = Math.max(1, config.timeouts.startupMs - elapsed())
    const exitRace = (async (): Promise<never> => {
      const { code, signal: exitSignal } = await child.exitPromise
      throw new FreehandLifecycleError(
        "WORKER_CRASH",
        `Worker exited during startup (code=${String(code)}, signal=${String(exitSignal)})`,
        { generation, elapsedMs: elapsed() },
      )
    })()

    identity = await Promise.race([
      acpClient.initialize(remainingStartupMs, startupController.signal),
      exitRace,
    ])
    state = transitionWorkerState(state, { type: "ready" })
    bridgeRuntime?.onWorkerReady?.()
  } catch (error: unknown) {
    signal?.removeEventListener("abort", forwardAbort)
    let category: LifecycleErrorCategory = "WORKER_CRASH"
    let message = "Worker startup failed"
    if (error instanceof FreehandLifecycleError) {
      category = error.category
      message = error.message
    } else if (error instanceof FreehandAcpError) {
      if (error.category === "TIMEOUT") category = "STARTUP_TIMEOUT"
      else if (error.category === "CANCELLED") category = "CANCELLED"
      else if (error.category === "PROTOCOL_MISMATCH" || error.category === "INVALID_FRAME" || error.category === "PARSE_ERROR") {
        category = "BAD_HANDSHAKE"
      } else {
        category = "WORKER_CRASH"
      }
      message = error.message
    } else if (error instanceof Error) {
      message = error.message
    }
    const cleanupOk = await cleanupOwnedProcesses(true)
    finalizeOutcome("failed", cleanupOk, cleanupOk ? category : "CLEANUP_FAILURE")
    throw new FreehandLifecycleError(category, message, {
      generation,
      elapsedMs: elapsed(),
      cause: error,
    })
  }
  signal?.removeEventListener("abort", forwardAbort)

  // Monitor unexpected child exit once ready
  const monitorExit = async (): Promise<void> => {
    if (child === null) return
    await child.exitPromise
    if (state !== "ready") return
    ring.record("stderr-line", clock.now())
    const ok = await cleanupOwnedProcesses(true)
    finalizeOutcome("failed", ok, ok ? "WORKER_CRASH" : "CLEANUP_FAILURE")
  }
  void monitorExit()

  return {
    generation,
    get state() {
      return state
    },
    identity,
    get diagnostics() {
      return ring.snapshot()
    },
    closed,
    sessionNew: (params, callSignal) => {
      if (!acpClient || state !== "ready") {
        return Promise.reject(new FreehandLifecycleError("MODE_VIOLATION", "Worker is not ready", { generation, elapsedMs: elapsed() }))
      }
      return acpClient.sessionNew(params, callSignal)
    },
    sessionLoad: (params, callSignal) => {
      if (!acpClient || state !== "ready") {
        return Promise.reject(new FreehandLifecycleError("MODE_VIOLATION", "Worker is not ready", { generation, elapsedMs: elapsed() }))
      }
      return acpClient.sessionLoad(params, callSignal)
    },
    sessionPrompt: (params, callSignal) => {
      if (config.handshakeOnly) {
        return Promise.reject(
          new FreehandLifecycleError("MODE_VIOLATION", "session/prompt is rejected locally in handshakeOnly mode", {
            generation,
            elapsedMs: elapsed(),
          }),
        )
      }
      if (!acpClient || state !== "ready") {
        return Promise.reject(new FreehandLifecycleError("MODE_VIOLATION", "Worker is not ready", { generation, elapsedMs: elapsed() }))
      }
      return acpClient.sessionPrompt(params, callSignal)
    },
    sessionSteer: (params, callSignal) => {
      if (config.handshakeOnly) {
        return Promise.reject(
          new FreehandLifecycleError("MODE_VIOLATION", "openagent/session/steer is rejected locally in handshakeOnly mode", {
            generation,
            elapsedMs: elapsed(),
          }),
        )
      }
      if (!acpClient || state !== "ready") {
        return Promise.reject(new FreehandLifecycleError("MODE_VIOLATION", "Worker is not ready", { generation, elapsedMs: elapsed() }))
      }
      return acpClient.sessionSteer(params, callSignal)
    },
    sessionRepinModel: async (params, callSignal) => {
      if (config.handshakeOnly) {
        throw new FreehandLifecycleError("MODE_VIOLATION", "Model re-pin is rejected locally in handshakeOnly mode", {
          generation,
          elapsedMs: elapsed(),
        })
      }
      if (!acpClient || state !== "ready") {
        throw new FreehandLifecycleError("MODE_VIOLATION", "Worker is not ready", { generation, elapsedMs: elapsed() })
      }
      const bridge = bridgeRuntime?.bridge
      if (bridge === undefined) {
        throw new FreehandLifecycleError("MODE_VIOLATION", "Bridge re-authorization is unavailable", {
          generation,
          elapsedMs: elapsed(),
        })
      }
      const prior = {
        pinnedModel: bridge.grant.pinnedModel,
        snapshot: bridge.ledger.snapshot,
      }
      const workerGrant = bridge.repinModel({ pinnedModel: params.model, snapshot: params.snapshot })
      try {
        return await acpClient.sessionConfigure(
          {
            sessionId: params.sessionId,
            model: params.model,
            ...(params.reasoningEffort !== undefined ? { reasoningEffort: params.reasoningEffort } : {}),
            bridgeGrant: workerGrant,
          },
          callSignal,
        )
      } catch (error: unknown) {
        bridge.repinModel(prior)
        throw error
      }
    },
    sessionQueueEdit: (params, callSignal) => {
      if (config.handshakeOnly) {
        return Promise.reject(
          new FreehandLifecycleError("MODE_VIOLATION", "openagent/session/queue_edit is rejected locally in handshakeOnly mode", {
            generation,
            elapsedMs: elapsed(),
          }),
        )
      }
      if (!acpClient || state !== "ready") {
        return Promise.reject(new FreehandLifecycleError("MODE_VIOLATION", "Worker is not ready", { generation, elapsedMs: elapsed() }))
      }
      return acpClient.sessionQueueEdit(params, callSignal)
    },
    sessionQueueWithdraw: (params, callSignal) => {
      if (config.handshakeOnly) {
        return Promise.reject(
          new FreehandLifecycleError("MODE_VIOLATION", "openagent/session/queue_withdraw is rejected locally in handshakeOnly mode", {
            generation,
            elapsedMs: elapsed(),
          }),
        )
      }
      if (!acpClient || state !== "ready") {
        return Promise.reject(new FreehandLifecycleError("MODE_VIOLATION", "Worker is not ready", { generation, elapsedMs: elapsed() }))
      }
      return acpClient.sessionQueueWithdraw(params, callSignal)
    },
    sessionCancel: (sessionId) => {
      if (!acpClient || state !== "ready") {
        return Promise.reject(new FreehandLifecycleError("MODE_VIOLATION", "Worker is not ready", { generation, elapsedMs: elapsed() }))
      }
      return acpClient.sessionCancel(sessionId)
    },
    subscribeUpdates: (sessionId, listener) => {
      if (!acpClient) {
        return () => undefined
      }
      return acpClient.subscribeUpdates(sessionId, listener)
    },
    getToolSnapshot: (sessionId, toolCallId) => {
      if (!acpClient) {
        return null
      }
      return acpClient.getToolSnapshot(sessionId, toolCallId)
    },
    stop,
  }
}
