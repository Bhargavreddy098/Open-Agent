import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { LifecycleStore } from "../../src/sessions/store.ts"

const cleanup: Array<() => void> = []
afterEach(() => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) fn()
  }
})

const fixture = () => {
  const dir = mkdtempSync(join(tmpdir(), "openagent-queue-cleanup-"))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  const store = new LifecycleStore(join(dir, "lifecycle.sqlite"))
  cleanup.push(() => store.close())
  return store
}

describe("5.17 queue cancel cleanup", () => {
  test("cancelling or interrupting a run withdraws queued messages", () => {
    const store = fixture()
    const session = store.createSession("ws-queue")
    store.createRun(session.id, "run-1", {}, [])
    store.transition("run-1", "queued")
    store.transition("run-1", "running_model")
    store.enqueueQueuedMessage({ id: "q-1", sessionId: session.id, runId: "run-1", text: "later", mode: "queue" })
    store.enqueueQueuedMessage({ id: "q-2", sessionId: session.id, runId: "run-1", text: "steer", mode: "steer" })
    expect(store.queuedMessages(session.id)).toHaveLength(2)
    expect(store.transition("run-1", "cancelled", "user_cancel")).toBe(true)
    expect(store.queuedMessages(session.id)).toHaveLength(0)
    expect(store.queuedMessages(session.id, true).map((message) => message.state)).toEqual(["withdrawn", "withdrawn"])

    store.createRun(session.id, "run-2", {}, [])
    store.transition("run-2", "queued")
    store.transition("run-2", "running_model")
    store.enqueueQueuedMessage({ id: "q-3", sessionId: session.id, text: "after restart", mode: "queue" })
    expect(store.transition("run-2", "interrupted", "sidecar_restart")).toBe(true)
    expect(store.queuedMessages(session.id)).toHaveLength(0)
  })

  test("normal completion keeps queued messages, trashing withdraws them", () => {
    const store = fixture()
    const session = store.createSession("ws-queue")
    store.createRun(session.id, "run-1", {}, [])
    store.transition("run-1", "queued")
    store.transition("run-1", "running_model")
    store.enqueueQueuedMessage({ id: "q-1", sessionId: session.id, text: "follow up", mode: "queue" })
    expect(store.transition("run-1", "completed")).toBe(true)
    expect(store.queuedMessages(session.id)).toHaveLength(1)

    expect(store.trashSession(session.id)).toBe("ok")
    expect(store.queuedMessages(session.id)).toHaveLength(0)
    expect(store.queuedMessages(session.id, true).map((message) => message.state)).toEqual(["withdrawn"])
  })
})
