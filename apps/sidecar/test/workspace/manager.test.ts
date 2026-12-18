import { afterEach, describe, expect, test } from "bun:test"
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createSidecarApp } from "../../src/server.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"
import { WorkspaceError, createWorkspaceManager } from "../../src/workspace/manager.ts"

const cleanup: Array<() => void> = []

afterEach(() => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) fn()
  }
})

const token = "d".repeat(64)
const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }

const fixture = () => {
  const root = mkdtempSync(join(tmpdir(), "openagent-workspace-manager-"))
  cleanup.push(() => rmSync(root, { recursive: true, force: true }))
  const dataDir = join(root, "data")
  mkdirSync(dataDir, { recursive: true })
  const workspaceA = join(root, "project-a")
  const workspaceB = join(root, "project-b")
  mkdirSync(workspaceA, { recursive: true })
  mkdirSync(workspaceB, { recursive: true })
  const filePath = join(root, "not-a-folder.txt")
  writeFileSync(filePath, "x", "utf8")
  const store = new LifecycleStore(join(root, "lifecycle.sqlite"))
  cleanup.push(() => store.close())
  const manager = createWorkspaceManager({ store, dataDir })
  return { root, dataDir, workspaceA, workspaceB, filePath, store, manager }
}

describe("6.1 workspace manager service", () => {
  test("opens physical folders, stores recent ordering, pin and explicit trust", () => {
    const { workspaceA, workspaceB, filePath, manager } = fixture()
    for (const bad of ["relative/path", "", `${workspaceA}\u0000x`]) {
      expect(() => manager.openFolder(bad)).toThrow(WorkspaceError)
    }
    expect(() => manager.openFolder(join(workspaceA, "missing"))).toThrow(WorkspaceError)
    expect(() => manager.openFolder(filePath)).toThrow(WorkspaceError)

    const a = manager.openFolder(workspaceA)
    expect(a).toMatchObject({ path: workspaceA, name: "project-a", trusted: false, pinned: false })
    const again = manager.openFolder(workspaceA)
    expect(again.id).toBe(a.id)
    const b = manager.openFolder(workspaceB)
    expect(manager.recent().map((item) => item.id)).toEqual([b.id, a.id])

    expect(manager.setPinned(a.id, true).pinned).toBe(true)
    expect(manager.recent().map((item) => item.id)).toEqual([a.id, b.id])
    expect(manager.setTrust(a.id, true).trusted).toBe(true)
    expect(manager.setTrust(a.id, false).trusted).toBe(false)
    expect(() => manager.setTrust("missing", true)).toThrow(WorkspaceError)
    expect(() => manager.setPinned("missing", true)).toThrow(WorkspaceError)

    manager.removeRecent(b.id)
    expect(manager.recent().map((item) => item.id)).toEqual([a.id])
    expect(() => manager.removeRecent(b.id)).toThrow(WorkspaceError)
  })

  test("detects active workspace conflicts and manages project groups", () => {
    const { workspaceA, workspaceB, manager } = fixture()
    const a = manager.openFolder(workspaceA)
    const b = manager.openFolder(workspaceB)
    const lock = manager.lock(a.id, "window-1")
    expect(lock.workspaceId).toBe(a.id)
    expect(manager.lock(a.id, "window-1")).toEqual(lock)
    expect(() => manager.lock(a.id, "window-2")).toThrow(WorkspaceError)
    try {
      manager.lock(a.id, "window-2")
    } catch (error: unknown) {
      expect(error).toBeInstanceOf(WorkspaceError)
      if (error instanceof WorkspaceError) expect(error.code).toBe("WORKSPACE_IN_USE")
    }
    expect(manager.locks().map((item) => item.workspaceId)).toEqual([a.id])
    expect(() => manager.removeRecent(a.id)).toThrow(WorkspaceError)
    expect(() => manager.release(a.id, "window-2")).toThrow(WorkspaceError)
    expect(manager.release(a.id, "window-1")).toBe(true)
    expect(manager.release(a.id, "window-1")).toBe(false)

    const group = manager.createGroup("Backend")
    expect(group.workspaceIds).toEqual([])
    expect(manager.addGroupMember(group.id, a.id)).toBe(true)
    expect(manager.addGroupMember(group.id, a.id)).toBe(false)
    expect(manager.addGroupMember(group.id, b.id)).toBe(true)
    expect(manager.groups()).toEqual([{ ...group, workspaceIds: [a.id, b.id].sort() }])
    expect(manager.removeGroupMember(group.id, a.id)).toBe(true)
    expect(manager.groups()[0]?.workspaceIds).toEqual([b.id])
    expect(() => manager.createGroup("backend")).toThrow(WorkspaceError)
    expect(() => manager.addGroupMember("missing", b.id)).toThrow(WorkspaceError)
    expect(() => manager.addGroupMember(group.id, "missing")).toThrow(WorkspaceError)
    manager.deleteGroup(group.id)
    expect(manager.groups()).toEqual([])
    expect(() => manager.deleteGroup(group.id)).toThrow(WorkspaceError)
  })

  test("reports bounded storage statistics without host paths", () => {
    const { dataDir, manager } = fixture()
    mkdirSync(join(dataDir, "lifecycle"), { recursive: true })
    mkdirSync(join(dataDir, "skills"), { recursive: true })
    writeFileSync(join(dataDir, "lifecycle", "a.bin"), Buffer.alloc(5))
    writeFileSync(join(dataDir, "skills", "b.txt"), "abc", "utf8")
    const stats = manager.storageStats()
    expect(stats.totalBytes).toBe(8)
    expect(stats.totalFiles).toBe(2)
    expect(stats.areas.find((area) => area.area === "lifecycle")).toEqual({ area: "lifecycle", bytes: 5, files: 1 })
    expect(stats.areas.find((area) => area.area === "skills")).toEqual({ area: "skills", bytes: 3, files: 1 })
    expect(JSON.stringify(stats)).not.toContain(dataDir)
  })
})

