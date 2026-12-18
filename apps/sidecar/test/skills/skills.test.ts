import { afterEach, describe, expect, test } from "bun:test"
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createSidecarApp } from "../../src/server.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"
import { createSkillCatalog, SkillError } from "../../src/skills/index.ts"

const cleanup: Array<() => void> = []

afterEach(() => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) fn()
  }
})

const skillText = (name: string, description: string, body: string, disable = false): string => [
  "---",
  `name: ${name}`,
  `description: "${description}"`,
  ...(disable ? ["disable-model-invocation: true"] : []),
  "---",
  "",
  body,
].join("\n")

const createFixture = () => {
  const root = mkdtempSync(join(tmpdir(), "openagent-skills-"))
  cleanup.push(() => rmSync(root, { recursive: true, force: true }))
  const databasePath = join(root, "lifecycle.sqlite")
  const store = new LifecycleStore(databasePath)
  cleanup.push(() => store.close())
  const userRoot = join(root, "user-skills")
  const projectRoot = join(root, "project")
  const writeSkill = (relativeDir: string, name: string, description: string, body: string, disable = false) => {
    const dir = join(projectRoot, relativeDir, name)
    mkdirSync(dir, { recursive: true })
    writeFileSync(join(dir, "SKILL.md"), skillText(name, description, body, disable), "utf8")
  }
  writeSkill(".agents/skills", "alpha", "Project alpha", "Old agent instructions")
  writeSkill(".freehand/skills", "alpha", "Project alpha final", "Final agent instructions")
  writeSkill(".agents/skills", "beta", "Manual beta", "Manual instructions", true)
  mkdirSync(join(projectRoot, ".agents/skills/not-a-skill"), { recursive: true })
  writeFileSync(join(projectRoot, ".agents/skills/not-a-skill/README.md"), "ignored", "utf8")
  const catalog = createSkillCatalog({ store, userRoot, projectRoot })
  return { root, store, userRoot, projectRoot, catalog }
}

describe("5.18 skill catalog", () => {
  test("discovers user and project skills with deterministic duplicate resolution and digest-bound trust", () => {
    const { root, catalog } = createFixture()
    const listed = catalog.list()
    expect(listed.map((skill) => skill.name)).toEqual(["alpha", "beta"])
    const alpha = listed.find((skill) => skill.name === "alpha")!
    expect(alpha.scope).toBe("project")
    expect(alpha.relativePath).toBe(".freehand/skills/alpha/SKILL.md")
    expect(alpha.description).toBe("Project alpha final")
    expect(alpha.trusted).toBe(false)
    expect(alpha.modelInvocable).toBe(false)
    expect(JSON.stringify(listed)).not.toContain(root)
    expect(catalog.resolveForModel()).toEqual([])

    const trusted = catalog.setTrust("alpha", true)
    expect(trusted.trusted).toBe(true)
    expect(trusted.modelInvocable).toBe(true)
    expect(catalog.resolveForModel().map((skill) => skill.name)).toEqual(["alpha"])
    const beta = catalog.list().find((skill) => skill.name === "beta")!
    expect(beta.disableModelInvocation).toBe(true)
    expect(beta.trusted).toBe(false)

    const alphaFile = join(root, "project/.freehand/skills/alpha/SKILL.md")
    writeFileSync(alphaFile, skillText("alpha", "Project alpha changed", "Changed instructions"), "utf8")
    const changed = catalog.list().find((skill) => skill.name === "alpha")!
    expect(changed.trusted).toBe(false)
    expect(changed.modelInvocable).toBe(false)
    catalog.setTrust("alpha", true)
    expect(catalog.list().find((skill) => skill.name === "alpha")?.trusted).toBe(true)
    catalog.setTrust("alpha", false)
    expect(catalog.list().find((skill) => skill.name === "alpha")?.trusted).toBe(false)
    expect(() => catalog.setTrust("missing", true)).toThrow(SkillError)
    expect(() => catalog.setTrust("../escape", true)).toThrow(SkillError)
  })

  test("creates, updates and removes only user skills with validated bounded content", () => {
    const { catalog, userRoot } = createFixture()
    const created = catalog.create({
      name: "gamma",
      description: "  User   gamma  ",
      body: "Do the gamma thing\n",
    })
    expect(created).toMatchObject({
      name: "gamma",
      description: "User gamma",
      scope: "user",
      trusted: true,
      modelInvocable: true,
    })
    expect(catalog.resolveForModel().map((skill) => skill.name)).toEqual(["gamma"])
    expect(() => catalog.create({ name: "gamma", description: "dup", body: "x" })).toThrow("already exists")
    expect(() => catalog.create({ name: "../evil", description: "bad", body: "x" })).toThrow(SkillError)
    expect(() => catalog.create({ name: "Bad Name", description: "bad", body: "x" })).toThrow(SkillError)
    expect(() => catalog.create({ name: "ok", description: "", body: "x" })).toThrow(SkillError)
    expect(() => catalog.create({ name: "ok", description: "good", body: " " })).toThrow(SkillError)
    expect(() => catalog.create({ name: "ok", description: "good", body: "x".repeat(70_000) })).toThrow(SkillError)

    const updated = catalog.update("gamma", { description: "Updated gamma", disableModelInvocation: true })
    expect(updated.description).toBe("Updated gamma")
    expect(updated.disableModelInvocation).toBe(true)
    expect(updated.modelInvocable).toBe(false)
    expect(catalog.resolveForModel()).toEqual([])
    catalog.update("gamma", { disableModelInvocation: false, body: "New body only" })
    expect(catalog.list().find((skill) => skill.name === "gamma")?.modelInvocable).toBe(true)

    catalog.remove("gamma")
    expect(catalog.list().some((skill) => skill.name === "gamma")).toBe(false)
    expect(() => catalog.remove("gamma")).toThrow("does not exist")
    expect(() => catalog.create({ name: "delta", description: "d", body: "b" })).not.toThrow()
    expect(userRoot.length).toBeGreaterThan(0)
  })
})

