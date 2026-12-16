export { BifrostManagementClient } from "./client.ts"

export {
    buildProviderCatalog,
    listProviderCatalog,
} from "./provider-catalog.ts"

export {
    KNOWN_PROVIDERS,
    type KnownProviderId,
} from "./provider-registry.ts"

export type {
    BifrostManagementOptions,
    BifrostProviderSummary,
    BifrostCatalogEntry,
    BifrostCreateProviderInput,
    BifrostUpdateProviderInput,
    BifrostCreateKeyInput,
    BifrostKeySummary,
    BifrostCustomBaseProvider,
    BifrostCreateCustomProviderInput,
    BifrostModelSummary,
    BifrostDiscoverModelsInput,
    BifrostKeyDiscoveryStatus,
    BifrostVirtualKeyScope,
    BifrostScopedVirtualKey,
    BifrostSyncVirtualKeyInput,
} from "./contracts.ts"
export { validateProviderBaseURL, validateCustomProviderId, validateCustomBaseProvider, validateKeyId, validateModelPermissions } from "./schemas.ts"
