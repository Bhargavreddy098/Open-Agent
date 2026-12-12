import { describe, expect, test } from "bun:test"
import { Schema } from "effect"
import { AI, tool, type StreamEvent } from "../../src/index.ts"
import { openaiCompatible } from "../../src/providers.ts"

const virtualKey = process.env.BIFROST_VIRTUAL_KEY

describe("Bifrost Tool Calling Integration", () => {
    test.skipIf(!virtualKey)(
        "executes a local tool and returns its result through Bifrost",
        async () => {
            const client = AI.make()

            let executionCount = 0
            const receivedArguments: string[] = []
            const events: StreamEvent[] = []

            const verifyTool = tool({
                name: "verify_connection",

                description: "Returns a connection verification code",

                input: Schema.Struct({
                    service: Schema.String,
                }),

                execute: ({ service }) => {
                    executionCount += 1
                    receivedArguments.push(service)

                    console.log("Tool executed:", service)

                    return "TOOL_RESULT_7319"
                },
            })

            try {
                const model = openaiCompatible({
                    baseURL: "http://localhost:8080/v1",
                    apiKey: false,
                    headers: {
                        "x-bf-vk": virtualKey!,
                    },
                }).model(
                    "tokenrouter/deepseek/deepseek-v4.1-flash-1017-free",
                    {
                        api: "chat-completions",
                    },
                )

                const collected = await client.collect(
                    (async function* () {
                        for await (const event of client.loop({
                            model,

                            prompt:
                                'Call verify_connection with service "openagent". Then return the verification code from the tool result.',

                            tools: [verifyTool],

                            toolChoice: {
                                type: "tool",
                                name: "verify_connection",
                            },

                            until: ({ steps }) => steps.length >= 3,
                        })) {
                            events.push(event)
                            console.log("Event:", event.type)
                            yield event
                        }
                    })(),
                )

                const finalText = collected.message.content
                    .filter((part) => part.type === "text")
                    .map((part) => part.text)
                    .join("")

                console.log("Execution count:", executionCount)
                console.log("Arguments:", receivedArguments)
                console.log("Final response:", finalText)
                console.log("Finish reason:", collected.finish.reason)

                expect(executionCount).toBe(1)

                expect(receivedArguments).toEqual(["openagent"])

                expect(
                    events.some((event) => event.type === "tool-result"),
                ).toBe(true)

                expect(finalText).toContain("TOOL_RESULT_7319")

                expect(collected.finish.reason).toBe("stop")
            } finally {
                await client.dispose()
            }
        },
        120_000,
    )
})