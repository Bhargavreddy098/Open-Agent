import { expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { Secret } from "@openagent/ai"
import { ProviderConnectionService } from "../../src/gateway/connections/service.ts"
import { SqliteConnectionStore } from "../../src/gateway/connections/store.ts"
import { parseConnection } from "../../src/gateway/connections/schemas.ts"
import { fixture, input, testEgressProxyUrl } from "./connection-fixture.ts"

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

test("managed gateway identity binds connection credentials across restart and blocks reuse on another gateway", async () => {
  const dir = mkdtempSync(join(tmpdir(), "connections-gateway-"))
  const path = join(dir, "db")
  const gatewayA = "a".repeat(32)
  const gatewayB = "b".repeat(32)
  const f = fixture(path, gatewayA)
  try {
    const row = await f.service.connect(parseConnection(input))
    expect(f.store.get(row.id)?.gatewayId).toBe(gatewayA)
    await expect(f.service.resolveCredential(row.id, "deepseek/model-a")).resolves.toBeDefined()
    f.store.close()

    const restartedStore = new SqliteConnectionStore(path)
    try {
      const restarted = new ProviderConnectionService(
        restartedStore,
        f.gateway,
        f.vault,
        { kind: "managed", id: gatewayA },
        testEgressProxyUrl,
      )
      await expect(restarted.resolveCredential(row.id, "deepseek/model-a")).resolves.toBeDefined()

      const otherGateway = new ProviderConnectionService(
        restartedStore,
        f.gateway,
        f.vault,
        { kind: "managed", id: gatewayB },
        testEgressProxyUrl,
      )
      await expect(otherGateway.resolveCredential(row.id, "deepseek/model-a")).rejects.toThrow()
      await expect(otherGateway.refreshModels(row.id)).rejects.toThrow()
      await expect(otherGateway.rotate(row.id, Secret.make("rotated"))).rejects.toThrow()
      await expect(otherGateway.recoverConnection(row.id)).rejects.toThrow()
      const disconnected = await otherGateway.disconnect(row.id)
      expect(disconnected.status).toBe("disconnected")
      expect(f.keys.size).toBe(1)
      expect(f.virtual.size).toBe(1)

      const rebound = await otherGateway.connect(parseConnection(input))
      expect(restartedStore.get(rebound.id)?.gatewayId).toBe(gatewayB)
      await expect(otherGateway.resolveCredential(rebound.id, "deepseek/model-a")).resolves.toBeDefined()
      await expect(restarted.resolveCredential(rebound.id, "deepseek/model-a")).rejects.toThrow()
    } finally {
      restartedStore.close()
    }
  } finally {
    f.store.close()
    rmSync(dir, { recursive: true, force: true })
  }
})

test("managed legacy records without gateway metadata require explicit recovery", async () => {
  const dir = mkdtempSync(join(tmpdir(), "connections-legacy-"))
  const path = join(dir, "db")
  const gatewayA = "a".repeat(32)
  const legacy = fixture(path)
  try {
    const row = await legacy.service.connect(parseConnection(input))
    legacy.store.close()
    const db = new SqliteConnectionStore(path)
    try {
      const managed = new ProviderConnectionService(
        db,
        legacy.gateway,
        legacy.vault,
        { kind: "managed", id: gatewayA },
        testEgressProxyUrl,
      )
      expect(managed.getConnection(row.id).status).toBe("recovery-required")
      await expect(managed.resolveCredential(row.id, "deepseek/model-a")).rejects.toThrow()
      await expect(managed.refreshModels(row.id)).rejects.toThrow()
      await expect(managed.rotate(row.id, Secret.make("rotated"))).rejects.toThrow()
      const recovered = await managed.recoverConnection(row.id)
      expect(recovered.status).toBe("disconnected")
      expect(legacy.keys.size + legacy.virtual.size).toBe(0)
      const rebound = await managed.connect(parseConnection(input))
      expect(db.get(rebound.id)?.gatewayId).toBe(gatewayA)
    } finally {
      db.close()
    }
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test("external scope cannot reuse or mutate managed gateway connections", async () => {
  const dir = mkdtempSync(join(tmpdir(), "connections-external-"))
  const path = join(dir, "db")
  const gatewayA = "a".repeat(32)
  const managedFixture = fixture(path, gatewayA)
  try {
    const row = await managedFixture.service.connect(parseConnection(input))
    managedFixture.store.close()
    const db = new SqliteConnectionStore(path)
    try {
      const external = new ProviderConnectionService(
        db,
        managedFixture.gateway,
        managedFixture.vault,
        { kind: "external" },
        testEgressProxyUrl,
      )
      await expect(external.resolveCredential(row.id, "deepseek/model-a")).rejects.toThrow()
      await expect(external.refreshModels(row.id)).rejects.toThrow()
      await expect(external.rotate(row.id, Secret.make("rotated"))).rejects.toThrow()
      await expect(external.disconnect(row.id)).rejects.toThrow()
      await expect(external.deleteConnection(row.id)).rejects.toThrow()
      expect(db.get(row.id)?.status).toBe("connected")
    } finally {
      db.close()
    }
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test("restart re-applies the current egress guard proxy before custom provider use", async () => {
  const dir = mkdtempSync(join(tmpdir(), "connections-egress-"))
  const path = join(dir, "db")
  const staleProxy = "http://openagent:stale-token@host.docker.internal:4100"
  const freshProxy = "http://openagent:fresh-token@host.docker.internal:4200"
  const first = fixture(path, undefined, staleProxy)
  try {
    const row = await first.service.connect(
      parseConnection({
        providerId: "tokenrouter",
        displayName: "TokenRouter",
        baseURL: "https://api.tokenrouter.com",
        customBaseProvider: "openai",
        apiKey: "private-upstream",
      }),
    )
    expect(
      (first.providers.get("tokenrouter") as { proxy_config?: unknown }).proxy_config,
    ).toEqual({
      type: "http",
      url: "http://host.docker.internal:4100",
      username: "openagent",
      password: "stale-token",
    })
    first.store.close()
    const db = new SqliteConnectionStore(path)
    try {
      const restarted = new ProviderConnectionService(
        db,
        first.gateway,
        first.vault,
        { kind: "external" },
        freshProxy,
      )
      await expect(restarted.resolveCredential(row.id, "deepseek/model-a")).resolves.toBeDefined()
      expect(
        (first.providers.get("tokenrouter") as { proxy_config?: unknown }).proxy_config,
      ).toEqual({
        type: "http",
        url: "http://host.docker.internal:4200",
        username: "openagent",
        password: "fresh-token",
      })
    } finally {
      db.close()
    }
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
})

test("rejects unauthenticated or malformed egress guard proxy URLs", () => {
  const f = fixture()
  try {
    for (const egressProxyUrl of [
      "http://host.docker.internal:4100",
      "http://openagent@host.docker.internal:4100",
      "http://user:token@host.docker.internal:4100",
      "https://openagent:token@host.docker.internal:4100",
      "http://openagent:token@host.docker.internal:4100/path",
      "http://openagent:token@host.docker.internal:4100?query=1",
      "http://openagent:token@host.docker.internal",
    ]) {
      expect(
        () =>
          new ProviderConnectionService(
            f.store,
            f.gateway,
            f.vault,
            { kind: "external" },
            egressProxyUrl,
          ),
      ).toThrow("Invalid egress guard proxy URL")
    }
  } finally {
    f.store.close()
  }
})

test("invalid managed gateway identity is rejected", () => {
  const f = fixture()
  try {
    expect(
      () =>
        new ProviderConnectionService(
          f.store,
          f.gateway,
          f.vault,
          { kind: "managed", id: "not-a-gateway-id" },
          testEgressProxyUrl,
        ),
    ).toThrow("Invalid managed gateway identity")
  } finally {
    f.store.close()
  }
})
