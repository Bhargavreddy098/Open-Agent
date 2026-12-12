import { Secret } from "@openagent/ai"

import type {
    BifrostCreateKeyInput,
} from "./contracts.ts"

import {
    validateProviderId,
} from "./schemas.ts"

export const buildCreateKeyPayload = (
    input: BifrostCreateKeyInput,
): Readonly<Record<string, unknown>> => {
    validateProviderId(input.provider)

    const name = input.name.trim()
    const apiKey = Secret.value(input.apiKey)

    if (!name) {
        throw new Error("API key name is required")
    }

    if (!apiKey.trim()) {
        throw new Error("API key is required")
    }

    return {
        name,
        value: {
            value: apiKey,
            type: "plain_text",
        },
        models: ["*"],
        weight: 1,
        enabled: true,
    }
}