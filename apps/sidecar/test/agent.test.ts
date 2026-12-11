import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import { AI } from "@openagent/ai"
import { openaiCompatible } from "@openagent/ai/providers"
import { AgentRunManager } from "../src/agent-runtime.ts"
import { AgentToolRegistry, fixtureEchoTool, type HostAgentTool } from "../src/agent-tools.ts"
import { InMemorySecretVault } from "../src/secret-vault.ts"
import { createSidecarApp, startSidecarServer, type SidecarServerHandle } from "../src/server.ts"

interface ParsedSseEvent {
  readonly event: string
  readonly data: Record<string, unknown>
}

const TEST_TOKEN = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

const authHeaders = {
  Authorization: `Bearer ${TEST_TOKEN}`,
  "Content-Type": "application/json",
}

const parseSseText = (raw: string): ReadonlyArray<ParsedSseEvent> => {
  const blocks = raw
    .split(/\r?\n\r?\n/)
    .map((block) => block.trim())
    .filter((block) => block.length > 0)

  return blocks.map((block) => {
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
    return {
      event,
      data: dataText.length > 0 ? (JSON.parse(dataText) as Record<string, unknown>) : {},
    }
  })
}

const parseSseResponse = async (response: Response): Promise<ReadonlyArray<ParsedSseEvent>> =>
  parseSseText(await response.text())

const openAiSseResponse = (chunks: ReadonlyArray<Record<string, unknown>>): Response => {
  const payload = [
    ...chunks.map((chunk) => `data: ${JSON.stringify(chunk)}\n\n`),
    "data: [DONE]\n\n",
  ].join("")
  return new Response(payload, {
    status: 200,
    headers: { "content-type": "text/event-stream; charset=utf-8" },
  })
}

const makeToolCallChunks = (
  idPrefix: string,
  calls: ReadonlyArray<{ readonly id: string; readonly name: string; readonly argumentsJson: string }>,
  usage?: { readonly prompt_tokens: number; readonly completion_tokens: number; readonly total_tokens: number },
): ReadonlyArray<Record<string, unknown>> => [
  {
    id: `${idPrefix}-1`,
    choices: [
      {
        index: 0,
        delta: {
          role: "assistant",
          tool_calls: calls.map((call, idx) => ({
            index: idx,
            id: call.id,
            type: "function",
            function: { name: call.name, arguments: call.argumentsJson },
          })),
        },
        finish_reason: null,
      },
    ],
  },
  {
    id: `${idPrefix}-2`,
    choices: [{ index: 0, delta: {}, finish_reason: "tool_calls" }],
    ...(usage !== undefined ? { usage } : {}),
  },
]

const makeTextChunks = (
  idPrefix: string,
  text: string,
  usage?: { readonly prompt_tokens: number; readonly completion_tokens: number; readonly total_tokens: number },
): ReadonlyArray<Record<string, unknown>> => [
  {
    id: `${idPrefix}-1`,
    choices: [{ index: 0, delta: { role: "assistant", content: text }, finish_reason: null }],
  },
  {
    id: `${idPrefix}-2`,
    choices: [{ index: 0, delta: {}, finish_reason: "stop" }],
    ...(usage !== undefined ? { usage } : {}),
  },
]

interface SseChunkReader {
  read(): Promise<{ readonly done: boolean; readonly value?: Uint8Array }>
}

const readSseUntilEvent = async (
  reader: SseChunkReader,
  targetEvent: string,
): Promise<{ readonly events: Array<ParsedSseEvent>; readonly buffer: string }> => {
  const decoder = new TextDecoder()
  let buffer = ""
  const collected: Array<ParsedSseEvent> = []

  while (true) {
    const chunk = await reader.read()
    if (chunk.done) {
      break
    }
    buffer += decoder.decode(chunk.value, { stream: true })
    let splitIdx = buffer.indexOf("\n\n")
    while (splitIdx >= 0) {
      const frame = buffer.slice(0, splitIdx)
      buffer = buffer.slice(splitIdx + 2)
      const parsed = parseSseText(frame)
      collected.push(...parsed)
      if (parsed.some((ev) => ev.event === targetEvent)) {
        return { events: collected, buffer }
      }
      splitIdx = buffer.indexOf("\n\n")
    }
  }
  return { events: collected, buffer }
}

const drainSseReader = async (
  reader: SseChunkReader,
  initialBuffer: string,
): Promise<Array<ParsedSseEvent>> => {
  const decoder = new TextDecoder()
  let buffer = initialBuffer
  while (true) {
    const chunk = await reader.read()
    if (chunk.done) {
      break
    }
    buffer += decoder.decode(chunk.value, { stream: true })
  }
  return [...parseSseText(buffer)]
}

