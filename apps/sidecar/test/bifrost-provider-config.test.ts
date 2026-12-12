import { describe, expect, test } from "bun:test"
import { Secret } from "@openagent/ai"
import {
    BifrostManagementClient,
} from "../src/gateway/bifrost/index.ts"

const options = {
    baseURL: "http://localhost:8080",
    username: "test-admin",
    password: Secret.make("test-password"),
}

describe("Bifrost Provider Configuration", () => {
    test("creates a known provider using its default configuration", async () => {
        const fetchImpl = (async (
            input: string | Request | URL,
            init?: RequestInit,
        ) => {
            const request =
                input instanceof Request
                    ? input
                    : new Request(String(input), init)

            expect(request.url).toBe(
                "http://localhost:8080/api/providers",
            )

            expect(request.method).toBe("POST")

            expect(request.headers.get("content-type")).toBe(
                "application/json",
            )

            expect(await request.json()).toEqual({
                provider: "openai",
            })

            return Response.json({
                name: "openai",
                status: "unknown",
                provider_status: "active",
            })
        }) as unknown as typeof globalThis.fetch

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl,
        })

        expect(
            await client.createProvider({
                provider: "openai",
            }),
        ).toEqual({
            name: "openai",
            status: "unknown",
            providerStatus: "active",
        })
    })

    test("creates a provider with an explicit base URL", async () => {
        const fetchImpl = (async (
            input: string | Request | URL,
            init?: RequestInit,
        ) => {
            const request =
                input instanceof Request
                    ? input
                    : new Request(String(input), init)

            expect(await request.json()).toMatchObject({
                provider: "openai",
                network_config: {
                    base_url: "https://example.com/v1",
                    default_request_timeout_in_seconds: 300,
                },
            })

            return Response.json({
                name: "openai",
                provider_status: "active",
            })
        }) as unknown as typeof globalThis.fetch

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl,
        })

        const provider = await client.createProvider({
            provider: "openai",
            baseURL: "https://example.com/v1",
        })

        expect(provider.name).toBe("openai")
    })

    test("rejects unknown built-in provider identifiers before network I/O", async () => {
        let calls = 0

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () => {
                calls++
                return Response.json({})
            }) as unknown as typeof globalThis.fetch,
        })

        await expect(
            client.createProvider({
                provider: "invalid-provider",
            }),
        ).rejects.toThrow("Unsupported built-in provider")

        expect(calls).toBe(0)
    })

    test("rejects unsafe provider URLs before network I/O", async () => {
        let calls = 0

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () => {
                calls++
                return Response.json({})
            }) as unknown as typeof globalThis.fetch,
        })

        const invalidURLs = [
            "not-a-url",
            "ftp://example.com",
            "http://example.com",
            "https://user:password@example.com",
            "https://example.com?token=test",
            "https://example.com#fragment",
        ]

        for (const baseURL of invalidURLs) {
            await expect(
                client.createProvider({
                    provider: "openai",
                    baseURL,
                }),
            ).rejects.toThrow()
        }

        expect(calls).toBe(0)
    })

    test("does not overwrite an existing provider on conflict", async () => {
        let calls = 0

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () => {
                calls++

                return new Response("Provider already exists", {
                    status: 409,
                })
            }) as unknown as typeof globalThis.fetch,
        })

        await expect(
            client.createProvider({
                provider: "openai",
            }),
        ).rejects.toThrow("HTTP 409")

        expect(calls).toBe(1)
    })

    test("rejects malformed provider creation responses", async () => {
        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () =>
                Response.json({
                    name: 123,
                })) as unknown as typeof globalThis.fetch,
        })

        await expect(
            client.createProvider({
                provider: "openai",
            }),
        ).rejects.toThrow("Invalid Bifrost provider record")
    })
})