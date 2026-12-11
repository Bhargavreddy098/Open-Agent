import { chmodSync, lstatSync, mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { execFileSync } from "node:child_process"
import { randomBytes } from "node:crypto"
import { join } from "node:path"
import { LifecycleStore } from "./lifecycle-store.ts"
import { handleLifecycleRoutes } from "./lifecycle-routes.ts"
import { handleAgentRoutes } from "./agent-routes.ts"
import { AgentRunManager } from "./agent-runtime.ts"
import { AgentToolRegistry, fixtureEchoTool, type HostAgentTool } from "./agent-tools.ts"
import type { AgentRuntimeLimits } from "./agent-types.ts"
import { AuthWorkflowManager } from "./auth-workflows.ts"
import { timingSafeEqual } from "node:crypto"
import { AI, type AIClient, type ModelRecord } from "@openagent/ai"
import { ModelDiscoveryService } from "./model-discovery.ts"
import {
  SidecarRequestError,
  resolveSidecarModel,
  type ModelResolverOptions,
} from "./model-resolver.ts"
import { PluginRegistry, type ProviderPluginDescriptor } from "./plugin-registry.ts"
import { ProviderManager } from "./provider-manager.ts"
import { handleProviderRoutes } from "./provider-routes.ts"
import { resolveSecretVault, type SidecarSecretVault } from "./secret-vault.ts"
import { createSseResponseStream } from "./sse.ts"
import { SidecarDataStore, resolveSidecarDataDir } from "./storage.ts"
import { parseChatStreamPayload, toSdkInputFields } from "./validation.ts"

export interface SidecarErrorResponse {
  readonly error: {
    readonly code: string
    readonly message: string
    readonly details?: unknown
  }
}

export interface HealthResponse {
  readonly status: "ok"
  readonly port: number
  readonly uptimeMs: number
}

export interface SidecarAppOptions {
  readonly lifecycle?: LifecycleStore
  readonly approvalFingerprintKey?: Uint8Array
  readonly token: string
  readonly client?: AIClient
  readonly defaultModel?: ModelRecord<"language", Record<string, unknown>>
  readonly resolverOptions?: ModelResolverOptions
  readonly providerManager?: ProviderManager
  readonly pluginRegistry?: PluginRegistry
  readonly authWorkflows?: AuthWorkflowManager
  readonly modelDiscovery?: ModelDiscoveryService
  readonly dataDir?: string
  readonly vault?: SidecarSecretVault
  readonly fetchImpl?: typeof globalThis.fetch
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
  readonly defaultModel?: ModelRecord<"language", Record<string, unknown>>
  readonly resolverOptions?: ModelResolverOptions
  readonly dataDir?: string
  readonly vault?: SidecarSecretVault
  readonly plugins?: ReadonlyArray<ProviderPluginDescriptor>
  readonly fetchImpl?: typeof globalThis.fetch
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

const buildCorsHeaders = (origin: string | null): Record<string, string> =>
  origin !== null
    ? {
        "Access-Control-Allow-Origin": origin,
        "Access-Control-Allow-Methods": "GET, POST, PUT, DELETE, OPTIONS",
        "Access-Control-Allow-Headers": "Authorization, Content-Type, Last-Event-ID",
        Vary: "Origin",
      }
    : {}

const jsonErrorResponse = (
  status: number,
  code: string,
  message: string,
  corsHeaders: Record<string, string>,
): Response => {
  const payload: SidecarErrorResponse = {
    error: { code, message },
  }
  return new Response(JSON.stringify(payload), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      ...corsHeaders,
    },
  })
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
 * Builds the pure Request -> Response handler enforcing zero-trust Origin/Bearer checks,
 * GET /health, and POST /v1/chat/stream.
 */
export const createSidecarApp = (
  options: SidecarAppOptions,
): ((request: Request) => Promise<Response>) => {
  if (options.token.trim().length === 0) {
    throw new Error("Sidecar requires a non-empty per-session bearer token")
  }

  const startedAt = Date.now()
  const client = options.client ?? AI.make()
  const dataStore =
    options.providerManager?.dataStore ??
    new SidecarDataStore(resolveSidecarDataDir({ ...(options.dataDir !== undefined ? { dataDir: options.dataDir } : {}) }))
  const pluginRegistry = options.pluginRegistry ?? new PluginRegistry({ dataStore })
  const vault =
    options.providerManager?.vault ??
    resolveSecretVault({
      ...(options.vault !== undefined ? { vault: options.vault } : {}),
      ...(options.fetchImpl !== undefined ? { fetchImpl: options.fetchImpl } : {}),
    })
  const providerManager =
    options.providerManager ??
    new ProviderManager({
      dataStore,
      vault,
      pluginRegistry,
      ...(options.fetchImpl !== undefined ? { fetchImpl: options.fetchImpl } : {}),
    })
  const authWorkflows =
    options.authWorkflows ??
    new AuthWorkflowManager({
      providerManager,
      ...(options.fetchImpl !== undefined ? { fetchImpl: options.fetchImpl } : {}),
    })
  const modelDiscovery =
    options.modelDiscovery ??
    new ModelDiscoveryService({
      providerManager,
      ...(options.fetchImpl !== undefined ? { fetchImpl: options.fetchImpl } : {}),
    })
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

  const resolverOptions: ModelResolverOptions = {
    providerManager,
    ...(options.resolverOptions ?? {}),
    ...(options.defaultModel !== undefined ? { defaultModel: options.defaultModel } : {}),
  }

  return async (request: Request): Promise<Response> => {
    const origin = request.headers.get("origin")
    if (origin !== null && !isAllowedOrigin(origin)) {
      return jsonErrorResponse(403, "FORBIDDEN_ORIGIN", "Origin is not allowed", {})
    }

    const corsHeaders = buildCorsHeaders(origin)
    if (request.method === "OPTIONS") {
      return new Response(null, {
        status: 204,
        headers: corsHeaders,
      })
    }

    if (!verifyBearerToken(request.headers.get("authorization"), options.token)) {
      return jsonErrorResponse(
        401,
        "UNAUTHORIZED",
        "Missing or invalid session token",
        corsHeaders,
      )
    }

    const url = new URL(request.url)

    if (request.method === "GET" && url.pathname === "/health") {
      const body: HealthResponse = {
        status: "ok",
        port: options.getPort?.() ?? 0,
        uptimeMs: Math.max(0, Date.now() - startedAt),
      }
      return new Response(JSON.stringify(body), {
        status: 200,
        headers: {
          "Content-Type": "application/json; charset=utf-8",
          ...corsHeaders,
        },
      })
    }

    if (request.method === "POST" && url.pathname === "/v1/chat/stream") {
      let rawText: string
      try {
        rawText = await request.text()
      } catch (error: unknown) {
        const message =
          error instanceof Error ? error.message : "Failed to read request body"
        return jsonErrorResponse(400, "INVALID_REQUEST", message, corsHeaders)
      }

      try {
        const payload = parseChatStreamPayload(rawText)
        const model = await resolveSidecarModel(
          {
            ...(payload.provider !== undefined ? { provider: payload.provider } : {}),
            ...(payload.model !== undefined ? { model: payload.model } : {}),
            ...(payload.baseURL !== undefined ? { baseURL: payload.baseURL } : {}),
          },
          resolverOptions,
        )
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
      } catch (error: unknown) {
        if (error instanceof SidecarRequestError) {
          return jsonErrorResponse(error.status, error.code, error.message, corsHeaders)
        }
        const message = error instanceof Error ? error.message : "Unexpected sidecar error"
        return jsonErrorResponse(500, "INTERNAL_ERROR", message, corsHeaders)
      }
    }

    if (options.lifecycle && options.approvalFingerprintKey) {
      try {
        const lifecycleResponse = await handleLifecycleRoutes(
          request, url, corsHeaders, options.lifecycle, agentRunManager, options.approvalFingerprintKey,
        )
        if (lifecycleResponse) return lifecycleResponse
      } catch {
        return jsonErrorResponse(500, "LIFECYCLE_ERROR", "Lifecycle operation failed", corsHeaders)
      }
    }

    const agentResponse = await handleAgentRoutes(request, url, corsHeaders, {
      agentRunManager,
      resolverOptions,
    })
    if (agentResponse !== null) {
      return agentResponse
    }

    const providerResponse = await handleProviderRoutes(request, url, corsHeaders, {
      providerManager,
      authWorkflows,
      modelDiscovery,
    })
    if (providerResponse !== null) {
      return providerResponse
    }

    return jsonErrorResponse(404, "NOT_FOUND", `Route ${request.method} ${url.pathname} not found`, corsHeaders)
  }
}

const windowsSystemDirectory = (): string => join(process.env.SystemRoot ?? "C:\\Windows", "System32")

function protectLifecycleDirectory(directory: string): void {
  if (!lstatSync(directory).isDirectory()) throw new Error("Invalid lifecycle directory")
  if (process.platform !== "win32") {
    chmodSync(directory, 0o700)
    return
  }
  const systemDirectory = windowsSystemDirectory()
  const identity = execFileSync(join(systemDirectory, "whoami.exe"), ["/user", "/fo", "csv", "/nh"], {
    encoding: "utf8", windowsHide: true,
  })
  const sid = /,"(S-1-(?:\d+-)*\d+)"/.exec(identity)?.[1]
  if (!sid) throw new Error("Unable to identify the lifecycle storage owner")
  execFileSync(join(systemDirectory, "icacls.exe"), [directory, "/inheritance:r", "/grant:r", `*${sid}:(OI)(CI)F`], {
    windowsHide: true, stdio: "pipe",
  })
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
  const dataStore = new SidecarDataStore(
    resolveSidecarDataDir({
      ...(options.dataDir !== undefined ? { dataDir: options.dataDir } : {}),
    }),
  )
  const pluginRegistry = new PluginRegistry({ dataStore })
  await pluginRegistry.loadPersistedPlugins()
  for (const plugin of options.plugins ?? []) {
    await pluginRegistry.register(plugin, { persist: false })
  }

  const vault = resolveSecretVault({
    ...(options.vault !== undefined ? { vault: options.vault } : {}),
    ...(options.fetchImpl !== undefined ? { fetchImpl: options.fetchImpl } : {}),
  })
  const providerManager = new ProviderManager({
    dataStore,
    vault,
    pluginRegistry,
    ...(options.fetchImpl !== undefined ? { fetchImpl: options.fetchImpl } : {}),
  })
  const authWorkflows = new AuthWorkflowManager({
    providerManager,
    ...(options.fetchImpl !== undefined ? { fetchImpl: options.fetchImpl } : {}),
  })
  const modelDiscovery = new ModelDiscoveryService({
    providerManager,
    ...(options.fetchImpl !== undefined ? { fetchImpl: options.fetchImpl } : {}),
  })
  const agentToolRegistry = buildAgentToolRegistry({
    ...(options.agentTools !== undefined ? { agentTools: options.agentTools } : {}),
    ...(options.enableFixtureTools !== undefined
      ? { enableFixtureTools: options.enableFixtureTools }
      : {}),
  })
  const directory = join(dataStore.dataDir, "lifecycle")
  mkdirSync(directory, { recursive: true, mode: 0o700 })
  protectLifecycleDirectory(directory)
  const keyPath = join(directory, "approval-key")
  try {
    writeFileSync(keyPath, randomBytes(32), { flag: "wx", mode: 0o600 })
  } catch (error) {
    if (!(error instanceof Error) || !("code" in error) || error.code !== "EEXIST") throw error
  }
  const databasePath = join(directory, "lifecycle.sqlite")
  for (const path of [keyPath, databasePath, `${databasePath}-wal`, `${databasePath}-shm`]) {
    const stats = lstatSync(path, { throwIfNoEntry: false })
    if (!stats) continue
    if (!stats.isFile() || stats.nlink !== 1) throw new Error("Invalid lifecycle database file")
    if (process.platform === "win32") {
      execFileSync(join(windowsSystemDirectory(), "icacls.exe"), [path, "/reset"], { windowsHide: true, stdio: "pipe" })
    } else {
      chmodSync(path, 0o600)
    }
  }
  const approvalFingerprintKey = readFileSync(keyPath)
  if (approvalFingerprintKey.length !== 32) throw new Error("Invalid approval key")
  try {
    writeFileSync(databasePath, "", { flag: "wx", mode: 0o600 })
  } catch (error) {
    if (!(error instanceof Error) || !("code" in error) || error.code !== "EEXIST") throw error
  }
  const lifecycle = new LifecycleStore(databasePath)
  lifecycle.reconcile()
  lifecycle.expireApprovals()
  const agentRunManager = new AgentRunManager({
    lifecycle,
    client,
    toolRegistry: agentToolRegistry,
    ...(options.agentLimits !== undefined ? { limits: options.agentLimits } : {}),
  })

  const handler = createSidecarApp({
    lifecycle,
    approvalFingerprintKey,
    token: options.token,
    client,
    pluginRegistry,
    providerManager,
    authWorkflows,
    modelDiscovery,
    agentToolRegistry,
    agentRunManager,
    ...(options.defaultModel !== undefined ? { defaultModel: options.defaultModel } : {}),
    ...(options.resolverOptions !== undefined ? { resolverOptions: options.resolverOptions } : {}),
    getPort: () => boundPort,
  })

  const server = Bun.serve({
    hostname: options.host ?? "127.0.0.1",
    port: options.port ?? 0,
    fetch(request, nativeServer) {
      if (request.method === "GET" && /^\/v1\/sessions\/[^/]+\/events$/.test(new URL(request.url).pathname)) {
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
    close: async (): Promise<void> => {
      clearInterval(expirationTimer)
      authWorkflows.disposeAll()
      try {
        await agentRunManager.disposeAll()
      } finally {
        try {
          await server.stop(true)
          lifecycle.close()
        } finally {
          try {
            await pluginRegistry.disposeAll()
          } finally {
            if (ownsClient) {
              await client.dispose()
            }
          }
        }
      }
    },
  }
}
