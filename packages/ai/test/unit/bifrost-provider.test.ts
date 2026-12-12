import { describe, expect, test } from "bun:test"
import { AI, AIError, Secret } from "../../src/index.ts"
import { bifrost } from "../../src/providers/bifrost.ts"
import { compileRequest } from "../../src/testing.ts"
import { compileRequestInternal } from "../../src/core/request.ts"

const baseURL = "http://localhost:8080/v1"
const modelId = "tokenrouter/deepseek/deepseek-v4.1-flash-1017-free"

describe("Bifrost provider", () => {
    test("uses the existing chat-completions protocol", () => {
        const model = bifrost({ baseURL }).model(modelId)

        expect(model.provider).toBe("bifrost")
        expect(model.api.name).toBe("chat-completions")
        expect(model.id).toBe(modelId)
    })

    test("requires an explicit gateway baseURL", () => {
        const model = bifrost({ apiKey: false }).model(modelId)

        expect(() =>
            compileRequest({ model, prompt: "Hello" }),
        ).toThrow(AIError)
    })

    test("redacts virtual keys during request inspection", () => {
        const model = bifrost({
            baseURL,
            apiKey: Secret.make("test-virtual-key"),
        }).model(modelId)

        const compiled = compileRequest({
            model,
            prompt: "Hello",
        })

        expect(compiled.headers["x-bf-vk"]).toBe("<redacted>")
        expect(compiled.headers.authorization).toBeUndefined()
        expect(JSON.stringify(model)).not.toContain("test-virtual-key")
    })

    test("resolves virtual keys lazily from the environment", () => {
        const previous = process.env.BIFROST_VIRTUAL_KEY

        try {
            const model = bifrost({ baseURL }).model(modelId)

            process.env.BIFROST_VIRTUAL_KEY = "test-env-key"

            const compiled = compileRequestInternal(
                { model, prompt: "Hello" },
                { redactSecrets: false },
            )

            expect(compiled.headers["x-bf-vk"]).toBe("test-env-key")
            expect(compiled.headers.authorization).toBeUndefined()
        } finally {
            if (previous === undefined) {
                delete process.env.BIFROST_VIRTUAL_KEY
            } else {
                process.env.BIFROST_VIRTUAL_KEY = previous
            }
        }
    })

    test("supports explicitly disabling authentication", () => {
        const model = bifrost({
            baseURL,
            apiKey: false,
        }).model(modelId)

        const compiled = compileRequestInternal(
            { model, prompt: "Hello" },
            { redactSecrets: false },
        )

        expect(compiled.headers["x-bf-vk"]).toBeUndefined()
        expect(compiled.headers.authorization).toBeUndefined()
    })

    test("sends the correct gateway URL, header and model ID", async () => {
        const client = AI.make({
            fetch: (async (
                input: string | Request | URL,
                init?: RequestInit,
            ) => {
                const request =
                    input instanceof Request
                        ? input
                        : new Request(String(input), init)

                expect(request.url).toBe(
                    "http://localhost:8080/v1/chat/completions",
                )

                expect(request.headers.get("x-bf-vk")).toBe(
                    "test-virtual-key",
                )

                expect(request.headers.get("authorization")).toBeNull()

                expect(await request.json()).toMatchObject({
                    model: modelId,
                    stream: true,
                })

                const chunk = {
                    choices: [
                        {
                            index: 0,
                            delta: { content: "BIFROST_OK" },
                            finish_reason: "stop",
                        },
                    ],
                }

                return new Response(
                    `data: ${JSON.stringify(chunk)}\n\ndata: [DONE]\n\n`,
                    {
                        status: 200,
                        headers: {
                            "content-type": "text/event-stream",
                        },
                    },
                )
            }) as unknown as typeof globalThis.fetch,
        })

        try {
            const model = bifrost({
                baseURL,
                apiKey: "test-virtual-key",
            }).model(modelId)

            const result = await client.text({
                model,
                prompt: "Hello",
            })

            expect(result).toBe("BIFROST_OK")
        } finally {
            await client.dispose()
        }
    })
})