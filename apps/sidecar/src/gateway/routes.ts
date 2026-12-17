import {
  ConnectionConflict,
  ConnectionMissing,
  type ProviderConnectionService,
} from "./connections/service.ts"
import { InvalidConnection, parseApiKey, parseConnection } from "./connections/schemas.ts"
import type { ProviderCatalogResponse } from "./contracts.ts"
import { sendError, sendJson } from "../http/respond.ts"

const CONNECTION_ACTION_PATTERN =
  /^\/v1\/provider-connections\/([a-z0-9_-]{1,64})(?:\/(models|models\/refresh|rotate|recover|delete))?$/

const SAFE_GATEWAY_MESSAGES: Readonly<Record<string, string>> = {
  "Provider endpoint does not match":
    "Provider endpoint in the gateway does not match the requested base URL.",
  "Key disabled": "Provider API key was disabled by the gateway.",
  "Model discovery failed":
    "Could not fetch models from this provider. Check the API key and base URL.",
  "No accessible models":
    "Connected to the provider, but no accessible models were returned for this API key.",
}

const describeGatewayError = (error: unknown): string => {
  if (error instanceof Error && error.message in SAFE_GATEWAY_MESSAGES) {
    return SAFE_GATEWAY_MESSAGES[error.message]!
  }
  return "Provider operation failed. Check connection status before retrying."
}

const handleConnectionRoutes = async (
  request: Request,
  path: string,
  cors: Record<string, string>,
  service: ProviderConnectionService | undefined,
): Promise<Response> => {
  const headers = { ...cors, "Cache-Control": "no-store" }

  if (!service) {
    return sendError(
      503,
      "GATEWAY_NOT_CONFIGURED",
      "Provider management or secure storage unavailable",
      headers,
    )
  }

  const { method } = request

  try {
    if (path === "/v1/provider-connections") {
      if (method === "GET") {
        return sendJson(200, { connections: service.listConnections() }, headers)
      }
      if (method === "POST") {
        const body: unknown = await request.json()
        const input = parseConnection(body)
        const created = await service.connect(input)
        return sendJson(201, created, headers)
      }
    }

    const match = CONNECTION_ACTION_PATTERN.exec(path)
    const connectionId = match?.[1]
    const action = match?.[2]

    if (connectionId) {
      if (!action && method === "DELETE") {
        const disconnected = await service.disconnect(connectionId)
        return sendJson(200, disconnected, headers)
      }

      if (method === "POST" && action === "recover") {
        const recovered = await service.recoverConnection(connectionId)
        return sendJson(200, recovered, headers)
      }

      if (method === "POST" && action === "delete") {
        const deleted = await service.deleteConnection(connectionId)
        return sendJson(200, deleted, headers)
      }

      if (method === "POST" && action === "rotate") {
        const body: unknown = await request.json()
        const isValidBody =
          body !== null &&
          typeof body === "object" &&
          "apiKey" in body &&
          Object.keys(body).length === 1

        if (!isValidBody) {
          throw new InvalidConnection()
        }

        const rotated = await service.rotate(connectionId, parseApiKey(body.apiKey))
        return sendJson(200, rotated, headers)
      }

      const isModelFetch =
        (method === "GET" && action === "models") ||
        (method === "POST" && action === "models/refresh")

      if (isModelFetch) {
        const row =
          method === "GET"
            ? service.getConnection(connectionId)
            : await service.refreshModels(connectionId)

        if (row.status !== "connected") {
          throw new ConnectionConflict()
        }

        return sendJson(
          200,
          {
            providerId: connectionId,
            models: row.modelIds.map((modelId) => ({
              id: modelId,
              provider: connectionId,
              kind: "language",
            })),
            source: method === "GET" ? "cache" : "remote",
            stale: Boolean(row.stale),
            fetchedAt: Date.now(),
          },
          headers,
        )
      }
    }

    throw new ConnectionMissing()
  } catch (error) {
    if (error instanceof InvalidConnection || error instanceof SyntaxError) {
      return sendError(400, "INVALID_REQUEST", "Invalid provider configuration", headers)
    }
    if (error instanceof ConnectionMissing) {
      return sendError(404, "NOT_FOUND", "Connection not found", headers)
    }
    if (error instanceof ConnectionConflict) {
      return sendError(
        409,
        "CONNECTION_CONFLICT",
        "Connection already exists or is busy",
        headers,
      )
    }
    return sendError(
      502,
      "GATEWAY_UNAVAILABLE",
      describeGatewayError(error),
      headers,
    )
  }
}

export interface GatewayRouteDependencies {
  readonly connections: ProviderConnectionService | undefined
  readonly loadProviderCatalog?: () => Promise<ProviderCatalogResponse | null>
}

const handleCatalogRoute = async (
  headers: Record<string, string>,
  options: GatewayRouteDependencies,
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
 * Gateway HTTP surface: the provider catalog and the provider connection
 * routes. Inference credentials are always resolved per connection, so no
 * route here returns a raw key.
 */
export const handleGatewayRoutes = async (
  request: Request,
  url: URL,
  corsHeaders: Record<string, string>,
  options: GatewayRouteDependencies,
): Promise<Response | null> => {
  if (request.method === "GET" && url.pathname === "/v1/providers/catalog") {
    return handleCatalogRoute(corsHeaders, options)
  }
  if (url.pathname.startsWith("/v1/provider-connections")) {
    return handleConnectionRoutes(request, url.pathname, corsHeaders, options.connections)
  }
  return null
}
