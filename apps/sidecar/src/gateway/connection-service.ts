import { Secret } from "@openagent/ai"
import type { SidecarSecretVault } from "../secret-vault.ts"
import type { BifrostManagementClient } from "./bifrost/index.ts"
import { parseEgressProxyUrl } from "./bifrost/schemas.ts"
import type {
  ConnectionStore,
  CredentialRef,
  GatewayScope,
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

const toPublicConnection = (
  record: ProviderConnectionRecord,
  statusOverride?: ProviderConnectionRecord["status"],
): PublicProviderConnection => {
  return {
    id: record.id,
    providerId: record.providerId,
    displayName: record.displayName,
    kind: record.kind,
    status: statusOverride ?? record.status,
    modelIds: record.modelIds,
    ...(record.stale || statusOverride === "recovery-required" ? { stale: true } : {}),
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

  private readonly ensuredEgressProviders = new Set<string>()

  constructor(
    private readonly store: ConnectionStore,
    private readonly gateway: ManagementGateway,
    private readonly vault: SidecarSecretVault,
    private readonly gatewayScope: GatewayScope = { kind: "external" },
    private readonly egressProxyUrl?: string,
  ) {
    if (gatewayScope.kind === "managed" && !/^[a-f0-9]{32}$/.test(gatewayScope.id)) {
      throw new Error("Invalid managed gateway identity")
    }
    if (egressProxyUrl !== undefined) {
      parseEgressProxyUrl(egressProxyUrl)
    }
  }

  private recordMatchesGateway(record: ProviderConnectionRecord): boolean {
    if (this.gatewayScope.kind === "managed") {
      return record.gatewayId === this.gatewayScope.id
    }
    return record.gatewayId === undefined
  }

  private assertGatewayBound(record: ProviderConnectionRecord): void {
    if (!this.recordMatchesGateway(record)) {
      throw new ConnectionConflict()
    }
  }

  private isOwnedByAnotherGateway(record: ProviderConnectionRecord): boolean {
    return !this.recordMatchesGateway(record)
  }

  private projectConnection(record: ProviderConnectionRecord): PublicProviderConnection {
    if (!this.recordMatchesGateway(record) && record.status !== "disconnected") {
      return toPublicConnection(record, "recovery-required")
    }
    return toPublicConnection(record)
  }

  private requireEgressProxyUrl(): string {
    if (!this.egressProxyUrl) {
      throw new Error("Egress guard proxy is not configured")
    }
    return this.egressProxyUrl
  }

  private requiresEgressProxy(record: Pick<ProviderConnectionRecord, "kind" | "baseURL">): boolean {
    return record.kind === "custom" || Boolean(record.baseURL)
  }

  private async ensureProviderEgress(record: ProviderConnectionRecord): Promise<void> {
    if (!this.requiresEgressProxy(record) || !record.baseURL) {
      return
    }
    if (this.ensuredEgressProviders.has(record.providerId)) {
      return
    }
    const egressProxyUrl = this.requireEgressProxyUrl()
    await this.gateway.verifyEndpoint(
      record.providerId,
      record.baseURL,
      record.customBaseProvider,
    )
    await this.gateway.updateProvider({
      provider: record.providerId,
      baseURL: record.baseURL,
      egressProxyUrl,
      ...(record.customBaseProvider ? { baseProvider: record.customBaseProvider } : {}),
    })
    this.ensuredEgressProviders.add(record.providerId)
  }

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
    return this.store.list().map((record) => this.projectConnection(record))
  }

  getConnection(id: string): PublicProviderConnection {
    return this.projectConnection(this.getRecordOrThrow(id))
  }

  async connect(input: ProviderConnectionInput): Promise<PublicProviderConnection> {
    const { apiKey, providerId, displayName, baseURL, customBaseProvider } = input
    const existing = this.store.list().find((record) => record.providerId === providerId)
    if (existing && existing.status !== "disconnected") {
      throw new ConnectionConflict()
    }
    if (existing && !this.recordMatchesGateway(existing)) {
      const canRebindManaged =
        this.gatewayScope.kind === "managed" && existing.status === "disconnected"
      if (!canRebindManaged) {
        throw new ConnectionConflict()
      }
    }
    if (customBaseProvider) {
      this.requireEgressProxyUrl()
    }
    if (baseURL) {
      this.requireEgressProxyUrl()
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
        ...(this.gatewayScope.kind === "managed" ? { gatewayId: this.gatewayScope.id } : {}),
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

        const egressProxyUrl = baseURL ? this.requireEgressProxyUrl() : undefined
        if (!alreadyRegistered) {
          if (customBaseProvider && baseURL && egressProxyUrl) {
            await this.gateway.createCustomProvider({
              provider: providerId,
              baseProvider: customBaseProvider,
              baseURL,
              egressProxyUrl,
            })
          } else {
            await this.gateway.createProvider({
              provider: providerId,
              ...(baseURL ? { baseURL } : {}),
              ...(egressProxyUrl ? { egressProxyUrl } : {}),
            })
          }
        } else if (baseURL && egressProxyUrl) {
          await this.gateway.updateProvider({
            provider: providerId,
            baseURL,
            egressProxyUrl,
            ...(customBaseProvider ? { baseProvider: customBaseProvider } : {}),
          })
        }
        if (this.requiresEgressProxy(initialRecord)) {
          this.ensuredEgressProviders.add(providerId)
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
    this.assertGatewayBound(record)
    await this.ensureProviderEgress(record)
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

    return this.projectConnection(saved)
  }

  async rotate(id: string, apiKey: Secret): Promise<PublicProviderConnection> {
    return this.runExclusive(id, async () => {
      const record = this.getRecordOrThrow(id)
      this.assertGatewayBound(record)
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
      this.assertGatewayBound(record)
      if (record.status !== "connected" || !record.upstreamKeyId || !record.virtualKeyId) {
        throw new ConnectionConflict()
      }
      await this.ensureProviderEgress(record)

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
    this.assertGatewayBound(record)
    if (record.status !== "connected" || record.stale || !record.modelIds.includes(model)) {
      throw new ConnectionConflict()
    }
    await this.ensureProviderEgress(record)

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
      if (this.isOwnedByAnotherGateway(original)) {
        if (this.gatewayScope.kind === "external") {
          throw new ConnectionConflict()
        }
        await this.vault.deleteSecret(original.upstreamKeyName)
        if (original.pending) {
          await this.vault.deleteSecret(original.pending.upstreamKeyName)
        }
        const { pending: _pending, ...withoutPending } = original
        return this.projectConnection(
          this.saveRecord({ ...withoutPending, status: "disconnected", modelIds: [], stale: false }),
        )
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
      if (this.isOwnedByAnotherGateway(original)) {
        if (this.gatewayScope.kind === "external") {
          throw new ConnectionConflict()
        }
        await this.vault.deleteSecret(original.upstreamKeyName)
        if (original.pending) {
          await this.vault.deleteSecret(original.pending.upstreamKeyName)
        }
        this.store.delete(id)
        return this.projectConnection({ ...original, status: "disconnected", modelIds: [], stale: false })
      }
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
    if (
      this.gatewayScope.kind === "managed" &&
      record.gatewayId === undefined &&
      record.status !== "disconnected"
    ) {
      return this.runExclusive(id, async () => {
        await this.revokeCredentialRef(record.providerId, record)
        if (record.pending) {
          await this.revokeCredentialRef(record.providerId, record.pending)
        }
        const { pending: _pending, ...withoutPending } = record
        return toPublicConnection(
          this.saveRecord({ ...withoutPending, status: "disconnected", modelIds: [], stale: false }),
        )
      })
    }
    this.assertGatewayBound(record)
    if (record.status === "connected") {
      return this.runExclusive(id, async () => {
        const cleaned = await this.cleanupPending(record)
        return toPublicConnection(cleaned)
      })
    }
    return this.disconnect(id)
  }
}
