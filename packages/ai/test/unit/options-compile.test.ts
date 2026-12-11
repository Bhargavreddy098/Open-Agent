import { describe, expect, test } from "bun:test"
import { AIError, Api, InvalidRequest, Provider, StreamEvent, ai } from "../../src/index.ts"
import { compileRequestInternal } from "../../src/core/request.ts"

interface TestNative extends Record<string, unknown> {
  readonly temperature?: number
  readonly customFlag?: boolean
}

describe("Option precedence layering & request compilation", () => {
  test("layers portable -> affinity -> native -> http strictly in order and redacts Secret in compiled headers", () => {
    const api = Api.make<"language", TestNative>({
      name: "test-api",
      kind: "language",
      baseURL: "https://api.example.local/v1",
      query: { apiVersion: "1" },
      options: { customFlag: false, temperature: 0.1 },
      http: {
        headers: { "x-source": "api", "x-shared": "from-api" },
      },
      async *stream() {
        yield StreamEvent.finish({ reason: "stop" })
      },
    })

    const provider = Provider.make({
      id: "acme",
      auth: Provider.apiKey("ACME_TEST_KEY", { header: "x-api-key", prefix: "Key " }),
      apis: { language: api },
    })

    const model = provider({
      apiKey: "super-secret-token",
      headers: { "x-shared": "from-provider", "x-provider": "1" },
    }).model("acme-1", {
      native: { temperature: 0.4 },
      headers: { "x-shared": "from-model" },
    })

    const req = ai.request({
      model,
      system: "Be brief",
      prompt: "Hello",
      temperature: 0.2,
      maxTokens: 128,
      affinity: "conv-42",
      native: { temperature: 0.6, customFlag: true },
      http: {
        headers: { "x-shared": "from-request" },
        query: { trace: true },
        body: { temperature: 0.9, rawOverlay: "wins" },
        timeout: 5_000,
      },
    })

    expect(req.cache).toBe("auto")

    const compiled = compileRequestInternal(req)
    expect(compiled.headers["x-api-key"]).toBe("Key <redacted>")
    expect(compiled.headers["x-source"]).toBe("api")
    expect(compiled.headers["x-provider"]).toBe("1")
    expect(compiled.headers["x-shared"]).toBe("from-request")
    expect(compiled.query).toEqual({ apiVersion: "1", trace: true })
    expect(compiled.timeout).toBe(5_000)

    // Strict precedence: portable(0.2) < model.native(0.4) < request.native(0.6) < http.body(0.9)
    expect(compiled.body.temperature).toBe(0.9)
    expect(compiled.body.maxTokens).toBe(128)
    expect(compiled.body.affinity).toBe("conv-42")
    expect(compiled.body.customFlag).toBe(true)
    expect(compiled.body.rawOverlay).toBe("wins")
    expect(compiled.body.cache).toBe("auto")
  })

  test("supports cache: 'none' and granular cache policy, and rejects prompt + messages together", () => {
    const api = Api.make({
      name: "test-api",
      kind: "language",
      baseURL: "https://api.example.local/v1",
      async *stream() {
        yield StreamEvent.finish({ reason: "stop" })
      },
    })
    const model = Provider.make({ id: "p", apis: { language: api } })().model("m1")

    expect(ai.request({ model, prompt: "hi", cache: "none" }).cache).toBe("none")
    expect(ai.request({ model, prompt: "hi", cache: { tools: false, ttl: "1h" } }).cache).toEqual({
      tools: false,
      ttl: "1h",
    })

    let caught: unknown
    try {
      ai.request({
        model,
        prompt: "hi",
        messages: [{ role: "user", content: [{ type: "text", text: "hi" }] }],
      })
    } catch (error: unknown) {
      caught = error
    }
    expect(caught).toBeInstanceOf(AIError)
    expect((caught as AIError).details.kind).toBe("invalid-request")
    expect((caught as AIError).reason).toBeInstanceOf(InvalidRequest)
    expect((caught as AIError).isRetryable).toBe(false)
  })

  test("normalizes Content-Type to a single canonical application/json header across mixed-case overrides", () => {
    const api = Api.make({
      name: "test-api",
      kind: "language",
      baseURL: "https://api.example.local/v1",
      http: {
        headers: { "content-type": "text/plain; charset=utf-8" },
      },
      async *stream() {
        yield StreamEvent.finish({ reason: "stop" })
      },
    })
    const model = Provider.make({ id: "p", apis: { language: api } })({
      headers: { "CONTENT-TYPE": "application/octet-stream" },
    }).model("m1")

    const req = ai.request({
      model,
      prompt: "Normalize headers",
      http: {
        headers: { "content-Type": "application/json; charset=utf-8" },
      },
    })

    const compiled = compileRequestInternal(req)
    const contentTypeKeys = Object.keys(compiled.headers).filter(
      (k) => k.toLowerCase() === "content-type",
    )
    expect(contentTypeKeys).toEqual(["Content-Type"])
    expect(compiled.headers["Content-Type"]).toBe("application/json")
  })
})
