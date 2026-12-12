import { describe, expect, test } from "bun:test"
import { Effect, Schema, Stream } from "effect"
import { AI, ai, tool, type StreamEvent } from "../../src/index.ts"
import { ai as effectAi, tool as effectTool } from "../../src/effect.ts"
import { bifrost } from "../../src/providers.ts"
import { TestLLM } from "../../src/testing.ts"

const sseChat = (frames: ReadonlyArray<unknown | "[DONE]">): Response => {
  const encoder = new TextEncoder()
  const stream = new ReadableStream<Uint8Array>({
    start(controller): void {
      for (const frame of frames) {
        const data = frame === "[DONE]" ? "[DONE]" : JSON.stringify(frame)
        controller.enqueue(encoder.encode(`data: ${data}\n\n`))
      }
      controller.close()
    },
  })
  return new Response(stream, {
    status: 200,
    headers: { "content-type": "text/event-stream" },
  })
}

describe("ai.loop and ai.collect across Promise and Effect surfaces", () => {
  const chatModel = bifrost({ baseURL: "https://gateway.invalid/v1", apiKey: "sk-loop" }).model("gpt-4o-mini", { api: "chat-completions" })

  test("executes multi-step loop concurrently in declaration order, scopes forced toolChoice to step 1, and collects usage/messages", async () => {
    const requestBodies: Array<Record<string, unknown>> = []
    let turn = 0
    const activeConcurrency = { current: 0, maxSeen: 0 }

    const mockFetch = (async (input: string | Request | URL, init?: RequestInit) => {
      const rawBody = input instanceof Request ? await input.text() : String(init?.body ?? "{}")
      const body = JSON.parse(rawBody) as Record<string, unknown>
      requestBodies.push(body)
      turn += 1
      if (turn === 1) {
        return sseChat([
          {
            choices: [
              {
                index: 0,
                delta: {
                  tool_calls: [
                    { index: 0, id: "tc_1", type: "function", function: { name: "slow_a", arguments: '{"v":"A"}' } },
                    { index: 1, id: "tc_2", type: "function", function: { name: "fast_b", arguments: '{"v":"B"}' } },
                  ],
                },
                finish_reason: "tool_calls",
              },
            ],
            usage: { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 },
          },
          "[DONE]",
        ])
      }
      return sseChat([
        {
          choices: [{ index: 0, delta: { content: "All done: A+B" }, finish_reason: "stop" }],
          usage: { prompt_tokens: 20, completion_tokens: 6, total_tokens: 26 },
        },
        "[DONE]",
      ])
    }) as unknown as typeof globalThis.fetch

    const slowA = tool({
      name: "slow_a",
      input: Schema.Struct({ v: Schema.String }),
      execute: async ({ v }) => {
        activeConcurrency.current += 1
        activeConcurrency.maxSeen = Math.max(activeConcurrency.maxSeen, activeConcurrency.current)
        await new Promise((r) => setTimeout(r, 25))
        activeConcurrency.current -= 1
        return `res-${v}`
      },
    })

    const fastB = tool({
      name: "fast_b",
      input: Schema.Struct({ v: Schema.String }),
      execute: async ({ v }) => {
        activeConcurrency.current += 1
        activeConcurrency.maxSeen = Math.max(activeConcurrency.maxSeen, activeConcurrency.current)
        await new Promise((r) => setTimeout(r, 5))
        activeConcurrency.current -= 1
        return `res-${v}`
      },
    })

    const client = AI.make({ fetch: mockFetch })
    try {
      const events: Array<StreamEvent> = []
      const collected = await client.collect(
        (async function* () {
          for await (const ev of client.loop({
            model: chatModel,
            prompt: "Run both tools",
            tools: [slowA, fastB],
            toolChoice: { type: "tool", name: "slow_a" },
          })) {
            events.push(ev)
            yield ev
          }
        })(),
      )

      // Forced toolChoice only on step 1; step 2 uses "auto"
      expect(requestBodies[0]?.tool_choice).toEqual({ type: "function", function: { name: "slow_a" } })
      expect(requestBodies[1]?.tool_choice).toBe("auto")

      // Tools executed concurrently
      expect(activeConcurrency.maxSeen).toBe(2)

      // tool-result events and Message.tool parts stay in original declaration order [tc_1, tc_2]
      const resultEvents = events.filter((e) => e.type === "tool-result")
      expect(resultEvents.map((e) => (e.type === "tool-result" ? e.id : ""))).toEqual(["tc_1", "tc_2"])

      // step-start / step-finish lifecycle
      expect(events.filter((e) => e.type === "step-start")).toHaveLength(2)
      expect(events.filter((e) => e.type === "step-finish")).toHaveLength(2)

      expect(collected.steps).toHaveLength(2)
      expect(collected.finish.reason).toBe("stop")
      expect(collected.usage?.inputTokens).toBe(30)
      expect(collected.usage?.outputTokens).toBe(11)
      expect(collected.usage?.totalTokens).toBe(41)
      // Step 1 assistant + tool message + Step 2 assistant
      expect(collected.messages).toHaveLength(3)
    } finally {
      await client.dispose()
    }
  })

  test("feeds invalid JSON tool arguments and thrown tool errors back to the model for recovery", async () => {
    let step = 0
    const seenMessages: Array<unknown> = []

    const mockFetch = (async (input: string | Request | URL, init?: RequestInit) => {
      const rawBody = input instanceof Request ? await input.text() : String(init?.body ?? "{}")
      const body = JSON.parse(rawBody) as Record<string, unknown>
      seenMessages.push(body.messages)
      step += 1
      if (step === 1) {
        return sseChat([
          {
            choices: [
              {
                index: 0,
                delta: {
                  tool_calls: [
                    { index: 0, id: "bad_json", type: "function", function: { name: "echo_val", arguments: "{broken" } },
                    { index: 1, id: "boom_call", type: "function", function: { name: "fail_once", arguments: '{"ok":true}' } },
                  ],
                },
                finish_reason: "tool_calls",
              },
            ],
          },
          "[DONE]",
        ])
      }
      return sseChat([
        {
          choices: [{ index: 0, delta: { content: "Recovered cleanly" }, finish_reason: "stop" }],
        },
        "[DONE]",
      ])
    }) as unknown as typeof globalThis.fetch

    const echoVal = tool({
      name: "echo_val",
      input: Schema.Struct({ ok: Schema.Boolean }),
      execute: ({ ok }) => ok,
    })
    const failOnce = tool({
      name: "fail_once",
      input: Schema.Struct({ ok: Schema.Boolean }),
      execute: () => {
        throw new Error("boom inside tool")
      },
    })

    const client = AI.make({ fetch: mockFetch })
    try {
      const collected = await client.collect(
        client.loop({
          model: chatModel,
          prompt: "Try tools",
          tools: [echoVal, failOnce],
        }),
      )
      expect(collected.steps).toHaveLength(2)
      expect(collected.message.content[0]).toEqual({ type: "text", text: "Recovered cleanly" })
      const step2Messages = seenMessages[1] as ReadonlyArray<Record<string, unknown>>
      const toolMsgs = step2Messages.filter((m) => m.role === "tool")
      expect(toolMsgs).toHaveLength(2)
      expect(String(toolMsgs[0]?.content)).toContain("Invalid JSON")
      expect(String(toolMsgs[1]?.content)).toContain("boom inside tool")
    } finally {
      await client.dispose()
    }
  })

  test("stops early on length finish or until predicate without executing step tools, and propagates AbortSignal", async () => {
    let executedOnLength = false
    let executedOnUntil = false
    let abortedInsideTool = false

    const program = Effect.gen(function* () {
      const testLlm = yield* TestLLM.Test
      const tLength = effectTool({
        name: "never_run_length",
        input: Schema.Struct({ x: Schema.String }),
        execute: () => {
          executedOnLength = true
          return Effect.succeed("should not run")
        },
      })

      yield* testLlm.push(
        TestLLM.complete(
          { reason: "length" },
          TestLLM.toolCall("c1", "never_run_length", { x: "1" }),
        ),
      )

      const lengthRes = yield* effectAi.collect(
        effectAi.loop({
          model: chatModel,
          prompt: "length stop",
          tools: [tLength],
        }),
      )
      expect(executedOnLength).toBe(false)
      expect(lengthRes.finish.reason).toBe("length")

      const tUntil = effectTool({
        name: "stop_before_run",
        input: Schema.Struct({ x: Schema.String }),
        execute: () => {
          executedOnUntil = true
          return Effect.succeed("should not run")
        },
      })

      yield* testLlm.push(
        TestLLM.toolCalls(TestLLM.toolCall("c2", "stop_before_run", { x: "2" })),
      )
      const untilRes = yield* effectAi.collect(
        effectAi.loop({
          model: chatModel,
          prompt: "until stop",
          tools: [tUntil],
          until: ({ steps }) => steps.length >= 1,
        }),
      )
      expect(executedOnUntil).toBe(false)
      expect(untilRes.steps).toHaveLength(1)
    }).pipe(Effect.provide(TestLLM.testLayer()))

    await Effect.runPromise(program)

    // Verify AbortSignal propagation on Promise surface
    const controller = new AbortController()
    const abortableTool = tool({
      name: "wait_forever",
      input: Schema.Struct({}),
      execute: (_args, { signal }) =>
        new Promise<string>((_resolve, reject) => {
          signal.addEventListener("abort", () => {
            abortedInsideTool = true
            reject(new Error("aborted"))
          })
          controller.abort()
        }),
    })

    const client = AI.make({
      fetch: (async () =>
        sseChat([
          {
            choices: [
              {
                index: 0,
                delta: {
                  tool_calls: [
                    { index: 0, id: "ab_1", type: "function", function: { name: "wait_forever", arguments: "{}" } },
                  ],
                },
                finish_reason: "tool_calls",
              },
            ],
          },
          "[DONE]",
        ])) as unknown as typeof globalThis.fetch,
    })

    try {
      await expect(
        client.collect(
          client.loop(
            { model: chatModel, prompt: "abort", tools: [abortableTool] },
            { signal: controller.signal },
          ),
        ),
      ).rejects.toBeDefined()
      expect(abortedInsideTool).toBe(true)
    } finally {
      await client.dispose()
      void Stream
    }
  })
})
