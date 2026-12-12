import type {
  AgentRunMetadata,
  AgentRunTerminalStatus,
  AgentToolCallEntry,
} from "../../contracts/sidecar.ts"
import type { TokenUsage } from "./contracts.ts"
import { isTerminalAgentStatus } from "./parsers.ts"

export function formatTokenUsage(usage: TokenUsage | undefined): string | undefined {
  if (!usage) return undefined
  const total =
    usage.totalTokens ??
    (usage.inputTokens != null && usage.outputTokens != null
      ? usage.inputTokens + usage.outputTokens
      : undefined)
  if (total != null) return `${total.toLocaleString()} tokens`
  const parts: Array<string> = []
  if (usage.inputTokens != null) parts.push(`${usage.inputTokens.toLocaleString()} in`)
  if (usage.outputTokens != null) parts.push(`${usage.outputTokens.toLocaleString()} out`)
  return parts.length > 0 ? parts.join(" / ") : undefined
}

export function markAgentRunErrored(agentRun: AgentRunMetadata): AgentRunMetadata {
  if (isTerminalAgentStatus(agentRun.status)) return agentRun
  return { ...agentRun, status: "error" }
}

export function finalizeInFlightToolCalls(
  toolCalls: ReadonlyArray<AgentToolCallEntry> | undefined,
  reasonMessage: string,
): ReadonlyArray<AgentToolCallEntry> | undefined {
  if (!toolCalls || toolCalls.length === 0) return toolCalls
  let changed = false
  const finishedAt = Date.now()
  const next = toolCalls.map((tc) => {
    if (tc.status !== "running") return tc
    changed = true
    return {
      ...tc,
      status: "error" as const,
      isError: true,
      ...(tc.output === undefined ? { output: { error: reasonMessage } } : {}),
      finishedAt,
    }
  })
  return changed ? next : toolCalls
}

export function agentTerminalToolErrorLabel(status: AgentRunTerminalStatus): string {
  switch (status) {
    case "timeout":
      return "Timed out"
    case "cancelled":
      return "Cancelled"
    case "max_turns":
      return "Max turns reached"
    case "error":
      return "Agent run failed"
    case "completed":
      return "Tool did not complete"
  }
}

export function turnTextSeparator(existingContent: string): string {
  if (existingContent.endsWith("\n\n")) return ""
  if (existingContent.endsWith("\n")) return "\n"
  return "\n\n"
}
