import { chmodSync, existsSync, lstatSync, mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { execFileSync } from "node:child_process"
import { randomBytes, timingSafeEqual } from "node:crypto"
import { dirname, isAbsolute, join } from "node:path"
import { AI, type AIClient } from "@openagent/ai"
import { handleAgentRoutes } from "./agent/routes.ts"
import { AgentRunManager, type AgentRunSandbox } from "./agent/runtime.ts"
import { createSdkExecutionEngine } from "./agent/engine.ts"
import { AgentToolRegistry, fixtureEchoTool, type HostAgentTool } from "./agent/tools.ts"
import type { AgentRuntimeLimits } from "./agent/types.ts"
import { handleDocumentRoutes } from "./documents/routes.ts"
import { handleGatewayRoutes } from "./gateway/routes.ts"
import { loadProviderCatalog, managementClient } from "./gateway/catalog.ts"
import type { BifrostManagementClient } from "./gateway/bifrost/index.ts"
import { ProviderConnectionService } from "./gateway/connections/service.ts"
import { SqliteConnectionStore } from "./gateway/connections/store.ts"
import { startEgressGuard, type EgressGuardHandle } from "./gateway/egress-guard.ts"
import { sendError, sendJson, type SidecarErrorResponse } from "./http/respond.ts"
import { handleLifecycleRoutes } from "./sessions/routes.ts"
import { createWorkspaceSnapshotStore, type WorkspaceSnapshotStore } from "./sessions/workspace-snapshots.ts"
import { handleSkillRoutes } from "./skills/routes.ts"
import { createSkillCatalog, type SkillCatalog } from "./skills/index.ts"
import { handleMcpRoutes } from "./mcp/routes.ts"
import { createMcpRegistry, type McpAuthorizationRequest, type McpRegistry } from "./mcp/index.ts"
import { createMcpHostTools } from "./mcp/tools.ts"
import { handleWorkspaceRoutes } from "./workspace/routes.ts"
import { createWorkspaceFiles, type WorkspaceFiles } from "./workspace/files.ts"
import { createWorkspaceGit, type WorkspaceGit } from "./workspace/git.ts"
import { createWorkspacePr, type WorkspacePr } from "./workspace/pr.ts"
import { createWorkspaceChanges, type WorkspaceChanges } from "./workspace/changes.ts"
import { handleReportsRoutes } from "./workspace/reports-routes.ts"
import { createDoctorService, type DoctorService } from "./workspace/doctor.ts"
import { handleActivityRoutes } from "./workspace/activity-routes.ts"
import { createActivityService, type ActivityService } from "./workspace/activity.ts"
import { createPreviewOrigin, type PreviewOrigin } from "./workspace/preview.ts"
import { handleTerminalRoutes } from "./terminal/routes.ts"
import { createTerminalManager, type TerminalManager } from "./terminal/index.ts"
import { createNativeTerminalBackend } from "./terminal/native.ts"
import { handleWorkspaceManagerRoutes } from "./workspace/manager-routes.ts"
import { handleWorkspaceApplyRoutes, type WorkspaceApplyRouteDependencies } from "./workspace/apply.ts"
import { handleWorkspaceCommentsRoutes } from "./workspace/comments-routes.ts"
import { createWorkspaceComments, type WorkspaceComments } from "./workspace/comments.ts"
import { createWorkspaceManager, type WorkspaceManager } from "./workspace/manager.ts"
import { createApprovalGate, type PermissionEngine } from "./permissions/index.ts"
import { createDockerSandboxManager, type DockerSandboxManagerOptions } from "./sandbox/manager.ts"
import { LifecycleStore } from "./sessions/store.ts"
import type { ModelResolverOptions } from "./agent/model.ts"
import { SidecarRequestError } from "./http/errors.ts"
import { resolveSecretVault, type SidecarSecretVault } from "./storage/vault.ts"
import { resolveSidecarDataDir } from "./storage/data-dir.ts"
import {
  EMPTY_WEB_CAPABILITY_STATUS,
  buildWebCapabilityStatus,
  createHoundBifrostProvider,
  createWebTools,
  detectHoundProxyPatch,
  handleWebAdminRoutes,
  registerHoundMcp,
  resolveHoundEnvConfig,
  resolveHoundProfiles,
  resolveWebCapabilityEnablement,
  writeHoundProxyConfig,
  type WebAdminDependencies,
  type WebCapabilityStatus,
} from "./web/index.ts"

export type { SidecarErrorResponse }

export interface HealthResponse {
  readonly status: "ok"
  readonly port: number
  readonly uptimeMs: number
}

export interface SidecarAppOptions {
  readonly connections?: ProviderConnectionService
  readonly lifecycle?: LifecycleStore
  readonly approvalFingerprintKey?: Uint8Array
  readonly permissions?: PermissionEngine
  readonly token: string
  readonly client?: AIClient
  readonly resolverOptions?: ModelResolverOptions
  readonly dataDir?: string
  readonly fetchImpl?: typeof globalThis.fetch
  readonly vault?: SidecarSecretVault
  readonly gatewayManagementEnv?: Readonly<Record<string, string | undefined>>
  readonly getPort?: () => number
  readonly agentTools?: ReadonlyArray<HostAgentTool>
  readonly enableFixtureTools?: boolean
  readonly agentLimits?: Partial<AgentRuntimeLimits>
  readonly agentToolRegistry?: AgentToolRegistry
  readonly agentRunManager?: AgentRunManager
  readonly sandbox?: AgentRunSandbox
  readonly workspaceSnapshots?: WorkspaceSnapshotStore
  readonly skills?: SkillCatalog
  readonly mcp?: McpRegistry
  readonly authorizeMcpToolCall?: (request: McpAuthorizationRequest) => Promise<void> | void
  readonly workspaceFiles?: WorkspaceFiles
  readonly workspaceGit?: WorkspaceGit
  readonly workspacePr?: WorkspacePr
  readonly workspaceChanges?: WorkspaceChanges
  readonly preview?: PreviewOrigin
  readonly terminals?: TerminalManager
  readonly workspaceManager?: WorkspaceManager
  readonly workspaceApply?: WorkspaceApplyRouteDependencies
  readonly workspaceComments?: WorkspaceComments
  readonly doctor?: DoctorService
  readonly activity?: ActivityService
  readonly authorizeGit?: (request: { readonly operation: string; readonly detail: string }) => Promise<boolean> | boolean
  readonly webCapabilities?: WebCapabilityStatus
  readonly webAdmin?: WebAdminDependencies
}

export interface SidecarServerOptions {
  readonly token: string
  readonly host?: "127.0.0.1"
  readonly port?: number
  readonly client?: AIClient
  readonly resolverOptions?: ModelResolverOptions
  readonly dataDir?: string
  readonly fetchImpl?: typeof globalThis.fetch
  readonly vault?: SidecarSecretVault
  readonly gatewayManagementEnv?: Readonly<Record<string, string | undefined>>
  readonly agentTools?: ReadonlyArray<HostAgentTool>
  readonly enableFixtureTools?: boolean
  readonly agentLimits?: Partial<AgentRuntimeLimits>
  readonly sandbox?: DockerSandboxManagerOptions
  readonly terminals?: TerminalManager
}

export interface SidecarServerHandle {
  readonly host: "127.0.0.1"
  readonly port: number
  readonly close: () => Promise<void>
}

const STATIC_ALLOWED_ORIGINS = new Set([
  "tauri://localhost",
  "http://tauri.localhost",
  "https://tauri.localhost",
  "http://localhost",
  "http://127.0.0.1",
])

const LOCALHOST_PORT_PATTERN = /^http:\/\/(?:localhost|127\.0\.0\.1):[0-9]{1,5}$/

export const isAllowedOrigin = (origin: string): boolean => {
  if (STATIC_ALLOWED_ORIGINS.has(origin)) {
    return true
  }
  if (!LOCALHOST_PORT_PATTERN.test(origin)) {
    return false
  }
  const colonIdx = origin.lastIndexOf(":")
  const port = Number.parseInt(origin.slice(colonIdx + 1), 10)
  return Number.isInteger(port) && port >= 1 && port <= 65535
}

const verifyBearerToken = (authHeader: string | null, expectedToken: string): boolean => {
  if (authHeader === null || !authHeader.startsWith("Bearer ")) {
    return false
  }
  const provided = authHeader.slice("Bearer ".length)
  const expectedBuf = Buffer.from(expectedToken, "utf8")
  const providedBuf = Buffer.from(provided, "utf8")
  if (expectedBuf.length !== providedBuf.length || expectedBuf.length === 0) {
    return false
  }
  return timingSafeEqual(providedBuf, expectedBuf)
}

const buildCorsHeaders = (origin: string | null): Record<string, string> => {
  if (origin === null) {
    return {}
  }
  return {
    "Access-Control-Allow-Origin": origin,
    "Access-Control-Allow-Methods": "GET, POST, PUT, PATCH, DELETE, OPTIONS",
    "Access-Control-Allow-Headers": "Authorization, Content-Type, Last-Event-ID",
    Vary: "Origin",
  }
}

const buildAgentToolRegistry = (options: {
  readonly agentToolRegistry?: AgentToolRegistry
  readonly agentTools?: ReadonlyArray<HostAgentTool>
  readonly enableFixtureTools?: boolean
}): AgentToolRegistry => {
  const registry = options.agentToolRegistry ?? new AgentToolRegistry()
  if (options.enableFixtureTools === true && !registry.has(fixtureEchoTool.name)) {
    registry.register(fixtureEchoTool)
  }
  for (const tool of options.agentTools ?? []) {
    registry.register(tool)
  }
  return registry
}

/**
 * Builds the Request -> Response handler enforcing Origin/Bearer auth and routing to domain handlers.
 */
export const createSidecarApp = (
  options: SidecarAppOptions,
): ((request: Request) => Promise<Response>) => {
  if (options.token.trim().length === 0) {
    throw new Error("Sidecar requires a non-empty per-session bearer token")
  }

  const startedAt = Date.now()
  const client = options.client ?? AI.make()
  const agentToolRegistry =
    options.agentRunManager?.toolRegistry ??
    buildAgentToolRegistry({
      ...(options.agentToolRegistry !== undefined
        ? { agentToolRegistry: options.agentToolRegistry }
        : {}),
      ...(options.agentTools !== undefined ? { agentTools: options.agentTools } : {}),
      ...(options.enableFixtureTools !== undefined
        ? { enableFixtureTools: options.enableFixtureTools }
        : {}),
    })

  const permissions =
    options.permissions ??
    (options.lifecycle !== undefined && options.approvalFingerprintKey !== undefined
      ? createApprovalGate({ store: options.lifecycle, fingerprintKey: options.approvalFingerprintKey })
      : undefined)
  const rewindDeps =
    options.workspaceSnapshots !== undefined && options.sandbox !== undefined
      ? { snapshots: options.workspaceSnapshots, workspacePath: options.sandbox.workspacePath }
      : undefined

  const skillCatalog = options.skills ??
    (options.lifecycle !== undefined && options.dataDir !== undefined
      ? createSkillCatalog({
          store: options.lifecycle,
          userRoot: join(options.dataDir, "skills"),
          ...(options.sandbox !== undefined ? { projectRoot: options.sandbox.workspacePath } : {}),
        })
      : undefined)

  const mcp = options.mcp ??
    (options.lifecycle !== undefined
      ? createMcpRegistry({
          store: options.lifecycle,
          ...(options.vault !== undefined ? { vault: options.vault } : {}),
          ...(options.authorizeMcpToolCall !== undefined
            ? { authorizeToolCall: options.authorizeMcpToolCall }
            : {}),
        })
      : undefined)

  if (mcp !== undefined) {
    for (const tool of createMcpHostTools(mcp)) {
      if (!agentToolRegistry.has(tool.name)) {
        agentToolRegistry.register(tool)
      }
    }
  }

  const agentRunManager =
    options.agentRunManager ??
    new AgentRunManager({
      engine: createSdkExecutionEngine({ client, toolRegistry: agentToolRegistry }),
      toolRegistry: agentToolRegistry,
      ...(options.agentLimits !== undefined ? { limits: options.agentLimits } : {}),
      ...(options.sandbox !== undefined ? { sandbox: options.sandbox } : {}),
      ...(permissions !== undefined ? { permissions } : {}),
      ...(options.workspaceSnapshots !== undefined
        ? { workspaceSnapshots: options.workspaceSnapshots }
        : {}),
      ...(skillCatalog !== undefined ? { skills: skillCatalog } : {}),
    })

  const activity = options.activity ??
    (options.lifecycle !== undefined ? createActivityService({ store: options.lifecycle }) : undefined)

  const doctor = options.doctor ?? (options.lifecycle !== undefined
    ? createDoctorService({
        store: options.lifecycle,
        ...(options.dataDir !== undefined ? { dataDir: options.dataDir } : {}),
        sandboxConfigured: options.sandbox !== undefined,
      })
    : undefined)

  const workspaceComments = options.workspaceComments ??
    (options.lifecycle !== undefined ? createWorkspaceComments({ store: options.lifecycle }) : undefined)

  const sandboxWorkspaceApplyService = (options.sandbox !== undefined || options.agentRunManager !== undefined)
    ? {
      inspectWorkingCopyDiff: (runId: string) => agentRunManager.inspectWorkingCopyDiff(runId),
      applyApprovedWorkingCopyChanges: (runId: string, approval: { readonly diffDigest: string }) =>
        agentRunManager.applyApprovedWorkingCopyChanges(runId, approval),
    }
    : undefined
  const workspaceApplyService = options.workspaceApply?.service ?? sandboxWorkspaceApplyService
  const workspaceApplyAuthorize = options.workspaceApply?.authorize
  const workspaceApplyRouteDeps: WorkspaceApplyRouteDependencies | undefined =
    workspaceApplyService !== undefined || workspaceApplyAuthorize !== undefined
      ? {
        ...(workspaceApplyService !== undefined ? { service: workspaceApplyService } : {}),
        ...(workspaceApplyAuthorize !== undefined ? { authorize: workspaceApplyAuthorize } : {}),
      }
      : undefined

  const workspaceRootPath = options.sandbox?.workspacePath
  const workspaceFiles = options.workspaceFiles ??
    (workspaceRootPath !== undefined && existsSync(workspaceRootPath)
      ? createWorkspaceFiles({ root: workspaceRootPath })
      : undefined)
  const workspaceGit = options.workspaceGit ??
    (workspaceRootPath !== undefined && existsSync(join(workspaceRootPath, ".git"))
      ? createWorkspaceGit({
          repoPath: workspaceRootPath,
          ...(options.dataDir !== undefined ? { worktreesRoot: join(options.dataDir, "worktrees") } : {}),
        })
      : undefined)

  const workspacePr = options.workspacePr ??
    (workspaceGit !== undefined && workspaceRootPath !== undefined
      ? createWorkspacePr({ repoPath: workspaceRootPath })
      : undefined)

  const workspaceChanges = options.workspaceChanges ??
    (workspaceGit !== undefined && workspaceRootPath !== undefined
      ? createWorkspaceChanges({ git: workspaceGit, repoPath: workspaceRootPath })
      : undefined)

  const connections = options.connections
  const resolverOptions: ModelResolverOptions = {
    ...options.resolverOptions,
    ...(connections && options.resolverOptions?.resolveCredential === undefined
      ? { resolveCredential: connections.resolveCredential.bind(connections) }
      : {}),
  }

  return async (request: Request): Promise<Response> => {
    const origin = request.headers.get("origin")
    if (origin !== null && !isAllowedOrigin(origin)) {
      return sendError(403, "FORBIDDEN_ORIGIN", "Origin is not allowed", {})
    }

    const corsHeaders = buildCorsHeaders(origin)
    if (request.method === "OPTIONS") {
      return new Response(null, { status: 204, headers: corsHeaders })
    }

    if (!verifyBearerToken(request.headers.get("authorization"), options.token)) {
      return sendError(401, "UNAUTHORIZED", "Missing or invalid session token", corsHeaders)
    }

    const url = new URL(request.url)

    if (request.method === "GET" && url.pathname === "/health") {
      const healthBody: HealthResponse = {
        status: "ok",
        port: options.getPort?.() ?? 0,
        uptimeMs: Math.max(0, Date.now() - startedAt),
      }
      return sendJson(200, healthBody, corsHeaders)
    }

    if (request.method === "GET" && url.pathname === "/v1/web/capabilities") {
      return sendJson(
        200,
        options.webCapabilities ?? EMPTY_WEB_CAPABILITY_STATUS,
        corsHeaders,
      )
    }

    const documentResponse = await handleDocumentRoutes(request, url, corsHeaders, {
      houndHome: options.gatewayManagementEnv?.OPENAGENT_HOUND_HOME,
    })
    if (documentResponse !== null) {
      return documentResponse
    }

    if (options.webAdmin !== undefined) {
      const webAdminResponse = await handleWebAdminRoutes(
        request,
        url,
        corsHeaders,
        options.webAdmin,
      )
      if (webAdminResponse !== null) {
        return webAdminResponse
      }
    }

    if (options.lifecycle !== undefined) {
      const reportsResponse = await handleReportsRoutes(request, url, corsHeaders, {
        lifecycle: options.lifecycle,
        startedAt,
        ...(options.getPort !== undefined ? { getPort: options.getPort } : {}),
        ...(doctor !== undefined ? { doctor } : {}),
      })
      if (reportsResponse !== null) {
        return reportsResponse
      }
    }

    if (workspaceApplyRouteDeps !== undefined) {
      const applyResponse = await handleWorkspaceApplyRoutes(request, url, corsHeaders, workspaceApplyRouteDeps)
      if (applyResponse !== null) {
        return applyResponse
      }
    }

    if (activity !== undefined) {
      const activityResponse = await handleActivityRoutes(request, url, corsHeaders, { activity })
      if (activityResponse !== null) {
        return activityResponse
      }
    }

    if (workspaceComments !== undefined) {
      const commentsResponse = await handleWorkspaceCommentsRoutes(request, url, corsHeaders, {
        comments: workspaceComments,
      })
      if (commentsResponse !== null) {
        return commentsResponse
      }
    }

    if (options.workspaceManager !== undefined) {
      const managerResponse = await handleWorkspaceManagerRoutes(request, url, corsHeaders, {
        manager: options.workspaceManager,
      })
      if (managerResponse !== null) {
        return managerResponse
      }
    }

    if (options.terminals !== undefined) {
      const terminalResponse = await handleTerminalRoutes(request, url, corsHeaders, {
        terminals: options.terminals,
      })
      if (terminalResponse !== null) {
        return terminalResponse
      }
    }

    if (workspaceFiles !== undefined || workspaceGit !== undefined || workspacePr !== undefined ||
      workspaceChanges !== undefined || options.preview !== undefined || url.pathname === "/v1/preview/tickets") {
      const workspaceResponse = await handleWorkspaceRoutes(request, url, corsHeaders, {
        ...(workspaceFiles !== undefined ? { files: workspaceFiles } : {}),
        ...(workspaceGit !== undefined ? { git: workspaceGit } : {}),
        ...(workspacePr !== undefined ? { pr: workspacePr } : {}),
        ...(workspaceChanges !== undefined ? { changes: workspaceChanges } : {}),
        ...(options.preview !== undefined ? { preview: options.preview } : {}),
        ...(options.authorizeGit !== undefined ? { authorizeGit: options.authorizeGit } : {}),
      })
      if (workspaceResponse !== null) {
        return workspaceResponse
      }
    }

    if (skillCatalog !== undefined) {
      const skillResponse = await handleSkillRoutes(request, url, corsHeaders, { catalog: skillCatalog })
      if (skillResponse !== null) {
        return skillResponse
      }
    }

    if (mcp !== undefined) {
      const mcpResponse = await handleMcpRoutes(request, url, corsHeaders, { registry: mcp })
      if (mcpResponse !== null) {
        return mcpResponse
      }
    }

    if (options.lifecycle && options.approvalFingerprintKey) {
      try {
        const lifecycleResponse = await handleLifecycleRoutes(
          request,
          url,
          corsHeaders,
          options.lifecycle,
          agentRunManager,
          options.approvalFingerprintKey,
          rewindDeps,
        )
        if (lifecycleResponse) return lifecycleResponse
      } catch (err) {
        console.error("Lifecycle route error:", err)
        return sendError(500, "LIFECYCLE_ERROR", "Lifecycle operation failed", corsHeaders)
      }
    }

    const agentResponse = await handleAgentRoutes(request, url, corsHeaders, {
      agentRunManager,
      resolverOptions,
    })
    if (agentResponse !== null) {
      return agentResponse
    }

    const gatewayResponse = await handleGatewayRoutes(request, url, corsHeaders, {
      connections,
      loadProviderCatalog: () =>
        loadProviderCatalog(options.gatewayManagementEnv ?? process.env, options.fetchImpl),
    })
    if (gatewayResponse !== null) {
      return gatewayResponse
    }

    return sendError(
      404,
      "NOT_FOUND",
      `Route ${request.method} ${url.pathname} not found`,
      corsHeaders,
    )
  }
}

const windowsSystemDirectory = (): string => {
  return join(process.env.SystemRoot ?? "C:\\Windows", "System32")
}

const protectLifecycleDirectory = (directory: string): void => {
  if (!lstatSync(directory).isDirectory()) {
    throw new Error("Invalid lifecycle directory")
  }
  if (process.platform !== "win32") {
    chmodSync(directory, 0o700)
    return
  }

  const systemDir = windowsSystemDirectory()
  const identity = execFileSync(join(systemDir, "whoami.exe"), ["/user", "/fo", "csv", "/nh"], {
    encoding: "utf8",
    windowsHide: true,
  })
  const sid = /,"(S-1-(?:\d+-)*\d+)"/.exec(identity)?.[1]
  if (!sid) {
    throw new Error("Unable to identify the lifecycle storage owner")
  }

  execFileSync(
    join(systemDir, "icacls.exe"),
    [directory, "/inheritance:r", "/grant:r", `*${sid}:(OI)(CI)F`],
    { windowsHide: true, stdio: "pipe" },
  )
}

const createFileIfMissing = (path: string, content: string | Buffer): void => {
  try {
    writeFileSync(path, content, { flag: "wx", mode: 0o600 })
  } catch (error) {
    if (!(error instanceof Error) || !("code" in error) || error.code !== "EEXIST") {
      throw error
    }
  }
}

const ensureLifecycleStorage = (
  options: SidecarServerOptions,
): { databasePath: string; approvalFingerprintKey: Buffer } => {
  const directory = join(resolveSidecarDataDir(options), "lifecycle")
  mkdirSync(directory, { recursive: true, mode: 0o700 })
  protectLifecycleDirectory(directory)

  const keyPath = join(directory, "approval-key")
  createFileIfMissing(keyPath, randomBytes(32))

  const databasePath = join(directory, "lifecycle.sqlite")
  const storageFiles = [keyPath, databasePath, `${databasePath}-wal`, `${databasePath}-shm`]
  for (const filePath of storageFiles) {
    const stats = lstatSync(filePath, { throwIfNoEntry: false })
    if (!stats) continue
    if (!stats.isFile() || stats.nlink !== 1) {
      throw new Error("Invalid lifecycle database file")
    }
    if (process.platform === "win32") {
      execFileSync(join(windowsSystemDirectory(), "icacls.exe"), [filePath, "/reset"], {
        windowsHide: true,
        stdio: "pipe",
      })
    } else {
      chmodSync(filePath, 0o600)
    }
  }

  const approvalFingerprintKey = readFileSync(keyPath)
  if (approvalFingerprintKey.length !== 32) {
    throw new Error("Invalid approval key")
  }

  createFileIfMissing(databasePath, "")
  return { databasePath, approvalFingerprintKey }
}

const resolveSandboxOptionsFromEnv = (
  env: Readonly<Record<string, string | undefined>>,
): DockerSandboxManagerOptions | undefined => {
  const workspaceRoot = env.OPENAGENT_SANDBOX_WORKSPACE?.trim()
  if (workspaceRoot === undefined || workspaceRoot.length === 0) {
    return undefined
  }
  const dockerExecutable = env.OPENAGENT_DOCKER_PATH?.trim()
  if (dockerExecutable === undefined || dockerExecutable.length === 0 || !isAbsolute(dockerExecutable)) {
    throw new Error(
      "OPENAGENT_SANDBOX_WORKSPACE requires OPENAGENT_DOCKER_PATH to be an absolute Docker CLI path",
    )
  }
  const dockerContext = env.OPENAGENT_DOCKER_CONTEXT?.trim() || "default"
  const stagingRoot = env.OPENAGENT_SANDBOX_STAGING_ROOT?.trim()
  return {
    workspaceRoot,
    dockerExecutable,
    dockerContext,
    ...(stagingRoot !== undefined && stagingRoot.length > 0 ? { stagingRoot } : {}),
  }
}

/**
 * Starts the Bun HTTP/SSE server bound strictly to 127.0.0.1.
 */
export const startSidecarServer = async (
  options: SidecarServerOptions,
): Promise<SidecarServerHandle> => {
  let boundPort = 0
  const ownsClient = options.client === undefined
  const client = options.client ?? AI.make()

  const agentToolRegistry = buildAgentToolRegistry({
    ...(options.agentTools !== undefined ? { agentTools: options.agentTools } : {}),
    ...(options.enableFixtureTools !== undefined
      ? { enableFixtureTools: options.enableFixtureTools }
      : {}),
  })

  const { databasePath, approvalFingerprintKey } = ensureLifecycleStorage(options)
  const lifecycle = new LifecycleStore(databasePath)
  lifecycle.reconcile()
  lifecycle.expireApprovals()

  const sandboxOptions = options.sandbox ?? resolveSandboxOptionsFromEnv(process.env)
  let sandbox: AgentRunSandbox | undefined
  if (sandboxOptions !== undefined) {
    const sandboxManager = createDockerSandboxManager(sandboxOptions)
    await sandboxManager.initialize()
    sandbox = { manager: sandboxManager, workspacePath: sandboxOptions.workspaceRoot }
  }

  const terminals = options.terminals ??
    (sandbox !== undefined
      ? createTerminalManager({
          backend: createNativeTerminalBackend(),
          workspaceRoot: sandbox.workspacePath,
        })
      : undefined)

  const workspaceSnapshots =
    sandbox !== undefined
      ? createWorkspaceSnapshotStore({
          store: lifecycle,
          rootDir: join(dirname(databasePath), "workspace-snapshots"),
        })
      : undefined
  const permissions = createApprovalGate({ store: lifecycle, fingerprintKey: approvalFingerprintKey })
  const agentRunManager = new AgentRunManager({
    lifecycle,
    permissions,
    engine: createSdkExecutionEngine({ client, toolRegistry: agentToolRegistry }),
    toolRegistry: agentToolRegistry,
    ...(options.agentLimits !== undefined ? { limits: options.agentLimits } : {}),
    ...(sandbox !== undefined ? { sandbox } : {}),
    ...(workspaceSnapshots !== undefined ? { workspaceSnapshots } : {}),
  })

  let store: SqliteConnectionStore | undefined
  let connections: ProviderConnectionService | undefined
  let egressGuard: EgressGuardHandle | undefined
  let gateway: BifrostManagementClient | null = null
  let gatewayManagementEnv: Readonly<Record<string, string | undefined>> = process.env
  let gatewayProxyHost = "127.0.0.1"
  try {
    gatewayManagementEnv = options.gatewayManagementEnv ?? process.env
    gateway = managementClient(gatewayManagementEnv, options.fetchImpl)
    if (gateway) {
      const vault = resolveSecretVault(options)
      const gatewayIdentity = gatewayManagementEnv.OPENAGENT_GATEWAY_ID?.trim() || undefined
      if (gatewayIdentity !== undefined && !/^[a-f0-9]{32}$/.test(gatewayIdentity)) {
        throw new Error("Invalid managed gateway identity")
      }
      egressGuard = await startEgressGuard()
      gatewayProxyHost = gatewayIdentity ? "host.docker.internal" : "127.0.0.1"
      const egressProxyUrl = egressGuard.proxyUrl(gatewayProxyHost)
      store = new SqliteConnectionStore(databasePath)
      connections = new ProviderConnectionService(
        store,
        gateway,
        vault,
        gatewayIdentity ? { kind: "managed", id: gatewayIdentity } : { kind: "external" },
        egressProxyUrl,
      )
    }
  } catch {
    await egressGuard?.close()
    egressGuard = undefined
    gateway = null
    console.error("Provider management or secure storage unavailable")
  }

  let webCapabilities: WebCapabilityStatus = EMPTY_WEB_CAPABILITY_STATUS
  let webAdmin: WebAdminDependencies | undefined
  if (gateway !== null && egressGuard !== undefined) {
    try {
      const houndEnv = resolveHoundEnvConfig(gatewayManagementEnv)
      if (houndEnv !== null) {
        const profiles = resolveHoundProfiles(gatewayManagementEnv)
        const egressProxyUrl = egressGuard.proxyUrl("127.0.0.1")
        const houndHome = gatewayManagementEnv.OPENAGENT_HOUND_HOME?.trim()
        if (houndHome !== undefined && houndHome.length > 0) {
          // Hound's crawl and sitemap paths read only its own proxy config, so
          // point that at the guard before any tool can run.
          await writeHoundProxyConfig({ houndHome, egressProxyUrl })
        }
        const registered = await registerHoundMcp({
          management: gateway,
          gatewayUrl: houndEnv.gatewayUrl,
        })
        const provider = createHoundBifrostProvider({
          management: gateway,
          virtualKey: registered.virtualKey,
          searchToolName: registered.searchToolName,
          fetchToolName: registered.fetchToolName,
          crawlToolName: registered.crawlToolName,
          screenshotToolName: registered.screenshotToolName,
          cacheClearToolName: registered.cacheClearToolName,
          // Hound runs on the host, so it reaches the loopback egress guard
          // directly even when the Bifrost container uses host.docker.internal.
          egressProxyUrl,
        })
        const screenshotPatchApplied =
          houndHome !== undefined && houndHome.length > 0 && detectHoundProxyPatch(houndHome)
        const enablement = resolveWebCapabilityEnablement({
          providerConfigured: true,
          egressGuardConfigured: true,
          profiles,
          screenshotPatchApplied,
        })
        const webTools = createWebTools({
          enablement,
          searchProvider: provider,
          fetchProvider: provider,
          crawlProvider: provider,
        })
        for (const tool of webTools) {
          if (!agentToolRegistry.has(tool.name)) {
            agentToolRegistry.register(tool)
          }
        }
        webCapabilities = buildWebCapabilityStatus({
          configured: true,
          profiles,
          enablement,
        })
        webAdmin = {
          screenshotProvider: provider,
          screenshotEnabled: enablement.screenshot,
          cacheProvider: provider,
          egressProxyUrl,
        }
      }
    } catch (error: unknown) {
      webCapabilities = EMPTY_WEB_CAPABILITY_STATUS
      const message = error instanceof Error ? error.message : "unknown error"
      console.error(`Hound web tools unavailable: ${message}`)
    }
  }

  const workspaceManager = createWorkspaceManager({
    store: lifecycle,
    dataDir: resolveSidecarDataDir(options),
  })
  const preview = createPreviewOrigin({
    forbiddenPorts: () => (boundPort > 0 ? [boundPort] : []),
  })
  const handler = createSidecarApp({
    ...(connections ? { connections } : {}),
    lifecycle,
    approvalFingerprintKey,
    token: options.token,
    client,
    ...(options.fetchImpl ? { fetchImpl: options.fetchImpl } : {}),
    ...(options.gatewayManagementEnv !== undefined
      ? { gatewayManagementEnv: options.gatewayManagementEnv }
      : {}),
    agentToolRegistry,
    agentRunManager,
    webCapabilities,
    ...(webAdmin !== undefined ? { webAdmin } : {}),
    ...(options.resolverOptions !== undefined ? { resolverOptions: options.resolverOptions } : {}),
    ...(workspaceSnapshots !== undefined ? { workspaceSnapshots } : {}),
    ...(sandbox !== undefined ? { sandbox } : {}),
    ...(terminals !== undefined ? { terminals } : {}),
    getPort: () => boundPort,
    preview,
    workspaceManager,
  })

  const server = Bun.serve({
    hostname: options.host ?? "127.0.0.1",
    port: options.port ?? 0,
    fetch(request, nativeServer) {
      if (request.url.includes("/v1/provider-connections")) {
        nativeServer.timeout(request, 0)
      }
      if (
        request.method === "GET" &&
        /^\/v1\/sessions\/[^/]+\/events$/.test(new URL(request.url).pathname)
      ) {
        nativeServer.timeout(request, 0)
      }
      return handler(request)
    },
  })

  const expirationTimer = setInterval(() => {
    try {
      lifecycle.expireApprovals()
    } catch {
      console.error("Lifecycle approval expiration sweep failed")
    }
  }, 1_000)

  boundPort = server.port ?? 0

  return {
    host: "127.0.0.1",
    port: boundPort,
    close: async () => {
      clearInterval(expirationTimer)
      try {
        await agentRunManager.disposeAll()
      } finally {
        try {
          await server.stop(true)
          preview.close()
          await terminals?.close()
          await egressGuard?.close()
          store?.close()
          lifecycle.close()
        } finally {
          if (ownsClient) {
            await client.dispose()
          }
        }
      }
    },
  }
}
