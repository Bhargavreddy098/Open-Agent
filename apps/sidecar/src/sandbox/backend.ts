/**
 * Digest-pinned minimal runtime image verified against Kiri.
 * Never use mutable `:latest` tags in production or tests.
 */
export const PINNED_ALPINE_IMAGE =
  "alpine@sha256:69447917796609cfd4bc55d0e4989e311549510ca3c5ee4eb768e25dce5f78bc"

export const PINNED_ALPINE_IMAGE_ID =
  "sha256:444018b91268b305464e953ed17c2a36d0ef10f23f4a621e1f12a922272a73cd"

/**
 * Digest-pinned Debian toolchain image built from `toolchain.Dockerfile`
 * (bash, git, python3, ripgrep, jq, sed, awk, coreutils, node, bun, UID/GID 1000).
 * `PINNED_ALPINE_IMAGE` stays for the existing minimal runtime security tests.
 */
export const PINNED_TOOLCHAIN_IMAGE =
  "openagent-sandbox-toolchain@sha256:1f92b2fc3984a714934b890afbe2ad937a1b499fd5dc6ce3a76f1b360fd55a4c"

export const DIGEST_PINNED_IMAGE_PATTERN =
  /^[a-z0-9][a-z0-9._/-]*@sha256:[a-f0-9]{64}$/

export type SandboxSeccompProfile = "builtin"

/**
 * Sandbox security policy — host-owned and runtime-enforced.
 * Model-controlled content MUST NOT influence these values.
 *
 * The authorized workspace root is deliberately absent: it is host
 * configuration supplied to the backend at construction, never a value a
 * caller can widen through a policy object.
 */
export interface SandboxSecurityPolicy {
  /** Immutable SHA-256 digest-pinned container image */
  readonly image: string
  /** CPU limit in cores (e.g., 0.5, 1.0, 2.0) */
  readonly cpuLimit: number
  /** Memory limit in MB */
  readonly memoryLimitMb: number
  /** Process count limit */
  readonly pidsLimit: number
  /** Timeout in milliseconds for a single command execution */
  readonly commandTimeoutMs: number
  /** Overall sandbox timeout in milliseconds */
  readonly sandboxTimeoutMs: number
  /** Maximum captured bytes per stdout/stderr stream */
  readonly maxOutputBytes: number
  /** Read-only root filesystem flag */
  readonly readOnlyRootfs: true
  /** Drop all Linux capabilities flag */
  readonly dropAllCapabilities: true
  /** No-new-privileges flag */
  readonly noNewPrivileges: true
  /** Seccomp profile enforced by container runtime ("builtin"; never "unconfined") */
  readonly seccompProfile: SandboxSeccompProfile
  /** Network mode ("none" only) */
  readonly networkMode: "none"
  /** Non-root UID:GID inside container */
  readonly user: "1000:1000"
}

export const DEFAULT_MAX_OUTPUT_BYTES = 65_536

/**
 * Create a deeply frozen, host-owned security policy.
 */
export const createHostSecurityPolicy = (): SandboxSecurityPolicy =>
  Object.freeze({
    image: PINNED_ALPINE_IMAGE,
    cpuLimit: 0.5,
    memoryLimitMb: 512,
    pidsLimit: 256,
    commandTimeoutMs: 30_000,
    sandboxTimeoutMs: 120_000,
    maxOutputBytes: DEFAULT_MAX_OUTPUT_BYTES,
    readOnlyRootfs: true,
    dropAllCapabilities: true,
    noNewPrivileges: true,
    seccompProfile: "builtin",
    networkMode: "none",
    user: "1000:1000",
  })

/**
 * Digest-pinned toolchain policy for run composition. Same isolation flags as the
 * minimal runtime policy; only the digest-pinned image changes.
 */
export const createToolchainSecurityPolicy = (): SandboxSecurityPolicy =>
  Object.freeze({
    ...createHostSecurityPolicy(),
    image: PINNED_TOOLCHAIN_IMAGE,
  })

/**
 * Default security policy — maximal isolation, frozen at runtime.
 */
export const defaultSecurityPolicy: SandboxSecurityPolicy = createHostSecurityPolicy()

export interface SandboxExecutionResult {
  readonly exitCode: number
  readonly stdout: string
  readonly stderr: string
  readonly durationMs: number
  readonly timedOut: boolean
  readonly truncated?: boolean
  readonly error?: string
}

export interface SandboxContainerIdentity {
  readonly containerId: string
  readonly runId: string
  readonly status: "provisioned" | "running" | "completed" | "failed" | "disposed"
  readonly createdAt: number
  readonly lastActivityAt: number
}

export interface SandboxContainerStatus {
  readonly status: SandboxContainerIdentity["status"]
  readonly exitCode?: number
  readonly elapsedMs?: number
}

export interface CapabilityProbeResult {
  readonly enforced: boolean
  readonly detail: string
  readonly rawOutput?: string
}

export interface ProvisionOptions {
  readonly policy: SandboxSecurityPolicy
  readonly runId: string
  readonly workspacePath: string
  readonly signal?: AbortSignal
}

export interface ExecuteOptions {
  readonly command: ReadonlyArray<string>
  readonly cwd?: string
  readonly signal?: AbortSignal
  readonly timeoutMs?: number
  readonly deadlineAt?: number
}

export interface ProvisionResult {
  readonly identity: SandboxContainerIdentity
  readonly endpoint: string
  readonly readyToken?: string
}

export type WorkspaceFileChangeKind = "added" | "modified" | "deleted"

export interface WorkspaceFileChange {
  readonly path: string
  readonly kind: WorkspaceFileChangeKind
  readonly size: number
  readonly sha256: string
}

