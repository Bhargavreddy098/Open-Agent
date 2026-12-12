import type {
  AgentRunStatus,
  AgentRunTerminalStatus,
  SidecarSseError,
} from "../../contracts/sidecar.ts"
import type { TokenUsage } from "./contracts.ts"

const AGENT_TERMINAL_STATUSES = new Set<AgentRunTerminalStatus>([
  "completed",
  "max_turns",
  "timeout",
  "cancelled",
  "error",
])

export function isTerminalAgentStatus(status: AgentRunStatus): status is AgentRunTerminalStatus {
  return AGENT_TERMINAL_STATUSES.has(status as AgentRunTerminalStatus)
}

export function parseTokenUsage(raw: unknown): TokenUsage | undefined {
  if (typeof raw !== "object" || raw === null) return undefined
  const candidate = raw as Record<string, unknown>
  const inputTokens = typeof candidate.inputTokens === "number" ? candidate.inputTokens : undefined
  const outputTokens = typeof candidate.outputTokens === "number" ? candidate.outputTokens : undefined
  const totalTokens = typeof candidate.totalTokens === "number" ? candidate.totalTokens : undefined
  if (inputTokens === undefined && outputTokens === undefined && totalTokens === undefined) {
    return undefined
  }
  return {
    ...(inputTokens !== undefined ? { inputTokens } : {}),
    ...(outputTokens !== undefined ? { outputTokens } : {}),
    ...(totalTokens !== undefined ? { totalTokens } : {}),
  }
}

export function parseAgentTerminalStatus(raw: unknown): AgentRunTerminalStatus {
  return typeof raw === "string" && AGENT_TERMINAL_STATUSES.has(raw as AgentRunTerminalStatus)
    ? (raw as AgentRunTerminalStatus)
    : "error"
}

export function parseFinishReason(
  raw: unknown,
): { readonly reason: string; readonly detail?: string } | undefined {
  if (typeof raw !== "object" || raw === null) return undefined
  const obj = raw as Record<string, unknown>
  if (typeof obj.reason !== "string") return undefined
  return {
    reason: obj.reason,
    ...(typeof obj.detail === "string" ? { detail: obj.detail } : {}),
  }
}

export function parseSidecarSseError(raw: unknown): SidecarSseError | undefined {
  if (typeof raw !== "object" || raw === null) return undefined
  const obj = raw as Record<string, unknown>
  if (typeof obj.message !== "string") return undefined
  return {
    kind: typeof obj.kind === "string" ? obj.kind : "agent",
    message: obj.message,
    isRetryable: typeof obj.isRetryable === "boolean" ? obj.isRetryable : false,
    ...(typeof obj.status === "number" ? { status: obj.status } : {}),
    ...(typeof obj.code === "string" ? { code: obj.code } : {}),
  }
}
