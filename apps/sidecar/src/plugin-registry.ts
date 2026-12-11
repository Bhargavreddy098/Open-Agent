import type { ModelRecord, Secret } from "@openagent/ai"
import { anthropicCompatible, openaiCompatible } from "@openagent/ai/providers"
import type {
  AuthMode,
  DiscoveredModelRecord,
  PersistedDeclarativePlugin,
  SidecarDataStore,
} from "./storage.ts"

export interface OAuthPkceDescriptor {
  readonly clientId?: string
  readonly authorizeUrl?: string
  readonly tokenUrl?: string
  readonly scopes?: ReadonlyArray<string>
  readonly envPrefix?: string
}

export interface DeviceCodeDescriptor {
  readonly clientId?: string
  readonly deviceAuthorizationUrl?: string
  readonly tokenUrl?: string
  readonly scopes?: ReadonlyArray<string>
  readonly envPrefix?: string
}

export interface ProviderAuthDescriptor {
  readonly oauthPkce?: OAuthPkceDescriptor
  readonly deviceCode?: DeviceCodeDescriptor
}

export interface PluginCredentialContext {
  readonly secret: Secret | null
  readonly tokenType?: string
}

export interface ProviderPluginDescriptor {
  readonly id: string
  readonly name: string
  readonly kind: "openai-compatible" | "anthropic-compatible" | "custom"
  readonly baseURL?: string
  readonly supportedAuthModes: ReadonlyArray<AuthMode>
  readonly authDescriptor?: ProviderAuthDescriptor
  readonly supportsDiscovery: boolean
  readonly staticModels: ReadonlyArray<DiscoveredModelRecord>
  readonly createModel: (
    modelId: string,
    credentials: PluginCredentialContext | null,
    baseURL?: string,
  ) => ModelRecord<"language", Record<string, unknown>>
  readonly initialize?: () => Promise<void> | void
  readonly discoverModels?: (
    credentials: PluginCredentialContext | null,
    baseURL?: string,
  ) => Promise<ReadonlyArray<DiscoveredModelRecord>>
  readonly dispose?: () => Promise<void> | void
}

export interface PluginSummary {
  readonly id: string
  readonly name: string
  readonly kind: string
  readonly supportedAuthModes: ReadonlyArray<AuthMode>
  readonly supportsDiscovery: boolean
  readonly initialized: boolean
}

interface RegisteredPluginEntry {
  readonly descriptor: ProviderPluginDescriptor
  readonly persisted: boolean
  initialized: boolean
}

export const createDeclarativePluginDescriptor = (
  input: PersistedDeclarativePlugin,
): ProviderPluginDescriptor => ({
  id: input.id,
  name: input.name,
  kind: input.kind,
  baseURL: input.baseURL,
  supportedAuthModes: input.supportedAuthModes,
  supportsDiscovery: input.supportsDiscovery,
  staticModels: input.staticModels,
  createModel: (modelId, credentials, overrideBaseURL) => {
    const resolvedBaseURL = overrideBaseURL ?? input.baseURL
    const secretOrFalse = credentials?.secret ?? false
    if (input.kind === "anthropic-compatible") {
      return anthropicCompatible({
        baseURL: resolvedBaseURL,
        apiKey: secretOrFalse,
      }).model(modelId)
    }
    return openaiCompatible({
      baseURL: resolvedBaseURL,
      apiKey: secretOrFalse,
    }).model(modelId)
  },
})

/**
 * Manages built-in-compatible declarative HTTP plugins and programmatic @openagent/ai provider plugins.
 */
export class PluginRegistry {
  private readonly entries = new Map<string, RegisteredPluginEntry>()
  private readonly dataStore: SidecarDataStore | undefined

  constructor(options?: { readonly dataStore?: SidecarDataStore }) {
    this.dataStore = options?.dataStore
  }

