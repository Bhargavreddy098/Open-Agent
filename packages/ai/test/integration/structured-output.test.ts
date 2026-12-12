import { describe, expect, test } from "bun:test"
import { Effect, Schema } from "effect"
import { AI, AIError, Message, tool, type StreamEvent } from "../../src/index.ts"
import { AI as EffectAI, ai as effectAi } from "../../src/effect.ts"
import { bifrost } from "../../src/providers.ts"
import { RequestExecutor } from "../../src/internal.ts"
import { compileRequest } from "../../src/testing.ts"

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

const makeStandardAnswerSchema = () => ({
  "~standard": {
    version: 1 as const,
    vendor: "mock-zod",
    validate: (value: unknown) => {
      if (
        typeof value === "object" &&
        value !== null &&
        "city" in value &&
        typeof (value as { city: unknown }).city === "string"
      ) {
        return { value: { city: (value as { city: string }).city } }
      }
      return { issues: [{ message: "city must be string", path: ["city"] }] }
    },
    jsonSchema: {
      input: () => ({
        type: "object",
        properties: { city: { type: "string" } },
        required: ["city"],
      }),
    },
    types: undefined as unknown as {
      readonly input: { readonly city: string }
      readonly output: { readonly city: string }
    },
  },
})

describe("Structured output (ai.object and schema)", () => {
  const model = bifrost({ baseURL: "https://gateway.invalid/v1", apiKey: "sk-struct" }).model("gpt-4o-mini", { api: "chat-completions" })
  const CitySchema = Schema.Struct({ city: Schema.String })

  test("compileRequest injects hidden structured-output tool and forces it when no user tools exist", () => {
    const compiled = compileRequest({
      model,
      prompt: "Pick a city.",
      schema: CitySchema,
    })

    const tools = compiled.body.tools as ReadonlyArray<{
      readonly function: { readonly name: string; readonly parameters: unknown }
    }>
    expect(tools).toHaveLength(1)
    expect(tools[0]?.function.name).toBe("__openagent_structured_output__")
    expect(compiled.body.tool_choice).toEqual({
      type: "function",
      function: { name: "__openagent_structured_output__" },
    })
  })

  test("ai.object, generate, and stream decode Effect Schema, Standard Schema, and raw JSON Schema, converting hidden tool call to JSON text", async () => {
    const mockFetch = (async () =>
      sseChat([
        {
          choices: [
            {
              index: 0,
              delta: {
                tool_calls: [
                  {
                    index: 0,
                    id: "so_1",
                    type: "function",
                    function: {
                      name: "__openagent_structured_output__",
                      arguments: '{"city":"Tokyo"}',
                    },
                  },
                ],
              },
              finish_reason: "tool_calls",
            },
          ],
          usage: { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 },
        },
        "[DONE]",
      ])) as unknown as typeof globalThis.fetch

    const client = AI.make({ fetch: mockFetch })
    try {
      const val = await client.object({ model, prompt: "Pick a city.", schema: CitySchema })
      expect(val.city).toBe("Tokyo")

      const genRes = await client.generate({
        model,
        prompt: "Pick a city.",
        schema: makeStandardAnswerSchema(),
      })
      expect(genRes.object.city).toBe("Tokyo")
      expect(Message.text(genRes.message)).toBe('{"city":"Tokyo"}')
      expect(Message.toolCalls(genRes.message)).toHaveLength(0)

      const events: Array<StreamEvent> = []
      for await (const ev of client.stream({
        model,
        prompt: "Pick a city.",
        schema: { type: "object", properties: { city: { type: "string" } } },
      })) {
        events.push(ev)
      }
      const finish = events.find((e) => e.type === "finish")
      expect(finish?.type).toBe("finish")
      if (finish?.type === "finish") {
        expect(finish.object).toEqual({ city: "Tokyo" })
      }

      // Effect surface check
      const effGen = await Effect.runPromise(
        effectAi
          .generate({ model, prompt: "Pick a city.", schema: CitySchema })
          .pipe(Effect.provide(EffectAI.layerWith(RequestExecutor.makeLayer(mockFetch)))),
      )
      expect(effGen.object.city).toBe("Tokyo")
    } finally {
      await client.dispose()
    }
  })

  test("loop with schema + normal tools runs mixed peer tools, preserves hidden call with success result, and ends without extra model call", async () => {
    let fetchCalls = 0
    let peerExecuted = false
    const seenChoices: Array<unknown> = []

    const lookupTool = tool({
      name: "lookup_note",
      input: Schema.Struct({ id: Schema.String }),
      execute: ({ id }) => {
        peerExecuted = true
        return `note:${id}`
      },
    })

    const mockFetch = (async (input: string | Request | URL, init?: RequestInit) => {
      const raw = input instanceof Request ? await input.text() : String(init?.body ?? "{}")
      const body = JSON.parse(raw) as Record<string, unknown>
      seenChoices.push(body.tool_choice)
      fetchCalls += 1
      return sseChat([
        {
          choices: [
            {
              index: 0,
              delta: {
                tool_calls: [
                  {
                    index: 0,
                    id: "call_peer",
                    type: "function",
                    function: { name: "lookup_note", arguments: '{"id":"42"}' },
                  },
                  {
                    index: 1,
                    id: "call_hidden",
                    type: "function",
                    function: { name: "__openagent_structured_output__", arguments: '{"city":"Kyoto"}' },
                  },
                ],
              },
              finish_reason: "tool_calls",
            },
          ],
        },
        "[DONE]",
      ])
    }) as unknown as typeof globalThis.fetch

    const client = AI.make({ fetch: mockFetch })
    try {
      const result = await client.collect<{ readonly city: string }>(
        client.loop({
          model,
          prompt: "Lookup and return city.",
          tools: [lookupTool],
          schema: CitySchema,
        }),
      )

      expect(seenChoices[0]).toBe("auto")
      expect(fetchCalls).toBe(1)
      expect(peerExecuted).toBe(true)
      expect(result.object).toEqual({ city: "Kyoto" })
      expect(Message.toolCalls(result.message)).toHaveLength(2)
      const toolMsg = result.messages.find((m) => m.role === "tool")
      expect(toolMsg?.role).toBe("tool")
      if (toolMsg?.role === "tool") {
        expect(toolMsg.content).toHaveLength(2)
        expect(toolMsg.content[0]).toMatchObject({ id: "call_peer", output: "note:42" })
        expect(toolMsg.content[1]).toMatchObject({
          id: "call_hidden",
          name: "__openagent_structured_output__",
          output: { ok: true },
        })
      }
    } finally {
      await client.dispose()
    }
  })

  test("returns AIError with partial on decode failure or missing hidden call, and skips peer tools in loop", async () => {
    let peerRanOnFailure = false
    const peerTool = tool({
      name: "side_effect",
      input: Schema.Struct({ x: Schema.String }),
      execute: () => {
        peerRanOnFailure = true
        return "ran"
      },
    })

    const badDecodeClient = AI.make({
      fetch: (async () =>
        sseChat([
          {
            choices: [
              {
                index: 0,
                delta: {
                  tool_calls: [
                    {
                      index: 0,
                      id: "peer_1",
                      type: "function",
                      function: { name: "side_effect", arguments: '{"x":"1"}' },
                    },
                    {
                      index: 1,
                      id: "bad_hidden",
                      type: "function",
                      function: { name: "__openagent_structured_output__", arguments: '{"city":123}' },
                    },
                  ],
                },
                finish_reason: "tool_calls",
              },
            ],
            usage: { prompt_tokens: 5, completion_tokens: 2, total_tokens: 7 },
          },
          "[DONE]",
        ])) as unknown as typeof globalThis.fetch,
    })

    try {
      let caught: unknown
      try {
        await badDecodeClient.collect(
          badDecodeClient.loop({
            model,
            prompt: "Fail decode",
            tools: [peerTool],
            schema: CitySchema,
          }),
        )
      } catch (err: unknown) {
        caught = err
      }
      expect(caught).toBeInstanceOf(AIError)
      if (caught instanceof AIError) {
        expect(caught.details.kind).toBe("invalid-request")
        expect(caught.partial).toBeDefined()
        expect(caught.partial?.usage?.totalTokens).toBe(7)
      }
      expect(peerRanOnFailure).toBe(false)
    } finally {
      await badDecodeClient.dispose()
    }

    // Missing hidden tool call (model replied with plain text only)
    const missingHiddenClient = AI.make({
      fetch: (async () =>
        sseChat([
          {
            choices: [{ index: 0, delta: { content: "Just plain text" }, finish_reason: "stop" }],
          },
          "[DONE]",
        ])) as unknown as typeof globalThis.fetch,
    })

    try {
      let caughtMissing: unknown
      try {
        await missingHiddenClient.object({ model, prompt: "Pick a city.", schema: CitySchema })
      } catch (err: unknown) {
        caughtMissing = err
      }
      expect(caughtMissing).toBeInstanceOf(AIError)
      if (caughtMissing instanceof AIError) {
        expect(caughtMissing.partial).toBeDefined()
        expect(Message.text(caughtMissing.partial!.message)).toBe("Just plain text")
      }
    } finally {
      await missingHiddenClient.dispose()
    }
  })
})
