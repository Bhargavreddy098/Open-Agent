import { Secret } from "@openagent/ai"
import { SidecarRequestError, type SupportedProviderId } from "./model-resolver.ts"
import {
  type PluginRegistry,
  type ProviderAuthDescriptor,
  type ProviderPluginDescriptor,
} from "./plugin-registry.ts"
import type { SidecarSecretVault, VaultSecretPayload } from "./secret-vault.ts"
import type {
  AuthMode,
  DiscoveredModelRecord,
  ProviderConnectionRecord,
  ProviderConnectionStatus,
  SidecarDataStore,
} from "./storage.ts"

export interface BuiltinProviderDescriptor {
  readonly id: SupportedProviderId
  readonly name: string
  readonly defaultBaseURL?: string
  readonly supportedAuthModes: ReadonlyArray<AuthMode>
  readonly authDescriptor?: ProviderAuthDescriptor
  readonly supportsDiscovery: boolean
  readonly staticModels: ReadonlyArray<DiscoveredModelRecord>
}

const BUILTIN_PROVIDERS: ReadonlyArray<BuiltinProviderDescriptor> = [
  {
    id: "openai",
    name: "OpenAI",
    defaultBaseURL: "https://api.openai.com/v1",
    supportedAuthModes: ["apiKey", "oauthPkce", "deviceCode"],
    authDescriptor: {
      oauthPkce: { envPrefix: "OPENAGENT_OPENAI_OAUTH" },
      deviceCode: { envPrefix: "OPENAGENT_OPENAI_DEVICE" },
    },
    supportsDiscovery: true,
    staticModels: [
      { id: "gpt-4o", name: "GPT-4o", provider: "openai", kind: "language" },
      { id: "gpt-4o-mini", name: "GPT-4o Mini", provider: "openai", kind: "language" },
    ],
  },
  {
    id: "anthropic",
    name: "Anthropic",
    defaultBaseURL: "https://api.anthropic.com/v1",
    supportedAuthModes: ["apiKey", "oauthPkce"],
    authDescriptor: {
      oauthPkce: { envPrefix: "OPENAGENT_ANTHROPIC_OAUTH" },
    },
    supportsDiscovery: true,
    staticModels: [
      { id: "claude-sonnet-4-20250514", name: "Claude Sonnet 4", provider: "anthropic", kind: "language" },
      { id: "claude-3-5-haiku-latest", name: "Claude 3.5 Haiku", provider: "anthropic", kind: "language" },
    ],
  },
  {
    id: "google",
    name: "Google Gemini",
    defaultBaseURL: "https://generativelanguage.googleapis.com/v1beta",
    supportedAuthModes: ["apiKey", "oauthPkce"],
    authDescriptor: {
      oauthPkce: { envPrefix: "OPENAGENT_GOOGLE_OAUTH" },
    },
    supportsDiscovery: true,
    staticModels: [
      { id: "gemini-2.5-flash", name: "Gemini 2.5 Flash", provider: "google", kind: "language" },
      { id: "gemini-2.5-pro", name: "Gemini 2.5 Pro", provider: "google", kind: "language" },
    ],
  },
  {
    id: "openai-compatible",
    name: "OpenAI Compatible",
    supportedAuthModes: ["apiKey", "oauthPkce", "deviceCode"],
    authDescriptor: {
      oauthPkce: { envPrefix: "OPENAGENT_OPENAI_COMPATIBLE_OAUTH" },
      deviceCode: { envPrefix: "OPENAGENT_OPENAI_COMPATIBLE_DEVICE" },
    },
    supportsDiscovery: true,
    staticModels: [],
  },
  {
    id: "anthropic-compatible",
    name: "Anthropic Compatible",
    supportedAuthModes: ["apiKey", "oauthPkce"],
    authDescriptor: {
      oauthPkce: { envPrefix: "OPENAGENT_ANTHROPIC_COMPATIBLE_OAUTH" },
    },
    supportsDiscovery: true,
    staticModels: [],
  },
]

export interface ProviderDefinitionView {
  readonly id: string
  readonly name: string
  readonly source: "builtin" | "plugin"
  readonly defaultBaseURL?: string
  readonly supportedAuthModes: ReadonlyArray<AuthMode>
  readonly authDescriptor?: ProviderAuthDescriptor
  readonly supportsDiscovery: boolean
  readonly staticModels: ReadonlyArray<DiscoveredModelRecord>
  readonly plugin?: ProviderPluginDescriptor
}

export interface ApiKeyConnectOptions {
  readonly apiKey: string
  readonly baseURL?: string
  readonly defaultModel?: string
  readonly skipValidation?: boolean
}

export interface ResolvedRuntimeAuth {
  readonly record: ProviderConnectionRecord
  readonly secret: Secret | null
  readonly rawSecret: VaultSecretPayload | null
}

