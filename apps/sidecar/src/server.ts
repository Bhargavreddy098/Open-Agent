import { chmodSync, lstatSync, mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { execFileSync } from "node:child_process"
import { randomBytes, timingSafeEqual } from "node:crypto"
import { join } from "node:path"
import { AI, type AIClient } from "@openagent/ai"
import { handleAgentRoutes } from "./agent-routes.ts"
import { AgentRunManager } from "./agent-runtime.ts"
import { AgentToolRegistry, fixtureEchoTool, type HostAgentTool } from "./agent-tools.ts"
import type { AgentRuntimeLimits } from "./agent-types.ts"
import { handleConnectionRoutes } from "./connection-routes.ts"
import { loadProviderCatalog, managementClient } from "./gateway/catalog-service.ts"
import { ProviderConnectionService } from "./gateway/connection-service.ts"
import { SqliteConnectionStore } from "./gateway/connection-store.ts"
import { startEgressGuard, type EgressGuardHandle } from "./gateway/egress-guard.ts"
import { sendError, sendJson, type SidecarErrorResponse } from "./http.ts"
import { handleLifecycleRoutes } from "./lifecycle-routes.ts"
import { LifecycleStore } from "./lifecycle-store.ts"
import {
  resolveSidecarModel,
  SidecarRequestError,
  type ModelResolverOptions,
} from "./model-resolver.ts"
import { handleProviderRoutes } from "./provider-routes.ts"
import { resolveSecretVault, type SidecarSecretVault } from "./secret-vault.ts"
import { createSseResponseStream } from "./sse.ts"
import { resolveSidecarDataDir } from "./storage.ts"
import { parseChatStreamPayload, toSdkInputFields } from "./validation.ts"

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
    "Access-Control-Allow-Methods": "GET, POST, PUT, DELETE, OPTIONS",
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

const handleChatStreamRoute = async (
  request: Request,
  corsHeaders: Record<string, string>,
  client: AIClient,
  resolverOptions: ModelResolverOptions,
): Promise<Response> => {
  let rawText: string
  try {
    rawText = await request.text()
  } catch (error) {
    const message = error instanceof Error ? error.message : "Failed to read request body"
    return sendError(400, "INVALID_REQUEST", message, corsHeaders)
  }

  try {
    const payload = parseChatStreamPayload(rawText)
    const model = await resolveSidecarModel(payload, resolverOptions)
    const sdkInput = toSdkInputFields(payload)
    const sseStream = createSseResponseStream({
      client,
      model,
      input: sdkInput,
      requestSignal: request.signal,
    })

    return new Response(sseStream, {
      status: 200,
      headers: {
        "Content-Type": "text/event-stream; charset=utf-8",
        "Cache-Control": "no-cache",
        ...corsHeaders,
      },
    })
  } catch (error) {
    if (error instanceof SidecarRequestError) {
      return sendError(error.status, error.code, error.message, corsHeaders)
    }
    const message = error instanceof Error ? error.message : "Unexpected sidecar error"
    return sendError(500, "INTERNAL_ERROR", message, corsHeaders)
  }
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

  const agentRunManager =
    options.agentRunManager ??
    new AgentRunManager({
      client,
      toolRegistry: agentToolRegistry,
      ...(options.agentLimits !== undefined ? { limits: options.agentLimits } : {}),
    })

  const connections = options.connections
  const resolverOptions: ModelResolverOptions = {
    ...options.resolverOptions,
    ...(connections ? { resolveCredential: connections.resolveCredential.bind(connections) } : {}),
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

    if (request.method === "POST" && url.pathname === "/v1/chat/stream") {
      return handleChatStreamRoute(request, corsHeaders, client, resolverOptions)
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

    if (url.pathname.startsWith("/v1/provider-connections")) {
      return handleConnectionRoutes(request, url.pathname, corsHeaders, connections)
    }

    const providerResponse = await handleProviderRoutes(request, url, corsHeaders, {
      loadProviderCatalog: () =>
        loadProviderCatalog(options.gatewayManagementEnv ?? process.env, options.fetchImpl),
    })
    if (providerResponse !== null) {
      return providerResponse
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

  const agentRunManager = new AgentRunManager({
    lifecycle,
    client,
    toolRegistry: agentToolRegistry,
    ...(options.agentLimits !== undefined ? { limits: options.agentLimits } : {}),
  })

  let store: SqliteConnectionStore | undefined
  let connections: ProviderConnectionService | undefined
  let egressGuard: EgressGuardHandle | undefined
  try {
    const gatewayEnv = options.gatewayManagementEnv ?? process.env
    const gateway = managementClient(gatewayEnv, options.fetchImpl)
    if (gateway) {
      const vault = resolveSecretVault(options)
      const gatewayIdentity = gatewayEnv.OPENAGENT_GATEWAY_ID?.trim() || undefined
      if (gatewayIdentity !== undefined && !/^[a-f0-9]{32}$/.test(gatewayIdentity)) {
        throw new Error("Invalid managed gateway identity")
      }
      egressGuard = await startEgressGuard()
      const proxyHost = gatewayIdentity ? "host.docker.internal" : "127.0.0.1"
      const egressProxyUrl = egressGuard.proxyUrl(proxyHost)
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
    console.error("Provider management or secure storage unavailable")
  }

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
    ...(options.resolverOptions !== undefined ? { resolverOptions: options.resolverOptions } : {}),
    getPort: () => boundPort,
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
