import { expect, test } from "bun:test"
import { AI } from "@openagent/ai"
import { createSidecarApp } from "../../src/server.ts"
import { fixture, input } from "./connection-fixture.ts"

test("authenticated connection routes validate, deduplicate, refresh and revoke without leaking secrets", async () => {
  const f = fixture()
  const seen: string[] = []
  const client = AI.make({ fetch: Object.assign(async (_: Parameters<typeof fetch>[0], init?: RequestInit) => {
    const request = _ instanceof Request ? _ : new Request(String(_), init)
    seen.push(request.headers.get("x-bf-vk") + ":" + (await request.json() as { model: string }).model)
    return new Response("{}", { status: 400 })
  }, { preconnect() {} }) })
  const app = createSidecarApp({ token: "fixture", client, connections: f.service,
    resolverOptions: { env: { BIFROST_BASE_URL: "https://gateway.invalid/v1", BIFROST_VIRTUAL_KEY: "shared" } } })
  const path = "/v1/provider-connections"
  const send = (suffix = "", method = "GET", body?: unknown, token = "fixture") =>
    app(new Request("http://localhost" + (suffix.startsWith("/v1/") ? suffix : path + suffix), {
      method, headers: { Authorization: "Bearer " + token }, ...(body ? { body: JSON.stringify(body) } : {}),
    }))
  try {
    expect((await send("", "POST", input, "bad")).status).toBe(401)
    for (const body of [{}, { ...input, providerId: "azure" }, { ...input, baseURL: "http://unsafe" },
      { ...input, path: "db" }, { ...input, providerId: "custom" }]) expect((await send("", "POST", body)).status).toBe(400)
    const custom = { ...input, providerId: "tokenrouter", customBaseProvider: "openai", baseURL: "https://example.com" }
    const response = await send("", "POST", custom)
    expect(response.status).toBe(201)
    const row = await response.json() as { id: string }
    expect(JSON.stringify(row)).not.toContain("private")
    expect((await send("", "POST", custom)).status).toBe(409)
    expect(f.state.serial).toBe(1)
    expect(await (await send()).text()).not.toContain("private")
    const prefix = "/" + row.id
    expect(await (await send(prefix + "/models")).text()).toContain("deepseek/model-a")
    for (const route of ["/v1/chat/stream", "/v1/agent/run"]) {
      const target = { connectionId: row.id, model: "deepseek/model-a", prompt: "hello" }
      expect((await send(route, "POST", { ...target, model: "other" })).status).toBe(403)
      await (await send(route, "POST", target)).text()
    }
    expect(seen).toEqual(Array(2).fill("sk-bf-private-1:tokenrouter/deepseek/model-a"))
    f.state.models = ["another"]
    expect(await (await send(prefix + "/models/refresh", "POST")).text()).toContain("another")
    expect((await send(prefix, "DELETE")).status).toBe(200)
    expect(f.keys.size + f.virtual.size).toBe(0)
    expect((await send(prefix + "/delete", "POST")).status).toBe(200)
    expect(await (await send()).json()).toEqual({ connections: [] })
    expect(f.providers.has("tokenrouter")).toBe(false)
  } finally { await client.dispose(); f.store.close() }
})
