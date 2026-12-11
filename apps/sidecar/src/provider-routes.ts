import type { AuthWorkflowManager } from "./auth-workflows.ts"
import type { ModelDiscoveryService } from "./model-discovery.ts"
import type { SidecarErrorResponse } from "./server.ts"
import { SidecarRequestError, isSupportedProvider } from "./model-resolver.ts"
import type { ProviderManager } from "./provider-manager.ts"
import type { AuthMode, DiscoveredModelRecord } from "./storage.ts"

const VALID_ID_PATTERN = /^[a-z0-9][a-z0-9._-]{0,63}$/

const isRecord = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value)

const parseOptionalJson = async (request: Request): Promise<Record<string, unknown>> => {
  const raw = await request.text()
  if (raw.trim().length === 0) {
    return {}
  }
  let decoded: unknown
  try {
    decoded = JSON.parse(raw) as unknown
  } catch (error: unknown) {
    throw new SidecarRequestError(400, "INVALID_JSON", "Request body must be valid JSON", {
      cause: error,
    })
  }
  if (!isRecord(decoded)) {
    throw new SidecarRequestError(400, "INVALID_REQUEST", "Request body must be a JSON object")
  }
  return decoded
}

const jsonOk = (status: number, body: unknown, corsHeaders: Record<string, string>): Response =>
  new Response(JSON.stringify(body), {
    status,
    headers: {
      "Content-Type": "application/json; charset=utf-8",
      ...corsHeaders,
    },
  })

const jsonError = (
  status: number,
  code: string,
  message: string,
  corsHeaders: Record<string, string>,
): Response => {
  const payload: SidecarErrorResponse = { error: { code, message } }
  return jsonOk(status, payload, corsHeaders)
}

export interface ProviderRouteDependencies {
  readonly providerManager: ProviderManager
  readonly authWorkflows: AuthWorkflowManager
  readonly modelDiscovery: ModelDiscoveryService
}

/**
 * Handles Feature 04 provider, plugin, and discovery HTTP routes under strict auth & validation.
 */
