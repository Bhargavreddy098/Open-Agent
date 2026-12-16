import type { ProviderCatalogResponse } from "./gateway/contracts.ts"
import { sendError, sendJson } from "./http.ts"

export interface ProviderRouteDependencies {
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

/**
 * Serves the provider catalog only. The pre-connection-scoped provider listing
 * and model routes are retired: Bifrost is an internal gateway, and inference
 * credentials are always resolved per connection.
 */
export const handleProviderRoutes = async (
  request: Request,
  url: URL,
  headers: Record<string, string>,
  options: ProviderRouteDependencies,
): Promise<Response | null> => {
  if (request.method === "GET" && url.pathname === "/v1/providers/catalog") {
    return handleCatalogRoute(headers, options)
  }
  return null
}
