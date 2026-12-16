import { expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { Secret } from "@openagent/ai"
import { ProviderConnectionService } from "../src/gateway/connection-service.ts"
import { SqliteConnectionStore } from "../src/gateway/connection-store.ts"
import { parseConnection } from "../src/gateway/connection-schemas.ts"
import { fixture, input } from "./connection-fixture.ts"

test("restart preserves metadata and scoped access without persisting secrets", async () => {
  const dir = mkdtempSync(join(tmpdir(), "connections-"))
  const path = join(dir, "db")
  const f = fixture(path)
  try {
    const row = await f.service.connect(parseConnection(input))
    expect(row.modelIds).toEqual(f.state.models)
    expect(JSON.stringify(f.store.list())).not.toContain("private")
    expect(JSON.stringify(row)).not.toContain("Key")
    await expect(f.service.connect(parseConnection(input))).rejects.toThrow()
    f.store.close()
    const db = new SqliteConnectionStore(path)
    try {
      const service = new ProviderConnectionService(db, f.gateway, f.vault)
      expect(service.getConnection(row.id)).toEqual(row)
      expect(Secret.value((await service.resolveCredential(row.id, "deepseek/model-a")).apiKey)).toBe("sk-bf-private-1")
      await expect(service.resolveCredential(row.id, "missing")).rejects.toThrow()
      f.state.models = ["replacement"]
      await service.refreshModels(row.id)
      await expect(service.resolveCredential(row.id, "deepseek/model-a")).rejects.toThrow()
      await f.vault.deleteSecret(db.get(row.id)?.upstreamKeyName ?? "")
      await expect(service.resolveCredential(row.id, "replacement")).rejects.toThrow()
    } finally { db.close() }
  } finally { f.store.close(); rmSync(dir, { recursive: true, force: true }) }
})

for (const failure of ["discovery", "vault", "lost response"]) {
  test(failure + " leaves a recoverable intent", async () => {
    const f = fixture()
    if (failure === "discovery") f.state.models = []
    if (failure === "vault") f.vault.setSecret = async () => { throw new Error() }
    if (failure === "lost response") f.state.loseResponse = true
    await expect(f.service.connect(parseConnection(input))).rejects.toThrow()
    const row = f.service.listConnections()[0]
    expect(row?.status).toBe("recovery-required")
    await f.service.recoverConnection(row?.id ?? "")
    expect(f.keys.size + f.virtual.size).toBe(0)
    f.store.close()
  })
}

test("rotation preserves old credentials on failure and partial disconnect blocks inference", async () => {
  const f = fixture()
  const { id } = await f.service.connect(parseConnection(input))
  f.state.models = []
  await expect(f.service.rotate(id, Secret.make("bad"))).rejects.toThrow()
  expect(Secret.value((await f.service.resolveCredential(id, "deepseek/model-a")).apiKey)).toBe("sk-bf-private-1")
  f.state.models = ["new"]
  await f.service.rotate(id, Secret.make("good"))
  expect(f.keys.size).toBe(1)
  expect(f.virtual.size).toBe(1)
  f.state.failDelete = true
  await expect(f.service.disconnect(id)).rejects.toThrow()
  await expect(f.service.resolveCredential(id, "new")).rejects.toThrow()
  f.state.failDelete = false
  expect((await f.service.recoverConnection(id)).status).toBe("disconnected")
  expect(f.keys.size + f.virtual.size).toBe(0)
  expect(f.providers.size).toBe(1)
  f.store.close()
})

test("existing provider endpoint mismatch blocks upstream registration", async () => {
  const f = fixture()
  f.providers.set("openai", { name: "openai", network_config: { base_url: "https://other.example" } })
  await expect(f.service.connect(parseConnection(input))).rejects.toThrow()
  expect(f.state.serial).toBe(0)
  f.store.close()
})

test("reconnecting a custom provider with an updated baseURL updates Bifrost and succeeds", async () => {
  const f = fixture()
  f.providers.set("tokenrouter", {
    name: "tokenrouter",
    network_config: { base_url: "https://api.tokenrouter.com" },
    custom_provider_config: { base_provider_type: "openai" },
    concurrency_and_buffer_size: { concurrency: 1000, buffer_size: 5000 },
  })
  const row = await f.service.connect(
    parseConnection({
      providerId: "tokenrouter",
      displayName: "TokenRouter",
      baseURL: "https://api.tokenrouter.com/v1",
      customBaseProvider: "openai",
      apiKey: "private-upstream",
    }),
  )
  expect(row.status).toBe("connected")
  expect(row.modelIds).toEqual(f.state.models)
  const stored = f.providers.get("tokenrouter") as { network_config?: { base_url?: string } }
  expect(stored.network_config?.base_url).toBe("https://api.tokenrouter.com/v1")
  f.store.close()
})

test("deleteConnection revokes credentials, removes custom providers from Bifrost, and deletes the record", async () => {
  const f = fixture()
  const custom = await f.service.connect(
    parseConnection({
      providerId: "tokenrouter",
      displayName: "TokenRouter",
      baseURL: "https://api.tokenrouter.com/v1",
      customBaseProvider: "openai",
      apiKey: "private-upstream",
    }),
  )
  expect(f.providers.has("tokenrouter")).toBe(true)
  await f.service.deleteConnection(custom.id)
  expect(f.service.listConnections()).toEqual([])
  expect(f.providers.has("tokenrouter")).toBe(false)
  expect(f.keys.size + f.virtual.size).toBe(0)

  const builtin = await f.service.connect(parseConnection(input))
  await f.service.deleteConnection(builtin.id)
  expect(f.service.listConnections()).toEqual([])
  expect(f.providers.has("openai")).toBe(true)
  expect(f.keys.size + f.virtual.size).toBe(0)
  f.store.close()
})

test("a refresh that discovers no models keeps the previous catalog and permissions", async () => {
  const f = fixture()
  const { id } = await f.service.connect(parseConnection(input))
  f.state.models = []
  await expect(f.service.refreshModels(id)).rejects.toThrow("No accessible models")
  const row = f.service.getConnection(id)
  expect(row.modelIds).toEqual(["deepseek/model-a"])
  expect(row.stale).toBe(true)
  const stored = [...f.virtual.values()][0] as { provider_configs: [{ allowed_models: string[] }] }
  expect(stored.provider_configs[0].allowed_models).toEqual(["deepseek/model-a"])
  f.store.close()
})
