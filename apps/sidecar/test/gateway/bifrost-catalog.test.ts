import { describe, expect, test } from "bun:test"
import {
    buildProviderCatalog,
    listProviderCatalog,
    KNOWN_PROVIDERS,
} from "../../src/gateway/bifrost/index.ts"

describe("Bifrost Provider Catalog", () => {
    test("includes all known providers", () => {
        const catalog = buildProviderCatalog([])

        expect(catalog.length).toBe(
            KNOWN_PROVIDERS.length,
        )

        expect(catalog.length).toBe(41)
    })

    test("includes providers that are not yet configured", () => {
        const catalog = buildProviderCatalog([])

        expect(
            catalog.find((provider) => provider.id === "openai"),
        ).toMatchObject({
            id: "openai",
            displayName: "OpenAI",
            configured: false,
            source: "builtin",
            status: null,
            providerStatus: null,
        })
    })

    test("merges live provider configuration", () => {
        const catalog = buildProviderCatalog([
            {
                name: "openai",
                status: "unknown",
                providerStatus: "active",
            },
        ])

        expect(
            catalog.find((provider) => provider.id === "openai"),
        ).toMatchObject({
            configured: true,
            source: "builtin",
            status: "unknown",
            providerStatus: "active",
        })
    })

    test("includes dynamically configured custom providers", () => {
        const catalog = buildProviderCatalog([
            {
                name: "tokenrouter",
                status: "unknown",
                providerStatus: "active",
            },
        ])

        expect(
            catalog.find((provider) => provider.id === "tokenrouter"),
        ).toMatchObject({
            id: "tokenrouter",
            displayName: "tokenrouter",
            source: "gateway-only",
            configured: true,
        })
    })

    test("does not duplicate configured built-in providers", () => {
        const catalog = buildProviderCatalog([
            {
                name: "openai",
                status: "unknown",
                providerStatus: "active",
            },
        ])

        expect(
            catalog.filter((provider) => provider.id === "openai"),
        ).toHaveLength(1)
    })

    test("fetches configured providers dynamically", async () => {
        const client = {
            listProviders: async () => [
                {
                    name: "custom-example",
                    status: "unknown",
                    providerStatus: "active",
                },
            ],
        }

        const catalog = await listProviderCatalog(client)

        expect(
            catalog.find(
                (provider) => provider.id === "custom-example",
            ),
        ).toMatchObject({
            configured: true,
            source: "gateway-only",
        })
    })

    test("does not hide management API failures", async () => {
        const client = {
            listProviders: async () => {
                throw new Error("Management API unavailable")
            },
        }

        await expect(
            listProviderCatalog(client),
        ).rejects.toThrow("Management API unavailable")
    })
})