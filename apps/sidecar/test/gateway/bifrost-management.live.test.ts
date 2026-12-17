import { describe, expect, test } from "bun:test"
import { Secret } from "@openagent/ai"
import { BifrostManagementClient } from "../../src/gateway/bifrost/index.ts"

const runLiveTests =
    process.env.BIFROST_RUN_LIVE_MANAGEMENT_TESTS === "1"

describe("Bifrost Live Management Integration", () => {
    test.skipIf(!runLiveTests)(
        "fetches configured providers from the running Bifrost gateway",
        async () => {
            const username = process.env.BIFROST_MANAGEMENT_USERNAME
            const password = process.env.BIFROST_MANAGEMENT_PASSWORD
            const baseURL = process.env.BIFROST_MANAGEMENT_URL

            if (!username || !password || !baseURL) {
                throw new Error(
                    "Missing Bifrost management configuration",
                )
            }

            const client = new BifrostManagementClient({
                baseURL,
                username,
                password: Secret.make(password),
            })

            const providers = await client.listProviders()

            console.log("Management API connected successfully")
            console.log("Total configured providers:", providers.length)

            console.table(
                providers.map((provider) => ({
                    name: provider.name,
                    status: provider.status,
                    providerStatus: provider.providerStatus,
                })),
            )

            expect(Array.isArray(providers)).toBe(true)

            expect(providers.length).toBeGreaterThan(0)

            for (const provider of providers) {
                expect(provider.name.length).toBeGreaterThan(0)
                expect(typeof provider.status).toBe("string")
                expect(typeof provider.providerStatus).toBe("string")
            }

            const names = providers.map((provider) => provider.name)

            expect(new Set(names).size).toBe(names.length)
        },
        30_000,
    )
})