import { describe, expect, test } from "bun:test"
import { Secret } from "@openagent/ai"
import { BifrostManagementClient } from "../src/gateway/bifrost/index.ts"

const options = {
    baseURL: "http://localhost:8080",
    username: "test-admin",
    password: Secret.make("test-password"),
}

describe("Bifrost Custom Provider Registration", () => {
    test("creates an OpenAI-compatible custom provider", async () => {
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

            expect(await request.json()).toMatchObject({
                provider: "custom-example",
                custom_provider_config: {
                    base_provider_type: "openai",
                    is_key_less: false,
                    allowed_requests: {
                        list_models: true,
                        chat_completion: true,
                        chat_completion_stream: true,
                    },
                },
                network_config: {
                    base_url: "https://example.com/v1",
                    allow_private_network: false,
                },
            })

            return Response.json({
                name: "custom-example",
                provider_status: "active",
            })
        }) as unknown as typeof globalThis.fetch

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl,
        })

        const provider = await client.createCustomProvider({
            provider: "custom-example",
            baseProvider: "openai",
            baseURL: "https://example.com/v1",
        })

        expect(provider.name).toBe("custom-example")
    })

    test("supports Anthropic-compatible custom providers", async () => {
        const fetchImpl = (async (
            input: string | Request | URL,
            init?: RequestInit,
        ) => {
            const request =
                input instanceof Request
                    ? input
                    : new Request(String(input), init)

            expect(await request.json()).toMatchObject({
                custom_provider_config: {
                    base_provider_type: "anthropic",
                },
            })

            return Response.json({
                name: "custom-anthropic",
                provider_status: "active",
            })
        }) as unknown as typeof globalThis.fetch

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl,
        })

        const result = await client.createCustomProvider({
            provider: "custom-anthropic",
            baseProvider: "anthropic",
            baseURL: "https://example.com",
        })

        expect(result.name).toBe("custom-anthropic")
    })

    test("rejects collisions with built-in provider names", async () => {
        const client = new BifrostManagementClient(options)

        await expect(
            client.createCustomProvider({
                provider: "openai",
                baseProvider: "openai",
                baseURL: "https://example.com",
            }),
        ).rejects.toThrow("Reserved provider identifier")
    })

    test("rejects the internal gateway identifier", async () => {
        const client = new BifrostManagementClient(options)

        await expect(
            client.createCustomProvider({
                provider: "bifrost",
                baseProvider: "openai",
                baseURL: "https://example.com",
            }),
        ).rejects.toThrow("Reserved provider identifier")
    })

    test("rejects invalid custom provider identifiers", async () => {
        const client = new BifrostManagementClient(options)

        await expect(
            client.createCustomProvider({
                provider: "../invalid",
                baseProvider: "openai",
                baseURL: "https://example.com",
            }),
        ).rejects.toThrow("Invalid provider identifier")
    })

    test("rejects unsafe custom provider URLs", async () => {
        const client = new BifrostManagementClient(options)

        await expect(
            client.createCustomProvider({
                provider: "custom-example",
                baseProvider: "openai",
                baseURL: "http://unsafe.example.com",
            }),
        ).rejects.toThrow("Unsafe provider base URL")
    })
})