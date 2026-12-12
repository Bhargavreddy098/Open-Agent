export type { ProviderSource, ProviderRosterEntry } from "./roster.ts"
export { buildProviderRoster } from "./roster.ts"

export {
  PROVIDER_ALIASES_STORAGE_KEY,
  validateAliasInput,
  useProviderAliases,
} from "./aliases.ts"
export type { ProviderDisplayAliases, AliasValidationResult } from "./aliases.ts"

export {
  CATALOG_LABELS,
  provenanceLabel,
  useModelCatalogs,
} from "./catalogs.ts"
export type { ProvenanceLabel, Catalogs, LoadCatalog } from "./catalogs.ts"

export { SettingsModelsTab } from "./components/SettingsModelsTab.tsx"
export { useProviderConnections, type ConnectionControls } from "./useProviderConnections.ts"
