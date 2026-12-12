import { Secret } from "@openagent/ai"
import type { SidecarSecretVault } from "../secret-vault.ts"
import type { BifrostManagementClient } from "./bifrost/index.ts"
import type { ConnectionStore, CredentialRef, ProviderConnectionInput, ProviderConnectionRecord as Row,
  PublicProviderConnection } from "./connection-contracts.ts"

type Gateway = Pick<BifrostManagementClient, "listProviders" | "createProvider" | "createCustomProvider" |
  "verifyEndpoint" | "createKey" | "discoverModels" | "createScopedVirtualKey" | "syncVirtualKeyPermissions" | "revokeOwned">

export class ConnectionConflict extends Error {}
export class ConnectionMissing extends Error {}

function metadata(r: Row): PublicProviderConnection {
  const { id, providerId, displayName, kind, status, modelIds } = r
  return { id, providerId, displayName, kind, status, modelIds,
    ...(r.stale ? { stale: true } : {}), ...(r.pending ? { cleanupPending: true } : {}) }
}

function reference({ upstreamKeyName, upstreamKeyId, virtualKeyId }: CredentialRef): CredentialRef {
  return { upstreamKeyName, ...(upstreamKeyId ? { upstreamKeyId } : {}), ...(virtualKeyId ? { virtualKeyId } : {}) }
}

export class ProviderConnectionService {
  private readonly busy = new Set<string>()
  constructor(private readonly store: ConnectionStore, private readonly gateway: Gateway,
    private readonly vault: SidecarSecretVault) {}

  private async exclusive<T>(id: string, run: () => Promise<T>) {
    if (this.busy.has(id)) throw new ConnectionConflict()
    this.busy.add(id)
    try { return await run() } finally { this.busy.delete(id) }
  }

  private read(id: string) {
    const row = this.store.get(id)
    if (!row) throw new ConnectionMissing()
    return row
  }

  private save(row: Row) {
    const updated = { ...row, updatedAt: Date.now() }
    this.store.update(updated)
    return updated
  }

  listConnections() { return this.store.list().map(metadata) }
  getConnection(id: string) { return metadata(this.read(id)) }

  async connect(input: ProviderConnectionInput) {
    const { apiKey, providerId, displayName, baseURL, customBaseProvider } = input
    const previous = this.store.list().find(r => r.providerId === providerId)
    if (previous && previous.status !== "disconnected") throw new ConnectionConflict()
    const id = previous?.id ?? crypto.randomUUID()
    return this.exclusive(id, async () => {
      const row: Row = { id, providerId, displayName, kind: customBaseProvider ? "custom" : "builtin",
        ...(baseURL ? { baseURL } : {}), ...(customBaseProvider ? { customBaseProvider } : {}),
        upstreamKeyName: "openagent-" + crypto.randomUUID(), status: "connecting", modelIds: [],
        createdAt: Date.now(), updatedAt: Date.now() }
      if (previous) this.store.update(row)
      else this.store.insert(row)
      try {
        const exists = (await this.gateway.listProviders()).some(p => p.name === providerId)
        if (!exists) {
          if (customBaseProvider && baseURL) {
            await this.gateway.createCustomProvider({ provider: providerId, baseProvider: customBaseProvider, baseURL })
          } else await this.gateway.createProvider({ provider: providerId, ...(baseURL ? { baseURL } : {}) })
        }
        return await this.provision(row, apiKey)
      } catch (error) {
        this.save({ ...this.read(id), status: "recovery-required" })
        throw error
      }
    })
  }

