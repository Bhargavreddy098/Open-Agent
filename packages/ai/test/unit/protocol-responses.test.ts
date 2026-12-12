import { describe, expect, test } from "bun:test"
import { AI, Message, type StreamEvent } from "../../src/index.ts"
import { Responses } from "../../src/apis.ts"
import { openai } from "../protocol-fixtures.ts"
import { compileRequest } from "../../src/testing.ts"

const sseEvents = (frames: ReadonlyArray<{ readonly event?: string; readonly data: unknown }>): Response => {
  const encoder = new TextEncoder()
  const stream = new ReadableStream<Uint8Array>({
    start(controller): void {
      for (const frame of frames) {
        const evLine = frame.event ? `event: ${frame.event}\n` : ""
        controller.enqueue(encoder.encode(`${evLine}data: ${JSON.stringify(frame.data)}\n\n`))
      }
      controller.close()
    },
  })
  return new Response(stream, {
    status: 200,
    headers: { "content-type": "text/event-stream" },
  })
}

describe("Responses wire protocol", () => {
  const model = openai({ apiKey: "sk-resp-test" }).model("gpt-5")

  test("compileRequest targets /responses, defaults store: false, and replays encrypted reasoning", () => {
    expect(Responses.name).toBe("responses")
    const history = [
      Message.user("Solve it."),
      Message.assistant([
        {
          type: "reasoning",
          text: "Summary",
          native: { id: "rs_1", encrypted_content: "enc_blob_123" },
        },
        { type: "tool-call", id: "call_9", name: "calc", input: { expr: "1+1" } },
      ]),
      Message.tool([{ type: "tool-result", id: "call_9", name: "calc", output: 2 }]),
    ]

    const compiled = compileRequest({
      model,
      system: "System prompt",
      messages: history,
      affinity: "aff-resp",
      native: { reasoningEffort: "high" },
    })

    expect(compiled.url).toBe("https://openai.invalid/v1/responses")
    expect(compiled.body.store).toBe(false)
    expect(compiled.body.instructions).toBe("System prompt")
    expect(compiled.body.prompt_cache_key).toBe("aff-resp")
    expect(compiled.body.reasoning).toEqual({ effort: "high" })
    const input = compiled.body.input as ReadonlyArray<Record<string, unknown>>
    expect(input.some((item) => item.type === "reasoning" && item.encrypted_content === "enc_blob_123")).toBe(true)
    expect(input.some((item) => item.type === "function_call" && item.call_id === "call_9")).toBe(true)
    expect(input.some((item) => item.type === "function_call_output" && item.call_id === "call_9")).toBe(true)
  })

  test("streams text, reasoning with encrypted_content, function calls, usage, and includeRaw", async () => {
    const mockFetch = (async () =>
      sseEvents([
        { event: "response.created", data: { type: "response.created", response: { id: "resp_1" } } },
        {
          event: "response.reasoning_summary_text.delta",
          data: { type: "response.reasoning_summary_text.delta", item_id: "rs_1", delta: "Thinking..." },
        },
        {
          event: "response.output_item.done",
          data: {
            type: "response.output_item.done",
            item: { id: "rs_1", type: "reasoning", encrypted_content: "enc_xyz" },
          },
        },
        {
          event: "response.output_text.delta",
          data: { type: "response.output_text.delta", item_id: "msg_1", delta: "Done." },
        },
        {
          event: "response.output_item.added",
          data: {
            type: "response.output_item.added",
            item: { id: "fc_1", type: "function_call", call_id: "call_a", name: "ping", arguments: "" },
          },
        },
        {
          event: "response.function_call_arguments.delta",
          data: { type: "response.function_call_arguments.delta", item_id: "fc_1", delta: '{"host":"1.1.1.1"}' },
        },
        {
          event: "response.output_item.done",
          data: {
            type: "response.output_item.done",
            item: { id: "fc_1", type: "function_call", call_id: "call_a", name: "ping", arguments: '{"host":"1.1.1.1"}' },
          },
        },
        {
          event: "response.completed",
          data: {
            type: "response.completed",
            response: {
              id: "resp_1",
              status: "completed",
              usage: {
                input_tokens: 20,
                output_tokens: 10,
                total_tokens: 30,
                output_tokens_details: { reasoning_tokens: 3 },
              },
            },
          },
        },
      ])) as unknown as typeof globalThis.fetch

    const client = AI.make({ fetch: mockFetch })
    try {
      const events: Array<StreamEvent> = []
      for await (const ev of client.stream({ model, prompt: "Ping", includeRaw: true })) {
        events.push(ev)
      }

      expect(events[0]?.type).toBe("raw")
      const finish = events.find((e) => e.type === "finish")
      expect(finish?.type).toBe("finish")
      if (finish?.type === "finish") {
        expect(finish.finish.reason).toBe("tool-calls")
        expect(finish.usage?.reasoningTokens).toBe(3)
        const reasoningPart = finish.message?.content.find((p) => p.type === "reasoning")
        expect(reasoningPart?.type).toBe("reasoning")
        if (reasoningPart?.type === "reasoning") {
          expect(reasoningPart.native?.encrypted_content).toBe("enc_xyz")
        }
      }
    } finally {
      await client.dispose()
    }
  })

  test("maps response.failed mid-stream frame to AIError", async () => {
    const client = AI.make({
      fetch: (async () =>
        sseEvents([
          {
            event: "response.failed",
            data: {
              type: "response.failed",
              response: {
                error: { code: "server_error", message: "Upstream overload" },
              },
            },
          },
        ])) as unknown as typeof globalThis.fetch,
    })
    try {
      await expect(client.generate({ model, prompt: "Hi" })).rejects.toMatchObject({
        details: { kind: "provider", code: "server_error" },
        isRetryable: true,
      })
    } finally {
      await client.dispose()
    }
  })
})
