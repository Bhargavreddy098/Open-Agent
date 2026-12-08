import { describe, expect, test } from "bun:test"
import { AI, Message, type StreamEvent } from "../../src/index.ts"
import { Gemini } from "../../src/apis.ts"
import { google } from "../../src/providers.ts"
import { compileRequest } from "../../src/testing.ts"

const sseFrames = (frames: ReadonlyArray<unknown>): Response => {
  const encoder = new TextEncoder()
  const stream = new ReadableStream<Uint8Array>({
    start(controller): void {
      for (const frame of frames) {
        controller.enqueue(encoder.encode(`data: ${JSON.stringify(frame)}\n\n`))
      }
      controller.close()
    },
  })
  return new Response(stream, {
    status: 200,
    headers: { "content-type": "text/event-stream" },
  })
}

describe("Gemini wire protocol", () => {
  const model = google({ apiKey: "gm-test-key" }).model("gemini-2.5-flash")

  test("compileRequest builds streamGenerateContent?alt=sse URL and preserves thoughtSignature replay", () => {
    expect(Gemini.name).toBe("generate-content")
    const compiled = compileRequest({
      model,
      system: "Stay concise",
      messages: [
        Message.user("Check weather"),
        Message.assistant([
          { type: "reasoning", text: "Need tool", native: { thoughtSignature: "sig_r1" } },
          {
            type: "tool-call",
            id: "gc_1",
            name: "weather",
            input: { city: "Paris" },
            native: { thoughtSignature: "sig_tc1" },
          },
        ]),
        Message.tool([{ type: "tool-result", id: "gc_1", name: "weather", output: { temp: 20 } }]),
      ],
      topK: 40,
      maxTokens: 512,
    })

    expect(compiled.url).toBe(
      "https://generativelanguage.googleapis.com/v1beta/models/gemini-2.5-flash:streamGenerateContent",
    )
    expect(compiled.query.alt).toBe("sse")
    expect(compiled.headers["x-goog-api-key"]).toBe("<redacted>")
    expect(compiled.body.generationConfig).toMatchObject({
      maxOutputTokens: 512,
      topK: 40,
    })

    const contents = compiled.body.contents as ReadonlyArray<{
      readonly role: string
      readonly parts: ReadonlyArray<Record<string, unknown>>
    }>
    expect(contents[1]?.role).toBe("model")
    expect(contents[1]?.parts[0]).toMatchObject({ thought: true, thoughtSignature: "sig_r1" })
    expect(contents[1]?.parts[1]).toMatchObject({
      functionCall: { name: "weather", args: { city: "Paris" } },
      thoughtSignature: "sig_tc1",
    })
  })

  test("streams thoughts, text, functionCalls with thoughtSignature, usage, and includeRaw", async () => {
    const mockFetch = (async () =>
      sseFrames([
        {
          candidates: [
            {
              content: {
                role: "model",
                parts: [{ text: "Considering...", thought: true, thoughtSignature: "ts_1" }],
              },
            },
          ],
        },
        {
          candidates: [
            {
              content: {
                role: "model",
                parts: [
                  { text: "Calling tool." },
                  {
                    functionCall: { name: "search", args: { q: "bun" } },
                    thoughtSignature: "ts_2",
                  },
                ],
              },
              finishReason: "STOP",
            },
          ],
          usageMetadata: {
            promptTokenCount: 10,
            candidatesTokenCount: 6,
            totalTokenCount: 18,
            thoughtsTokenCount: 2,
          },
        },
      ])) as unknown as typeof globalThis.fetch

    const client = AI.make({ fetch: mockFetch })
    try {
      const events: Array<StreamEvent> = []
      for await (const ev of client.stream({ model, prompt: "Search", includeRaw: true })) {
        events.push(ev)
      }

      expect(events[0]?.type).toBe("raw")
      const finish = events.find((e) => e.type === "finish")
      expect(finish?.type).toBe("finish")
      if (finish?.type === "finish") {
        expect(finish.finish.reason).toBe("tool-calls")
        expect(finish.usage?.inputTokens).toBe(10)
        expect(finish.usage?.outputTokens).toBe(6)
        expect(finish.usage?.totalTokens).toBe(18)
        expect(finish.usage?.reasoningTokens).toBe(2)

        const tcPart = finish.message?.content.find((p) => p.type === "tool-call")
        expect(tcPart?.type).toBe("tool-call")
        if (tcPart?.type === "tool-call") {
          expect(tcPart.native?.thoughtSignature).toBe("ts_2")
        }
      }
    } finally {
      await client.dispose()
    }
  })

  test("maps Gemini HTTP errors to AIError", async () => {
    const client = AI.make({
      fetch: (async () =>
        new Response(
          JSON.stringify({
            error: { code: 401, message: "API key invalid", status: "UNAUTHENTICATED" },
          }),
          { status: 401, headers: { "content-type": "application/json" } },
        )) as unknown as typeof globalThis.fetch,
    })
    try {
      await expect(client.generate({ model, prompt: "Hi" })).rejects.toMatchObject({
        details: { kind: "auth", status: 401 },
        isRetryable: false,
      })
    } finally {
      await client.dispose()
    }
  })
})
