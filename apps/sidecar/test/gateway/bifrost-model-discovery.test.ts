import { describe, expect, test } from "bun:test"
import { Secret } from "@openagent/ai"
import { BifrostManagementClient } from "../../src/gateway/bifrost/index.ts"

const options = {
    baseURL: "http://localhost:8080",
    username: "test-admin",
    password: Secret.make("test-password"),
}

const input = {
    provider: "tokenrouter",
    keyId: "key-123",
}

describe("Bifrost Model Discovery", () => {
    test("refreshes models and fetches the key-specific catalog", async () => {
        const requests: string[] = []

        const fetchImpl = (async (
            input: string | Request | URL,
            init?: RequestInit,
        ) => {
            const request =
                input instanceof Request
                    ? input
                    : new Request(String(input), init)

            const url = new URL(request.url)

            requests.push(`${request.method} ${url.pathname}`)

            if (request.method === "POST") {
                return Response.json({
                    id: "key-123",
                    name: "tokenrouter-key",
                    enabled: true,
                    status: "success",
                })
            }

            expect(url.searchParams.get("provider")).toBe(
                "tokenrouter",
            )

            expect(url.searchParams.get("keys")).toBe(
                "key-123",
            )

            expect(url.searchParams.get("limit")).toBe("0")

            return Response.json({
                models: [
                    {
                        name: "deepseek/model-a",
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
            })
        }) as unknown as typeof globalThis.fetch

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl,
        })

        expect(await client.discoverModels(input)).toEqual([
            {
                id: "deepseek/model-a",
                provider: "tokenrouter",
                routingId: "tokenrouter/deepseek/model-a",
            },
            {
                id: "model-b",
                provider: "tokenrouter",
                routingId: "tokenrouter/model-b",
            },
        ])

        expect(requests).toEqual([
            "POST /api/providers/tokenrouter/keys/key-123/refresh-models",
            "GET /api/models",
        ])
    })

    test("does not return models belonging to other keys", async () => {
        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () =>
                Response.json({
                    models: [
                        {
                            name: "allowed-model",
                            provider: "tokenrouter",
                            accessible_by_keys: ["key-123"],
                        },
                        {
                            name: "other-key-model",
                            provider: "tokenrouter",
                            accessible_by_keys: ["key-456"],
                        },
                        {
                            name: "unverified-model",
                            provider: "tokenrouter",
                        },
                    ],
                    total: 3,
                })) as unknown as typeof globalThis.fetch,
        })

        expect(await client.listProviderModels(input)).toEqual([
            {
                id: "allowed-model",
                provider: "tokenrouter",
                routingId: "tokenrouter/allowed-model",
            },
        ])
    })

    test("removes duplicate model identities", async () => {
        const model = {
            name: "model-a",
            provider: "tokenrouter",
            accessible_by_keys: ["key-123"],
        }

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () =>
                Response.json({
                    models: [model, model],
                    total: 2,
                })) as unknown as typeof globalThis.fetch,
        })

        expect(
            await client.listProviderModels(input),
        ).toHaveLength(1)
    })

    test("does not hide failed upstream discovery", async () => {
        let calls = 0

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () => {
                calls++

                return Response.json({
                    id: "key-123",
                    name: "tokenrouter-key",
                    enabled: true,
                    status: "list_models_failed",
                })
            }) as unknown as typeof globalThis.fetch,
        })

        await expect(
            client.discoverModels(input),
        ).rejects.toThrow("Model discovery failed")

        expect(calls).toBe(1)
    })

    test("returns an empty catalog without inventing models", async () => {
        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () =>
                Response.json({
                    models: [],
                    total: 0,
                })) as unknown as typeof globalThis.fetch,
        })

        expect(
            await client.listProviderModels(input),
        ).toEqual([])
    })

    test("rejects malformed model responses", async () => {
        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () =>
                Response.json({
                    models: "invalid",
                })) as unknown as typeof globalThis.fetch,
        })

        await expect(
            client.listProviderModels(input),
        ).rejects.toThrow("Invalid Bifrost model list response")
    })

    test("rejects unsafe key identifiers before network I/O", async () => {
        let calls = 0

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () => {
                calls++
                return Response.json({})
            }) as unknown as typeof globalThis.fetch,
        })

        await expect(
            client.listProviderModels({
                provider: "tokenrouter",
                keyId: "../invalid",
            }),
        ).rejects.toThrow("Invalid key identifier")

        expect(calls).toBe(0)
    })
})