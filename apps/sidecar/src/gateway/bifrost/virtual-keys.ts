import type {
    BifrostVirtualKeyScope,
    BifrostModelSummary,
} from "./contracts.ts"

import {
    validateProviderId,
    validateKeyId,
    validateModelPermissions,
} from "./schemas.ts"

export const buildVirtualKeyPayload = (
    scope: BifrostVirtualKeyScope,
    providerConfigId?: number,
): Readonly<Record<string, unknown>> => {
    const provider = validateProviderId(scope.provider)
    const keyId = validateKeyId(scope.keyId)

    const modelIds = validateModelPermissions(
        scope.modelIds,
        providerConfigId !== undefined,
    )

    return {
        name: `openagent-${keyId}`,
        is_active: true,
        allow_all_providers: false,

        provider_configs: [
            {
                ...(providerConfigId !== undefined
                    ? { id: providerConfigId }
                    : {}),

                provider,
                weight: 1,
                allowed_models: modelIds,
                blacklisted_models: [],
                key_ids: [keyId],
            },
        ],
    }
}

export const assertModelsAccessible = (
    requestedModels: ReadonlyArray<string>,
    catalog: ReadonlyArray<BifrostModelSummary>,
): void => {
    const available = new Set(
        catalog.map((model) => model.id),
    )

    for (const model of requestedModels) {
        if (!available.has(model)) {
            throw new Error(
                "Model is not accessible by this key",
            )
        }
    }
}

export const assertModelPermissionsMatch = (
    expected: ReadonlyArray<string>,
    actual: ReadonlyArray<string>,
): void => {
    const actualSet = new Set(actual)

    if (
        expected.length !== actual.length ||
        !expected.every((id) => actualSet.has(id))
    ) {
        throw new Error(
            "Unexpected virtual key model permissions",
        )
    }
}