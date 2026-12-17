import { expect, test } from "bun:test"
import { createSidecarApp } from "../../src/server.ts"

test("retired global-key provider routes are gone and Bifrost is not exposed as a provider", async () => {
  const env = { BIFROST_BASE_URL: "https://gateway.invalid/v1", BIFROST_VIRTUAL_KEY: "fixture-secret" }
  let calls = 0
  const app = createSidecarApp({
    token: "test",
    resolverOptions: { env },
    fetchImpl: Object.assign(async () => {
      calls++
      return Response.json({ data: [] })
    }, { preconnect() {} }),
  })
  const send = (path: string, body?: object) => app(new Request("http://localhost/v1/" + path, {
    headers: { Authorization: "Bearer test", "Content-Type": "application/json" },
    ...(body ? { method: "POST", body: JSON.stringify(body) } : {}),
  }))

  const retired = [
    "providers",
    "providers/bifrost/models",
    "providers/openai/connect",
    "providers/google/oauth/start",
    "providers/openai/device/start",
    "plugins",
  ]
  for (const path of retired) {
    const response = await send(path, path.startsWith("providers") ? undefined : {})
    expect(response.status).toBe(404)
    expect(await response.text()).not.toContain(env.BIFROST_VIRTUAL_KEY)
  }
  expect((await send("providers/bifrost/models/refresh", {})).status).toBe(404)

  for (const path of ["chat/stream", "agent/run"]) {
    for (const override of [{ provider: "openai" }, { baseURL: env.BIFROST_BASE_URL }, { baseURL: "https://other.invalid" }]) {
      expect((await send(path, { prompt: "hi", model: "test", ...override })).status).toBe(400)
    }
  }
  expect(calls).toBe(0)
})
