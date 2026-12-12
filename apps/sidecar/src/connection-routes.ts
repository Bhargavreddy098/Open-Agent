import { ConnectionConflict, ConnectionMissing, type ProviderConnectionService } from "./gateway/connection-service.ts"
import { InvalidConnection, parseApiKey, parseConnection } from "./gateway/connection-schemas.ts"

export async function handleConnectionRoutes(request: Request, path: string, cors: Record<string, string>,
  service: ProviderConnectionService | undefined) {
  const headers = { ...cors, "Cache-Control": "no-store" }
  const send = (body: unknown, status = 200) => Response.json(body, { status, headers })
  const fail = (status: number, code: string, message: string) => send({ error: { code, message } }, status)
  if (!service) return fail(503, "GATEWAY_NOT_CONFIGURED", "Provider management or secure storage unavailable")
  const { method } = request
  try {
    if (path === "/v1/provider-connections") {
      if (method === "GET") return send({ connections: service.listConnections() })
      if (method === "POST") return send(await service.connect(parseConnection(await request.json())), 201)
    }
    const match = /^\/v1\/provider-connections\/([a-z0-9_-]{1,64})(?:\/(models|models\/refresh|rotate|recover))?$/.exec(path)
    const id = match?.[1]
    const action = match?.[2]
    if (id) {
      if (!action && method === "DELETE") return send(await service.disconnect(id))
      if (method === "POST" && action === "recover") return send(await service.recoverConnection(id))
      if (method === "POST" && action === "rotate") {
        const body: unknown = await request.json()
        if (!body || typeof body !== "object" || !("apiKey" in body) || Object.keys(body).length !== 1) throw new InvalidConnection()
        return send(await service.rotate(id, parseApiKey(body.apiKey)))
      }
      if ((method === "GET" && action === "models") || (method === "POST" && action === "models/refresh")) {
        const row = method === "GET" ? service.getConnection(id) : await service.refreshModels(id)
        if (row.status !== "connected") throw new ConnectionConflict()
        return send({ providerId: id, models: row.modelIds.map(model => ({ id: model, provider: id, kind: "language" })),
          source: method === "GET" ? "cache" : "remote", stale: !!row.stale, fetchedAt: Date.now() })
      }
    }
    throw new ConnectionMissing()
  } catch (error) {
    if (error instanceof InvalidConnection || error instanceof SyntaxError) return fail(400, "INVALID_REQUEST", "Invalid provider configuration")
    if (error instanceof ConnectionMissing) return fail(404, "NOT_FOUND", "Connection not found")
    if (error instanceof ConnectionConflict) return fail(409, "CONNECTION_CONFLICT", "Connection already exists or is busy")
    return fail(502, "GATEWAY_UNAVAILABLE", "Provider operation failed. Check connection status before retrying.")
  }
}
