import { describe, expect, test } from "bun:test"
import { inspect } from "node:util"
import { Api, Provider, Secret, StreamEvent } from "../../src/index.ts"
import { compileRequestInternal } from "../../src/core/request.ts"

describe("Secret redaction & lazy request-time credential resolution", () => {
  test("redacts Secret in String, template literals, JSON.stringify, and util.inspect/console.log", () => {
    const raw = "sk-super-secret-value-999"
    const secret = Secret.make(raw)

    expect(String(secret)).toBe("<redacted>")
    expect(`${secret}`).toBe("<redacted>")
    expect(JSON.stringify({ apiKey: secret })).toBe('{"apiKey":"<redacted>"}')
    expect(inspect(secret)).toBe("<redacted>")
    expect(Object.keys(secret)).toEqual([])
    expect(Secret.value(secret)).toBe(raw)
  })

  test("resolves env credentials lazily at request time, supports apiKey: false, and allows request override", () => {
    const envPrimary = "OPENAGENT_TEST_PRIMARY_KEY"
    const envFallback = "OPENAGENT_TEST_FALLBACK_KEY"
    const prevPrimary = process.env[envPrimary]
    const prevFallback = process.env[envFallback]

    delete process.env[envPrimary]
    delete process.env[envFallback]

    try {
      const api = Api.make({
        name: "echo",
        kind: "language",
        baseURL: "https://echo.example.local/v1",
        async *stream() {
          yield StreamEvent.finish({ reason: "stop" })
        },
      })
      const provider = Provider.make({
        id: "lazy-prov",
        auth: Provider.apiKey([envPrimary, envFallback]),
        apis: { language: api },
      })

      // Constructing provider and model reads nothing from env
      const model = provider().model("m1")
      expect(model.apiKey).toBeUndefined()

      // Set fallback key AFTER model construction
      process.env[envFallback] = "fallback-token"
      const compiled1 = compileRequestInternal(
        { model, messages: [{ role: "user", content: [{ type: "text", text: "hi" }] }], cache: "auto" },
        { redactSecrets: false },
      )
      expect(compiled1.headers.authorization).toBe("Bearer fallback-token")

      // Primary key takes precedence dynamically on next request
      process.env[envPrimary] = "primary-token"
      const compiled2 = compileRequestInternal(
        { model, messages: [{ role: "user", content: [{ type: "text", text: "hi" }] }], cache: "auto" },
        { redactSecrets: false },
      )
      expect(compiled2.headers.authorization).toBe("Bearer primary-token")

      // Request-level apiKey overrides provider/env
      const compiled3 = compileRequestInternal(
        {
          model,
          apiKey: "request-override-token",
          messages: [{ role: "user", content: [{ type: "text", text: "hi" }] }],
          cache: "auto",
        },
        { redactSecrets: false },
      )
      expect(compiled3.headers.authorization).toBe("Bearer request-override-token")

      // apiKey: false skips env lookup and sends no auth header
      const noAuthModel = provider({ apiKey: false }).model("m1")
      const compiled4 = compileRequestInternal(
        { model: noAuthModel, messages: [{ role: "user", content: [{ type: "text", text: "hi" }] }], cache: "auto" },
        { redactSecrets: false },
      )
      expect(compiled4.headers.authorization).toBeUndefined()
    } finally {
      if (prevPrimary === undefined) delete process.env[envPrimary]
      else process.env[envPrimary] = prevPrimary
      if (prevFallback === undefined) delete process.env[envFallback]
      else process.env[envFallback] = prevFallback
    }
  })
})
