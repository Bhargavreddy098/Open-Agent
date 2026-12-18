import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createSidecarApp } from "../../src/server.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"
import {
  buildDiagnosticsReport,
  computeUsageStats,
  exportSession,
  redactSecrets,
} from "../../src/workspace/report.ts"

const cleanup: Array<() => void> = []

afterEach(() => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) fn()
  }
})

const createStore = (): LifecycleStore => {
  const dir = mkdtempSync(join(tmpdir(), "openagent-reports-"))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  const store = new LifecycleStore(join(dir, "store.sqlite"))
  cleanup.push(() => store.close())
  return store
}

const runTurn = (
  store: LifecycleStore,
  sessionId: string,
  runId: string,
  parameters: { readonly model?: string; readonly provider?: string },
  messages: ReadonlyArray<{ readonly role: "user" | "assistant" | "tool"; readonly content: string }>,
  result: Record<string, unknown> | null,
  terminal: "completed" | "error" = "completed",
): void => {
  store.createRun(sessionId, runId, parameters, [])
  store.transition(runId, "queued")
  store.transition(runId, "running_model")
  for (const message of messages) store.recordMessage(runId, message)
  if (terminal === "completed") {
    store.transition(runId, "completed", undefined, {
      turns: 1,
      durationMs: 10,
      ...(result !== null ? { usage: result } : {}),
    } as never)
  } else {
    store.transition(runId, "error")
  }
}

