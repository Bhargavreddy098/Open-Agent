import { describe, expect, test } from "bun:test"
import { Secret } from "@openagent/ai"
import { BifrostManagementClient } from "../src/gateway/bifrost/index.ts"

const options = {
    baseURL: "http://localhost:8080",
    username: "test-admin",
    password: Secret.make("test-password"),
}

describe("Bifrost Management Client", () => {
    test("fetches configured providers using Basic authentication", async () => {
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

            expect(request.method).toBe("GET")

            expect(request.headers.get("authorization")).toBe(
                `Basic ${btoa("test-admin:test-password")}`,
            )

            expect(request.redirect).toBe("error")

            return Response.json({
                providers: [
                    {
                        name: "openai",
                        status: "unknown",
                        provider_status: "active",
                        privateField: "must-not-be-returned",
                    },
                    {
                        name: "tokenrouter",
                        status: "unknown",
                        provider_status: "active",
                    },
                ],
                total: 2,
            })
        }) as unknown as typeof globalThis.fetch

        const client = new BifrostManagementClient({
            ...options,
            fetchImpl,
        })

        expect(await client.listProviders()).toEqual([
            {
                name: "openai",
                status: "unknown",
                providerStatus: "active",
            },
            {
                name: "tokenrouter",
                status: "unknown",
                providerStatus: "active",
            },
        ])
    })

    test("rejects unauthorized management requests", async () => {
        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () =>
                new Response("Unauthorized", {
                    status: 401,
                })) as unknown as typeof globalThis.fetch,
        })

        await expect(client.listProviders()).rejects.toThrow(
            "HTTP 401",
        )
    })

    test("rejects malformed provider responses", async () => {
        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () =>
                Response.json({
                    providers: "invalid",
                })) as unknown as typeof globalThis.fetch,
        })

        await expect(client.listProviders()).rejects.toThrow(
            "Invalid Bifrost provider list response",
        )
    })

    test("rejects invalid provider records", async () => {
        const client = new BifrostManagementClient({
            ...options,
            fetchImpl: (async () =>
                Response.json({
                    providers: [{ name: 123 }],
                })) as unknown as typeof globalThis.fetch,
        })

        await expect(client.listProviders()).rejects.toThrow(
            "Invalid Bifrost provider record",
        )
    })

    test("rejects insecure remote management URLs", () => {
        expect(
            () =>
                new BifrostManagementClient({
                    ...options,
                    baseURL: "http://remote.example",
                }),
        ).toThrow()
    })

    test("rejects inference URLs as management URLs", () => {
        expect(
            () =>
                new BifrostManagementClient({
                    ...options,
                    baseURL: "http://localhost:8080/v1",
                }),
        ).toThrow()
    })
})