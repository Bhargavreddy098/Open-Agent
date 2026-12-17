import type { Secret } from "@openagent/ai"

export type ConnectionStatus = "connecting" | "connected" | "recovery-required" | "disconnecting" | "disconnected"

export interface ProviderConnectionInput {
  readonly providerId: string
  readonly displayName: string
  readonly apiKey: Secret
  readonly baseURL?: string
  readonly customBaseProvider?: "openai" | "anthropic"
}

export interface PublicProviderConnection {
  readonly id: string
  readonly providerId: string
  readonly displayName: string
  readonly kind: "builtin" | "custom"
  readonly status: ConnectionStatus
  readonly modelIds: ReadonlyArray<string>
  readonly stale?: boolean
  readonly cleanupPending?: boolean
}

export interface CredentialRef {
  readonly upstreamKeyName: string
  readonly upstreamKeyId?: string
  readonly virtualKeyId?: string
}

export interface ProviderConnectionRecord extends PublicProviderConnection, CredentialRef {
  readonly createdAt: number
  readonly updatedAt: number
  readonly baseURL?: string
  readonly customBaseProvider?: "openai" | "anthropic"
  /** Gateway identity that owns the connection-scoped credential. */
  readonly gatewayId?: string
  /** Uncommitted replacement or retired credentials awaiting cleanup. */
  readonly pending?: CredentialRef
}

export type GatewayScope =
  | { readonly kind: "managed"; readonly id: string }
  | { readonly kind: "external" }

export interface ConnectionStore {
  get(id: string): ProviderConnectionRecord | undefined
  list(): ReadonlyArray<ProviderConnectionRecord>
  insert(record: ProviderConnectionRecord): void
  update(record: ProviderConnectionRecord): void
  delete(id: string): void
}
