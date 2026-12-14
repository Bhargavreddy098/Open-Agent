export interface CatalogProvider {
  readonly id: string
  readonly displayName: string
  readonly kind: "builtin" | "custom"
  readonly configured: boolean
}

export interface ProviderCatalogResponse {
  readonly providers: ReadonlyArray<CatalogProvider>
}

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
  readonly modelIds: ReadonlyArray<string>
  readonly stale?: boolean
  readonly cleanupPending?: boolean
}

function assertValid(condition: unknown, message = "Invalid provider response"): asserts condition {
  if (!condition) {
    throw new Error(message)
  }
}

function asRecord(value: unknown): Record<string, unknown> {
  assertValid(typeof value === "object" && value !== null && !Array.isArray(value))
  return value as Record<string, unknown>
}

function parseProviderIdentity(item: Record<string, unknown>): {
  readonly id: string
  readonly displayName: string
  readonly kind: "builtin" | "custom"
} {
  const { id, displayName, kind } = item
  assertValid(typeof id === "string" && /^[a-z0-9_-]{1,64}$/.test(id))
  assertValid(typeof displayName === "string" && displayName.trim().length > 0)
  assertValid(kind === "builtin" || kind === "custom")

  return { id, displayName, kind }
}

export function parseProviderCatalog(raw: unknown): ProviderCatalogResponse {
  const data = asRecord(raw)
  assertValid(Array.isArray(data.providers))

  const providers: Array<CatalogProvider> = data.providers.map((entry) => {
    const item = asRecord(entry)
    assertValid(typeof item.configured === "boolean")
    const identity = parseProviderIdentity(item)
    return {
      ...identity,
      configured: item.configured,
    }
  })

  return { providers }
}

export function parseConnections(raw: unknown): Array<ProviderConnection> {
  const data = asRecord(raw)
  assertValid(Array.isArray(data.connections))

  return data.connections.map((entry): ProviderConnection => {
    const item = asRecord(entry)
    const { providerId, status, modelIds, stale, cleanupPending } = item

    assertValid(typeof providerId === "string")
    assertValid(
      Array.isArray(modelIds) &&
        modelIds.every((modelId) => typeof modelId === "string" && modelId.trim().length > 0),
    )
    assertValid(
      status === "connecting" ||
        status === "connected" ||
        status === "recovery-required" ||
        status === "disconnecting" ||
        status === "disconnected",
    )
    assertValid(stale === undefined || typeof stale === "boolean")
    assertValid(cleanupPending === undefined || typeof cleanupPending === "boolean")

    const identity = parseProviderIdentity(item)
    return {
      ...identity,
      providerId,
      status,
      modelIds,
      stale: Boolean(stale),
      cleanupPending: Boolean(cleanupPending),
    }
  })
}

export function parseModels(raw: unknown, expectedProviderId: string) {
  const data = asRecord(raw)
  const { providerId, source, fetchedAt, models, stale } = data

  assertValid(providerId === expectedProviderId)
  assertValid(source === "cache" || source === "remote")
  assertValid(typeof fetchedAt === "number")
  assertValid(Array.isArray(models))
  assertValid(typeof stale === "boolean")

  const parsedModels = models.map((entry) => {
    const item = asRecord(entry)
    assertValid(item.provider === expectedProviderId)
    assertValid(item.kind === "language")
    assertValid(typeof item.id === "string" && item.id.trim().length > 0)

    return {
      id: item.id,
      kind: "language" as const,
      provider: expectedProviderId,
    }
  })

  return {
    providerId: expectedProviderId,
    source,
    fetchedAt,
    stale,
    models: parsedModels,
  } as const
}
