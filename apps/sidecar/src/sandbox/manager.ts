import {
  assertValidHostPolicy,
  createToolchainSecurityPolicy,
  defaultSecurityPolicy,
  DIGEST_PINNED_IMAGE_PATTERN,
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
import { DockerSandboxBackend, type DockerCliRunner } from "./docker.ts"

interface ActiveRunEntry {
  identity: SandboxContainerIdentity
  readonly policy: SandboxSecurityPolicy
  readonly provisionedAt: number
  readonly deadlineAt: number
  readonly lifetimeAbortController: AbortController
  lifetimeTimer?: ReturnType<typeof setTimeout>
  disposalFailed: boolean
}

interface PendingProvisionEntry {
  readonly runId: string
  readonly abortController: AbortController
  readonly promise: Promise<ProvisionResult>
}

const RUN_ID_PATTERN = /^[a-zA-Z0-9_-]{1,64}$/

export interface DockerSandboxManagerOptions {
  readonly workspaceRoot: string
  readonly dockerContext: string
  readonly dockerExecutable?: string
  readonly dockerConfigDir?: string
  readonly stagingRoot?: string
  readonly image?: string
  readonly policy?: SandboxSecurityPolicy
  readonly runner?: DockerCliRunner
  readonly maxSnapshotEntries?: number
  readonly maxSnapshotBytes?: number
}

/**
 * Composition factory for the run sandbox. Uses the digest-pinned toolchain
 * policy and image by default while preserving the same host isolation flags.
 */
export const createDockerSandboxManager = (
  options: DockerSandboxManagerOptions,
): SandboxManager => {
  const basePolicy = options.policy ?? createToolchainSecurityPolicy()
  const image = options.image ?? basePolicy.image
  if (!DIGEST_PINNED_IMAGE_PATTERN.test(image)) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Sandbox image must be pinned by @sha256 digest: ${image}`,
      "createDockerSandboxManager",
    )
  }
  const policy = Object.freeze({ ...basePolicy, image })
  const backend = new DockerSandboxBackend(options.dockerContext, {
    image,
    authorizedWorkspaceRoot: options.workspaceRoot,
    ...(options.runner !== undefined ? { runner: options.runner } : {}),
    ...(options.dockerExecutable !== undefined ? { dockerExecutable: options.dockerExecutable } : {}),
    ...(options.dockerConfigDir !== undefined ? { dockerConfigDir: options.dockerConfigDir } : {}),
    ...(options.stagingRoot !== undefined ? { stagingRoot: options.stagingRoot } : {}),
    ...(options.maxSnapshotEntries !== undefined ? { maxSnapshotEntries: options.maxSnapshotEntries } : {}),
    ...(options.maxSnapshotBytes !== undefined ? { maxSnapshotBytes: options.maxSnapshotBytes } : {}),
  })
  return new SandboxManager(backend, policy)
}

/**
 * SandboxManager — host-owned lifecycle manager inside the trusted Bun sidecar.
 * Enforces one isolated container per agent run, host-immutable policy, and fail-closed cleanup.
 */
export class SandboxManager {
  private readonly backend: SandboxBackend
  private readonly hostPolicy: SandboxSecurityPolicy
  private readonly activeRuns = new Map<string, ActiveRunEntry>()
  private readonly pendingProvisions = new Map<string, PendingProvisionEntry>()
  private readonly pendingDisposals = new Map<string, Promise<void>>()
  private readonly failedProvisions = new Map<string, string>()
  private readonly expiredRuns = new Set<string>()
  private readonly invalidatedRuns = new Set<string>()
  private engineAvailable = false

  constructor(
    backend: SandboxBackend,
    hostPolicy: SandboxSecurityPolicy = defaultSecurityPolicy,
  ) {
    assertValidHostPolicy(hostPolicy, "SandboxManager.constructor")
    this.backend = backend
    this.hostPolicy = Object.freeze({ ...hostPolicy })
  }

  async initialize(): Promise<void> {
    this.engineAvailable = await this.backend.isAvailable()
  }

  async isEngineAvailable(): Promise<boolean> {
    return this.engineAvailable
  }

  async provisionRun(
    runId: string,
    workspacePath: string,
    policy?: SandboxSecurityPolicy,
  ): Promise<ProvisionResult> {
    const context = "SandboxManager.provisionRun"
    if (!RUN_ID_PATTERN.test(runId)) {
      throw new SandboxError(SandboxErrorCode.PolicyViolation, `Invalid agent run ID: ${runId}`, context)
    }
    if (!this.engineAvailable) {
      throw new SandboxError(SandboxErrorCode.EngineUnavailable, "Sandbox engine unavailable", context)
    }
    if (this.invalidatedRuns.has(runId)) throw this.disposedError(runId)
    if (this.activeRuns.has(runId) || this.pendingProvisions.has(runId) || this.failedProvisions.has(runId)) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        `Agent run ${runId} already has an active or pending sandbox container`,
        context,
      )
    }
    const abortController = new AbortController()
    const options = { runId, workspacePath, policy: this.enforceHostPolicy(policy), signal: abortController.signal }
    const promise = (async () => {
      await Promise.resolve()
      return this.provisionReservedRun(options)
    })()
    this.pendingProvisions.set(runId, { runId, abortController, promise })
    try {
      return await promise
    } finally {
      this.pendingProvisions.delete(runId)
    }
  }

  private async provisionReservedRun(options: ProvisionOptions): Promise<ProvisionResult> {
    const { runId, policy } = options
    const context = "SandboxManager.provisionRun"
    try {
      const result = await this.backend.provision(options)
      const { containerId } = result.identity
      const hasContainer = typeof containerId === "string" && containerId.length > 0
      const provisionedAt = Date.now()
      const entry: ActiveRunEntry = {
        identity: { ...result.identity, status: "running" },
        policy,
        provisionedAt,
        deadlineAt: provisionedAt + policy.sandboxTimeoutMs,
        lifetimeAbortController: new AbortController(),
        disposalFailed: false,
      }
      if (hasContainer) this.activeRuns.set(runId, entry)
      const identityMismatch = !hasContainer || result.identity.runId !== runId
      if (identityMismatch || this.invalidatedRuns.has(runId)) {
        this.invalidatedRuns.add(runId)
        await this.disposeActiveRun(runId, false)
        if (identityMismatch) {
          throw new SandboxError(SandboxErrorCode.ProvisionFailed, `Sandbox backend returned an identity that does not match run ${runId}`, context)
        }
        throw this.disposedError(runId)
      }
      entry.lifetimeTimer = setTimeout(() => {
        void this.removeRun(runId, false, true).catch(() => {
          // Failed disposal remains visible and retryable.
        })
      }, policy.sandboxTimeoutMs)
      entry.lifetimeTimer.unref()
      return { ...result, identity: entry.identity }
    } catch (err: unknown) {
      if (err instanceof SandboxError) {
        if (err.leakedContainerId && !this.activeRuns.has(runId)) {
          this.failedProvisions.set(runId, err.leakedContainerId)
        }
        if (err.code === SandboxErrorCode.Aborted && !err.leakedContainerId && this.invalidatedRuns.has(runId)) {
          throw this.disposedError(runId)
        }
        throw err
      }
      throw new SandboxError(SandboxErrorCode.ProvisionFailed, `Failed to provision sandbox run: ${String(err)}`, context)
    }
  }

  async executeInRun(
    runId: string,
    command: ReadonlyArray<string>,
    cwd?: string,
    timeoutMs?: number,
    signal?: AbortSignal,
  ): Promise<SandboxExecutionResult> {
    const context = "SandboxManager.executeInRun"
    if (!this.engineAvailable) {
      throw new SandboxError(SandboxErrorCode.EngineUnavailable, "Sandbox engine unavailable", context)
    }
    const entry = this.activeRuns.get(runId)
    const blocked = this.executionBlock(runId, entry)
    if (blocked) await blocked
    if (!entry) {
      throw new SandboxError(SandboxErrorCode.ContainerNotFound, `No sandbox container found for run ${runId}`, context)
    }

    const { containerId } = entry.identity
    const status = await this.backend.status(containerId)
    const blockedAfterInspect = this.executionBlock(runId, entry)
    if (blockedAfterInspect) await blockedAfterInspect
    if (status.status !== "running") {
      throw new SandboxError(SandboxErrorCode.ExecutionFailed, `Container ${containerId} is not running (status: ${status.status})`, context)
    }

    entry.identity = { ...entry.identity, lastActivityAt: Date.now() }
    const lifetimeSignal = entry.lifetimeAbortController.signal
    const options: ExecuteOptions = {
      command: [...command],
      ...(cwd !== undefined ? { cwd } : {}),
      signal: signal ? AbortSignal.any([signal, lifetimeSignal]) : lifetimeSignal,
      timeoutMs: Math.min(Math.max(100, timeoutMs ?? entry.policy.commandTimeoutMs), entry.policy.commandTimeoutMs),
      deadlineAt: entry.deadlineAt,
    }
    try {
      const result = await this.backend.execute(containerId, options)
      const blockedAfterExecution = this.executionBlock(runId, entry)
      if (blockedAfterExecution) await blockedAfterExecution
      if (result.timedOut) await this.disposeRun(runId)
      return result
    } catch (err: unknown) {
      if (this.expiredRuns.has(runId) || (!this.invalidatedRuns.has(runId) && Date.now() >= entry.deadlineAt)) {
        await this.rejectExpiredRun(runId)
      }
      if (signal?.aborted || (err instanceof SandboxError && err.code === SandboxErrorCode.Aborted)) {
        if (!this.invalidatedRuns.has(runId)) await this.disposeRun(runId)
      }
      if (err instanceof SandboxError && err.leakedContainerId) {
        this.invalidatedRuns.add(runId)
        entry.disposalFailed = true
        clearTimeout(entry.lifetimeTimer)
        entry.lifetimeAbortController.abort()
      }
      if (err instanceof SandboxError) throw err
      throw new SandboxError(SandboxErrorCode.ExecutionFailed, `Failed to execute command in sandbox: ${String(err)}`, context)
    }
  }

  async inspectWorkingCopyDiff(runId: string): Promise<WorkspaceDiff> {
    const entry = this.activeRuns.get(runId)
    const blocked = this.executionBlock(runId, entry)
    if (blocked) await blocked
    if (!entry) {
      throw new SandboxError(
        SandboxErrorCode.ContainerNotFound,
        `No sandbox container found for run ${runId}`,
        "SandboxManager.inspectWorkingCopyDiff",
      )
    }
    return this.backend.inspectWorkingCopyDiff(entry.identity.containerId)
  }

  async applyApprovedWorkingCopyChanges(
    runId: string,
    approval: ApprovedWorkspaceApply,
  ): Promise<ReadonlyArray<WorkspaceFileChange>> {
    const entry = this.activeRuns.get(runId)
    const blocked = this.executionBlock(runId, entry)
    if (blocked) await blocked
    if (!entry) {
      throw new SandboxError(
        SandboxErrorCode.ContainerNotFound,
        `No sandbox container found for run ${runId}`,
        "SandboxManager.applyApprovedWorkingCopyChanges",
      )
    }
    return this.backend.applyApprovedWorkingCopyChanges(entry.identity.containerId, approval)
  }

  private disposedError(runId: string): SandboxError {
    return new SandboxError(SandboxErrorCode.Disposed, `Sandbox run ${runId} has been cancelled or disposed`)
  }

  private executionBlock(runId: string, entry?: ActiveRunEntry): Promise<never> | undefined {
    if (this.expiredRuns.has(runId) || (!this.invalidatedRuns.has(runId) && entry && Date.now() >= entry.deadlineAt)) {
      return this.rejectExpiredRun(runId)
    }
    if (this.invalidatedRuns.has(runId)) throw this.disposedError(runId)
    return undefined
  }

  private async rejectExpiredRun(runId: string): Promise<never> {
    let detail = ""
    try {
      await this.removeRun(runId, false, true)
    } catch (err: unknown) {
      detail = ` (cleanup failed: ${String(err)})`
    }
    throw new SandboxError(SandboxErrorCode.TimeoutExceeded, `Sandbox run ${runId} exceeded its lifetime${detail}`)
  }

  cancelRun(runId: string): Promise<void> {
    return this.removeRun(runId, true)
  }

  disposeRun(runId: string): Promise<void> {
    return this.removeRun(runId, false)
  }

  private removeRun(runId: string, cancel: boolean, expire = false): Promise<void> {
    const existing = this.pendingDisposals.get(runId)
    if (existing) return existing
    if (expire && this.invalidatedRuns.has(runId)) return Promise.resolve()
    if (expire) this.expiredRuns.add(runId)
    this.invalidatedRuns.add(runId)
    const pending = this.pendingProvisions.get(runId)
    const removal = (async () => {
      await Promise.resolve()
      try {
        if (pending) {
          try {
            await pending.promise
          } catch (err: unknown) {
            if (this.activeRuns.get(runId)?.disposalFailed || (err instanceof SandboxError && err.leakedContainerId)) {
              throw err
            }
          }
        }
        const leaked = this.failedProvisions.get(runId)
        if (leaked !== undefined) {
          await this.backend.dispose(leaked)
          this.failedProvisions.delete(runId)
        }
        await this.disposeActiveRun(runId, cancel)
      } finally {
        this.pendingDisposals.delete(runId)
      }
    })()
    this.pendingDisposals.set(runId, removal)
    pending?.abortController.abort()
    const active = this.activeRuns.get(runId)
    clearTimeout(active?.lifetimeTimer)
    active?.lifetimeAbortController.abort()
    return removal
  }

  private async disposeActiveRun(runId: string, cancel: boolean): Promise<void> {
    const entry = this.activeRuns.get(runId)
    if (!entry) return
    const { containerId } = entry.identity
    const context = cancel ? "SandboxManager.cancelRun" : "SandboxManager.disposeRun"
    let cancelError: unknown
    if (cancel) {
      try {
        await this.backend.cancel(containerId)
      } catch (err: unknown) {
        cancelError = err
      }
    }
    try {
      await this.backend.dispose(containerId)
      this.activeRuns.delete(runId)
    } catch (err: unknown) {
      entry.disposalFailed = true
      if (err instanceof SandboxError) throw err
      throw new SandboxError(SandboxErrorCode.ExecutionFailed, `Failed to dispose container ${containerId}: ${String(err)}`, context)
    }
    if (cancelError !== undefined) {
      if (cancelError instanceof SandboxError) throw cancelError
      throw new SandboxError(SandboxErrorCode.ExecutionFailed, `Failed to cancel container ${containerId}: ${String(cancelError)}`, context)
    }
  }

  getLeakedContainers(): ReadonlyArray<string> {
    return this.backend.getLeakedContainers()
  }

  async reapLeakedContainers(): Promise<void> {
    const results = await Promise.allSettled(this.getLeakedContainers().map((containerId) => {
      for (const [runId, entry] of this.activeRuns) {
        if (entry.identity.containerId === containerId) return this.disposeRun(runId)
      }
      for (const [runId, leaked] of this.failedProvisions) {
        if (leaked === containerId) return this.disposeRun(runId)
      }
      return this.backend.dispose(containerId)
    }))
    const errors = results.flatMap((result) => result.status === "rejected" ? [result.reason] : [])
    if (errors.length > 0) throw new AggregateError(errors, "Failed to reap sandbox containers")
  }

  async getRunStatus(runId: string): Promise<{
    readonly containerId?: string
    readonly status: SandboxContainerIdentity["status"]
    readonly lastActivityAt: number
    readonly exitCode?: number
  }> {
    if (this.pendingProvisions.has(runId)) {
      return { status: this.invalidatedRuns.has(runId) ? "failed" : "provisioned", lastActivityAt: 0 }
    }
    const entry = this.activeRuns.get(runId)
    const leaked = this.failedProvisions.get(runId)
    if (!entry && leaked !== undefined) {
      return { containerId: leaked, status: "failed", lastActivityAt: 0 }
    }
    if (!entry) return { status: "disposed", lastActivityAt: 0 }

    const { containerId } = entry.identity
    const backendStatus: SandboxContainerStatus = await this.backend.status(containerId)
    if (this.activeRuns.get(runId) !== entry) return { status: "disposed", lastActivityAt: 0 }
    return {
      containerId,
      status: this.invalidatedRuns.has(runId) ? "failed" : backendStatus.status,
      lastActivityAt: entry.identity.lastActivityAt,
      ...(backendStatus.exitCode !== undefined ? { exitCode: backendStatus.exitCode } : {}),
    }
  }

  async verifyAllCapabilities(): Promise<CapabilityProbeResult[]> {
    if (!this.engineAvailable) {
      return [
        {
          enforced: false,
          detail: "Engine unavailable - capabilities cannot be verified",
        },
      ]
    }
    return this.backend.verifyCapabilities()
  }

  getEngineName(): string {
    return this.backend.engineName
  }

  getDefaultPolicy(): SandboxSecurityPolicy {
    return this.hostPolicy
  }

  private enforceHostPolicy(candidate?: SandboxSecurityPolicy): SandboxSecurityPolicy {
    if (candidate === undefined) {
      return this.hostPolicy
    }
    assertValidHostPolicy(candidate, "SandboxManager.enforceHostPolicy")
    if (
      candidate.image !== this.hostPolicy.image ||
      candidate.cpuLimit !== this.hostPolicy.cpuLimit ||
      candidate.memoryLimitMb !== this.hostPolicy.memoryLimitMb ||
      candidate.pidsLimit !== this.hostPolicy.pidsLimit ||
      candidate.commandTimeoutMs !== this.hostPolicy.commandTimeoutMs ||
      candidate.sandboxTimeoutMs !== this.hostPolicy.sandboxTimeoutMs ||
      candidate.maxOutputBytes !== this.hostPolicy.maxOutputBytes ||
      candidate.readOnlyRootfs !== this.hostPolicy.readOnlyRootfs ||
      candidate.dropAllCapabilities !== this.hostPolicy.dropAllCapabilities ||
      candidate.noNewPrivileges !== this.hostPolicy.noNewPrivileges ||
      candidate.seccompProfile !== this.hostPolicy.seccompProfile ||
      candidate.networkMode !== this.hostPolicy.networkMode ||
      candidate.user !== this.hostPolicy.user
    ) {
      throw new SandboxError(
        SandboxErrorCode.PolicyViolation,
        "Caller cannot override host-enforced sandbox security policy",
        "SandboxManager.enforceHostPolicy",
      )
    }
    return this.hostPolicy
  }
}
