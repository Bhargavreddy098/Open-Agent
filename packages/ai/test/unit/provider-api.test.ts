import { describe, expect, test } from "bun:test"
import { Effect } from "effect"
import { AI, AIError, Api, Provider, StreamEvent, UnsupportedOperation } from "../../src/index.ts"
import { ai as effectAi, AI as EffectAI } from "../../src/effect.ts"
import { RequestExecutor } from "../../src/internal.ts"
import { compileRequestInternal } from "../../src/core/request.ts"

describe("Provider.make, Api.make, api.with, & fail-fast capability checks", () => {
  test("api.with creates an immutable specialized copy and models are plain serializable records", () => {
    const baseApi = Api.make({
      name: "custom-chat",
      kind: "language",
      baseURL: "https://base.example/v1",
      query: { v: "1" },
      async *stream() {
        yield StreamEvent.finish({ reason: "stop" })
      },
    })

    const specialized = baseApi.with({
      baseURL: "https://override.example/v2",
      query: { region: "eu" },
      metadataKey: "custom",
    })

    expect(baseApi.baseURL).toBe("https://base.example/v1")
    expect(baseApi.query).toEqual({ v: "1" })
    expect(specialized.baseURL).toBe("https://override.example/v2")
    expect(specialized.query).toEqual({ v: "1", region: "eu" })
    expect(specialized.metadataKey).toBe("custom")

    const provider = Provider.make({ id: "custom", apis: { language: specialized } })
    const model = provider().model("m-1")
    const copied = { ...model, id: "m-2" }

    expect(copied.id).toBe("m-2")
    expect(copied.kind).toBe("language")
    expect(copied.provider).toBe("custom")
    const serialized = JSON.parse(JSON.stringify(copied)) as { readonly id: string; readonly api: { readonly name: string } }
    expect(serialized.id).toBe("m-2")
    expect(serialized.api.name).toBe("custom-chat")
  })

  test("requireBaseURL: true fails before network I/O when baseURL is omitted", async () => {
    let fetchCalled = 0
    const mockFetch = (() => {
      fetchCalled += 1
      return Promise.resolve(new Response("ok"))
    }) as unknown as typeof globalThis.fetch

    const api = Api.make({
      name: "compat",
      kind: "language",
      baseURL: "https://ignored-when-required.local",
      async *stream() {
        yield StreamEvent.finish({ reason: "stop" })
      },
    })

    const custom = Provider.make({
      id: "local-gw",
      name: "LocalGateway",
      requireBaseURL: true,
      apis: { language: api },
    })

    const model = custom({ apiKey: false }).model("m1")
    expect(() => compileRequestInternal({ model, messages: [{ role: "user", content: [{ type: "text", text: "hi" }] }], cache: "auto" })).toThrow(AIError)

    const client = AI.make({ fetch: mockFetch })
    let caught: unknown
    try {
      await client.generate({ model, prompt: "hi" })
    } catch (err: unknown) {
      caught = err
    } finally {
      await client.dispose()
    }
    expect(caught).toBeInstanceOf(AIError)
    expect((caught as AIError).message).toContain("LocalGateway")
    expect(fetchCalled).toBe(0)
  })

  test("unsupported model kinds and unknown APIs fail fast with UnsupportedOperation before network I/O", async () => {
    let fetchCalled = 0
    const mockFetch = (() => {
      fetchCalled += 1
      return Promise.resolve(new Response("ok"))
    }) as unknown as typeof globalThis.fetch

    const imageApi = Api.make({
      name: "img-v1",
      kind: "image",
      baseURL: "https://img.example/v1",
      async *stream() {
        yield StreamEvent.finish({ reason: "stop" })
      },
    })

    const provider = Provider.make({
      id: "mixed",
      apis: { image: imageApi },
    })()

    const imgModel = provider.image("img-1")

    let unknownApiErr: unknown
    try {
      provider.image("img-1", { api: "nonexistent" })
    } catch (err: unknown) {
      unknownApiErr = err
    }
    expect(unknownApiErr).toBeInstanceOf(AIError)
    expect((unknownApiErr as AIError).details.kind).toBe("unsupported")
    expect((unknownApiErr as AIError).reason).toBeInstanceOf(UnsupportedOperation)
    expect((unknownApiErr as AIError).isRetryable).toBe(false)

    // Passing image model into language generate fails before fetch
    const client = AI.make({ fetch: mockFetch })
    let langErr: unknown
    try {
      await client.generate({
        model: imgModel as unknown as Parameters<typeof client.generate>[0]["model"],
        prompt: "hi",
      })
    } catch (err: unknown) {
      langErr = err
    } finally {
      await client.dispose()
    }
    expect(langErr).toBeInstanceOf(AIError)
    expect((langErr as AIError).details.kind).toBe("unsupported")
    expect(fetchCalled).toBe(0)

    // Calling media group on Effect surface fails fast with UnsupportedOperation
    const effErr = await Effect.runPromise(
      effectAi.image.generate({ model: imgModel, prompt: "draw" }).pipe(
        Effect.flip,
        Effect.provide(EffectAI.layerWith(RequestExecutor.makeLayer(mockFetch))),
      ),
    )
    expect(effErr).toBeInstanceOf(AIError)
    expect(effErr.details.kind).toBe("unsupported")
    expect(effErr.isRetryable).toBe(false)
    expect(fetchCalled).toBe(0)
  })
})