describe("6.1 workspace manager routes", () => {
  test("serves recents, open, trust, pin, locks, groups and storage stats", async () => {
    const { workspaceA, workspaceB, manager } = fixture()
    const app = createSidecarApp({ token, workspaceManager: manager })

    const opened = await app(new Request("http://127.0.0.1/v1/workspaces/open", {
      method: "POST", headers, body: JSON.stringify({ path: workspaceA }),
    }))
    expect(opened.status).toBe(200)
    const a = await opened.json() as { id: string; name: string; trusted: boolean }
    expect(a.name).toBe("project-a")
    const openedB = await app(new Request("http://127.0.0.1/v1/workspaces/open", {
      method: "POST", headers, body: JSON.stringify({ path: workspaceB }),
    }))
    expect(openedB.status).toBe(200)

    const recents = await app(new Request("http://127.0.0.1/v1/workspaces?limit=10", { headers }))
    expect(recents.status).toBe(200)
    const recentsJson = await recents.json() as { workspaces: Array<{ id: string }> }
    expect(recentsJson.workspaces).toHaveLength(2)

    const trust = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/trust`, {
      method: "POST", headers, body: JSON.stringify({ trusted: true }),
    }))
    expect(trust.status).toBe(200)
    expect(await trust.json()).toMatchObject({ trusted: true })
    const pin = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/pin`, {
      method: "POST", headers, body: JSON.stringify({ pinned: true }),
    }))
    expect(pin.status).toBe(200)
    expect(await pin.json()).toMatchObject({ pinned: true })

    const lock = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/lock`, {
      method: "POST", headers, body: JSON.stringify({ ownerId: "window-1" }),
    }))
    expect(lock.status).toBe(200)
    const conflict = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/lock`, {
      method: "POST", headers, body: JSON.stringify({ ownerId: "window-2" }),
    }))
    expect(conflict.status).toBe(409)
    expect(await conflict.json()).toMatchObject({ error: { code: "WORKSPACE_IN_USE" } })
    const release = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/lock?ownerId=window-1`, {
      method: "DELETE", headers,
    }))
    expect(release.status).toBe(200)
    expect(await release.json()).toEqual({ released: true })

    const groupCreated = await app(new Request("http://127.0.0.1/v1/workspace-groups", {
      method: "POST", headers, body: JSON.stringify({ name: "Backend" }),
    }))
    expect(groupCreated.status).toBe(201)
    const group = await groupCreated.json() as { id: string }
    const member = await app(new Request(`http://127.0.0.1/v1/workspace-groups/${group.id}/members`, {
      method: "POST", headers, body: JSON.stringify({ workspaceId: a.id }),
    }))
    expect(member.status).toBe(200)
    expect(await member.json()).toEqual({ added: true })
    const groups = await app(new Request("http://127.0.0.1/v1/workspace-groups", { headers }))
    expect(await groups.json()).toMatchObject({ groups: [{ name: "Backend", workspaceIds: [a.id] }] })
    const removed = await app(new Request(
      `http://127.0.0.1/v1/workspace-groups/${group.id}/members?workspaceId=${a.id}`,
      { method: "DELETE", headers },
    ))
    expect(await removed.json()).toEqual({ removed: true })

    const stats = await app(new Request("http://127.0.0.1/v1/storage/stats", { headers }))
    expect(stats.status).toBe(200)
    expect(await stats.json()).toMatchObject({ totalBytes: 0, totalFiles: 0 })

    const badOpen = await app(new Request("http://127.0.0.1/v1/workspaces/open", {
      method: "POST", headers, body: JSON.stringify({ path: "relative", extra: 1 }),
    }))
    expect(badOpen.status).toBe(400)
    const missing = await app(new Request("http://127.0.0.1/v1/workspaces/missing/trust", {
      method: "POST", headers, body: JSON.stringify({ trusted: true }),
    }))
    expect(missing.status).toBe(404)
  })
})

