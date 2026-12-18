import type { AssistantMessage, Finish, StreamEvent, Usage } from "@openagent/ai"
import type { SidecarSseError } from "../http/sse.ts"

export type AgentRunActiveStatus = "queued" | "running_model" | "running_tools" | "cancelling"

export type AgentRunTerminalStatus = "completed" | "max_turns" | "timeout" | "cancelled" | "error"

export type AgentRunStatus = AgentRunActiveStatus | AgentRunTerminalStatus

export interface AgentRuntimeLimits {
  readonly defaultMaxTurns: number
  readonly maxAllowedTurns: number
  readonly defaultMaxDurationMs: number
  readonly maxAllowedDurationMs: number
}

export const DEFAULT_AGENT_RUNTIME_LIMITS: AgentRuntimeLimits = {
  defaultMaxTurns: 8,
  maxAllowedTurns: 20,
  defaultMaxDurationMs: 60_000,
  maxAllowedDurationMs: 300_000,
}

export const resolveAgentRuntimeLimits = (
  overrides?: Partial<AgentRuntimeLimits>,
): AgentRuntimeLimits => {
  const maxAllowedTurns = Math.max(
    1,
    Math.trunc(overrides?.maxAllowedTurns ?? DEFAULT_AGENT_RUNTIME_LIMITS.maxAllowedTurns),
  )
  const defaultMaxTurns = Math.min(
    maxAllowedTurns,
    Math.max(1, Math.trunc(overrides?.defaultMaxTurns ?? DEFAULT_AGENT_RUNTIME_LIMITS.defaultMaxTurns)),
  )
  const maxAllowedDurationMs = Math.max(
    1,
    Math.trunc(
      overrides?.maxAllowedDurationMs ?? DEFAULT_AGENT_RUNTIME_LIMITS.maxAllowedDurationMs,
    ),
  )
  const defaultMaxDurationMs = Math.min(
    maxAllowedDurationMs,
    Math.max(
      1,
      Math.trunc(
        overrides?.defaultMaxDurationMs ?? DEFAULT_AGENT_RUNTIME_LIMITS.defaultMaxDurationMs,
      ),
    ),
  )

  return {
    defaultMaxTurns,
    maxAllowedTurns,
    defaultMaxDurationMs,
    maxAllowedDurationMs,
  }
}

export interface AgentRunStartEvent {
  readonly type: "run-start"
  readonly runId: string
  readonly status: "running_model"
  readonly maxTurns: number
  readonly maxDurationMs: number
  readonly startedAt: number
  readonly tools: ReadonlyArray<string>
}

export interface AgentTurnStartEvent {
  readonly type: "turn-start"
  readonly runId: string
  readonly turn: number
}

export interface AgentTurnFinishEvent {
  readonly type: "turn-finish"
  readonly runId: string
  readonly turn: number
  readonly finish: Finish
  readonly usage?: Usage
}

export interface AgentToolResultEvent {
  readonly type: "tool-result"
  readonly runId: string
  readonly turn: number
  readonly id: string
  readonly name: string
  readonly output: unknown
  readonly isError: boolean
}

export interface AgentRunFinishEvent {
  readonly type: "run-finish"
  readonly runId: string
  readonly status: AgentRunTerminalStatus
  readonly turns: number
  readonly durationMs: number
  readonly finish?: Finish
  readonly usage?: Usage
  readonly message?: AssistantMessage
  readonly error?: SidecarSseError
}

export type AgentCostSource = "reported" | "unknown"

/**
 * Usage and cost meter snapshot. Every measured field is optional: an absent
 * field means unknown, while a present `0` is a measured zero.
 */
export interface AgentUsageSnapshot {
  readonly inputTokens?: number
  readonly cachedTokens?: number
  readonly cacheWriteTokens?: number
  readonly outputTokens?: number
  readonly reasoningTokens?: number
  readonly contextTokens?: number
  readonly contextWindow?: number
  readonly costUsd?: number
  readonly costSource: AgentCostSource
  readonly modelCalls?: number
  readonly modelLatencyMs?: number
  readonly contextEdits?: number
  readonly compactionCount?: number
}

export type AgentContextEditPhase = "accepted" | "reverted"

export interface AgentContextEditedEvent {
  readonly type: "context-edited"
  readonly runId: string
  readonly turn: number
  readonly phase: AgentContextEditPhase
  readonly when: string
  readonly itemsBefore?: number
  readonly itemsAfter?: number
  readonly tailItems?: number
  readonly bytesBefore?: number
  readonly bytesAfter?: number
  readonly tokensBefore?: number
  readonly tokensAfterEstimate?: number
  readonly imagesBefore?: number
  readonly imagesAfter?: number
  readonly viewedImages?: number
  readonly errorSummary?: string
}

export type AgentCompactionReason = "threshold" | "overflow" | "fallback"
export type AgentCompactionStatus = "completed" | "failed"

export interface AgentCompactionStartEvent {
  readonly type: "compaction-start"
  readonly runId: string
  readonly turn: number
  readonly tokensBefore: number
  readonly reason: AgentCompactionReason
}

export interface AgentCompactionFinishEvent {
  readonly type: "compaction-finish"
  readonly runId: string
  readonly turn: number
  readonly status: AgentCompactionStatus
  readonly tokensBefore: number
  readonly reason: AgentCompactionReason
  readonly tokensAfterEstimate?: number
  readonly oldItems?: number
  readonly newItems?: number
  readonly errorSummary?: string
}

export interface AgentMeterEvent {
  readonly type: "meter"
  readonly runId: string
  readonly turn: number
  readonly snapshot: AgentUsageSnapshot
}

export type AgentRunCancelResponse =
  | {
      readonly runId: string
      readonly cancelled: true
      readonly status: AgentRunStatus
    }
  | {
      readonly runId: string
      readonly cancelled: false
      readonly alreadyTerminal: true
      readonly status: AgentRunTerminalStatus
    }

export const isAgentRunTerminalStatus = (
  status: AgentRunStatus,
): status is AgentRunTerminalStatus =>
  status === "completed" ||
  status === "max_turns" ||
  status === "timeout" ||
  status === "cancelled" ||
  status === "error"
