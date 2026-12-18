import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { Message } from "@openagent/ai"
import { createSdkExecutionEngine } from "../../src/agent/engine.ts"
import { AgentRunManager } from "../../src/agent/runtime.ts"
import { AgentToolRegistry } from "../../src/agent/tools.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"

const cleanup: Array<() => void> = []
afterEach(() => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) fn()
  }
})

const fixture = () => {
  const dir = mkdtempSync(join(tmpdir(), "openagent-steering-"))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  const lifecycle = new LifecycleStore(join(dir, "lifecycle.sqlite"))
  cleanup.push(() => lifecycle.close())
  return lifecycle
}

const model = { id: "model", provider: "fixture" } as never

describe("5.17 in-turn steering delivery", () => {
  test("consumeSteering delivers only steer-mode rows and leaves queue-mode rows pending", async () => {
    const lifecycle = fixture()
    const session = lifecycle.createSession("local")
    lifecycle.transitionSession(session.id, "active")
    let steeredText: ReadonlyArray<string> = []
    const manager = new AgentRunManager({
      engine: {
        id: "fixture",
        run: async (request: { readonly consumeSteering?: () => ReadonlyArray<Message> }, controls: { onStatus: (status: "running_model") => void }) => {
          lifecycle.enqueueQueuedMessage({ id: "q-steer", sessionId: session.id, text: "steer now", mode: "steer" })
          lifecycle.enqueueQueuedMessage({ id: "q-later", sessionId: session.id, text: "next run", mode: "queue" })
          controls.onStatus("running_model")
          steeredText = (request.consumeSteering?.() ?? []).map((message) => Message.text(message))
          return { terminalStatus: "completed" as const }
        },
      } as never,
      toolRegistry: new AgentToolRegistry(),
      lifecycle,
    })
    const { stream } = manager.startRun({
      sessionId: session.id,
      model,
      messages: [Message.user("start")],
      requestSignal: new AbortController().signal,
    })
    await new Response(stream).text()
    expect(steeredText).toEqual(["steer now"])
    expect(lifecycle.queuedMessages(session.id).map((entry) => entry.id)).toEqual(["q-later"])
    const settled = lifecycle.queuedMessages(session.id, true)
    expect(settled.find((entry) => entry.id === "q-steer")?.state).toBe("delivered")
    expect(settled.find((entry) => entry.id === "q-later")?.state).toBe("queued")
  })

  test("SDK engine appends steered messages before the next model call", async () => {
    const seen: Array<ReadonlyArray<string>> = []
    let steerOnce = true
    const client = {
      stream: (request: { readonly messages: ReadonlyArray<Message> }) => {
        seen.push(request.messages.map((message) => `${message.role}:${Message.text(message)}`))
        return (async function* () {
          yield { type: "text-delta", id: "t1", text: "ok" }
        })()
      },
    }
    const engine = createSdkExecutionEngine({ client: client as never, toolRegistry: new AgentToolRegistry() })
    let emitted = 0
    const outcome = await engine.run({
      runId: "run-1",
      model,
      messages: [Message.user("first")],
      maxTurns: 2,
      toolDefinitions: [],
      allowedToolNames: new Set(),
      signal: new AbortController().signal,
      consumeSteering: () => {
        if (!steerOnce) return []
        steerOnce = false
        return [Message.user("steer before turn")]
      },
    }, {
      emit: () => { emitted += 1 },
      onStatus: () => {},
      onTurnStart: () => {},
      onTurnResolved: () => {},
      recordAssistantMessage: () => {},
      saveCheckpoint: () => {},
      recordToolResult: () => {},
    })
    expect(outcome.terminalStatus).toBe("completed")
    expect(seen[0]).toEqual(["user:first", "user:steer before turn"])
    expect(emitted).toBeGreaterThan(0)
  })
})
