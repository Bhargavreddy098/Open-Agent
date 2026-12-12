export interface CatalogProvider {
  readonly id: string
  readonly displayName: string
  readonly kind: "builtin" | "custom"
  readonly configured: boolean
}
export interface ProviderCatalogResponse { readonly providers: readonly CatalogProvider[] }

export interface ConnectionInput {
  readonly providerId: string
  readonly displayName: string
  readonly apiKey: string
  readonly baseURL?: string
  readonly customBaseProvider?: "openai" | "anthropic"
}

export interface ProviderConnection {
  readonly id: string
  readonly providerId: string
  readonly displayName: string
  readonly kind: "builtin" | "custom"
  readonly status: "connected" | "connecting" | "disconnecting" | "disconnected" | "recovery-required"
  readonly modelIds: readonly string[]
  readonly stale?: boolean
  readonly cleanupPending?: boolean
}

function check(ok: unknown): asserts ok {
  if (!ok) throw new Error("Invalid provider response")
}
function object(value: unknown): asserts value is Record<string, unknown> {
  check(value && typeof value === "object" && !Array.isArray(value))
}
function identity(value: unknown) {
  object(value)
  const { id, displayName, kind } = value
  check(typeof id === "string" && /^[a-z0-9_-]{1,64}$/.test(id) && typeof displayName === "string" && displayName.trim())
  check(kind === "builtin" || kind === "custom")
  return { id, displayName, kind } as const
}

export function parseProviderCatalog(value: unknown): ProviderCatalogResponse {
  object(value)
  check(Array.isArray(value.providers))
  return { providers: value.providers.map((item: unknown) => {
    object(item)
    check(typeof item.configured === "boolean")
    return { ...identity(item), configured: item.configured }
  }) }
}

export function parseConnections(value: unknown): ProviderConnection[] {
  object(value)
  check(Array.isArray(value.connections))
  return value.connections.map((item: unknown): ProviderConnection => {
    object(item)
    const { providerId, status, modelIds, stale, cleanupPending } = item
    check(typeof providerId === "string" && Array.isArray(modelIds) && modelIds.every(id => typeof id === "string" && id.trim()))
    check(status === "connecting" || status === "connected" || status === "recovery-required" ||
      status === "disconnecting" || status === "disconnected")
    check((stale === undefined || typeof stale === "boolean") && (cleanupPending === undefined || typeof cleanupPending === "boolean"))
    return { ...identity(item), providerId, status, modelIds, stale: !!stale, cleanupPending: !!cleanupPending }
  })
}

export function parseModels(value: unknown, id: string) {
  object(value)
  const { source, fetchedAt, models, stale } = value
  check(value.providerId === id && (source === "cache" || source === "remote") && typeof fetchedAt === "number" &&
    Array.isArray(models) && typeof stale === "boolean")
  return { providerId: id, source, fetchedAt, stale, models: models.map((item: unknown) => {
    object(item)
    check(item.provider === id && item.kind === "language" && typeof item.id === "string" && item.id.trim())
    return { id: item.id, kind: "language" as const, provider: id }
  }) } as const
}
