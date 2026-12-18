//! Secret-redacted session export, usage statistics and diagnostics reporting.

import type { LifecycleStore } from "../sessions/store.ts"

const MAX_EXPORT_CHARS = 1_000_000

export const redactSecrets = (text: string): string => text
  .replace(/\bBearer[ \t]+[A-Za-z0-9._~+/=-]+/gi, "Bearer [redacted]")
  .replace(/\b(?:sk-[A-Za-z0-9_-]{8,}|gh[pousr]_[A-Za-z0-9]{12,}|github_pat_[A-Za-z0-9_]{12,}|xox[baprs]-[A-Za-z0-9-]{8,})\b/g, "[redacted]")
  .replace(/\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\b/g, "[redacted]")
  .replace(/-----BEGIN [^-]*PRIVATE KEY-----[\s\S]*?-----END [^-]*PRIVATE KEY-----/g, "[redacted]")
  .replace(/(\bhttps?:\/\/)[^\s/@]+@/gi, "$1[redacted]@")
  .replace(/\b(api[ _-]?key|password|passwd|secret|access[ _-]?token|refresh[ _-]?token|authorization)\s*[:=]\s*("[^"]*"|'[^']*'|[^\s,;]+)/gi, "$1=[redacted]")
  .replace(/\b([A-Z0-9_]{0,64}(?:API_KEY|TOKEN|SECRET|PASSWORD))\s*[:=]\s*("[^"]*"|'[^']*'|[^\s,;]+)/g, "$1=[redacted]")

const escapeHtml = (text: string): string => text
  .replaceAll("&", "&amp;")
  .replaceAll("<", "&lt;")
  .replaceAll(">", "&gt;")
  .replaceAll('"', "&quot;")
  .replaceAll("'", "&#39;")

export type SessionExportFormat = "markdown" | "html"

export interface SessionExportResult {
  readonly format: SessionExportFormat
  readonly filename: string
  readonly content: string
  readonly messageCount: number
}

const roleLabel = (role: string): string => {
  if (role === "user") return "User"
  if (role === "assistant") return "Assistant"
  if (role === "tool") return "Tool"
  return "Message"
}

const exportMessages = (store: LifecycleStore, sessionId: string): {
  readonly title: string
  readonly state: string
  readonly messages: ReadonlyArray<{ readonly role: string; readonly content: string }>
} | null => {
  const session = store.session(sessionId)
  if (session === null) return null
  return {
    title: redactSecrets(session.title ?? "Untitled session"),
    state: session.state,
    messages: store.messages(sessionId).map((message) => ({
      role: message.role,
      content: redactSecrets(message.content),
    })),
  }
}

export const exportSession = (
  store: LifecycleStore,
  sessionId: string,
  format: SessionExportFormat = "markdown",
): SessionExportResult | null => {
  const data = exportMessages(store, sessionId)
  if (data === null) return null
  let content: string
  if (format === "html") {
    const sections = data.messages.map((message) =>
      `<section class="message ${escapeHtml(message.role)}"><h2>${escapeHtml(roleLabel(message.role))}</h2><pre>${escapeHtml(message.content)}</pre></section>`)
    content = [
      "<!doctype html>",
      '<html lang="en"><head><meta charset="utf-8">',
      `<title>${escapeHtml(data.title)}</title>`,
      "<style>body{font-family:system-ui,sans-serif;max-width:860px;margin:2rem auto;padding:0 1rem;line-height:1.5}pre{white-space:pre-wrap;word-break:break-word;background:#f6f6f6;padding:1rem;border-radius:6px}section{margin:1.5rem 0}h2{font-size:0.95rem;text-transform:uppercase;color:#555}</style>",
      "</head><body>",
      `<h1>${escapeHtml(data.title)}</h1>`,
      `<p>Session ${escapeHtml(sessionId)} · ${escapeHtml(data.state)} · ${data.messages.length} messages</p>`,
      ...sections,
      "</body></html>",
      "",
    ].join("\n")
  } else {
    const lines = [
      `# ${data.title}`,
      "",
      `- Session: ${sessionId}`,
      `- Status: ${data.state}`,
      `- Messages: ${data.messages.length}`,
      "",
    ]
    for (const message of data.messages) {
      lines.push(`## ${roleLabel(message.role)}`, "", message.content, "")
    }
    content = lines.join("\n")
  }
  const truncated = content.length > MAX_EXPORT_CHARS
  if (truncated) content = content.slice(0, MAX_EXPORT_CHARS)
  return {
    format,
    filename: `session-${sessionId}.${format === "html" ? "html" : "md"}`,
    content,
    messageCount: data.messages.length,
  }
}

export interface UsageStatsBucket {
  readonly key: string
  readonly provider: string
  readonly model: string
  readonly runs: number
  readonly completed: number
  readonly failed: number
  readonly inputTokens?: number
  readonly outputTokens?: number
  readonly totalTokens?: number
  readonly reasoningTokens?: number
  readonly cacheReadInputTokens?: number
  readonly cacheWriteInputTokens?: number
  readonly costUsd?: number
  readonly pricedRuns: number
  readonly unpricedRuns: number
}

export interface UsageStatsReport extends UsageStatsBucket {
  readonly byModel: ReadonlyArray<UsageStatsBucket>
}

interface MutableBucket {
  key: string
  provider: string
  model: string
  runs: number
  completed: number
  failed: number
  inputTokens?: number
  outputTokens?: number
  totalTokens?: number
  reasoningTokens?: number
  cacheReadInputTokens?: number
  cacheWriteInputTokens?: number
  costUsd?: number
  pricedRuns: number
  unpricedRuns: number
}

const asRecord = (value: unknown): Record<string, unknown> | null =>
  typeof value === "object" && value !== null && !Array.isArray(value) ? value as Record<string, unknown> : null

const finiteNonNegative = (value: unknown): number | undefined =>
  typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : undefined

const addOptionalField = (value: number | undefined, current: number | undefined): number | undefined => {
  if (value === undefined) return current
  return (current ?? 0) + value
}

const newBucket = (key: string, provider: string, model: string): MutableBucket => ({
  key,
  provider,
  model,
  runs: 0,
  completed: 0,
  failed: 0,
  pricedRuns: 0,
  unpricedRuns: 0,
})

const accumulateBucket = (bucket: MutableBucket, status: string, result: unknown): void => {
  bucket.runs += 1
  if (status === "completed" || status === "max_turns") bucket.completed += 1
  else if (status !== "starting" && status !== "queued" && status !== "running_model" && status !== "running_tools" && status !== "cancelling") {
    bucket.failed += 1
  }
  const resultRecord = asRecord(result)
  const usage = asRecord(resultRecord?.usage)
  const cost = finiteNonNegative(usage?.cost)
  if (cost === undefined) {
    bucket.unpricedRuns += 1
  } else {
    bucket.pricedRuns += 1
    const nextCost = addOptionalField(cost, bucket.costUsd)
    if (nextCost !== undefined) bucket.costUsd = nextCost
  }
  const mergeField = (
    field: "inputTokens" | "outputTokens" | "totalTokens" | "reasoningTokens" | "cacheReadInputTokens" | "cacheWriteInputTokens",
    value: number | undefined,
  ): void => {
    if (value === undefined) return
    bucket[field] = (bucket[field] ?? 0) + value
  }
  mergeField("inputTokens", finiteNonNegative(usage?.inputTokens))
  mergeField("outputTokens", finiteNonNegative(usage?.outputTokens))
  mergeField("totalTokens", finiteNonNegative(usage?.totalTokens))
  mergeField("reasoningTokens", finiteNonNegative(usage?.reasoningTokens))
  mergeField("cacheReadInputTokens", finiteNonNegative(usage?.cacheReadInputTokens))
  mergeField("cacheWriteInputTokens", finiteNonNegative(usage?.cacheWriteInputTokens))
}

export const computeUsageStats = (store: LifecycleStore): UsageStatsReport => {
  const overall = newBucket("all", "", "")
  const byModel = new Map<string, MutableBucket>()
  for (const row of store.runUsageRows()) {
    const parameters = asRecord(row.parameters)
    const provider = typeof parameters?.provider === "string" && parameters.provider.length > 0
      ? parameters.provider
      : "unknown"
    const model = typeof parameters?.model === "string" && parameters.model.length > 0
      ? parameters.model
      : "unknown"
    const key = `${provider}/${model}`
    let bucket = byModel.get(key)
    if (bucket === undefined) {
      bucket = newBucket(key, provider, model)
      byModel.set(key, bucket)
    }
    accumulateBucket(bucket, row.status, row.result)
    accumulateBucket(overall, row.status, row.result)
  }
  const sorted = Array.from(byModel.values())
    .map((bucket) => ({ ...bucket }))
    .sort((first, second) => first.key.localeCompare(second.key))
  return { ...overall, byModel: sorted }
}

export interface DiagnosticsReport {
  readonly generatedAt: string
  readonly runtime: {
    readonly bunVersion: string
    readonly platform: string
    readonly arch: string
  }
  readonly sidecar: {
    readonly port: number
    readonly uptimeMs: number
  }
  readonly storage: {
    readonly sessions: number
    readonly runs: number
    readonly messages: number
    readonly toolExecutions: number
  }
  readonly checks: {
    readonly database: "ok"
    readonly secretRedaction: "active"
  }
}

export const buildDiagnosticsReport = (input: {
  readonly store: LifecycleStore
  readonly port: number
  readonly uptimeMs: number
  readonly now?: number
}): DiagnosticsReport => ({
  generatedAt: new Date(input.now ?? Date.now()).toISOString(),
  runtime: {
    bunVersion: typeof Bun !== "undefined" ? Bun.version : "unknown",
    platform: process.platform,
    arch: process.arch,
  },
  sidecar: {
    port: Number.isSafeInteger(input.port) && input.port >= 0 ? input.port : 0,
    uptimeMs: Math.max(0, Math.trunc(input.uptimeMs)),
  },
  storage: input.store.diagnosticsCounts(),
  checks: {
    database: "ok",
    secretRedaction: "active",
  },
})