const buildValidationRequest = (
  def: ProviderDefinitionView,
  apiKey: string,
  baseURL?: string,
): { readonly url: string; readonly headers: Record<string, string> } | null => {
  const effectiveBase = (baseURL ?? def.defaultBaseURL)?.replace(/\/+$/, "")
  if (!effectiveBase) {
    return null
  }
  if (def.id === "anthropic" || def.plugin?.kind === "anthropic-compatible" || def.id === "anthropic-compatible") {
    return {
      url: `${effectiveBase}/models`,
      headers: {
        "x-api-key": apiKey,
        "anthropic-version": "2023-06-01",
      },
    }
  }
  if (def.id === "google") {
    return {
      url: `${effectiveBase}/models`,
      headers: {
        "x-goog-api-key": apiKey,
      },
    }
  }
  return {
    url: `${effectiveBase}/models`,
    headers: {
      Authorization: `Bearer ${apiKey}`,
    },
  }
}

/**
 * Coordinates provider connection state transitions, per-provider serialized locks,
 * non-secret metadata persistence, and Rust-vault credential storage.
 */
export class ProviderManager {
  readonly dataStore: SidecarDataStore
  readonly vault: SidecarSecretVault
  readonly pluginRegistry: PluginRegistry
  private readonly fetchImpl: typeof globalThis.fetch
  private readonly providerLocks = new Map<string, Promise<unknown>>()
  private readonly disconnectHooks: Array<(providerId: string) => void> = []
  private readonly refreshHooks: Array<(providerId: string, secret: VaultSecretPayload, record: ProviderConnectionRecord) => Promise<VaultSecretPayload | null>> = []
  private readonly cacheInvalidateHooks: Array<(providerId: string) => void> = []
  private records: Record<string, ProviderConnectionRecord>

  constructor(options: {
    readonly dataStore: SidecarDataStore
    readonly vault: SidecarSecretVault
    readonly pluginRegistry: PluginRegistry
    readonly fetchImpl?: typeof globalThis.fetch
  }) {
    this.dataStore = options.dataStore
    this.vault = options.vault
    this.pluginRegistry = options.pluginRegistry
    this.fetchImpl = options.fetchImpl ?? globalThis.fetch
    this.records = this.dataStore.loadProviderRecords()
  }

  onDisconnect(hook: (providerId: string) => void): void {
    this.disconnectHooks.push(hook)
  }

  onCacheInvalidate(hook: (providerId: string) => void): void {
    this.cacheInvalidateHooks.push(hook)
  }

  setTokenRefresher(
    hook: (
      providerId: string,
      secret: VaultSecretPayload,
      record: ProviderConnectionRecord,
    ) => Promise<VaultSecretPayload | null>,
  ): void {
    this.refreshHooks.splice(0, this.refreshHooks.length, hook)
  }

  getDefinition(providerId: string): ProviderDefinitionView | undefined {
    const builtin = BUILTIN_PROVIDERS.find((p) => p.id === providerId)
    if (builtin) {
      return {
        id: builtin.id,
        name: builtin.name,
        source: "builtin",
        ...(builtin.defaultBaseURL !== undefined ? { defaultBaseURL: builtin.defaultBaseURL } : {}),
        supportedAuthModes: builtin.supportedAuthModes,
        ...(builtin.authDescriptor !== undefined ? { authDescriptor: builtin.authDescriptor } : {}),
        supportsDiscovery: builtin.supportsDiscovery,
        staticModels: builtin.staticModels,
      }
    }
    const plugin = this.pluginRegistry.get(providerId)
    if (plugin) {
      return {
        id: plugin.id,
        name: plugin.name,
        source: "plugin",
        ...(plugin.baseURL !== undefined ? { defaultBaseURL: plugin.baseURL } : {}),
        supportedAuthModes: plugin.supportedAuthModes,
        ...(plugin.authDescriptor !== undefined ? { authDescriptor: plugin.authDescriptor } : {}),
        supportsDiscovery: plugin.supportsDiscovery,
        staticModels: plugin.staticModels,
        plugin,
      }
    }
    return undefined
  }

  requireDefinition(providerId: string): ProviderDefinitionView {
    const def = this.getDefinition(providerId)
    if (!def) {
      throw new SidecarRequestError(404, "PROVIDER_NOT_FOUND", `Unknown provider "${providerId}"`)
    }
    return def
  }

  getRecord(providerId: string): ProviderConnectionRecord {
    const def = this.requireDefinition(providerId)
    const saved = this.records[providerId]
    if (saved) {
      return {
        ...saved,
        name: def.name,
        source: def.source,
        supportedAuthModes: def.supportedAuthModes,
      }
    }
    return {
      providerId: def.id,
      name: def.name,
      source: def.source,
      authMode: "none",
      supportedAuthModes: def.supportedAuthModes,
      status: "disconnected",
      ...(def.defaultBaseURL !== undefined ? { baseURL: def.defaultBaseURL } : {}),
    }
  }

