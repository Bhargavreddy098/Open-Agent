import type {
    BifrostDiscoverModelsInput,
} from "./contracts.ts"

import {
    validateProviderId,
    validateKeyId,
} from "./schemas.ts"

export const buildModelListPath = (
    input: BifrostDiscoverModelsInput,
): string => {
    const provider = validateProviderId(input.provider)
    const keyId = validateKeyId(input.keyId)

    const params = new URLSearchParams({
        provider,
        keys: keyId,
        limit: "0",
    })

    return `/api/models?${params.toString()}`
}

export const buildModelRefreshPath = (
    input: BifrostDiscoverModelsInput,
): string => {
    const provider = validateProviderId(input.provider)
    const keyId = validateKeyId(input.keyId)

    return `/api/providers/${encodeURIComponent(provider)}/keys/${encodeURIComponent(keyId)}/refresh-models`
}