export const handleProviderRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  deps: ProviderRouteDependencies,
): Promise<Response | null> => {
  try {
    if (request.method === "GET" && url.pathname === "/v1/providers") {
      return jsonOk(200, { providers: deps.providerManager.listProviders() }, corsHeaders)
    }

    const connectMatch = /^\/v1\/providers\/([a-z0-9][a-z0-9._-]{0,63})\/connect$/.exec(url.pathname)
    if (request.method === "POST" && connectMatch?.[1]) {
      const providerId = decodeURIComponent(connectMatch[1])
      const body = await parseOptionalJson(request)
      const authMode = body.authMode ?? "apiKey"
      if (authMode !== "apiKey") {
        throw new SidecarRequestError(
          400,
          "INVALID_REQUEST",
          "Use /oauth/start or /device/start for OAuth and Device Code connections",
        )
      }
      if (typeof body.apiKey !== "string" || body.apiKey.trim().length === 0) {
        throw new SidecarRequestError(400, "INVALID_REQUEST", "apiKey must be a non-empty string")
      }
      if (body.baseURL !== undefined && typeof body.baseURL !== "string") {
        throw new SidecarRequestError(400, "INVALID_REQUEST", "baseURL must be a string")
      }
      if (body.defaultModel !== undefined && typeof body.defaultModel !== "string") {
        throw new SidecarRequestError(400, "INVALID_REQUEST", "defaultModel must be a string")
      }
      if (body.skipValidation !== undefined && typeof body.skipValidation !== "boolean") {
        throw new SidecarRequestError(400, "INVALID_REQUEST", "skipValidation must be a boolean")
      }

      const provider = await deps.providerManager.connectApiKey(providerId, {
        apiKey: body.apiKey,
        ...(body.baseURL !== undefined ? { baseURL: body.baseURL } : {}),
        ...(body.defaultModel !== undefined ? { defaultModel: body.defaultModel } : {}),
        ...(body.skipValidation !== undefined ? { skipValidation: body.skipValidation } : {}),
      })
      return jsonOk(200, { provider }, corsHeaders)
    }

    const disconnectMatch = /^\/v1\/providers\/([a-z0-9][a-z0-9._-]{0,63})\/disconnect$/.exec(
      url.pathname,
    )
    if (request.method === "POST" && disconnectMatch?.[1]) {
      const providerId = decodeURIComponent(disconnectMatch[1])
      const provider = await deps.providerManager.disconnect(providerId)
      return jsonOk(200, { provider }, corsHeaders)
    }

    const oauthStartMatch = /^\/v1\/providers\/([a-z0-9][a-z0-9._-]{0,63})\/oauth\/start$/.exec(
      url.pathname,
    )
    if (request.method === "POST" && oauthStartMatch?.[1]) {
      const providerId = decodeURIComponent(oauthStartMatch[1])
      const body = await parseOptionalJson(request)
      if ("clientSecret" in body) {
        throw new SidecarRequestError(
          400,
          "FORBIDDEN_CREDENTIAL_FIELD",
          "clientSecret must not be transmitted from the WebView",
        )
      }
      const scopes = Array.isArray(body.scopes)
        ? body.scopes.filter((s): s is string => typeof s === "string")
        : undefined
      const session = await deps.authWorkflows.startOAuthPkce(providerId, {
        ...(typeof body.clientId === "string" ? { clientId: body.clientId } : {}),
        ...(typeof body.authorizeUrl === "string" ? { authorizeUrl: body.authorizeUrl } : {}),
        ...(typeof body.tokenUrl === "string" ? { tokenUrl: body.tokenUrl } : {}),
        ...(scopes !== undefined ? { scopes } : {}),
        ...(typeof body.baseURL === "string" ? { baseURL: body.baseURL } : {}),
        ...(typeof body.defaultModel === "string" ? { defaultModel: body.defaultModel } : {}),
      })
      return jsonOk(200, session, corsHeaders)
    }

    const oauthStatusMatch = /^\/v1\/providers\/([a-z0-9][a-z0-9._-]{0,63})\/oauth\/status$/.exec(
      url.pathname,
    )
    if (request.method === "GET" && oauthStatusMatch?.[1]) {
      const providerId = decodeURIComponent(oauthStatusMatch[1])
      const flowId = url.searchParams.get("flowId")
      if (!flowId) {
        throw new SidecarRequestError(400, "INVALID_REQUEST", "Missing flowId query parameter")
      }
      return jsonOk(200, deps.authWorkflows.getOAuthStatus(providerId, flowId), corsHeaders)
    }

    const oauthCancelMatch = /^\/v1\/providers\/([a-z0-9][a-z0-9._-]{0,63})\/oauth\/cancel$/.exec(
      url.pathname,
    )
    if (request.method === "POST" && oauthCancelMatch?.[1]) {
      const providerId = decodeURIComponent(oauthCancelMatch[1])
      const body = await parseOptionalJson(request)
      if (body.flowId !== undefined && typeof body.flowId !== "string") {
        throw new SidecarRequestError(400, "INVALID_REQUEST", "flowId must be a string")
      }
      const flowId = typeof body.flowId === "string" ? body.flowId : undefined
      const result = deps.authWorkflows.cancelOAuth(providerId, flowId)
      return jsonOk(200, result, corsHeaders)
    }

    const deviceStartMatch = /^\/v1\/providers\/([a-z0-9][a-z0-9._-]{0,63})\/device\/start$/.exec(
      url.pathname,
    )
    if (request.method === "POST" && deviceStartMatch?.[1]) {
      const providerId = decodeURIComponent(deviceStartMatch[1])
      const body = await parseOptionalJson(request)
      if ("clientSecret" in body) {
        throw new SidecarRequestError(
          400,
          "FORBIDDEN_CREDENTIAL_FIELD",
          "clientSecret must not be transmitted from the WebView",
        )
      }
      const scopes = Array.isArray(body.scopes)
        ? body.scopes.filter((s): s is string => typeof s === "string")
        : undefined
      const session = await deps.authWorkflows.startDeviceAuth(providerId, {
        ...(typeof body.clientId === "string" ? { clientId: body.clientId } : {}),
        ...(typeof body.deviceAuthorizationUrl === "string"
          ? { deviceAuthorizationUrl: body.deviceAuthorizationUrl }
          : {}),
        ...(typeof body.tokenUrl === "string" ? { tokenUrl: body.tokenUrl } : {}),
        ...(scopes !== undefined ? { scopes } : {}),
        ...(typeof body.baseURL === "string" ? { baseURL: body.baseURL } : {}),
        ...(typeof body.defaultModel === "string" ? { defaultModel: body.defaultModel } : {}),
      })
      return jsonOk(200, session, corsHeaders)
    }

    const deviceStatusMatch = /^\/v1\/providers\/([a-z0-9][a-z0-9._-]{0,63})\/device\/status$/.exec(
      url.pathname,
    )
    if (request.method === "GET" && deviceStatusMatch?.[1]) {
      const providerId = decodeURIComponent(deviceStatusMatch[1])
      const flowId = url.searchParams.get("flowId")
      if (!flowId) {
        throw new SidecarRequestError(400, "INVALID_REQUEST", "Missing flowId query parameter")
      }
      return jsonOk(200, deps.authWorkflows.getDeviceStatus(providerId, flowId), corsHeaders)
    }

    const deviceCancelMatch = /^\/v1\/providers\/([a-z0-9][a-z0-9._-]{0,63})\/device\/cancel$/.exec(
      url.pathname,
    )
    if (request.method === "POST" && deviceCancelMatch?.[1]) {
      const providerId = decodeURIComponent(deviceCancelMatch[1])
      const body = await parseOptionalJson(request)
      const flowId = typeof body.flowId === "string" ? body.flowId : undefined
      const cancelled = deps.authWorkflows.cancelDeviceAuth(providerId, flowId)
      return jsonOk(200, { cancelled }, corsHeaders)
    }

    if (request.method === "GET" && url.pathname === "/v1/plugins") {
      return jsonOk(200, { plugins: deps.providerManager.pluginRegistry.listSummaries() }, corsHeaders)
    }

    if (request.method === "POST" && url.pathname === "/v1/plugins") {
      const body = await parseOptionalJson(request)
      const id = typeof body.id === "string" ? body.id.trim() : ""
      const name = typeof body.name === "string" ? body.name.trim() : ""
      const kind = body.kind
      const baseURL = typeof body.baseURL === "string" ? body.baseURL.trim() : ""

      if (!VALID_ID_PATTERN.test(id)) {
        throw new SidecarRequestError(400, "INVALID_REQUEST", "Plugin id must match ^[a-z0-9][a-z0-9._-]{0,63}$")
      }
      if (isSupportedProvider(id)) {
        throw new SidecarRequestError(400, "INVALID_REQUEST", `Plugin id "${id}" collides with a built-in provider`)
      }
      if (name.length === 0) {
        throw new SidecarRequestError(400, "INVALID_REQUEST", "Plugin name must be a non-empty string")
      }
      if (kind !== "openai-compatible" && kind !== "anthropic-compatible") {
        throw new SidecarRequestError(
          400,
          "INVALID_REQUEST",
          'Declarative HTTP plugin kind must be "openai-compatible" or "anthropic-compatible"',
        )
      }
      try {
        const parsedBase = new URL(baseURL)
        if (parsedBase.protocol !== "https:" && parsedBase.protocol !== "http:") {
          throw new Error("Invalid scheme")
        }
      } catch (err: unknown) {
        throw new SidecarRequestError(400, "INVALID_REQUEST", "Plugin baseURL must be a valid http(s) URL", {
          cause: err,
        })
      }

      const rawModes = Array.isArray(body.supportedAuthModes)
        ? body.supportedAuthModes.filter(
            (m): m is AuthMode => m === "apiKey" || m === "oauthPkce" || m === "deviceCode" || m === "none",
          )
        : (["apiKey"] as const)
      const supportedAuthModes: ReadonlyArray<AuthMode> = rawModes.length > 0 ? rawModes : ["apiKey"]
      const supportsDiscovery =
        typeof body.supportsDiscovery === "boolean" ? body.supportsDiscovery : true
      const staticModels: Array<DiscoveredModelRecord> = []
      if (Array.isArray(body.staticModels)) {
        for (const item of body.staticModels) {
          if (isRecord(item) && typeof item.id === "string" && item.id.trim().length > 0) {
            staticModels.push({
              id: item.id.trim(),
              provider: id,
              kind: "language",
              ...(typeof item.name === "string" ? { name: item.name } : {}),
            })
          }
        }
      }

      const plugin = await deps.providerManager.pluginRegistry.registerDeclarative({
        id,
        name,
        kind,
        baseURL,
        supportedAuthModes,
        supportsDiscovery,
        staticModels,
      })
      return jsonOk(201, { plugin }, corsHeaders)
    }

    const pluginDeleteMatch = /^\/v1\/plugins\/([a-z0-9][a-z0-9._-]{0,63})$/.exec(url.pathname)
    if (request.method === "DELETE" && pluginDeleteMatch?.[1]) {
      const pluginId = decodeURIComponent(pluginDeleteMatch[1])
      try {
        await deps.providerManager.disconnect(pluginId)
      } catch (err: unknown) {
        void err
      }
      const unloaded = await deps.providerManager.pluginRegistry.unload(pluginId, {
        removePersisted: true,
      })
      if (!unloaded) {
        throw new SidecarRequestError(404, "PLUGIN_NOT_FOUND", `Plugin "${pluginId}" is not registered`)
      }
      return jsonOk(200, { unloaded: true }, corsHeaders)
    }

    const modelsGetMatch = /^\/v1\/providers\/([a-z0-9][a-z0-9._-]{0,63})\/models$/.exec(
      url.pathname,
    )
    if (request.method === "GET" && modelsGetMatch?.[1]) {
      const providerId = decodeURIComponent(modelsGetMatch[1])
      const refresh = url.searchParams.get("refresh") === "true"
      const catalog = await deps.modelDiscovery.discover(providerId, { refresh })
      return jsonOk(200, catalog, corsHeaders)
    }

    const modelsRefreshMatch = /^\/v1\/providers\/([a-z0-9][a-z0-9._-]{0,63})\/models\/refresh$/.exec(
      url.pathname,
    )
    if (request.method === "POST" && modelsRefreshMatch?.[1]) {
      const providerId = decodeURIComponent(modelsRefreshMatch[1])
      const catalog = await deps.modelDiscovery.discover(providerId, { refresh: true })
      return jsonOk(200, catalog, corsHeaders)
    }

    return null
  } catch (error: unknown) {
    if (error instanceof SidecarRequestError) {
      return jsonError(error.status, error.code, error.message, corsHeaders)
    }
    const message = error instanceof Error ? error.message : "Unexpected provider route error"
    return jsonError(500, "INTERNAL_ERROR", message, corsHeaders)
  }
}
