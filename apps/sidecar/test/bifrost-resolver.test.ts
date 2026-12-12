import { describe, expect, test } from "bun:test"
import { Secret } from "@openagent/ai"
import { compileRequest } from "@openagent/ai/testing"
import {
    resolveSidecarModel,
    isSupportedProvider,
} from "../src/model-resolver.ts"

const env = {
    BIFROST_BASE_URL: "http://localhost:8080/v1",
    BIFROST_VIRTUAL_KEY: "test-virtual-key",
}

describe("Sidecar Bifrost model resolution", () => {
    test("recognizes Bifrost as a supported provider", () => {
        expect(isSupportedProvider("bifrost")).toBe(true)
    })

    test("resolves a gateway model using trusted configuration", async () => {
        const model = await resolveSidecarModel(
            {
                provider: "bifrost",
                model: "custom-provider/example-model",
            },
            { env },
        )

        expect(model.provider).toBe("bifrost")
        expect(model.id).toBe("custom-provider/example-model")
        expect(model.api.name).toBe("chat-completions")
        expect(model.baseURL).toBe(env.BIFROST_BASE_URL)
        expect(Secret.isSecret(model.apiKey)).toBe(true)

        const compiled = compileRequest({
            model,
            prompt: "Hello",
        })

        expect(compiled.headers["x-bf-vk"]).toBe("<redacted>")
        expect(compiled.headers.authorization).toBeUndefined()
    })

    test("supports dynamic model selection", async () => {
        const modelIds = [
            "openai/example-model",
            "anthropic/example-model",
            "gemini/example-model",
            "custom-provider/example-model",
        ]

        for (const modelId of modelIds) {
            const model = await resolveSidecarModel(
                {
                    provider: "bifrost",
                    model: modelId,
                },
                { env },
            )

            expect(model.id).toBe(modelId)
        }
    })

    test("rejects request-level gateway URL overrides", async () => {
        await expect(
            resolveSidecarModel(
                {
                    provider: "bifrost",
                    model: "custom/example-model",
                    baseURL: "https://untrusted.example/v1",
                },
                { env },
            ),
        ).rejects.toMatchObject({
            status: 400,
            code: "INVALID_REQUEST",
        })
    })

    test("rejects missing virtual key", async () => {
        await expect(
            resolveSidecarModel(
                {
                    provider: "bifrost",
                    model: "custom/example-model",
                },
                {
                    env: {
                        BIFROST_BASE_URL: env.BIFROST_BASE_URL,
                    },
                },
            ),
        ).rejects.toMatchObject({
            status: 400,
            code: "MODEL_NOT_CONFIGURED",
        })
    })

    test("rejects missing gateway URL", async () => {
        await expect(
            resolveSidecarModel(
                {
                    provider: "bifrost",
                    model: "custom/example-model",
                },
                {
                    env: {
                        BIFROST_VIRTUAL_KEY: env.BIFROST_VIRTUAL_KEY,
                    },
                },
            ),
        ).rejects.toMatchObject({
            status: 400,
            code: "INVALID_REQUEST",
        })
    })

    test("rejects direct providers even with credentials and defaults", async () => {
        for (const provider of ["openai", "anthropic", "google", "openai-compatible", "anthropic-compatible", "plugin"]) {
            expect(isSupportedProvider(provider)).toBe(false)
            await expect(resolveSidecarModel({ provider, model: "test" }, {
                env: { ...env, OPENAI_API_KEY: "test" },
            })).rejects.toMatchObject({ code: "INVALID_REQUEST" })
        }
    })

    test("defaults to the gateway and refuses a missing virtual key", async () => {
        expect((await resolveSidecarModel({}, { env, defaultModelId: "custom/test" })).provider).toBe("bifrost")
        await expect(resolveSidecarModel({ model: "test" }, {
            env: { OPENAI_API_KEY: "test" },
        })).rejects.toMatchObject({ code: "MODEL_NOT_CONFIGURED" })
    })
})
