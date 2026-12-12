import { expect, test } from "bun:test"
import { createSidecarApp } from "../src/server.ts"

test("authenticated discovery uses only Bifrost and rejects legacy management and inference", async () => {
  const env = { BIFROST_BASE_URL: "https://gateway.invalid/v1", BIFROST_VIRTUAL_KEY: "fixture-secret" }
  let calls = 0
  const app = createSidecarApp({
    token: "test",
    resolverOptions: { env },
    fetchImpl: Object.assign(async (url: Parameters<typeof fetch>[0], init?: RequestInit) => {
      calls++
      expect(String(url)).toBe(env.BIFROST_BASE_URL + "/models")
      expect(new Headers(init?.headers).get("x-bf-vk")).toBe(env.BIFROST_VIRTUAL_KEY)
      return Response.json({ data: [{ id: "custom/model", key: env.BIFROST_VIRTUAL_KEY }] })
    }, { preconnect() {} }),
  })
  const send = (path: string, body?: object) => app(new Request("http://localhost/v1/" + path, {
    headers: { Authorization: "Bearer test", "Content-Type": "application/json" },
    ...(body ? { method: "POST", body: JSON.stringify(body) } : {}),
  }))
  const list = await (await send("providers")).text()
  expect(list).toContain("bifrost")
  expect(list).not.toContain(env.BIFROST_VIRTUAL_KEY)
  for (const path of ["providers/openai/connect", "providers/google/oauth/start", "providers/openai/device/start", "plugins"]) {
    expect((await send(path, {})).status).toBe(404)
  }
  for (const path of ["chat/stream", "agent/run"]) {
    for (const override of [{ provider: "openai" }, { baseURL: env.BIFROST_BASE_URL }, { baseURL: "https://other.invalid" }]) {
      expect((await send(path, { prompt: "hi", model: "test", ...override })).status).toBe(400)
    }
  }
  expect(calls).toBe(0)
  const catalog = await (await send("providers/bifrost/models")).text()
  expect(catalog).toContain("custom/model")
  expect(catalog).not.toContain(env.BIFROST_VIRTUAL_KEY)
  expect(calls).toBe(1)
})
