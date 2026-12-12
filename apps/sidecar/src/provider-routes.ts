import { gatewayConfig, type ModelResolverOptions, SidecarRequestError } from "./model-resolver.ts"
import type { ProviderCatalogResponse } from "./gateway/contracts.ts"

export interface ProviderRouteDependencies extends ModelResolverOptions {
  readonly loadProviderCatalog?: () => Promise<ProviderCatalogResponse | null>
}

export async function handleProviderRoutes(
  request: Request,
  url: URL,
  headers: Record<string, string>,
  options: ProviderRouteDependencies,
  fetchImpl = globalThis.fetch,
): Promise<Response | null> {
  if (request.method === "GET" && url.pathname === "/v1/providers/catalog") {
    try {
      const catalog = await options.loadProviderCatalog?.()
      if (!catalog) {
        return Response.json({
          error: { code: "GATEWAY_NOT_CONFIGURED", message: "Provider management is not configured" },
        }, { status: 503, headers })
      }
      return Response.json(catalog, { headers: { ...headers, "Cache-Control": "no-store" } })
    } catch {
      return Response.json({
        error: { code: "GATEWAY_UNAVAILABLE", message: "Unable to load provider catalog" },
      }, { status: 502, headers })
    }
  }

  const list = request.method === "GET" && url.pathname === "/v1/providers"
  const models = request.method === "GET" && url.pathname === "/v1/providers/bifrost/models"
  const refresh = request.method === "POST" && url.pathname === "/v1/providers/bifrost/models/refresh"
  if (!list && !models && !refresh) return null

  const providerId = "bifrost"
  try {
    const { baseURL, apiKey, defaultModel } = gatewayConfig(options)
    if (list) {
      return Response.json({ providers: [{
        providerId, name: "Bifrost", source: "builtin", status: "connected",
        authMode: "none", supportedAuthModes: [], defaultModel,
      }] }, { headers })
    }
    const response = await fetchImpl(baseURL + "/models", {
      headers: { "x-bf-vk": apiKey },
      redirect: "error",
      signal: AbortSignal.any([request.signal, AbortSignal.timeout(15000)]),
    })
    if (!response.ok) throw new Error()
    const body: unknown = await response.json()
    if (!body || typeof body !== "object" || !("data" in body) || !Array.isArray(body.data)) throw new Error()
    const records = body.data.map((item: unknown) => {
      if (!item || typeof item !== "object" || !("id" in item) ||
          typeof item.id !== "string" || !item.id.trim()) throw new Error()
      return { id: item.id.trim(), provider: providerId, kind: "language" }
    })
    return Response.json({ providerId, models: records, source: "remote", fetchedAt: Date.now() }, { headers })
  } catch (error) {
    const failure = error instanceof SidecarRequestError ? error :
      new SidecarRequestError(502, "DISCOVERY_FAILED", "Could not load Bifrost models. Check gateway access or enter a model ID.")
    return Response.json({ error: { code: failure.code, message: failure.message } }, { headers, status: failure.status })
  }
}
