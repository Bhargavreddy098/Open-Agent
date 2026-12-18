import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createSidecarApp } from "../../src/server.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"

const cleanup: Array<() => void> = []
afterEach(() => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) fn()
  }
})

const token = "3".repeat(64)
const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }

const fixture = () => {
  const dir = mkdtempSync(join(tmpdir(), "openagent-queue-edit-"))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  const store = new LifecycleStore(join(dir, "lifecycle.sqlite"))
  cleanup.push(() => store.close())
  return store
}

describe("5.17 host queue edit wiring", () => {
  test("edits only queued rows and preserves mode unless changed", () => {
    const store = fixture()
    const session = store.createSession("local")
    store.enqueueQueuedMessage({ id: "q-1", sessionId: session.id, text: "before", mode: "queue" })
    const edited = store.editQueuedMessage(session.id, "q-1", "after", undefined)
    expect(edited).toMatchObject({ id: "q-1", text: "after", mode: "queue", state: "queued" })
    const switched = store.editQueuedMessage(session.id, "q-1", "steer me", "steer")
    expect(switched).toMatchObject({ text: "steer me", mode: "steer" })
    expect(store.editQueuedMessage(session.id, "missing", "x")).toBeNull()
    expect(store.settleQueuedMessage(session.id, "q-1", "withdrawn")).toBe(true)
    expect(store.editQueuedMessage(session.id, "q-1", "too late")).toBeNull()
    expect(() => store.editQueuedMessage(session.id, "q-1", "   ")).toThrow()
  })

  test("PATCH /v1/sessions/:id/queue edits and validates the row", async () => {
    const store = fixture()
    const session = store.createSession("local")
    store.enqueueQueuedMessage({ id: "q-1", sessionId: session.id, text: "queued", mode: "queue" })
    const app = createSidecarApp({ token, lifecycle: store, approvalFingerprintKey: new Uint8Array(32).fill(4) })

    const edited = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/queue`, {
      method: "PATCH", headers, body: JSON.stringify({ id: "q-1", text: "edited text", mode: "steer" }),
    }))
    expect(edited.status).toBe(200)
    expect(await edited.json()).toMatchObject({ id: "q-1", text: "edited text", mode: "steer", state: "queued" })

    const missing = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/queue`, {
      method: "PATCH", headers, body: JSON.stringify({ id: "q-missing", text: "x" }),
    }))
    expect(missing.status).toBe(404)
    expect(await missing.json()).toMatchObject({ error: { code: "QUEUED_MESSAGE_NOT_FOUND" } })

    for (const body of [
      { id: "q-1", text: "   " },
      { id: "bad id", text: "x" },
      { id: "q-1", text: "x", mode: "inject" },
      { id: "q-1", text: "x", extra: true },
    ]) {
      const bad = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/queue`, {
        method: "PATCH", headers, body: JSON.stringify(body),
      }))
      expect(bad.status).toBe(400)
    }
  })
})

describe("5.16 host mid-run model re-pin route", () => {
  test("validates the request and fails closed without an active run", async () => {
    const store = fixture()
    const session = store.createSession("local")
    const app = createSidecarApp({ token, lifecycle: store, approvalFingerprintKey: new Uint8Array(32).fill(4) })

    for (const body of [
      { model: "" },
      { model: "gpt-6.2", extra: true },
      { model: "gpt-6.2", reasoningEffort: "" },
      { model: "gpt-6.2", reasoningEffort: "x".repeat(33) },
    ]) {
      const bad = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/model`, {
        method: "POST", headers, body: JSON.stringify(body),
      }))
      expect(bad.status).toBe(400)
    }

    const noRun = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/model`, {
      method: "POST", headers, body: JSON.stringify({ model: "gpt-6.2", reasoningEffort: "high" }),
    }))
    expect(noRun.status).toBe(409)
    expect(await noRun.json()).toMatchObject({ error: { code: "MODEL_REPIN_REJECTED" } })
  })
})
