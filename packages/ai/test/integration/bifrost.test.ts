import { describe, expect, test } from "bun:test"
import { AI } from "../../src/index.ts"
import { bifrost } from "../../src/providers/bifrost.ts"

const virtualKey = process.env.BIFROST_VIRTUAL_KEY
const runLiveTests =
    process.env.BIFROST_RUN_LIVE_INFERENCE_TESTS === "1"
const liveModel = process.env.BIFROST_TEST_MODEL ?? "tokenrouter-api/deepseek/deepseek-v4.1-flash-1017-free"
describe("Bifrost Gateway integration", () => {
    test.skipIf(!runLiveTests)(
        "generates text through Bifrost using a custom provider",
        async () => {
            if (
                !virtualKey?.trim() ||
                !process.env.BIFROST_BASE_URL?.trim()
            ) {
                throw new Error(
                    "Missing Bifrost live inference configuration",
                )
            }

            const client = AI.make()

            try {
                const model = bifrost({
                    baseURL: process.env.BIFROST_BASE_URL!,
                }).model(
                    liveModel,
                )

                const response = await client.text({
                    model,
                    prompt: "Reply with exactly BIFROST_OK",
                })

                expect(response.trim()).toBe("BIFROST_OK")
            } finally {
                await client.dispose()
            }
        },
        60_000,
    )
})

describe("Bifrost stream compatibility", () => {
    test("collects final text without mixing reasoning content", async () => {
        const chunks = [
            {
                choices: [
                    {
                        index: 0,
                        delta: { role: "assistant" },
                        finish_reason: null,
                    },
                ],
            },
            {
                choices: [
                    {
                        index: 0,
                        delta: {
                            reasoning: "Test reasoning",
                            reasoning_content: "Test reasoning",
                            reasoning_details: [
                                {
                                    index: 0,
                                    type: "reasoning.text",
                                    text: "Test reasoning",
                                },
                            ],
                        },
                        finish_reason: null,
                    },
                ],
            },
            {
                choices: [
                    {
                        index: 0,
                        delta: { content: "B" },
                        finish_reason: null,
                    },
                ],
            },
            {
                choices: [
                    {
                        index: 0,
                        delta: { content: "IFROST_OK" },
                        finish_reason: null,
                    },
                ],
            },
            {
                choices: [
                    {
                        index: 0,
                        delta: {},
                        finish_reason: "stop",
                    },
                ],
                usage: {
                    prompt_tokens: 38,
                    completion_tokens: 22,
                    total_tokens: 60,
                },
            },
        ]

        const sse =
            chunks
                .map((chunk) => `data: ${JSON.stringify(chunk)}\n\n`)
                .join("") + "data: [DONE]\n\n"

        const client = AI.make({
            fetch: (async () => {
                return new Response(sse, {
                    status: 200,
                    headers: {
                        "content-type": "text/event-stream",
                    },
                })
            }) as unknown as typeof globalThis.fetch,
        })

        try {
            const model = bifrost({
                baseURL: "http://localhost:8080/v1",
                apiKey: false,
            }).model("test-model")

            const response = await client.text({
                model,
                prompt: "Test streaming",
            })

            expect(response).toBe("BIFROST_OK")
        } finally {
            await client.dispose()
        }
    })
})