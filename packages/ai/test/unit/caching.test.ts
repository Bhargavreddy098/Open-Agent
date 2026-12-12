import { describe, expect, test } from "bun:test"
import { Schema } from "effect"
import { AI, AIError, Message, tool } from "../../src/index.ts"
import { anthropic, google, openai } from "../protocol-fixtures.ts"
import { compileRequest } from "../../src/testing.ts"

const countAnthropicMarkers = (body: Record<string, unknown>): number => {
  let count = 0
  const tools = (body.tools as ReadonlyArray<Record<string, unknown>> | undefined) ?? []
  for (const t of tools) {
    if (t.cache_control !== undefined) count += 1
  }
  const sys = (body.system as ReadonlyArray<Record<string, unknown>> | undefined) ?? []
  for (const s of sys) {
    if (s.cache_control !== undefined) count += 1
  }
  const msgs = (body.messages as ReadonlyArray<{ readonly content: ReadonlyArray<Record<string, unknown>> }> | undefined) ?? []
  for (const m of msgs) {
    for (const part of m.content) {
      if (part.cache_control !== undefined) count += 1
    }
  }
  return count
}

const sseResponse = (chunks: ReadonlyArray<string>): Response => {
  const encoder = new TextEncoder()
  const stream = new ReadableStream<Uint8Array>({
    start(controller): void {
      for (const c of chunks) {
        controller.enqueue(encoder.encode(c))
      }
      controller.close()
    },
  })
  return new Response(stream, {
    status: 200,
    headers: { "content-type": "text/event-stream" },
  })
}

