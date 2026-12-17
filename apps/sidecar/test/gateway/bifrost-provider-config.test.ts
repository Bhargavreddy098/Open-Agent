import { describe, expect, test } from "bun:test"
import { Secret } from "@openagent/ai"
import {
    BifrostManagementClient,
} from "../../src/gateway/bifrost/index.ts"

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
            egressProxyUrl: "http://openagent:test-token@host.docker.internal:4567",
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
            "https://",
            "https://.example.com",
            "https://example.com:not-a-port",
            "https://localhost:8443",
            "https://api.localhost",
            "https://host.docker.internal",
            "https://metadata.google.internal",
            "https://127.0.0.1",
            "https://10.0.0.1",
            "https://169.254.169.254",
            "https://100.100.100.200",
            "https://[::1]",
            "https://[::ffff:127.0.0.1]",
            "https://exa_mple.com",
        ]

        for (const baseURL of invalidURLs) {
            await expect(
                client.createProvider({
                    provider: "openai",
                    baseURL,
                    egressProxyUrl: "http://openagent:test-token@host.docker.internal:4567",
                }),
            ).rejects.toThrow()
        }

        expect(calls).toBe(0)
    })

    test("preserves legitimate provider path prefixes for custom endpoint semantics", async () => {
        const seenPayloads: Array<Record<string, unknown>> = []
        const fetchImpl = (async (
            input: string | Request | URL,
            init?: RequestInit,
        ) => {
            const request =
                input instanceof Request
                    ? input
                    : new Request(String(input), init)
            seenPayloads.push((await request.json()) as Record<string, unknown>)
            return Response.json({ name: "openai", provider_status: "active" })
        }) as unknown as typeof globalThis.fetch

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl,
        })

        for (const baseURL of [
            "https://api.tokenrouter.com",
            "https://api.tokenrouter.com/v1",
            "https://gateway.example.com/openai",
            "https://gateway.example.com/proxy/v2/",
        ]) {
            await client.createProvider({
                provider: "openai",
                baseURL,
                egressProxyUrl: "http://openagent:test-token@host.docker.internal:4567",
            })
        }

        expect(seenPayloads.map((payload) =>
            (payload.network_config as { base_url?: string }).base_url,
        )).toEqual([
            "https://api.tokenrouter.com/",
            "https://api.tokenrouter.com/v1",
            "https://gateway.example.com/openai",
            "https://gateway.example.com/proxy/v2/",
        ])
    })

    test("rejects absolute provider request path overrides during provider update", async () => {
        const client = new BifrostManagementClient(options)
        const existing = async (request: Request) => {
            if (request.method === "GET") {
                return Response.json({
                    name: "custom-example",
                    custom_provider_config: {
                        base_provider_type: "openai",
                        is_key_less: false,
                        request_path_overrides: {
                            chat_completion: "https://169.254.169.254/latest/meta-data",
                        },
                    },
                    network_config: { base_url: "https://api.tokenrouter.com" },
                })
            }
            return Response.json({ name: "custom-example" })
        }
        const guarded = new BifrostManagementClient({
            ...options,
            fetchImpl: (async (input: string | Request | URL, init?: RequestInit) =>
                existing(
                    input instanceof Request ? input : new Request(String(input), init),
                )) as unknown as typeof globalThis.fetch,
        })
        await expect(
            guarded.updateProvider({
                provider: "custom-example",
                baseURL: "https://api.tokenrouter.com",
                egressProxyUrl: "http://openagent:test-token@host.docker.internal:4567",
                baseProvider: "openai",
            }),
        ).rejects.toThrow("Unsafe provider request path override")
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