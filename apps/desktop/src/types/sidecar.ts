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

export interface ChatMessage {
  readonly id: string
  readonly role: "user" | "assistant"
  readonly content: string
  readonly isStreaming?: boolean
}

export interface ChatStreamState {
  readonly status: "idle" | "connecting" | "streaming" | "error"
  readonly messages: ReadonlyArray<ChatMessage>
  readonly error: {
    readonly kind?: string
    readonly message: string
    readonly isRetryable?: boolean
  } | null
}
