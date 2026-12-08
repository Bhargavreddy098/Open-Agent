export interface SidecarConnection {
  readonly baseUrl: string
  readonly token: string
}

export type SidecarLifecycleState = "starting" | "running" | "restarting" | "stopped" | "error"

export interface SidecarStatus {
  readonly state: SidecarLifecycleState
  readonly port?: number | null
  readonly restartCount: number
  readonly lastError?: string | null
}

export type TypedErrorCode =
  | "NotRunning"
  | "StartupFailed"
  | "HealthCheckFailed"
  | "RestartFailed"
  | "MaxRestartsExceeded"
  | "LockPoisoned"
  | "ProcessSpawnFailed"
  | "InvalidHandshake"
  | "ShutdownFailed"

export interface TypedIpcError {
  readonly code: TypedErrorCode | string
  readonly message: string
}

export interface SidecarSseError {
  readonly kind: string
  readonly message: string
  readonly isRetryable: boolean
  readonly status?: number
  readonly code?: string
}

export interface SidecarErrorResponse {
  readonly error: {
    readonly code: string
    readonly message: string
    readonly details?: unknown
  }
}

export type StreamEvent =
  | { readonly type: "text-start"; readonly id: string }
  | { readonly type: "text-delta"; readonly id: string; readonly text: string }
  | { readonly type: "text-end"; readonly id: string }
  | { readonly type: "reasoning-start"; readonly id: string }
  | { readonly type: "reasoning-delta"; readonly id: string; readonly text: string }
  | { readonly type: "reasoning-end"; readonly id: string }
  | {
      readonly type: "finish"
      readonly finish: { readonly reason: string; readonly detail?: string }
      readonly usage?: { readonly inputTokens?: number; readonly outputTokens?: number; readonly totalTokens?: number }
    }
  | { readonly type: "error"; readonly error: SidecarSseError }
  | { readonly type: string; readonly [key: string]: unknown }

export interface AssistantMessageMetadata {
  readonly providerId: string
  readonly modelId: string
  readonly requestId: string
  readonly startedAt: number
}

export interface ChatMessage {
  readonly id: string
  readonly role: "user" | "assistant"
  readonly content: string
  readonly isStreaming?: boolean
  readonly error?: SidecarSseError
  readonly metadata?: AssistantMessageMetadata
}

export type ProviderLoadStatus = "idle" | "loading" | "success" | "error"

export type ProviderConnectionStatus =
  | "disconnected"
  | "connecting"
  | "connected"
  | "error"
  | "expired"

export type AuthMode = "apiKey" | "oauthPkce" | "deviceCode" | "none"

export type AuthFlowStatus = "pending" | "authorized" | "cancelled" | "failed" | "expired"

export type ModelDiscoverySource = "remote" | "cache" | "static-fallback"

export interface ProviderSummary {
  readonly providerId: string
  readonly name: string
  readonly source: "builtin" | "plugin"
  readonly authMode: AuthMode
  readonly supportedAuthModes: ReadonlyArray<AuthMode>
  readonly status: ProviderConnectionStatus
  readonly baseURL?: string
  readonly defaultModel?: string
  readonly connectedAt?: number
  readonly expiresAt?: number
  readonly oauthClientId?: string
  readonly oauthTokenUrl?: string
  readonly lastError?: string
}

export interface OAuthFlowStartResult {
  readonly flowId: string
  readonly providerId: string
  readonly authorizeUrl: string
  readonly redirectUri: string
  readonly status: AuthFlowStatus
}

export interface OAuthFlowStatusResult {
  readonly flowId: string
  readonly providerId: string
  readonly authorizeUrl: string
  readonly redirectUri: string
  readonly status: AuthFlowStatus
  readonly error?: string
  readonly provider?: ProviderSummary
}

export interface OAuthCancelResult {
  readonly cancelled: boolean
  readonly provider: ProviderSummary
}

export interface DeviceFlowStartResult {
  readonly flowId: string
  readonly providerId: string
  readonly userCode: string
  readonly verificationUri: string
  readonly verificationUriComplete?: string
  readonly intervalSec: number
  readonly expiresAt: number
  readonly status: AuthFlowStatus
}

export interface DeviceFlowStatusResult {
  readonly flowId: string
  readonly providerId: string
  readonly userCode: string
  readonly verificationUri: string
  readonly verificationUriComplete?: string
  readonly intervalSec: number
  readonly expiresAt: number
  readonly status: AuthFlowStatus
  readonly error?: string
  readonly provider?: ProviderSummary
}

export interface PluginSummary {
  readonly id: string
  readonly name: string
  readonly kind: string
  readonly supportedAuthModes: ReadonlyArray<AuthMode>
  readonly supportsDiscovery: boolean
  readonly initialized: boolean
}

export interface DiscoveredModelRecord {
  readonly id: string
  readonly name?: string
  readonly provider: string
  readonly kind: "language"
  readonly contextWindow?: number
}

export interface DiscoveredModelCatalog {
  readonly providerId: string
  readonly models: ReadonlyArray<DiscoveredModelRecord>
  readonly fetchedAt: number
  readonly source: ModelDiscoverySource
  readonly warning?: string
}
