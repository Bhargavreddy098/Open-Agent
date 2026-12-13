import type {
  AuthMode,
  ProviderConnectionStatus,
  ProviderSummary,
} from "../../contracts/sidecar.ts"
import type { Catalogs } from "./catalogs.ts"

export type ProviderSource = "builtin" | "compatible" | "plugin"

export interface ProviderRosterEntry {
  readonly providerId: string
  readonly brandId?: string | undefined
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

export function buildProviderRoster(
  providers: ReadonlyArray<ProviderSummary>,
  catalogs: Catalogs,
  aliases?: Readonly<Record<string, string>>,
): ReadonlyArray<ProviderRosterEntry> {
  return providers.map((provider) => ({
    ...provider,
    canonicalName: provider.name,
    displayName: aliases?.[provider.providerId] || provider.name,
    statusLabel: PROVIDER_STATUS_LABELS[provider.status],
    supportedAuthModes: provider.supportedAuthModes.filter(mode => mode !== "none"),
    modelCount: catalogs[provider.providerId]?.catalog?.models.length ?? 0,
  }))
}
