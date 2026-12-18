//! Host-side context, compaction and meter primitives for the Freehand
//! adapter (017). Pure policy and translation only: compaction is off by
//! default, thresholds are bounded before they reach the worker, and unknown
//! meter values stay absent instead of becoming zero.

import type { Usage } from "@openagent/ai"
import type { AgentUsageSnapshot } from "../../agent/types.ts"

export interface FreehandCompactionConfig {
  readonly enabled: boolean
  readonly thresholdTokens?: number
  readonly reserveTokens?: number
  readonly keepRecentTokens?: number
}

/** Compaction is opt-in; no host configuration means it stays off. */
export const DEFAULT_COMPACTION_CONFIG: FreehandCompactionConfig = { enabled: false }

const COMPACTION_KEYS = new Set(["enabled", "thresholdTokens", "reserveTokens", "keepRecentTokens"])

const isPlainRecord = (value: unknown): value is Record<string, unknown> => {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return false
  const proto = Object.getPrototypeOf(value) as object | null
  return proto === Object.prototype || proto === null
}

const assertBudget = (value: unknown, label: string, minimum: number): number => {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < minimum) {
    throw new Error(`WorkerConfig.compaction.${label} must be an integer >= ${minimum}`)
  }
  return value
}

/** Normalizes host compaction settings; anything unknown or malformed throws. */
export const parseCompactionConfig = (raw: unknown): FreehandCompactionConfig => {
  if (raw === undefined) return DEFAULT_COMPACTION_CONFIG
  if (!isPlainRecord(raw)) {
    throw new Error("WorkerConfig.compaction must be an object")
  }
  for (const key of Object.keys(raw)) {
    if (!COMPACTION_KEYS.has(key)) {
      throw new Error(`WorkerConfig.compaction has unknown setting "${key}"`)
    }
  }
  if (typeof raw.enabled !== "boolean") {
    throw new Error("WorkerConfig.compaction.enabled must be a boolean")
  }
  return {
    enabled: raw.enabled,
    ...(raw.thresholdTokens !== undefined
      ? { thresholdTokens: assertBudget(raw.thresholdTokens, "thresholdTokens", 1) }
      : {}),
    ...(raw.reserveTokens !== undefined
      ? { reserveTokens: assertBudget(raw.reserveTokens, "reserveTokens", 0) }
      : {}),
    ...(raw.keepRecentTokens !== undefined
      ? { keepRecentTokens: assertBudget(raw.keepRecentTokens, "keepRecentTokens", 0) }
      : {}),
  }
}

/** Upstream snake_case compaction override carried in the trusted startup record. */
export const encodeCompactionOverride = (
  config: FreehandCompactionConfig,
): Record<string, unknown> => ({
  enabled: config.enabled,
  ...(config.thresholdTokens !== undefined ? { threshold_tokens: config.thresholdTokens } : {}),
  ...(config.reserveTokens !== undefined ? { reserve_tokens: config.reserveTokens } : {}),
  ...(config.keepRecentTokens !== undefined
    ? { keep_recent_tokens: config.keepRecentTokens }
    : {}),
})

export interface CompactionOverridePatch {
  readonly enabled?: boolean
  readonly threshold_tokens?: number
  readonly reserve_tokens?: number
  readonly keep_recent_tokens?: number
}

/** One validated `openagent_usage` update from the worker. */
export interface UsageMeterPatch {
  readonly inputTokens?: number
  readonly cachedTokens?: number
  readonly cacheWriteTokens?: number
  readonly outputTokens?: number
  readonly reasoningTokens?: number
  readonly contextTokens?: number
  readonly contextWindow?: number
  readonly costUsd?: number
  readonly costKnown: boolean
  readonly modelCalls?: number
  readonly modelLatencyMs?: number
  readonly contextEdits?: number
}

export const EMPTY_USAGE_SNAPSHOT: AgentUsageSnapshot = { costSource: "unknown" }

/**
 * Merges the cumulative worker meter into the last known snapshot. Values the
 * worker did not report stay unknown; a reported `0` replaces the old value.
 * Unknown cost clears any previous cost instead of keeping a stale number.
 */
