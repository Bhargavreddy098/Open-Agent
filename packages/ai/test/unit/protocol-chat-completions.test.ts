import { describe, expect, test } from "bun:test"
import { AI, AIError, Message, Secret, type StreamEvent } from "../../src/index.ts"
import { ChatCompletions } from "../../src/apis.ts"
import { openai, openaiCompatible } from "../protocol-fixtures.ts"
import { compileRequest } from "../../src/testing.ts"

const sseResponse = (frames: ReadonlyArray<unknown | "[DONE]">, status = 200): Response => {
  const encoder = new TextEncoder()
  const stream = new ReadableStream<Uint8Array>({
    start(controller): void {
      for (const frame of frames) {
        const payload = frame === "[DONE]" ? "[DONE]" : JSON.stringify(frame)
        controller.enqueue(encoder.encode(`data: ${payload}\n\n`))
      }
      controller.close()
    },
  })
  return new Response(stream, {
    status,
    headers: { "content-type": "text/event-stream" },
  })
}

describe("ChatCompletions wire protocol", () => {
  const model = openai({ apiKey: "sk-test-chat" }).model("gpt-4o-mini", {
    api: "chat-completions",
  })

  test("compileRequest targets /chat/completions, redacts Secret, and applies 4-stage precedence", () => {
    expect(ChatCompletions.name).toBe("chat-completions")
    const compiled = compileRequest({
      model,
      system: "Be brief.",
      prompt: "Hi",
      maxTokens: 200,
      temperature: 0.2,
      affinity: "conv-1",
      native: { reasoningEffort: "low" },
      http: {
        headers: { "x-custom": "1" },
        body: { temperature: 0.9 },
      },
    })

    expect(compiled.url).toBe("https://openai.invalid/v1/chat/completions")
    expect(compiled.headers.authorization).toBe("Bearer <redacted>")
    expect(compiled.headers["x-custom"]).toBe("1")
    expect(compiled.body.model).toBe("gpt-4o-mini")
    expect(compiled.body.stream).toBe(true)
    expect(compiled.body.stream_options).toEqual({ include_usage: true })
    expect(compiled.body.max_tokens).toBe(200)
    expect(compiled.body.temperature).toBe(0.9)
    expect(compiled.body.prompt_cache_key).toBe("conv-1")
    expect(compiled.body.reasoning_effort).toBe("low")
    expect(Secret.make("sk-test-chat").toString()).toBe("<redacted>")
  })

  test("rejects unsupported topK prior to network I/O", () => {
    expect(() =>
      compileRequest({
        model,
        prompt: "Hi",
        topK: 10,
      }),
    ).toThrow(AIError)
  })

  test("streams text, reasoning, tool calls, usage, finish, and includeRaw frames in order", async () => {
    const mockFetch = (async () =>
      sseResponse([
        {
          id: "chatcmpl-1",
          choices: [{ index: 0, delta: { reasoning_content: "Think..." }, finish_reason: null }],
        },
        {
          id: "chatcmpl-1",
          choices: [{ index: 0, delta: { content: "Hello " }, finish_reason: null }],
        },
        {
          id: "chatcmpl-1",
          choices: [
            {
              index: 0,
              delta: {
                content: "world",
                tool_calls: [
                  {
                    index: 0,
                    id: "call_1",
                    type: "function",
                    function: { name: "lookup", arguments: '{"city":' },
                  },
                ],
              },
              finish_reason: null,
            },
          ],
        },
        {
          id: "chatcmpl-1",
          choices: [
            {
              index: 0,
              delta: {
                tool_calls: [{ index: 0, function: { arguments: '"NYC"}' } }],
              },
              finish_reason: "tool_calls",
            },
          ],
        },
        {
          id: "chatcmpl-1",
          choices: [],
          usage: {
            prompt_tokens: 15,
            completion_tokens: 9,
            total_tokens: 24,
            completion_tokens_details: { reasoning_tokens: 4 },
          },
        },
        "[DONE]",
      ])) as unknown as typeof globalThis.fetch

    const client = AI.make({ fetch: mockFetch })
    try {
      const events: Array<StreamEvent> = []
      for await (const ev of client.stream({ model, prompt: "Hi", includeRaw: true })) {
        events.push(ev)
      }

      expect(events[0]?.type).toBe("raw")
      expect(events.some((e) => e.type === "reasoning-delta" && e.text === "Think...")).toBe(true)
      expect(events.filter((e) => e.type === "text-delta").map((e) => (e.type === "text-delta" ? e.text : "")).join("")).toBe("Hello world")

      const tc = events.find((e) => e.type === "tool-call")
      expect(tc).toEqual({
        type: "tool-call",
        id: "call_1",
        name: "lookup",
        input: { city: "NYC" },
      })

      const finish = events.find((e) => e.type === "finish")
      expect(finish?.type).toBe("finish")
      if (finish?.type === "finish") {
        expect(finish.finish.reason).toBe("tool-calls")
        expect(finish.usage?.inputTokens).toBe(15)
        expect(finish.usage?.outputTokens).toBe(9)
        expect(finish.usage?.totalTokens).toBe(24)
        expect(finish.usage?.reasoningTokens).toBe(4)
        expect(Message.toolCalls(finish.message!)).toHaveLength(1)
      }

      // Without includeRaw: zero raw events
      const noRawEvents: Array<StreamEvent> = []
      for await (const ev of client.stream({ model, prompt: "Hi" })) {
        noRawEvents.push(ev)
      }
      expect(noRawEvents.some((e) => e.type === "raw")).toBe(false)
    } finally {
      await client.dispose()
    }
  })

  test("maps HTTP and mid-stream errors to normalized AIError", async () => {
    const client429 = AI.make({
      fetch: (async () =>
        new Response(
          JSON.stringify({ error: { message: "Rate limit exceeded", code: "rate_limit_exceeded" } }),
          { status: 429, headers: { "retry-after": "2", "content-type": "application/json" } },
        )) as unknown as typeof globalThis.fetch,
    })
    try {
      await expect(client429.generate({ model, prompt: "Hi" })).rejects.toMatchObject({
        details: { kind: "rate-limit", status: 429, code: "rate_limit_exceeded", retryAfterMs: 2000 },
        isRetryable: true,
      })
    } finally {
      await client429.dispose()
    }

    const clientMidStream = AI.make({
      fetch: (async () =>
        sseResponse([
          { error: { message: "Context length exceeded", code: "context_length_exceeded" } },
        ])) as unknown as typeof globalThis.fetch,
    })
    try {
      await expect(clientMidStream.generate({ model, prompt: "Hi" })).rejects.toMatchObject({
        details: { kind: "context-overflow", code: "context_length_exceeded" },
        isRetryable: false,
      })
    } finally {
      await clientMidStream.dispose()
    }
  })

  test("sends single normalized Content-Type: application/json and valid UTF-8 JSON to strict openaiCompatible 415 endpoints", async () => {
    let seenHeaders: Headers | undefined
    let seenBodyText = ""

    const strictFetch = (async (input: string | Request | URL, init?: RequestInit): Promise<Response> => {
      const headers = input instanceof Request ? input.headers : new Headers(init?.headers)
      seenHeaders = headers
      seenBodyText =
        input instanceof Request ? await input.text() : typeof init?.body === "string" ? init.body : ""
      if (headers.get("content-type") !== "application/json") {
        return new Response(JSON.stringify({ error: { message: "Unsupported Media Type" } }), {
          status: 415,
          headers: { "content-type": "application/json" },
        })
      }
      return sseResponse([
        {
          id: "chatcmpl-415",
          choices: [{ index: 0, delta: { role: "assistant", content: "OK café 🚀" }, finish_reason: null }],
        },
        {
          id: "chatcmpl-415",
          choices: [{ index: 0, delta: {}, finish_reason: "stop" }],
        },
        "[DONE]",
      ])
    }) as unknown as typeof globalThis.fetch

    const compatModel = openaiCompatible({
      apiKey: "sk-compat",
      baseURL: "https://compat.example.local/v1",
      headers: { "content-type": "application/json; charset=utf-8" },
    }).model("llama-3.1", {
      http: {
        headers: { "CONTENT-TYPE": "application/json" },
      },
    })

    const client = AI.make({ fetch: strictFetch })
    try {
      const result = await client.generate({
        model: compatModel,
        prompt: "Hello café 世界 🚀",
      })
      expect(Message.text(result.message)).toBe("OK café 🚀")
      expect(seenHeaders?.get("content-type")).toBe("application/json")
      const parsedBody = JSON.parse(seenBodyText) as { messages: Array<{ content: string }> }
      expect(parsedBody.messages[0]?.content).toBe("Hello café 世界 🚀")
    } finally {
      await client.dispose()
    }
  })
})
