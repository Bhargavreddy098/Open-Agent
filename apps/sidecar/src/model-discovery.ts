import { Secret } from "@openagent/ai"
import { SidecarRequestError } from "./model-resolver.ts"
import type { PluginCredentialContext } from "./plugin-registry.ts"
import type { ProviderDefinitionView, ProviderManager } from "./provider-manager.ts"
import type {
  DiscoveredModelCatalog,
  DiscoveredModelRecord,
} from "./storage.ts"

const DEFAULT_CACHE_TTL_MS = 300_000

const normalizeModelItems = (
  providerId: string,
  payload: unknown,
): ReadonlyArray<DiscoveredModelRecord> => {
  if (typeof payload !== "object" || payload === null) {
    return []
  }
  const obj = payload as Record<string, unknown>

  // OpenAI / Anthropic / OpenAI-compatible format: { data: [...] }
  if (Array.isArray(obj.data)) {
    const models: Array<DiscoveredModelRecord> = []
    for (const entry of obj.data) {
      if (typeof entry !== "object" || entry === null) {
        continue
      }
      const rec = entry as Record<string, unknown>
      if (typeof rec.id !== "string" || rec.id.trim().length === 0) {
        continue
      }
      const displayName =
        typeof rec.display_name === "string"
          ? rec.display_name
          : typeof rec.name === "string"
            ? rec.name
            : undefined
      models.push({
        id: rec.id,
        provider: providerId,
        kind: "language",
        ...(displayName !== undefined ? { name: displayName } : {}),
      })
    }
    return models
  }

  // Google Gemini format: { models: [{ name: "models/...", displayName }] }
  if (Array.isArray(obj.models)) {
    const models: Array<DiscoveredModelRecord> = []
    for (const entry of obj.models) {
      if (typeof entry !== "object" || entry === null) {
        continue
      }
      const rec = entry as Record<string, unknown>
      const rawName = typeof rec.name === "string" ? rec.name : typeof rec.id === "string" ? rec.id : ""
      const cleanId = rawName.startsWith("models/") ? rawName.slice("models/".length) : rawName
      if (cleanId.trim().length === 0) {
        continue
      }
      const displayName = typeof rec.displayName === "string" ? rec.displayName : undefined
      models.push({
        id: cleanId,
        provider: providerId,
        kind: "language",
        ...(displayName !== undefined ? { name: displayName } : {}),
      })
    }
    return models
  }

  return []
}

const buildDiscoveryHeaders = (
  def: ProviderDefinitionView,
  secret: Secret | null,
): Record<string, string> => {
  if (secret === null) {
    return {}
  }
  const token = Secret.value(secret)
  if (!token) {
    return {}
  }
  if (def.id === "anthropic" || def.plugin?.kind === "anthropic-compatible" || def.id === "anthropic-compatible") {
    return {
      "x-api-key": token,
      "anthropic-version": "2023-06-01",
    }
  }
  if (def.id === "google") {
    return {
      "x-goog-api-key": token,
    }
  }
  return {
    Authorization: `Bearer ${token}`,
  }
}

/**
 * Discovers provider/plugin models remotely, caches catalogs with a 300s TTL in models-cache.json,
 * supports forced refresh, and gracefully falls back to static defaults on discovery errors.
 */
export class ModelDiscoveryService {
  private readonly providerManager: ProviderManager
  private readonly fetchImpl: typeof globalThis.fetch
  private readonly cacheTtlMs: number
  private cache: Record<string, DiscoveredModelCatalog>

  constructor(options: {
    readonly providerManager: ProviderManager
    readonly fetchImpl?: typeof globalThis.fetch
    readonly cacheTtlMs?: number
  }) {
    this.providerManager = options.providerManager
    this.fetchImpl = options.fetchImpl ?? globalThis.fetch
    this.cacheTtlMs = options.cacheTtlMs ?? DEFAULT_CACHE_TTL_MS
    this.cache = this.providerManager.dataStore.loadModelCache()

    this.providerManager.onCacheInvalidate((providerId) => {
      if (providerId in this.cache) {
        const next = { ...this.cache }
        delete next[providerId]
        this.cache = next
        this.providerManager.dataStore.saveModelCache(this.cache)
      }
    })
  }

  async discover(
    providerId: string,
    options?: { readonly refresh?: boolean },
  ): Promise<DiscoveredModelCatalog> {
    const def = this.providerManager.requireDefinition(providerId)
    const now = Date.now()
    const cached = this.cache[providerId]

    if (!options?.refresh && cached && now - cached.fetchedAt < this.cacheTtlMs) {
      return {
        ...cached,
        source: "cache",
      }
    }

    if (!def.supportsDiscovery) {
      return {
        providerId,
        models: def.staticModels,
        fetchedAt: now,
        source: "static-fallback",
      }
    }

    try {
      const runtimeAuth = await this.providerManager.resolveRuntimeAuth(providerId)
      if (runtimeAuth === null && !def.plugin?.discoverModels) {
        return {
          providerId,
          models: def.staticModels,
          fetchedAt: now,
          source: "static-fallback",
          warning: `Provider "${providerId}" is not connected; showing static defaults`,
        }
      }

      const credContext: PluginCredentialContext | null = runtimeAuth
        ? {
            secret: runtimeAuth.secret,
            ...(runtimeAuth.rawSecret?.tokenType !== undefined
              ? { tokenType: runtimeAuth.rawSecret.tokenType }
              : {}),
          }
        : null

      const effectiveBaseURL = runtimeAuth?.record.baseURL ?? def.defaultBaseURL

      let discovered: ReadonlyArray<DiscoveredModelRecord>
      if (def.plugin?.discoverModels) {
        discovered = await def.plugin.discoverModels(credContext, effectiveBaseURL)
      } else {
        if (!effectiveBaseURL) {
          throw new SidecarRequestError(
            400,
            "DISCOVERY_UNAVAILABLE",
            `No baseURL configured for "${providerId}" discovery`,
          )
        }
        const endpoint = `${effectiveBaseURL.replace(/\/+$/, "")}/models`
        const response = await this.fetchImpl(endpoint, {
          method: "GET",
          headers: buildDiscoveryHeaders(def, runtimeAuth?.secret ?? null),
        })
        if (!response.ok) {
          throw new Error(`Discovery endpoint returned HTTP ${response.status}`)
        }
        const json = (await response.json()) as unknown
        discovered = normalizeModelItems(providerId, json)
      }

      const finalModels = discovered.length > 0 ? discovered : def.staticModels
      const catalog: DiscoveredModelCatalog = {
        providerId,
        models: finalModels,
        fetchedAt: Date.now(),
        source: discovered.length > 0 ? "remote" : "static-fallback",
      }
      this.cache = {
        ...this.cache,
        [providerId]: catalog,
      }
      this.providerManager.dataStore.saveModelCache(this.cache)
      return catalog
    } catch (error: unknown) {
      const warning =
        error instanceof Error ? error.message : "Failed to fetch live model catalog"
      return {
        providerId,
        models: def.staticModels,
        fetchedAt: now,
        source: "static-fallback",
        warning,
      }
    }
  }
}
