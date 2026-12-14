import type {
  AuthMode,
  CatalogProvider,
  ConnectionInput,
  DiscoveredModelCatalog,
  ModelDiscoverySource,
  ProviderConnection,
  ProviderConnectionStatus,
  ProviderSummary,
} from "../../contracts/index.ts"

export type { CatalogProvider, ProviderConnection, ConnectionInput }
export type ConnectionAction = "disconnect" | "rotate" | "recover"

export type ProviderSource = "builtin" | "compatible" | "plugin"
export type ProvenanceLabel = "Live" | "Cached" | "Static fallback"

export type Catalogs = Readonly<
  Partial<
    Record<
      string,
      {
        readonly catalog?: DiscoveredModelCatalog
        readonly isLoading: boolean
        readonly error?: string
      }
    >
  >
>

export type LoadCatalog = (
  providerId: string,
  refresh?: boolean,
) => Promise<DiscoveredModelCatalog | undefined>

export interface ProviderRosterEntry {
  providerId: string
  brandId?: string | undefined
  canonicalName: string
  displayName: string
  source: ProviderSource
  status: ProviderConnectionStatus
  statusLabel: string
  supportedAuthModes: ReadonlyArray<Exclude<AuthMode, "none">>
  authMode: AuthMode
  baseURL?: string
  defaultModel?: string
  modelCount: number
  lastError?: string
}

export const CATALOG_LABELS: Record<ModelDiscoverySource, ProvenanceLabel> = {
  remote: "Live",
  cache: "Cached",
  "static-fallback": "Static fallback",
}

export const provenanceLabel = (source: ModelDiscoverySource): ProvenanceLabel => {
  return CATALOG_LABELS[source]
}

const API_KEY_PROVIDERS = new Set([
  "openai",
  "anthropic",
  "gemini",
  "deepseek",
  "groq",
  "mistral",
  "openrouter",
  "xai",
  "cerebras",
  "cohere",
  "perplexity",
  "fireworks",
  "huggingface",
  "minimax",
])

export const supportsKey = (provider: CatalogProvider): boolean => {
  return provider.kind === "custom" || API_KEY_PROVIDERS.has(provider.id)
}

export const validateForm = (input: ConnectionInput): string | undefined => {
  if (!/^[a-z0-9][a-z0-9_-]{0,63}$/.test(input.providerId)) {
    return "Use lowercase letters, digits, hyphens or underscores for the identifier."
  }
  if (!input.displayName.trim() || input.displayName.length > 100) {
    return "Enter a display name of up to 100 characters."
  }
  if (!input.apiKey.trim()) {
    return "Enter an API key."
  }
  if (input.customBaseProvider || input.baseURL) {
    const url = URL.parse(input.baseURL ?? "")
    const valid =
      url &&
      url.protocol === "https:" &&
      !url.username &&
      !url.password &&
      !url.search &&
      !url.hash
    if (!valid) {
      return "Enter an HTTPS base URL without credentials, query or fragment."
    }
  }
  return undefined
}

const PROVIDER_STATUS_LABELS: Record<ProviderConnectionStatus, string> = {
  disconnected: "Not configured",
  connecting: "Connecting",
  connected: "Connected",
  error: "Error",
  expired: "Expired",
}

export const buildProviderRoster = (
  providers: ReadonlyArray<ProviderSummary>,
  catalogs: Catalogs,
  aliases?: Readonly<Record<string, string>>,
): ReadonlyArray<ProviderRosterEntry> => {
  return providers.map((provider) => ({
    ...provider,
    canonicalName: provider.name,
    displayName: aliases?.[provider.providerId] || provider.name,
    statusLabel: PROVIDER_STATUS_LABELS[provider.status],
    supportedAuthModes: provider.supportedAuthModes.filter((mode) => mode !== "none"),
    modelCount: catalogs[provider.providerId]?.catalog?.models.length ?? 0,
  }))
}
