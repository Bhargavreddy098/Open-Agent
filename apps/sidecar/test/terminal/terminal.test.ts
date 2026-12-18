import { afterEach, describe, expect, test } from "bun:test"
import { mkdirSync, mkdtempSync, rmSync } from "node:fs"
import { tmpdir } from "node:os"
import { join } from "node:path"
import { createSidecarApp } from "../../src/server.ts"
import {
  TerminalError,
  createTerminalManager,
  type TerminalBackend,
  type TerminalExit,
  type TerminalProcessHandle,
  type TerminalSpawnRequest,
} from "../../src/terminal/index.ts"

const cleanup: Array<() => Promise<void> | void> = []

afterEach(async () => {
  while (cleanup.length > 0) {
    const fn = cleanup.pop()
    if (fn) await fn()
  }
})

const token = "c".repeat(64)
const headers = { Authorization: `Bearer ${token}`, "Content-Type": "application/json" }

class FakeProcess implements TerminalProcessHandle {
  readonly writes: Array<string> = []
  readonly resizes: Array<{ cols: number; rows: number }> = []
  interrupts = 0
  killed = false
  private readonly dataListeners = new Set<(chunk: Uint8Array) => void>()
  private readonly exitListeners = new Set<(exit: TerminalExit) => void>()

  write(data: string): void {
    this.writes.push(data)
  }

  resize(cols: number, rows: number): void {
    this.resizes.push({ cols, rows })
  }

  interrupt(): void {
    this.interrupts += 1
  }

  async kill(): Promise<void> {
    this.killed = true
  }

  onData(listener: (chunk: Uint8Array) => void): () => void {
    this.dataListeners.add(listener)
    return () => this.dataListeners.delete(listener)
  }

  onExit(listener: (exit: TerminalExit) => void): () => void {
    this.exitListeners.add(listener)
    return () => this.exitListeners.delete(listener)
  }

  emitData(text: string): void {
    const bytes = new TextEncoder().encode(text)
    for (const listener of this.dataListeners) listener(bytes)
  }

  emitExit(exit: TerminalExit): void {
    for (const listener of this.exitListeners) listener(exit)
  }
}

class FakeBackend implements TerminalBackend {
  readonly kind = "fake-pty"
  readonly spawns: Array<{ request: TerminalSpawnRequest; process: FakeProcess }> = []

  spawn(request: TerminalSpawnRequest): TerminalProcessHandle {
    const process = new FakeProcess()
    this.spawns.push({ request, process })
    return process
  }

  latest(): { request: TerminalSpawnRequest; process: FakeProcess } {
    const entry = this.spawns.at(-1)
    if (entry === undefined) throw new Error("No terminal spawned")
    return entry
  }
}

const fixture = (options?: { maxTabs?: number; maxScrollbackBytes?: number }) => {
  const root = mkdtempSync(join(tmpdir(), "openagent-terminal-"))
  mkdirSync(join(root, "sub"), { recursive: true })
  cleanup.push(() => rmSync(root, { recursive: true, force: true }))
  const backend = new FakeBackend()
  const manager = createTerminalManager({
    backend,
    workspaceRoot: root,
    ...(options?.maxScrollbackBytes !== undefined ? { maxScrollbackBytes: options.maxScrollbackBytes } : {}),
    ...(options?.maxTabs !== undefined ? { maxTabs: options.maxTabs } : {}),
  })
  cleanup.push(() => manager.close())
  const app = createSidecarApp({ token, terminals: manager })
  return { root, backend, manager, app }
}

