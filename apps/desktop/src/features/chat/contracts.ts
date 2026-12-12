import type {
  ChatMessage,
  DiscoveredModelCatalog,
  ExecutionMode,
} from "../../contracts/sidecar.ts"
import type { ProviderRosterEntry } from "../providers/index.ts"

export interface ChatTarget {
  readonly providerId: string
  readonly model: string
}

export interface ChatModelSelection {
  readonly provider: string
  readonly model: string
}

export type ChatStreamStatus = "idle" | "streaming"

export interface TokenUsage {
  readonly inputTokens?: number
  readonly outputTokens?: number
  readonly totalTokens?: number
}

export type ChatStopReason = "user" | "navigation" | "reset" | "restart" | "unmount"

export interface ChatSessionState {
  readonly mode: ExecutionMode
  readonly messages: ReadonlyArray<ChatMessage>
  readonly draft: string
  readonly usage: TokenUsage | undefined
  readonly status: ChatStreamStatus
  readonly activeRequestId: string | undefined
  readonly controller: AbortController | undefined
  readonly activeAssistantMessageId: string | undefined
}

export interface ChatSession extends ChatSessionState {
  readonly setMode: (mode: ExecutionMode) => void
  readonly setDraft: (value: string) => void
  readonly send: (target: ChatTarget | undefined, prompt: string) => Promise<void>
  readonly stop: (reason?: ChatStopReason) => void
  readonly reset: () => void
}

export interface EffectiveChatTarget {
  readonly provider: ProviderRosterEntry
  readonly model: string
  readonly catalog?: DiscoveredModelCatalog
}

export const INITIAL_SESSION_STATE: ChatSessionState = {
  mode: "chat",
  messages: [],
  draft: "",
  usage: undefined,
  status: "idle",
  activeRequestId: undefined,
  controller: undefined,
  activeAssistantMessageId: undefined,
}
