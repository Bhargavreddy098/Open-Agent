import { describe, expect, test } from "bun:test"
import { Buffer } from "node:buffer"
import { randomUUID } from "node:crypto"
import { Secret } from "@openagent/ai"

import {
    BifrostManagementClient,
    listProviderCatalog,
} from "../../src/gateway/bifrost/index.ts"

const runLiveTests =
    process.env.BIFROST_RUN_LIVE_WORKFLOW_TESTS === "1"

const requireEnv = (name: string): string => {
    const value = process.env[name]

    if (!value?.trim()) {
        throw new Error(`Missing environment variable: ${name}`)
    }

    return value
}

const isRecord = (
    value: unknown,
): value is Record<string, unknown> =>
    typeof value === "object" &&
    value !== null &&
    !Array.isArray(value)

describe("Bifrost Live Management Workflow", () => {
    test.skipIf(!runLiveTests)(
        "registers a provider, discovers models and synchronizes permissions",
        async () => {
            const baseURL = "http://localhost:8080"

            const username = requireEnv(
                "BIFROST_MANAGEMENT_USERNAME",
            )

            const password = requireEnv(
                "BIFROST_MANAGEMENT_PASSWORD",
            )

            const upstreamURL = requireEnv(
                "BIFROST_TEST_UPSTREAM_URL",
            )

            const upstreamKey = requireEnv(
                "BIFROST_TEST_UPSTREAM_API_KEY",
            )

            const egressProxyUrl = requireEnv(
                "BIFROST_TEST_EGRESS_PROXY_URL",
            )

            const client = new BifrostManagementClient({
                baseURL,
                username,
                password: Secret.make(password),
            })

            const suffix = randomUUID().replaceAll("-", "")
            const providerId = `openagent-test-${suffix}`
            const keyName = `${providerId}-key`

            let providerCreationAttempted = false
            let virtualKeyCreationAttempted = false

            let upstreamKeyId: string | undefined
            let virtualKeyId: string | undefined

            const cleanupRequest = async (
                path: string,
                method: "GET" | "DELETE",
            ): Promise<Response> => {
                const credentials = Buffer.from(
                    `${username}:${password}`,
                    "utf8",
                ).toString("base64")

                const response = await fetch(
                    `${baseURL}${path}`,
                    {
                        method,
                        headers: {
                            Authorization: `Basic ${credentials}`,
                            Accept: "application/json",
                        },
                        redirect: "error",
                        signal: AbortSignal.timeout(30_000),
                    },
                )

                if (!response.ok && response.status !== 404) {
                    throw new Error(
                        `Cleanup request failed: HTTP ${response.status}`,
                    )
                }

                return response
            }

            try {
                // Phase 1: Fetch provider catalog.

                const catalog = await listProviderCatalog(client)

                expect(catalog.length).toBeGreaterThanOrEqual(41)

                expect(
                    catalog.some((entry) => entry.id === providerId),
                ).toBe(false)

                console.log("PASS: Provider catalog fetched")
                console.log("Catalog entries:", catalog.length)

                // Phase 2: Create a temporary custom provider.

                console.log("Temporary provider:", providerId)

                providerCreationAttempted = true

                const provider = await client.createCustomProvider({
                    provider: providerId,
                    baseProvider: "openai",
                    baseURL: upstreamURL,
                    egressProxyUrl,
                })

                expect(provider.name).toBe(providerId)

                expect(provider.providerStatus).toBe("active")

                console.log("PASS: Custom provider created")

                // Phase 3: Register the real upstream API key.

                const key = await client.createKey({
                    provider: providerId,
                    name: keyName,
                    apiKey: Secret.make(upstreamKey),
                })

                upstreamKeyId = key.id

                expect(key.enabled).toBe(true)

                console.log("PASS: Upstream API key registered")

                // Phase 4: Discover models.

                const models = await client.discoverModels({
                    provider: providerId,
                    keyId: upstreamKeyId,
                })

                expect(models.length).toBeGreaterThan(0)

                for (const model of models) {
                    expect(model.provider).toBe(providerId)

                    expect(model.routingId).toBe(
                        `${providerId}/${model.id}`,
                    )
                }

                console.log("PASS: Live models discovered")
                console.log("Discovered models:", models.length)

                // Use one discovered model for permission testing.
                // No inference request is made.

                const selectedModel = models[0]

                if (!selectedModel) {
                    throw new Error("No models available")
                }

                console.log("Permission test model:", selectedModel.id)

                // Phase 5: Create a scoped virtual key.

                virtualKeyCreationAttempted = true

                const virtualKey =
                    await client.createScopedVirtualKey({
                        provider: providerId,
                        keyId: upstreamKeyId,
                        modelIds: [selectedModel.id],
                    })

                virtualKeyId = virtualKey.id

                expect(virtualKey.provider).toBe(providerId)

                expect(virtualKey.keyId).toBe(upstreamKeyId)

                expect(virtualKey.modelIds).toEqual([
                    selectedModel.id,
                ])

                expect(
                    Secret.value(virtualKey.secret).startsWith("sk-bf-"),
                ).toBe(true)

                console.log("PASS: Scoped virtual key created")

                // Phase 6: Revoke model permissions.

                const revoked =
                    await client.syncVirtualKeyPermissions({
                        virtualKeyId,
                        provider: providerId,
                        keyId: upstreamKeyId,
                        modelIds: [],
                    })

                expect(revoked.modelIds).toEqual([])

                console.log("PASS: Model permissions revoked")

                // Phase 7: Restore the selected model permission.

                const restored =
                    await client.syncVirtualKeyPermissions({
                        virtualKeyId,
                        provider: providerId,
                        keyId: upstreamKeyId,
                        modelIds: [selectedModel.id],
                    })

                expect(restored.modelIds).toEqual([
                    selectedModel.id,
                ])

                expect(
                    Secret.value(restored.secret) ===
                    Secret.value(virtualKey.secret),
                ).toBe(true)

                console.log("PASS: Model permissions restored")

                console.log("LIVE MANAGEMENT WORKFLOW PASSED")
            } finally {
                // Recover the virtual key ID if creation succeeded
                // remotely but response validation failed locally.

                if (
                    virtualKeyCreationAttempted &&
                    upstreamKeyId &&
                    !virtualKeyId
                ) {
                    const expectedName = `openagent-${upstreamKeyId}`

                    const params = new URLSearchParams({
                        search: expectedName,
                        limit: "100",
                    })

                    const response = await cleanupRequest(
                        `/api/governance/virtual-keys?${params.toString()}`,
                        "GET",
                    )

                    if (!response.ok) {
                        throw new Error(
                            "Unable to verify temporary virtual key cleanup",
                        )
                    }

                    const payload: unknown = await response.json()

                    if (
                        !isRecord(payload) ||
                        !Array.isArray(payload.virtual_keys)
                    ) {
                        throw new Error(
                            "Invalid virtual key cleanup response",
                        )
                    }

                    const matching = payload.virtual_keys.filter(
                        (entry: unknown) =>
                            isRecord(entry) &&
                            entry.name === expectedName,
                    )

                    if (matching.length > 1) {
                        throw new Error(
                            "Ambiguous virtual key cleanup result",
                        )
                    }

                    const match: unknown = matching[0]

                    if (match !== undefined) {
                        if (
                            !isRecord(match) ||
                            typeof match.id !== "string"
                        ) {
                            throw new Error(
                                "Invalid temporary virtual key identity",
                            )
                        }

                        virtualKeyId = match.id
                    }
                }

                // Remove only the temporary virtual key.

                if (virtualKeyId) {
                    const path =
                        `/api/governance/virtual-keys/${encodeURIComponent(virtualKeyId)}`

                    await cleanupRequest(path, "DELETE")

                    const verification = await cleanupRequest(
                        path,
                        "GET",
                    )

                    expect(verification.status).toBe(404)

                    console.log("PASS: Temporary virtual key removed")
                }

                // Remove only the temporary provider.

                if (providerCreationAttempted) {
                    const providers = await client.listProviders()

                    if (
                        providers.some(
                            (provider) => provider.name === providerId,
                        )
                    ) {
                        await cleanupRequest(
                            `/api/providers/${encodeURIComponent(providerId)}`,
                            "DELETE",
                        )
                    }

                    const remaining = await client.listProviders()

                    expect(
                        remaining.some(
                            (provider) => provider.name === providerId,
                        ),
                    ).toBe(false)

                    console.log("PASS: Temporary provider removed")
                }
            }
        },
        300_000,
    )
})