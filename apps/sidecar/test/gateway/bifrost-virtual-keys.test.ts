import { describe, expect, test } from "bun:test"
import { Secret } from "@openagent/ai"
import { BifrostManagementClient } from "../../src/gateway/bifrost/index.ts"

const options = {
    baseURL: "http://localhost:8080",
    username: "test-admin",
    password: Secret.make("test-password"),
}

const scope = {
    provider: "tokenrouter",
    keyId: "key-123",
    modelIds: ["model-a", "model-b"],
}

const modelResponse = {
    models: [
        {
            name: "model-a",
            provider: "tokenrouter",
            accessible_by_keys: ["key-123"],
        },
        {
            name: "model-b",
            provider: "tokenrouter",
            accessible_by_keys: ["key-123"],
        },
    ],
    total: 2,
}

const virtualKeyResponse = (
    modelIds = ["model-a", "model-b"],
) => ({
    virtual_key: {
        id: "vk-123",
        name: "openagent-key-123",
        value: "sk-bf-test-secret",
        is_active: true,
        allow_all_providers: false,
        provider_configs: [
            {
                id: 1,
                provider: "tokenrouter",
                allowed_models: modelIds,
                blacklisted_models: [],
                allow_all_keys: false,
                keys: [
                    {
                        key_id: "key-123",
                        provider: "tokenrouter",
                    },
                ],
            },
        ],
    },
})

describe("Bifrost Virtual Key Permissions", () => {
    test("creates a scoped virtual key", async () => {
        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async (
                input: string | Request | URL,
                init?: RequestInit,
            ) => {
                const request =
                    input instanceof Request
                        ? input
                        : new Request(String(input), init)

                if (request.method === "GET") {
                    return Response.json(modelResponse)
                }

                expect(request.url).toBe(
                    "http://localhost:8080/api/governance/virtual-keys",
                )

                expect(request.method).toBe("POST")

                expect(await request.json()).toMatchObject({
                    name: "openagent-key-123",
                    is_active: true,
                    allow_all_providers: false,
                    provider_configs: [
                        {
                            provider: "tokenrouter",
                            allowed_models: ["model-a", "model-b"],
                            key_ids: ["key-123"],
                        },
                    ],
                })

                return Response.json(virtualKeyResponse())
            }) as unknown as typeof globalThis.fetch,
        })

        const result = await client.createScopedVirtualKey(scope)

        expect(result.id).toBe("vk-123")
        expect(result.provider).toBe("tokenrouter")
        expect(result.keyId).toBe("key-123")

        expect(Secret.value(result.secret)).toBe(
            "sk-bf-test-secret",
        )

        expect(JSON.stringify(result)).not.toContain(
            "sk-bf-test-secret",
        )
    })

    test("synchronizes model permissions on an owned virtual key", async () => {
        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async (
                input: string | Request | URL,
                init?: RequestInit,
            ) => {
                const request =
                    input instanceof Request
                        ? input
                        : new Request(String(input), init)

                const url = new URL(request.url)

                if (request.method === "GET") {
                    return Response.json(
                        url.pathname === "/api/models"
                            ? modelResponse
                            : virtualKeyResponse(),
                    )
                }

                expect(request.method).toBe("PUT")

                expect(url.pathname).toBe(
                    "/api/governance/virtual-keys/vk-123",
                )

                expect(await request.json()).toMatchObject({
                    allow_all_providers: false,
                    provider_configs: [
                        {
                            id: 1,
                            provider: "tokenrouter",
                            allowed_models: ["model-a"],
                            key_ids: ["key-123"],
                        },
                    ],
                })

                return Response.json(
                    virtualKeyResponse(["model-a"]),
                )
            }) as unknown as typeof globalThis.fetch,
        })

        const result = await client.syncVirtualKeyPermissions({
            ...scope,
            virtualKeyId: "vk-123",
            modelIds: ["model-a"],
        })

        expect(result.modelIds).toEqual(["model-a"])
    })

    test("rejects wildcard model permissions", async () => {
        const client = new BifrostManagementClient(options)

        await expect(
            client.createScopedVirtualKey({
                ...scope,
                modelIds: ["*"],
            }),
        ).rejects.toThrow("Invalid model permissions")
    })

    test("rejects regex model permissions", async () => {
        const client = new BifrostManagementClient(options)

        await expect(
            client.createScopedVirtualKey({
                ...scope,
                modelIds: ["regex:.*"],
            }),
        ).rejects.toThrow("Invalid model permissions")
    })

    test("rejects empty permissions when creating a virtual key", async () => {
        const client = new BifrostManagementClient(options)

        await expect(
            client.createScopedVirtualKey({
                ...scope,
                modelIds: [],
            }),
        ).rejects.toThrow("Invalid model permissions")
    })

    test("rejects models outside the key-specific catalog", async () => {
        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () =>
                Response.json(
                    modelResponse,
                )) as unknown as typeof globalThis.fetch,
        })

        await expect(
            client.createScopedVirtualKey({
                ...scope,
                modelIds: ["unauthorized-model"],
            }),
        ).rejects.toThrow("Model is not accessible by this key")
    })

    test("refuses to modify an unrelated virtual key", async () => {
        let writes = 0

        const response = virtualKeyResponse()
        response.virtual_key.name = "external-key"

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async (
                _input: string | Request | URL,
                init?: RequestInit,
            ) => {
                if (init?.method === "PUT") {
                    writes++
                }

                return Response.json(response)
            }) as unknown as typeof globalThis.fetch,
        })

        await expect(
            client.syncVirtualKeyPermissions({
                ...scope,
                virtualKeyId: "vk-123",
            }),
        ).rejects.toThrow("Unexpected virtual key scope")

        expect(writes).toBe(0)
    })

    test("rejects unexpectedly unrestricted virtual keys", async () => {
        const response = virtualKeyResponse()
        response.virtual_key.allow_all_providers = true

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async (
                _input: string | Request | URL,
                init?: RequestInit,
            ) =>
                Response.json(
                    init?.method === "POST"
                        ? response
                        : modelResponse,
                )) as unknown as typeof globalThis.fetch,
        })

        await expect(
            client.createScopedVirtualKey(scope),
        ).rejects.toThrow("Unexpected virtual key scope")
    })
})