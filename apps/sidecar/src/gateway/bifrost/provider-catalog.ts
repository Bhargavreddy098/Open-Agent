import type {
    BifrostCatalogEntry,
    BifrostProviderSummary,
} from "./contracts.ts"

import type {
    BifrostManagementClient,
} from "./client.ts"

import { KNOWN_PROVIDERS } from "./provider-registry.ts"

export const buildProviderCatalog = (
    configuredProviders: ReadonlyArray<BifrostProviderSummary>,
): ReadonlyArray<BifrostCatalogEntry> => {
    const catalog = new Map<string, BifrostCatalogEntry>()

    for (const [id, displayName] of KNOWN_PROVIDERS) {
        catalog.set(id, {
            id,
            displayName,
            source: "builtin",
            configured: false,
            status: null,
            providerStatus: null,
        })
    }

    for (const provider of configuredProviders) {
        const existing = catalog.get(provider.name)

        catalog.set(provider.name, {
            id: provider.name,
            displayName: existing?.displayName ?? provider.name,
            source: existing?.source ?? "gateway-only",
            configured: true,
            status: provider.status,
            providerStatus: provider.providerStatus,
        })
    }

    return [...catalog.values()].sort((a, b) =>
        a.displayName.localeCompare(b.displayName),
    )
}

export const listProviderCatalog = async (
    client: Pick<BifrostManagementClient, "listProviders">,
): Promise<ReadonlyArray<BifrostCatalogEntry>> => {
    const configuredProviders = await client.listProviders()

    return buildProviderCatalog(configuredProviders)
}