export interface WorkspaceDiff {
  readonly runId: string
  readonly digest: string
  readonly files: ReadonlyArray<WorkspaceFileChange>
}

export interface ApprovedWorkspaceApply {
  readonly diffDigest: string
}

export enum SandboxErrorCode {
  EngineUnavailable = "ENGINE_UNAVAILABLE",
  ProvisionFailed = "PROVISION_FAILED",
  ExecutionFailed = "EXECUTION_FAILED",
  TimeoutExceeded = "TIMEOUT_EXCEEDED",
  ContainerNotFound = "CONTAINER_NOT_FOUND",
  Disposed = "DISPOSED",
  Aborted = "ABORTED",
  PolicyViolation = "POLICY_VIOLATION",
}

export class SandboxError extends Error {
  readonly code: SandboxErrorCode
  readonly context: string | undefined

  constructor(
    code: SandboxErrorCode,
    message: string,
    context?: string,
    readonly leakedContainerId?: string,
  ) {
    super(message)
    this.name = "SandboxError"
    this.code = code
    this.context = context
  }
}

/**
 * Validate at runtime that a policy object strictly enforces host invariants.
 * Prevents TypeScript-only readonly assumptions from being bypassed by mutated objects.
 */
export const assertValidHostPolicy = (
  policy: SandboxSecurityPolicy,
  context = "SandboxBackend",
): void => {
  if (typeof policy !== "object" || policy === null) {
    throw new SandboxError(SandboxErrorCode.PolicyViolation, "Security policy must be an object", context)
  }
  if ("workspaceRoot" in policy) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      "workspaceRoot is host configuration, not caller policy; supply authorizedWorkspaceRoot to the backend",
      context,
    )
  }
  if (!DIGEST_PINNED_IMAGE_PATTERN.test(policy.image)) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Sandbox image must be pinned by @sha256 digest: ${String(policy.image)}`,
      context,
    )
  }
  if (policy.networkMode !== "none") {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Sandbox networkMode must be "none", got ${String(policy.networkMode)}`,
      context,
    )
  }
  if (policy.user !== "1000:1000") {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Sandbox user must be non-root "1000:1000", got ${String(policy.user)}`,
      context,
    )
  }
  if (policy.readOnlyRootfs !== true) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      "Sandbox readOnlyRootfs must be true",
      context,
    )
  }
  if (policy.dropAllCapabilities !== true) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      "Sandbox dropAllCapabilities must be true",
      context,
    )
  }
  if (policy.noNewPrivileges !== true) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      "Sandbox noNewPrivileges must be true",
      context,
    )
  }
  if (policy.seccompProfile !== "builtin") {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Sandbox seccompProfile must be "builtin" (never unconfined/file-less default), got ${String(policy.seccompProfile)}`,
      context,
    )
  }
  if (!Number.isFinite(policy.cpuLimit) || policy.cpuLimit <= 0 || policy.cpuLimit > 4) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Invalid cpuLimit: ${String(policy.cpuLimit)}`,
      context,
    )
  }
  if (!Number.isInteger(policy.memoryLimitMb) || policy.memoryLimitMb < 32 || policy.memoryLimitMb > 4096) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Invalid memoryLimitMb: ${String(policy.memoryLimitMb)}`,
      context,
    )
  }
  if (!Number.isInteger(policy.pidsLimit) || policy.pidsLimit < 8 || policy.pidsLimit > 1024) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Invalid pidsLimit: ${String(policy.pidsLimit)}`,
      context,
    )
  }
  if (!Number.isInteger(policy.commandTimeoutMs) || policy.commandTimeoutMs < 100 || policy.commandTimeoutMs > 120_000) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Invalid commandTimeoutMs: ${String(policy.commandTimeoutMs)}`,
      context,
    )
  }
  if (!Number.isInteger(policy.sandboxTimeoutMs) || policy.sandboxTimeoutMs < 1000 || policy.sandboxTimeoutMs > 600_000) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Invalid sandboxTimeoutMs: ${String(policy.sandboxTimeoutMs)}`,
      context,
    )
  }
  if (!Number.isInteger(policy.maxOutputBytes) || policy.maxOutputBytes < 1024 || policy.maxOutputBytes > 1_048_576) {
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      `Invalid maxOutputBytes: ${String(policy.maxOutputBytes)}`,
      context,
    )
  }
}

export abstract class SandboxBackend {
  readonly engineName: string

  constructor(engineName: string) {
    this.engineName = engineName
  }

  abstract provision(options: ProvisionOptions): Promise<ProvisionResult>

  abstract execute(
    containerId: string,
    options: ExecuteOptions,
  ): Promise<SandboxExecutionResult>

  abstract status(containerId: string): Promise<SandboxContainerStatus>

  abstract cancel(containerId: string): Promise<void>

  abstract dispose(containerId: string): Promise<void>

  getLeakedContainers(): ReadonlyArray<string> {
    return []
  }

  abstract verifyCapabilities(): Promise<CapabilityProbeResult[]>

  abstract isAvailable(): Promise<boolean>

  async inspectWorkingCopyDiff(containerId: string): Promise<WorkspaceDiff> {
    void containerId
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      "Sandbox backend does not support working copy diff inspection",
      "SandboxBackend.inspectWorkingCopyDiff",
    )
  }

  async applyApprovedWorkingCopyChanges(
    containerId: string,
    approval: ApprovedWorkspaceApply,
  ): Promise<ReadonlyArray<WorkspaceFileChange>> {
    void containerId
    void approval
    throw new SandboxError(
      SandboxErrorCode.PolicyViolation,
      "Sandbox backend does not support approved working copy apply",
      "SandboxBackend.applyApprovedWorkingCopyChanges",
    )
  }
}
