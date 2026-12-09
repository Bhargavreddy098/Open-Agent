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
        "Access-Control-Allow-Methods": "GET, POST, DELETE, OPTIONS",
        "Access-Control-Allow-Headers": "Authorization, Content-Type",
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
  const agentRunManager = new AgentRunManager({
    client,
    toolRegistry: agentToolRegistry,
    ...(options.agentLimits !== undefined ? { limits: options.agentLimits } : {}),
  })

  const handler = createSidecarApp({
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
    fetch: handler,
  })

  boundPort = server.port ?? 0

  return {
    host: "127.0.0.1",
    port: boundPort,
    close: async (): Promise<void> => {
      authWorkflows.disposeAll()
      try {
        await agentRunManager.disposeAll()
      } finally {
        try {
          await server.stop(true)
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
