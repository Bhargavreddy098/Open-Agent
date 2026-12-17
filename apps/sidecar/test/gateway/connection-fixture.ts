import { InMemorySecretVault } from "../../src/storage/vault.ts"
import { BifrostManagementClient } from "../../src/gateway/bifrost/index.ts"
import { Secret } from "@openagent/ai"
import { ProviderConnectionService } from "../../src/gateway/connections/service.ts"
import { SqliteConnectionStore } from "../../src/gateway/connections/store.ts"

export const input = { providerId: "openai", displayName: "My OpenAI", apiKey: "private-upstream" }
export const testEgressProxyUrl = "http://openagent:fixture-token@host.docker.internal:4100"

export function fixture(
  path = ":memory:",
  gatewayIdentity?: string,
  egressProxyUrl = testEgressProxyUrl,
) {
  const keys = new Map<string, { id: string; name: string; enabled: boolean }>()
  const virtual = new Map<string, Record<string, unknown>>()
  const providers = new Map<string, Record<string, unknown>>()
  const state = { models: ["deepseek/model-a"], failDelete: false, loseResponse: false, serial: 0 }
  async function respond(request: Request) {
    const url = new URL(request.url)
    const route = url.pathname
    const method = request.method
    const id = route.split("/").at(-1) ?? ""
    const json = Response.json
    if (method === "DELETE") {
      if (state.failDelete) return new Response(null, { status: 500 })
      if (route.includes("virtual-keys")) virtual.delete(id)
      else if (route.startsWith("/api/providers/") && !route.includes("/keys")) providers.delete(id)
      else keys.delete(id)
      return new Response(null, { status: 204 })
    }
    if (route === "/api/providers") {
      if (method === "GET") return json({ providers: [...providers.values()] })
      const config = await request.json() as { provider: string }
      const provider = { ...config, name: config.provider }
      providers.set(provider.name, provider)
      return json(provider)
    }
    if (method === "PUT" && route.startsWith("/api/providers/") && providers.has(id)) {
      const body = await request.json() as Record<string, unknown>
      const provider = { ...body, name: id }
      providers.set(id, provider)
      return json(provider)
    }
    if (id === "keys") {
      if (method === "GET") return json({ keys: [...keys.values()] })
      const { name } = await request.json() as { name: string }
      const key = { id: "key-" + ++state.serial, name, enabled: true }
      keys.set(key.id, key)
      if (state.loseResponse) throw new Error("private-upstream")
      return json(key)
    }
    if (id === "refresh-models") return json({ ...keys.get(route.split("/").at(-2) ?? ""), status: "success" })
    if (route === "/api/models") return json({ total: state.models.length, models: state.models.map(name =>
      ({ name, provider: url.searchParams.get("provider"), accessible_by_keys: [url.searchParams.get("keys")] })) })
    if (route.startsWith("/api/governance/virtual-keys")) {
      if (method === "GET") {
        if (id === "virtual-keys") return json({ virtual_keys: [...virtual.values()].filter(v => v.name === url.searchParams.get("search")) })
        return virtual.has(id) ? json({ virtual_key: virtual.get(id) }) : new Response(null, { status: 404 })
      }
      const body = await request.json() as { provider_configs: [{ provider: string; key_ids: [string] }] }
      const config = body.provider_configs[0]
      const key = { ...body, id: method === "PUT" ? id : "vk-" + state.serial, value: "sk-bf-private-" + state.serial,
        provider_configs: [{ ...config, id: 1, allow_all_keys: false, keys: [{ key_id: config.key_ids[0], provider: config.provider }] }] }
      virtual.set(key.id, key)
      return json({ virtual_key: key })
    }
    if (providers.has(id)) return json(providers.get(id))
    return new Response(null, { status: 404 })
  }
  const vault = new InMemorySecretVault()
  const store = new SqliteConnectionStore(path)
  const gateway = new BifrostManagementClient({ baseURL: "http://localhost", username: "fixture",
    password: Secret.make("private-management"), fetchImpl: Object.assign(async (url: Parameters<typeof fetch>[0], init?: RequestInit) =>
      respond(new Request(String(url), init)), { preconnect() {} }) })
  const service = new ProviderConnectionService(
    store,
    gateway,
    vault,
    gatewayIdentity ? { kind: "managed", id: gatewayIdentity } : { kind: "external" },
    egressProxyUrl,
  )
  return { service, store, vault, gateway, keys, virtual, state, providers, respond }
}
