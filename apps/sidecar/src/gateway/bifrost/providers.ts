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