export const mergeUsageSnapshot = (
  previous: AgentUsageSnapshot,
  update: UsageMeterPatch,
): AgentUsageSnapshot => {
  const inputTokens = update.inputTokens ?? previous.inputTokens
  const cachedTokens = update.cachedTokens ?? previous.cachedTokens
  const cacheWriteTokens = update.cacheWriteTokens ?? previous.cacheWriteTokens
  const outputTokens = update.outputTokens ?? previous.outputTokens
  const reasoningTokens = update.reasoningTokens ?? previous.reasoningTokens
  const contextTokens = update.contextTokens ?? previous.contextTokens
  const contextWindow = update.contextWindow ?? previous.contextWindow
  const modelCalls = update.modelCalls ?? previous.modelCalls
  const modelLatencyMs = update.modelLatencyMs ?? previous.modelLatencyMs
  const contextEdits = update.contextEdits ?? previous.contextEdits
  const costSource = update.costKnown ? "reported" : "unknown"
  const costUsd = update.costKnown ? (update.costUsd ?? previous.costUsd) : undefined
  return {
    costSource,
    ...(inputTokens !== undefined ? { inputTokens } : {}),
    ...(cachedTokens !== undefined ? { cachedTokens } : {}),
    ...(cacheWriteTokens !== undefined ? { cacheWriteTokens } : {}),
    ...(outputTokens !== undefined ? { outputTokens } : {}),
    ...(reasoningTokens !== undefined ? { reasoningTokens } : {}),
    ...(contextTokens !== undefined ? { contextTokens } : {}),
    ...(contextWindow !== undefined ? { contextWindow } : {}),
    ...(costUsd !== undefined ? { costUsd } : {}),
    ...(modelCalls !== undefined ? { modelCalls } : {}),
    ...(modelLatencyMs !== undefined ? { modelLatencyMs } : {}),
    ...(contextEdits !== undefined ? { contextEdits } : {}),
    ...(previous.compactionCount !== undefined ? { compactionCount: previous.compactionCount } : {}),
  }
}

/** Converts a meter snapshot to the shared `Usage` shape; absent data stays absent. */
export const usageFromSnapshot = (snapshot: AgentUsageSnapshot): Usage | undefined => {
  const {
    inputTokens,
    outputTokens,
    reasoningTokens,
    cachedTokens,
    cacheWriteTokens,
    contextTokens,
    costUsd,
  } = snapshot
  const hasTokens =
    inputTokens !== undefined ||
    outputTokens !== undefined ||
    reasoningTokens !== undefined ||
    cachedTokens !== undefined ||
    cacheWriteTokens !== undefined ||
    contextTokens !== undefined
  if (!hasTokens && costUsd === undefined) return undefined
  const totalTokens =
    inputTokens !== undefined && outputTokens !== undefined ? inputTokens + outputTokens : undefined
  return {
    ...(inputTokens !== undefined ? { inputTokens } : {}),
    ...(outputTokens !== undefined ? { outputTokens } : {}),
    ...(totalTokens !== undefined ? { totalTokens } : {}),
    ...(reasoningTokens !== undefined ? { reasoningTokens } : {}),
    ...(cachedTokens !== undefined ? { cacheReadInputTokens: cachedTokens } : {}),
    ...(cacheWriteTokens !== undefined ? { cacheWriteInputTokens: cacheWriteTokens } : {}),
    ...(contextTokens !== undefined ? { contextTokens } : {}),
    ...(costUsd !== undefined ? { cost: costUsd } : {}),
    native: {
      costSource: snapshot.costSource,
      ...(snapshot.contextWindow !== undefined ? { contextWindow: snapshot.contextWindow } : {}),
      ...(snapshot.modelCalls !== undefined ? { modelCalls: snapshot.modelCalls } : {}),
      ...(snapshot.modelLatencyMs !== undefined ? { modelLatencyMs: snapshot.modelLatencyMs } : {}),
      ...(snapshot.contextEdits !== undefined ? { contextEdits: snapshot.contextEdits } : {}),
      ...(snapshot.compactionCount !== undefined
        ? { compactionCount: snapshot.compactionCount }
        : {}),
    },
  }
}
