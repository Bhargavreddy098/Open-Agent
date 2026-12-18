import { afterEach, describe, expect, test } from "bun:test"
import { mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createSidecarApp } from "../../src/server.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"
import { ActivityError, createActivityService } from "../../src/workspace/activity.ts"

const cleanup: Array<() => void> = []
afterEach(() => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) fn()
  }
})

const token = "2".repeat(64)
const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }

const fixture = () => {
  const dir = mkdtempSync(join(tmpdir(), "openagent-activity-"))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  const store = new LifecycleStore(join(dir, "lifecycle.sqlite"))
  cleanup.push(() => store.close())
  return { store, activity: createActivityService({ store }) }
}

describe("6.7 activity feed and unread state", () => {
  test("records run and trash activity, filters unread and marks read", () => {
    const { store, activity } = fixture()
    const session = store.createSession("ws-activity")
    store.createRun(session.id, "run-activity", {}, [])
    store.transition("run-activity", "queued")
    store.transition("run-activity", "running_model")
    store.transition("run-activity", "completed")
    const trashed = store.createSession("ws-activity")
    expect(store.trashSession(trashed.id)).toBe("ok")

    const feed = activity.list({ limit: 10 })
    expect(feed.unreadCount).toBe(2)
    expect(feed.items.map((item) => item.kind)).toContain("session-trashed")
    expect(feed.items.map((item) => item.kind)).toContain("run-completed")
    expect(feed.items.every((item) => item.readAt === null)).toBe(true)
    expect(feed.items.find((item) => item.kind === "run-completed")).toMatchObject({
      sessionId: session.id, runId: "run-activity", summary: "Run completed",
    })

    const first = feed.items[0]
    expect(first).toBeDefined()
    const partial = activity.markRead({ ids: [first?.id ?? ""] })
    expect(partial.updated).toBe(1)
    expect(partial.unreadCount).toBe(1)
    expect(activity.markRead({ ids: [first?.id ?? ""] }).updated).toBe(0)
    expect(activity.list({ unreadOnly: true }).items).toHaveLength(1)
    expect(activity.markRead({ all: true })).toMatchObject({ updated: 1, unreadCount: 0 })
    expect(activity.list().items.every((item) => item.readAt !== null)).toBe(true)

    expect(() => activity.list({ limit: 201 })).toThrow(ActivityError)
    expect(() => activity.list({ limit: 0 })).toThrow(ActivityError)
    expect(() => activity.markRead({ ids: [] })).toThrow(ActivityError)
    expect(() => activity.markRead({ all: true, ids: ["a"] })).toThrow(ActivityError)
    expect(() => activity.markRead({ ids: ["bad space"] })).toThrow(ActivityError)
    expect(() => store.recordActivity("BAD KIND", "x")).toThrow()
    expect(() => store.recordActivity("ok-kind", "x".repeat(241))).toThrow()
  })

  test("routes list, filter and mark read with strict validation", async () => {
    const { store, activity } = fixture()
    store.recordActivity("run-completed", "Run completed", "session-1", "run-1")
    store.recordActivity("approval-requested", "Approval requested: bash", "session-1", "run-1")
    const app = createSidecarApp({ token, lifecycle: store })

    const listed = await app(new Request("http://127.0.0.1/v1/activity?limit=10", { headers }))
    expect(listed.status).toBe(200)
    const listedJson = await listed.json() as { items: Array<{ id: string; kind: string }>; unreadCount: number }
    expect(listedJson.unreadCount).toBe(2)
    expect(listedJson.items.map((item) => item.kind)).toEqual(["approval-requested", "run-completed"])

    const one = await app(new Request("http://127.0.0.1/v1/activity/read", {
      method: "POST", headers, body: JSON.stringify({ ids: [listedJson.items[0]?.id] }),
    }))
    expect(one.status).toBe(200)
    expect(await one.json()).toEqual({ updated: 1, unreadCount: 1 })
    const unread = await app(new Request("http://127.0.0.1/v1/activity?unreadOnly=1", { headers }))
    const unreadJson = await unread.json() as { items: Array<{ kind: string }>; unreadCount: number }
    expect(unreadJson).toMatchObject({ unreadCount: 1, items: [{ kind: "run-completed" }] })
    const all = await app(new Request("http://127.0.0.1/v1/activity/read", {
      method: "POST", headers, body: JSON.stringify({ all: true }),
    }))
    expect(await all.json()).toEqual({ updated: 1, unreadCount: 0 })
    expect(await activity.list()).toMatchObject({ unreadCount: 0 })

    const badQuery = await app(new Request("http://127.0.0.1/v1/activity?limit=abc", { headers }))
    expect(badQuery.status).toBe(400)
    const badBody = await app(new Request("http://127.0.0.1/v1/activity/read", {
      method: "POST", headers, body: JSON.stringify({ ids: "nope" }),
    }))
    expect(badBody.status).toBe(400)
    const wrongMethod = await app(new Request("http://127.0.0.1/v1/activity", { method: "POST", headers }))
    expect(wrongMethod.status).toBe(405)
  })
})
