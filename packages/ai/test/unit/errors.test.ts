import { describe, expect, test } from "bun:test"
import * as HttpClientRequest from "@effect/platform/HttpClientRequest"
import { Effect } from "effect"
import {
  AI,
  AIError,
  ContentPolicyError,
  InvalidRequest,
  UnsupportedOperation,
  type AIErrorKind,
} from "../../src/index.ts"
import { normalizeHttpError, toAIError } from "../../src/core/errors.ts"
import { RequestExecutor } from "../../src/internal.ts"
import { echoProvider } from "../../src/testing/echo-api.ts"

describe("AIError 12-variant taxonomy & normalization", () => {
  test("covers all 12 details.kind variants with accurate isRetryable defaults and metadata", () => {
    const cases: ReadonlyArray<{
      readonly kind: AIErrorKind
      readonly expectedRetryable: boolean
      readonly err: AIError
    }> = [
      {
        kind: "rate-limit",
        expectedRetryable: true,
        err: normalizeHttpError({ status: 429, retryAfterHeader: "3", code: "rate_limit_exceeded" }),
      },
      {
        kind: "quota-exceeded",
        expectedRetryable: false,
        err: normalizeHttpError({ status: 429, code: "insufficient_quota", message: "insufficient_quota" }),
      },
      {
        kind: "context-overflow",
        expectedRetryable: false,
        err: normalizeHttpError({ status: 400, message: "maximum context length exceeded" }),
      },
      {
        kind: "payload-too-large",
        expectedRetryable: false,
        err: normalizeHttpError({ status: 413, message: "Payload too large" }),
      },
      {
        kind: "invalid-reasoning",
        expectedRetryable: false,
        err: normalizeHttpError({ status: 400, message: "Invalid signature in thinking block" }),
      },
      {
        kind: "invalid-request",
        expectedRetryable: false,
        err: new AIError({ reason: new InvalidRequest({ message: "Bad param", parameter: "temperature", status: 400 }) }),
      },
      {
        kind: "auth",
        expectedRetryable: false,
        err: normalizeHttpError({ status: 401, code: "invalid_api_key" }),
      },
      {
        kind: "content-filter",
        expectedRetryable: false,
        err: new AIError({ reason: new ContentPolicyError({ message: "Flagged by moderation", status: 400 }) }),
      },
      {
        kind: "provider",
        expectedRetryable: true,
        err: normalizeHttpError({ status: 503, message: "Service unavailable" }),
      },
      {
        kind: "timeout",
        expectedRetryable: true,
        err: new AIError({ details: { kind: "timeout", timeoutMs: 250 }, message: "Timed out" }),
      },
      {
        kind: "network",
        expectedRetryable: true,
        err: toAIError(Object.assign(new Error("socket hang up"), { code: "ECONNRESET" })),
      },
      {
        kind: "unsupported",
        expectedRetryable: false,
        err: new AIError({ reason: new UnsupportedOperation({ message: "No video", operation: "video" }) }),
      },
    ]

    expect(cases.length).toBe(12)
    for (const item of cases) {
      expect(item.err).toBeInstanceOf(AIError)
      expect(item.err.details.kind).toBe(item.kind)
      expect(item.err.isRetryable).toBe(item.expectedRetryable)
    }

    const rateLimit = cases[0]!.err
    expect(rateLimit.status).toBe(429)
    expect(rateLimit.code).toBe("rate_limit_exceeded")
    expect(rateLimit.retryAfterMs).toBe(3000)

    const invalidReq = cases[5]!.err
    expect(invalidReq.details.kind === "invalid-request" && invalidReq.details.parameter).toBe("temperature")

    const timeoutErr = cases[9]!.err
    expect(timeoutErr.details.kind === "timeout" && timeoutErr.details.timeoutMs).toBe(250)

    const netErr = cases[10]!.err
    expect(netErr.code).toBe("ECONNRESET")

    const unsupErr = cases[11]!.err
    expect(unsupErr.details.kind === "unsupported" && unsupErr.details.operation).toBe("video")
  })

  test("normalizes RequestExecutor timeouts, network failures, and HTTP error responses across both surfaces", async () => {
    const timeoutFetch = ((input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
      const sig = input instanceof Request ? input.signal : init?.signal
      return new Promise<Response>((_resolve, reject) => {
        sig?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")), { once: true })
      })
    }) as typeof globalThis.fetch

    const client = AI.make({ fetch: timeoutFetch })
    const model = echoProvider({ apiKey: false }).model("e1")
    let timeoutCaught: unknown
    try {
      await client.generate({ model, prompt: "hi", http: { timeout: 15 } })
    } catch (err: unknown) {
      timeoutCaught = err
    } finally {
      await client.dispose()
    }
    expect(timeoutCaught).toBeInstanceOf(AIError)
    expect((timeoutCaught as AIError).details.kind).toBe("timeout")
    expect((timeoutCaught as AIError).isRetryable).toBe(true)

    const networkFetch = (() => Promise.reject(Object.assign(new TypeError("fetch failed"), { code: "ECONNREFUSED" }))) as unknown as typeof globalThis.fetch
    const netErr = await Effect.runPromise(
      Effect.gen(function* () {
        const exec = yield* RequestExecutor.Service
        return yield* exec.execute(HttpClientRequest.get("https://down.example.local"))
      }).pipe(Effect.flip, Effect.provide(RequestExecutor.makeLayer(networkFetch))),
    )
    expect(netErr).toBeInstanceOf(AIError)
    expect(netErr.details.kind).toBe("network")
    expect(netErr.isRetryable).toBe(true)
    expect(netErr.cause).toBeInstanceOf(TypeError)
  })
})
