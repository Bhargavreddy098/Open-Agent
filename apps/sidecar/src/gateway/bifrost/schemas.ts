import type {
    BifrostProviderSummary,
    BifrostKeySummary,
    BifrostModelSummary,
    BifrostKeyDiscoveryStatus,
    BifrostVirtualKeyScope,
    BifrostScopedVirtualKey,
} from "./contracts.ts"
import { Secret } from "@openagent/ai"
import {
    EGRESS_GUARD_PROXY_USERNAME,
    validateDestinationHostname,
} from "../egress-guard.ts"
import { KNOWN_PROVIDERS } from "./provider-registry.ts"

const isRecord = (
    value: unknown,
): value is Record<string, unknown> =>
    typeof value === "object" &&
    value !== null &&
    !Array.isArray(value)

export const parseProviderRecord = (
    provider: unknown,
): BifrostProviderSummary => {
    if (
        !isRecord(provider) ||
        typeof provider.name !== "string" ||
        provider.name.trim().length === 0
    ) {
        throw new Error("Invalid Bifrost provider record")
    }

    return {
        name: provider.name,
        status:
            typeof provider.status === "string"
                ? provider.status
                : "unknown",
        providerStatus:
            typeof provider.provider_status === "string"
                ? provider.provider_status
                : "unknown",
    }
}

export const parseProviderList = (
    payload: unknown,
): ReadonlyArray<BifrostProviderSummary> => {
    if (!isRecord(payload) || !Array.isArray(payload.providers)) {
        throw new Error("Invalid Bifrost provider list response")
    }

    return payload.providers.map(parseProviderRecord)
}

export const validateKnownProvider = (
    provider: string,
): string => {
    if (!KNOWN_PROVIDERS.some(([id]) => id === provider)) {
        throw new Error("Unsupported built-in provider")
    }

    return provider
}

export const validateProviderBaseURL = (
    raw: string,
): string => {
    let url: URL

    try {
        url = new URL(raw.trim())
    } catch {
        throw new Error("Invalid provider base URL")
    }

    if (
        url.protocol !== "https:" ||
        url.username ||
        url.password ||
        url.search ||
        url.hash
    ) {
        throw new Error("Unsafe provider base URL")
    }

    try {
        validateDestinationHostname(url.hostname)
    } catch {
        throw new Error("Unsafe provider base URL")
    }

    return url.href
}
export interface EgressProxyConfig {
    readonly url: string
    readonly username: string
    readonly password: string
}

export const parseEgressProxyUrl = (
    raw: string,
): EgressProxyConfig => {
    let url: URL

    try {
        url = new URL(raw.trim())
    } catch {
        throw new Error("Invalid egress guard proxy URL")
    }

    if (
        url.protocol !== "http:" ||
        url.username !== EGRESS_GUARD_PROXY_USERNAME ||
        !url.password ||
        !url.port ||
        url.search ||
        url.hash ||
        url.pathname !== "/"
    ) {
        throw new Error("Invalid egress guard proxy URL")
    }

    let password: string
    try {
        password = decodeURIComponent(url.password)
    } catch {
        throw new Error("Invalid egress guard proxy URL")
    }

    if (!/^[A-Za-z0-9._~-]+$/.test(password)) {
        throw new Error("Invalid egress guard proxy URL")
    }

    return {
        url: `http://${url.host}`,
        username: url.username,
        password,
    }
}

export const validateProviderId = (
    provider: string,
): string => {
    if (!/^[a-z0-9][a-z0-9_-]{0,63}$/.test(provider)) {
        throw new Error("Invalid provider identifier")
    }

    return provider
}

export const parseKeyRecord = (
    payload: unknown,
): BifrostKeySummary => {
    if (
        !isRecord(payload) ||
        typeof payload.id !== "string" ||
        payload.id.trim().length === 0 ||
        typeof payload.name !== "string" ||
        payload.name.trim().length === 0 ||
        typeof payload.enabled !== "boolean"
    ) {
        throw new Error("Invalid Bifrost key record")
    }

    return {
        id: payload.id,
        name: payload.name,
        enabled: payload.enabled,
    }
}
export const validateCustomProviderId = (
    provider: string,
): string => {
    const id = validateProviderId(provider)

    if (
        id === "bifrost" ||
        KNOWN_PROVIDERS.some(([knownId]) => knownId === id)
    ) {
        throw new Error("Reserved provider identifier")
    }

    return id
}

