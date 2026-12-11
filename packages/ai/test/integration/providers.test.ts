import { describe, expect, test } from "bun:test"
import { Effect } from "effect"
import { AI, AIError } from "../../src/index.ts"
import { AI as EffectAI, ai as effectAi } from "../../src/effect.ts"
import { RequestExecutor } from "../../src/internal.ts"
import {
  Provider,
  anthropic,
  anthropicCompatible,
  google,
  openai,
  openaiCompatible,
} from "../../src/providers.ts"

describe("Core providers (@openagent/ai/providers)", () => {
  test("exports Provider and core provider factories with default and alternate APIs", () => {
    expect(typeof Provider.make).toBe("function")
    expect(openai().model("gpt-4o-mini").api.name).toBe("responses")
    expect(openai().model("gpt-4o-mini", { api: "chat-completions" }).api.name).toBe("chat-completions")
    expect(anthropic().model("claude-sonnet-4-6").api.name).toBe("messages")
    expect(google().model("gemini-2.5-flash").api.name).toBe("generate-content")
    expect(openaiCompatible({ baseURL: "https://llm.local/v1" }).model("m1").api.name).toBe("chat-completions")
    expect(
      openaiCompatible({ baseURL: "https://llm.local/v1" }).model("m1", { api: "responses" }).api.name,
    ).toBe("responses")
    expect(anthropicCompatible({ baseURL: "https://ant.local/v1" }).model("m2").api.name).toBe("messages")
  })

  test("compatible providers fail fast prior to fetch when baseURL is missing", async () => {
    let fetchCalls = 0
    const client = AI.make({
      fetch: (async () => {
        fetchCalls += 1
        return new Response("unexpected")
      }) as unknown as typeof globalThis.fetch,
    })

    try {
      await expect(
        client.generate({ model: openaiCompatible().model("local"), prompt: "Hi" }),
      ).rejects.toMatchObject({
        details: { kind: "invalid-request", parameter: "baseURL" },
      })
      await expect(
        client.generate({ model: anthropicCompatible().model("local"), prompt: "Hi" }),
      ).rejects.toMatchObject({
        details: { kind: "invalid-request", parameter: "baseURL" },
      })
      expect(fetchCalls).toBe(0)
    } finally {
      await client.dispose()
    }
  })

  test("resolves env credentials lazily, supports apiKey: false and authToken, and works on both surfaces", async () => {
    const prevOpenAI = process.env.OPENAI_API_KEY
    const prevAnthropic = process.env.ANTHROPIC_API_KEY
    process.env.OPENAI_API_KEY = "env-openai-secret"
    delete process.env.ANTHROPIC_API_KEY

    const seenHeaders: Array<Headers> = []
    const seenUrls: Array<string> = []

    const mockFetch = (async (input: string | Request | URL, init?: RequestInit) => {
      const req = input instanceof Request ? input : new Request(String(input), init)
      seenUrls.push(req.url)
      seenHeaders.push(req.headers)
      const encoder = new TextEncoder()
      if (req.url.includes("/responses")) {
        return new Response(
          encoder.encode(
            `event: response.output_text.delta\ndata: ${JSON.stringify({ type: "response.output_text.delta", item_id: "t1", delta: "ok" })}\n\nevent: response.completed\ndata: ${JSON.stringify({ type: "response.completed", response: { status: "completed", usage: { input_tokens: 1, output_tokens: 1, total_tokens: 2 } } })}\n\n`,
          ),
          { status: 200, headers: { "content-type": "text/event-stream" } },
        )
      }
      return new Response(
        encoder.encode(
          `event: content_block_start\ndata: ${JSON.stringify({ type: "content_block_start", index: 0, content_block: { type: "text", text: "" } })}\n\nevent: content_block_delta\ndata: ${JSON.stringify({ type: "content_block_delta", index: 0, delta: { type: "text_delta", text: "compat" } })}\n\nevent: message_delta\ndata: ${JSON.stringify({ type: "message_delta", delta: { stop_reason: "end_turn" }, usage: { output_tokens: 1 } })}\n\n`,
        ),
        { status: 200, headers: { "content-type": "text/event-stream" } },
      )
    }) as unknown as typeof globalThis.fetch

    const client = AI.make({ fetch: mockFetch })
    try {
      // Lazy env key
      const res1 = await client.text({ model: openai().model("gpt-4o-mini"), prompt: "Hello" })
      expect(res1).toBe("ok")
      expect(seenHeaders[0]?.get("authorization")).toBe("Bearer env-openai-secret")

      // apiKey: false omits auth header
      await client.text({
        model: openaiCompatible({ baseURL: "http://localhost:8080/v1", apiKey: false }).model("llama", {
          api: "responses",
        }),
        prompt: "Hello",
      })
      expect(seenHeaders[1]?.get("authorization")).toBeNull()

      // Effect surface + anthropic authToken bearer
      const effRes = await Effect.runPromise(
        effectAi
          .generate({
            model: anthropic({ authToken: "tok-bearer" }).model("claude-sonnet-4-6"),
            prompt: "Hello",
          })
          .pipe(Effect.provide(EffectAI.layerWith(RequestExecutor.makeLayer(mockFetch)))),
      )
      expect(effRes.message.content[0]).toEqual({ type: "text", text: "compat" })
      expect(seenHeaders[2]?.get("authorization")).toBe("Bearer tok-bearer")
      expect(seenHeaders[2]?.get("x-api-key")).toBeNull()
      expect(seenUrls[2]).toBe("https://api.anthropic.com/v1/messages")
      void AIError
    } finally {
      await client.dispose()
      if (prevOpenAI !== undefined) {
        process.env.OPENAI_API_KEY = prevOpenAI
      } else {
        delete process.env.OPENAI_API_KEY
      }
      if (prevAnthropic !== undefined) {
        process.env.ANTHROPIC_API_KEY = prevAnthropic
      } else {
        delete process.env.ANTHROPIC_API_KEY
      }
    }
  })
})