describe("6.1 project scripts", () => {
  test("stores user-owned scripts per workspace, validates and clears them", async () => {
    const { workspaceA, manager } = fixture()
    const a = manager.openFolder(workspaceA)
    expect(manager.projectScripts(a.id)).toEqual([])
    expect(() => manager.projectScripts("missing")).toThrow(WorkspaceError)

    const saved = manager.saveProjectScripts(a.id, [
      { name: " Install ", command: "npm ci", setup: true },
      { name: "Test", command: "npm test" },
    ])
    expect(saved[0]).toEqual({ name: "Install", command: "npm ci", setup: true })
    expect(manager.projectScripts(a.id)).toHaveLength(2)
    expect(manager.saveProjectScripts(a.id, [{ name: "Test", command: "npm test" }])).toEqual([
      { name: "Test", command: "npm test", setup: false },
    ])
    expect(manager.projectScripts(a.id)).toEqual([{ name: "Test", command: "npm test", setup: false }])
    manager.saveProjectScripts(a.id, [])
    expect(manager.projectScripts(a.id)).toEqual([])

    for (const bad of [
      "not-array",
      Array.from({ length: 31 }, (_, index) => ({ name: `s${index}`, command: "echo" })),
      [{ name: "", command: "echo" }],
      [{ name: "Build", command: "line1\nline2" }],
      [{ name: "Build", command: "x".repeat(4001) }],
      [{ name: "Build", command: "npm test", setup: "yes" }],
      [{ name: "Build", command: 42 }],
      [{ name: "Build", command: "npm test", extra: true }],
      [{ name: "Build", command: "one" }, { name: "Build", command: "two" }],
    ]) {
      expect(() => manager.saveProjectScripts(a.id, bad)).toThrow(WorkspaceError)
    }
    expect(() => manager.saveProjectScripts("missing", [])).toThrow(WorkspaceError)

    const app = createSidecarApp({ token, workspaceManager: manager })
    const denied = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/scripts`, { headers }))
    expect(denied.status).toBe(200)
    const put = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/scripts`, {
      method: "PUT", headers, body: JSON.stringify({ items: [{ name: "Build", command: "bun run build", setup: true }] }),
    }))
    expect(put.status).toBe(200)
    expect(await put.json()).toEqual({ items: [{ name: "Build", command: "bun run build", setup: true }] })
    const get = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/scripts`, { headers }))
    expect(await get.json()).toEqual({ items: [{ name: "Build", command: "bun run build", setup: true }] })
    const invalid = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/scripts`, {
      method: "PUT", headers, body: JSON.stringify({ items: [{ name: "Build", command: "a\nb" }] }),
    }))
    expect(invalid.status).toBe(400)
  })
})

