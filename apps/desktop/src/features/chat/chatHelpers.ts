import type {
  AgentRunMetadata,
  AgentRunStatus,
  AgentRunTerminalStatus,
  AgentToolCallEntry,
  SidecarSseError,
  SidecarStatus,
} from "../../contracts/sidecar.ts"
import type { Catalogs, ProviderRosterEntry } from "../providers/index.ts"
import type {
  ChatModelSelection,
  ChatSession,
  EffectiveChatTarget,
  TokenUsage,
} from "./chatTypes.ts"

export type WorkbenchStatusVariant = "success" | "warning" | "error" | "neutral" | "accent"

export interface WorkbenchStatus {
  label: string
  variant: WorkbenchStatusVariant
  isPulsing: boolean
}

const AGENT_TERMINAL_STATUSES = new Set<AgentRunTerminalStatus>([
  "completed",
  "max_turns",
  "timeout",
  "cancelled",
  "error",
])

export const deriveWorkbenchStatus = ({
  sidecarStatus,
  isRestarting,
  isPreview,
  sessionStatus,
}: {
  sidecarStatus: SidecarStatus
  isRestarting: boolean
  isPreview: boolean
  sessionStatus: ChatSession["status"]
}): WorkbenchStatus => {
  if (isPreview) return { label: "Preview", variant: "neutral", isPulsing: false }
  if (isRestarting || sidecarStatus.state === "restarting") {
    return { label: "Restarting", variant: "warning", isPulsing: true }
  }
  if (sidecarStatus.state === "error") {
    return { label: "Error", variant: "error", isPulsing: false }
  }
  if (sidecarStatus.state === "starting") {
    return { label: "Starting", variant: "warning", isPulsing: true }
  }
  if (sidecarStatus.state !== "running") {
    return { label: "Stopped", variant: "neutral", isPulsing: false }
  }
  if (sessionStatus === "streaming") {
    return { label: "Generating", variant: "accent", isPulsing: true }
  }
  return { label: "Ready", variant: "success", isPulsing: false }
}

export const resolveEffectiveChatTarget = (
  roster: ReadonlyArray<ProviderRosterEntry>,
  selection: ChatModelSelection | undefined,
  catalogs: Catalogs,
): EffectiveChatTarget | undefined => {
  if (!selection) return undefined

  const provider = roster.find(
    (item) => item.providerId === selection.provider && item.status === "connected",
  )
  if (!provider) return undefined

  const entry = catalogs[provider.providerId]
  const catalog = entry?.catalog
  const hasModel =
    catalog &&
    !entry.error &&
    !entry.isLoading &&
    !catalog.stale &&
    catalog.providerId === provider.providerId &&
    catalog.models.some(
      (model) => model.id === selection.model && model.provider === provider.providerId,
    )

  if (!hasModel) return undefined
  return { provider, model: selection.model, catalog }
}

export const formatTokenUsage = (usage: TokenUsage | undefined): string | undefined => {
  if (!usage) return undefined

  const total =
    usage.totalTokens ??
    (usage.inputTokens != null && usage.outputTokens != null
      ? usage.inputTokens + usage.outputTokens
      : undefined)

  if (total != null) return `${total.toLocaleString()} tokens`

  const parts: string[] = []
  if (usage.inputTokens != null) parts.push(`${usage.inputTokens.toLocaleString()} in`)
  if (usage.outputTokens != null) parts.push(`${usage.outputTokens.toLocaleString()} out`)
  return parts.length > 0 ? parts.join(" / ") : undefined
}

export const isTerminalAgentStatus = (
  status: AgentRunStatus,
): status is AgentRunTerminalStatus => {
  return AGENT_TERMINAL_STATUSES.has(status as AgentRunTerminalStatus)
}

export const parseTokenUsage = (raw: unknown): TokenUsage | undefined => {
  if (typeof raw !== "object" || raw === null) return undefined
  const data = raw as Record<string, unknown>

  const inputTokens = typeof data.inputTokens === "number" ? data.inputTokens : undefined
  const outputTokens = typeof data.outputTokens === "number" ? data.outputTokens : undefined
  const totalTokens = typeof data.totalTokens === "number" ? data.totalTokens : undefined

  if (inputTokens === undefined && outputTokens === undefined && totalTokens === undefined) {
    return undefined
  }

  return {
    ...(inputTokens !== undefined ? { inputTokens } : {}),
    ...(outputTokens !== undefined ? { outputTokens } : {}),
    ...(totalTokens !== undefined ? { totalTokens } : {}),
  }
}

export const parseAgentTerminalStatus = (raw: unknown): AgentRunTerminalStatus => {
  return typeof raw === "string" && AGENT_TERMINAL_STATUSES.has(raw as AgentRunTerminalStatus)
    ? (raw as AgentRunTerminalStatus)
    : "error"
}

export const parseFinishReason = (
  raw: unknown,
): { reason: string; detail?: string } | undefined => {
  if (typeof raw !== "object" || raw === null) return undefined
  const obj = raw as Record<string, unknown>
  if (typeof obj.reason !== "string") return undefined
  return {
    reason: obj.reason,
    ...(typeof obj.detail === "string" ? { detail: obj.detail } : {}),
  }
}

export const parseSidecarSseError = (raw: unknown): SidecarSseError | undefined => {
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

export const markAgentRunErrored = (agentRun: AgentRunMetadata): AgentRunMetadata => {
  if (isTerminalAgentStatus(agentRun.status)) return agentRun
  return { ...agentRun, status: "error" }
}

export const finalizeInFlightToolCalls = (
  toolCalls: ReadonlyArray<AgentToolCallEntry> | undefined,
  reasonMessage: string,
): ReadonlyArray<AgentToolCallEntry> | undefined => {
  if (!toolCalls || toolCalls.length === 0) return toolCalls

  let changed = false
  const finishedAt = Date.now()
  const updated = toolCalls.map((tool) => {
    if (tool.status !== "running") return tool
    changed = true
    return {
      ...tool,
      status: "error" as const,
      isError: true,
      ...(tool.output === undefined ? { output: { error: reasonMessage } } : {}),
      finishedAt,
    }
  })

  return changed ? updated : toolCalls
}

export const agentTerminalToolErrorLabel = (status: AgentRunTerminalStatus): string => {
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

export const turnTextSeparator = (existingContent: string): string => {
  if (existingContent.endsWith("\n\n")) return ""
  if (existingContent.endsWith("\n")) return "\n"
  return "\n\n"
}