  private async provision(row: Row, apiKey: Secret) {
    const provider = row.providerId
    const rotating = !!row.pending
    let ref = reference(row.pending ?? row)
    const checkpoint = (patch: Partial<CredentialRef>) => {
      ref = { ...ref, ...patch }
      this.save(rotating ? { ...row, pending: ref } : { ...row, ...ref })
    }
    await this.gateway.verifyEndpoint(provider, row.baseURL, row.customBaseProvider)
    const key = await this.gateway.createKey({ provider, name: ref.upstreamKeyName, apiKey })
    checkpoint({ upstreamKeyId: key.id })
    if (!key.enabled) throw new Error("Key disabled")
    const scope = { provider, keyId: key.id }
    const modelIds = (await this.gateway.discoverModels(scope)).map(m => m.id)
    if (!modelIds.length) throw new Error("No accessible models")
    const vk = await this.gateway.createScopedVirtualKey({ ...scope, modelIds })
    checkpoint({ virtualKeyId: vk.id })
    await this.vault.setSecret(ref.upstreamKeyName, { apiKey: Secret.value(vk.secret) })
    const next = this.save({ ...row, ...ref, status: "connected", modelIds, stale: false,
      ...(rotating ? { pending: reference(row) } : {}) })
    return metadata(next)
  }

  async rotate(id: string, apiKey: Secret) {
    return this.exclusive(id, async () => {
      const row = this.read(id)
      if (row.status !== "connected" || row.pending || !Secret.value(apiKey).trim()) throw new ConnectionConflict()
      const staged = this.save({ ...row, pending: { upstreamKeyName: "openagent-" + crypto.randomUUID() } })
      try {
        await this.provision(staged, apiKey)
      } catch (error) {
        await this.cleanupPending(this.read(id))
        throw error
      }
      return metadata(await this.cleanupPending(this.read(id)))
    })
  }

  private async revoke(provider: string, ref: CredentialRef) {
    await this.gateway.revokeOwned(provider, ref.upstreamKeyName, ref.upstreamKeyId, ref.virtualKeyId)
    await this.vault.deleteSecret(ref.upstreamKeyName)
  }

  private async cleanupPending(row: Row) {
    const { pending, ...rest } = row
    if (!pending) return row
    await this.revoke(row.providerId, pending)
    return this.save(rest)
  }

  async refreshModels(id: string) {
    return this.exclusive(id, async () => {
      const row = this.read(id)
      if (row.status !== "connected" || !row.upstreamKeyId || !row.virtualKeyId) throw new ConnectionConflict()
      const scope = { provider: row.providerId, keyId: row.upstreamKeyId }
      try {
        const modelIds = (await this.gateway.discoverModels(scope)).map(m => m.id)
        await this.gateway.syncVirtualKeyPermissions({ ...scope, modelIds, virtualKeyId: row.virtualKeyId })
        return metadata(this.save({ ...row, modelIds, stale: false }))
      } catch (error) {
        this.save({ ...row, stale: true })
        throw error
      }
    })
  }

  async resolveCredential(id: string, model: string) {
    const row = this.read(id)
    if (row.status !== "connected" || row.stale || !row.modelIds.includes(model)) throw new ConnectionConflict()
    const key = (await this.vault.getSecret(row.upstreamKeyName))?.apiKey
    const current = this.read(id)
    if (!key?.trim() || current.status !== "connected" || current.stale ||
      current.virtualKeyId !== row.virtualKeyId || !current.modelIds.includes(model)) throw new ConnectionConflict()
    return { providerId: row.providerId, apiKey: Secret.make(key) }
  }

  async disconnect(id: string) {
    return this.exclusive(id, async () => {
      const original = this.read(id)
      if (original.status === "disconnected") return metadata(original)
      const row = this.save({ ...original, status: "disconnecting" })
      await this.revoke(row.providerId, row)
      const cleaned = await this.cleanupPending(row)
      return metadata(this.save({ ...cleaned, status: "disconnected", modelIds: [], stale: false }))
    })
  }

  async recoverConnection(id: string) {
    const row = this.read(id)
    if (row.status === "connected") return this.exclusive(id, async () => metadata(await this.cleanupPending(row)))
    return this.disconnect(id)
  }
}
