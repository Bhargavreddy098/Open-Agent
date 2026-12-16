import type {
    BifrostCreateProviderInput,
    BifrostCreateCustomProviderInput,
} from "./contracts.ts"

import {
    validateKnownProvider,
    validateProviderBaseURL,
    validateCustomProviderId,
    validateCustomBaseProvider,
    parseEgressProxyUrl,
} from "./schemas.ts"

const buildNetworkConfig = (baseURL: string) => ({
    base_url: validateProviderBaseURL(baseURL),
    allow_private_network: false,
    default_request_timeout_in_seconds: 300,
    max_retries: 0,
    retry_backoff_initial: "500ms",
    retry_backoff_max: "5s",
    stream_idle_timeout_in_seconds: 120,
    keep_alive_timeout_in_seconds: 30,
    max_conns_per_host: 10000,
})

const validateRequestPathOverrides = (raw: unknown): Record<string, string> | undefined => {
    if (raw === undefined || raw === null) {
        return undefined
    }
    if (typeof raw !== "object" || Array.isArray(raw)) {
        throw new Error("Invalid provider request path overrides")
    }
    const overrides: Record<string, string> = {}
    for (const [requestType, value] of Object.entries(raw as Record<string, unknown>)) {
        if (typeof value !== "string") {
            throw new Error("Invalid provider request path override")
        }
        const trimmed = value.trim()
        if (
            trimmed.length === 0 ||
            /[\u0000-\u001f\u007f\\]/.test(trimmed) ||
            trimmed.startsWith("//") ||
            /^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(trimmed)
        ) {
            throw new Error("Unsafe provider request path override")
        }
        overrides[requestType] = trimmed.startsWith("/") ? trimmed : `/${trimmed}`
    }
    return overrides
}

const buildProxyConfig = (egressProxyUrl: string) => {
    if (typeof egressProxyUrl !== "string" || egressProxyUrl.trim().length === 0) {
        throw new Error("Egress guard proxy is required for a user-supplied provider endpoint")
    }
    const proxy = parseEgressProxyUrl(egressProxyUrl)
    return {
        type: "http",
        url: proxy.url,
        username: proxy.username,
        password: proxy.password,
    }
}

export const buildCreateProviderPayload = (
    input: BifrostCreateProviderInput,
): Readonly<Record<string, unknown>> => {
    const provider = validateKnownProvider(input.provider)

    if (input.baseURL === undefined) {
        return { provider }
    }

    if (input.egressProxyUrl === undefined) {
        throw new Error("Egress guard proxy is required for a custom provider base URL")
    }

    return {
        provider,
        network_config: buildNetworkConfig(input.baseURL),
        proxy_config: buildProxyConfig(input.egressProxyUrl),
    }
}

export const buildUpdateProviderPayload = (
    existing: Record<string, unknown>,
    baseURL: string,
    egressProxyUrl: string,
    baseProvider?: "openai" | "anthropic",
): Readonly<Record<string, unknown>> => {
    const existingNetwork =
        existing.network_config &&
        typeof existing.network_config === "object" &&
        !Array.isArray(existing.network_config)
            ? (existing.network_config as Record<string, unknown>)
            : {}

    const existingConcurrency =
        existing.concurrency_and_buffer_size &&
        typeof existing.concurrency_and_buffer_size === "object" &&
        !Array.isArray(existing.concurrency_and_buffer_size)
            ? existing.concurrency_and_buffer_size
            : { concurrency: 1000, buffer_size: 5000 }

    const payload: Record<string, unknown> = {
        ...existing,
        concurrency_and_buffer_size: existingConcurrency,
        network_config: {
            ...existingNetwork,
            ...buildNetworkConfig(baseURL),
        },
        proxy_config: buildProxyConfig(egressProxyUrl),
    }

    if (baseProvider !== undefined) {
        const existingCustom =
            existing.custom_provider_config &&
            typeof existing.custom_provider_config === "object" &&
            !Array.isArray(existing.custom_provider_config)
                ? (existing.custom_provider_config as Record<string, unknown>)
                : {}

        const existingAllowed =
            existingCustom.allowed_requests &&
            typeof existingCustom.allowed_requests === "object" &&
            !Array.isArray(existingCustom.allowed_requests)
                ? (existingCustom.allowed_requests as Record<string, unknown>)
                : {}

        const pathOverrides = validateRequestPathOverrides(
            existingCustom.request_path_overrides,
        )
        const { request_path_overrides: _overrides, ...customWithoutOverrides } = existingCustom

        payload.custom_provider_config = {
            ...customWithoutOverrides,
            base_provider_type: validateCustomBaseProvider(baseProvider),
            is_key_less: false,
            ...(pathOverrides !== undefined ? { request_path_overrides: pathOverrides } : {}),
            allowed_requests: {
                ...existingAllowed,
                list_models: true,
                chat_completion: true,
                chat_completion_stream: true,
            },
        }
    }

    return payload
}

export const buildCreateCustomProviderPayload = (
    input: BifrostCreateCustomProviderInput,
): Readonly<Record<string, unknown>> => {
    const provider = validateCustomProviderId(
        input.provider,
    )

    const baseProvider = validateCustomBaseProvider(
        input.baseProvider,
    )

    const proxyConfig = buildProxyConfig(input.egressProxyUrl)

    return {
        provider,

        custom_provider_config: {
            base_provider_type: baseProvider,

            is_key_less: false,

            allowed_requests: {
                list_models: true,
                chat_completion: true,
                chat_completion_stream: true,
            },
        },

        network_config: buildNetworkConfig(input.baseURL),
        proxy_config: proxyConfig,
    }
}