describe("5.18 skills routes", () => {
  const token = "f".repeat(64)
  const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }

  test("lists, creates, updates, deletes and toggles trust without leaking host paths", async () => {
    const fixture = createFixture()
    const app = createSidecarApp({ token, skills: fixture.catalog })
    const list = await app(new Request("http://127.0.0.1/v1/skills", { headers }))
    expect(list.status).toBe(200)
    const listText = await list.text()
    expect(listText).not.toContain(fixture.root)
    const listJson = JSON.parse(listText) as { skills: Array<{ name: string; trusted: boolean }> }
    expect(listJson.skills.map((skill) => skill.name)).toEqual(["alpha", "beta"])

    const created = await app(new Request("http://127.0.0.1/v1/skills", {
      method: "POST",
      headers,
      body: JSON.stringify({ name: "route-skill", description: "From route", body: "Route body" }),
    }))
    expect(created.status).toBe(201)
    expect(await created.json()).toMatchObject({ name: "route-skill", scope: "user", trusted: true })

    const duplicate = await app(new Request("http://127.0.0.1/v1/skills", {
      method: "POST",
      headers,
      body: JSON.stringify({ name: "route-skill", description: "Again", body: "Body" }),
    }))
    expect(duplicate.status).toBe(409)
    expect(await duplicate.json()).toMatchObject({ error: { code: "SKILL_EXISTS" } })

    const badField = await app(new Request("http://127.0.0.1/v1/skills", {
      method: "POST",
      headers,
      body: JSON.stringify({ name: "other", description: "d", body: "b", path: "/etc/passwd" }),
    }))
    expect(badField.status).toBe(400)
    expect(await badField.json()).toMatchObject({ error: { code: "INVALID_REQUEST" } })

    const updated = await app(new Request("http://127.0.0.1/v1/skills/route-skill", {
      method: "PUT",
      headers,
      body: JSON.stringify({ description: "Updated via route", disableModelInvocation: true }),
    }))
    expect(updated.status).toBe(200)
    expect(await updated.json()).toMatchObject({ description: "Updated via route", disableModelInvocation: true })

    const trust = await app(new Request("http://127.0.0.1/v1/skills/trust", {
      method: "POST",
      headers,
      body: JSON.stringify({ name: "alpha", trusted: true }),
    }))
    expect(trust.status).toBe(200)
    expect(await trust.json()).toMatchObject({ name: "alpha", scope: "project", trusted: true, modelInvocable: true })

    const missingTrust = await app(new Request("http://127.0.0.1/v1/skills/trust", {
      method: "POST",
      headers,
      body: JSON.stringify({ name: "missing", trusted: true }),
    }))
    expect(missingTrust.status).toBe(404)
    expect(await missingTrust.json()).toMatchObject({ error: { code: "SKILL_NOT_FOUND" } })

    const deleted = await app(new Request("http://127.0.0.1/v1/skills/route-skill", { method: "DELETE", headers }))
    expect(deleted.status).toBe(204)
    const afterDelete = await app(new Request("http://127.0.0.1/v1/skills", { headers }))
    const afterJson = await afterDelete.json() as { skills: Array<{ name: string }> }
    expect(afterJson.skills.some((skill) => skill.name === "route-skill")).toBe(false)

    const badMethod = await app(new Request("http://127.0.0.1/v1/skills", { method: "DELETE", headers }))
    expect(badMethod.status).toBe(405)
  })
})