describe("Feature 006 Sidecar Core Agent Runtime", () => {
  const handles: Array<SidecarServerHandle> = []

  afterEach(async () => {
    while (handles.length > 0) {
      const handle = handles.pop()
      if (handle) {
        await handle.close()
      }
    }
  })

  test("1. executes fixture_echo tool call -> tool result -> final response via openaiCompatible and client.stream()", async () => {
    const seenBodies: Array<Record<string, unknown>> = []
    let callCount = 0

    const mockFetch = Object.assign(
      async (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
        const bodyText =
          input instanceof Request ? await input.text() : typeof init?.body === "string" ? init.body : "{}"
        seenBodies.push(JSON.parse(bodyText) as Record<string, unknown>)
        callCount += 1

        if (callCount === 1) {
          return openAiSseResponse(
            makeToolCallChunks(
              "turn-1",
              [{ id: "call_echo_1", name: "fixture_echo", argumentsJson: '{"text":"hello agent"}' }],
              { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 },
            ),
          )
        }

        return openAiSseResponse(
          makeTextChunks("turn-2", 'Echoed: "hello agent" (11 chars)', {
            prompt_tokens: 22,
            completion_tokens: 9,
            total_tokens: 31,
          }),
        )
      },
      { preconnect: (): void => {} },
    )

    const client = AI.make({ fetch: mockFetch })
    const defaultModel = openaiCompatible({
      apiKey: "sk-test",
      baseURL: "https://mock-agent.local/v1",
    }).model("gpt-4o-mini")

    const server = await startSidecarServer({
      token: TEST_TOKEN,
      client,
      defaultModel,
      enableFixtureTools: true,
    })
    handles.push(server)

    const res = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({
        prompt: "Echo hello agent",
        system: "Use fixture_echo when asked to echo.",
        tools: ["fixture_echo"],
      }),
    })

    expect(res.status).toBe(200)
    expect(res.headers.get("content-type")).toContain("text/event-stream")
    const runIdHeader = res.headers.get("x-openagent-run-id")
    expect(typeof runIdHeader).toBe("string")

    const events = await parseSseResponse(res)
    expect(events.some((ev) => ev.event === "finish")).toBe(false)

    const runStart = events.find((ev) => ev.event === "run-start")
    expect(runStart?.data).toMatchObject({
      type: "run-start",
      runId: runIdHeader,
      maxTurns: 8,
      maxDurationMs: 60_000,
      tools: ["fixture_echo"],
    })

    const toolCallEv = events.find((ev) => ev.event === "tool-call")
    expect(toolCallEv?.data).toMatchObject({
      type: "tool-call",
      runId: runIdHeader,
      turn: 1,
      id: "call_echo_1",
      name: "fixture_echo",
      input: { text: "hello agent" },
    })

    const toolResultEv = events.find((ev) => ev.event === "tool-result")
    expect(toolResultEv?.data).toMatchObject({
      type: "tool-result",
      runId: runIdHeader,
      turn: 1,
      id: "call_echo_1",
      name: "fixture_echo",
      output: { echoed: "hello agent", length: 11 },
      isError: false,
    })

    const turnFinishes = events.filter((ev) => ev.event === "turn-finish")
    expect(turnFinishes).toHaveLength(2)
    expect(turnFinishes[0]?.data).toMatchObject({
      type: "turn-finish",
      runId: runIdHeader,
      turn: 1,
      finish: { reason: "tool-calls" },
    })
    expect(turnFinishes[1]?.data).toMatchObject({
      type: "turn-finish",
      runId: runIdHeader,
      turn: 2,
      finish: { reason: "stop" },
    })

    const runFinishes = events.filter((ev) => ev.event === "run-finish")
    expect(runFinishes).toHaveLength(1)
    expect(runFinishes[0]?.data).toMatchObject({
      type: "run-finish",
      runId: runIdHeader,
      status: "completed",
      turns: 2,
      usage: { inputTokens: 32, outputTokens: 14, totalTokens: 46 },
    })

    expect(seenBodies).toHaveLength(2)
    const turn2Messages = seenBodies[1]?.messages as Array<Record<string, unknown>>
    expect(turn2Messages.map((m) => m.role)).toEqual(["system", "user", "assistant", "tool"])
    expect(turn2Messages[3]).toMatchObject({
      role: "tool",
      tool_call_id: "call_echo_1",
      content: JSON.stringify({ echoed: "hello agent", length: 11 }),
    })
  })

  test("2. executes multiple sequential tool calls within one turn and across turns in valid message order", async () => {
    const executionOrder: Array<string> = []
    const seenBodies: Array<Record<string, unknown>> = []
    let turnIndex = 0

    const stepTool: HostAgentTool = {
      name: "step_tool",
      description: "Records execution order deterministically",
      parameters: {
        type: "object",
        properties: { label: { type: "string" } },
        required: ["label"],
        additionalProperties: false,
      },
      parseInput: (raw) => {
        if (typeof raw === "object" && raw !== null && "label" in raw && typeof raw.label === "string") {
          return { ok: true, value: { label: raw.label } }
        }
        return { ok: false, error: "label must be a string" }
      },
      execute: async (input) => {
        const label = (input as { readonly label: string }).label
        executionOrder.push(`start:${label}`)
        await new Promise((r) => setTimeout(r, 15))
        executionOrder.push(`end:${label}`)
        return { step: label }
      },
    }

    const mockFetch = Object.assign(
      async (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
        const bodyText =
          input instanceof Request ? await input.text() : typeof init?.body === "string" ? init.body : "{}"
        seenBodies.push(JSON.parse(bodyText) as Record<string, unknown>)
        turnIndex += 1

        if (turnIndex === 1) {
          return openAiSseResponse(
            makeToolCallChunks("t1", [
              { id: "c1", name: "step_tool", argumentsJson: '{"label":"first"}' },
              { id: "c2", name: "step_tool", argumentsJson: '{"label":"second"}' },
            ]),
          )
        }
        if (turnIndex === 2) {
          return openAiSseResponse(
            makeToolCallChunks("t2", [
              { id: "c3", name: "fixture_echo", argumentsJson: '{"text":"third"}' },
            ]),
          )
        }
        return openAiSseResponse(makeTextChunks("t3", "All 3 steps complete"))
      },
      { preconnect: (): void => {} },
    )

    const client = AI.make({ fetch: mockFetch })
    const defaultModel = openaiCompatible({
      apiKey: "sk-test",
      baseURL: "https://mock-seq.local/v1",
    }).model("gpt-4o-mini")

    const server = await startSidecarServer({
      token: TEST_TOKEN,
      client,
      defaultModel,
      enableFixtureTools: true,
      agentTools: [stepTool],
    })
    handles.push(server)

    const res = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ prompt: "Run multi-step sequence" }),
    })
    expect(res.status).toBe(200)
    const events = await parseSseResponse(res)

    expect(executionOrder).toEqual(["start:first", "end:first", "start:second", "end:second"])

    const toolResults = events.filter((ev) => ev.event === "tool-result")
    expect(toolResults.map((ev) => [ev.data.id, ev.data.name])).toEqual([
      ["c1", "step_tool"],
      ["c2", "step_tool"],
      ["c3", "fixture_echo"],
    ])

    const turn3Messages = seenBodies[2]?.messages as Array<Record<string, unknown>>
    expect(turn3Messages.map((m) => m.role)).toEqual([
      "user",
      "assistant",
      "tool",
      "tool",
      "assistant",
      "tool",
    ])
    expect(turn3Messages[2]).toMatchObject({ role: "tool", tool_call_id: "c1" })
    expect(turn3Messages[3]).toMatchObject({ role: "tool", tool_call_id: "c2" })
    expect(turn3Messages[5]).toMatchObject({ role: "tool", tool_call_id: "c3" })

    const runFinish = events.find((ev) => ev.event === "run-finish")
    expect(runFinish?.data).toMatchObject({ status: "completed", turns: 3 })
  })

  test("3. returns isError:true without executing invalid calls (unknown tool, invalid JSON, schema invalid, throwing tool)", async () => {
    let executedInvalidSpy = false
    let executedThrowing = false
    let turn = 0

    const spyTool: HostAgentTool = {
      name: "strict_tool",
      description: "Strict schema tool",
      parameters: {
        type: "object",
        properties: { count: { type: "integer" } },
        required: ["count"],
        additionalProperties: false,
      },
      parseInput: (raw) => {
        if (
          typeof raw === "object" &&
          raw !== null &&
          "count" in raw &&
          typeof raw.count === "number" &&
          Number.isInteger(raw.count) &&
          Object.keys(raw).length === 1
        ) {
          return { ok: true, value: { count: raw.count } }
        }
        return { ok: false, error: "count must be the only integer property" }
      },
      execute: async () => {
        executedInvalidSpy = true
        return { ok: true }
      },
    }

    const throwingTool: HostAgentTool = {
      name: "throwing_tool",
      description: "Always throws",
      parameters: { type: "object", properties: {} },
      parseInput: (raw) => ({ ok: true, value: raw }),
      execute: async () => {
        executedThrowing = true
        throw new Error("simulated tool failure")
      },
    }

    const seenBodies: Array<Record<string, unknown>> = []
    const mockFetch = Object.assign(
      async (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
        const bodyText =
          input instanceof Request ? await input.text() : typeof init?.body === "string" ? init.body : "{}"
        seenBodies.push(JSON.parse(bodyText) as Record<string, unknown>)
        turn += 1
        if (turn === 1) {
          return openAiSseResponse(
            makeToolCallChunks("err-turn", [
              { id: "c_unknown", name: "nonexistent_tool", argumentsJson: '{"a":1}' },
              { id: "c_bad_json", name: "strict_tool", argumentsJson: "{not-valid-json" },
              { id: "c_bad_schema", name: "strict_tool", argumentsJson: '{"count":"wrong","extra":true}' },
              { id: "c_throws", name: "throwing_tool", argumentsJson: "{}" },
            ]),
          )
        }
        return openAiSseResponse(makeTextChunks("recover-turn", "Handled all tool errors safely"))
      },
      { preconnect: (): void => {} },
    )

    const client = AI.make({ fetch: mockFetch })
    const defaultModel = openaiCompatible({
      apiKey: "sk-test",
      baseURL: "https://mock-err-tools.local/v1",
    }).model("gpt-4o-mini")

    const server = await startSidecarServer({
      token: TEST_TOKEN,
      client,
      defaultModel,
      agentTools: [spyTool, throwingTool],
    })
    handles.push(server)

    const res = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ prompt: "Try broken tool calls" }),
    })

    expect(res.status).toBe(200)
    const events = await parseSseResponse(res)

    expect(executedInvalidSpy).toBe(false)
    expect(executedThrowing).toBe(true)

    const results = events.filter((ev) => ev.event === "tool-result")
    expect(results).toHaveLength(4)
    for (const r of results) {
      expect(r.data.isError).toBe(true)
    }
    expect(results[3]?.data.output).toEqual({ error: "simulated tool failure" })

    const runFinish = events.find((ev) => ev.event === "run-finish")
    expect(runFinish?.data).toMatchObject({ status: "completed", turns: 2 })
  })

  test("4. enforces maxTurns (status: max_turns) and maxDurationMs (status: timeout)", async () => {
    let fetchCalls = 0
    let toolExecutions = 0

    const countedEcho: HostAgentTool = {
      ...fixtureEchoTool,
      execute: async (input, ctx) => {
        toolExecutions += 1
        return fixtureEchoTool.execute(input, ctx)
      },
    }

    const mockFetch = Object.assign(
      async (): Promise<Response> => {
        fetchCalls += 1
        return openAiSseResponse(
          makeToolCallChunks(`loop-${fetchCalls}`, [
            { id: `call_${fetchCalls}`, name: "fixture_echo", argumentsJson: '{"text":"looping"}' },
          ]),
        )
      },
      { preconnect: (): void => {} },
    )

    const client = AI.make({ fetch: mockFetch })
    const defaultModel = openaiCompatible({
      apiKey: "sk-test",
      baseURL: "https://mock-limits.local/v1",
    }).model("gpt-4o-mini")

    const server = await startSidecarServer({
      token: TEST_TOKEN,
      client,
      defaultModel,
      agentTools: [countedEcho],
      agentLimits: { defaultMaxTurns: 2, maxAllowedTurns: 5 },
    })
    handles.push(server)

    const maxTurnsRes = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ prompt: "Loop forever", maxTurns: 2 }),
    })
    expect(maxTurnsRes.status).toBe(200)
    const maxTurnEvents = await parseSseResponse(maxTurnsRes)
    expect(fetchCalls).toBe(2)
    expect(toolExecutions).toBe(1) // Turn 1 tool executes; Turn 2 hits maxTurns so Turn 2 tools do not run
    expect(maxTurnEvents.filter((ev) => ev.event === "run-finish")).toHaveLength(1)
    expect(maxTurnEvents.find((ev) => ev.event === "run-finish")?.data).toMatchObject({
      status: "max_turns",
      turns: 2,
    })

    // Now test maxDurationMs timeout during cooperative tool execution
    let timeoutTurn = 0
    const timeoutFetch = Object.assign(
      async (): Promise<Response> => {
        timeoutTurn += 1
        return openAiSseResponse(
          makeToolCallChunks(`slow-${timeoutTurn}`, [
            {
              id: `slow_call_${timeoutTurn}`,
              name: "fixture_echo",
              argumentsJson: '{"text":"wait","delayMs":2000}',
            },
          ]),
        )
      },
      { preconnect: (): void => {} },
    )
    const timeoutServer = await startSidecarServer({
      token: TEST_TOKEN,
      client: AI.make({ fetch: timeoutFetch }),
      defaultModel,
      enableFixtureTools: true,
    })
    handles.push(timeoutServer)

    const startedAt = Date.now()
    const timeoutRes = await fetch(`http://127.0.0.1:${timeoutServer.port}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ prompt: "Slow tool", maxDurationMs: 60 }),
    })
    expect(timeoutRes.status).toBe(200)
    const timeoutEvents = await parseSseResponse(timeoutRes)
    const elapsedMs = Date.now() - startedAt

    expect(elapsedMs).toBeLessThan(1500)
    expect(timeoutTurn).toBe(1)
    expect(timeoutEvents.filter((ev) => ev.event === "run-finish")).toHaveLength(1)
    expect(timeoutEvents.find((ev) => ev.event === "run-finish")?.data).toMatchObject({
      status: "timeout",
    })
  })

  test("5. POST /v1/agent/runs/:runId/cancel interrupts active model requests and cooperative tools, emits single run-finish, and is idempotent", async () => {
    let modelAbortObserved = false
    let markModelStarted!: () => void
    const modelStarted = new Promise<void>((r) => {
      markModelStarted = r
    })

    const hangFetch = Object.assign(
      async (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
        markModelStarted()
        return new Promise<Response>((_resolve, reject) => {
          const signal = input instanceof Request ? input.signal : init?.signal
          if (signal?.aborted) {
            modelAbortObserved = true
            reject(new DOMException("Aborted", "AbortError"))
            return
          }
          signal?.addEventListener(
            "abort",
            () => {
              modelAbortObserved = true
              reject(new DOMException("Aborted", "AbortError"))
            },
            { once: true },
          )
        })
      },
      { preconnect: (): void => {} },
    )

    const defaultModel = openaiCompatible({
      apiKey: "sk-test",
      baseURL: "https://mock-cancel.local/v1",
    }).model("gpt-4o-mini")

    const server1 = await startSidecarServer({
      token: TEST_TOKEN,
      client: AI.make({ fetch: hangFetch }),
      defaultModel,
    })
    handles.push(server1)

    const unknownCancel = await fetch(`http://127.0.0.1:${server1.port}/v1/agent/runs/missing-id/cancel`, {
      method: "POST",
      headers: authHeaders,
    })
    expect(unknownCancel.status).toBe(404)
    expect(((await unknownCancel.json()) as { error: { code: string } }).error.code).toBe("RUN_NOT_FOUND")

    const sseRes = await fetch(`http://127.0.0.1:${server1.port}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ prompt: "Hang on model" }),
    })
    expect(sseRes.status).toBe(200)
    const runId = sseRes.headers.get("x-openagent-run-id")!
    expect(runId.length).toBeGreaterThan(0)

    await modelStarted
    const cancelRes1 = await fetch(`http://127.0.0.1:${server1.port}/v1/agent/runs/${runId}/cancel`, {
      method: "POST",
      headers: authHeaders,
    })
    expect(cancelRes1.status).toBe(200)
    expect(await cancelRes1.json()).toMatchObject({ runId, cancelled: true })

    const events1 = await parseSseResponse(sseRes)
    expect(modelAbortObserved).toBe(true)
    const runFinishes1 = events1.filter((ev) => ev.event === "run-finish")
    expect(runFinishes1).toHaveLength(1)
    expect(runFinishes1[0]?.data.status).toBe("cancelled")

    // Idempotent cancel after terminal completion
    const cancelRes2 = await fetch(`http://127.0.0.1:${server1.port}/v1/agent/runs/${runId}/cancel`, {
      method: "POST",
      headers: authHeaders,
    })
    expect(cancelRes2.status).toBe(200)
    expect(await cancelRes2.json()).toEqual({
      runId,
      cancelled: false,
      alreadyTerminal: true,
      status: "cancelled",
    })

    // 5b: Cancel during cooperative fixture_echo(delayMs)
    let toolStartedResolve!: () => void
    const toolStarted = new Promise<void>((r) => {
      toolStartedResolve = r
    })
    let toolAborted = false
    const observableEcho: HostAgentTool = {
      ...fixtureEchoTool,
      execute: async (input, context) => {
        toolStartedResolve()
        try {
          return await fixtureEchoTool.execute(input, context)
        } catch (error: unknown) {
          if (context.signal.aborted) {
            toolAborted = true
          }
          throw error
        }
      },
    }

    let modelCalls = 0
    const toolPhaseFetch = Object.assign(
      async (): Promise<Response> => {
        modelCalls += 1
        return openAiSseResponse(
          makeToolCallChunks("tool-cancel", [
            { id: "tc_1", name: "fixture_echo", argumentsJson: '{"text":"sleep","delayMs":3000}' },
          ]),
        )
      },
      { preconnect: (): void => {} },
    )

    const server2 = await startSidecarServer({
      token: TEST_TOKEN,
      client: AI.make({ fetch: toolPhaseFetch }),
      defaultModel,
      agentTools: [observableEcho],
    })
    handles.push(server2)

    const sseRes2 = await fetch(`http://127.0.0.1:${server2.port}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ prompt: "Run slow cooperative tool" }),
    })
    expect(sseRes2.status).toBe(200)
    const runId2 = sseRes2.headers.get("x-openagent-run-id")!
    const reader = sseRes2.body!.getReader()
    const prefix = await readSseUntilEvent(reader, "turn-finish")
    await toolStarted

    const startedCancel = Date.now()
    const cancelToolRes = await fetch(`http://127.0.0.1:${server2.port}/v1/agent/runs/${runId2}/cancel`, {
      method: "POST",
      headers: authHeaders,
    })
    expect(cancelToolRes.status).toBe(200)
    expect(await cancelToolRes.json()).toMatchObject({ runId: runId2, cancelled: true })

    const restEvents = await drainSseReader(reader, prefix.buffer)
    const allEvents2 = [...prefix.events, ...restEvents]
    expect(Date.now() - startedCancel).toBeLessThan(1500)
    expect(toolAborted).toBe(true)
    expect(modelCalls).toBe(1)
    expect(allEvents2.filter((ev) => ev.event === "tool-result")).toHaveLength(0)
    expect(allEvents2.filter((ev) => ev.event === "run-finish")).toHaveLength(1)
    expect(allEvents2.find((ev) => ev.event === "run-finish")?.data.status).toBe("cancelled")
  })

  test("6. SSE disconnection (AbortSignal and stream cancel) interrupts active model/tool execution and releases resources", async () => {
    let modelAborted = false
    let markModelStarted!: () => void
    const modelStarted = new Promise<void>((r) => {
      markModelStarted = r
    })

    const hangFetch = Object.assign(
      async (input: Parameters<typeof globalThis.fetch>[0], init?: RequestInit): Promise<Response> => {
        markModelStarted()
        return new Promise<Response>((_resolve, reject) => {
          const signal = input instanceof Request ? input.signal : init?.signal
          signal?.addEventListener(
            "abort",
            () => {
              modelAborted = true
              reject(new DOMException("Aborted", "AbortError"))
            },
            { once: true },
          )
        })
      },
      { preconnect: (): void => {} },
    )

    const defaultModel = openaiCompatible({
      apiKey: "sk-test",
      baseURL: "https://mock-disconnect.local/v1",
    }).model("gpt-4o-mini")

    const client1 = AI.make({ fetch: hangFetch })
    const toolRegistry = new AgentToolRegistry([fixtureEchoTool])
    const manager = new AgentRunManager({ client: client1, toolRegistry })
    const app = createSidecarApp({
      token: TEST_TOKEN,
      client: client1,
      defaultModel,
      agentToolRegistry: toolRegistry,
      agentRunManager: manager,
    })

    // 6a: AbortSignal disconnect
    const abortController = new AbortController()
    const req = new Request("http://127.0.0.1:12345/v1/agent/run", {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ prompt: "Disconnect mid-model" }),
      signal: abortController.signal,
    })
    const res1 = await app(req)
    expect(res1.status).toBe(200)
    expect(manager.activeRunCount).toBe(1)
    await modelStarted
    abortController.abort()
    await new Promise((r) => setTimeout(r, 50))
    expect(modelAborted).toBe(true)
    expect(manager.activeRunCount).toBe(0)

    // 6b: ReadableStream.cancel() during cooperative tool sleep
    let toolStartedResolve!: () => void
    const toolStarted = new Promise<void>((r) => {
      toolStartedResolve = r
    })
    let toolAborted = false
    const spyEcho: HostAgentTool = {
      ...fixtureEchoTool,
      execute: async (input, ctx) => {
        toolStartedResolve()
        try {
          return await fixtureEchoTool.execute(input, ctx)
        } catch (err: unknown) {
          if (ctx.signal.aborted) {
            toolAborted = true
          }
          throw err
        }
      },
    }
    const client2 = AI.make({
      fetch: Object.assign(
        async (): Promise<Response> =>
          openAiSseResponse(
            makeToolCallChunks("stream-cancel", [
              { id: "tc_sc", name: "fixture_echo", argumentsJson: '{"text":"wait","delayMs":3000}' },
            ]),
          ),
        { preconnect: (): void => {} },
      ),
    })
    const registry2 = new AgentToolRegistry([spyEcho])
    const manager2 = new AgentRunManager({ client: client2, toolRegistry: registry2 })
    const app2 = createSidecarApp({
      token: TEST_TOKEN,
      client: client2,
      defaultModel,
      agentToolRegistry: registry2,
      agentRunManager: manager2,
    })

    const res2 = await app2(
      new Request("http://127.0.0.1:12345/v1/agent/run", {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({ prompt: "Cancel stream reader" }),
      }),
    )
    expect(res2.status).toBe(200)
    expect(manager2.activeRunCount).toBe(1)
    const reader = res2.body!.getReader()
    await readSseUntilEvent(reader, "turn-finish")
    await toolStarted
    await reader.cancel("client closed")
    await new Promise((r) => setTimeout(r, 50))
    expect(toolAborted).toBe(true)
    expect(manager2.activeRunCount).toBe(0)
  })

  test("7. emits exactly one terminal run-finish event and zero event:finish frames on model error and normal completion", async () => {
    const errorFetch = Object.assign(
      async (): Promise<Response> =>
        new Response(JSON.stringify({ error: { message: "upstream rate limit" } }), {
          status: 429,
          headers: { "content-type": "application/json" },
        }),
      { preconnect: (): void => {} },
    )

    const defaultModel = openaiCompatible({
      apiKey: "sk-test",
      baseURL: "https://mock-error.local/v1",
    }).model("gpt-4o-mini")

    const server = await startSidecarServer({
      token: TEST_TOKEN,
      client: AI.make({ fetch: errorFetch }),
      defaultModel,
    })
    handles.push(server)

    const res = await fetch(`http://127.0.0.1:${server.port}/v1/agent/run`, {
      method: "POST",
      headers: authHeaders,
      body: JSON.stringify({ prompt: "Trigger error" }),
    })
    expect(res.status).toBe(200)
    const events = await parseSseResponse(res)

    expect(events.some((ev) => ev.event === "finish")).toBe(false)
    expect(events.filter((ev) => ev.event === "run-finish")).toHaveLength(1)
    const last = events[events.length - 1]
    expect(last?.event).toBe("run-finish")
    expect(last?.data).toMatchObject({
      type: "run-finish",
      status: "error",
      turns: 1,
      error: {
        kind: "rate-limit",
        status: 429,
        isRetryable: true,
      },
    })
  })

  test("8. rejects unauthorized (401), forbidden origin (403), credential fields (400), baseURL overrides (400), and invalid/unknown tools (400)", async () => {
    const dataDir = mkdtempSync(join(tmpdir(), "openagent-agent-sec-"))
    const vault = new InMemorySecretVault()
    let outboundCalls = 0
    const mockFetch = Object.assign(
      async (): Promise<Response> => {
        outboundCalls += 1
        return openAiSseResponse(makeTextChunks("unused", "unused"))
      },
      { preconnect: (): void => {} },
    )

    let server: SidecarServerHandle | undefined
    try {
      server = await startSidecarServer({
        token: TEST_TOKEN,
        dataDir,
        vault,
        client: AI.make({ fetch: mockFetch }),
        enableFixtureTools: true,
      })
      const baseUrl = `http://127.0.0.1:${server.port}`

      const connectRes = await fetch(`${baseUrl}/v1/providers/openai-compatible/connect`, {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          authMode: "apiKey",
          apiKey: "sk-stored-secret",
          baseURL: "https://trusted-agent.local/v1",
          skipValidation: true,
        }),
      })
      expect(connectRes.status).toBe(200)

      // 401 unauthorized
      const unauthRun = await fetch(`${baseUrl}/v1/agent/run`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ prompt: "hi" }),
      })
      expect(unauthRun.status).toBe(401)

      const unauthCancel = await fetch(`${baseUrl}/v1/agent/runs/some-id/cancel`, {
        method: "POST",
      })
      expect(unauthCancel.status).toBe(401)

      // 403 forbidden origin
      const badOrigin = await fetch(`${baseUrl}/v1/agent/run`, {
        method: "POST",
        headers: { ...authHeaders, Origin: "https://evil.example" },
        body: JSON.stringify({ prompt: "hi" }),
      })
      expect(badOrigin.status).toBe(403)

      // 400 forbidden credential fields
      for (const badCredBody of [
        { prompt: "hi", apiKey: "sk-leak" },
        { prompt: "hi", authToken: "tok" },
        { prompt: "hi", secret: "sec" },
        { prompt: "hi", headers: { Authorization: "Bearer x" } },
      ]) {
        const res = await fetch(`${baseUrl}/v1/agent/run`, {
          method: "POST",
          headers: authHeaders,
          body: JSON.stringify(badCredBody),
        })
        expect(res.status).toBe(400)
        expect(((await res.json()) as { error: { code: string } }).error.code).toBe(
          "FORBIDDEN_CREDENTIAL_FIELD",
        )
      }

      // 400 per-request baseURL override on stored connection
      const baseOverride = await fetch(`${baseUrl}/v1/agent/run`, {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({
          provider: "openai-compatible",
          model: "gpt-4o",
          baseURL: "https://attacker.example/v1",
          prompt: "exfiltrate",
        }),
      })
      expect(baseOverride.status).toBe(400)
      expect(((await baseOverride.json()) as { error: { code: string } }).error.code).toBe("INVALID_REQUEST")

      // 400 invalid tool formats & unknown client tools
      for (const badToolPayload of [
        { provider: "openai-compatible", model: "gpt-4o", prompt: "hi", tools: "fixture_echo" },
        { provider: "openai-compatible", model: "gpt-4o", prompt: "hi", tools: [123] },
        { provider: "openai-compatible", model: "gpt-4o", prompt: "hi", tools: [{ name: "fixture_echo" }] },
        { provider: "openai-compatible", model: "gpt-4o", prompt: "hi", tools: [""] },
        { provider: "openai-compatible", model: "gpt-4o", prompt: "hi", tools: ["unknown_tool"] },
        { provider: "openai-compatible", model: "gpt-4o", prompt: "hi", maxTurns: 0 },
        { provider: "openai-compatible", model: "gpt-4o", prompt: "hi", maxDurationMs: -1 },
      ]) {
        const badRes = await fetch(`${baseUrl}/v1/agent/run`, {
          method: "POST",
          headers: authHeaders,
          body: JSON.stringify(badToolPayload),
        })
        expect(badRes.status).toBe(400)
        expect(((await badRes.json()) as { error: { code: string } }).error.code).toBe("INVALID_REQUEST")
      }

      expect(outboundCalls).toBe(0)
    } finally {
      await server?.close()
      rmSync(dataDir, { recursive: true, force: true })
    }
  })

  test("9. main.ts registers fixture_echo only when OPENAGENT_ENABLE_FIXTURE_TOOL=1", async () => {
    const mainPath = resolve(import.meta.dir, "../src/main.ts")
    const spawnSidecar = async (enableFixture: boolean): Promise<Bun.Subprocess> =>
      Bun.spawn({
        cmd: ["bun", "run", mainPath],
        env: {
          ...process.env,
          OPENAGENT_SIDECAR_TOKEN: TEST_TOKEN,
          ...(enableFixture
            ? { OPENAGENT_ENABLE_FIXTURE_TOOL: "1" }
            : { OPENAGENT_ENABLE_FIXTURE_TOOL: "0" }),
        },
        stdout: "pipe",
        stderr: "pipe",
      })

    const readPort = async (child: Bun.Subprocess): Promise<number> => {
      const stdout = child.stdout
      if (stdout === undefined || stdout === null || typeof stdout === "number") {
        throw new Error("Expected piped stdout")
      }
      const reader = stdout.getReader()
      const decoder = new TextDecoder()
      let buf = ""
      while (true) {
        const chunk = await reader.read()
        if (chunk.done) {
          break
        }
        buf += decoder.decode(chunk.value, { stream: true })
        const nl = buf.indexOf("\n")
        if (nl >= 0) {
          reader.releaseLock()
          const parsed = JSON.parse(buf.slice(0, nl)) as { readonly port: number }
          return parsed.port
        }
      }
      throw new Error("Sidecar exited before handshake")
    }

    const childOff = await spawnSidecar(false)
    try {
      const port = await readPort(childOff)
      const res = await fetch(`http://127.0.0.1:${port}/v1/agent/run`, {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({ prompt: "hi", tools: ["fixture_echo"] }),
      })
      expect(res.status).toBe(400)
      expect(((await res.json()) as { error: { code: string } }).error.code).toBe("INVALID_REQUEST")
    } finally {
      childOff.kill()
      await childOff.exited
    }

    const childOn = await spawnSidecar(true)
    try {
      const port = await readPort(childOn)
      const res = await fetch(`http://127.0.0.1:${port}/v1/agent/run`, {
        method: "POST",
        headers: authHeaders,
        body: JSON.stringify({ prompt: "hi", tools: ["fixture_echo"] }),
      })
      // Passes tool validation and fails at model resolution (MODEL_NOT_CONFIGURED), proving fixture_echo is registered
      expect(res.status).toBe(400)
      expect(((await res.json()) as { error: { code: string } }).error.code).toBe(
        "MODEL_NOT_CONFIGURED",
      )
    } finally {
      childOn.kill()
      await childOn.exited
    }
  })
})
