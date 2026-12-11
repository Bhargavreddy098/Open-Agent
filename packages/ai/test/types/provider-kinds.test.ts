import { describe, expect, test } from "bun:test"
import { ai, Api, Provider, StreamEvent } from "../../src/index.ts"

interface LangNative extends Record<string, unknown> {
  readonly reasoningEffort?: "low" | "high"
}

interface ImageNative extends Record<string, unknown> {
  readonly quality?: "standard" | "high"
}

const langApi = Api.make<"language", LangNative>({
  name: "lang",
  kind: "language",
  baseURL: "https://example.local/v1",
  async *stream() {
    yield StreamEvent.finish({ reason: "stop" })
  },
})

const imgApi = Api.make<"image", ImageNative>({
  name: "img",
  kind: "image",
  baseURL: "https://example.local/v1",
  async *stream() {
    yield StreamEvent.finish({ reason: "stop" })
  },
})

const langOnly = Provider.make({
  id: "lang-only",
  apis: { language: langApi },
})

const multiKind = Provider.make({
  id: "multi",
  apis: { language: langApi, image: imgApi },
})

describe("Compile-time kind-gated provider accessors & model native typing", () => {
  test("provider omits unsupported kind accessors and types native options per model", () => {
    const p1 = langOnly()
    const m1 = p1.model("m1", { native: { reasoningEffort: "high" } })
    const req = ai.request({ model: m1, prompt: "hi", native: { reasoningEffort: "low" } })
    expect(req.model.id).toBe("m1")

    // @ts-expect-error langOnly provider has no image accessor
    const _badImage = p1.image
    // @ts-expect-error langOnly provider has no video accessor
    const _badVideo = p1.video
    void _badImage
    void _badVideo

    const p2 = multiKind()
    const imgModel = p2.image("img-1", { native: { quality: "high" } })
    expect(imgModel.kind).toBe("image")

    // @ts-expect-error cannot pass image model into language ai.request
    const _badReq = (): void => { ai.request({ model: imgModel, prompt: "fail" }) }
    void _badReq
  })
})