describe("6.7 export redaction and usage statistics", () => {
  test("redacts bearer tokens, API keys, URL credentials, JWTs and private keys", () => {
    const raw = [
      "Authorization: Bearer abc123tok",
      "sk-1234567890abcdef",
      "api_key=supersecret",
      "https://user:pass123@example.test/path",
      "OPENAGENT_TOKEN=value123",
      "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.abcdefghijkl",
      "-----BEGIN RSA PRIVATE KEY-----",
      "MIIEowIBAAKCAQEA",
      "-----END RSA PRIVATE KEY-----",
    ].join("\n")
    const redacted = redactSecrets(raw)
    for (const secret of ["abc123tok", "sk-1234567890abcdef", "supersecret", "pass123", "value123", "eyJhbGci", "MIIEowIBAAKCAQEA"]) {
      expect(redacted).not.toContain(secret)
    }
    expect(redacted).toContain("[redacted]")
    expect(redactSecrets("plain text survives")).toBe("plain text survives")
  })

  test("exports markdown and HTML with redaction and escaping", () => {
    const store = createStore()
    const session = store.createSession("ws-export")
    runTurn(store, session.id, "run-export", { model: "gpt-export", provider: "openai" }, [
      { role: "user", content: "Use Bearer secret-token-123 and api_key=sk-1234567890abcdef" },
      { role: "assistant", content: "<script>alert('x')</script> done secret_token=Number.MAX_SAFE_INTEGER" },
    ], { inputTokens: 10, outputTokens: 5, totalTokens: 15, cost: 0.02 })

    const markdown = exportSession(store, session.id, "markdown")
    expect(markdown).not.toBeNull()
    expect(markdown?.filename).toBe(`session-${session.id}.md`)
    expect(markdown?.messageCount).toBe(2)
    expect(markdown?.content).toContain("## User")
    expect(markdown?.content).toContain("## Assistant")
    expect(markdown?.content).not.toContain("secret-token-123")
    expect(markdown?.content).not.toContain("sk-1234567890abcdef")
    expect(markdown?.content).not.toContain("supersecret007")

    const html = exportSession(store, session.id, "html")
    expect(html?.filename).toBe(`session-${session.id}.html`)
    expect(html?.content).toContain("&lt;script&gt;")
    expect(html?.content).not.toContain("<script>alert")
    expect(html?.content).not.toContain("secret-token-123")
    expect(exportSession(store, "missing-session")).toBeNull()
  })

  test("aggregates usage per model while keeping unknown values absent and zero measured", () => {
    const store = createStore()
    const first = store.createSession("ws-stats")
    runTurn(store, first.id, "run-a", { model: "gpt-stats", provider: "openai" }, [], {
      inputTokens: 10, outputTokens: 5, totalTokens: 15, reasoningTokens: 3,
      cacheReadInputTokens: 2, cost: 0.02,
    })
    runTurn(store, first.id, "run-b", { model: "gpt-stats", provider: "openai" }, [], {
      inputTokens: 7, cost: 0,
    })
    runTurn(store, first.id, "run-c", { model: "claude-stats", provider: "anthropic" }, [], null)
    runTurn(store, first.id, "run-d", { model: "claude-stats", provider: "anthropic" }, [], null, "error")

    const stats = computeUsageStats(store)
    expect(stats.runs).toBe(4)
    expect(stats.completed).toBe(3)
    expect(stats.failed).toBe(1)
    expect(stats.inputTokens).toBe(17)
    expect(stats.outputTokens).toBe(5)
    expect(stats.costUsd).toBe(0.02)
    expect(stats.pricedRuns).toBe(2)
    expect(stats.unpricedRuns).toBe(2)
    const gpt = stats.byModel.find((bucket) => bucket.model === "gpt-stats")!
    expect(gpt.inputTokens).toBe(17)
    expect(gpt.costUsd).toBe(0.02)
    expect(gpt.pricedRuns).toBe(2)
    expect(gpt.unpricedRuns).toBe(0)
    const claude = stats.byModel.find((bucket) => bucket.model === "claude-stats")!
    expect(claude.runs).toBe(2)
    expect(claude.completed).toBe(1)
    expect(claude.failed).toBe(1)
    expect(claude.inputTokens).toBeUndefined()
    expect(claude.outputTokens).toBeUndefined()
    expect(claude.costUsd).toBeUndefined()
    expect(claude.pricedRuns).toBe(0)
    expect(claude.unpricedRuns).toBe(2)
  })

  test("serves export, stats and redacted diagnostics routes", async () => {
    const store = createStore()
    const session = store.createSession("ws-routes")
    runTurn(store, session.id, "run-r", { model: "gpt-routes", provider: "openai" }, [
      { role: "user", content: "token=assertBudget(raw.thresholdTokens," },
    ], { inputTokens: 4, cost: 0.01 })
    const token = "d".repeat(64)
    const headers = { Authorization: `Bearer ${token}` }
    const app = createSidecarApp({ token, lifecycle: store, getPort: () => 4321 })

    const exported = await app(new Request(
      `http://127.0.0.1/v1/sessions/${session.id}/export?format=markdown`,
      { headers },
    ))
    expect(exported.status).toBe(200)
    const exportJson = await exported.json() as { format: string; content: string }
    expect(exportJson.format).toBe("markdown")
    expect(exportJson.content).not.toContain("supersecret123")

    const badFormat = await app(new Request(
      `http://127.0.0.1/v1/sessions/${session.id}/export?format=pdf`,
      { headers },
    ))
    expect(badFormat.status).toBe(400)
    const missing = await app(new Request("http://127.0.0.1/v1/sessions/missing/export", { headers }))
    expect(missing.status).toBe(404)

    const stats = await app(new Request("http://127.0.0.1/v1/stats/usage", { headers }))
    expect(stats.status).toBe(200)
    expect(await stats.json()).toMatchObject({ runs: 1, completed: 1, costUsd: 0.01 })

    const diagnostics = await app(new Request("http://127.0.0.1/v1/diagnostics", { headers }))
    expect(diagnostics.status).toBe(200)
    const diagJson = await diagnostics.json() as {
      runtime: { platform: string }
      sidecar: { port: number; uptimeMs: number }
      storage: { sessions: number; runs: number; messages: number }
      checks: { database: string; secretRedaction: string }
    }
    expect(diagJson.sidecar.port).toBe(4321)
    expect(diagJson.storage.sessions).toBe(1)
    expect(diagJson.storage.runs).toBe(1)
    expect(diagJson.checks).toEqual({ database: "ok", secretRedaction: "active" })
    expect(typeof diagJson.runtime.platform).toBe("string")

    const direct = buildDiagnosticsReport({ store, port: 1, uptimeMs: 5, now: 0 })
    expect(direct.generatedAt).toBe("1970-01-01T00:00:00.000Z")
    expect(direct.sidecar).toEqual({ port: 1, uptimeMs: 5 })
  })
})
