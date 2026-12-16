import { Secret } from "@openagent/ai"
import type { SidecarSecretVault } from "../secret-vault.ts"
import type { BifrostManagementClient } from "./bifrost/index.ts"
import type {
  ConnectionStore,
  CredentialRef,
  ProviderConnectionInput,
  ProviderConnectionRecord,
  PublicProviderConnection,
} from "./connection-contracts.ts"

type ManagementGateway = Pick<
  BifrostManagementClient,
  | "listProviders"
  | "createProvider"
  | "createCustomProvider"
  | "updateProvider"
  | "deleteProvider"
  | "verifyEndpoint"
  | "createKey"
  | "discoverModels"
  | "createScopedVirtualKey"
  | "syncVirtualKeyPermissions"
  | "revokeOwned"
>

export class ConnectionConflict extends Error {}
export class ConnectionMissing extends Error {}

const toPublicConnection = (record: ProviderConnectionRecord): PublicProviderConnection => {
  return {
    id: record.id,
    providerId: record.providerId,
    displayName: record.displayName,
    kind: record.kind,
    status: record.status,
    modelIds: record.modelIds,
    ...(record.stale ? { stale: true } : {}),
    ...(record.pending ? { cleanupPending: true } : {}),
  }
}

const cloneCredentialRef = ({
  upstreamKeyName,
  upstreamKeyId,
  virtualKeyId,
}: CredentialRef): CredentialRef => {
  return {
    upstreamKeyName,
    ...(upstreamKeyId ? { upstreamKeyId } : {}),
    ...(virtualKeyId ? { virtualKeyId } : {}),
  }
}

export class ProviderConnectionService {
  private readonly activeOperations = new Set<string>()

  constructor(
    private readonly store: ConnectionStore,
    private readonly gateway: ManagementGateway,
    private readonly vault: SidecarSecretVault,
  ) {}

  private async runExclusive<T>(id: string, operation: () => Promise<T>): Promise<T> {
    if (this.activeOperations.has(id)) {
      throw new ConnectionConflict()
    }
    this.activeOperations.add(id)
    try {
      return await operation()
    } finally {
      this.activeOperations.delete(id)
    }
  }

  private getRecordOrThrow(id: string): ProviderConnectionRecord {
    const record = this.store.get(id)
    if (!record) {
      throw new ConnectionMissing()
    }
    return record
  }

  private saveRecord(record: ProviderConnectionRecord): ProviderConnectionRecord {
    const updated: ProviderConnectionRecord = { ...record, updatedAt: Date.now() }
    this.store.update(updated)
    return updated
  }

  listConnections(): Array<PublicProviderConnection> {
    return this.store.list().map(toPublicConnection)
  }

  getConnection(id: string): PublicProviderConnection {
    return toPublicConnection(this.getRecordOrThrow(id))
  }

  async connect(input: ProviderConnectionInput): Promise<PublicProviderConnection> {
    const { apiKey, providerId, displayName, baseURL, customBaseProvider } = input
    const existing = this.store.list().find((record) => record.providerId === providerId)
    if (existing && existing.status !== "disconnected") {
      throw new ConnectionConflict()
    }

    const id = existing?.id ?? crypto.randomUUID()

    return this.runExclusive(id, async () => {
      const now = Date.now()
      const initialRecord: ProviderConnectionRecord = {
        id,
        providerId,
        displayName,
        kind: customBaseProvider ? "custom" : "builtin",
        ...(baseURL ? { baseURL } : {}),
        ...(customBaseProvider ? { customBaseProvider } : {}),
        upstreamKeyName: `openagent-${crypto.randomUUID()}`,
        status: "connecting",
        modelIds: [],
        createdAt: now,
        updatedAt: now,
      }

      if (existing) {
        this.store.update(initialRecord)
      } else {
        this.store.insert(initialRecord)
      }

      try {
        const gatewayProviders = await this.gateway.listProviders()
        const alreadyRegistered = gatewayProviders.some((item) => item.name === providerId)

        if (!alreadyRegistered) {
          if (customBaseProvider && baseURL) {
            await this.gateway.createCustomProvider({
              provider: providerId,
              baseProvider: customBaseProvider,
              baseURL,
            })
          } else {
            await this.gateway.createProvider({
              provider: providerId,
              ...(baseURL ? { baseURL } : {}),
            })
          }
        } else if (baseURL) {
          await this.gateway.updateProvider({
            provider: providerId,
            baseURL,
            ...(customBaseProvider ? { baseProvider: customBaseProvider } : {}),
          })
        }

        return await this.provisionCredentials(initialRecord, apiKey)
      } catch (error) {
        this.saveRecord({ ...this.getRecordOrThrow(id), status: "recovery-required" })
        throw error
      }
    })
  }

  private async provisionCredentials(
    record: ProviderConnectionRecord,
    apiKey: Secret,
  ): Promise<PublicProviderConnection> {
    const provider = record.providerId
    const isRotating = Boolean(record.pending)
    let activeRef = cloneCredentialRef(record.pending ?? record)

    const checkpoint = (patch: Partial<CredentialRef>) => {
      activeRef = { ...activeRef, ...patch }
      this.saveRecord(
        isRotating
          ? { ...record, pending: activeRef }
          : { ...record, ...activeRef },
      )
    }

    await this.gateway.verifyEndpoint(provider, record.baseURL, record.customBaseProvider)

    const upstreamKey = await this.gateway.createKey({
      provider,
      name: activeRef.upstreamKeyName,
      apiKey,
    })
    checkpoint({ upstreamKeyId: upstreamKey.id })

    if (!upstreamKey.enabled) {
      throw new Error("Key disabled")
    }

    const scope = { provider, keyId: upstreamKey.id }
    const discoveredModels = await this.gateway.discoverModels(scope)
    const modelIds = discoveredModels.map((model) => model.id)

    if (modelIds.length === 0) {
      throw new Error("No accessible models")
    }

    const virtualKey = await this.gateway.createScopedVirtualKey({ ...scope, modelIds })
    checkpoint({ virtualKeyId: virtualKey.id })

    await this.vault.setSecret(activeRef.upstreamKeyName, {
      apiKey: Secret.value(virtualKey.secret),
    })

    const saved = this.saveRecord({
      ...record,
      ...activeRef,
      status: "connected",
      modelIds,
      stale: false,
      ...(isRotating ? { pending: cloneCredentialRef(record) } : {}),
    })

    return toPublicConnection(saved)
  }

