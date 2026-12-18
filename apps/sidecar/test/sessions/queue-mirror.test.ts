import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { Message } from "@openagent/ai"
import type { AgentExecutionEngine } from "../../src/agent/engine.ts"
import { AgentRunManager } from "../../src/agent/runtime.ts"
import { AgentToolRegistry } from "../../src/agent/tools.ts"
import { createSidecarApp } from "../../src/server.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"

const cleanup: Array<() => Promise<void> | void> = []
afterEach(async () => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) await fn()
  }
})

const token = "6".repeat(64)
const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }
const model = { id: "model", provider: "fixture" } as never

const waitFor = async (predicate: () => boolean, label: string): Promise<void> => {
  const deadline = Date.now() + 3000
  while (!predicate()) {
    if (Date.now() >= deadline) throw new Error(`Timed out waiting for ${label}`)
    await new Promise<void>((resolve) => setTimeout(resolve, 10))
  }
}

const fixture = () => {
  const dir = mkdtempSync(join(tmpdir(), "openagent-queue-mirror-"))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  const lifecycle = new LifecycleStore(join(dir, "lifecycle.sqlite"))
  cleanup.push(() => lifecycle.close())
  const session = lifecycle.createSession("local")
  lifecycle.transitionSession(session.id, "active")
  return { lifecycle, session }
}

describe("5.17 ACP live queue mirroring", () => {
  test("PATCH and DELETE mirror edits/withdrawals into an active live queue and settle on completion", async () => {
    const { lifecycle, session } = fixture()
    const edits: Array<{ queueId: string; text: string; mode?: string }> = []
    const withdrawals: string[] = []
    const reported: string[] = []
    let registered = false
    let releaseRun: (() => void) | undefined
    const runReleased = new Promise<void>((resolve) => {
      releaseRun = resolve
    })
    const engine: AgentExecutionEngine = {
      id: "mirror-fixture",
      run: async (request) => {
        request.registerLiveQueue?.({
          edit: async (queueId, text, mode) => {
            edits.push({ queueId, text, ...(mode !== undefined ? { mode } : {}) })
          },
          withdraw: async (queueId) => {
            withdrawals.push(queueId)
          },
        })
        registered = true
        const timer = setInterval(() => {
          const entries = request.consumeSteeringEntries?.() ?? []
          for (const entry of entries) {
            reported.push(entry.id)
            request.reportSteeringResult?.(entry.id, { status: "queued", acpQueueId: `acp-${entry.id}` })
          }
        }, 10)
        try {
          await runReleased
        } finally {
          clearInterval(timer)
          request.registerLiveQueue?.(null)
        }
        return { terminalStatus: "completed" }
      },
    }
    const manager = new AgentRunManager({ engine, toolRegistry: new AgentToolRegistry(), lifecycle })
    const app = createSidecarApp({
      token,
      lifecycle,
      approvalFingerprintKey: new Uint8Array(32).fill(8),
      agentRunManager: manager,
    })
    const { stream } = manager.startRun({
      sessionId: session.id,
      model,
      messages: [Message.user("work")],
      requestSignal: new AbortController().signal,
    })
    const streamDone = new Response(stream).text()
    await waitFor(() => registered, "engine registration")

    const created = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/queue`, {
      method: "POST", headers, body: JSON.stringify({ text: "steer me", mode: "steer" }),
    }))
    expect(created.status).toBe(201)
    const queued = await created.json() as { id: string }
    await waitFor(() => reported.includes(queued.id), "steering entry consumption")

    const edited = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/queue`, {
      method: "PATCH", headers, body: JSON.stringify({ id: queued.id, text: "edited live", mode: "steer" }),
    }))
    expect(edited.status).toBe(200)
    expect(await edited.json()).toMatchObject({ id: queued.id, text: "edited live" })
    expect(edits).toEqual([{ queueId: `acp-${queued.id}`, text: "edited live", mode: "steer" }])

    const second = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/queue`, {
      method: "POST", headers, body: JSON.stringify({ text: "withdraw me", mode: "steer" }),
    }))
    const secondQueued = await second.json() as { id: string }
    await waitFor(() => reported.includes(secondQueued.id), "second steering entry consumption")

    const removed = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/queue?id=${secondQueued.id}`, {
      method: "DELETE", headers,
    }))
    expect(removed.status).toBe(200)
    expect(await removed.json()).toMatchObject({ withdrawn: 1 })
    expect(withdrawals).toEqual([`acp-${secondQueued.id}`])
    expect(lifecycle.queuedMessages(session.id).map((entry) => entry.id)).toEqual([queued.id])

    releaseRun?.()
    await streamDone
    expect(lifecycle.queuedMessages(session.id)).toEqual([])
  })

  test("returns 409 QUEUE_MIRROR_REJECTED and settles the row when the live queue already read it", async () => {
    const { lifecycle, session } = fixture()
    let registered = false
    let proceed: (() => void) | undefined
    const proceedPromise = new Promise<void>((resolve) => {
      proceed = resolve
    })
    let consumed = false
    let releaseRun: (() => void) | undefined
    const runReleased = new Promise<void>((resolve) => {
      releaseRun = resolve
    })
    const engine: AgentExecutionEngine = {
      id: "mirror-conflict",
      run: async (request) => {
        request.registerLiveQueue?.({
          edit: async () => {
            throw new Error("The model has read it already.")
          },
          withdraw: async () => {
            throw new Error("The model has read it already.")
          },
        })
        registered = true
        await proceedPromise
        const entry = request.consumeSteeringEntries?.()?.[0]
        if (entry !== undefined) {
          request.reportSteeringResult?.(entry.id, { status: "queued", acpQueueId: "acp-conflict" })
        }
        consumed = true
        await runReleased
        return { terminalStatus: "completed" }
      },
    }
    const manager = new AgentRunManager({ engine, toolRegistry: new AgentToolRegistry(), lifecycle })
    const app = createSidecarApp({
      token,
      lifecycle,
      approvalFingerprintKey: new Uint8Array(32).fill(8),
      agentRunManager: manager,
    })
    const { stream } = manager.startRun({
      sessionId: session.id,
      model,
      messages: [Message.user("work")],
      requestSignal: new AbortController().signal,
    })
    const streamDone = new Response(stream).text()
    await waitFor(() => registered, "engine registration")
    lifecycle.enqueueQueuedMessage({ id: "queued-conflict", sessionId: session.id, text: "live", mode: "steer" })
    proceed?.()
    await waitFor(() => consumed, "entry consumption")

    const patched = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/queue`, {
      method: "PATCH", headers, body: JSON.stringify({ id: "queued-conflict", text: "edited" }),
    }))
    expect(patched.status).toBe(409)
    expect(await patched.json()).toMatchObject({ error: { code: "QUEUE_MIRROR_REJECTED" } })
    expect(lifecycle.queuedMessages(session.id)).toEqual([])
    releaseRun?.()
    await streamDone
  })
})
