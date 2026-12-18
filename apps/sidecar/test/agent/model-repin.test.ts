import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { Message } from "@openagent/ai"
import type { AgentExecutionEngine } from "../../src/agent/engine.ts"
import { AgentRunManager } from "../../src/agent/runtime.ts"
import { AgentToolRegistry } from "../../src/agent/tools.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"

const cleanup: Array<() => Promise<void> | void> = []
afterEach(async () => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) await fn()
  }
})

const model = { id: "initial", provider: "fixture" } as never

const fixture = (engine: AgentExecutionEngine) => {
  const dir = mkdtempSync(join(tmpdir(), "openagent-model-repin-"))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  const lifecycle = new LifecycleStore(join(dir, "lifecycle.sqlite"))
  cleanup.push(() => lifecycle.close())
  const session = lifecycle.createSession("local")
  lifecycle.transitionSession(session.id, "active")
  const manager = new AgentRunManager({ engine, toolRegistry: new AgentToolRegistry(), lifecycle })
  return { lifecycle, session, manager }
}

describe("5.16 mid-run model re-pin", () => {
  test("forwards re-pin to the active live model control and maps rejection", async () => {
    const calls: Array<{ readonly model: string; readonly effort: string | undefined }> = []
    let registered = false
    let release: (() => void) | undefined
    const released = new Promise<void>((resolve) => {
      release = resolve
    })
    const engine: AgentExecutionEngine = {
      id: "repin-fixture",
      run: async (request) => {
        request.registerModelRepin?.({
          repin: async (nextModel, reasoningEffort) => {
            calls.push({ model: nextModel, effort: reasoningEffort })
            if (nextModel === "reject-me") throw new Error("MODEL_PIN_VIOLATION")
          },
        })
        registered = true
        await released
        return { terminalStatus: "completed" }
      },
    }
    const { session, manager } = fixture(engine)
    const { stream } = manager.startRun({
      sessionId: session.id,
      model,
      messages: [Message.user("work")],
      requestSignal: new AbortController().signal,
    })
    const streamDone = new Response(stream).text()
    while (!registered) await new Promise<void>((resolve) => setTimeout(resolve, 10))

    expect(await manager.repinLiveModel(session.id, "next-model", "high")).toBe("repinned")
    expect(calls).toEqual([{ model: "next-model", effort: "high" }])
    await expect(manager.repinLiveModel(session.id, "reject-me")).rejects.toMatchObject({
      status: 409,
      code: "MODEL_REPIN_REJECTED",
    })
    await expect(manager.repinLiveModel(session.id, "   ")).rejects.toMatchObject({ status: 400 })
    expect(await manager.repinLiveModel("missing-session", "next-model")).toBe("none")
    release?.()
    await streamDone
  })
})
