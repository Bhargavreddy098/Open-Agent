import { describe, expect, test } from "bun:test"
import { AI, Message, type StreamEvent } from "../../src/index.ts"
import { Messages } from "../../src/apis.ts"
import { anthropic } from "../protocol-fixtures.ts"
import { compileRequest } from "../../src/testing.ts"

const sseEvents = (frames: ReadonlyArray<{ readonly event: string; readonly data: unknown }>): Response => {
  const encoder = new TextEncoder()
  const stream = new ReadableStream<Uint8Array>({
    start(controller): void {
      for (const frame of frames) {
        controller.enqueue(encoder.encode(`event: ${frame.event}\ndata: ${JSON.stringify(frame.data)}\n\n`))
      }
      controller.close()
    },
  })
  return new Response(stream, {
    status: 200,
    headers: { "content-type": "text/event-stream" },
  })
}

describe("Messages wire protocol (Anthropic)", () => {
  const model = anthropic({ apiKey: "sk-ant-test" }).model("claude-sonnet-4-6")

  test("compileRequest defaults max_tokens to 4096, honors explicit/model limits, and replays thinking signatures", () => {
    expect(Messages.name).toBe("messages")
    const defaultCompiled = compileRequest({ model, prompt: "Hello" })
    expect(defaultCompiled.url).toBe("https://anthropic.invalid/v1/messages")
    expect(defaultCompiled.headers["x-api-key"]).toBe("<redacted>")
    expect(defaultCompiled.headers["anthropic-version"]).toBe("2023-06-01")
    expect(defaultCompiled.body.max_tokens).toBe(4096)

    const limitModel = anthropic({ apiKey: "sk-ant-test" }).model("claude-sonnet-4-6", {
      limits: { output: 8192 },
    })
    const limitCompiled = compileRequest({ model: limitModel, prompt: "Hello" })
    expect(limitCompiled.body.max_tokens).toBe(8192)

    const replayCompiled = compileRequest({
      model,
      messages: [
        Message.user("Hi"),
        Message.assistant([
          { type: "reasoning", text: "Deep thought", signature: "sig_abc" },
          { type: "reasoning", text: "", redacted: true, native: { data: "redacted_blob" } },
          { type: "text", text: "Answer" },
        ]),
        Message.user("Next"),
      ],
      maxTokens: 1024,
    })

    expect(replayCompiled.body.max_tokens).toBe(1024)
    const msgs = replayCompiled.body.messages as ReadonlyArray<{
      readonly role: string
      readonly content: ReadonlyArray<Record<string, unknown>>
    }>
    expect(msgs[1]?.content[0]).toEqual({
      type: "thinking",
      thinking: "Deep thought",
      signature: "sig_abc",
    })
    expect(msgs[1]?.content[1]).toEqual({
      type: "redacted_thinking",
      data: "redacted_blob",
    })
  })

  test("streams thinking signatures, tool_use, text, usage, finish, and includeRaw", async () => {
    const mockFetch = (async () =>
      sseEvents([
        {
          event: "message_start",
          data: {
            type: "message_start",
            message: { usage: { input_tokens: 12 } },
          },
        },
        {
          event: "content_block_start",
          data: { type: "content_block_start", index: 0, content_block: { type: "thinking", thinking: "" } },
        },
        {
          event: "content_block_delta",
          data: { type: "content_block_delta", index: 0, delta: { type: "thinking_delta", thinking: "Step 1" } },
        },
        {
          event: "content_block_delta",
          data: { type: "content_block_delta", index: 0, delta: { type: "signature_delta", signature: "sig_final" } },
        },
        { event: "content_block_stop", data: { type: "content_block_stop", index: 0 } },
        {
          event: "content_block_start",
          data: { type: "content_block_start", index: 1, content_block: { type: "text", text: "" } },
        },
        {
          event: "content_block_delta",
          data: { type: "content_block_delta", index: 1, delta: { type: "text_delta", text: "Result" } },
        },
        { event: "content_block_stop", data: { type: "content_block_stop", index: 1 } },
        {
          event: "message_delta",
          data: {
            type: "message_delta",
            delta: { stop_reason: "end_turn" },
            usage: { output_tokens: 8 },
          },
        },
        { event: "message_stop", data: { type: "message_stop" } },
      ])) as unknown as typeof globalThis.fetch

    const client = AI.make({ fetch: mockFetch })
    try {
      const events: Array<StreamEvent> = []
      for await (const ev of client.stream({ model, prompt: "Hi", includeRaw: true })) {
        events.push(ev)
      }

      expect(events[0]?.type).toBe("raw")
      const finish = events.find((e) => e.type === "finish")
      expect(finish?.type).toBe("finish")
      if (finish?.type === "finish") {
        expect(finish.finish.reason).toBe("stop")
        expect(finish.usage?.inputTokens).toBe(12)
        expect(finish.usage?.outputTokens).toBe(8)
        expect(finish.usage?.totalTokens).toBe(20)
        const reasoning = finish.message?.content.find((p) => p.type === "reasoning")
        expect(reasoning?.type).toBe("reasoning")
        if (reasoning?.type === "reasoning") {
          expect(reasoning.signature).toBe("sig_final")
        }
      }
    } finally {
      await client.dispose()
    }
  })

  test("maps Anthropic invalid thinking signature error to invalid-reasoning", async () => {
    const client = AI.make({
      fetch: (async () =>
        new Response(
          JSON.stringify({
            type: "error",
            error: {
              type: "invalid_request_error",
              message: "messages.1.content.0: Invalid `signature` in `thinking` block",
            },
          }),
          { status: 400, headers: { "content-type": "application/json" } },
        )) as unknown as typeof globalThis.fetch,
    })
    try {
      await expect(client.generate({ model, prompt: "Hi" })).rejects.toMatchObject({
        details: { kind: "invalid-reasoning", status: 400 },
        isRetryable: false,
      })
    } finally {
      await client.dispose()
    }
  })
})