  async rotate(id: string, apiKey: Secret): Promise<PublicProviderConnection> {
    return this.runExclusive(id, async () => {
      const record = this.getRecordOrThrow(id)
      if (record.status !== "connected" || record.pending || !Secret.value(apiKey).trim()) {
        throw new ConnectionConflict()
      }

      const staged = this.saveRecord({
        ...record,
        pending: { upstreamKeyName: `openagent-${crypto.randomUUID()}` },
      })

      try {
        await this.provisionCredentials(staged, apiKey)
      } catch (error) {
        await this.cleanupPending(this.getRecordOrThrow(id))
        throw error
      }

      const finalized = await this.cleanupPending(this.getRecordOrThrow(id))
      return toPublicConnection(finalized)
    })
  }

  private async revokeCredentialRef(provider: string, ref: CredentialRef): Promise<void> {
    await this.gateway.revokeOwned(
      provider,
      ref.upstreamKeyName,
      ref.upstreamKeyId,
      ref.virtualKeyId,
    )
    await this.vault.deleteSecret(ref.upstreamKeyName)
  }

  private async cleanupPending(
    record: ProviderConnectionRecord,
  ): Promise<ProviderConnectionRecord> {
    const { pending, ...rest } = record
    if (!pending) {
      return record
    }
    await this.revokeCredentialRef(record.providerId, pending)
    return this.saveRecord(rest)
  }

  async refreshModels(id: string): Promise<PublicProviderConnection> {
    return this.runExclusive(id, async () => {
      const record = this.getRecordOrThrow(id)
      if (record.status !== "connected" || !record.upstreamKeyId || !record.virtualKeyId) {
        throw new ConnectionConflict()
      }

      const scope = { provider: record.providerId, keyId: record.upstreamKeyId }
      try {
        const discoveredModels = await this.gateway.discoverModels(scope)
        const modelIds = discoveredModels.map((model) => model.id)
        if (modelIds.length === 0) {
          throw new Error("No accessible models")
        }
        await this.gateway.syncVirtualKeyPermissions({
          ...scope,
          modelIds,
          virtualKeyId: record.virtualKeyId,
        })
        return toPublicConnection(this.saveRecord({ ...record, modelIds, stale: false }))
      } catch (error) {
        this.saveRecord({ ...record, stale: true })
        throw error
      }
    })
  }

  async resolveCredential(
    id: string,
    model: string,
  ): Promise<{ providerId: string; apiKey: Secret }> {
    const record = this.getRecordOrThrow(id)
    if (record.status !== "connected" || record.stale || !record.modelIds.includes(model)) {
      throw new ConnectionConflict()
    }

    const secretPayload = await this.vault.getSecret(record.upstreamKeyName)
    const apiKeyValue = secretPayload?.apiKey
    const current = this.getRecordOrThrow(id)

    const isStillValid =
      Boolean(apiKeyValue?.trim()) &&
      current.status === "connected" &&
      !current.stale &&
      current.virtualKeyId === record.virtualKeyId &&
      current.modelIds.includes(model)

    if (!isStillValid || !apiKeyValue) {
      throw new ConnectionConflict()
    }

    return { providerId: record.providerId, apiKey: Secret.make(apiKeyValue) }
  }

  async disconnect(id: string): Promise<PublicProviderConnection> {
    return this.runExclusive(id, async () => {
      const original = this.getRecordOrThrow(id)
      if (original.status === "disconnected") {
        return toPublicConnection(original)
      }

      const disconnecting = this.saveRecord({ ...original, status: "disconnecting" })
      await this.revokeCredentialRef(disconnecting.providerId, disconnecting)
      const cleaned = await this.cleanupPending(disconnecting)

      return toPublicConnection(
        this.saveRecord({
          ...cleaned,
          status: "disconnected",
          modelIds: [],
          stale: false,
        }),
      )
    })
  }

  async deleteConnection(id: string): Promise<PublicProviderConnection> {
    return this.runExclusive(id, async () => {
      const original = this.getRecordOrThrow(id)
      let current = original
      if (current.status !== "disconnected") {
        const disconnecting = this.saveRecord({ ...current, status: "disconnecting" })
        await this.revokeCredentialRef(disconnecting.providerId, disconnecting)
        current = await this.cleanupPending(disconnecting)
      } else if (current.pending) {
        current = await this.cleanupPending(current)
      }

      if (current.kind === "custom") {
        await this.gateway.deleteProvider(current.providerId)
      }

      this.store.delete(id)
      const { pending: _pending, ...rest } = current
      return toPublicConnection({
        ...rest,
        status: "disconnected",
        modelIds: [],
        stale: false,
      })
    })
  }

  async recoverConnection(id: string): Promise<PublicProviderConnection> {
    const record = this.getRecordOrThrow(id)
    if (record.status === "connected") {
      return this.runExclusive(id, async () => {
        const cleaned = await this.cleanupPending(record)
        return toPublicConnection(cleaned)
      })
    }
    return this.disconnect(id)
  }
}
