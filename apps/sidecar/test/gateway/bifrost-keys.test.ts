import { describe, expect, test } from "bun:test"
import { Secret } from "@openagent/ai"
import { BifrostManagementClient } from "../../src/gateway/bifrost/index.ts"

const options = {
    baseURL: "http://localhost:8080",
    username: "test-admin",
    password: Secret.make("test-password"),
}

describe("Bifrost API Key Registration", () => {
    test("registers an API key for a configured provider", async () => {
        const fetchImpl = (async (
            input: string | Request | URL,
            init?: RequestInit,
        ) => {
            const request =
                input instanceof Request
                    ? input
                    : new Request(String(input), init)

            expect(request.url).toBe(
                "http://localhost:8080/api/providers/openai/keys",
            )

            expect(request.method).toBe("POST")

            expect(await request.json()).toEqual({
                name: "openagent-openai",
                value: {
                    value: "test-upstream-key",
                    type: "plain_text",
                },
                models: ["*"],
                weight: 1,
                enabled: true,
            })

            return Response.json({
                id: "key-123",
                name: "openagent-openai",
                enabled: true,
                value: {
                    value: "must-not-be-returned",
                },
            })
        }) as unknown as typeof globalThis.fetch

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl,
        })

        const result = await client.createKey({
            provider: "openai",
            name: "openagent-openai",
            apiKey: Secret.make("test-upstream-key"),
        })

        expect(result).toEqual({
            id: "key-123",
            name: "openagent-openai",
            enabled: true,
        })

        expect(JSON.stringify(result)).not.toContain(
            "must-not-be-returned",
        )
    })

    test("supports keys for custom providers", async () => {
        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async (input: string | Request | URL) => {
                expect(String(input)).toBe(
                    "http://localhost:8080/api/providers/tokenrouter/keys",
                )

                return Response.json({
                    id: "custom-key-123",
                    name: "tokenrouter-key",
                    enabled: true,
                })
            }) as unknown as typeof globalThis.fetch,
        })

        const key = await client.createKey({
            provider: "tokenrouter",
            name: "tokenrouter-key",
            apiKey: Secret.make("test-key"),
        })

        expect(key.id).toBe("custom-key-123")
    })

    test("rejects empty API keys before network I/O", async () => {
        let calls = 0

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () => {
                calls++
                return Response.json({})
            }) as unknown as typeof globalThis.fetch,
        })

        await expect(
            client.createKey({
                provider: "openai",
                name: "empty-key",
                apiKey: Secret.make(""),
            }),
        ).rejects.toThrow()

        expect(calls).toBe(0)
    })

    test("rejects unsafe provider identifiers", async () => {
        let calls = 0

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () => {
                calls++
                return Response.json({})
            }) as unknown as typeof globalThis.fetch,
        })

        await expect(
            client.createKey({
                provider: "../invalid",
                name: "test-key",
                apiKey: Secret.make("test-key"),
            }),
        ).rejects.toThrow()

        expect(calls).toBe(0)
    })

    test("rejects malformed key responses", async () => {
        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () =>
                Response.json({
                    id: 123,
                })) as unknown as typeof globalThis.fetch,
        })

        await expect(
            client.createKey({
                provider: "openai",
                name: "test-key",
                apiKey: Secret.make("test-key"),
            }),
        ).rejects.toThrow("Invalid Bifrost key record")
    })

    test("does not expose credentials from upstream errors", async () => {
        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () =>
                new Response("sensitive-test-key", {
                    status: 400,
                })) as unknown as typeof globalThis.fetch,
        })

        await expect(
            client.createKey({
                provider: "openai",
                name: "test-key",
                apiKey: Secret.make("sensitive-test-key"),
            }),
        ).rejects.toThrow(
            /^Bifrost management API returned HTTP 400$/,
        )
    })
})