describe("5.17 queued message persistence (LifecycleStore v4)", () => {
  test("persists, lists and settles queued messages per session", () => {
    const root = mkdtempSync(join(tmpdir(), "openagent-queue-"))
    cleanup.push(() => rmSync(root, { recursive: true, force: true }))
    const store = new LifecycleStore(join(root, "store.sqlite"))
    cleanup.push(() => store.close())
    const session = store.createSession("ws-queue")
    const first = store.enqueueQueuedMessage({
      id: "q-1", sessionId: session.id, runId: "run-1", text: "follow up", mode: "steer",
    })
    expect(first).toMatchObject({ id: "q-1", sessionId: session.id, runId: "run-1", state: "queued", mode: "steer" })
    store.enqueueQueuedMessage({ id: "q-2", sessionId: session.id, text: "later", mode: "queue" })
    expect(store.queuedMessages(session.id).map((row) => row.id)).toEqual(["q-1", "q-2"])
    expect(store.settleQueuedMessage(session.id, "q-1", "withdrawn")).toBe(true)
    expect(store.settleQueuedMessage(session.id, "q-1", "withdrawn")).toBe(false)
    expect(store.queuedMessages(session.id).map((row) => row.id)).toEqual(["q-2"])
    expect(store.queuedMessages(session.id, true).map((row) => row.state)).toEqual(["withdrawn", "queued"])
    expect(store.withdrawAllQueuedMessages(session.id)).toBe(1)
    expect(store.queuedMessages(session.id)).toEqual([])
    expect(() => store.enqueueQueuedMessage({ id: "q-3", sessionId: "missing", text: "x", mode: "steer" }))
      .toThrow("Session not found")
    expect(() => store.enqueueQueuedMessage({ id: "q-4", sessionId: session.id, text: "  ", mode: "steer" }))
      .toThrow("nonempty")
  })
})


describe("5.17 queued message routes", () => {
  test("queues, lists, withdraws one or all and rejects invalid bodies", async () => {
    const fixture = createFixture()
    const session = fixture.store.createSession("ws-queue-routes")
    const token = "e".repeat(64)
    const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }
    const app = createSidecarApp({
      token,
      lifecycle: fixture.store,
      approvalFingerprintKey: new Uint8Array(32).fill(3),
      skills: fixture.catalog,
    })
    const created = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/queue`, {
      method: "POST", headers, body: JSON.stringify({ text: "steer now", mode: "steer" }),
    }))
    expect(created.status).toBe(201)
    const record = await created.json() as { id: string; state: string; mode: string }
    expect(record).toMatchObject({ state: "queued", mode: "steer" })
    const created2 = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/queue`, {
      method: "POST", headers, body: JSON.stringify({ text: "queue later", mode: "queue" }),
    }))
    expect(created2.status).toBe(201)

    const listed = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/queue`, { headers }))
    expect(listed.status).toBe(200)
    const listJson = await listed.json() as { messages: Array<{ id: string }> }
    expect(listJson.messages).toHaveLength(2)

    const withdrawOne = await app(new Request(
      `http://127.0.0.1/v1/sessions/${session.id}/queue?id=${record.id}`,
      { method: "DELETE", headers },
    ))
    expect(withdrawOne.status).toBe(200)
    expect(await withdrawOne.json()).toEqual({ withdrawn: 1 })
    const missing = await app(new Request(
      `http://127.0.0.1/v1/sessions/${session.id}/queue?id=${record.id}`,
      { method: "DELETE", headers },
    ))
    expect(missing.status).toBe(404)
    expect(await missing.json()).toMatchObject({ error: { code: "QUEUED_MESSAGE_NOT_FOUND" } })

    const withdrawAll = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/queue`, {
      method: "DELETE", headers,
    }))
    expect(withdrawAll.status).toBe(200)
    expect(await withdrawAll.json()).toEqual({ withdrawn: 1 })

    for (const body of [{ text: "  " }, { text: "ok", mode: "inject" }, { text: "ok", extra: 1 }]) {
      const bad = await app(new Request(`http://127.0.0.1/v1/sessions/${session.id}/queue`, {
        method: "POST", headers, body: JSON.stringify(body),
      }))
      expect(bad.status).toBe(400)
    }
  })
})
