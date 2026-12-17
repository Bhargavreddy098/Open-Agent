import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { AI, Secret } from "@openagent/ai"
import { createSdkExecutionEngine } from "../../src/agent/engine.ts"
import { AgentRunManager } from "../../src/agent/runtime.ts"
import { AgentToolRegistry, fixtureEchoTool, type HostAgentTool } from "../../src/agent/tools.ts"
import { createSidecarApp } from "../../src/server.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"

const TEST_TOKEN = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
const authHeaders = {
  Authorization: `Bearer ${TEST_TOKEN}`,
  "Content-Type": "application/json",
}
const resolverOptions = {
  env: { BIFROST_BASE_URL: "https://gateway.invalid/v1" },
  resolveCredential: async () => ({ providerId: "custom", apiKey: Secret.make("sk-test") }),
}

interface ParsedSseEvent {
  readonly event: string
  readonly data: Record<string, unknown>
}

const parseSseText = (raw: string): ReadonlyArray<ParsedSseEvent> =>
  raw
    .split(/\r?\n\r?\n/)
    .map((block) => block.trim())
    .filter((block) => block.length > 0)
    .map((block) => {
      let event = "message"
      const dataLines: Array<string> = []
      for (const line of block.split(/\r?\n/)) {
        if (line.startsWith("event:")) {
          event = line.slice("event:".length).trim()
        } else if (line.startsWith("data:")) {
          dataLines.push(line.slice("data:".length).trim())
        }
      }
      const dataText = dataLines.join("\n")
      return { event, data: dataText.length > 0 ? (JSON.parse(dataText) as Record<string, unknown>) : {} }
    })

const openAiSseResponse = (chunks: ReadonlyArray<Record<string, unknown>>): Response =>
  new Response(
    [...chunks.map((chunk) => `data: ${JSON.stringify(chunk)}\n\n`), "data: [DONE]\n\n"].join(""),
    { status: 200, headers: { "content-type": "text/event-stream; charset=utf-8" } },
  )

const fixtureChunks = (): { readonly turn1: ReadonlyArray<Record<string, unknown>>; readonly turn2: ReadonlyArray<Record<string, unknown>> } => ({
  turn1: [
    {
      id: "turn-1",
      choices: [
        {
          index: 0,
          delta: {
            role: "assistant",
            tool_calls: [
              {
                index: 0,
                id: "call_echo_1",
                type: "function",
                function: { name: "fixture_echo", arguments: '{"text":"hello regression"}' },
              },
            ],
          },
          finish_reason: null,
        },
      ],
    },
    {
      id: "turn-1b",
      choices: [{ index: 0, delta: {}, finish_reason: "tool_calls" }],
      usage: { prompt_tokens: 20, completion_tokens: 10, total_tokens: 30 },
    },
  ],
  turn2: [
    {
      id: "turn-2",
      choices: [{ index: 0, delta: { role: "assistant", content: "Echoed regression." }, finish_reason: null }],
    },
    {
      id: "turn-2b",
      choices: [{ index: 0, delta: {}, finish_reason: "stop" }],
      usage: { prompt_tokens: 22, completion_tokens: 9, total_tokens: 31 },
    },
  ],
})

const tempDirs: Array<string> = []
const stores: Array<LifecycleStore> = []

afterEach(() => {
  while (stores.length > 0) {
    stores.pop()?.close()
  }
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop()
    if (dir) {
      rmSync(dir, { recursive: true, force: true })
    }
  }
})

