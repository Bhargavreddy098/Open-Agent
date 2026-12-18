import { afterEach, describe, expect, test } from "bun:test"
import { mkdirSync, mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createSidecarApp } from "../../src/server.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"
import { CommentsError, createWorkspaceComments } from "../../src/workspace/comments.ts"
import { createWorkspaceManager } from "../../src/workspace/manager.ts"

const cleanup: Array<() => void> = []
afterEach(() => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) fn()
  }
})

const token = "f".repeat(64)
const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }

const fixture = () => {
  const root = mkdtempSync(join(tmpdir(), "openagent-comments-"))
  cleanup.push(() => rmSync(root, { recursive: true, force: true }))
  const dataDir = join(root, "data")
  mkdirSync(dataDir, { recursive: true })
  const projectA = join(root, "a")
  const projectB = join(root, "b")
  mkdirSync(projectA, { recursive: true })
  mkdirSync(projectB, { recursive: true })
  const store = new LifecycleStore(join(root, "lifecycle.sqlite"))
  cleanup.push(() => store.close())
  const manager = createWorkspaceManager({ store, dataDir })
  const a = manager.openFolder(projectA)
  const b = manager.openFolder(projectB)
  return { store, manager, comments: createWorkspaceComments({ store }), a, b }
}

describe("6.3 inline review comments", () => {
  test("stores workspace-scoped comments with validation and resolve/delete lifecycle", () => {
    const { comments, a, b } = fixture()
    expect(comments.list(a.id)).toEqual([])
    expect(() => comments.list("missing")).toThrow(CommentsError)

    const created = comments.create(a.id, "src/app.ts", 10, "  Check this branch  ")
    expect(created).toMatchObject({ workspaceId: a.id, path: "src/app.ts", line: 10, body: "Check this branch", resolvedAt: null })
    comments.create(a.id, "README.md", 1, "Second")
    expect(comments.list(a.id).map((item) => item.path)).toEqual(["README.md", "src/app.ts"])
    expect(comments.list(b.id)).toEqual([])

    const resolved = comments.resolve(a.id, created.id, true)
    expect(resolved.resolvedAt).toBeNumber()
    expect(comments.resolve(a.id, created.id, false).resolvedAt).toBeNull()
    expect(() => comments.resolve(b.id, created.id, true)).toThrow(CommentsError)

    for (const bad of [
      ["", 1, "x"], ["/abs.ts", 1, "x"], ["../escape.ts", 1, "x"], ["src\\win.ts", 1, "x"],
      [".git/config", 1, "x"], ["src/app.ts", 0, "x"], ["src/app.ts", 1.5, "x"], ["src/app.ts", 1, "   "],
      ["src/app.ts", 1, "x".repeat(4001)], ["src/app.ts", 1, "a\u0000b"],
    ] as const) {
      expect(() => comments.create(a.id, bad[0], bad[1], bad[2])).toThrow(CommentsError)
    }
    comments.remove(a.id, created.id)
    expect(() => comments.remove(a.id, created.id)).toThrow(CommentsError)
  })

  test("routes list/create/resolve/delete and denies cross-workspace ids", async () => {
    const { store, a, b } = fixture()
    const app = createSidecarApp({ token, lifecycle: store })
    const created = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/comments`, {
      method: "POST", headers, body: JSON.stringify({ path: "src/app.ts", line: 12, body: "nit" }),
    }))
    expect(created.status).toBe(201)
    const comment = await created.json() as { id: string; resolvedAt: number | null }
    const listed = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/comments`, { headers }))
    expect(listed.status).toBe(200)
    expect(await listed.json()).toMatchObject({ comments: [{ id: comment.id, path: "src/app.ts", line: 12 }] })
    const resolved = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/comments/${comment.id}`, {
      method: "PATCH", headers, body: JSON.stringify({ resolved: true }),
    }))
    expect(resolved.status).toBe(200)
    expect(await resolved.json()).toMatchObject({ resolvedAt: expect.any(Number) })
    const cross = await app(new Request(`http://127.0.0.1/v1/workspaces/${b.id}/comments/${comment.id}`, {
      method: "DELETE", headers,
    }))
    expect(cross.status).toBe(404)
    const removed = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/comments/${comment.id}`, {
      method: "DELETE", headers,
    }))
    expect(removed.status).toBe(204)
    const bad = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/comments`, {
      method: "POST", headers, body: JSON.stringify({ path: "../x", line: 1, body: "x" }),
    }))
    expect(bad.status).toBe(400)
  })
})
