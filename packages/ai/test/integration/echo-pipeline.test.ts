import { describe, expect, test } from "bun:test"
import { Effect, Layer, Stream } from "effect"
import { ai as promiseAi, AI as PromiseAI, Message } from "../../src/index.ts"
import { ai as effectAi, AI as EffectAI } from "../../src/effect.ts"
import { RequestExecutor } from "../../src/internal.ts"
import { echoProvider } from "../../src/testing/echo-api.ts"

const makeMockEchoFetch = (): {
  readonly fetch: typeof globalThis.fetch
  readonly calls: Array<{ readonly url: string; readonly body: string; readonly headers: Record<string, string> }>
} => {
  const calls: Array<{ readonly url: string; readonly body: string; readonly headers: Record<string, string> }> = []
  const fetcher = (async (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
    const req =
      input instanceof Request
        ? input
        : new Request(input instanceof URL ? input.toString() : input, init)
    const bodyText = await req.text()
    const headers: Record<string, string> = {}
    req.headers.forEach((v, k) => {
      headers[k] = v
    })
    calls.push({ url: req.url, body: bodyText, headers })
    const parsed = JSON.parse(bodyText) as { readonly messages?: ReadonlyArray<{ readonly content?: ReadonlyArray<{ readonly text?: string }> }> }
    const promptText = parsed.messages?.[0]?.content?.[0]?.text ?? ""
    return new Response(
      JSON.stringify({
        text: `echo:${promptText}`,
        usage: { inputTokens: 3, outputTokens: 5, totalTokens: 8 },
      }),
      { status: 200, headers: { "content-type": "application/json" } },
    )
  }) as typeof globalThis.fetch
  return { fetch: fetcher, calls }
}

describe("Echo pipeline across Promise and Effect surfaces", () => {
  test("executes request, text, generate, and stream on @openagent/ai Promise surface", async () => {
    const mock = makeMockEchoFetch()
    const client = PromiseAI.make({ fetch: mock.fetch })
    try {
      const model = echoProvider({ apiKey: "test-secret" }).model("echo-1")
      const req = client.request({ model, system: "Be concise.", prompt: "hello" })
      expect(req.cache).toBe("auto")

      const text = await client.text(req)
      expect(text).toBe("echo:hello")

      const gen = await client.generate(req)
      expect(Message.text(gen.message)).toBe("echo:hello")
      expect(gen.usage?.totalTokens).toBe(8)
      expect(gen.finish.reason).toBe("stop")

      const events: Array<string> = []
      for await (const event of client.stream(req)) {
        events.push(event.type)
      }
      expect(events).toEqual(["text-start", "text-delta", "text-end", "finish"])
      expect(mock.calls.length).toBe(3)
      expect(mock.calls[0]?.headers.authorization).toBe("Bearer test-secret")
    } finally {
      await client.dispose()
    }
    void promiseAi
  })

  test("executes generate and stream on @openagent/ai/effect with Layer.provideMerge and AI.layerWith", async () => {
    const mock = makeMockEchoFetch()
    const model = echoProvider({ apiKey: false }).model("echo-1")
    const executorLayer = RequestExecutor.makeLayer(mock.fetch)
    const composedLayer = EffectAI.layer.pipe(Layer.provideMerge(executorLayer))

    const program = Effect.gen(function* () {
      const response = yield* effectAi.generate({ model, prompt: "effect-hi" })
      const chunks = yield* effectAi.stream({ model, prompt: "stream-hi" }).pipe(Stream.runCollect)
      // Verify RequestExecutor.Service remains available when composed via Layer.provideMerge
      const exec = yield* RequestExecutor.Service
      expect(typeof exec.execute).toBe("function")
      return { response, chunks: [...chunks] }
    })

    const out = await Effect.runPromise(program.pipe(Effect.provide(composedLayer)))
    expect(Message.text(out.response.message)).toBe("echo:effect-hi")
    expect(out.chunks.map((c) => c.type)).toEqual(["text-start", "text-delta", "text-end", "finish"])

    const viaLayerWith = await Effect.runPromise(
      effectAi.generate({ model, prompt: "layer-with" }).pipe(Effect.provide(EffectAI.layerWith(executorLayer))),
    )
    expect(Message.text(viaLayerWith.message)).toBe("echo:layer-with")
  })
})