describe("015A internal harness execution contract", () => {
  test("AgentToolRegistry rejects tools without a declared or known execution capability", () => {
    const registry = new AgentToolRegistry()
    const missing = { ...fixtureEchoTool, name: "bash", capability: undefined } as unknown as HostAgentTool
    expect(() => registry.register(missing)).toThrow(/execution capability metadata/)
    const unknown = {
      ...fixtureEchoTool,
      name: "bash",
      capability: { kind: "host-shell" },
    } as unknown as HostAgentTool
    expect(() => registry.register(unknown)).toThrow(/unknown execution capability kind/)
    expect(registry.has("bash")).toBe(false)
  })


  test("records the full SSE sequence and persisted run row for a deterministic run", async () => {
    const dataDir = mkdtempSync(join(tmpdir(), "openagent-exec-contract-"))
    tempDirs.push(dataDir)
    const lifecycle = new LifecycleStore(join(dataDir, "lifecycle.sqlite"))
    stores.push(lifecycle)

    const tools = fixtureChunks()
    let fetchCall = 0
    const mockFetch = Object.assign(
      async (): Promise<Response> => {
        fetchCall += 1
        return openAiSseResponse(fetchCall === 1 ? tools.turn1 : tools.turn2)
      },
      { preconnect: (): void => {} },
    )
    const client = AI.make({ fetch: mockFetch })
    const toolRegistry = new AgentToolRegistry([fixtureEchoTool])

    let engineExecutions = 0
    const sdkEngine = createSdkExecutionEngine({ client, toolRegistry })
    const manager = new AgentRunManager({
      engine: {
        id: sdkEngine.id,
        run: (request, controls) => {
          engineExecutions += 1
          return sdkEngine.run(request, controls)
        },
      },
      toolRegistry,
      lifecycle,
    })

    const app = createSidecarApp({
      token: TEST_TOKEN,
      client,
      resolverOptions,
      agentRunManager: manager,
      lifecycle,
    })

    const response = await app(
      new Request("http://127.0.0.1:12345/v1/agent/run", {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          connectionId: "fixture",
          model: "model",
          prompt: "Echo regression prompt",
          system: "Use fixture_echo when asked to echo.",
          tools: ["fixture_echo"],
        }),
      }),
    )
    expect(response.status).toBe(200)
    const runId = response.headers.get("x-openagent-run-id")
    expect(typeof runId).toBe("string")
    const events = parseSseText(await response.text())

    expect(engineExecutions).toBe(1)
    expect(fetchCall).toBe(2)

    const normalized = events.map((ev) => {
      const data = { ...ev.data }
      if (typeof data.runId === "string") {
        data.runId = "<runId>"
      }
      if (ev.event === "run-start" && typeof data.startedAt === "number") {
        data.startedAt = "<startedAt>"
      }
      if (ev.event === "run-finish" && typeof data.durationMs === "number") {
        data.durationMs = "<durationMs>"
      }
      return { event: ev.event, data }
    })

    expect(normalized).toEqual([
      {
        event: "run-start",
        data: {
          type: "run-start",
          runId: "<runId>",
          status: "running_model",
          maxTurns: 8,
          maxDurationMs: 60000,
          startedAt: "<startedAt>",
          tools: ["fixture_echo"],
        },
      },
      { event: "turn-start", data: { type: "turn-start", runId: "<runId>", turn: 1 } },
      {
        event: "tool-call-start",
        data: { type: "tool-call-start", id: "call_echo_1", name: "fixture_echo", runId: "<runId>", turn: 1 },
      },
      {
        event: "tool-call-delta",
        data: { type: "tool-call-delta", id: "call_echo_1", delta: '{"text":"hello regression"}', runId: "<runId>", turn: 1 },
      },
      {
        event: "tool-call",
        data: {
          type: "tool-call",
          id: "call_echo_1",
          name: "fixture_echo",
          input: { text: "hello regression" },
          runId: "<runId>",
          turn: 1,
        },
      },
      {
        event: "turn-finish",
        data: {
          type: "turn-finish",
          runId: "<runId>",
          turn: 1,
          finish: { reason: "tool-calls", raw: "tool_calls" },
          usage: {
            inputTokens: 20,
            outputTokens: 10,
            totalTokens: 30,
            native: { prompt_tokens: 20, completion_tokens: 10, total_tokens: 30 },
          },
        },
      },
      {
        event: "tool-result",
        data: {
          type: "tool-result",
          runId: "<runId>",
          turn: 1,
          id: "call_echo_1",
          name: "fixture_echo",
          output: { echoed: "hello regression", length: 16 },
          isError: false,
        },
      },
      { event: "turn-start", data: { type: "turn-start", runId: "<runId>", turn: 2 } },
      { event: "text-start", data: { type: "text-start", id: "text-0", runId: "<runId>", turn: 2 } },
      {
        event: "text-delta",
        data: { type: "text-delta", id: "text-0", text: "Echoed regression.", runId: "<runId>", turn: 2 },
      },
      { event: "text-end", data: { type: "text-end", id: "text-0", runId: "<runId>", turn: 2 } },
      {
        event: "turn-finish",
        data: {
          type: "turn-finish",
          runId: "<runId>",
          turn: 2,
          finish: { reason: "stop", raw: "stop" },
          usage: {
            inputTokens: 22,
            outputTokens: 9,
            totalTokens: 31,
            native: { prompt_tokens: 22, completion_tokens: 9, total_tokens: 31 },
          },
        },
      },
      {
        event: "run-finish",
        data: {
          type: "run-finish",
          runId: "<runId>",
          status: "completed",
          turns: 2,
          durationMs: "<durationMs>",
          finish: { reason: "stop", raw: "stop" },
          usage: { inputTokens: 42, outputTokens: 19, totalTokens: 61 },
          message: {
            role: "assistant",
            content: [{ type: "text", text: "Echoed regression." }],
          },
        },
      },
    ])

    const runRow = lifecycle.run(runId as string)
    expect(runRow).not.toBeNull()
    expect({
      ...runRow,
      id: "<runId>",
      sessionId: "<sessionId>",
      startedAt: typeof runRow?.startedAt,
      finishedAt: typeof runRow?.finishedAt,
      result: { ...runRow?.result, durationMs: "<durationMs>" },
    }).toEqual({
      id: "<runId>",
      sessionId: "<sessionId>",
      status: "completed",
      revision: 2,
      result: {
        turns: 2,
        durationMs: "<durationMs>",
        usage: { inputTokens: 42, outputTokens: 19, totalTokens: 61 },
      },
      parameters: {
        model: "custom/model",
        provider: "bifrost",
        maxTurns: 8,
        maxDurationMs: 60000,
        tools: ["fixture_echo"],
      },
      startedAt: "number",
      finishedAt: "number",
    })

    const sessionId = runRow?.sessionId as string
    expect(lifecycle.messages(sessionId).map(({ role, content }) => ({ role, content }))).toEqual([
      { role: "user", content: "Echo regression prompt" },
      { role: "assistant", content: "" },
      { role: "assistant", content: "Echoed regression." },
    ])
    const checkpointRows = lifecycle.checkpoints(sessionId).map((row) => lifecycle.checkpoint((row as { readonly id: string }).id))
    expect(checkpointRows.map((checkpoint) => checkpoint?.state.turn).sort()).toEqual([1, 2])
    const firstTurnCheckpoint = checkpointRows.find((checkpoint) => checkpoint?.state.turn === 1)
    expect(firstTurnCheckpoint?.state.toolResults).toEqual([])
    const secondTurnCheckpoint = checkpointRows.find((checkpoint) => checkpoint?.state.turn === 2)
    expect(secondTurnCheckpoint?.state.toolResults).toEqual([
      { id: "call_echo_1", name: "fixture_echo", isError: false },
    ])
    expect(secondTurnCheckpoint?.state.conversation).toEqual([
      { role: "user", content: "Echo regression prompt" },
      { role: "assistant", content: "" },
      { role: "assistant", content: "Echoed regression." },
    ])
  })
})
