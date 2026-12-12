import type { Catalogs, ProviderRosterEntry } from "../providers/index.ts"
import type { ChatModelSelection, EffectiveChatTarget } from "./contracts.ts"

function firstUsableModelForProvider(
  entry: ProviderRosterEntry,
  catalog: { readonly models: ReadonlyArray<{ readonly id: string }> } | undefined,
  preferredModel?: string,
): string | undefined {
  const models = catalog?.models ?? []
  if (preferredModel) {
    if (models.some((m) => m.id === preferredModel)) return preferredModel
    if (models.length === 0 && entry.defaultModel === preferredModel) return preferredModel
  }
  if (models[0]?.id) return models[0].id
  if (entry.defaultModel) return entry.defaultModel
  return undefined
}

/**
 * Derives the active chat target from connected roster entries, explicit App selection, and loaded catalogs.
 */
export function resolveEffectiveChatTarget(
  roster: ReadonlyArray<ProviderRosterEntry>,
  selection: ChatModelSelection | undefined,
  catalogs: Catalogs,
): EffectiveChatTarget | undefined {
  const connected = roster.filter((entry) => entry.status === "connected")
  if (connected.length === 0) return undefined

  if (selection) {
    const matching = connected.find((entry) => entry.providerId === selection.provider)
    if (matching) {
      const catalog = catalogs[matching.providerId]?.catalog
      const model = firstUsableModelForProvider(matching, catalog, selection.model)
      if (model) {
        return {
          provider: matching,
          model,
          ...(catalog ? { catalog } : {}),
        }
      }
    }
  }

  for (const entry of connected) {
    const catalog = catalogs[entry.providerId]?.catalog
    const model = firstUsableModelForProvider(entry, catalog)
    if (model) {
      return {
        provider: entry,
        model,
        ...(catalog ? { catalog } : {}),
      }
    }
  }

  return undefined
}