describe("6.5 terminal manager lifecycle", () => {
  test("creates tabs in workspace subdirectories and caps scrollback bytes", () => {
    const { root, backend, manager } = fixture({ maxScrollbackBytes: 32 })
    expect(() => manager.create({ cwd: "../escape" })).toThrow(TerminalError)
    expect(() => manager.create({ cwd: "/etc" })).toThrow(TerminalError)
    expect(() => manager.create({ shell: "bash -c evil" })).toThrow(TerminalError)
    expect(() => manager.create({ cols: 1 })).toThrow(TerminalError)
    expect(() => manager.create({ rows: 500 })).toThrow(TerminalError)

    const created = manager.create({ cwd: "sub", shell: "bash", cols: 100, rows: 30, title: "Build" })
    expect(created).toMatchObject({
      title: "Build",
      cwd: "sub",
      shell: "bash",
      cols: 100,
      rows: 30,
      status: "running",
      shared: false,
      backend: "fake-pty",
    })
    expect(backend.latest().request).toMatchObject({
      terminalId: created.id,
      cwd: join(root, "sub"),
      shell: "bash",
      cols: 100,
      rows: 30,
    })
    const fake = backend.latest().process
    fake.emitData("A".repeat(20))
    fake.emitData("B".repeat(20))
    const output = manager.output(created.id)
    expect(output?.scrollbackBytes).toBe(32)
    expect(output?.scrollbackTruncated).toBe(true)
    expect(output?.output).toBe("A".repeat(12) + "B".repeat(20))
    expect(manager.get(created.id)?.scrollbackTruncated).toBe(true)
  })

  test("writes input, pastes, resizes, interrupts, exits and restarts with generation isolation", async () => {
    const { manager, backend } = fixture()
    const created = manager.create({ cwd: ".", shell: "powershell" })
    const first = backend.latest().process
    manager.write(created.id, "dir\r")
    manager.paste(created.id, "a\nb")
    expect(first.writes).toEqual(["dir\r", "a\rb"])
    const resized = manager.resize(created.id, 120, 40)
    expect(resized).toMatchObject({ cols: 120, rows: 40 })
    expect(first.resizes).toEqual([{ cols: 120, rows: 40 }])
    manager.interrupt(created.id)
    expect(first.interrupts).toBe(1)

    expect(() => manager.write(created.id, "")).toThrow(TerminalError)
    expect(() => manager.write(created.id, "x".repeat(64_001))).toThrow(TerminalError)
    expect(() => manager.resize(created.id, 0, 1)).toThrow(TerminalError)
    expect(() => manager.write("missing", "x")).toThrow(TerminalError)

    first.emitData("before exit")
    first.emitExit({ exitCode: 0, signal: null })
    expect(manager.get(created.id)).toMatchObject({ status: "exited", exitCode: 0 })
    expect(() => manager.write(created.id, "after")).toThrow(TerminalError)

    const restarted = manager.restart(created.id)
    expect(restarted.status).toBe("running")
    expect(restarted.exitCode).toBeNull()
    expect(backend.spawns).toHaveLength(2)
    expect(first.killed).toBe(true)
    // Stale exit from the previous generation must not mark the restarted tab exited.
    first.emitExit({ exitCode: 1, signal: "SIGTERM" })
    expect(manager.get(created.id)?.status).toBe("running")
    expect(manager.output(created.id)?.output).toBe("")

    await manager.remove(created.id)
    expect(manager.get(created.id)).toBeNull()
    expect(backend.latest().process.killed).toBe(true)
    await expect(manager.remove("missing")).rejects.toBeInstanceOf(TerminalError)
  })

  test("keeps output private until sharing is explicitly enabled and enforces tab limits", async () => {
    const { manager } = fixture({ maxTabs: 1 })
    const created = manager.create({ cwd: "." })
    expect(() => manager.create({ cwd: "." })).toThrow(TerminalError)
    expect(manager.sharedOutput()).toEqual([])
    const shared = manager.setShared(created.id, true)
    expect(shared.shared).toBe(true)
    expect(manager.sharedOutput()).toHaveLength(1)
    expect(manager.sharedOutput()[0]?.id).toBe(created.id)
    const unshared = manager.setShared(created.id, false)
    expect(unshared.shared).toBe(false)
    expect(manager.sharedOutput()).toEqual([])
    expect(() => manager.setShared(created.id, "yes" as unknown as boolean)).toThrow(TerminalError)
  })
})