  async loadPersistedPlugins(): Promise<void> {
    if (!this.dataStore) {
      return
    }
    const persisted = this.dataStore.loadDeclarativePlugins()
    for (const def of persisted) {
      const descriptor = createDeclarativePluginDescriptor(def)
      await this.register(descriptor, { persist: true, writeDisk: false })
    }
  }

  async register(
    descriptor: ProviderPluginDescriptor,
    options?: { readonly persist?: boolean; readonly writeDisk?: boolean },
  ): Promise<PluginSummary> {
    if (this.entries.has(descriptor.id)) {
      await this.unload(descriptor.id, { removePersisted: false })
    }
    const isPersistedDeclarative = options?.persist === true && descriptor.kind !== "custom"
    const entry: RegisteredPluginEntry = {
      descriptor,
      persisted: isPersistedDeclarative,
      initialized: false,
    }
    this.entries.set(descriptor.id, entry)
    try {
      await descriptor.initialize?.()
      entry.initialized = true
    } catch (error: unknown) {
      this.entries.delete(descriptor.id)
      throw new Error(`Failed initializing plugin "${descriptor.id}"`, { cause: error })
    }

    if (isPersistedDeclarative && options?.writeDisk !== false) {
      this.syncPersistedFile()
    }
    return this.toSummary(entry)
  }

  async registerDeclarative(input: PersistedDeclarativePlugin): Promise<PluginSummary> {
    const descriptor = createDeclarativePluginDescriptor(input)
    return this.register(descriptor, { persist: true })
  }

  get(id: string): ProviderPluginDescriptor | undefined {
    return this.entries.get(id)?.descriptor
  }

  listSummaries(): ReadonlyArray<PluginSummary> {
    const out: Array<PluginSummary> = []
    for (const entry of this.entries.values()) {
      out.push(this.toSummary(entry))
    }
    return out
  }

  listDescriptors(): ReadonlyArray<ProviderPluginDescriptor> {
    const out: Array<ProviderPluginDescriptor> = []
    for (const entry of this.entries.values()) {
      out.push(entry.descriptor)
    }
    return out
  }

  async unload(
    id: string,
    options?: { readonly removePersisted?: boolean },
  ): Promise<boolean> {
    const entry = this.entries.get(id)
    if (!entry) {
      return false
    }
    try {
      await entry.descriptor.dispose?.()
    } finally {
      this.entries.delete(id)
      if (options?.removePersisted !== false && entry.persisted) {
        this.syncPersistedFile()
      }
    }
    return true
  }

  async disposeAll(): Promise<void> {
    const ids = Array.from(this.entries.keys())
    for (const id of ids) {
      try {
        await this.unload(id, { removePersisted: false })
      } catch (error: unknown) {
        console.error(`Error disposing plugin "${id}":`, error)
      }
    }
  }

  private syncPersistedFile(): void {
    if (!this.dataStore) {
      return
    }
    const items: Array<PersistedDeclarativePlugin> = []
    for (const entry of this.entries.values()) {
      if (entry.persisted && entry.descriptor.kind !== "custom" && entry.descriptor.baseURL) {
        items.push({
          id: entry.descriptor.id,
          name: entry.descriptor.name,
          kind: entry.descriptor.kind,
          baseURL: entry.descriptor.baseURL,
          supportedAuthModes: entry.descriptor.supportedAuthModes,
          supportsDiscovery: entry.descriptor.supportsDiscovery,
          staticModels: entry.descriptor.staticModels,
        })
      }
    }
    this.dataStore.saveDeclarativePlugins(items)
  }

  private toSummary(entry: RegisteredPluginEntry): PluginSummary {
    return {
      id: entry.descriptor.id,
      name: entry.descriptor.name,
      kind: entry.descriptor.kind,
      supportedAuthModes: entry.descriptor.supportedAuthModes,
      supportsDiscovery: entry.descriptor.supportsDiscovery,
      initialized: entry.initialized,
    }
  }
}
