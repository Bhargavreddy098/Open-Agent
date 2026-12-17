import { describe, expect, test } from "bun:test"
import { Secret } from "@openagent/ai"
import { BifrostManagementClient } from "../../src/gateway/bifrost/index.ts"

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
            egressProxyUrl: "http://openagent:test-token@host.docker.internal:4567",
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
            egressProxyUrl: "http://openagent:test-token@host.docker.internal:4567",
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
                egressProxyUrl: "http://openagent:test-token@host.docker.internal:4567",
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
                egressProxyUrl: "http://openagent:test-token@host.docker.internal:4567",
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
                egressProxyUrl: "http://openagent:test-token@host.docker.internal:4567",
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
                egressProxyUrl: "http://openagent:test-token@host.docker.internal:4567",
            }),
        ).rejects.toThrow("Unsafe provider base URL")
    })

    test("routes user-supplied provider endpoints through the egress guard proxy", async () => {
        const payloads: Array<Record<string, unknown>> = []
        const fetchImpl = (async (
            input: string | Request | URL,
            init?: RequestInit,
        ) => {
            const request =
                input instanceof Request
                    ? input
                    : new Request(String(input), init)
            if (request.method === "POST") {
                payloads.push((await request.json()) as Record<string, unknown>)
            }
            return Response.json({ name: "custom-example", provider_status: "active" })
        }) as unknown as typeof globalThis.fetch

        const client = new BifrostManagementClient({ ...options, fetchImpl })
        await client.createCustomProvider({
            provider: "custom-example",
            baseProvider: "openai",
            baseURL: "https://api.tokenrouter.com",
            egressProxyUrl: "http://openagent:test-token@host.docker.internal:4567",
        })

        const created = payloads[0]
        expect(created?.proxy_config).toEqual({
            type: "http",
            url: "http://host.docker.internal:4567",
            username: "openagent",
            password: "test-token",
        })
        expect(created?.proxy_config).not.toHaveProperty("no_proxy")
    })

    test("rejects unauthenticated or malformed egress guard proxy URLs", async () => {
        let calls = 0
        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () => {
                calls++
                return Response.json({})
            }) as unknown as typeof globalThis.fetch,
        })

        for (const egressProxyUrl of [
            "http://host.docker.internal:4567",
            "http://openagent@host.docker.internal:4567",
            "http://user:test-token@host.docker.internal:4567",
            "https://openagent:test-token@host.docker.internal:4567",
            "http://openagent:test-token@host.docker.internal:4567/path",
            "http://openagent:test-token@host.docker.internal:4567?query=1",
            "http://openagent:test-token@host.docker.internal",
            "http://openagent:bad token@host.docker.internal:4567",
        ]) {
            await expect(
                client.createCustomProvider({
                    provider: "custom-example",
                    baseProvider: "openai",
                    baseURL: "https://api.tokenrouter.com",
                    egressProxyUrl,
                }),
            ).rejects.toThrow("Invalid egress guard proxy URL")
        }

        expect(calls).toBe(0)
    })

    test("requires an egress proxy for user-supplied endpoints", async () => {
        const client = new BifrostManagementClient(options)
        await expect(
            client.createCustomProvider({
                provider: "custom-example",
                baseProvider: "openai",
                baseURL: "https://api.tokenrouter.com",
            } as unknown as Parameters<typeof client.createCustomProvider>[0]),
        ).rejects.toThrow("Egress guard proxy")
    })
})
