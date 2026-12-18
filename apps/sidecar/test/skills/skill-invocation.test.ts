import { afterEach, describe, expect, test } from "bun:test"
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { Message } from "@openagent/ai"
import { AgentRunManager } from "../../src/agent/runtime.ts"
import { AgentToolRegistry } from "../../src/agent/tools.ts"
import { LifecycleStore } from "../../src/sessions/store.ts"
import { createSkillCatalog } from "../../src/skills/index.ts"

const cleanup: Array<() => void> = []
afterEach(() => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) fn()
  }
})

const fixture = (projectRoot?: string) => {
  const dir = mkdtempSync(join(tmpdir(), "openagent-skill-invoke-"))
  cleanup.push(() => rmSync(dir, { recursive: true, force: true }))
  const lifecycle = new LifecycleStore(join(dir, "lifecycle.sqlite"))
  cleanup.push(() => lifecycle.close())
  const catalog = createSkillCatalog({
    store: lifecycle,
    userRoot: join(dir, "skills"),
    ...(projectRoot !== undefined ? { projectRoot } : {}),
  })
  catalog.create({ name: "demo", description: "Demo skill", body: "Do the demo carefully." })
  const captured: Array<{ system: string | undefined; messages: ReadonlyArray<string> }> = []
  const engine = {
    id: "fixture",
    run: async (request: { readonly system?: string; readonly messages: ReadonlyArray<Message> }) => {
      captured.push({
        system: request.system,
        messages: request.messages.map((message) => `${message.role}:${Message.text(message)}`),
      })
      return { terminalStatus: "completed" as const }
    },
  }
  const manager = new AgentRunManager({
    engine: engine as never,
    toolRegistry: new AgentToolRegistry(),
    lifecycle,
    skills: catalog,
  })
  return { lifecycle, catalog, manager, captured }
}

const model = { id: "model", provider: "fixture" } as never

const runPrompt = async (manager: AgentRunManager, sessionId: string, prompt: string): Promise<void> => {
  const { stream } = manager.startRun({
    sessionId,
    model,
    messages: [Message.user(prompt)],
    requestSignal: new AbortController().signal,
  })
  await new Response(stream).text()
}

describe("5.18 skill prompt index and /skill invocation", () => {
  test("injects the model-invocable skill index and expands /skill prompts", async () => {
    const { lifecycle, manager, captured } = fixture()
    const session = lifecycle.createSession("local")
    lifecycle.transitionSession(session.id, "active")

    await runPrompt(manager, session.id, "plain question")
    expect(captured[0]?.messages).toEqual(["user:plain question"])
    expect(captured[0]?.system).toContain("Available skills (invoke with /skill <name>):")
    expect(captured[0]?.system).toContain("- demo: Demo skill")

    await runPrompt(manager, session.id, "/skill demo run fast")
    expect(captured[1]?.messages[0]).toBe(
      "user:# Skill: demo\n\nDo the demo carefully.\n\nUser arguments: run fast",
    )
    await expect(runPrompt(manager, session.id, "/skill missing")).rejects.toMatchObject({
      code: "SKILL_NOT_FOUND",
    })
    await expect(runPrompt(manager, session.id, "/skill")).rejects.toMatchObject({
      code: "INVALID_REQUEST",
    })
  })

  test("project skills stay unavailable to /skill until their digest is trusted", async () => {
    const project = mkdtempSync(join(tmpdir(), "openagent-skill-project-"))
    cleanup.push(() => rmSync(project, { recursive: true, force: true }))
    mkdirSync(join(project, ".agents", "skills", "proj"), { recursive: true })
    writeFileSync(
      join(project, ".agents", "skills", "proj", "SKILL.md"),
      "---\nname: proj\ndescription: Project skill\n---\n\nProject body.\n",
      "utf8",
    )
    const { lifecycle, catalog, manager, captured } = fixture(project)
    const session = lifecycle.createSession("local")
    lifecycle.transitionSession(session.id, "active")

    await expect(runPrompt(manager, session.id, "/skill proj")).rejects.toMatchObject({
      code: "SKILL_NOT_FOUND",
    })
    expect(captured).toHaveLength(0)
    expect(catalog.resolveForModel().map((skill) => skill.name)).toEqual(["demo"])

    catalog.setTrust("proj", true)
    expect(catalog.resolveForModel().map((skill) => skill.name)).toEqual(["demo", "proj"])
    await runPrompt(manager, session.id, "/skill proj")
    expect(captured[0]?.messages[0]).toContain("Project body.")
    expect(captured[0]?.system).toContain("- proj: Project skill")
  })
})