describe("6.1 project script runner seam", () => {
  test("fails closed without runner/approval, bounds output and routes runs", async () => {
    const { store, dataDir, workspaceA, manager } = fixture()
    const a = manager.openFolder(workspaceA)
    manager.saveProjectScripts(a.id, [{ name: "Build", command: "bun run build", setup: true }])
    await expect(manager.runProjectScript(a.id, "Build")).rejects.toMatchObject({ code: "SCRIPT_RUNNER_UNAVAILABLE" })
    await expect(manager.runProjectScript(a.id, "Missing")).rejects.toMatchObject({ code: "SCRIPT_NOT_FOUND" })
    expect(() => manager.saveProjectScripts(a.id, [
      { name: "Build", command: "one" }, { name: "Build", command: "two" },
    ])).toThrow(WorkspaceError)

    let allow = false
    let throwAuthorizer = false
    const calls: Array<{ path: string; name: string; command: string }> = []
    const runner = async ({ workspace, script }: {
      workspace: { path: string }; script: { name: string; command: string }
    }) => {
      calls.push({ path: workspace.path, name: script.name, command: script.command })
      return {
        runId: "run-1",
        name: script.name,
        command: script.command,
        stdout: "x".repeat(70_000),
        stderr: "warn",
        exitCode: null,
        truncated: false,
        timedOut: false,
      }
    }
    const guarded = createWorkspaceManager({
      store,
      dataDir,
      runScript: runner,
      authorizeScript: () => {
        if (throwAuthorizer) throw new Error("boom")
        return allow
      },
    })
    await expect(guarded.runProjectScript(a.id, "Build")).rejects.toMatchObject({ code: "SCRIPT_APPROVAL_REQUIRED" })
    throwAuthorizer = true
    await expect(guarded.runProjectScript(a.id, "Build")).rejects.toMatchObject({ code: "SCRIPT_APPROVAL_REQUIRED" })
    expect(calls).toHaveLength(0)
    throwAuthorizer = false
    allow = true
    const result = await guarded.runProjectScript(a.id, "Build")
    expect(result).toMatchObject({ runId: "run-1", name: "Build", command: "bun run build", exitCode: null, truncated: true })
    expect(result.stdout).toHaveLength(64_000)
    expect(calls).toEqual([{ path: workspaceA, name: "Build", command: "bun run build" }])

    const failingRunner = createWorkspaceManager({
      store,
      dataDir,
      runScript: async () => { throw new Error("raw host failure detail") },
      authorizeScript: () => true,
    })
    await expect(failingRunner.runProjectScript(a.id, "Build")).rejects.toMatchObject({
      code: "SCRIPT_RUN_FAILED", message: "Script runner failed",
    })

    allow = false
    const app = createSidecarApp({ token, workspaceManager: guarded })
    const denied = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/scripts/run`, {
      method: "POST", headers, body: JSON.stringify({ name: "Build" }),
    }))
    expect(denied.status).toBe(403)
    expect(await denied.json()).toMatchObject({ error: { code: "SCRIPT_APPROVAL_REQUIRED" } })
    allow = true
    const ran = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/scripts/run`, {
      method: "POST", headers, body: JSON.stringify({ name: "Build" }),
    }))
    expect(ran.status).toBe(200)
    expect(await ran.json()).toMatchObject({ runId: "run-1", name: "Build", truncated: true })
    const missing = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/scripts/run`, {
      method: "POST", headers, body: JSON.stringify({ name: "Nope" }),
    }))
    expect(missing.status).toBe(404)
    const bad = await app(new Request(`http://127.0.0.1/v1/workspaces/${a.id}/scripts/run`, {
      method: "POST", headers, body: JSON.stringify({ name: 42 }),
    }))
    expect(bad.status).toBe(400)
  })
})
