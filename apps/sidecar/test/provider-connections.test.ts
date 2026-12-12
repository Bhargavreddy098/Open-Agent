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
