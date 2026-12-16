import type {
    BifrostCreateProviderInput,
    BifrostCreateCustomProviderInput,
} from "./contracts.ts"

import {
    validateKnownProvider,
    validateProviderBaseURL,
    validateCustomProviderId,
    validateCustomBaseProvider,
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

export const buildCreateProviderPayload = (
    input: BifrostCreateProviderInput,
): Readonly<Record<string, unknown>> => {
    const provider = validateKnownProvider(input.provider)

    if (input.baseURL === undefined) {
        return { provider }
    }

    return {
        provider,
        network_config: buildNetworkConfig(input.baseURL),
    }
}

export const buildUpdateProviderPayload = (
    existing: Record<string, unknown>,
    baseURL: string,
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

        payload.custom_provider_config = {
            ...existingCustom,
            base_provider_type: validateCustomBaseProvider(baseProvider),
            is_key_less: false,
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
    }
}