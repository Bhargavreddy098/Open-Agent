import type {
  ChatMessage,
  DiscoveredModelCatalog,
  ExecutionMode,
} from "../../contracts/sidecar.ts"
import type { ProviderRosterEntry } from "../providers/index.ts"

export interface ChatTarget {
  providerId: string
  model: string
}

export interface ChatModelSelection {
  provider: string
  model: string
}

export type ChatStreamStatus = "idle" | "streaming"

export interface TokenUsage {
  inputTokens?: number
  outputTokens?: number
  totalTokens?: number
}

export type ChatStopReason = "user" | "navigation" | "reset" | "restart" | "unmount"

export interface ChatSessionState {
  mode: ExecutionMode
  messages: ReadonlyArray<ChatMessage>
  draft: string
  usage: TokenUsage | undefined
  status: ChatStreamStatus
  activeRequestId: string | undefined
  controller: AbortController | undefined
  activeAssistantMessageId: string | undefined
}

export interface ChatSession extends ChatSessionState {
  setMode: (mode: ExecutionMode) => void
  setDraft: (value: string) => void
  send: (target: ChatTarget | undefined, prompt: string) => Promise<void>
  stop: (reason?: ChatStopReason) => void
  reset: () => void
}

export interface EffectiveChatTarget {
  provider: ProviderRosterEntry
  model: string
  catalog?: DiscoveredModelCatalog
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
