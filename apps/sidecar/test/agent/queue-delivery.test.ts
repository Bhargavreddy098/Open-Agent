import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { Message } from "@openagent/ai"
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
  const dir = mkdtempSync(join(tmpdir(), "openagent-queue-delivery-"))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  const lifecycle = new LifecycleStore(join(dir, "lifecycle.sqlite"))
  cleanup.push(() => lifecycle.close())
  const captured: Array<ReadonlyArray<string>> = []
  const engine = {
    id: "fixture",
    run: async (request: { readonly messages: ReadonlyArray<Message> }) => {
      captured.push(request.messages.map((message) => `${message.role}:${Message.text(message)}`))
      return { terminalStatus: "completed" as const, turns: 1, durationMs: 1, finish: { reason: "stop" } }
    },
  }
  const manager = new AgentRunManager({
    engine: engine as never,
    toolRegistry: new AgentToolRegistry(),
    lifecycle,
  })
  return { lifecycle, manager, captured }
}

const model = { id: "model", provider: "fixture" } as never

const runOnce = async (manager: AgentRunManager, sessionId: string, prompt: string): Promise<void> => {
  const { stream } = manager.startRun({
    sessionId,
    model,
    messages: [Message.user(prompt)],
    requestSignal: new AbortController().signal,
  })
  await new Response(stream).text()
}

describe("5.17 queued message delivery into live sessions", () => {
  test("delivers queued messages in order to the next run and marks them delivered", async () => {
    const { lifecycle, manager, captured } = fixture()
    const session = lifecycle.createSession("local")
    lifecycle.transitionSession(session.id, "active")
    lifecycle.enqueueQueuedMessage({ id: "q-1", sessionId: session.id, text: "then run tests", mode: "queue" })
    lifecycle.enqueueQueuedMessage({ id: "q-2", sessionId: session.id, text: "and lint", mode: "steer" })

    await runOnce(manager, session.id, "fix the bug")

    expect(captured).toHaveLength(1)
    expect(captured[0]).toEqual([
      "user:fix the bug",
      "user:then run tests",
      "user:and lint",
    ])
    expect(lifecycle.queuedMessages(session.id)).toHaveLength(0)
    expect(lifecycle.queuedMessages(session.id, true).map((entry) => entry.state)).toEqual([
      "delivered",
      "delivered",
    ])
  })

  test("queues are per session and not delivered into another session's run", async () => {
    const { lifecycle, manager, captured } = fixture()
    const first = lifecycle.createSession("local")
    const second = lifecycle.createSession("local")
    lifecycle.transitionSession(first.id, "active")
    lifecycle.transitionSession(second.id, "active")
    lifecycle.enqueueQueuedMessage({ id: "q-1", sessionId: first.id, text: "first only", mode: "queue" })

    await runOnce(manager, second.id, "second prompt")

    expect(captured[0]).toEqual(["user:second prompt"])
    expect(lifecycle.queuedMessages(first.id)).toHaveLength(1)
    expect(lifecycle.queuedMessages(second.id)).toHaveLength(0)
  })
})