describe("Prompt caching wire markers & usage normalization", () => {
  const antModel = anthropic({ apiKey: "sk-ant" }).model("claude-sonnet-4-6")
  const respModel = openai({ apiKey: "sk-oa" }).model("gpt-5")
  const chatModel = openai({ apiKey: "sk-oa" }).model("gpt-4o-mini", { api: "chat-completions" })
  const gemModel = google({ apiKey: "sk-gm" }).model("gemini-2.5-flash")

  const t1 = tool({ name: "t1", input: Schema.Struct({ a: Schema.String }), execute: () => "1" })
  const t2 = tool({ name: "t2", input: Schema.Struct({ b: Schema.String }), execute: () => "2" })

  test("Anthropic Messages places up to 4 automatic breakpoints by default and respects cache: 'none'", () => {
    const autoCompiled = compileRequest({
      model: antModel,
      tools: [t1, t2],
      system: ["Sys 1", "Sys 2", "Sys 3"],
      messages: [Message.user("Hello"), Message.assistant("Hi"), Message.user("Follow-up")],
    })

    expect(countAnthropicMarkers(autoCompiled.body)).toBe(4)
    const tools = autoCompiled.body.tools as ReadonlyArray<Record<string, unknown>>
    const sys = autoCompiled.body.system as ReadonlyArray<Record<string, unknown>>
    const msgs = autoCompiled.body.messages as ReadonlyArray<{ readonly content: ReadonlyArray<Record<string, unknown>> }>

    expect(tools[0]?.cache_control).toBeUndefined()
    expect(tools[1]?.cache_control).toEqual({ type: "ephemeral" })
    expect(sys[0]?.cache_control).toEqual({ type: "ephemeral" })
    expect(sys[1]?.cache_control).toBeUndefined()
    expect(sys[2]?.cache_control).toEqual({ type: "ephemeral" })
    expect(msgs[2]?.content[0]?.cache_control).toEqual({ type: "ephemeral" })

    const noneCompiled = compileRequest({
      model: antModel,
      tools: [t1],
      system: ["Sys 1"],
      prompt: "One-off",
      cache: "none",
    })
    expect(countAnthropicMarkers(noneCompiled.body)).toBe(0)
  })

  test("Anthropic Messages handles granular policy, ttl, manual CacheHint priority, and fails fast when >4 manual hints", () => {
    const policyCompiled = compileRequest({
      model: antModel,
      tools: [t1],
      system: ["Sys 1", "Sys 2"],
      messages: [Message.user("U1"), Message.assistant("A1")],
      cache: {
        tools: false,
        system: true,
        messages: "latest-user-message",
        ttl: "1h",
      },
    })

    const tools = policyCompiled.body.tools as ReadonlyArray<Record<string, unknown>>
    const sys = policyCompiled.body.system as ReadonlyArray<Record<string, unknown>>
    const msgs = policyCompiled.body.messages as ReadonlyArray<{ readonly content: ReadonlyArray<Record<string, unknown>> }>

    expect(tools[0]?.cache_control).toBeUndefined()
    expect(sys[0]?.cache_control).toEqual({ type: "ephemeral", ttl: "1h" })
    expect(sys[1]?.cache_control).toEqual({ type: "ephemeral", ttl: "1h" })
    expect(msgs[0]?.content[0]?.cache_control).toEqual({ type: "ephemeral", ttl: "1h" })
    expect(msgs[1]?.content[0]?.cache_control).toBeUndefined()
    expect(countAnthropicMarkers(policyCompiled.body)).toBe(3)

    // 4 manual hints + cache: "auto" keeps all 4 manual and adds 0 auto
    const manualTool = tool({
      name: "manual_t",
      input: Schema.Struct({ x: Schema.String }),
      cache: { type: "ephemeral", ttl: "1h" },
      execute: () => "ok",
    })
    const fourManualCompiled = compileRequest({
      model: antModel,
      tools: [manualTool, t2],
      system: [
        { type: "text", text: "S1", cache: { type: "ephemeral" } },
        { type: "text", text: "S2", cache: { type: "ephemeral" } },
      ],
      messages: [
        Message.user([{ type: "text", text: "Manual user", cache: { type: "ephemeral" } }]),
        Message.user("Trailing user"),
      ],
    })
    expect(countAnthropicMarkers(fourManualCompiled.body)).toBe(4)

    // >4 manual hints must fail fast prior to network I/O
    expect(() =>
      compileRequest({
        model: antModel,
        tools: [manualTool],
        system: [
          { type: "text", text: "S1", cache: { type: "ephemeral" } },
          { type: "text", text: "S2", cache: { type: "ephemeral" } },
        ],
        messages: [
          Message.user([{ type: "text", text: "U1", cache: { type: "ephemeral" } }]),
          Message.tool([{ type: "tool-result", id: "1", name: "t", output: "ok", cache: { type: "ephemeral" } }]),
        ],
      }),
    ).toThrow(AIError)
  })

  test("OpenAI Responses/ChatCompletions map ttl to retention/options and Gemini auto is a no-op", () => {
    const respAuto = compileRequest({ model: respModel, prompt: "Hi" })
    expect(respAuto.body.prompt_cache_retention).toBeUndefined()
    expect(respAuto.body.prompt_cache_options).toBeUndefined()

    const resp24h = compileRequest({ model: respModel, prompt: "Hi", cache: { ttl: "24h" } })
    expect(resp24h.body.prompt_cache_retention).toBe("24h")
    expect(resp24h.body.prompt_cache_options).toBeUndefined()

    const chat30m = compileRequest({ model: chatModel, prompt: "Hi", cache: { ttl: "30m" } })
    expect(chat30m.body.prompt_cache_options).toEqual({ ttl: "30m" })
    expect(chat30m.body.prompt_cache_retention).toBeUndefined()

    const gemAuto = compileRequest({ model: gemModel, prompt: "Hi" })
    expect(JSON.stringify(gemAuto.body)).not.toContain("cache_control")
  })

  test("normalizes cacheReadInputTokens and cacheWriteInputTokens across all 4 protocols", async () => {
    const mockFetch = (async (input: string | Request | URL) => {
      const url = input instanceof Request ? input.url : String(input)
      if (url.includes("/messages")) {
        return sseResponse([
          `event: message_start\ndata: ${JSON.stringify({ type: "message_start", message: { usage: { input_tokens: 100, cache_read_input_tokens: 80, cache_creation_input_tokens: 20 } } })}\n\n`,
          `event: message_delta\ndata: ${JSON.stringify({ type: "message_delta", delta: { stop_reason: "end_turn" }, usage: { output_tokens: 10 } })}\n\n`,
        ])
      }
      if (url.includes("/responses")) {
        return sseResponse([
          `event: response.completed\ndata: ${JSON.stringify({ type: "response.completed", response: { status: "completed", usage: { input_tokens: 50, output_tokens: 5, total_tokens: 55, input_tokens_details: { cached_tokens: 32 } } } })}\n\n`,
        ])
      }
      if (url.includes("/chat/completions")) {
        return sseResponse([
          `data: ${JSON.stringify({ choices: [{ index: 0, delta: { content: "ok" }, finish_reason: "stop" }], usage: { prompt_tokens: 40, completion_tokens: 4, total_tokens: 44, prompt_tokens_details: { cached_tokens: 16 }, cache_creation_input_tokens: 8 } })}\n\n`,
          `data: [DONE]\n\n`,
        ])
      }
      return sseResponse([
        `data: ${JSON.stringify({ candidates: [{ content: { role: "model", parts: [{ text: "ok" }] }, finishReason: "STOP" }], usageMetadata: { promptTokenCount: 30, candidatesTokenCount: 3, totalTokenCount: 33, cachedContentTokenCount: 12 } })}\n\n`,
      ])
    }) as unknown as typeof globalThis.fetch

    const client = AI.make({ fetch: mockFetch })
    try {
      const antRes = await client.generate({ model: antModel, prompt: "Hi" })
      expect(antRes.usage?.cacheReadInputTokens).toBe(80)
      expect(antRes.usage?.cacheWriteInputTokens).toBe(20)

      const respRes = await client.generate({ model: respModel, prompt: "Hi" })
      expect(respRes.usage?.cacheReadInputTokens).toBe(32)

      const chatRes = await client.generate({ model: chatModel, prompt: "Hi" })
      expect(chatRes.usage?.cacheReadInputTokens).toBe(16)
      expect(chatRes.usage?.cacheWriteInputTokens).toBe(8)

      const gemRes = await client.generate({ model: gemModel, prompt: "Hi" })
      expect(gemRes.usage?.cacheReadInputTokens).toBe(12)
    } finally {
      await client.dispose()
    }
  })
})