  listProviders(): ReadonlyArray<ProviderConnectionRecord> {
    const seen = new Set<string>()
    const list: Array<ProviderConnectionRecord> = []
    for (const builtin of BUILTIN_PROVIDERS) {
      seen.add(builtin.id)
      list.push(this.getRecord(builtin.id))
    }
    for (const plugin of this.pluginRegistry.listDescriptors()) {
      if (!seen.has(plugin.id)) {
        seen.add(plugin.id)
        list.push(this.getRecord(plugin.id))
      }
    }
    return list
  }

  async runWithLock<T>(providerId: string, task: () => Promise<T>): Promise<T> {
    const previous = this.providerLocks.get(providerId) ?? Promise.resolve()
    let release!: () => void
    const current = new Promise<void>((resolve) => {
      release = resolve
    })
    const tail = (async (): Promise<void> => {
      try {
        await previous
      } catch (err: unknown) {
        void err
      }
      await current
    })()
    this.providerLocks.set(providerId, tail)
    try {
      await previous
    } catch (err: unknown) {
      void err
    }
    try {
      return await task()
    } finally {
      release()
      if (this.providerLocks.get(providerId) === tail) {
        this.providerLocks.delete(providerId)
      }
    }
  }

  saveRecord(record: ProviderConnectionRecord): ProviderConnectionRecord {
    this.records = {
      ...this.records,
      [record.providerId]: record,
    }
    this.dataStore.saveProviderRecords(this.records)
    return record
  }

  updateStatus(
    providerId: string,
    status: ProviderConnectionStatus,
    patch?: { readonly lastError?: string; readonly expiresAt?: number },
  ): ProviderConnectionRecord {
    const existing = this.getRecord(providerId)
    const next: ProviderConnectionRecord = {
      providerId: existing.providerId,
      name: existing.name,
      source: existing.source,
      authMode: existing.authMode,
      supportedAuthModes: existing.supportedAuthModes,
      status,
      ...(existing.baseURL !== undefined ? { baseURL: existing.baseURL } : {}),
      ...(existing.defaultModel !== undefined ? { defaultModel: existing.defaultModel } : {}),
      ...(existing.connectedAt !== undefined ? { connectedAt: existing.connectedAt } : {}),
      ...(patch?.expiresAt !== undefined
        ? { expiresAt: patch.expiresAt }
        : existing.expiresAt !== undefined
          ? { expiresAt: existing.expiresAt }
          : {}),
      ...(existing.oauthClientId !== undefined ? { oauthClientId: existing.oauthClientId } : {}),
      ...(existing.oauthTokenUrl !== undefined ? { oauthTokenUrl: existing.oauthTokenUrl } : {}),
      ...(patch?.lastError !== undefined ? { lastError: patch.lastError } : {}),
    }
    return this.saveRecord(next)
  }

  async connectApiKey(
    providerId: string,
    options: ApiKeyConnectOptions,
  ): Promise<ProviderConnectionRecord> {
    const def = this.requireDefinition(providerId)
    if (!def.supportedAuthModes.includes("apiKey")) {
      throw new SidecarRequestError(
        400,
        "UNSUPPORTED_AUTH_MODE",
        `Provider "${providerId}" does not support API key authentication`,
      )
    }

    const trimmedKey = options.apiKey.trim()
    if (trimmedKey.length === 0) {
      throw new SidecarRequestError(400, "INVALID_REQUEST", "apiKey must be a non-empty string")
    }

    return this.runWithLock(providerId, async () => {
      const baseRecord = this.getRecord(providerId)
      const effectiveBaseURL = options.baseURL ?? baseRecord.baseURL ?? def.defaultBaseURL
      this.saveRecord({
        ...baseRecord,
        authMode: "apiKey",
        status: "connecting",
        ...(effectiveBaseURL !== undefined ? { baseURL: effectiveBaseURL } : {}),
        ...(options.defaultModel !== undefined
          ? { defaultModel: options.defaultModel }
          : baseRecord.defaultModel !== undefined
            ? { defaultModel: baseRecord.defaultModel }
            : {}),
      })

      if (!options.skipValidation) {
        const probe = buildValidationRequest(def, trimmedKey, effectiveBaseURL)
        if (probe !== null) {
          try {
            const response = await this.fetchImpl(probe.url, {
              method: "GET",
              headers: probe.headers,
            })
            if (!response.ok) {
              const msg = `Credential validation failed with HTTP ${response.status}`
              this.updateStatus(providerId, "error", { lastError: msg })
              throw new SidecarRequestError(
                response.status === 401 || response.status === 403 ? 401 : 400,
                "CONNECTION_VALIDATION_FAILED",
                msg,
              )
            }
          } catch (error: unknown) {
            if (error instanceof SidecarRequestError) {
              throw error
            }
            const msg =
              error instanceof Error ? error.message : "Failed to reach provider validation endpoint"
            this.updateStatus(providerId, "error", { lastError: msg })
            throw new SidecarRequestError(400, "CONNECTION_VALIDATION_FAILED", msg, { cause: error })
          }
        }
      }

      await this.vault.setSecret(providerId, { apiKey: trimmedKey })
      const connected: ProviderConnectionRecord = {
        providerId: def.id,
        name: def.name,
        source: def.source,
        authMode: "apiKey",
        supportedAuthModes: def.supportedAuthModes,
        status: "connected",
        connectedAt: Date.now(),
        ...(effectiveBaseURL !== undefined ? { baseURL: effectiveBaseURL } : {}),
        ...(options.defaultModel !== undefined
          ? { defaultModel: options.defaultModel }
          : baseRecord.defaultModel !== undefined
            ? { defaultModel: baseRecord.defaultModel }
            : {}),
      }
      return this.saveRecord(connected)
    })
  }

