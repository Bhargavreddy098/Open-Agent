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

    const resolveCredential = async (id: string, model: string) => {
        if (id !== "mine" || model !== "deepseek/model-a") throw new Error()
        return { providerId: "tokenrouter", apiKey: Secret.make("scoped") }
    }
    const options = { env, resolveCredential }
    const target = { connectionId: "mine", model: "deepseek/model-a" }

    test("routes nested IDs with the scoped credential", async () => {
        const model = await resolveSidecarModel(target, options)
        expect(model.provider).toBe("bifrost")
        expect(model.id).toBe("tokenrouter/deepseek/model-a")
        expect(model.baseURL).toBe(env.BIFROST_BASE_URL)
        expect(Secret.isSecret(model.apiKey) && Secret.value(model.apiKey)).toBe("scoped")
        const compiled = compileRequest({ model, prompt: "hello" })
        expect(compiled.headers["x-bf-vk"]).toBe("<redacted>")
        expect(compiled.headers.authorization).toBeUndefined()
    })

    test("never falls back to a global credential", async () => {
        for (const input of [{}, { model: "example" }, { ...target, connectionId: "other" },
            { ...target, model: "other" }, { ...target, baseURL: "https://untrusted.example" },
            { ...target, provider: "bifrost" }, { ...target, provider: "openai" }]) {
            await expect(resolveSidecarModel(input, options)).rejects.toThrow()
        }
        await expect(resolveSidecarModel(target, { env })).rejects.toThrow()
        await expect(resolveSidecarModel(target, { resolveCredential, env: {} })).rejects.toThrow()
    })
})
