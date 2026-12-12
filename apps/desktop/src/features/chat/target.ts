import type { Catalogs, ProviderRosterEntry } from "../providers/index.ts"
import type { ChatModelSelection, EffectiveChatTarget } from "./contracts.ts"

export function resolveEffectiveChatTarget(
  roster: ReadonlyArray<ProviderRosterEntry>,
  selection: ChatModelSelection | undefined,
  catalogs: Catalogs,
): EffectiveChatTarget | undefined {
  if (!selection) return undefined
  const provider = roster.find((entry) => entry.providerId === selection.provider && entry.status === "connected")
  if (!provider) return undefined
  const entry = catalogs[provider.providerId]
  const catalog = entry?.catalog
  if (!catalog || entry.error || entry.isLoading || catalog.stale || catalog.providerId !== provider.providerId ||
    !catalog.models.some(m => m.id === selection.model && m.provider === provider.providerId)) return undefined
  return { provider, model: selection.model, catalog }
}
