import type { Secret } from "@openagent/ai"

export interface BifrostManagementOptions {
    readonly baseURL: string
    readonly username: string
    readonly password: Secret
    readonly fetchImpl?: typeof globalThis.fetch
}

export interface BifrostProviderSummary {
    readonly name: string
    readonly status: string
    readonly providerStatus: string
}
export interface BifrostCatalogEntry {
    readonly id: string
    readonly displayName: string
    readonly source: "builtin" | "gateway-only"
    readonly configured: boolean
    readonly status: string | null
    readonly providerStatus: string | null
}
export interface BifrostCreateProviderInput {
    readonly provider: string
    readonly baseURL?: string
    readonly egressProxyUrl?: string
}
export interface BifrostUpdateProviderInput {
    readonly provider: string
    readonly baseURL: string
    readonly egressProxyUrl: string
    readonly baseProvider?: BifrostCustomBaseProvider
}
export interface BifrostCreateKeyInput {
    readonly provider: string
    readonly name: string
    readonly apiKey: Secret
}

export interface BifrostKeySummary {
    readonly id: string
    readonly name: string
    readonly enabled: boolean
}
export type BifrostCustomBaseProvider =
    | "openai"
    | "anthropic"

export interface BifrostCreateCustomProviderInput {
    readonly provider: string
    readonly baseProvider: BifrostCustomBaseProvider
    readonly baseURL: string
    readonly egressProxyUrl: string
}
export interface BifrostModelSummary {
    readonly id: string
    readonly provider: string
    readonly routingId: string
}

export interface BifrostDiscoverModelsInput {
    readonly provider: string
    readonly keyId: string
}

export interface BifrostKeyDiscoveryStatus
    extends BifrostKeySummary {
    readonly status: string
}

export interface BifrostVirtualKeyScope {
    readonly provider: string
    readonly keyId: string
    readonly modelIds: ReadonlyArray<string>
}

export interface BifrostScopedVirtualKey {
    readonly id: string
    readonly name: string
    readonly providerConfigId: number
    readonly provider: string
    readonly keyId: string
    readonly modelIds: ReadonlyArray<string>
    readonly secret: Secret
}

export interface BifrostSyncVirtualKeyInput
    extends BifrostVirtualKeyScope {
    readonly virtualKeyId: string
}