  async completeTokenConnection(options: {
    readonly providerId: string
    readonly authMode: "oauthPkce" | "deviceCode"
    readonly secret: VaultSecretPayload
    readonly baseURL?: string
    readonly defaultModel?: string
    readonly oauthClientId?: string
    readonly oauthTokenUrl?: string
  }): Promise<ProviderConnectionRecord> {
    const def = this.requireDefinition(options.providerId)
    const baseRecord = this.getRecord(options.providerId)
    await this.vault.setSecret(options.providerId, options.secret)

    const effectiveBase = options.baseURL ?? baseRecord.baseURL ?? def.defaultBaseURL
    const record: ProviderConnectionRecord = {
      providerId: def.id,
      name: def.name,
      source: def.source,
      authMode: options.authMode,
      supportedAuthModes: def.supportedAuthModes,
      status: "connected",
      connectedAt: Date.now(),
      ...(effectiveBase !== undefined ? { baseURL: effectiveBase } : {}),
      ...(options.defaultModel !== undefined
        ? { defaultModel: options.defaultModel }
        : baseRecord.defaultModel !== undefined
          ? { defaultModel: baseRecord.defaultModel }
          : {}),
      ...(options.secret.expiresAt !== undefined ? { expiresAt: options.secret.expiresAt } : {}),
      ...(options.oauthClientId !== undefined ? { oauthClientId: options.oauthClientId } : {}),
      ...(options.oauthTokenUrl !== undefined ? { oauthTokenUrl: options.oauthTokenUrl } : {}),
    }
    return this.saveRecord(record)
  }

  async disconnect(providerId: string): Promise<ProviderConnectionRecord> {
    const def = this.requireDefinition(providerId)
    for (const hook of this.disconnectHooks) {
      hook(providerId)
    }

    return this.runWithLock(providerId, async () => {
      await this.vault.deleteSecret(providerId)
      for (const hook of this.cacheInvalidateHooks) {
        hook(providerId)
      }

      const disconnected: ProviderConnectionRecord = {
        providerId: def.id,
        name: def.name,
        source: def.source,
        authMode: "none",
        supportedAuthModes: def.supportedAuthModes,
        status: "disconnected",
        ...(def.defaultBaseURL !== undefined ? { baseURL: def.defaultBaseURL } : {}),
      }
      return this.saveRecord(disconnected)
    })
  }

  async resolveRuntimeAuth(providerId: string): Promise<ResolvedRuntimeAuth | null> {
    const def = this.getDefinition(providerId)
    if (!def) {
      return null
    }
    let record = this.getRecord(providerId)
    if (record.status === "disconnected") {
      return null
    }
    if (record.status === "expired") {
      throw new SidecarRequestError(
        401,
        "PROVIDER_AUTH_EXPIRED",
        `Authentication expired for provider "${providerId}"; please re-authenticate`,
      )
    }

    let secret = await this.vault.getSecret(providerId)
    if (secret === null) {
      return null
    }

    if (
      (record.authMode === "oauthPkce" || record.authMode === "deviceCode") &&
      this.refreshHooks.length > 0 &&
      secret.expiresAt !== undefined &&
      secret.expiresAt - 60_000 <= Date.now()
    ) {
      const refresher = this.refreshHooks[0]
      if (refresher) {
        const refreshed = await refresher(providerId, secret, record)
        if (refreshed !== null) {
          secret = refreshed
          record = this.getRecord(providerId)
        }
      }
    }

    const rawToken = secret.apiKey ?? secret.accessToken
    return {
      record,
      secret: rawToken ? Secret.make(rawToken) : null,
      rawSecret: secret,
    }
  }
}
