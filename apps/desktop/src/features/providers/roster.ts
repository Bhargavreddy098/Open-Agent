import type {
  AuthMode,
  ProviderConnectionStatus,
  ProviderSummary,
} from "../../contracts/sidecar.ts"
import type { Catalogs } from "./catalogs.ts"

export type ProviderSource = "builtin" | "compatible" | "plugin"

export interface ProviderRosterEntry {
  readonly providerId: string
  readonly canonicalName: string
  readonly displayName: string
  readonly source: ProviderSource
  readonly status: ProviderConnectionStatus
  readonly statusLabel: string
  readonly supportedAuthModes: ReadonlyArray<Exclude<AuthMode, "none">>
  readonly authMode: AuthMode
  readonly baseURL?: string
  readonly defaultModel?: string
  readonly modelCount: number
  readonly lastError?: string
}

const PROVIDER_STATUS_LABELS: Readonly<Record<ProviderConnectionStatus, string>> = {
  disconnected: "Not configured",
  connecting: "Connecting",
  connected: "Connected",
  error: "Error",
  expired: "Expired",
}

const BUILTIN_DEFAULTS: ReadonlyArray<{
  readonly id: string
  readonly name: string
  readonly source: ProviderSource
  readonly baseURL: string
  readonly supportedAuthModes: ReadonlyArray<Exclude<AuthMode, "none">>
}> = [
  {
    id: "openai",
    name: "OpenAI",
    source: "builtin",
    baseURL: "https://api.openai.com/v1",
    supportedAuthModes: ["apiKey", "oauthPkce", "deviceCode"],
  },
  {
    id: "anthropic",
    name: "Anthropic",
    source: "builtin",
    baseURL: "https://api.anthropic.com/v1",
    supportedAuthModes: ["apiKey", "oauthPkce"],
  },
  {
    id: "google",
    name: "Google Gemini",
    source: "builtin",
    baseURL: "https://generativelanguage.googleapis.com/v1beta",
    supportedAuthModes: ["apiKey"],
  },
  {
    id: "openai-compatible",
    name: "OpenAI Compatible",
    source: "compatible",
    baseURL: "http://localhost:8080/v1",
    supportedAuthModes: ["apiKey"],
  },
  {
    id: "anthropic-compatible",
    name: "Anthropic Compatible",
    source: "compatible",
    baseURL: "http://localhost:8080/v1",
    supportedAuthModes: ["apiKey"],
  },
]

const COMPATIBLE_IDS = new Set(["openai-compatible", "anthropic-compatible"])

function resolveProviderDisplayName(
  providerId: string,
  canonicalName: string,
  aliases?: Readonly<Record<string, string>>,
): string {
  const alias = aliases?.[providerId]?.trim()
  return alias && alias.length > 0 ? alias : canonicalName
}

export function buildProviderRoster(
  providers: ReadonlyArray<ProviderSummary>,
  catalogs: Catalogs,
  aliases?: Readonly<Record<string, string>>,
  options?: { readonly includeBuiltinDefaults?: boolean },
): ReadonlyArray<ProviderRosterEntry> {
  const includeDefaults = options?.includeBuiltinDefaults ?? false
  const byId = new Map<string, ProviderSummary>()
  for (const p of providers) byId.set(p.providerId, p)

  const seen = new Set<string>()
  const entries: Array<ProviderRosterEntry> = []

  const toEntry = (
    providerId: string,
    canonicalName: string,
    source: ProviderSource,
    summary: ProviderSummary | undefined,
    fallbackBaseURL?: string,
    fallbackModes?: ReadonlyArray<Exclude<AuthMode, "none">>,
  ): ProviderRosterEntry => {
    const status = summary?.status ?? "disconnected"
    const modes = (summary?.supportedAuthModes ?? fallbackModes ?? []).filter(
      (m): m is Exclude<AuthMode, "none"> => m !== "none",
    )
    const catalogCount = catalogs[providerId]?.catalog?.models.length ?? 0
    const resolvedBaseUrl = summary?.baseURL ?? fallbackBaseURL
    return {
      providerId,
      canonicalName,
      displayName: resolveProviderDisplayName(providerId, canonicalName, aliases),
      source: summary ? (summary.source === "plugin" ? "plugin" : COMPATIBLE_IDS.has(providerId) ? "compatible" : "builtin") : source,
      status,
      statusLabel: PROVIDER_STATUS_LABELS[status],
      supportedAuthModes: modes.length > 0 ? modes : [...(fallbackModes ?? [])],
      authMode: summary?.authMode ?? "none",
      ...(resolvedBaseUrl !== undefined ? { baseURL: resolvedBaseUrl } : {}),
      ...(summary?.defaultModel ? { defaultModel: summary.defaultModel } : {}),
      modelCount: catalogCount,
      ...(summary?.lastError ? { lastError: summary.lastError } : {}),
    }
  }

  // Ordered built-ins & compatibles first (matching Data Model §7 ordering)
  for (const def of BUILTIN_DEFAULTS) {
    const summary = byId.get(def.id)
    if (!summary && !includeDefaults) continue
    seen.add(def.id)
    entries.push(
      toEntry(
        def.id,
        summary?.name ?? def.name,
        def.source,
        summary,
        def.baseURL,
        def.supportedAuthModes,
      ),
    )
  }

  // Remaining providers sorted by displayName then canonical providerId (plugins + any custom builtins)
  const remaining = providers
    .filter((p) => !seen.has(p.providerId))
    .map((summary) =>
      toEntry(
        summary.providerId,
        summary.name,
        summary.source === "plugin" ? "plugin" : "builtin",
        summary,
      ),
    )
    .sort((a, b) => {
      const byName = a.displayName.localeCompare(b.displayName)
      return byName !== 0 ? byName : a.providerId.localeCompare(b.providerId)
    })

  return [...entries, ...remaining]
}