export const validateCustomBaseProvider = (
    provider: unknown,
): "openai" | "anthropic" => {
    if (
        provider !== "openai" &&
        provider !== "anthropic"
    ) {
        throw new Error("Unsupported custom base provider")
    }

    return provider
}
export const validateKeyId = (keyId: string): string => {
    if (!/^[a-zA-Z0-9][a-zA-Z0-9_-]{0,127}$/.test(keyId)) {
        throw new Error("Invalid key identifier")
    }

    return keyId
}

export const parseKeyDiscoveryStatus = (
    payload: unknown,
): BifrostKeyDiscoveryStatus => {
    const key = parseKeyRecord(payload)

    return {
        ...key,
        status:
            isRecord(payload) &&
                typeof payload.status === "string"
                ? payload.status
                : "unknown",
    }
}

export const parseModelList = (
    payload: unknown,
    provider: string,
    keyId: string,
): ReadonlyArray<BifrostModelSummary> => {
    if (
        !isRecord(payload) ||
        !Array.isArray(payload.models) ||
        typeof payload.total !== "number" ||
        payload.total !== payload.models.length
    ) {
        throw new Error("Invalid Bifrost model list response")
    }

    const models = new Map<string, BifrostModelSummary>()

    for (const entry of payload.models) {
        if (
            !isRecord(entry) ||
            typeof entry.name !== "string" ||
            entry.name.trim().length === 0 ||
            typeof entry.provider !== "string"
        ) {
            throw new Error("Invalid Bifrost model record")
        }

        if (entry.provider !== provider) {
            continue
        }

        if (
            !Array.isArray(entry.accessible_by_keys) ||
            !entry.accessible_by_keys.includes(keyId)
        ) {
            continue
        }

        const id = entry.name

        models.set(id, {
            id,
            provider,
            routingId: `${provider}/${id}`,
        })
    }

    return [...models.values()]
}
export const validateModelPermissions = (
    modelIds: ReadonlyArray<string>,
    allowEmpty = false,
): ReadonlyArray<string> => {
    if (
        !Array.isArray(modelIds) ||
        (!allowEmpty && modelIds.length === 0)
    ) {
        throw new Error("Invalid model permissions")
    }

    const seen = new Set<string>()

    for (const id of modelIds) {
        if (
            typeof id !== "string" ||
            !id.trim() ||
            id !== id.trim() ||
            id === "*" ||
            id.toLowerCase().startsWith("regex:") ||
            seen.has(id.toLowerCase())
        ) {
            throw new Error("Invalid model permissions")
        }

        seen.add(id.toLowerCase())
    }

    return [...modelIds]
}

export const parseScopedVirtualKey = (
    payload: unknown,
    scope: BifrostVirtualKeyScope,
): BifrostScopedVirtualKey => {
    if (
        !isRecord(payload) ||
        !isRecord(payload.virtual_key)
    ) {
        throw new Error("Invalid Bifrost virtual key response")
    }

    const key = payload.virtual_key

    if (
        typeof key.id !== "string" ||
        !key.id ||
        typeof key.value !== "string" ||
        !key.value.startsWith("sk-bf-") ||
        key.value.length <= "sk-bf-".length ||
        !Array.isArray(key.provider_configs)
    ) {
        throw new Error("Invalid Bifrost virtual key response")
    }

    if (
        key.name !== `openagent-${scope.keyId}` ||
        key.is_active !== true ||
        key.allow_all_providers !== false ||
        key.provider_configs.length !== 1
    ) {
        throw new Error("Unexpected virtual key scope")
    }

    const config: unknown = key.provider_configs[0]

    if (
        !isRecord(config) ||
        typeof config.id !== "number" ||
        !Number.isSafeInteger(config.id) ||
        config.id <= 0 ||
        config.provider !== scope.provider ||
        config.allow_all_keys !== false ||
        !Array.isArray(config.allowed_models) ||
        !Array.isArray(config.blacklisted_models) ||
        config.blacklisted_models.length !== 0 ||
        !Array.isArray(config.keys) ||
        config.keys.length !== 1
    ) {
        throw new Error("Unexpected virtual key scope")
    }

    const upstreamKey: unknown = config.keys[0]

    if (
        !isRecord(upstreamKey) ||
        upstreamKey.key_id !== scope.keyId ||
        upstreamKey.provider !== scope.provider
    ) {
        throw new Error("Unexpected virtual key scope")
    }

    const modelIds = validateModelPermissions(
        config.allowed_models,
        true,
    )

    return {
        id: key.id,
        name: `openagent-${scope.keyId}`,
        providerConfigId: config.id,
        provider: scope.provider,
        keyId: scope.keyId,
        modelIds,
        secret: Secret.make(key.value),
    }
}