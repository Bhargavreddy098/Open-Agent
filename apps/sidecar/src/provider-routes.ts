import type { ProviderCatalogResponse } from "./gateway/contracts.ts"
import { sendError, sendJson } from "./http.ts"
import {
  gatewayConfig,
  SidecarRequestError,
  type ModelResolverOptions,
} from "./model-resolver.ts"

export interface ProviderRouteDependencies extends ModelResolverOptions {
  readonly loadProviderCatalog?: () => Promise<ProviderCatalogResponse | null>
}

const handleCatalogRoute = async (
  headers: Record<string, string>,
  options: ProviderRouteDependencies,
): Promise<Response> => {
  try {
    const catalog = await options.loadProviderCatalog?.()
    if (!catalog) {
      return sendError(
        503,
        "GATEWAY_NOT_CONFIGURED",
        "Provider management is not configured",
        headers,
      )
    }
    return sendJson(200, catalog, { ...headers, "Cache-Control": "no-store" })
  } catch {
    return sendError(502, "GATEWAY_UNAVAILABLE", "Unable to load provider catalog", headers)
  }
}

export const handleProviderRoutes = async (
  request: Request,
  url: URL,
  headers: Record<string, string>,
  options: ProviderRouteDependencies,
  fetchImpl = globalThis.fetch,
): Promise<Response | null> => {
  if (request.method === "GET" && url.pathname === "/v1/providers/catalog") {
    return handleCatalogRoute(headers, options)
  }

  const isListProviders = request.method === "GET" && url.pathname === "/v1/providers"
  const isGetModels = request.method === "GET" && url.pathname === "/v1/providers/bifrost/models"
  const isRefreshModels =
    request.method === "POST" && url.pathname === "/v1/providers/bifrost/models/refresh"

  if (!isListProviders && !isGetModels && !isRefreshModels) {
    return null
  }

  const providerId = "bifrost"
  try {
    const { baseURL, apiKey, defaultModel } = gatewayConfig(options)

    if (isListProviders) {
      return sendJson(
        200,
        {
          providers: [
            {
              providerId,
              name: "Bifrost",
              source: "builtin",
              status: "connected",
              authMode: "none",
              supportedAuthModes: [],
              defaultModel,
            },
          ],
        },
        headers,
      )
    }

    const response = await fetchImpl(`${baseURL}/models`, {
      headers: { "x-bf-vk": apiKey },
      redirect: "error",
      signal: AbortSignal.any([request.signal, AbortSignal.timeout(15000)]),
    })

    if (!response.ok) {
      throw new Error(`Upstream models responded with HTTP ${response.status}`)
    }

    const body: unknown = await response.json()
    if (!body || typeof body !== "object" || !("data" in body) || !Array.isArray(body.data)) {
      throw new Error("Malformed Bifrost models payload")
    }

    const models = body.data.map((item: unknown) => {
      if (
        !item ||
        typeof item !== "object" ||
        !("id" in item) ||
        typeof item.id !== "string" ||
        !item.id.trim()
      ) {
        throw new Error("Invalid Bifrost model item")
      }
      return { id: item.id.trim(), provider: providerId, kind: "language" }
    })

    return sendJson(
      200,
      {
        providerId,
        models,
        source: "remote",
        fetchedAt: Date.now(),
      },
      headers,
    )
  } catch (error) {
    const failure =
      error instanceof SidecarRequestError
        ? error
        : new SidecarRequestError(
            502,
            "DISCOVERY_FAILED",
            "Could not load Bifrost models. Check gateway access or enter a model ID.",
          )
    return sendError(failure.status, failure.code, failure.message, headers)
  }
}