describe("6.5 terminal routes", () => {
  test("serves create, list, output, input, resize, interrupt, share, restart and delete", async () => {
    const { app, backend, root } = fixture()
    const created = await app(new Request("http://127.0.0.1/v1/terminals", {
      method: "POST",
      headers,
      body: JSON.stringify({ cwd: "sub", shell: "bash", cols: 90, rows: 25, title: "Tab one" }),
    }))
    expect(created.status).toBe(201)
    const terminal = await created.json() as { id: string; title: string }
    expect(terminal.title).toBe("Tab one")
    const fake = backend.latest().process
    fake.emitData("hello")

    const list = await app(new Request("http://127.0.0.1/v1/terminals", { headers }))
    expect(list.status).toBe(200)
    const listJson = await list.json() as { terminals: Array<{ id: string }> }
    expect(listJson.terminals.map((entry) => entry.id)).toEqual([terminal.id])

    const output = await app(new Request(`http://127.0.0.1/v1/terminals/${terminal.id}/output`, { headers }))
    expect(await output.json()).toMatchObject({ id: terminal.id, output: "hello", shared: false })

    const input = await app(new Request(`http://127.0.0.1/v1/terminals/${terminal.id}/input`, {
      method: "POST", headers, body: JSON.stringify({ data: "echo hi\r" }),
    }))
    expect(input.status).toBe(200)
    expect(fake.writes).toEqual(["echo hi\r"])
    const paste = await app(new Request(`http://127.0.0.1/v1/terminals/${terminal.id}/input`, {
      method: "POST", headers, body: JSON.stringify({ data: "x\ny", paste: true }),
    }))
    expect(paste.status).toBe(200)
    expect(fake.writes[1]).toBe("x\ry")

    const resize = await app(new Request(`http://127.0.0.1/v1/terminals/${terminal.id}/resize`, {
      method: "POST", headers, body: JSON.stringify({ cols: 110, rows: 35 }),
    }))
    expect(resize.status).toBe(200)
    expect(await resize.json()).toMatchObject({ cols: 110, rows: 35 })
    const interrupt = await app(new Request(`http://127.0.0.1/v1/terminals/${terminal.id}/interrupt`, {
      method: "POST", headers,
    }))
    expect(interrupt.status).toBe(200)
    const share = await app(new Request(`http://127.0.0.1/v1/terminals/${terminal.id}/share`, {
      method: "POST", headers, body: JSON.stringify({ enabled: true }),
    }))
    expect(share.status).toBe(200)
    expect(await share.json()).toMatchObject({ shared: true })
    const restart = await app(new Request(`http://127.0.0.1/v1/terminals/${terminal.id}/restart`, {
      method: "POST", headers,
    }))
    expect(restart.status).toBe(200)
    expect(await restart.json()).toMatchObject({ status: "running" })

    const badCwd = await app(new Request("http://127.0.0.1/v1/terminals", {
      method: "POST", headers, body: JSON.stringify({ cwd: "../outside" }),
    }))
    expect(badCwd.status).toBe(400)
    expect(await badCwd.json()).toMatchObject({ error: { code: "TERMINAL_INVALID_CWD" } })
    const unknown = await app(new Request("http://127.0.0.1/v1/terminals/missing/output", { headers }))
    expect(unknown.status).toBe(404)
    expect(await unknown.json()).toMatchObject({ error: { code: "TERMINAL_NOT_FOUND" } })
    const badBody = await app(new Request(`http://127.0.0.1/v1/terminals/${terminal.id}/resize`, {
      method: "POST", headers, body: JSON.stringify({ cols: "wide" }),
    }))
    expect(badBody.status).toBe(400)

    const deleted = await app(new Request(`http://127.0.0.1/v1/terminals/${terminal.id}`, {
      method: "DELETE", headers,
    }))
    expect(deleted.status).toBe(204)
    expect(root.length).toBeGreaterThan(0)
  })
})
