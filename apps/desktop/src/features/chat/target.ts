import type { Catalogs, ProviderRosterEntry } from "../providers/index.ts"
import type { ChatModelSelection, EffectiveChatTarget } from "./contracts.ts"

export function resolveEffectiveChatTarget(
  roster: ReadonlyArray<ProviderRosterEntry>,
  selection: ChatModelSelection | undefined,
  catalogs: Catalogs,
): EffectiveChatTarget | undefined {
  const provider = roster.find((entry) => entry.providerId === "bifrost" && entry.status === "connected")
  if (!provider) return undefined
  const catalog = catalogs.bifrost?.catalog
  const selected = selection?.provider === "bifrost" ? selection.model : undefined
  const model = selected || provider.defaultModel || catalog?.models[0]?.id
  return model ? { provider, model, ...(catalog ? { catalog } : {}) } : undefined
}
