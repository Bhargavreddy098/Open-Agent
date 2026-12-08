import { describe, expect, test } from "bun:test"
import * as HttpClientRequest from "@effect/platform/HttpClientRequest"
import { Effect, Layer, Stream } from "effect"
import { AI, Media as PromiseMedia, StreamEvent as PromiseStreamEvent } from "../../src/index.ts"
import { ai as effectAi, AI as EffectAI, Api, Media as EffectMedia, Provider, StreamEvent, type ApiEffectStreamContext } from "../../src/effect.ts"
import { RequestExecutor, type HttpMiddleware } from "../../src/internal.ts"
import { attachOriginMiddlewareEffect } from "../../src/core/media.ts"
import { echoProvider } from "../../src/testing/echo-api.ts"

describe("RequestExecutor & Promise FetchMiddleware origin isolation", () => {
  test("Effect surface: call-scoped middleware applies to provider requests and same-origin URLs, bypasses 3rd-party URLs, preserves executor-wide middleware", async () => {
    const observed: Array<{ readonly url: string; readonly headers: Record<string, string> }> = []
    const mockFetch = ((input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
      const req =
        input instanceof Request
          ? input
          : new Request(input instanceof URL ? input.toString() : input, init)
      const headers: Record<string, string> = {}
      req.headers.forEach((v, k) => {
        headers[k] = v
      })
      observed.push({ url: req.url, headers })
      if (req.url.endsWith("/echo")) {
        return Promise.resolve(
          new Response(JSON.stringify({ text: "ok" }), {
            status: 200,
            headers: { "content-type": "application/json" },
          }),
        )
      }
      return Promise.resolve(new Response(new Uint8Array([1, 2, 3]), { status: 200 }))
    }) as typeof globalThis.fetch

    const executorWide: HttpMiddleware = (req, next) =>
      next(HttpClientRequest.setHeader(req, "x-executor-wide", "global-1"))

    const callScoped: HttpMiddleware = (req, next) =>
      next(HttpClientRequest.setHeader(req, "x-user-secret", "secret-user-1"))

    const explicitAssetMw: HttpMiddleware = (req, next) =>
      next(HttpClientRequest.setHeader(req, "x-explicit-asset", "asset-token"))

    // Custom API that returns a same-origin Media.url result inside the provider call scope
    const mediaApi = Api.make({
      name: "media-returning",
      kind: "language",
      baseURL: "https://provider.example.local/v1",
      stream: (_request, _model, { execute }: ApiEffectStreamContext) =>
        Stream.unwrap(
          Effect.gen(function* () {
            yield* execute(HttpClientRequest.get("https://provider.example.local/v1/echo"))
            const sameOriginAsset = yield* attachOriginMiddlewareEffect(
              "https://provider.example.local/v1/files/out.bin",
              "application/octet-stream",
            )
            return Stream.fromIterable([
              StreamEvent.media({ asset: sameOriginAsset }),
              StreamEvent.finish({ reason: "stop" }),
            ])
          }),
        ),
    })

    const prov = Provider.make({ id: "prov", apis: { language: mediaApi } })({ apiKey: false })
    const model = prov.model("m1")

    const baseLayer = RequestExecutor.makeLayer(mockFetch)
    const executorLayer = RequestExecutor.middleware(executorWide, baseLayer)
    const appLayer = EffectAI.layer.pipe(Layer.provideMerge(executorLayer))

    const program = Effect.gen(function* () {
      // 1. Inside call-scoped middleware: provider call + same-origin asset + third-party CDN asset
      const thirdPartyAsset = EffectMedia.url("https://cdn.thirdparty.example/presigned.png")
      const explicitAsset = EffectMedia.url("https://files.custom.example/doc.bin", {
        middleware: explicitAssetMw,
      })

      const res = yield* effectAi.generate({ model, prompt: "hi" }).pipe(
        RequestExecutor.withMiddleware(callScoped),
      )
      const mediaPart = res.message.content.find((p) => p.type === "media")
      expect(mediaPart).toBeDefined()
      if (mediaPart && mediaPart.type === "media") {
        yield* mediaPart.media.bytes()
      }

      // Download third-party URL WHILE call-scoped middleware is active in scope
      yield* thirdPartyAsset.bytes().pipe(RequestExecutor.withMiddleware(callScoped))

      // Download explicit-middleware URL WHILE unrelated call-scoped middleware is active
      yield* explicitAsset.bytes().pipe(RequestExecutor.withMiddleware(callScoped))
    })

    await Effect.runPromise(program.pipe(Effect.provide(appLayer)))

    expect(observed.length).toBe(4)

    // 1. Provider endpoint got both executor-wide & call-scoped
    expect(observed[0]?.url).toBe("https://provider.example.local/v1/echo")
    expect(observed[0]?.headers["x-executor-wide"]).toBe("global-1")
    expect(observed[0]?.headers["x-user-secret"]).toBe("secret-user-1")

    // 2. Same-origin provider result URL preserved call-scoped middleware & executor-wide
    expect(observed[1]?.url).toBe("https://provider.example.local/v1/files/out.bin")
    expect(observed[1]?.headers["x-executor-wide"]).toBe("global-1")
    expect(observed[1]?.headers["x-user-secret"]).toBe("secret-user-1")

    // 3. Third-party CDN URL bypassed call-scoped middleware, kept executor-wide
    expect(observed[2]?.url).toBe("https://cdn.thirdparty.example/presigned.png")
    expect(observed[2]?.headers["x-executor-wide"]).toBe("global-1")
    expect(observed[2]?.headers["x-user-secret"]).toBeUndefined()

    // 4. Explicit asset middleware ran alongside executor-wide, without unrelated call-scoped
    expect(observed[3]?.url).toBe("https://files.custom.example/doc.bin")
    expect(observed[3]?.headers["x-executor-wide"]).toBe("global-1")
    expect(observed[3]?.headers["x-explicit-asset"]).toBe("asset-token")
    expect(observed[3]?.headers["x-user-secret"]).toBeUndefined()
  })

  test("Promise surface: AI.make({ middleware }) runs globally while call-scoped { middleware } never leaks to 3rd-party Media.url", async () => {
    const observed: Array<{ readonly url: string; readonly headers: Record<string, string> }> = []
    const mockFetch = ((input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
      const req =
        input instanceof Request
          ? input
          : new Request(input instanceof URL ? input.toString() : input, init)
      const headers: Record<string, string> = {}
      req.headers.forEach((v, k) => {
        headers[k] = v
      })
      observed.push({ url: req.url, headers })
      if (req.url.endsWith("/echo")) {
        return Promise.resolve(
          new Response(JSON.stringify({ text: "promise-ok" }), {
            status: 200,
            headers: { "content-type": "application/json" },
          }),
        )
      }
      return Promise.resolve(new Response(new Uint8Array([9, 8, 7]), { status: 200 }))
    }) as typeof globalThis.fetch

    const client = AI.make({
      fetch: mockFetch,
      middleware: async (request, next) => {
        request.headers.set("x-global", "yes")
        return next(request)
      },
    })

    try {
      const model = echoProvider({ apiKey: false }).model("echo-1")
      await client.generate(
        { model, prompt: "hi" },
        {
          middleware: async (request, next) => {
            request.headers.set("x-call-auth", "secret-token")
            return next(request)
          },
        },
      )

      const thirdParty = PromiseMedia.url("https://cdn.other.example/image.png")
      await client.bytes(thirdParty, {
        middleware: async (request, next) => {
          request.headers.set("x-call-auth", "should-never-leak")
          return next(request)
        },
      })

      const explicit = PromiseMedia.url("https://assets.example/report.pdf", {
        middleware: async (request, next) => {
          request.headers.set("x-asset-auth", "pdf-token")
          return next(request)
        },
      })
      await client.bytes(explicit)
    } finally {
      await client.dispose()
    }

    expect(observed[0]?.headers["x-global"]).toBe("yes")
    expect(observed[0]?.headers["x-call-auth"]).toBe("secret-token")

    expect(observed[1]?.headers["x-global"]).toBe("yes")
    expect(observed[1]?.headers["x-call-auth"]).toBeUndefined()

    expect(observed[2]?.headers["x-global"]).toBe("yes")
    expect(observed[2]?.headers["x-asset-auth"]).toBe("pdf-token")

    void PromiseStreamEvent
  })
})
